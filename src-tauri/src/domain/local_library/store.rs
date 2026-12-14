use super::models::*;
use crate::{
    error::{AppError, ErrorCode},
    infra::atomic_json::write_json_atomic,
    netease::models::{AlbumSummary, Track},
};
use std::{
    collections::HashSet,
    fs,
    io::ErrorKind,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone)]
pub struct LocalLibraryStore {
    path: PathBuf,
    state: Arc<RwLock<LocalLibrarySnapshot>>,
    writer: Arc<Mutex<()>>,
    writable: bool,
    // Keep a push/import exclusive, including while waiting on the network.
    gate: Arc<tokio::sync::RwLock<()>>,
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub(super) fn validate(name: &str, description: &str) -> Result<(), AppError> {
    if name.trim().is_empty() || name.trim().chars().count() > 80 {
        return Err(AppError::invalid_input("歌单名称须为 1 至 80 个字符"));
    }
    if description.trim().chars().count() > 500 {
        return Err(AppError::invalid_input("歌单简介不能超过 500 个字符"));
    }
    Ok(())
}
pub(super) fn find<'a>(
    s: &'a mut LocalLibrarySnapshot,
    id: &str,
) -> Result<&'a mut LocalPlaylist, AppError> {
    s.playlists
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| AppError::invalid_input("找不到本地歌单"))
}
fn busy() -> AppError {
    AppError::new(ErrorCode::Storage, "曲库正在写入或同步，请稍后重试")
}

