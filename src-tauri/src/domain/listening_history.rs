use crate::{
    error::{AppError, ErrorCode},
    infra::atomic_json::write_json_atomic,
    netease::models::Track,
};
use std::{
    collections::HashSet,
    fs,
    io::ErrorKind,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
};

const LIMIT: usize = 100;
const FILE: &str = "listening_history.json";

#[derive(Clone)]
pub struct LocalHistoryStore {
    path: PathBuf,
    tracks: Arc<RwLock<Vec<Track>>>,
    writer: Arc<Mutex<()>>,
    writable: bool,
}

impl LocalHistoryStore {
    pub fn load(dir: PathBuf) -> Self {
        let path = dir.join(FILE);
        let mut writable = true;
        let tracks = match fs::create_dir_all(dir).and_then(|_| fs::read(&path)) {
            Ok(bytes) => match serde_json::from_slice::<Vec<Track>>(&bytes) {
                Ok(mut tracks) => {
                    let mut seen = HashSet::new();
                    tracks.retain(|t| seen.insert(t.id));
                    tracks.truncate(LIMIT);
                    tracks
                }
                Err(err) => {
                    tracing::warn!("Invalid listening history, starting empty: {err}");
                    if let Err(err) = fs::copy(&path, path.with_extension("json.corrupt")) {
                        tracing::warn!("Cannot back up listening history, disabling writes: {err}");
                        writable = false;
                    }
                    Vec::new()
                }
            },
            Err(err) => {
                if err.kind() != ErrorKind::NotFound {
                    tracing::warn!("Cannot read listening history, disabling writes: {err}");
                    writable = false;
                }
                Vec::new()
            }
        };
        Self {
            path,
            tracks: Arc::new(RwLock::new(tracks)),
            writer: Arc::default(),
            writable,
        }
    }

    pub fn snapshot(&self) -> Result<Vec<Track>, AppError> {
        self.tracks
            .read()
            .map(|tracks| tracks.clone())
            .map_err(|e| AppError::internal("读取听歌历史", e))
    }

    pub fn record(&self, track: Track) -> Result<Vec<Track>, AppError> {
        if !self.writable {
            return Err(AppError::new(
                ErrorCode::Storage,
                "听歌历史读取或备份失败，已禁止写入",
            ));
        }
        // Readers keep seeing the last committed snapshot during disk I/O.
        let _writer = self
            .writer
            .lock()
            .map_err(|e| AppError::internal("锁定听歌历史", e))?;
        let mut next = self.snapshot()?;
        next.retain(|item| item.id != track.id);
        next.insert(0, track);
        next.truncate(LIMIT);
        write_json_atomic(&self.path, &next).map_err(|e| AppError::storage("保存听歌历史", e))?;
        *self
            .tracks
            .write()
            .map_err(|e| AppError::internal("更新听歌历史", e))? = next.clone();
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netease::models::AlbumRef;

    fn directory() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aria-history-{}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    fn track(id: u64) -> Track {
        Track {
            id,
            name: format!("曲目 {id}"),
            artists: vec![],
            album: AlbumRef {
                id: 1,
                name: String::new(),
                cover_url: String::new(),
            },
            duration_ms: 120000,
            cover_url: String::new(),
            playable: true,
            is_vip: false,
            max_quality: Default::default(),
        }
    }

    #[test]
    fn record_and_promote_with_latest_metadata() {
        let dir = directory();
        let store = LocalHistoryStore::load(dir.clone());
        assert!(store.snapshot().unwrap().is_empty());
        assert_eq!(store.record(track(1)).unwrap()[0].id, 1);
        store.record(track(2)).unwrap();
        let mut updated = track(1);
        updated.name = "updated".into();
        let tracks = store.record(updated).unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].name, "updated");
        assert_eq!(tracks[1].id, 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn newest_hundred_survive_restart() {
        let dir = directory();
        let store = LocalHistoryStore::load(dir.clone());
        for id in 1..=101 {
            store.record(track(id)).unwrap();
        }
        let tracks = store.snapshot().unwrap();
        assert!(tracks.iter().map(|t| t.id).eq((2..=101).rev()));
        let restored = LocalHistoryStore::load(dir.clone()).snapshot().unwrap();
        assert_eq!(serde_json::json!(restored), serde_json::json!(tracks));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_history_is_backed_up_before_recovery() {
        let dir = directory();
        fs::write(dir.join(FILE), b"broken").unwrap();
        let store = LocalHistoryStore::load(dir.clone());
        assert!(store.snapshot().unwrap().is_empty());
        store.record(track(1)).unwrap();
        assert_eq!(
            fs::read(dir.join("listening_history.json.corrupt")).unwrap(),
            b"broken"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn concurrent_writers_preserve_all_tracks_and_disk_order() {
        let dir = directory();
        let store = LocalHistoryStore::load(dir.clone());
        std::thread::scope(|scope| {
            for id in 1..=8 {
                let writer = store.clone();
                scope.spawn(move || writer.record(track(id)).unwrap());
            }
        });
        let tracks = store.snapshot().unwrap();
        let restored = LocalHistoryStore::load(dir.clone()).snapshot().unwrap();
        assert_eq!(serde_json::json!(restored), serde_json::json!(tracks));
        let mut ids: Vec<_> = tracks.iter().map(|t| t.id).collect();
        ids.sort_unstable();
        assert!(ids.into_iter().eq(1..=8));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_backup_preserves_original_file() {
        let dir = directory();
        fs::write(dir.join(FILE), b"broken").unwrap();
        fs::create_dir(dir.join("listening_history.json.corrupt")).unwrap();
        let store = LocalHistoryStore::load(dir.clone());
        assert!(store.snapshot().unwrap().is_empty());
        assert!(store.record(track(1)).is_err());
        assert_eq!(fs::read(dir.join(FILE)).unwrap(), b"broken");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_write_does_not_publish_changes() {
        let dir = directory();
        let store = LocalHistoryStore::load(dir.clone());
        fs::create_dir(dir.join(FILE)).unwrap();
        assert!(store.record(track(1)).is_err());
        assert!(store.snapshot().unwrap().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }
}
