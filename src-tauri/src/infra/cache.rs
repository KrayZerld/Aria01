use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;
use tracing::warn;

use crate::netease::models::ResolvedTrackSource;

pub const IN_FLIGHT_DOWNLOADING: u8 = 0;
pub const IN_FLIGHT_COMPLETED: u8 = 1;
pub const IN_FLIGHT_FAILED: u8 = 2;
pub const IN_FLIGHT_COMMITTING: u8 = 3;

/// Shared single-writer / multi-reader progress tracker for progressive audio caching.
pub struct InFlightAudio {
    pub temp_path: PathBuf,
    content_type: Mutex<String>,
    total_size: AtomicU64,
    downloaded_bytes: AtomicU64,
    status: AtomicU8,
    cancelled: AtomicBool,
    active_readers: AtomicUsize,
    notify: Notify,
}

pub struct InFlightReaderGuard {
    inner: Arc<InFlightAudio>,
}

impl Drop for InFlightReaderGuard {
    fn drop(&mut self) {
        self.inner.active_readers.fetch_sub(1, Ordering::AcqRel);
        self.inner.notify.notify_waiters();
    }
}

impl InFlightAudio {
    pub fn new(temp_path: PathBuf, default_content_type: String) -> Self {
        Self {
            temp_path,
            content_type: Mutex::new(default_content_type),
            total_size: AtomicU64::new(0),
            downloaded_bytes: AtomicU64::new(0),
            status: AtomicU8::new(IN_FLIGHT_DOWNLOADING),
            cancelled: AtomicBool::new(false),
            active_readers: AtomicUsize::new(0),
            notify: Notify::new(),
        }
    }

    pub fn set_header(&self, total_size: u64, content_type: String) {
        if let Ok(mut ct) = self.content_type.lock() {
            *ct = content_type;
        }
        self.total_size.store(total_size, Ordering::Release);
        self.notify.notify_waiters();
    }

    pub fn advance(&self, downloaded: u64) {
        self.downloaded_bytes.store(downloaded, Ordering::Release);
        self.notify.notify_waiters();
    }

    /// Transitions DOWNLOADING -> COMMITTING atomically so no new readers open `temp_path` during rename.
    pub fn begin_commit(&self) -> bool {
        let transitioned = self
            .status
            .compare_exchange(
                IN_FLIGHT_DOWNLOADING,
                IN_FLIGHT_COMMITTING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok();
        if transitioned {
            self.notify.notify_waiters();
        }
        transitioned
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub fn mark_completed(&self) {
        self.status.store(IN_FLIGHT_COMPLETED, Ordering::Release);
        self.notify.notify_waiters();
    }

    pub fn mark_failed(&self) {
        self.status.store(IN_FLIGHT_FAILED, Ordering::Release);
        self.notify.notify_waiters();
    }

    pub fn total_size(&self) -> u64 {
        self.total_size.load(Ordering::Acquire)
    }

    pub fn downloaded_bytes(&self) -> u64 {
        self.downloaded_bytes.load(Ordering::Acquire)
    }

    pub fn status(&self) -> u8 {
        self.status.load(Ordering::Acquire)
    }

    pub fn content_type(&self) -> String {
        self.content_type
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "audio/mpeg".to_string())
    }

    pub fn acquire_reader(self: &Arc<Self>) -> InFlightReaderGuard {
        self.active_readers.fetch_add(1, Ordering::AcqRel);
        InFlightReaderGuard {
            inner: Arc::clone(self),
        }
    }

    pub fn active_readers(&self) -> usize {
        self.active_readers.load(Ordering::Acquire)
    }

    /// Wait until either the predicate returns true or the deadline expires (race-free Notify loop).
    pub async fn wait_until<F>(&self, timeout: Duration, mut pred: F) -> bool
    where
        F: FnMut(&Self) -> bool,
    {
        if pred(self) {
            return true;
        }
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.notify.notified();
            if pred(self) {
                return true;
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return pred(self);
            }
            let remaining = deadline.saturating_duration_since(now);
            if tokio::time::timeout(remaining, notified).await.is_err() {
                return pred(self);
            }
        }
    }
}

