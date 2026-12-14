use crate::netease::models::{AlbumSummary, Track};
use serde::{Deserialize, Serialize};
fn default_true() -> bool {
    true
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalPlaylist {
    pub id: String,
    pub name: String,
    pub description: String,
    pub cover_url: String,
    pub tracks: Vec<Track>,
    pub created_at: u64,
    pub updated_at: u64,
    pub cloud_playlist_id: Option<u64>,
    #[serde(default)]
    pub cloud_owner_uid: Option<u64>,
    pub last_synced_at: Option<u64>,
    pub dirty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalAlbum {
    pub album: AlbumSummary,
    pub added_at: u64,
    pub synced_to_cloud: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LocalLibrarySnapshot {
    pub playlists: Vec<LocalPlaylist>,
    pub albums: Vec<LocalAlbum>,
    pub last_sync_at: Option<u64>,
    #[serde(default)]
    pub album_recovery_pending: bool,
    #[serde(default)]
    pub album_sync_owner_uid: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncOptions {
    #[serde(default)]
    pub remove_cloud_extras: bool,
    #[serde(default)]
    pub playlist_ids: Option<Vec<String>>,
    #[serde(default = "default_true")]
    pub sync_albums: bool,
    #[serde(default)]
    pub expected_plan_hash: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPlaylistDiff {
    pub local_id: String,
    pub name: String,
    pub cloud_playlist_id: Option<u64>,
    pub will_create: bool,
    pub tracks_to_add: usize,
    pub tracks_to_remove: usize,
    pub meta_changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncPreview {
    pub plan_hash: String,
    pub playlists: Vec<SyncPlaylistDiff>,
    pub albums_to_subscribe: Vec<AlbumSummary>,
    pub albums_to_unsubscribe: Vec<AlbumSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncItemError {
    pub kind: String,
    pub target_id: String,
    pub name: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub created_playlists: usize,
    pub updated_playlists: usize,
    pub added_tracks: usize,
    pub removed_tracks: usize,
    pub subscribed_albums: usize,
    pub unsubscribed_albums: usize,
    pub errors: Vec<SyncItemError>,
    pub snapshot: LocalLibrarySnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CloudImportReport {
    pub imported_playlists: usize,
    pub updated_playlists: usize,
    pub imported_albums: usize,
    pub errors: Vec<SyncItemError>,
    pub snapshot: LocalLibrarySnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalAlbumToggleResult {
    pub saved: bool,
    pub snapshot: LocalLibrarySnapshot,
}

impl LocalPlaylist {
    pub(super) fn new(name: String, description: String, now: u64) -> Self {
        Self {
            id: format!("lp_{}", hex::encode(rand::random::<[u8; 8]>())),
            name,
            description,
            created_at: now,
            updated_at: now,
            dirty: true,
            cloud_playlist_id: None,
            cloud_owner_uid: None,
            last_synced_at: None,
            cover_url: String::new(),
            tracks: Vec::new(),
        }
    }
}
