use std::path::Path;
use std::sync::{Arc, Mutex};

use tauri::{AppHandle, State};
use tracing::warn;

use crate::error::{AppError, ErrorCode};
use crate::infra::auth_store::AuthStore;
use crate::infra::cache::{CacheManager, CacheStats};
use crate::infra::media_controls::{MediaControlsManager, MediaMetadataInput, MediaPlaybackInput};
use crate::infra::state_store::{AppSettings, PlaybackSnapshot, StateStore, WindowGeometry};
use crate::netease::client::NeteaseClient;
use crate::netease::models::{
    AlbumDetail, AlbumSummary, ArtistDetail, AuthImportResult, LyricLine, PlaylistDetail,
    PlaylistSummary, QrCheckResult, QrLoginKey, QualityLevel, ResolvedAudio, SearchResult, Track,
    UserProfile,
};
use crate::netease::resolver::TrackResolver;

pub struct AppState {
    pub netease: NeteaseClient,
    pub resolver: Arc<dyn TrackResolver>,
    pub auth_store: AuthStore,
    pub cache: CacheManager,
    pub state_store: StateStore,
    pub media_controls: MediaControlsManager,
    pub last_normal_geometry: Arc<Mutex<Option<WindowGeometry>>>,
}

// -----------------------------------------------------------------------------
// Authentication Commands
// -----------------------------------------------------------------------------

#[tauri::command]
pub async fn auth_get_account(state: State<'_, AppState>) -> Result<Option<UserProfile>, AppError> {
    state.netease.get_account_info().await.map_err(AppError::from)
}

#[tauri::command]
pub async fn auth_qr_create(state: State<'_, AppState>) -> Result<QrLoginKey, AppError> {
    state.netease.get_qr_key().await.map_err(AppError::from)
}

#[tauri::command]
pub async fn auth_qr_check(
    state: State<'_, AppState>,
    unikey: String,
) -> Result<QrCheckResult, AppError> {
    let mut result = state
        .netease
        .check_qr_login(&unikey)
        .await
        .map_err(AppError::from)?;

    if result.code == 803 {
        let cookie = state.netease.export_cookie_string().await;
        if !cookie.is_empty() {
            let auth_store = state.auth_store.clone();
            let save_res = tokio::task::spawn_blocking(move || auth_store.save_cookie(&cookie))
                .await
                .map_err(|e| format!("后台任务异常: {e}"))
                .and_then(|r| r);
            if let Err(err) = save_res {
                warn!("Failed persisting QR login cookie in OS keychain: {err}");
                result.persist_warning =
                    Some("系统密钥链写入失败，本次登录仅在当前会话有效，重启后需重新登录".into());
            }
        }
    }

    Ok(result)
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

    state
        .netease
        .set_cookie_string(trimmed)
        .await
        .map_err(AppError::from)?;

    match state.netease.get_account_info().await {
        Ok(Some(profile)) => {
            let exported = state.netease.export_cookie_string().await;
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
        Ok(None) => {
            state.netease.clear_cookies().await;
            Err(AppError::new(
                ErrorCode::AuthRequired,
                "Cookie 无效或已过期，请确认包含有效的 MUSIC_U",
            ))
        }
        Err(err) => {
            state.netease.clear_cookies().await;
            Err(AppError::from(err))
        }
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
) -> Result<(), AppError> {
    state
        .netease
        .like_track(track_id, like)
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
    Ok(state.state_store.get_settings())
}

#[tauri::command]
pub async fn settings_save(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, AppError> {
    state
        .netease
        .set_follow_system_proxy(settings.follow_system_proxy)
        .await
        .map_err(AppError::from)?;

    let cache = state.cache.clone();
    let store = state.state_store.clone();
    let settings_for_disk = settings.clone();
    tokio::task::spawn_blocking(move || {
        cache.set_limits(
            settings_for_disk.cover_cache_limit_mb,
            settings_for_disk.audio_cache_limit_mb,
        );
        store.save_settings(settings_for_disk)
    })
    .await
    .map_err(|e| AppError::internal("保存应用设置", e))?
    .map_err(|e| AppError::storage("保存应用设置", e))?;

    Ok(settings)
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
    // Prefer local cached cover file URI for SMTC if already cached on disk
    if let Some(ref cover_url) = input.cover_url {
        if let Some((path, _)) = state.cache.get_cover(cover_url) {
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
