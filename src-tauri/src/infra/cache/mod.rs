pub mod in_flight;
pub mod namespace;
pub mod progressive;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, Semaphore};

use crate::netease::models::ResolvedTrackSource;

pub use in_flight::{
    DownloadError, DownloadPurpose, InFlightAudio, IN_FLIGHT_COMMITTING, IN_FLIGHT_COMPLETED,
    IN_FLIGHT_DOWNLOADING, IN_FLIGHT_FAILED, IN_FLIGHT_RANGE_ONLY,
};
use namespace::{
    persist_index_bytes, remove_files_unlocked, sha256_hex, sweep_orphans_unlocked, NamespaceCache,
    TMP_FILE_SEQ,
};

const MAX_REGISTERED_STREAMS: usize = 128;
const STREAM_TTL: Duration = Duration::from_secs(15 * 60);

/// Active background audio downloads cap: at most 2 concurrent tracks (current + preloaded next).
pub const MAX_ACTIVE_AUDIO_DOWNLOADS: usize = 2;

/// Bounded concurrent cover disk persistence tasks so scrolling large grids never spikes memory/IO.
const MAX_CONCURRENT_COVER_WRITES: usize = 4;

pub const MIN_AUDIO_CACHE_MB: u64 = 64;
pub const MAX_AUDIO_CACHE_MB: u64 = 16_384;
pub const MIN_COVER_CACHE_MB: u64 = 32;
pub const MAX_COVER_CACHE_MB: u64 = 2_048;

pub fn clamp_audio_limit_mb(limit_mb: u64) -> u64 {
    limit_mb.clamp(MIN_AUDIO_CACHE_MB, MAX_AUDIO_CACHE_MB)
}

pub fn clamp_cover_limit_mb(limit_mb: u64) -> u64 {
    limit_mb.clamp(MIN_COVER_CACHE_MB, MAX_COVER_CACHE_MB)
}

pub struct InFlightCoverGuard {
    key: String,
    notify: Arc<Notify>,
    map: Arc<Mutex<HashMap<String, Arc<Notify>>>>,
}

impl Drop for InFlightCoverGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.map.lock() {
            if let Some(cur) = map.get(&self.key) {
                if Arc::ptr_eq(cur, &self.notify) {
                    map.remove(&self.key);
                }
            }
        }
        self.notify.notify_waiters();
    }
}