const MAX_REGISTERED_STREAMS: usize = 128;
const STREAM_TTL: Duration = Duration::from_secs(15 * 60);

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

static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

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
        let mut entries: HashMap<String, CacheEntryMeta> = match fs::read_to_string(&index_path) {
            Ok(raw) => match serde_json::from_str(&raw) {
                Ok(parsed) => parsed,
                Err(err) => {
                    warn!("Cache index {:?} is corrupted ({err}); backing up and resetting", index_path);
                    let corrupt_path = index_path.with_extension("json.corrupt");
                    let _ = fs::rename(&index_path, &corrupt_path);
                    HashMap::new()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(err) => {
                warn!("Failed reading cache index {:?}: {err}", index_path);
                HashMap::new()
            }
        };

        // Prune index entries whose files no longer exist on disk
        let before_len = entries.len();
        entries.retain(|_, meta| dir.join(&meta.filename).exists());
        let pruned = entries.len() != before_len;

        // Sweep stale temp files (*.part / *.tmp) and orphaned *.bin files not referenced by index.json
        let known_files: HashSet<String> = entries.values().map(|m| m.filename.clone()).collect();
        if let Ok(read_dir) = fs::read_dir(&dir) {
            for entry in read_dir.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if name == "index.json" || name == "index.json.corrupt" {
                    continue;
                }
                let is_stale_tmp = name.ends_with(".part") || name.ends_with(".tmp");
                let is_orphan_bin = name.ends_with(".bin") && !known_files.contains(name);
                if is_stale_tmp || is_orphan_bin {
                    let _ = fs::remove_file(&path);
                }
            }
        }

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

    /// Hot-path in-memory lookup (avoids blocking disk stat on Tokio async workers).
    /// Stale entries are lazily pruned via `remove_entry` if async file open hits NotFound.
    fn get_path(&mut self, key: &str) -> Option<(PathBuf, String)> {
        let (filename, ct) = {
            let meta = self.entries.get(key)?;
            (meta.filename.clone(), meta.content_type.clone())
        };
        let full_path = self.dir.join(&filename);
        let seq = self.next_seq();
        if let Some(meta) = self.entries.get_mut(key) {
            meta.last_accessed_ms = seq;
        }
        self.dirty = true;
        Some((full_path, ct))
    }

    fn get_path_by_base_url(&mut self, raw_url: &str) -> Option<(PathBuf, String)> {
        if let Some(hit) = self.get_path(raw_url) {
            return Some(hit);
        }
        let normalized = if let Some(rest) = raw_url.strip_prefix("http://") {
            format!("https://{rest}")
        } else {
            raw_url.to_string()
        };
        if normalized != raw_url {
            if let Some(hit) = self.get_path(&normalized) {
                return Some(hit);
            }
        }
        let base = normalized.split('?').next().unwrap_or(&normalized);
        if base.is_empty() {
            return None;
        }
        let base_with_q = format!("{base}?");
        let best_key = self
            .entries
            .values()
            .filter(|m| m.key == base || m.key.starts_with(&base_with_q))
            .max_by_key(|m| (m.size_bytes, m.last_accessed_ms))
            .map(|m| m.key.clone())?;
        self.get_path(&best_key)
    }

    fn remove_entry(&mut self, key: &str) {
        if self.entries.remove(key).is_some() {
            self.dirty = true;
        }
    }

    fn put_bytes(&mut self, key: &str, bytes: &[u8], content_type: &str) -> Result<PathBuf, String> {
        let filename = format!("{}.bin", sha256_hex(key));
        let seq_id = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = self
            .dir
            .join(format!("{}.{}.{}.part", filename, std::process::id(), seq_id));
        let final_path = self.dir.join(&filename);

        if let Err(err) = write_atomic(&tmp_path, &final_path, bytes) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }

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

        // Atomic replace without pre-deleting final_path (Windows MoveFileExW supports overwrite)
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

    fn clear(&mut self, protected_files: &HashSet<PathBuf>) {
        let mut kept = HashMap::new();
        for (key, meta) in self.entries.drain() {
            let path = self.dir.join(&meta.filename);
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    warn!("Deferred removing busy cache file {:?}: {err}", path);
                    kept.insert(key, meta);
                }
            }
        }
        self.entries = kept;
        let kept_files: HashSet<String> = self
            .entries
            .values()
            .map(|m| m.filename.clone())
            .collect();

        // Also sweep orphaned .bin / stale .part files that may not be tracked in entries
        if let Ok(read_dir) = fs::read_dir(&self.dir) {
            for entry in read_dir.flatten() {
                let path = entry.path();
                if !path.is_file() || protected_files.contains(&path) {
                    continue;
                }
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if name == "index.json" || name.ends_with(".tmp") || kept_files.contains(name) {
                    continue;
                }
                if name.ends_with(".bin") || name.ends_with(".part") {
                    let _ = fs::remove_file(&path);
                }
            }
        }
        self.dirty = true;
    }

    fn total_bytes(&self) -> u64 {
        self.entries.values().map(|m| m.size_bytes).sum()
    }

    fn evict_if_needed(&mut self) {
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
            let file_path = self.dir.join(&filename);
            match fs::remove_file(&file_path) {
                Ok(()) => {
                    self.entries.remove(&key);
                    total = total.saturating_sub(size);
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    self.entries.remove(&key);
                    total = total.saturating_sub(size);
                }
                Err(err) => {
                    warn!("Skipped evicting locked cache file {:?}: {err}", file_path);
                }
            }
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
    in_flight_audio: Arc<Mutex<HashMap<String, Arc<InFlightAudio>>>>,
    in_flight_covers: Arc<Mutex<HashMap<String, Arc<Notify>>>>,
}

