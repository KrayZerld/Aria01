use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::warn;

use crate::netease::models::ResolvedTrackSource;

const MAX_REGISTERED_STREAMS: usize = 128;
const STREAM_TTL: Duration = Duration::from_secs(15 * 60);

static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheEntryMeta {
    pub key: String,
    pub filename: String,
    pub size_bytes: u64,
    pub content_type: String,
    pub last_accessed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheStats {
    pub cover_bytes: u64,
    pub cover_count: usize,
    pub audio_bytes: u64,
    pub audio_count: usize,
    pub cover_limit_mb: u64,
    pub audio_limit_mb: u64,
}

struct RegisteredStream {
    source: ResolvedTrackSource,
    registered_at: Instant,
}

struct NamespaceCache {
    dir: PathBuf,
    index_path: PathBuf,
    max_bytes: u64,
    entries: HashMap<String, CacheEntryMeta>,
    access_seq: u64,
    dirty: bool,
}

impl NamespaceCache {
    fn open(dir: PathBuf, max_bytes: u64) -> Self {
        let _ = fs::create_dir_all(&dir);
        let index_path = dir.join("index.json");
        let mut entries: HashMap<String, CacheEntryMeta> = fs::read_to_string(&index_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        // Prune index entries whose files no longer exist on disk
        let before_len = entries.len();
        entries.retain(|_, meta| dir.join(&meta.filename).exists());
        let pruned = entries.len() != before_len;

        // Monotonic logical clock avoids wall-clock granularity & clock-jump issues
        let max_seq = entries
            .values()
            .map(|m| m.last_accessed_ms)
            .max()
            .unwrap_or(0);

        Self {
            dir,
            index_path,
            max_bytes,
            entries,
            access_seq: max_seq,
            dirty: pruned,
        }
    }

    fn next_seq(&mut self) -> u64 {
        self.access_seq = self.access_seq.saturating_add(1);
        self.access_seq
    }

    fn set_limit_mb(&mut self, limit_mb: u64) {
        self.max_bytes = limit_mb.saturating_mul(1024 * 1024);
        self.evict_if_needed();
        self.dirty = true;
    }

    /// Hot-path lookup: updates logical LRU counter in memory only (no synchronous disk flush).
    fn get_path(&mut self, key: &str) -> Option<(PathBuf, String)> {
        let (filename, ct) = {
            let meta = self.entries.get(key)?;
            (meta.filename.clone(), meta.content_type.clone())
        };
        let full_path = self.dir.join(&filename);
        if !full_path.exists() {
            self.entries.remove(key);
            self.dirty = true;
            return None;
        }
        let seq = self.next_seq();
        if let Some(meta) = self.entries.get_mut(key) {
            meta.last_accessed_ms = seq;
        }
        self.dirty = true;
        Some((full_path, ct))
    }

    fn put_bytes(&mut self, key: &str, bytes: &[u8], content_type: &str) -> Result<PathBuf, String> {
        let filename = format!("{}.bin", sha256_hex(key));
        let seq_id = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = self
            .dir
            .join(format!("{}.{}.{}.part", filename, std::process::id(), seq_id));
        let final_path = self.dir.join(&filename);

        write_atomic(&tmp_path, &final_path, bytes)?;

        let lru_seq = self.next_seq();
        self.entries.insert(
            key.to_string(),
            CacheEntryMeta {
                key: key.to_string(),
                filename,
                size_bytes: bytes.len() as u64,
                content_type: content_type.to_string(),
                last_accessed_ms: lru_seq,
            },
        );
        self.evict_if_needed();
        self.dirty = true;
        Ok(final_path)
    }

    fn commit_temp_file(
        &mut self,
        key: &str,
        temp_path: &Path,
        content_type: &str,
    ) -> Result<PathBuf, String> {
        let filename = format!("{}.bin", sha256_hex(key));
        let final_path = self.dir.join(&filename);
        let size_bytes = fs::metadata(temp_path).map_err(|e| e.to_string())?.len();

        if final_path.exists() {
            let _ = fs::remove_file(&final_path);
        }
        fs::rename(temp_path, &final_path).map_err(|e| e.to_string())?;

        let lru_seq = self.next_seq();
        self.entries.insert(
            key.to_string(),
            CacheEntryMeta {
                key: key.to_string(),
                filename,
                size_bytes,
                content_type: content_type.to_string(),
                last_accessed_ms: lru_seq,
            },
        );
        self.evict_if_needed();
        self.dirty = true;
        Ok(final_path)
    }

    fn clear(&mut self) {
        for meta in self.entries.values() {
            let _ = fs::remove_file(self.dir.join(&meta.filename));
        }
        self.entries.clear();
        self.dirty = true;
    }

    fn total_bytes(&self) -> u64 {
        self.entries.values().map(|m| m.size_bytes).sum()
    }

    fn evict_if_needed(&mut self) {
        if self.max_bytes == 0 {
            return;
        }
        let mut total = self.total_bytes();
        if total <= self.max_bytes {
            return;
        }

        let mut ordered: Vec<(String, u64, u64, String)> = self
            .entries
            .values()
            .map(|m| {
                (
                    m.key.clone(),
                    m.last_accessed_ms,
                    m.size_bytes,
                    m.filename.clone(),
                )
            })
            .collect();
        ordered.sort_by_key(|(_, ts, _, _)| *ts);

        for (key, _, size, filename) in ordered {
            if total <= self.max_bytes {
                break;
            }
            let _ = fs::remove_file(self.dir.join(filename));
            self.entries.remove(&key);
            total = total.saturating_sub(size);
        }
    }

    fn take_dirty_snapshot(&mut self) -> Option<(PathBuf, Vec<u8>)> {
        if !self.dirty {
            return None;
        }
        match serde_json::to_vec(&self.entries) {
            Ok(bytes) => {
                self.dirty = false;
                Some((self.index_path.clone(), bytes))
            }
            Err(err) => {
                warn!("Failed serializing cache index: {err}");
                None
            }
        }
    }
}

#[derive(Clone)]
pub struct CacheManager {
    audio_dir: PathBuf,
    covers: Arc<Mutex<NamespaceCache>>,
    audio: Arc<Mutex<NamespaceCache>>,
    index_io_lock: Arc<Mutex<()>>,
    stream_registry: Arc<Mutex<HashMap<String, RegisteredStream>>>,
    in_flight_audio: Arc<Mutex<HashSet<String>>>,
}

impl CacheManager {
    pub fn new(cache_root: PathBuf, cover_limit_mb: u64, audio_limit_mb: u64) -> Self {
        let covers_dir = cache_root.join("covers");
        let audio_dir = cache_root.join("audio");
        let covers = NamespaceCache::open(covers_dir, cover_limit_mb.saturating_mul(1024 * 1024));
        let audio = NamespaceCache::open(
            audio_dir.clone(),
            audio_limit_mb.saturating_mul(1024 * 1024),
        );

        Self {
            audio_dir,
            covers: Arc::new(Mutex::new(covers)),
            audio: Arc::new(Mutex::new(audio)),
            index_io_lock: Arc::new(Mutex::new(())),
            stream_registry: Arc::new(Mutex::new(HashMap::new())),
            in_flight_audio: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    pub fn audio_cache_key(track_id: u64, quality_key: &str) -> String {
        format!("{}_{}", track_id, quality_key)
    }

    pub fn register_stream(&self, source: ResolvedTrackSource) {
        let key = Self::audio_cache_key(source.metadata.track_id, &source.metadata.quality_key);
        if let Ok(mut reg) = self.stream_registry.lock() {
            let now = Instant::now();
            // Evict expired entries first
            reg.retain(|_, v| now.duration_since(v.registered_at) < STREAM_TTL);
            // Enforce hard capacity bound by removing oldest entries
            while reg.len() >= MAX_REGISTERED_STREAMS {
                if let Some(oldest_key) = reg
                    .iter()
                    .min_by_key(|(_, v)| v.registered_at)
                    .map(|(k, _)| k.clone())
                {
                    reg.remove(&oldest_key);
                } else {
                    break;
                }
            }
            reg.insert(
                key,
                RegisteredStream {
                    source,
                    registered_at: now,
                },
            );
        }
    }

    pub fn get_registered_stream(&self, key: &str) -> Option<ResolvedTrackSource> {
        let mut reg = self.stream_registry.lock().ok()?;
        let now = Instant::now();
        if let Some(entry) = reg.get(key) {
            if now.duration_since(entry.registered_at) < STREAM_TTL {
                return Some(entry.source.clone());
            }
            reg.remove(key);
        }
        None
    }

    pub fn get_cover(&self, url: &str) -> Option<(PathBuf, String)> {
        self.covers.lock().ok()?.get_path(url)
    }

    pub fn put_cover(&self, url: &str, bytes: &[u8], content_type: &str) -> Result<PathBuf, String> {
        let res = self
            .covers
            .lock()
            .map_err(|_| "cover cache lock poisoned".to_string())?
            .put_bytes(url, bytes, content_type);
        if res.is_ok() {
            self.flush_dirty_indexes();
        }
        res
    }

    pub fn get_audio(&self, key: &str) -> Option<(PathBuf, String)> {
        self.audio.lock().ok()?.get_path(key)
    }

    pub fn audio_temp_path(&self, key: &str) -> PathBuf {
        let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
        self.audio_dir
            .join(format!("{}.{}.{}.dl.part", sha256_hex(key), std::process::id(), seq))
    }

    pub fn commit_audio_file(
        &self,
        key: &str,
        temp_path: &Path,
        content_type: &str,
    ) -> Result<PathBuf, String> {
        let res = self
            .audio
            .lock()
            .map_err(|_| "audio cache lock poisoned".to_string())?
            .commit_temp_file(key, temp_path, content_type);
        if res.is_ok() {
            self.flush_dirty_indexes();
        }
        res
    }

    pub fn try_begin_audio_download(&self, key: &str) -> bool {
        if let Ok(mut set) = self.in_flight_audio.lock() {
            set.insert(key.to_string())
        } else {
            false
        }
    }

    pub fn finish_audio_download(&self, key: &str) {
        if let Ok(mut set) = self.in_flight_audio.lock() {
            set.remove(key);
        }
    }

    pub fn set_limits(&self, cover_limit_mb: u64, audio_limit_mb: u64) {
        if let Ok(mut g) = self.covers.lock() {
            g.set_limit_mb(cover_limit_mb);
        }
        if let Ok(mut g) = self.audio.lock() {
            g.set_limit_mb(audio_limit_mb);
        }
        self.flush_dirty_indexes();
    }

    pub fn stats(&self) -> CacheStats {
        let (cover_bytes, cover_count, cover_limit_mb) = self
            .covers
            .lock()
            .map(|g| (g.total_bytes(), g.entries.len(), g.max_bytes / (1024 * 1024)))
            .unwrap_or((0, 0, 0));

        let (audio_bytes, audio_count, audio_limit_mb) = self
            .audio
            .lock()
            .map(|g| (g.total_bytes(), g.entries.len(), g.max_bytes / (1024 * 1024)))
            .unwrap_or((0, 0, 0));

        CacheStats {
            cover_bytes,
            cover_count,
            audio_bytes,
            audio_count,
            cover_limit_mb,
            audio_limit_mb,
        }
    }

    pub fn clear(&self, target: &str) {
        match target {
            "covers" => {
                if let Ok(mut g) = self.covers.lock() {
                    g.clear();
                }
            }
            "audio" => {
                if let Ok(mut g) = self.audio.lock() {
                    g.clear();
                }
                if let Ok(mut reg) = self.stream_registry.lock() {
                    reg.clear();
                }
            }
            _ => {
                if let Ok(mut g) = self.covers.lock() {
                    g.clear();
                }
                if let Ok(mut g) = self.audio.lock() {
                    g.clear();
                }
                if let Ok(mut reg) = self.stream_registry.lock() {
                    reg.clear();
                }
            }
        }
        self.flush_dirty_indexes();
    }

    /// Persists any dirty cover/audio index files atomically under a dedicated IO lock.
    pub fn flush_dirty_indexes(&self) {
        let Ok(_io_guard) = self.index_io_lock.lock() else {
            return;
        };

        let cover_snap = self.covers.lock().ok().and_then(|mut g| g.take_dirty_snapshot());
        if let Some((index_path, bytes)) = cover_snap {
            persist_index_bytes(&index_path, &bytes);
        }

        let audio_snap = self.audio.lock().ok().and_then(|mut g| g.take_dirty_snapshot());
        if let Some((index_path, bytes)) = audio_snap {
            persist_index_bytes(&index_path, &bytes);
        }
    }
}

fn persist_index_bytes(index_path: &Path, bytes: &[u8]) {
    let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = index_path.with_extension(format!("json.{}.{}.tmp", std::process::id(), seq));
    if let Err(err) = write_atomic(&tmp, index_path, bytes) {
        let _ = fs::remove_file(&tmp);
        warn!("Failed persisting cache index {:?}: {err}", index_path);
    }
}

fn write_atomic(tmp_path: &Path, final_path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = File::create(tmp_path).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    drop(file);
    fs::rename(tmp_path, final_path).map_err(|e| e.to_string())
}

fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netease::models::{QualityLevel, ResolvedAudio};

    fn unique_test_dir(tag: &str) -> PathBuf {
        let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("aria01_cache_{}_{}_{}", tag, std::process::id(), seq))
    }

    #[test]
    fn evicts_least_recently_used_entries_without_sleep() {
        let temp_root = unique_test_dir("lru");
        let mut cache = NamespaceCache::open(temp_root.clone(), 10);

        cache.put_bytes("a", b"12345", "image/jpeg").unwrap();
        cache.put_bytes("b", b"12345", "image/jpeg").unwrap();

        // Access "a" so "b" becomes least recently used (monotonic logical sequence, zero flakiness)
        assert!(cache.get_path("a").is_some());

        // Adding "c" (5 bytes) exceeds 10 byte limit -> "b" should be evicted
        cache.put_bytes("c", b"12345", "image/jpeg").unwrap();

        assert!(cache.get_path("a").is_some());
        assert!(cache.get_path("c").is_some());
        assert!(cache.get_path("b").is_none());

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn bounds_stream_registry_and_clears_on_audio_clear() {
        let temp_root = unique_test_dir("streams");
        let manager = CacheManager::new(temp_root.clone(), 10, 10);

        for id in 0..(MAX_REGISTERED_STREAMS as u64 + 20) {
            manager.register_stream(ResolvedTrackSource {
                direct_url: format!("https://m8.music.126.net/{id}.mp3"),
                metadata: ResolvedAudio {
                    track_id: id,
                    quality_key: "standard_mp3".into(),
                    bitrate_kbps: 128,
                    format: "mp3".into(),
                    quality_level: QualityLevel::Standard,
                    quality_label: "MP3 128kbps".into(),
                    is_trial: false,
                    trial_start_ms: None,
                    trial_end_ms: None,
                    source_name: "netease".into(),
                },
            });
        }

        let reg_len = manager.stream_registry.lock().unwrap().len();
        assert!(reg_len <= MAX_REGISTERED_STREAMS);

        manager.clear("audio");
        assert_eq!(manager.stream_registry.lock().unwrap().len(), 0);

        let _ = fs::remove_dir_all(&temp_root);
    }
}
