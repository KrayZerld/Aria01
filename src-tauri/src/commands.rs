use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use tauri::{
    AppHandle, Manager, Monitor, PhysicalPosition, State, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};
use tracing::warn;

use crate::error::{AppError, ErrorCode};
use crate::infra::auth_store::AuthStore;
use crate::infra::cache::{
    clamp_audio_limit_mb, clamp_cover_limit_mb, CacheManager, CacheStats,
};
use crate::infra::media_controls::{MediaControlsManager, MediaMetadataInput, MediaPlaybackInput};
use crate::infra::state_store::{AppSettings, PlaybackSnapshot, StateStore, WindowGeometry};
use crate::netease::client::NeteaseClient;
use crate::netease::models::{
    AlbumDetail, AlbumSummary, ArtistDetail, AuthImportResult, LyricLine, PlaylistDetail,
    PlaylistSummary, QualityLevel, ResolvedAudio, SearchResult, Track, UserProfile,
    WebLoginCheckResult,
};
use crate::netease::resolver::TrackResolver;

pub const WEB_LOGIN_WINDOW_LABEL: &str = "netease-login";
const NETEASE_WEB_LOGIN_URL: &str = "https://music.163.com/";
const WEB_LOGIN_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const LOGIN_TARGET_WIDTH: f64 = 1220.0;
const LOGIN_TARGET_HEIGHT: f64 = 780.0;
const LOGIN_MIN_WIDTH: f64 = 960.0;
const LOGIN_MIN_HEIGHT: f64 = 640.0;
const LOGIN_WORK_AREA_RATIO: f64 = 0.92;
const LOGIN_DECOR_WIDTH_ALLOWANCE: f64 = 16.0;
const LOGIN_DECOR_HEIGHT_ALLOWANCE: f64 = 40.0;

pub struct AppState {
    pub netease: NeteaseClient,
    pub resolver: Arc<dyn TrackResolver>,
    pub auth_store: AuthStore,
    pub cache: CacheManager,
    pub state_store: StateStore,
    pub media_controls: MediaControlsManager,
    pub last_normal_geometry: Arc<Mutex<Option<WindowGeometry>>>,
    pub is_quitting: Arc<AtomicBool>,
}

// -----------------------------------------------------------------------------
// Authentication Commands
// -----------------------------------------------------------------------------

#[tauri::command]
pub async fn auth_get_account(state: State<'_, AppState>) -> Result<Option<UserProfile>, AppError> {
    state.netease.get_account_info().await.map_err(AppError::from)
}

fn compute_login_window_logical_size(
    work_area_w: u32,
    work_area_h: u32,
    scale_factor: f64,
) -> (f64, f64, f64, f64) {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let avail_w = (work_area_w as f64) / scale;
    let avail_h = (work_area_h as f64) / scale;

    let max_inner_w = (avail_w * LOGIN_WORK_AREA_RATIO - LOGIN_DECOR_WIDTH_ALLOWANCE).max(320.0);
    let max_inner_h = (avail_h * LOGIN_WORK_AREA_RATIO - LOGIN_DECOR_HEIGHT_ALLOWANCE).max(320.0);

    let width = LOGIN_TARGET_WIDTH.min(max_inner_w).round();
    let height = LOGIN_TARGET_HEIGHT.min(max_inner_h).round();
    let min_width = LOGIN_MIN_WIDTH.min(width).round();
    let min_height = LOGIN_MIN_HEIGHT.min(height).round();
    (width, height, min_width, min_height)
}