pub enum CoverFetchSlot {
    Owner(InFlightCoverGuard),
    Follower(Arc<Notify>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheClearTarget {
    All,
    Covers,
    Audio,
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

#[derive(Clone)]
pub struct CacheManager {
    covers_dir: PathBuf,
    // Cover mutations acquire cover_files before covers.
    cover_files: Arc<Mutex<()>>,
    audio_files: Arc<Mutex<()>>,
    audio_dir: PathBuf,
    covers: Arc<Mutex<NamespaceCache>>,
    audio: Arc<Mutex<NamespaceCache>>,
    dirty_hint: Arc<AtomicBool>,
    index_io_lock: Arc<Mutex<()>>,
    stream_registry: Arc<Mutex<HashMap<String, RegisteredStream>>>,
    in_flight_audio: Arc<Mutex<HashMap<String, Arc<InFlightAudio>>>>,
    in_flight_audio_seq: Arc<AtomicU64>,
    in_flight_covers: Arc<Mutex<HashMap<String, Arc<Notify>>>>,
    cover_generation: Arc<AtomicU64>,
    cover_write_semaphore: Arc<Semaphore>,
}

impl CacheManager {
    pub fn new(cache_root: PathBuf, cover_limit_mb: u64, audio_limit_mb: u64) -> Self {
        let safe_cover_mb = clamp_cover_limit_mb(cover_limit_mb);
        let safe_audio_mb = clamp_audio_limit_mb(audio_limit_mb);
        let covers_dir = cache_root.join("covers");
        let audio_dir = cache_root.join("audio");
        let covers = NamespaceCache::open_fast(
            covers_dir.clone(),
            safe_cover_mb.saturating_mul(1024 * 1024),
        );
        let audio =
            NamespaceCache::open_fast(audio_dir.clone(), safe_audio_mb.saturating_mul(1024 * 1024));

        Self {
            covers_dir,
            cover_files: Arc::default(),
            audio_files: Arc::default(),
            audio_dir,
            covers: Arc::new(Mutex::new(covers)),
            audio: Arc::new(Mutex::new(audio)),
            dirty_hint: Arc::new(AtomicBool::new(false)),
            index_io_lock: Arc::new(Mutex::new(())),
            stream_registry: Arc::new(Mutex::new(HashMap::new())),
            in_flight_audio: Arc::new(Mutex::new(HashMap::new())),
            in_flight_audio_seq: Arc::new(AtomicU64::new(1)),
            in_flight_covers: Arc::new(Mutex::new(HashMap::new())),
            cover_generation: Arc::new(AtomicU64::new(1)),
            cover_write_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_COVER_WRITES)),
        }
    }

    pub fn cover_generation(&self) -> u64 {
        self.cover_generation.load(Ordering::SeqCst)
    }

    pub fn audio_dir(&self) -> &Path {
        &self.audio_dir
    }

    pub fn covers_dir(&self) -> &Path {
        &self.covers_dir
    }

    fn mark_dirty_hint(&self) {
        self.dirty_hint.store(true, Ordering::SeqCst);
    }

    pub fn has_dirty_indexes(&self) -> bool {
        self.dirty_hint.load(Ordering::SeqCst)
    }

    pub fn cover_write_semaphore(&self) -> Arc<Semaphore> {
        Arc::clone(&self.cover_write_semaphore)
    }

    /// Background startup maintenance: prunes missing index entries and sweeps stale/orphaned files
    /// without holding namespace index locks during disk IO.
    pub fn run_startup_maintenance(&self) {
        {
            let _files = self.cover_files.lock().unwrap_or_else(|e| e.into_inner());
            self.maintain_namespace(&self.covers, &self.covers_dir, &HashSet::new());
        }
        let _files = self.audio_files.lock().unwrap_or_else(|e| e.into_inner());
        let protected = self.active_audio_temp_paths();
        self.maintain_namespace(&self.audio, &self.audio_dir, &protected);
        self.flush_dirty_indexes();
    }

    fn maintain_namespace(
        &self,
        ns_lock: &Arc<Mutex<NamespaceCache>>,
        dir: &Path,
        protected_files: &HashSet<PathBuf>,
    ) {
        let pairs = match ns_lock.lock() {
            Ok(g) => g.entry_file_pairs(),
            Err(_) => return,
        };

        let missing_keys: Vec<String> = pairs
            .into_iter()
            .filter_map(|(key, filename)| {
                if !dir.join(&filename).exists() {
                    Some(key)
                } else {
                    None
                }
            })
            .collect();

        let known_files = match ns_lock.lock() {
            Ok(mut g) => {
                if !missing_keys.is_empty() {
                    g.prune_missing_keys(&missing_keys);
                    self.mark_dirty_hint();
                }
                g.known_filenames()
            }
            Err(_) => return,
        };

        sweep_orphans_unlocked(dir, &known_files, protected_files, true);
    }

    fn active_audio_temp_paths(&self) -> HashSet<PathBuf> {
        self.in_flight_audio
            .lock()
            .map(|map| map.values().map(|t| t.temp_path.clone()).collect())
            .unwrap_or_default()
    }

    pub fn audio_cache_key(track_id: u64, quality_key: &str) -> String {
        format!("{}_{}", track_id, quality_key)
    }

    pub fn register_stream(&self, source: ResolvedTrackSource) {
        let key = Self::audio_cache_key(source.metadata.track_id, &source.metadata.quality_key);
        if let Ok(mut reg) = self.stream_registry.lock() {
            let now = Instant::now();
            reg.retain(|_, v| now.duration_since(v.registered_at) < STREAM_TTL);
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
        let res = self.covers.lock().ok()?.get_path(url);
        if res.is_some() {
            self.mark_dirty_hint();
        }
        res
    }

    pub fn begin_or_wait_cover(&self, url: &str) -> Option<CoverFetchSlot> {
        let mut map = self.in_flight_covers.lock().ok()?;
        if let Some(existing) = map.get(url) {
            return Some(CoverFetchSlot::Follower(Arc::clone(existing)));
        }
        let notify = Arc::new(Notify::new());
        map.insert(url.to_string(), Arc::clone(&notify));
        Some(CoverFetchSlot::Owner(InFlightCoverGuard {
            key: url.to_string(),
            notify,
            map: Arc::clone(&self.in_flight_covers),
        }))
    }

    pub fn remove_cover(&self, url: &str) {
        let _files = self.cover_files.lock().unwrap_or_else(|e| e.into_inner());
        let path = self
            .covers
            .lock()
            .ok()
            .and_then(|mut g| g.remove_entry(url));
        if let Some(p) = path {
            self.mark_dirty_hint();
            let _ = fs::remove_file(p);
        }
    }

    /// Stage concurrently, then serialize publication, indexing and eviction (test helper).
    #[cfg(test)]
    pub fn put_cover(
        &self,
        url: &str,
        bytes: &[u8],
        content_type: &str,
    ) -> Result<PathBuf, String> {
        self.put_cover_inner(url, bytes, content_type, None)?
            .ok_or_else(|| "unexpected skipped cover write".to_string())
    }

    /// Stage concurrently, then publish only if `cover_generation` has not advanced due to `clear()`.
    pub fn put_cover_if_generation(
        &self,
        url: &str,
        bytes: &[u8],
        content_type: &str,
        expected_gen: u64,
    ) -> Result<Option<PathBuf>, String> {
        self.put_cover_inner(url, bytes, content_type, Some(expected_gen))
    }

    fn put_cover_inner(
        &self,
        url: &str,
        bytes: &[u8],
        content_type: &str,
        expected_gen: Option<u64>,
    ) -> Result<Option<PathBuf>, String> {
        let filename = format!("{}.bin", sha256_hex(url));
        let seq_id = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = self.covers_dir.join(format!(
            "{}.{}.{}.part",
            filename,
            std::process::id(),
            seq_id
        ));
        let final_path = self.covers_dir.join(&filename);

        if let Err(err) = fs::write(&tmp_path, bytes) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err.to_string());
        }
        let _files = self.cover_files.lock().unwrap_or_else(|e| e.into_inner());
        if expected_gen
            .is_some_and(|expected| self.cover_generation.load(Ordering::SeqCst) != expected)
        {
            let _ = fs::remove_file(&tmp_path);
            return Ok(None);
        }
        if let Err(err) = fs::rename(&tmp_path, &final_path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err.to_string());
        }