impl LocalLibraryStore {
    pub fn load(dir: PathBuf) -> Self {
        let path = dir.join("local_library.json");
        let mut writable = true;
        let snapshot = match fs::create_dir_all(&dir).and_then(|_| fs::read(&path)) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(s) => s,
                Err(err) => {
                    tracing::warn!("Invalid local library: {err}");
                    let backup = path.with_extension("json.corrupt");
                    writable = fs::copy(&path, backup).is_ok();
                    LocalLibrarySnapshot {
                        album_recovery_pending: true,
                        ..Default::default()
                    }
                }
            },
            Err(e) => {
                if e.kind() != ErrorKind::NotFound {
                    tracing::warn!("Cannot read library: {e}");
                    writable = false
                }
                LocalLibrarySnapshot::default()
            }
        };
        Self {
            path,
            state: Arc::new(RwLock::new(snapshot)),
            writer: Arc::default(),
            gate: Arc::default(),
            writable,
        }
    }

    pub(super) fn check_push(&self, options: &SyncOptions) -> Result<(), AppError> {
        self.check_writable()?;
        let recovering = self.snapshot()?.album_recovery_pending;
        if options.remove_cloud_extras && options.sync_albums && recovering {
            return Err(AppError::new(
                ErrorCode::Storage,
                "曲库损坏，已备份。请先从云端导入专辑，再同步删除项",
            ));
        }
        Ok(())
    }

    fn check_writable(&self) -> Result<(), AppError> {
        if !self.writable {
            return Err(AppError::new(
                ErrorCode::Storage,
                "本地曲库读取或备份失败，已禁止写入",
            ));
        }
        Ok(())
    }
    pub(super) fn exclusive(&self) -> Result<tokio::sync::RwLockWriteGuard<'_, ()>, AppError> {
        self.check_writable()?;
        self.gate.try_write().map_err(|_| busy())
    }
    pub fn snapshot(&self) -> Result<LocalLibrarySnapshot, AppError> {
        self.state
            .read()
            .map(|s| s.clone())
            .map_err(|e| AppError::storage("读取曲库", e))
    }
    pub async fn local_write<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Self) -> Result<T, AppError> + Send + 'static,
    ) -> Result<T, AppError> {
        let store = self.clone();
        let permit = self.gate.clone().try_read_owned().map_err(|_| busy())?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            f(&store)
        })
        .await
        .map_err(|e| AppError::internal("写入曲库", e))?
    }
    pub(super) async fn commit<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut LocalLibrarySnapshot) -> Result<T, AppError> + Send + 'static,
    ) -> Result<T, AppError> {
        let store = self.clone();
        tokio::task::spawn_blocking(move || store.change(f))
            .await
            .map_err(|e| AppError::internal("保存曲库", e))?
    }
    fn change<T>(
        &self,
        f: impl FnOnce(&mut LocalLibrarySnapshot) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        self.check_writable()?;
        let _writer = self
            .writer
            .lock()
            .map_err(|e| AppError::storage("锁定曲库", e))?;
        let mut next = self.snapshot()?;
        let result = f(&mut next)?;
        write_json_atomic(&self.path, &next).map_err(|e| AppError::storage("保存曲库", e))?;
        *self
            .state
            .write()
            .map_err(|e| AppError::storage("更新曲库", e))? = next;
        Ok(result)
    }
    pub fn create_playlist(
        &self,
        name: String,
        description: Option<String>,
    ) -> Result<LocalPlaylist, AppError> {
        let description = description.unwrap_or_default();
        validate(&name, &description)?;
        let p = LocalPlaylist::new(name.trim().into(), description.trim().into(), now());
        self.change(|s| {
            s.playlists.insert(0, p.clone());
            Ok(p)
        })
    }
    fn edit(
        &self,
        id: &str,
        f: impl FnOnce(&mut LocalPlaylist) -> Result<bool, AppError>,
    ) -> Result<LocalPlaylist, AppError> {
        self.change(|s| {
            let p = find(s, id)?;
            if f(p)? {
                p.dirty = true;
                p.updated_at = now()
            }
            Ok(p.clone())
        })
    }
    pub fn update_playlist(
        &self,
        id: &str,
        name: String,
        description: Option<String>,
    ) -> Result<LocalPlaylist, AppError> {
        self.edit(id, |p| {
            let name = name.trim();
            let desc = description
                .as_deref()
                .map(str::trim)
                .unwrap_or(&p.description);
            validate(name, desc)?;
            let changed = p.name != name || p.description != desc;
            p.name = name.into();
            p.description = desc.into();
            Ok(changed)
        })
    }
    pub fn delete_playlist(&self, id: &str) -> Result<LocalLibrarySnapshot, AppError> {
        self.change(|s| {
            find(s, id)?;
            s.playlists.retain(|p| p.id != id);
            Ok(s.clone())
        })
    }
    pub fn add_tracks(&self, id: &str, tracks: Vec<Track>) -> Result<LocalPlaylist, AppError> {
        if tracks.iter().any(|t| t.id == 0) {
            return Err(AppError::invalid_input("曲目 ID 无效"));
        }
        self.edit(id, |p| {
            let mut seen: HashSet<_> = p.tracks.iter().map(|t| t.id).collect();
            let before = p.tracks.len();
            p.tracks
                .extend(tracks.into_iter().filter(|t| seen.insert(t.id)));
            if p.cover_url.is_empty() {
                if let Some(t) = p.tracks.iter().find(|t| !t.cover_url.is_empty()) {
                    p.cover_url = t.cover_url.clone()
                }
            }
            Ok(before != p.tracks.len())
        })
    }
    pub fn remove_tracks(&self, id: &str, ids: Vec<u64>) -> Result<LocalPlaylist, AppError> {
        let ids: HashSet<_> = ids.into_iter().collect();
        if ids.contains(&0) {
            return Err(AppError::invalid_input("曲目 ID 无效"));
        }
        self.edit(id, |p| {
            let before = p.tracks.len();
            p.tracks.retain(|t| !ids.contains(&t.id));
            Ok(before != p.tracks.len())
        })
    }
    pub fn toggle_album(
        &self,
        album: AlbumSummary,
    ) -> Result<(bool, LocalLibrarySnapshot), AppError> {
        if album.id == 0 {
            return Err(AppError::invalid_input("专辑 ID 无效"));
        }
        self.change(|s| {
            let saved = if let Some(i) = s.albums.iter().position(|a| a.album.id == album.id) {
                s.albums.remove(i);
                false
            } else {
                s.albums.insert(
                    0,
                    LocalAlbum {
                        album,
                        added_at: now(),
                        synced_to_cloud: false,
                    },
                );
                true
            };
            Ok((saved, s.clone()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netease::models::{AlbumRef, QualityLevel};
    fn dir() -> PathBuf {
        std::env::temp_dir().join(format!("aria-library-{}", rand::random::<u64>()))
    }
    fn track(id: u64, cover: &str) -> Track {
        Track {
            id,
            name: "song".into(),
            artists: vec![],
            album: AlbumRef {
                id: 1,
                name: "album".into(),
                cover_url: String::new(),
            },
            duration_ms: 1,
            cover_url: cover.into(),
            playable: true,
            is_vip: false,
            max_quality: QualityLevel::default(),
        }
    }
    #[test]
    fn crud_and_reload() {
        let dir = dir();
        let store = LocalLibraryStore::load(dir.clone());
        let p = store
            .create_playlist(" 名 ".into(), Some(" 说明 ".into()))
            .unwrap();
        assert_eq!(p.name, "名");
        assert_eq!(p.id.len(), 19);
        assert!(p.id.starts_with("lp_") && hex::decode(&p.id[3..]).is_ok());
        assert!(p.dirty && p.cloud_playlist_id.is_none());
        let id = &p.id;
        let p = store.update_playlist(id, "新".into(), None).unwrap();
        assert_eq!(p.description, "说明");
        let p = store
            .add_tracks(
                id,
                vec![track(1, ""), track(2, "cover"), track(2, "ignored")],
            )
            .unwrap();
        assert_eq!(p.cover_url, "cover");
        assert_eq!(p.tracks.len(), 2);
        store
            .add_tracks(id, vec![track(1, ""), track(3, "other")])
            .unwrap();
        let p = store.remove_tracks(id, vec![1, 1]).unwrap();
        assert_eq!(
            p.tracks.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![2, 3]
        );
        let reloaded = LocalLibraryStore::load(dir.clone());
        assert_eq!(reloaded.snapshot().unwrap().playlists[0].name, "新");
        assert!(reloaded.delete_playlist(id).unwrap().playlists.is_empty());
        assert!(reloaded.delete_playlist(id).is_err());
        fs::remove_dir_all(dir).unwrap()
    }

    #[test]
    fn validation_counts_characters() {
        let dir = dir();
        let store = LocalLibraryStore::load(dir.clone());
        for name in ["  ".into(), "曲".repeat(81)] {
            assert_eq!(
                store.create_playlist(name, None).unwrap_err().code,
                ErrorCode::InvalidInput
            )
        }
        let p = store
            .create_playlist("曲".repeat(80), Some("简".repeat(500)))
            .unwrap();
        assert!(store
            .update_playlist(&p.id, "曲".into(), Some("简".repeat(501)))
            .is_err());
        assert!(store.update_playlist("missing", "曲".into(), None).is_err());
        assert!(store.add_tracks("missing", vec![]).is_err());
        assert!(store.remove_tracks("missing", vec![]).is_err());
        assert!(store.add_tracks(&p.id, vec![track(0, "")]).is_err());
        fs::remove_dir_all(dir).unwrap()
    }

    #[test]
    fn album_toggle_and_rollback() {
        let dir = dir();
        let store = LocalLibraryStore::load(dir.clone());
        let album = AlbumSummary {
            id: 1,
            name: "a".into(),
            cover_url: String::new(),
            artist_name: String::new(),
            publish_time: 0,
            size: 1,
        };
        assert!(store.toggle_album(album.clone()).unwrap().0);
        let (_, s) = store
            .toggle_album(AlbumSummary {
                id: 2,
                ..album.clone()
            })
            .unwrap();
        assert_eq!(s.albums[0].album.id, 2);
        assert!(!store.toggle_album(album).unwrap().0);
        fs::remove_dir_all(&dir).unwrap();
        assert!(store.create_playlist("a".into(), None).is_err());
        assert!(store.snapshot().unwrap().playlists.is_empty());
    }

    #[test]
    fn corrupt_library_cannot_clear_cloud_albums() {
        let dir = dir();
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("local_library.json"), b"broken").unwrap();
        let store = LocalLibraryStore::load(dir.clone());
        let mut opts: SyncOptions = serde_json::from_str("{}").unwrap();
        assert!(store.check_push(&opts).is_ok());
        opts.remove_cloud_extras = true;
        assert!(store.check_push(&opts).is_err());
        // Recovery flag must survive writing a playlist and reloading the store
        store.create_playlist("after-corrupt".into(), None).unwrap();
        let reloaded = LocalLibraryStore::load(dir.clone());
        assert!(reloaded.check_push(&opts).is_err());
        reloaded
            .change(|s| {
                s.album_recovery_pending = false;
                Ok(())
            })
            .unwrap();
        assert!(reloaded.check_push(&opts).is_ok());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn corrupt_backup_and_read_only_protection() {
        let dir = dir();
        fs::create_dir(&dir).unwrap();
        let path = dir.join("local_library.json");
        let backup = path.with_extension("json.corrupt");
        fs::write(&path, b"bad").unwrap();
        let store = LocalLibraryStore::load(dir.clone());
        assert_eq!(fs::read(&backup).unwrap(), b"bad");
        store.create_playlist("x".into(), None).unwrap();
        fs::remove_file(&backup).unwrap();
        fs::create_dir(&backup).unwrap();
        fs::write(&path, b"broken").unwrap();
        let store = LocalLibraryStore::load(dir.clone());
        assert_eq!(
            store.create_playlist("x".into(), None).unwrap_err().code,
            ErrorCode::Storage
        );
        assert_eq!(fs::read(&path).unwrap(), b"broken");
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let store = LocalLibraryStore::load(dir.clone());
        assert!(!store.writable);
        assert!(store.exclusive().is_err());
        fs::remove_dir_all(dir).unwrap()
    }

    #[tokio::test]
    async fn exclusive_sync_and_concurrent_writes() {
        let dir = dir();
        let store = LocalLibraryStore::load(dir.clone());
        {
            let _guard = store.exclusive().unwrap();
            assert!(store.exclusive().is_err());
            assert!(store
                .local_write(|s| s.create_playlist("blocked".into(), None))
                .await
                .is_err());
        }
        let (a, b) = tokio::join!(
            store.local_write(|s| s.create_playlist("first".into(), None)),
            store.local_write(|s| s.create_playlist("second".into(), None))
        );
        assert_ne!(a.unwrap().id, b.unwrap().id);
        assert_eq!(
            LocalLibraryStore::load(dir.clone())
                .snapshot()
                .unwrap()
                .playlists
                .len(),
            2
        );
        fs::remove_dir_all(dir).unwrap()
    }
}