#[derive(Clone, Copy)]
struct PhysicalWindowRect {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

fn compute_centered_clamped_position(
    work_area: PhysicalWindowRect,
    anchor: Option<PhysicalWindowRect>,
    win_w: u32,
    win_h: u32,
) -> (i32, i32) {
    let target = match anchor {
        Some(a) if a.width > 0 && a.height > 0 => a,
        _ => work_area,
    };

    let desired_x = (target.x as i64) + (target.width as i64 - win_w as i64) / 2;
    let desired_y = (target.y as i64) + (target.height as i64 - win_h as i64) / 2;

    let wx = work_area.x as i64;
    let wy = work_area.y as i64;
    let max_x = wx + (work_area.width as i64 - win_w as i64).max(0);
    let max_y = wy + (work_area.height as i64 - win_h as i64).max(0);

    (
        desired_x.clamp(wx, max_x) as i32,
        desired_y.clamp(wy, max_y) as i32,
    )
}

fn is_window_center_in_any_work_area(
    monitors: &[Monitor],
    pos_x: i32,
    pos_y: i32,
    win_w: u32,
    win_h: u32,
) -> bool {
    if monitors.is_empty() {
        return true;
    }
    let center_x = (pos_x as i64) + (win_w as i64) / 2;
    let center_y = (pos_y as i64) + (win_h as i64) / 2;
    monitors.iter().any(|m| {
        let wa = m.work_area();
        let left = wa.position.x as i64;
        let top = wa.position.y as i64;
        let right = left + wa.size.width as i64;
        let bottom = top + wa.size.height as i64;
        center_x >= left && center_x <= right && center_y >= top && center_y <= bottom
    })
}

fn resolve_target_monitor_and_anchor(
    app: &AppHandle,
) -> (Option<Monitor>, Option<PhysicalWindowRect>) {
    if let Some(main_win) = app.get_webview_window("main") {
        let monitor = main_win
            .current_monitor()
            .ok()
            .flatten()
            .or_else(|| main_win.primary_monitor().ok().flatten());

        let visible = main_win.is_visible().unwrap_or(false);
        let minimized = main_win.is_minimized().unwrap_or(false);
        let anchor = if visible && !minimized {
            match (main_win.outer_position(), main_win.outer_size()) {
                (Ok(pos), Ok(size)) if size.width > 0 && size.height > 0 => {
                    Some(PhysicalWindowRect {
                        x: pos.x,
                        y: pos.y,
                        width: size.width,
                        height: size.height,
                    })
                }
                _ => None,
            }
        } else {
            None
        };
        return (monitor, anchor);
    }

    (app.primary_monitor().ok().flatten(), None)
}

fn center_login_window_on_anchor(
    win: &WebviewWindow,
    monitor: Option<&Monitor>,
    anchor: Option<PhysicalWindowRect>,
) {
    let Some(mon) = monitor else {
        let _ = win.center();
        return;
    };
    let wa = mon.work_area();
    if let Ok(outer) = win.outer_size() {
        let work_area = PhysicalWindowRect {
            x: wa.position.x,
            y: wa.position.y,
            width: wa.size.width,
            height: wa.size.height,
        };
        let (x, y) = compute_centered_clamped_position(work_area, anchor, outer.width, outer.height);
        let _ = win.set_position(PhysicalPosition::new(x, y));
    }
}

#[tauri::command]
pub async fn auth_web_login_open(app: AppHandle) -> Result<(), AppError> {
    if let Some(existing) = app.get_webview_window(WEB_LOGIN_WINDOW_LABEL) {
        let _ = existing.unminimize();
        let _ = existing.show();

        // Only re-center if the window center drifted outside every monitor's work area
        if let (Ok(pos), Ok(size), Ok(monitors)) = (
            existing.outer_position(),
            existing.outer_size(),
            existing.available_monitors(),
        ) {
            if !is_window_center_in_any_work_area(&monitors, pos.x, pos.y, size.width, size.height)
            {
                let (monitor, anchor) = resolve_target_monitor_and_anchor(&app);
                center_login_window_on_anchor(&existing, monitor.as_ref(), anchor);
            }
        }

        let _ = existing.set_focus();
        return Ok(());
    }

    let target_url = Url::parse(NETEASE_WEB_LOGIN_URL)
        .map_err(|e| AppError::internal("解析登录页面地址", e))?;

    let (target_monitor, anchor) = resolve_target_monitor_and_anchor(&app);
    let (width, height, min_width, min_height) = match target_monitor.as_ref() {
        Some(mon) => {
            let wa = mon.work_area();
            compute_login_window_logical_size(wa.size.width, wa.size.height, mon.scale_factor())
        }
        None => (
            LOGIN_TARGET_WIDTH,
            LOGIN_TARGET_HEIGHT,
            LOGIN_MIN_WIDTH,
            LOGIN_MIN_HEIGHT,
        ),
    };

    let win = WebviewWindowBuilder::new(
        &app,
        WEB_LOGIN_WINDOW_LABEL,
        WebviewUrl::External(target_url),
    )
    .title("登录网易云音乐 — Aria01")
    .inner_size(width, height)
    .min_inner_size(min_width, min_height)
    .visible(false)
    .decorations(true)
    .incognito(true)
    .user_agent(WEB_LOGIN_UA)
    .build()
    .map_err(|e| AppError::internal("打开官方登录窗口", e))?;

    // Two-pass placement handles mixed-DPI multi-monitor transitions cleanly before reveal
    center_login_window_on_anchor(&win, target_monitor.as_ref(), anchor);
    center_login_window_on_anchor(&win, target_monitor.as_ref(), anchor);

    let _ = win.show();
    let _ = win.set_focus();

    Ok(())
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

    let target_url = Url::parse(NETEASE_WEB_LOGIN_URL)
        .map_err(|e| AppError::internal("解析登录页面地址", e))?;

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
        .filter(|c| !c.name().is_empty() && !c.value().is_empty())
        .map(|c| format!("{}={}", c.name(), c.value()))
        .collect::<Vec<_>>()
        .join("; ");

    // Verify candidate cookies without mutating any existing active session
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

    // Verify candidate cookie first so failed imports never clobber an active session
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
    state.netease.get_daily_songs().await.map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_personal_fm(state: State<'_, AppState>) -> Result<Vec<Track>, AppError> {
    state.netease.get_personal_fm().await.map_err(AppError::from)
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
pub async fn netease_liked_ids(
    state: State<'_, AppState>,
    uid: u64,
) -> Result<Vec<u64>, AppError> {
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
pub async fn netease_fm_trash(
    state: State<'_, AppState>,
    track_id: u64,
) -> Result<(), AppError> {
    state
        .netease
        .fm_trash(track_id)
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn netease_scrobble(
    state: State<'_, AppState>,
    track_id: u64,
    source_id: u64,
    played_secs: u64,
) -> Result<(), AppError> {
    state
        .netease
        .scrobble(track_id, source_id, played_secs)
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
pub async fn netease_recent_songs(state: State<'_, AppState>) -> Result<Vec<Track>, AppError> {
    state
        .netease
        .get_recent_songs(100)
        .await
        .map_err(AppError::from)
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
// Audio Resolution, Cache, Settings, Session & System Media Commands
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
    state: State<'_, AppState>,
    target: String,
) -> Result<CacheStats, AppError> {
    let cache = state.cache.clone();
    tokio::task::spawn_blocking(move || {
        cache.clear(&target);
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
    settings
}

#[tauri::command]
pub async fn settings_save(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, AppError> {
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
        let _ = tokio::task::spawn_blocking(move || rollback_store.save_settings(rollback_val)).await;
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
pub async fn media_sync_metadata(
    app: AppHandle,
    state: State<'_, AppState>,
    mut input: MediaMetadataInput,
) -> Result<(), AppError> {
    // Prefer local cached cover file URI for SMTC if already cached on disk (any cached size)
    if let Some(ref cover_url) = input.cover_url {
        if let Some((path, _)) = state.cache.get_cover_any_size(cover_url) {
            input.cover_url = Some(path_to_file_uri(&path));
        }
    }
    state.media_controls.update_metadata(&app, input);
    Ok(())
}

#[tauri::command]
pub async fn media_sync_playback(
    app: AppHandle,
    state: State<'_, AppState>,
    input: MediaPlaybackInput,
) -> Result<(), AppError> {
    state.media_controls.update_playback(&app, input);
    Ok(())
}

fn path_to_file_uri(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    let encoded_segments: Vec<String> = normalized
        .trim_start_matches('/')
        .split('/')
        .enumerate()
        .map(|(idx, seg)| {
            // Preserve Windows drive letter segment like "C:"
            if idx == 0 && seg.len() == 2 && seg.ends_with(':') {
                seg.to_string()
            } else {
                urlencoding::encode(seg).into_owned()
            }
        })
        .collect();
    format!("file:///{}", encoded_segments.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_window_uses_full_target_size_on_large_display() {
        let (w, h, min_w, min_h) = compute_login_window_logical_size(2560, 1392, 1.5);
        assert_eq!((w, h), (1220.0, 780.0));
        assert_eq!((min_w, min_h), (960.0, 640.0));
    }

    #[test]
    fn login_window_scales_down_on_high_dpi_1080p_without_overflow() {
        // 1920x1020 work area @ 150% -> 1280x680 logical
        let (w, h, min_w, min_h) = compute_login_window_logical_size(1920, 1020, 1.5);
        assert!((1100.0..=1220.0).contains(&w));
        assert!(h < 640.0);
        assert!(min_w <= w);
        assert!(min_h <= h);
    }

    #[test]
    fn centers_on_main_window_and_clamps_within_monitor_work_area() {
        // Main window near right-bottom edge of a 1920x1032 work area
        let (x, y) = compute_centered_clamped_position(
            PhysicalWindowRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1032,
            },
            Some(PhysicalWindowRect {
                x: 1200,
                y: 600,
                width: 1180,
                height: 760,
            }),
            1220,
            780,
        );
        assert_eq!(x, 700); // clamped to 1920 - 1220
        assert_eq!(y, 252); // clamped to 1032 - 780

        // Centered main window on a secondary monitor starting at x = -1920
        let (sx, sy) = compute_centered_clamped_position(
            PhysicalWindowRect {
                x: -1920,
                y: 0,
                width: 1920,
                height: 1032,
            },
            Some(PhysicalWindowRect {
                x: -1550,
                y: 136,
                width: 1180,
                height: 760,
            }),
            1220,
            780,
        );
        assert_eq!(sx, -1570);
        assert_eq!(sy, 126);
    }
}