impl CacheManager {
    pub fn new(cache_root: PathBuf, cover_limit_mb: u64, audio_limit_mb: u64) -> Self {
        let safe_cover_mb = clamp_cover_limit_mb(cover_limit_mb);
        let safe_audio_mb = clamp_audio_limit_mb(audio_limit_mb);
        let covers_dir = cache_root.join("covers");
        let audio_dir = cache_root.join("audio");
        let covers = NamespaceCache::open(covers_dir, safe_cover_mb.saturating_mul(1024 * 1024));
        let audio = NamespaceCache::open(
            audio_dir.clone(),
            safe_audio_mb.saturating_mul(1024 * 1024),
        );

        Self {
            audio_dir,
            covers: Arc::new(Mutex::new(covers)),
            audio: Arc::new(Mutex::new(audio)),
            index_io_lock: Arc::new(Mutex::new(())),
            stream_registry: Arc::new(Mutex::new(HashMap::new())),
            in_flight_audio: Arc::new(Mutex::new(HashMap::new())),
            in_flight_covers: Arc::new(Mutex::new(HashMap::new())),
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

    pub fn get_cover_any_size(&self, url: &str) -> Option<(PathBuf, String)> {
        self.covers.lock().ok()?.get_path_by_base_url(url)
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
        if let Ok(mut g) = self.covers.lock() {
            g.remove_entry(url);
        }
    }

    pub fn put_cover(&self, url: &str, bytes: &[u8], content_type: &str) -> Result<PathBuf, String> {
        self.covers
            .lock()
            .map_err(|_| "cover cache lock poisoned".to_string())?
            .put_bytes(url, bytes, content_type)
    }

    pub fn get_audio(&self, key: &str) -> Option<(PathBuf, String)> {
        self.audio.lock().ok()?.get_path(key)
    }

    pub fn remove_audio(&self, key: &str) {
        if let Ok(mut g) = self.audio.lock() {
            g.remove_entry(key);
        }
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
        self.audio
            .lock()
            .map_err(|_| "audio cache lock poisoned".to_string())?
            .commit_temp_file(key, temp_path, content_type)
    }

    /// Atomically returns an existing progressive download tracker or creates a new one.
    /// The boolean indicates whether the caller owns spawning the single background writer task.
    pub fn get_or_begin_audio_download(
        &self,
        key: &str,
        default_content_type: &str,
    ) -> Option<(Arc<InFlightAudio>, bool)> {
        let mut map = self.in_flight_audio.lock().ok()?;
        if let Some(existing) = map.get(key) {
            return Some((Arc::clone(existing), false));
        }
        let temp_path = self.audio_temp_path(key);
        let tracker = Arc::new(InFlightAudio::new(
            temp_path,
            default_content_type.to_string(),
        ));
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
        if let Ok(mut g) = self.covers.lock() {
            g.set_limit_mb(safe_cover_mb);
        }
        if let Ok(mut g) = self.audio.lock() {
            g.set_limit_mb(safe_audio_mb);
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
        let empty = HashSet::new();
        let cancel_in_flight = || -> HashSet<PathBuf> {
            let mut active_temps = HashSet::new();
            if let Ok(mut map) = self.in_flight_audio.lock() {
                // Drain so new playback of the same track starts a fresh download immediately
                for (_, tracker) in map.drain() {
                    tracker.cancel();
                    active_temps.insert(tracker.temp_path.clone());
                }
            }
            active_temps
        };

        match target {
            "covers" => {
                if let Ok(mut g) = self.covers.lock() {
                    g.clear(&empty);
                }
            }
            "audio" => {
                let protected = cancel_in_flight();
                if let Ok(mut g) = self.audio.lock() {
                    g.clear(&protected);
                }
                if let Ok(mut reg) = self.stream_registry.lock() {
                    reg.clear();
                }
            }
            _ => {
                let protected = cancel_in_flight();
                if let Ok(mut g) = self.covers.lock() {
                    g.clear(&empty);
                }
                if let Ok(mut g) = self.audio.lock() {
                    g.clear(&protected);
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

    #[test]
    fn open_recovers_corrupt_index_and_sweeps_orphan_and_part_files() {
        let temp_root = unique_test_dir("sweep");
        fs::create_dir_all(&temp_root).unwrap();
        let corrupt_idx = temp_root.join("index.json");
        let orphan_bin = temp_root.join("deadbeef.bin");
        let stale_part = temp_root.join("stale.dl.part");
        fs::write(&corrupt_idx, b"{broken json").unwrap();
        fs::write(&orphan_bin, b"orphan data").unwrap();
        fs::write(&stale_part, b"partial").unwrap();

        let cache = NamespaceCache::open(temp_root.clone(), 1024);
        assert_eq!(cache.entries.len(), 0);
        assert!(!orphan_bin.exists());
        assert!(!stale_part.exists());
        assert!(temp_root.join("index.json.corrupt").exists());

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn in_flight_begin_commit_transitions_once() {
        let tracker = InFlightAudio::new(PathBuf::from("dummy.part"), "audio/flac".into());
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
        let mut cache = NamespaceCache::open(temp_root.clone(), 0);
        cache.put_bytes("a", b"12345", "image/jpeg").unwrap();
        assert_eq!(cache.entries.len(), 0);
        assert_eq!(cache.total_bytes(), 0);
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

        manager.clear("audio");
        assert!(first.is_cancelled());

        let (second, is_owner_2) = manager
            .get_or_begin_audio_download("100_lossless_flac", "audio/flac")
            .unwrap();
        assert!(is_owner_2);
        assert!(!Arc::ptr_eq(&first, &second));
        assert!(!second.is_cancelled());

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn get_cover_any_size_matches_param_variants_by_base_url() {
        let temp_root = unique_test_dir("cover_base");
        let manager = CacheManager::new(temp_root.clone(), 64, 128);

        manager
            .put_cover(
                "https://p1.music.126.net/abc/cover.jpg?param=120y120",
                b"small",
                "image/jpeg",
            )
            .unwrap();
        let big_path = manager
            .put_cover(
                "https://p1.music.126.net/abc/cover.jpg?param=640y640",
                b"larger-cover-bytes",
                "image/jpeg",
            )
            .unwrap();

        let (matched_path, ct) = manager
            .get_cover_any_size("http://p1.music.126.net/abc/cover.jpg")
            .expect("should match cached sized variant by base URL");
        assert_eq!(matched_path, big_path);
        assert_eq!(ct, "image/jpeg");

        let _ = fs::remove_dir_all(&temp_root);
    }
}
