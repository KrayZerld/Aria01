pub mod local_library;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager, State, Url};
use tracing::warn;

use crate::error::{AppError, ErrorCode};
use crate::infra::auth_store::AuthStore;
use crate::infra::cache::{
    clamp_audio_limit_mb, clamp_cover_limit_mb, CacheClearTarget, CacheManager, CacheStats,
};
use crate::infra::hibernate::{
    cancel_idle_hibernate, evaluate_idle_hibernate, handle_main_ready, HibernateController,
    HibernateSnapshot, WakeupPayload, MAIN_WINDOW_LABEL,
};
pub use crate::infra::login_window::WEB_LOGIN_WINDOW_LABEL;
use crate::infra::login_window::{open_or_focus_web_login_window, NETEASE_WEB_LOGIN_URL};
use crate::infra::mcp_bridge::{
    LivePlaybackState, McpBridgeController, McpBridgeStatus, McpCommandAck,
};
use crate::infra::state_store::{AppSettings, PlaybackSnapshot, StateStore, WindowGeometry};
use crate::netease::client::NeteaseClient;
use crate::netease::models::{
    AlbumDetail, AlbumSummary, ArtistDetail, AuthImportResult, LyricLine, PlaylistDetail,
    PlaylistSummary, QualityLevel, ResolvedAudio, SearchResult, Track, UserProfile,
    WebLoginCheckResult,
};
use crate::netease::parser::{is_valid_cookie_token, ESSENTIAL_AUTH_COOKIE_KEYS};
use crate::netease::resolver::TrackResolver;

pub struct AppState {
    pub local_history: crate::domain::listening_history::LocalHistoryStore,
    pub local_library: crate::domain::local_library::LocalLibraryStore,
    pub netease: NeteaseClient,
    pub resolver: Arc<dyn TrackResolver>,
    pub auth_store: AuthStore,
    pub cache: CacheManager,
    pub state_store: StateStore,
    pub hibernate: HibernateController,
    pub mcp_bridge: McpBridgeController,
    pub last_normal_geometry: Arc<Mutex<Option<WindowGeometry>>>,
    pub settings_write_lock: Arc<tokio::sync::Mutex<()>>,
    pub is_quitting: Arc<AtomicBool>,
}

// -----------------------------------------------------------------------------
// Authentication Commands
// -----------------------------------------------------------------------------

#[tauri::command]
pub async fn auth_get_account(state: State<'_, AppState>) -> Result<Option<UserProfile>, AppError> {
    let profile = state
        .netease
        .get_account_info()
        .await
        .map_err(AppError::from)?;
    state.hibernate.set_cached_profile(profile.clone());
    Ok(profile)
}

#[tauri::command]
pub async fn auth_web_login_open(app: AppHandle) -> Result<(), AppError> {
    open_or_focus_web_login_window(&app)
}