        let evictions = {
            let mut guard = self
                .covers
                .lock()
                .map_err(|_| "cover cache lock poisoned".to_string())?;
            guard.record_entry(url, filename, bytes.len() as u64, content_type)
        };
        self.mark_dirty_hint();

        let busy = remove_files_unlocked(evictions);
        if !busy.is_empty() {
            if let Ok(mut guard) = self.covers.lock() {
                guard.restore_busy_entries(busy);
            }
            self.mark_dirty_hint();
        }
        Ok(Some(final_path))
    }

    pub fn get_audio(&self, key: &str) -> Option<(PathBuf, String)> {
        self.audio_entry(key).map(|(path, ct, _)| (path, ct))
    }

    pub fn audio_entry(&self, key: &str) -> Option<(PathBuf, String, u64)> {
        let mut guard = self.audio.lock().ok()?;
        let size = guard.entries.get(key)?.size_bytes;
        let res = guard.get_path(key).map(|(path, ct)| (path, ct, size));
        if res.is_some() {
            self.mark_dirty_hint();
        }
        res
    }

    /// Invalidates a corrupted audio cache entry only if the index still points to `expected_path`.
    /// Serialized with `audio_files` lock so stale readers never delete a concurrently committed version.
    pub fn invalidate_audio_if_current(&self, key: &str, expected_path: &Path) -> bool {
        let _file_guard = self.audio_files.lock().unwrap_or_else(|e| e.into_inner());
        let removed = {
            let Ok(mut guard) = self.audio.lock() else {
                return false;
            };
            let matches_current = guard
                .entries
                .get(key)
                .map(|entry| guard.dir.join(&entry.filename) == expected_path)
                .unwrap_or(false);
            if !matches_current {
                return false;
            }
            guard.remove_entry(key)
        };
        if let Some(path) = removed {
            self.mark_dirty_hint();
            let _ = fs::remove_file(path);
            return true;
        }
        false
    }

    pub fn audio_temp_path(&self, key: &str) -> PathBuf {
        let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
        self.audio_dir.join(format!(
            "{}.{}.{}.dl.part",
            sha256_hex(key),
            std::process::id(),
            seq
        ))
    }

    /// Commits a completed audio temp file to cache OUTSIDE the audio mutex, then updates index & evicts unlocked.
    /// Re-checks `tracker.is_cancelled()` before rename and under the index lock so a concurrent `clear("audio")`
    /// or window eviction can never be resurrected by an in-flight commit.
    pub fn commit_audio_file(
        &self,
        key: &str,
        temp_path: &Path,
        content_type: &str,
        tracker: Option<&InFlightAudio>,
    ) -> Result<PathBuf, String> {
        if tracker.is_some_and(InFlightAudio::is_cancelled) {
            return Err("cancelled before audio commit".to_string());
        }

        let _files = self
            .audio_files
            .lock()
            .map_err(|_| "audio file lock poisoned")?;
        let filename = format!("{}.{:032x}.bin", sha256_hex(key), rand::random::<u128>());
        let final_path = self.audio_dir.join(&filename);
        let size_bytes = fs::metadata(temp_path).map_err(|e| e.to_string())?.len();

        if key.ends_with("_trial")
            || size_bytes > progressive::MAX_AUDIO_CACHE_FILE_BYTES
            || size_bytes == 0
        {
            return Err("uncacheable audio".into());
        }
        fs::rename(temp_path, &final_path).map_err(|e| e.to_string())?;

        let (old, evictions) = {
            let slots = self
                .in_flight_audio
                .lock()
                .map_err(|_| "download lock poisoned")?;
            let mut guard = self
                .audio
                .lock()
                .map_err(|_| "audio cache lock poisoned".to_string())?;
            if tracker.is_some_and(|t| {
                t.is_cancelled()
                    || !slots
                        .get(key)
                        .is_some_and(|current| std::ptr::eq(current.as_ref(), t))
            }) {
                drop(guard);
                drop(slots);
                let _ = fs::remove_file(&final_path);
                return Err("cancelled during audio commit".to_string());
            }
            (
                guard.remove_entry(key),
                guard.record_entry(key, filename, size_bytes, content_type),
            )
        };
        if let Some(old) = old {
            let _ = fs::remove_file(old);
        }
        self.mark_dirty_hint();

        let busy = remove_files_unlocked(evictions);
        if !busy.is_empty() {
            if let Ok(mut guard) = self.audio.lock() {
                guard.restore_busy_entries(busy);
            }
            self.mark_dirty_hint();
        }
        Ok(final_path)
    }

    pub fn promote_audio(&self, key: &str) -> Option<Arc<InFlightAudio>> {
        let map = self.in_flight_audio.lock().ok()?;
        let t = map.get(key)?;
        if t.is_cancelled() || t.status() == IN_FLIGHT_FAILED {
            return None;
        }
        t.promote(DownloadPurpose::Playback);
        Some(t.clone())
    }
    pub fn cancel_preload(&self, expected: &Arc<InFlightAudio>, generation: u64) {
        if let Ok(map) = self.in_flight_audio.lock() {
            if expected.preload_generation.load(Ordering::Acquire) == generation
                && expected.purpose() == DownloadPurpose::Preload
                && map.values().any(|t| Arc::ptr_eq(t, expected))
            {
                expected.cancel();
            }
        }
    }
    #[cfg(test)]
    pub fn get_or_begin_audio_download(
        &self,
        key: &str,
        ct: &str,
    ) -> Option<(Arc<InFlightAudio>, bool)> {
        self.begin_download(key, ct, DownloadPurpose::Background)
    }
    pub fn begin_download(
        &self,
        key: &str,
        default_content_type: &str,
        purpose: DownloadPurpose,
    ) -> Option<(Arc<InFlightAudio>, bool)> {
        let mut map = self.in_flight_audio.lock().ok()?;
        map.retain(|_, t| {
            !t.is_cancelled() && matches!(t.status(), IN_FLIGHT_DOWNLOADING | IN_FLIGHT_COMMITTING)
        });
        if let Some(existing) = map.get(key) {
            if purpose == DownloadPurpose::Preload {
                existing.preload_generation.fetch_add(1, Ordering::AcqRel);
            }
            existing.promote(purpose);
            return Some((existing.clone(), false));
        }
        if map.len() >= MAX_ACTIVE_AUDIO_DOWNLOADS {
            let victim = map
                .iter()
                .filter(|(_, t)| t.purpose() <= purpose)
                .min_by_key(|(_, t)| (t.purpose(), t.started_seq()))
                .map(|(k, _)| k.clone())?;
            map.remove(&victim)?.cancel();
        }
        let seq = self.in_flight_audio_seq.fetch_add(1, Ordering::Relaxed);
        let temp_path = self.audio_temp_path(key);
        let tracker = Arc::new(InFlightAudio::new(
            temp_path,
            default_content_type.to_string(),
            seq,
        ));
        tracker.promote(purpose);
        map.insert(key.to_string(), Arc::clone(&tracker));
        Some((tracker, true))
    }

    pub fn finish_audio_download(&self, key: &str, expected: &Arc<InFlightAudio>) {
        if let Ok(mut map) = self.in_flight_audio.lock() {
            if let Some(cur) = map.get(key) {
                if Arc::ptr_eq(cur, expected) {
                    map.remove(key);
                }
            }
        }
    }

    pub fn set_limits(&self, cover_limit_mb: u64, audio_limit_mb: u64) {
        let safe_cover_mb = clamp_cover_limit_mb(cover_limit_mb);
        let safe_audio_mb = clamp_audio_limit_mb(audio_limit_mb);

        {
            let _files = self.cover_files.lock().unwrap_or_else(|e| e.into_inner());
            let cover_evictions = self
                .covers
                .lock()
                .map(|mut g| g.set_limit_mb(safe_cover_mb))
                .unwrap_or_default();
            let cover_busy = remove_files_unlocked(cover_evictions);
            if !cover_busy.is_empty() {
                if let Ok(mut g) = self.covers.lock() {
                    g.restore_busy_entries(cover_busy);
                }
            }
        }
        let audio_evictions = self
            .audio
            .lock()
            .map(|mut g| g.set_limit_mb(safe_audio_mb))
            .unwrap_or_default();
        let audio_busy = remove_files_unlocked(audio_evictions);
        if !audio_busy.is_empty() {
            if let Ok(mut g) = self.audio.lock() {
                g.restore_busy_entries(audio_busy);
            }
        }

        self.flush_dirty_indexes();
    }

    pub fn stats(&self) -> CacheStats {
        let (cover_bytes, cover_count, cover_limit_mb) = self
            .covers
            .lock()
            .map(|g| {
                (
                    g.total_bytes(),
                    g.entries.len(),
                    g.max_bytes / (1024 * 1024),
                )
            })
            .unwrap_or((0, 0, 0));

        let (audio_bytes, audio_count, audio_limit_mb) = self
            .audio
            .lock()
            .map(|g| {
                (
                    g.total_bytes(),
                    g.entries.len(),
                    g.max_bytes / (1024 * 1024),
                )
            })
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

    fn clear_namespace(
        &self,
        ns_lock: &Arc<Mutex<NamespaceCache>>,
        dir: &Path,
        protected_files: &HashSet<PathBuf>,
    ) {
        let drained = match ns_lock.lock() {
            Ok(mut g) => g.drain_all(),
            Err(_) => return,
        };
        let busy = remove_files_unlocked(drained);
        let kept_files = match ns_lock.lock() {
            Ok(mut g) => {
                g.restore_busy_entries(busy);
                g.known_filenames()
            }
            Err(_) => return,
        };
        sweep_orphans_unlocked(dir, &kept_files, protected_files, false);
    }

    pub fn clear(&self, target: CacheClearTarget) {
        let empty = HashSet::new();
        if matches!(target, CacheClearTarget::Covers | CacheClearTarget::All) {
            let _files = self.cover_files.lock().unwrap_or_else(|e| e.into_inner());
            self.cover_generation.fetch_add(1, Ordering::SeqCst);
            self.clear_namespace(&self.covers, &self.covers_dir, &empty);
        }
        if matches!(target, CacheClearTarget::Audio | CacheClearTarget::All) {
            let _files = self.audio_files.lock().unwrap_or_else(|e| e.into_inner());
            let mut active_temps = HashSet::new();
            {
                let mut map = self
                    .in_flight_audio
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                map.retain(|_, tracker| {
                    // Cancelled writers still own their partial files until they exit.
                    active_temps.insert(tracker.temp_path.clone());
                    if tracker.purpose() == DownloadPurpose::Playback
                        && !tracker.is_cancelled()
                        && matches!(
                            tracker.status(),
                            IN_FLIGHT_DOWNLOADING | IN_FLIGHT_COMMITTING
                        )
                    {
                        return true;
                    }
                    tracker.cancel();
                    false
                });
                self.stream_registry
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .retain(|key, _| map.contains_key(key));
            }
            self.clear_namespace(&self.audio, &self.audio_dir, &active_temps);
        }
        self.mark_dirty_hint();
        self.flush_dirty_indexes();
    }

    /// Persists any dirty cover/audio index files atomically under a dedicated IO lock.
    pub fn flush_dirty_indexes(&self) {
        let Ok(_io_guard) = self.index_io_lock.lock() else {
            return;
        };
        // Clear hint BEFORE locking namespaces so any concurrent mutation after this point re-arms it
        self.dirty_hint.store(false, Ordering::SeqCst);

        for namespace in [&self.covers, &self.audio] {
            let snapshot = namespace
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take_dirty_snapshot();
            if let Some((path, bytes)) = snapshot {
                if let Err(err) = persist_index_bytes(&path, &bytes) {
                    namespace
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .mark_dirty();
                    self.mark_dirty_hint();
                    tracing::warn!("{err}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netease::models::{QualityLevel, ResolvedAudio};

    fn unique_test_dir(tag: &str) -> PathBuf {
        let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "aria01_cache_{}_{}_{}",
            tag,
            std::process::id(),
            seq
        ))
    }

    #[test]
    fn evicts_least_recently_used_entries_without_sleep() {
        let temp_root = unique_test_dir("lru");
        let manager = CacheManager::new(temp_root.clone(), MIN_COVER_CACHE_MB, MIN_AUDIO_CACHE_MB);
        {
            let mut g = manager.covers.lock().unwrap();
            g.max_bytes = 10;
        }

        manager.put_cover("a", b"12345", "image/jpeg").unwrap();
        manager.put_cover("b", b"12345", "image/jpeg").unwrap();

        // Access "a" so "b" becomes least recently used
        assert!(manager.get_cover("a").is_some());

        // Adding "c" (5 bytes) exceeds 10 byte limit -> "b" should be evicted
        manager.put_cover("c", b"12345", "image/jpeg").unwrap();

        assert!(manager.get_cover("a").is_some());
        assert!(manager.get_cover("c").is_some());
        assert!(manager.get_cover("b").is_none());

        let _ = fs::remove_dir_all(&temp_root);
    }

    fn register_test_stream(manager: &CacheManager, id: u64) {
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

    #[test]
    fn clear_preserves_playback_and_its_stream_only() {
        for target in [CacheClearTarget::Audio, CacheClearTarget::All] {
            let root = unique_test_dir("clear_playback");
            let manager = CacheManager::new(root.clone(), 64, 64);
            for id in 1..=3 {
                register_test_stream(&manager, id);
            }
            let old = manager.audio_temp_path("old");
            fs::write(&old, b"old").unwrap();
            let old = manager
                .commit_audio_file("old", &old, "audio/mpeg", None)
                .unwrap();
            let key = "1_standard_mp3";
            let (playing, _) = manager
                .begin_download(key, "audio/mpeg", DownloadPurpose::Playback)
                .unwrap();
            let (preload, _) = manager
                .begin_download("2_standard_mp3", "audio/mpeg", DownloadPurpose::Preload)
                .unwrap();
            fs::write(&playing.temp_path, b"partial").unwrap();
            manager.clear(target);
            assert!(!old.exists());
            assert_eq!(manager.stats().audio_count, 0);
            assert!(preload.is_cancelled());
            assert!(!playing.is_cancelled());
            assert!(playing.temp_path.exists());
            assert!(manager.get_registered_stream(key).is_some());
            assert_eq!(manager.stream_registry.lock().unwrap().len(), 1);
            {
                let map = manager.in_flight_audio.lock().unwrap();
                assert_eq!(map.len(), 1);
                assert!(Arc::ptr_eq(&map[key], &playing));
            }
            manager
                .commit_audio_file(key, &playing.temp_path, "audio/mpeg", Some(&playing))
                .unwrap();
            let _ = fs::remove_dir_all(root);
        }
    }

    #[test]
    fn bounds_stream_registry_and_clears_on_audio_clear() {
        let temp_root = unique_test_dir("streams");
        let manager = CacheManager::new(temp_root.clone(), 64, 64);

        for id in 0..(MAX_REGISTERED_STREAMS as u64 + 20) {
            register_test_stream(&manager, id);
        }

        let reg_len = manager.stream_registry.lock().unwrap().len();
        assert!(reg_len <= MAX_REGISTERED_STREAMS);

        manager.clear(CacheClearTarget::Audio);
        assert_eq!(manager.stream_registry.lock().unwrap().len(), 0);

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn startup_maintenance_recovers_corrupt_index_and_sweeps_orphan_and_part_files() {
        let temp_root = unique_test_dir("sweep");
        let covers_dir = temp_root.join("covers");
        fs::create_dir_all(&covers_dir).unwrap();
        let corrupt_idx = covers_dir.join("index.json");
        let orphan_bin = covers_dir.join("deadbeef.bin");
        let stale_part = covers_dir.join("stale.dl.part");
        fs::write(&corrupt_idx, b"{broken json").unwrap();
        fs::write(&orphan_bin, b"orphan data").unwrap();
        fs::write(&stale_part, b"partial").unwrap();

        let manager = CacheManager::new(temp_root.clone(), 64, 64);
        assert!(covers_dir.join("index.json.corrupt").exists());

        manager.run_startup_maintenance();
        assert_eq!(manager.stats().cover_count, 0);
        assert!(!orphan_bin.exists());
        assert!(!stale_part.exists());

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn in_flight_begin_commit_transitions_once() {
        let tracker = InFlightAudio::new(PathBuf::from("dummy.part"), "audio/flac".into(), 1);
        assert_eq!(tracker.status(), IN_FLIGHT_DOWNLOADING);
        assert!(tracker.begin_commit());
        assert_eq!(tracker.status(), IN_FLIGHT_COMMITTING);
        assert!(!tracker.begin_commit());
        tracker.mark_completed();
        assert_eq!(tracker.status(), IN_FLIGHT_COMPLETED);
    }

    #[test]
    fn zero_max_bytes_evicts_instead_of_growing_unbounded() {
        let temp_root = unique_test_dir("zero_limit");
        let manager = CacheManager::new(temp_root.clone(), MIN_COVER_CACHE_MB, MIN_AUDIO_CACHE_MB);
        {
            let mut g = manager.covers.lock().unwrap();
            g.max_bytes = 0;
        }
        manager.put_cover("a", b"12345", "image/jpeg").unwrap();
        assert_eq!(manager.stats().cover_count, 0);
        assert_eq!(manager.stats().cover_bytes, 0);
        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn bounds_active_audio_downloads_to_two_and_cancels_oldest() {
        let temp_root = unique_test_dir("bounded_inflight");
        let manager = CacheManager::new(temp_root.clone(), 64, 128);

        let (t1, owner1) = manager
            .get_or_begin_audio_download("track_1", "audio/flac")
            .unwrap();
        let (t2, owner2) = manager
            .get_or_begin_audio_download("track_2", "audio/flac")
            .unwrap();
        assert!(owner1 && owner2);
        assert!(!t1.is_cancelled());
        assert!(!t2.is_cancelled());

        // Starting a 3rd track must cancel and evict track_1 (oldest), keeping track_2 and track_3
        let (t3, owner3) = manager
            .get_or_begin_audio_download("track_3", "audio/flac")
            .unwrap();
        assert!(owner3);
        assert!(t1.is_cancelled());
        assert!(!t2.is_cancelled());
        assert!(!t3.is_cancelled());
        assert_eq!(
            manager.in_flight_audio.lock().unwrap().len(),
            MAX_ACTIVE_AUDIO_DOWNLOADS
        );

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn audio_clear_drains_in_flight_trackers_for_fresh_redownload() {
        let temp_root = unique_test_dir("drain_inflight");
        let manager = CacheManager::new(temp_root.clone(), 64, 128);
        let (first, is_owner_1) = manager
            .get_or_begin_audio_download("100_lossless_flac", "audio/flac")
            .unwrap();
        assert!(is_owner_1);

        manager.clear(CacheClearTarget::Audio);
        assert!(first.is_cancelled());

        let (second, is_owner_2) = manager
            .get_or_begin_audio_download("100_lossless_flac", "audio/flac")
            .unwrap();
        assert!(is_owner_2);
        assert!(!Arc::ptr_eq(&first, &second));
        assert!(!second.is_cancelled());

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[tokio::test]
    async fn wait_until_never_misses_immediate_notifications() {
        for _ in 0..40 {
            let tracker = Arc::new(InFlightAudio::new(
                PathBuf::from("dummy_immediate.part"),
                "audio/flac".into(),
                1,
            ));
            let writer = Arc::clone(&tracker);
            let waiter = tokio::spawn(async move {
                tracker
                    .wait_until(Duration::from_millis(500), |t| t.readable_bytes() >= 1024)
                    .await
            });
            tokio::task::yield_now().await;
            writer.receive(1024);
            writer.publish(1024);
            let ok = waiter.await.unwrap();
            assert!(ok, "wait_until should not lose wakeup");
        }
    }

    #[test]
    fn cancelled_tracker_cannot_commit_into_cleared_audio_cache() {
        let temp_root = unique_test_dir("cancel_commit");
        let manager = CacheManager::new(temp_root.clone(), 64, 128);
        let (tracker, is_owner) = manager
            .get_or_begin_audio_download("500_lossless_flac", "audio/flac")
            .unwrap();
        assert!(is_owner);
        fs::write(&tracker.temp_path, b"fake flac payload").unwrap();

        // Clear audio cache while tracker is finishing -> tracker becomes cancelled
        manager.clear(CacheClearTarget::Audio);
        assert!(tracker.is_cancelled());

        let res = manager.commit_audio_file(
            "500_lossless_flac",
            &tracker.temp_path,
            "audio/flac",
            Some(&tracker),
        );
        assert!(res.is_err());
        assert_eq!(manager.stats().audio_count, 0);
        assert!(manager.get_audio("500_lossless_flac").is_none());

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn failed_index_commit_retries_without_another_mutation() {
        let root = unique_test_dir("retry");
        let manager = CacheManager::new(root.clone(), 64, 128);
        manager.put_cover("url", b"data", "image/png").unwrap();
        let index = manager.covers_dir.join("index.json");
        fs::create_dir(&index).unwrap();
        manager.flush_dirty_indexes();
        assert!(manager.has_dirty_indexes());
        assert_eq!(fs::read_dir(&manager.covers_dir).unwrap().count(), 2);
        fs::remove_dir(&index).unwrap();
        manager.flush_dirty_indexes();
        assert!(!manager.has_dirty_indexes());
        assert_eq!(
            CacheManager::new(root.clone(), 64, 128).stats().cover_count,
            1
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_cover_cleanup_matches_committed_files() {
        let root = unique_test_dir("cover-race");
        let manager = CacheManager::new(root.clone(), 64, 128);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for i in 0..40 {
                    manager
                        .put_cover(&format!("url-{i}"), b"data", "image/png")
                        .unwrap();
                }
            });
            scope.spawn(|| {
                for _ in 0..10 {
                    manager.clear(CacheClearTarget::Covers);
                    manager.run_startup_maintenance();
                    manager.set_limits(64, 128);
                }
            });
        });
        let actual: HashSet<_> = fs::read_dir(&manager.covers_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.ends_with(".bin"))
            .collect();
        assert_eq!(actual, manager.covers.lock().unwrap().known_filenames());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn dirty_hint_tracks_mutations_and_clears_after_flush() {
        let temp_root = unique_test_dir("dirty_hint");
        let manager = CacheManager::new(temp_root.clone(), 64, 128);
        assert!(!manager.has_dirty_indexes());

        manager
            .put_cover("k1", b"cover-bytes", "image/jpeg")
            .unwrap();
        assert!(manager.has_dirty_indexes());

        manager.flush_dirty_indexes();
        assert!(!manager.has_dirty_indexes());

        assert!(manager.get_cover("k1").is_some());
        assert!(manager.has_dirty_indexes());

        manager.flush_dirty_indexes();
        assert!(!manager.has_dirty_indexes());

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn stale_cover_generation_skips_publish_after_clear() {
        let temp_root = unique_test_dir("cover_gen");
        let manager = CacheManager::new(temp_root.clone(), 64, 128);
        let stale_gen = manager.cover_generation();
        manager.clear(CacheClearTarget::Covers);

        let published = manager
            .put_cover_if_generation("k-stale", b"cover-bytes", "image/jpeg", stale_gen)
            .unwrap();
        assert!(published.is_none());
        assert!(manager.get_cover("k-stale").is_none());
        assert_eq!(manager.stats().cover_count, 0);

        let fresh_gen = manager.cover_generation();
        let published_fresh = manager
            .put_cover_if_generation("k-fresh", b"cover-bytes", "image/jpeg", fresh_gen)
            .unwrap();
        assert!(published_fresh.is_some());
        assert_eq!(manager.stats().cover_count, 1);

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn startup_maintenance_preserves_current_pid_temp_files_and_sweeps_prior_pid_files() {
        let temp_root = unique_test_dir("pid_temp_guard");
        let covers_dir = temp_root.join("covers");
        fs::create_dir_all(&covers_dir).unwrap();

        let my_pid = std::process::id();
        let other_pid = my_pid.wrapping_add(1);
        let live_part = covers_dir.join(format!("cover.bin.{my_pid}.1.part"));
        let live_tmp = covers_dir.join(format!("index.json.{my_pid}.1.tmp"));
        let stale_part = covers_dir.join(format!("cover.bin.{other_pid}.1.part"));
        let stale_tmp = covers_dir.join(format!("index.json.{other_pid}.1.tmp"));

        fs::write(&live_part, b"in-progress").unwrap();
        fs::write(&live_tmp, b"{}").unwrap();
        fs::write(&stale_part, b"stale").unwrap();
        fs::write(&stale_tmp, b"{}").unwrap();

        let manager = CacheManager::new(temp_root.clone(), 64, 64);
        manager.run_startup_maintenance();

        assert!(live_part.exists(), "current-PID .part must be preserved");
        assert!(live_tmp.exists(), "current-PID .tmp must be preserved");
        assert!(!stale_part.exists(), "prior-PID .part must be swept");
        assert!(!stale_tmp.exists(), "prior-PID .tmp must be swept");

        let _ = fs::remove_dir_all(&temp_root);
    }
}
