pub mod audio;
pub use audio::*;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Manager, State, Url};
use tracing::warn;

use crate::error::{AppError, ErrorCode};
use crate::infra::audio::NativeAudioEngine;
use crate::infra::auth_store::AuthStore;
use crate::infra::cache::{
    clamp_audio_limit_mb, clamp_cover_limit_mb, CacheClearTarget, CacheManager, CacheStats,
};
use crate::infra::hibernate::{
    evaluate_idle_hibernate, handle_main_ready, HibernateController, HibernateSnapshot,
    WakeupPayload, MAIN_WINDOW_LABEL,
};
pub use crate::infra::login_window::WEB_LOGIN_WINDOW_LABEL;
use crate::infra::login_window::{open_or_focus_web_login_window, NETEASE_WEB_LOGIN_URL};
use crate::infra::state_store::{AppSettings, PlaybackSnapshot, StateStore, WindowGeometry};
use crate::netease::client::NeteaseClient;
use crate::netease::models::{
    AlbumDetail, AlbumSummary, ArtistDetail, AuthImportResult, LyricLine, PlaylistDetail,
    PlaylistSummary, QualityLevel, ResolvedAudio, SearchResult, Track, UserProfile,
    WebLoginCheckResult,
};
use crate::netease::parser::{
    filter_essential_cookies, format_cookie_map, is_valid_cookie_token, ESSENTIAL_AUTH_COOKIE_KEYS,
};
use crate::netease::resolver::TrackResolver;

#[derive(Default)]
pub struct AuthCoordinator {
    generation: Arc<AtomicU64>,
    web_generation: AtomicU64,
    commit_lock: Arc<tokio::sync::Mutex<()>>,
}

impl AuthCoordinator {
    fn current(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn invalidate(&self) -> u64 {
        self.generation
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1)
    }

    fn cancelled() -> AppError {
        AppError::new(
            ErrorCode::AuthRequired,
            "登录流程已取消或已被新的认证操作取代",
        )
    }

    async fn commit(&self, flow_gen: u64) -> Result<tokio::sync::OwnedMutexGuard<()>, AppError> {
        let guard = self.commit_lock.clone().lock_owned().await;
        if self.current() != flow_gen {
            return Err(Self::cancelled());
        }
        Ok(guard)
    }
}

pub struct AppState {
    pub auth: AuthCoordinator,
    pub local_history: crate::domain::listening_history::LocalHistoryStore,
    pub netease: NeteaseClient,
    pub resolver: Arc<dyn TrackResolver>,
    pub auth_store: AuthStore,
    pub cache: CacheManager,
    pub state_store: StateStore,
    pub hibernate: HibernateController,
    pub sleep_timer: crate::infra::audio::SleepTimerHandle,
    pub audio: NativeAudioEngine,
    pub smtc: Arc<crate::infra::smtc::SmtcController>,
    pub active_resolved_audio: Arc<Mutex<Option<ResolvedAudio>>>,
    pub background: crate::infra::audio::background::Coordinator,
    pub active_track_meta: Mutex<ActiveTrack>,
    pub transport_lock: tokio::sync::Mutex<()>,
    pub active_track_name: Arc<Mutex<Option<String>>>,
    pub last_normal_geometry: Arc<Mutex<Option<WindowGeometry>>>,
    pub settings_write_lock: Arc<tokio::sync::Mutex<()>>,
    pub is_quitting: Arc<AtomicBool>,
}

// -----------------------------------------------------------------------------
// Authentication Commands
// -----------------------------------------------------------------------------

trait LoginStore: Send + 'static {
    fn snapshot(&self) -> Result<Option<String>, String>;
    fn replace(&mut self, cookie: Option<&str>) -> Result<(), String>;
}

