use super::AppState;
use crate::{
    domain::local_library::*,
    error::AppError,
    netease::models::{AlbumSummary, Track},
};
use tauri::State;
#[tauri::command]
pub async fn local_library_get(
    state: State<'_, AppState>,
) -> Result<LocalLibrarySnapshot, AppError> {
    state.local_library.snapshot()
}

#[tauri::command]
pub async fn local_playlist_create(
    state: State<'_, AppState>,
    name: String,
    description: Option<String>,
) -> Result<LocalPlaylist, AppError> {
    state
        .local_library
        .local_write(move |store| store.create_playlist(name, description))
        .await
}

#[tauri::command]
pub async fn local_playlist_update(
    state: State<'_, AppState>,
    id: String,
    name: String,
    description: Option<String>,
) -> Result<LocalPlaylist, AppError> {
    state
        .local_library
        .local_write(move |store| store.update_playlist(&id, name, description))
        .await
}

#[tauri::command]
pub async fn local_playlist_delete(
    state: State<'_, AppState>,
    id: String,
) -> Result<LocalLibrarySnapshot, AppError> {
    state
        .local_library
        .local_write(move |store| store.delete_playlist(&id))
        .await
}

#[tauri::command]
pub async fn local_playlist_add_tracks(
    state: State<'_, AppState>,
    id: String,
    tracks: Vec<Track>,
) -> Result<LocalPlaylist, AppError> {
    state
        .local_library
        .local_write(move |store| store.add_tracks(&id, tracks))
        .await
}

#[tauri::command]
pub async fn local_playlist_remove_tracks(
    state: State<'_, AppState>,
    id: String,
    track_ids: Vec<u64>,
) -> Result<LocalPlaylist, AppError> {
    state
        .local_library
        .local_write(move |store| store.remove_tracks(&id, track_ids))
        .await
}

#[tauri::command]
pub async fn local_album_toggle(
    state: State<'_, AppState>,
    album: AlbumSummary,
) -> Result<LocalAlbumToggleResult, AppError> {
    state
        .local_library
        .local_write(move |store| {
            store
                .toggle_album(album)
                .map(|(saved, snapshot)| LocalAlbumToggleResult { saved, snapshot })
        })
        .await
}

#[tauri::command]
pub async fn local_library_sync_preview(
    state: State<'_, AppState>,
    uid: u64,
    options: SyncOptions,
) -> Result<SyncPreview, AppError> {
    preview_sync(&state.netease, &state.local_library, uid, options).await
}

#[tauri::command]
pub async fn local_library_sync_push(
    state: State<'_, AppState>,
    uid: u64,
    options: SyncOptions,
) -> Result<SyncReport, AppError> {
    execute_sync(&state.netease, &state.local_library, uid, options).await
}

#[tauri::command]
pub async fn local_library_import_from_cloud(
    state: State<'_, AppState>,
    uid: u64,
) -> Result<CloudImportReport, AppError> {
    import_from_cloud(&state.netease, &state.local_library, uid).await
}