#[tauri::command]
pub async fn auth_web_login_check(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<WebLoginCheckResult, AppError> {
    let Some(win) = app.get_webview_window(WEB_LOGIN_WINDOW_LABEL) else {
        return Ok(WebLoginCheckResult {
            status: "closed".into(),
            result: None,
        });
    };

    let target_url =
        Url::parse(NETEASE_WEB_LOGIN_URL).map_err(|e| AppError::internal("解析登录页面地址", e))?;

    let cookies = win
        .cookies_for_url(target_url)
        .map_err(|e| AppError::internal("读取登录窗口 Cookie", e))?;

    let has_music_u = cookies
        .iter()
        .any(|c| c.name() == "MUSIC_U" && !c.value().trim().is_empty());

    if !has_music_u {
        return Ok(WebLoginCheckResult {
            status: "pending".into(),
            result: None,
        });
    }

    let cookie_str = cookies
        .iter()
        .filter(|c| {
            ESSENTIAL_AUTH_COOKIE_KEYS.contains(&c.name())
                && is_valid_cookie_token(c.value().trim())
        })
        .map(|c| format!("{}={}", c.name(), c.value().trim()))
        .collect::<Vec<_>>()
        .join("; ");

    match state.netease.verify_cookie_string(&cookie_str).await {
        Ok(Some((profile, verified_cookies))) => {
            let exported = state.netease.apply_verified_cookies(verified_cookies).await;
            let auth_store = state.auth_store.clone();
            let save_res = tokio::task::spawn_blocking(move || auth_store.save_cookie(&exported))
                .await
                .map_err(|e| format!("后台任务异常: {e}"))
                .and_then(|r| r);

            let persist_warning = match save_res {
                Ok(()) => None,
                Err(err) => {
                    warn!("Failed persisting web login cookie in OS keychain: {err}");
                    Some("系统密钥链写入失败，本次登录仅在当前会话有效，重启后需重新登录".into())
                }
            };

            state.hibernate.set_cached_profile(Some(profile.clone()));
            let _ = win.close();
            if let Some(main_win) = app.get_webview_window("main") {
                let _ = main_win.set_focus();
            }

            Ok(WebLoginCheckResult {
                status: "authenticated".into(),
                result: Some(AuthImportResult {
                    profile,
                    persist_warning,
                }),
            })
        }
        Ok(None) => Ok(WebLoginCheckResult {
            status: "pending".into(),
            result: None,
        }),
        Err(err) => {
            warn!("Web login cookie verification failed: {err}");
            Err(AppError::from(err))
        }
    }
}

#[tauri::command]
pub async fn auth_web_login_close(app: AppHandle) -> Result<(), AppError> {
    if let Some(win) = app.get_webview_window(WEB_LOGIN_WINDOW_LABEL) {
        let _ = win.close();
    }
    Ok(())
}

#[tauri::command]
pub async fn auth_import_cookie(
    state: State<'_, AppState>,
    cookie: String,
) -> Result<AuthImportResult, AppError> {
    let trimmed = cookie.trim();
    if trimmed.is_empty() {
        return Err(AppError::invalid_input("Cookie 不能为空"));
    }

    match state.netease.verify_cookie_string(trimmed).await {
        Ok(Some((profile, verified_cookies))) => {
            let exported = state.netease.apply_verified_cookies(verified_cookies).await;
            let auth_store = state.auth_store.clone();
            let save_res = tokio::task::spawn_blocking(move || auth_store.save_cookie(&exported))
                .await
                .map_err(|e| format!("后台任务异常: {e}"))
                .and_then(|r| r);
            let persist_warning = match save_res {
                Ok(()) => None,
                Err(err) => {
                    warn!("Failed persisting imported cookie in OS keychain: {err}");
                    Some("系统密钥链写入失败，本次登录仅在当前会话有效，重启后需重新登录".into())
                }
            };
            state.hibernate.set_cached_profile(Some(profile.clone()));
            Ok(AuthImportResult {
                profile,
                persist_warning,
            })
        }
        Ok(None) => Err(AppError::new(
            ErrorCode::AuthRequired,
            "Cookie 无效或已过期，请确认包含有效的 MUSIC_U",
        )),
        Err(err) => Err(AppError::from(err)),
    }
}

#[tauri::command]
pub async fn auth_logout(state: State<'_, AppState>) -> Result<(), AppError> {
    state.hibernate.set_cached_profile(None);
    state.netease.clear_cookies().await;
    let auth_store = state.auth_store.clone();
    let res = tokio::task::spawn_blocking(move || auth_store.clear_cookie())
        .await
        .map_err(|e| AppError::internal("清理登录凭证", e))?;
    if let Err(err) = res {
        return Err(AppError::storage("清理系统密钥链凭证", err));
    }
    Ok(())
}

// -----------------------------------------------------------------------------
// Netease Music Data Commands
// -----------------------------------------------------------------------------

#[tauri::command]
pub async fn netease_daily_songs(state: State<'_, AppState>) -> Result<Vec<Track>, AppError> {
    state
        .netease
        .get_daily_songs()
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_personal_fm(state: State<'_, AppState>) -> Result<Vec<Track>, AppError> {
    state
        .netease
        .get_personal_fm()
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_user_playlists(
    state: State<'_, AppState>,
    uid: u64,
) -> Result<Vec<PlaylistSummary>, AppError> {
    state
        .netease
        .get_user_playlists(uid)
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_playlist_detail(
    state: State<'_, AppState>,
    id: u64,
) -> Result<PlaylistDetail, AppError> {
    state
        .netease
        .get_playlist_detail(id)
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_liked_ids(state: State<'_, AppState>, uid: u64) -> Result<Vec<u64>, AppError> {
    state
        .netease
        .get_liked_ids(uid)
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_like_track(
    state: State<'_, AppState>,
    track_id: u64,
    like: bool,
    liked_playlist_id: Option<u64>,
) -> Result<(), AppError> {
    state
        .netease
        .like_track(track_id, like, liked_playlist_id)
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_fm_trash(state: State<'_, AppState>, track_id: u64) -> Result<(), AppError> {
    state
        .netease
        .fm_trash(track_id)
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_subscribe_playlist(
    state: State<'_, AppState>,
    playlist_id: u64,
    subscribe: bool,
) -> Result<(), AppError> {
    state
        .netease
        .subscribe_playlist(playlist_id, subscribe)
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_user_albums(
    state: State<'_, AppState>,
) -> Result<Vec<AlbumSummary>, AppError> {
    state
        .netease
        .get_subscribed_albums()
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_subscribe_album(
    state: State<'_, AppState>,
    album_id: u64,
    subscribe: bool,
) -> Result<(), AppError> {
    state
        .netease
        .subscribe_album(album_id, subscribe)
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn local_history_get(state: State<'_, AppState>) -> Result<Vec<Track>, AppError> {
    state.local_history.snapshot()
}

#[tauri::command]
pub async fn local_history_record(
    state: State<'_, AppState>,
    track: Track,
) -> Result<Vec<Track>, AppError> {
    let history = state.local_history.clone();
    tokio::task::spawn_blocking(move || history.record(track))
        .await
        .map_err(|e| AppError::internal("记录听歌历史", e))?
}

#[tauri::command]
pub async fn netease_search(
    state: State<'_, AppState>,
    keywords: String,
    search_type: u32,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<SearchResult, AppError> {
    state
        .netease
        .search(
            &keywords,
            search_type,
            limit.unwrap_or(50),
            offset.unwrap_or(0),
        )
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_album_detail(
    state: State<'_, AppState>,
    id: u64,
) -> Result<AlbumDetail, AppError> {
    state
        .netease
        .get_album_detail(id)
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_artist_detail(
    state: State<'_, AppState>,
    id: u64,
) -> Result<ArtistDetail, AppError> {
    state
        .netease
        .get_artist_detail(id)
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_lyric(
    state: State<'_, AppState>,
    track_id: u64,
) -> Result<Vec<LyricLine>, AppError> {
    state
        .netease
        .get_lyric(track_id)
        .await
        .map_err(AppError::from)
}

// -----------------------------------------------------------------------------
// Audio Resolution, Cache, Settings, Session & Hibernate Lifecycle Commands
// -----------------------------------------------------------------------------

#[tauri::command]
pub async fn audio_resolve(
    state: State<'_, AppState>,
    track: Track,
    quality: Option<QualityLevel>,
) -> Result<ResolvedAudio, AppError> {
    let preferred = quality.unwrap_or_else(|| state.state_store.get_settings().preferred_quality);
    let mut resolved = state
        .resolver
        .resolve(&track, preferred)
        .await
        .map_err(AppError::from)?;
    resolved.metadata.source_name = state.resolver.name().to_string();

    let metadata = resolved.metadata.clone();
    state.cache.register_stream(resolved);
    Ok(metadata)
}

#[tauri::command]
pub async fn cache_get_stats(state: State<'_, AppState>) -> Result<CacheStats, AppError> {
    let cache = state.cache.clone();
    tokio::task::spawn_blocking(move || cache.stats())
        .await
        .map_err(|e| AppError::internal("读取缓存统计", e))
}

#[tauri::command]
pub async fn cache_clear(
    app: AppHandle,
    state: State<'_, AppState>,
    target: CacheClearTarget,
) -> Result<CacheStats, AppError> {
    let cache = state.cache.clone();
    #[cfg(target_os = "windows")]
    let login_profile_to_clean = if target == CacheClearTarget::All
        && app.get_webview_window(WEB_LOGIN_WINDOW_LABEL).is_none()
    {
        app.path()
            .app_cache_dir()
            .ok()
            .map(|dir| dir.join("web-login-profile"))
    } else {
        None
    };
    #[cfg(not(target_os = "windows"))]
    let _ = &app;

    tokio::task::spawn_blocking(move || {
        cache.clear(target);
        #[cfg(target_os = "windows")]
        if let Some(profile_dir) = login_profile_to_clean {
            if profile_dir.exists() {
                if let Err(err) = std::fs::remove_dir_all(&profile_dir) {
                    warn!(
                        "Deferred removing web-login-profile {:?}: {err}",
                        profile_dir
                    );
                }
            }
        }
        cache.stats()
    })
    .await
    .map_err(|e| AppError::internal("清理缓存", e))
}

#[tauri::command]
pub async fn settings_get(state: State<'_, AppState>) -> Result<AppSettings, AppError> {
    Ok(sanitize_settings(state.state_store.get_settings()))
}

fn sanitize_settings(mut settings: AppSettings) -> AppSettings {
    settings.audio_cache_limit_mb = clamp_audio_limit_mb(settings.audio_cache_limit_mb);
    settings.cover_cache_limit_mb = clamp_cover_limit_mb(settings.cover_cache_limit_mb);
    settings.eq_preset = match settings.eq_preset.as_str() {
        "vocal" | "bass" | "lateNight" => settings.eq_preset,
        _ => "flat".to_string(),
    };
    settings.ui_scale = crate::infra::state_store::sanitize_ui_scale(settings.ui_scale);
    settings
}

#[tauri::command]
pub async fn settings_save(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, AppError> {
    // Strictly serialize settings updates so concurrent saves never race proxy rebuild or rollback
    let _write_guard = state.settings_write_lock.lock().await;

    let sanitized = sanitize_settings(settings);
    let prev_settings = state.state_store.get_settings();

    // Persist validated settings first so disk failure never leaves runtime state diverged
    let store = state.state_store.clone();
    let settings_for_disk = sanitized.clone();
    tokio::task::spawn_blocking(move || store.save_settings(settings_for_disk))
        .await
        .map_err(|e| AppError::internal("保存应用设置", e))?
        .map_err(|e| AppError::storage("保存应用设置", e))?;

    if let Err(err) = state
        .netease
        .set_follow_system_proxy(sanitized.follow_system_proxy)
        .await
    {
        let rollback_store = state.state_store.clone();
        let rollback_val = prev_settings;
        let _ =
            tokio::task::spawn_blocking(move || rollback_store.save_settings(rollback_val)).await;
        return Err(AppError::from(err));
    }

    let cache = state.cache.clone();
    let cover_mb = sanitized.cover_cache_limit_mb;
    let audio_mb = sanitized.audio_cache_limit_mb;
    tokio::task::spawn_blocking(move || {
        cache.set_limits(cover_mb, audio_mb);
    })
    .await
    .map_err(|e| AppError::internal("应用缓存容量上限", e))?;

    if sanitized.mcp_bridge_enabled != prev_settings.mcp_bridge_enabled {
        if let Err(err) = state
            .mcp_bridge
            .set_enabled(app.clone(), sanitized.mcp_bridge_enabled)
            .await
        {
            if sanitized.follow_system_proxy != prev_settings.follow_system_proxy {
                let _ = state
                    .netease
                    .set_follow_system_proxy(prev_settings.follow_system_proxy)
                    .await;
            }
            if sanitized.cover_cache_limit_mb != prev_settings.cover_cache_limit_mb
                || sanitized.audio_cache_limit_mb != prev_settings.audio_cache_limit_mb
            {
                let rollback_cache = state.cache.clone();
                let prev_cover_mb = prev_settings.cover_cache_limit_mb;
                let prev_audio_mb = prev_settings.audio_cache_limit_mb;
                let _ = tokio::task::spawn_blocking(move || {
                    rollback_cache.set_limits(prev_cover_mb, prev_audio_mb);
                })
                .await;
            }
            let rollback_store = state.state_store.clone();
            let rollback_val = prev_settings;
            let _ = tokio::task::spawn_blocking(move || rollback_store.save_settings(rollback_val))
                .await;
            return Err(AppError::internal("切换本地 MCP 桥接状态", err));
        }
    }

    if (sanitized.ui_scale - prev_settings.ui_scale).abs() > f64::EPSILON {
        let app_for_zoom = app.clone();
        let target_scale = sanitized.ui_scale;
        if let Err(err) = app.run_on_main_thread(move || {
            if let Some(window) = app_for_zoom.get_webview_window(MAIN_WINDOW_LABEL) {
                crate::apply_main_window_zoom(&window, target_scale);
            }
        }) {
            warn!("Failed dispatching UI zoom update to main thread: {err}");
        }
    }

    evaluate_idle_hibernate(&app);
    Ok(sanitized)
}

#[tauri::command]
pub async fn session_load(state: State<'_, AppState>) -> Result<PlaybackSnapshot, AppError> {
    Ok(state.state_store.get_playback_snapshot())
}

#[tauri::command]
pub async fn session_save(
    state: State<'_, AppState>,
    snapshot: PlaybackSnapshot,
) -> Result<(), AppError> {
    let store = state.state_store.clone();
    tokio::task::spawn_blocking(move || store.save_playback_snapshot(snapshot))
        .await
        .map_err(|e| AppError::internal("保存播放进度快照", e))?
        .map_err(|e| AppError::storage("保存播放进度快照", e))
}

#[tauri::command]
pub async fn playback_report_state(
    app: AppHandle,
    state: State<'_, AppState>,
    playing: bool,
) -> Result<(), AppError> {
    state.hibernate.set_playing(playing);
    if playing {
        cancel_idle_hibernate(&app);
    } else {
        evaluate_idle_hibernate(&app);
    }
    Ok(())
}

#[tauri::command]
pub async fn session_save_hibernate(
    state: State<'_, AppState>,
    snapshot: HibernateSnapshot,
) -> Result<(), AppError> {
    state.hibernate.save_snapshot(snapshot);
    Ok(())
}

#[tauri::command]
pub async fn session_consume_wakeup(state: State<'_, AppState>) -> Result<WakeupPayload, AppError> {
    Ok(state.hibernate.consume_wakeup())
}

#[tauri::command]
pub async fn app_main_ready(app: AppHandle) -> Result<(), AppError> {
    handle_main_ready(&app);
    Ok(())
}

// -----------------------------------------------------------------------------
// Local MCP Bridge Commands
// -----------------------------------------------------------------------------

#[tauri::command]
pub async fn mcp_get_status(state: State<'_, AppState>) -> Result<McpBridgeStatus, AppError> {
    let enabled = state.state_store.get_settings().mcp_bridge_enabled;
    Ok(state.mcp_bridge.status(enabled).await)
}

#[tauri::command]
pub async fn mcp_rotate_token(state: State<'_, AppState>) -> Result<McpBridgeStatus, AppError> {
    state
        .mcp_bridge
        .rotate_token()
        .await
        .map_err(|e| AppError::internal("重置本地 MCP 令牌", e))
}

#[tauri::command]
pub async fn mcp_sync_live_state(
    state: State<'_, AppState>,
    live_state: LivePlaybackState,
) -> Result<(), AppError> {
    state.mcp_bridge.update_live_state(live_state);
    Ok(())
}

#[tauri::command]
pub async fn mcp_command_ack(
    state: State<'_, AppState>,
    ack: McpCommandAck,
) -> Result<(), AppError> {
    state.mcp_bridge.resolve_command_ack(ack);
    Ok(())
}