impl LoginStore for AuthStore {
    fn snapshot(&self) -> Result<Option<String>, String> {
        // AuthStore::load_cookie conflates read failures with an empty slot.
        // Keep this entry in sync with infra::auth_store until it exposes a fallible read.
        let entry = keyring::Entry::new("com.kray7erld.aria01", "netease_cookie")
            .map_err(|e| e.to_string())?;
        match entry.get_password() {
            Ok(cookie) => Ok(Some(cookie)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    fn replace(&mut self, cookie: Option<&str>) -> Result<(), String> {
        match cookie {
            Some(cookie) => self.save_cookie(cookie),
            None => self.clear_cookie(),
        }
    }
}

impl AuthCoordinator {
    async fn logout(
        &self,
        client: &NeteaseClient,
        hibernate: &HibernateController,
        clear: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Result<(), AppError> {
        let _guard = self.commit_lock.lock().await;
        self.invalidate();
        hibernate.set_cached_profile(None);
        client.clear_cookies().await;
        tokio::task::spawn_blocking(clear)
            .await
            .map_err(|e| AppError::internal("清理登录凭证", e))?
            .map_err(|err| AppError::storage("清理系统密钥链凭证", err))
    }

    async fn commit_login(
        &self,
        flow_gen: u64,
        client: &NeteaseClient,
        hibernate: &HibernateController,
        profile: UserProfile,
        verified_cookies: std::collections::HashMap<String, String>,
        mut store: impl LoginStore,
    ) -> Result<AuthImportResult, AppError> {
        let guard = self.commit(flow_gen).await?;
        let generation = self.generation.clone();
        let client = client.clone();
        let hibernate = hibernate.clone();
        // Keep serialization through rollback even if the IPC future is dropped.
        tokio::task::spawn_blocking(move || {
            let _guard = guard;
            let exported = format_cookie_map(&filter_essential_cookies(&verified_cookies), false);
            let previous = store.snapshot();
            if generation.load(Ordering::SeqCst) != flow_gen {
                return Err(Self::cancelled());
            }
            let saved = previous.and_then(|old| store.replace(Some(&exported)).map(|()| old));

            // This CAS decides cancellation vs commit. Never expose tentative
            // cookies or a tentative profile to other requests.
            if generation
                .compare_exchange(
                    flow_gen,
                    flow_gen.wrapping_add(1),
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                )
                .is_err()
            {
                if let Ok(old) = saved {
                    store
                        .replace(old.as_deref())
                        .map_err(|e| AppError::storage("还原系统密钥链凭证", e))?;
                }
                return Err(Self::cancelled());
            }
            let persist_warning = saved.err().map(|err| {
                warn!("Failed persisting login cookie in OS keychain: {err}");
                "系统密钥链写入失败，本次登录仅在当前会话有效，重启后需重新登录".into()
            });
            tokio::runtime::Handle::current()
                .block_on(client.apply_verified_cookies(verified_cookies));
            hibernate.set_cached_profile(Some(profile.clone()));
            Ok(AuthImportResult {
                profile,
                persist_warning,
            })
        })
        .await
        .map_err(|e| AppError::internal("提交登录凭证", e))?
    }
}

impl AppState {
    async fn commit_login(
        &self,
        flow_gen: u64,
        profile: UserProfile,
        cookies: std::collections::HashMap<String, String>,
    ) -> Result<AuthImportResult, AppError> {
        let store = self.auth_store.clone();
        self.auth
            .commit_login(
                flow_gen,
                &self.netease,
                &self.hibernate,
                profile,
                cookies,
                store,
            )
            .await
    }
}

#[tauri::command]
pub fn auth_cancel_flow(state: State<'_, AppState>) {
    state.auth.invalidate();
}

#[tauri::command]
pub async fn auth_get_account(state: State<'_, AppState>) -> Result<Option<UserProfile>, AppError> {
    let flow_gen = {
        let _guard = state.auth.commit_lock.lock().await;
        state.auth.current()
    };
    let profile = state
        .netease
        .get_account_info()
        .await
        .map_err(AppError::from)?;
    let _guard = state.auth.commit(flow_gen).await?;
    state.hibernate.set_cached_profile(profile.clone());
    Ok(profile)
}

#[tauri::command]
pub async fn auth_web_login_open(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let flow = state.auth.invalidate();
    state.auth.web_generation.store(flow, Ordering::SeqCst);
    open_or_focus_web_login_window(&app)
}

#[tauri::command]
pub async fn auth_web_login_check(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<WebLoginCheckResult, AppError> {
    // A poll dispatched before close must not adopt the cancellation generation.
    let flow_gen = state.auth.web_generation.load(Ordering::SeqCst);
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
            let result = state
                .commit_login(flow_gen, profile, verified_cookies)
                .await?;
            let _ = win.close();
            if let Some(main_win) = app.get_webview_window("main") {
                let _ = main_win.set_focus();
            }

            Ok(WebLoginCheckResult {
                status: "authenticated".into(),
                result: Some(result),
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
pub async fn auth_web_login_close(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    state.auth.invalidate();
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
    let flow_gen = state.auth.invalidate();
    let trimmed = cookie.trim();
    if trimmed.is_empty() {
        return Err(AppError::invalid_input("Cookie 不能为空"));
    }

    match state.netease.verify_cookie_string(trimmed).await {
        Ok(Some((profile, verified_cookies))) => {
            state
                .commit_login(flow_gen, profile, verified_cookies)
                .await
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
    let store = state.auth_store.clone();
    state
        .auth
        .logout(&state.netease, &state.hibernate, move || {
            store.clear_cookie()
        })
        .await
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
    let playlists = state
        .netease
        .get_user_playlists(uid)
        .await
        .map_err(AppError::from)?;
    if state
        .hibernate
        .cached_profile()
        .is_some_and(|p| p.user_id == uid)
    {
        let liked_id = playlists.iter().find(|p| p.is_liked_playlist).map(|p| p.id);
        state.hibernate.set_liked_playlist_id(uid, liked_id);
    }
    Ok(playlists)
}

#[tauri::command]
pub async fn netease_playlist_detail(
    state: State<'_, AppState>,
    id: u64,
) -> Result<PlaylistDetail, AppError> {
    let current_uid = state.hibernate.cached_profile().map(|p| p.user_id);
    let liked_playlist_id = current_uid.and_then(|uid| state.hibernate.liked_playlist_id_for(uid));
    state
        .netease
        .get_playlist_detail(id, current_uid, liked_playlist_id)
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
    let guard = state.hibernate.begin_resolve();
    let preferred = quality.unwrap_or_else(|| state.state_store.get_settings().preferred_quality);
    let mut resolved = state
        .resolver
        .resolve(&track, preferred)
        .await
        .map_err(AppError::from)?;
    resolved.metadata.source_name = state.resolver.name().to_string();

    let metadata = resolved.metadata.clone();
    state.cache.register_stream(resolved);
    guard.succeeded();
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
    settings.output_device_id = settings.output_device_id.filter(|id| !id.trim().is_empty());
    settings.audio_cache_limit_mb = clamp_audio_limit_mb(settings.audio_cache_limit_mb);
    settings.cover_cache_limit_mb = clamp_cover_limit_mb(settings.cover_cache_limit_mb);
    settings.eq_preset = match settings.eq_preset.as_str() {
        "vocal" | "bass" | "lateNight" => settings.eq_preset,
        _ => "flat".to_string(),
    };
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

    audio_set_gapless_enabled(state.clone(), sanitized.gapless_enabled).await?;
    if sanitized.output_device_id != prev_settings.output_device_id {
        audio_set_output_device(state.clone(), sanitized.output_device_id.clone()).await?;
    }

    let cache = state.cache.clone();
    let cover_mb = sanitized.cover_cache_limit_mb;
    let audio_mb = sanitized.audio_cache_limit_mb;
    tokio::task::spawn_blocking(move || {
        cache.set_limits(cover_mb, audio_mb);
    })
    .await
    .map_err(|e| AppError::internal("应用缓存容量上限", e))?;

    evaluate_idle_hibernate(&app);
    Ok(sanitized)
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPathsInfo {
    pub state_config_path: String,
    pub audio_cache_dir: String,
    pub cover_cache_dir: String,
}

#[tauri::command]
pub async fn app_get_paths(state: State<'_, AppState>) -> Result<AppPathsInfo, AppError> {
    Ok(AppPathsInfo {
        state_config_path: state.state_store.path().to_string_lossy().into_owned(),
        audio_cache_dir: state.cache.audio_dir().to_string_lossy().into_owned(),
        cover_cache_dir: state.cache.covers_dir().to_string_lossy().into_owned(),
    })
}

#[tauri::command]
pub async fn session_load(state: State<'_, AppState>) -> Result<PlaybackSnapshot, AppError> {
    state.background.flush().await;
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
pub async fn session_save_hibernate(
    state: State<'_, AppState>,
    snapshot: HibernateSnapshot,
) -> Result<(), AppError> {
    state.hibernate.save_snapshot(snapshot);
    Ok(())
}

#[tauri::command]
pub async fn session_consume_wakeup(state: State<'_, AppState>) -> Result<WakeupPayload, AppError> {
    state.background.consume_wakeup(&state).await
}

#[tauri::command]
pub fn app_main_ready(app: AppHandle, state: State<'_, AppState>) -> Result<(), AppError> {
    if app.get_webview_window(MAIN_WINDOW_LABEL).is_none() || state.hibernate.is_hibernated() {
        return Ok(());
    }
    state.background.finish_adoption(&app);
    handle_main_ready(&app);
    Ok(())
}

#[tauri::command]
pub async fn check_app_update(
    app: AppHandle,
) -> Result<crate::domain::updater::AppUpdateInfo, AppError> {
    let current_ver = app.package_info().version.to_string();
    crate::domain::updater::check_app_update(&current_ver).await
}

#[tauri::command]
pub fn open_release_url(url: String) -> Result<(), AppError> {
    let normalized = crate::domain::updater::normalize_allowed_release_url(&url)
        .ok_or_else(|| AppError::invalid_input("仅允许打开官方 GitHub Release 页面"))?;
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", &normalized])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|err| AppError::internal("打开浏览器", err))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&normalized)
            .spawn()
            .map_err(|err| AppError::internal("打开浏览器", err))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&normalized)
            .spawn()
            .map_err(|err| AppError::internal("打开浏览器", err))?;
        Ok(())
    }
}

#[cfg(test)]
mod auth_tests {
    use super::*;

    #[derive(Default)]
    struct TestStore {
        cookie: Arc<Mutex<Option<String>>>,
        pause: Option<(
            tokio::sync::oneshot::Sender<()>,
            std::sync::mpsc::Receiver<()>,
        )>,
    }

    impl LoginStore for TestStore {
        fn snapshot(&self) -> Result<Option<String>, String> {
            Ok(self.cookie.lock().unwrap().clone())
        }

        fn replace(&mut self, cookie: Option<&str>) -> Result<(), String> {
            *self.cookie.lock().unwrap() = cookie.map(str::to_owned);
            if let Some((written, resume)) = self.pause.take() {
                written.send(()).unwrap();
                resume
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .unwrap();
            }
            Ok(())
        }
    }

    fn profile(id: u64) -> UserProfile {
        UserProfile {
            user_id: id,
            nickname: format!("user{id}"),
            avatar_url: String::new(),
            vip_type: 0,
        }
    }

    #[tokio::test]
    async fn cancel_during_save_preserves_previous_session_or_logged_out_state() {
        for old in [None, Some("MUSIC_U=old".to_owned())] {
            let auth = AuthCoordinator::default();
            let client = NeteaseClient::new(false, old.clone(), None).unwrap();
            let hibernate = HibernateController::new();
            let old_id = old.as_ref().map(|_| 1);
            hibernate.set_cached_profile(old_id.map(profile));
            let cookie = Arc::new(Mutex::new(old.clone()));
            let (written, pending) = tokio::sync::oneshot::channel();
            let (resume, wait) = std::sync::mpsc::channel();
            let login = auth.commit_login(
                auth.invalidate(),
                &client,
                &hibernate,
                profile(2),
                [("MUSIC_U".into(), "new".into())].into(),
                TestStore {
                    cookie: cookie.clone(),
                    pause: Some((written, wait)),
                },
            );
            let cancel = async {
                pending.await.unwrap();
                assert_eq!(cookie.lock().unwrap().as_deref(), Some("MUSIC_U=new"));
                assert_eq!(client.has_session().await, old.is_some());
                assert_eq!(hibernate.cached_profile().map(|p| p.user_id), old_id);
                auth.invalidate();
                resume.send(()).unwrap();
            };
            let (result, ()) = tokio::join!(login, cancel);
            assert_eq!(result.unwrap_err().code, ErrorCode::AuthRequired);
            assert_eq!(*cookie.lock().unwrap(), old);
            assert_eq!(client.has_session().await, old.is_some());
            assert_eq!(hibernate.cached_profile().map(|p| p.user_id), old_id);
        }
    }

    #[tokio::test]
    async fn late_verification_cannot_replace_new_login_or_undo_logout() {
        let auth = AuthCoordinator::default();
        let client = NeteaseClient::new(false, None, None).unwrap();
        let hibernate = HibernateController::new();
        let keychain = Arc::new(Mutex::new(None));
        let login = |flow, id| {
            let saved = keychain.clone();
            auth.commit_login(
                flow,
                &client,
                &hibernate,
                profile(id),
                [("MUSIC_U".into(), format!("account{id}"))].into(),
                TestStore {
                    cookie: saved,
                    pause: None,
                },
            )
        };
        let slow_a = login(auth.invalidate(), 1);
        login(auth.invalidate(), 2).await.unwrap();
        assert_eq!(slow_a.await.unwrap_err().code, ErrorCode::AuthRequired);
        assert!(client.has_session().await);
        assert_eq!(
            keychain.lock().unwrap().as_deref(),
            Some("MUSIC_U=account2")
        );
        assert_eq!(hibernate.cached_profile().unwrap().user_id, 2);

        let cancelled = login(auth.current(), 1);
        auth.invalidate();
        assert_eq!(cancelled.await.unwrap_err().code, ErrorCode::AuthRequired);
        assert_eq!(hibernate.cached_profile().unwrap().user_id, 2);
        let slow_a = login(auth.current(), 1);
        let saved = keychain.clone();
        auth.logout(&client, &hibernate, move || {
            *saved.lock().unwrap() = None;
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(slow_a.await.unwrap_err().code, ErrorCode::AuthRequired);
        assert!(!client.has_session().await);
        assert!(keychain.lock().unwrap().is_none());
        assert!(hibernate.cached_profile().is_none());
    }
}
