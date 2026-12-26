use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::warn;

pub static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheEntryMeta {
    pub key: String,
    pub filename: String,
    pub size_bytes: u64,
    pub content_type: String,
    pub last_accessed_ms: u64,
}

pub struct NamespaceCache {
    pub dir: PathBuf,
    pub index_path: PathBuf,
    pub max_bytes: u64,
    pub entries: HashMap<String, CacheEntryMeta>,
    access_seq: u64,
    dirty: bool,
}

impl NamespaceCache {
    /// Fast startup open: reads and parses `index.json` only.
    /// Heavy disk stat & orphan sweeping is deferred to `sweep_disk_state()` on a background thread.
    pub fn open_fast(dir: PathBuf, max_bytes: u64) -> Self {
        let _ = fs::create_dir_all(&dir);
        let index_path = dir.join("index.json");
        let entries: HashMap<String, CacheEntryMeta> = match fs::read_to_string(&index_path) {
            Ok(raw) => match serde_json::from_str::<HashMap<String, CacheEntryMeta>>(&raw) {
                Ok(mut parsed) => {
                    let before = parsed.len();
                    parsed.retain(|key, meta: &mut CacheEntryMeta| {
                        key == &meta.key && is_valid_cache_filename(key, &meta.filename)
                    });
                    if parsed.len() != before {
                        warn!(
                            "Filtered {} invalid cache index entries from {:?}",
                            before - parsed.len(),
                            index_path
                        );
                    }
                    parsed
                }
                Err(err) => {
                    warn!(
                        "Cache index {:?} is corrupted ({err}); backing up and resetting",
                        index_path
                    );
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
            dirty: false,
        }
    }

    /// Snapshot of `(key, filename)` pairs used for lock-free disk existence inspection.
    pub fn entry_file_pairs(&self) -> Vec<(String, String)> {
        self.entries
            .iter()
            .map(|(k, m)| (k.clone(), m.filename.clone()))
            .collect()
    }

    pub fn prune_missing_keys(&mut self, missing_keys: &[String]) {
        let mut removed = false;
        for key in missing_keys {
            if self.entries.remove(key).is_some() {
                removed = true;
            }
        }
        if removed {
            self.dirty = true;
        }
    }

    pub fn known_filenames(&self) -> HashSet<String> {
        self.entries.values().map(|m| m.filename.clone()).collect()
    }

    fn next_seq(&mut self) -> u64 {
        self.access_seq = self.access_seq.saturating_add(1);
        self.access_seq
    }

    /// Updates max capacity and returns paths to delete AFTER releasing the mutex.
    pub fn set_limit_mb(&mut self, limit_mb: u64) -> Vec<(String, CacheEntryMeta, PathBuf)> {
        self.max_bytes = limit_mb.saturating_mul(1024 * 1024);
        self.dirty = true;
        self.plan_evictions()
    }

    /// Hot-path in-memory lookup (zero disk IO while locked).
    pub fn get_path(&mut self, key: &str) -> Option<(PathBuf, String)> {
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

    pub fn remove_entry(&mut self, key: &str) -> Option<PathBuf> {
        self.entries.remove(key).map(|meta| {
            self.dirty = true;
            self.dir.join(&meta.filename)
        })
    }

    /// Inserts an already-written cache file into the in-memory index and returns eviction candidates
    /// to delete AFTER releasing the mutex.
    pub fn record_entry(
        &mut self,
        key: &str,
        filename: String,
        size_bytes: u64,
        content_type: &str,
    ) -> Vec<(String, CacheEntryMeta, PathBuf)> {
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
        self.dirty = true;
        self.plan_evictions()
    }

    /// Re-inserts entries whose files could not be removed (e.g. locked by a reader on Windows).
    pub fn restore_busy_entries(&mut self, busy: Vec<(String, CacheEntryMeta)>) {
        if busy.is_empty() {
            return;
        }
        for (key, meta) in busy {
            self.entries.entry(key).or_insert(meta);
        }
        self.dirty = true;
    }

    /// Drains all entries and returns `(key, meta, path)` to delete AFTER releasing the mutex.
    pub fn drain_all(&mut self) -> Vec<(String, CacheEntryMeta, PathBuf)> {
        self.dirty = true;
        self.entries
            .drain()
            .map(|(key, meta)| {
                let path = self.dir.join(&meta.filename);
                (key, meta, path)
            })
            .collect()
    }

    pub fn total_bytes(&self) -> u64 {
        self.entries.values().map(|m| m.size_bytes).sum()
    }

    /// Removes LRU entries exceeding `max_bytes` from memory and returns their file paths
    /// so actual `fs::remove_file` happens outside the mutex.
    fn plan_evictions(&mut self) -> Vec<(String, CacheEntryMeta, PathBuf)> {
        let mut total = self.total_bytes();
        if total <= self.max_bytes {
            return Vec::new();
        }

        let mut ordered: Vec<(String, u64, u64)> = self
            .entries
            .values()
            .map(|m| (m.key.clone(), m.last_accessed_ms, m.size_bytes))
            .collect();
        ordered.sort_by_key(|(_, ts, _)| *ts);

        let mut to_remove = Vec::new();
        for (key, _, size) in ordered {
            if total <= self.max_bytes {
                break;
            }
            if let Some(meta) = self.entries.remove(&key) {
                let file_path = self.dir.join(&meta.filename);
                to_remove.push((key, meta, file_path));
                total = total.saturating_sub(size);
            }
        }
        to_remove
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn take_dirty_snapshot(&mut self) -> Option<(PathBuf, Vec<u8>)> {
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

/// Deletes candidate files outside any mutex, returning entries whose files are still locked.
pub fn remove_files_unlocked(
    candidates: Vec<(String, CacheEntryMeta, PathBuf)>,
) -> Vec<(String, CacheEntryMeta)> {
    let mut busy = Vec::new();
    for (key, meta, path) in candidates {
        if !is_valid_cache_filename(&key, &meta.filename) {
            warn!(
                "Refusing to remove cache entry with invalid filename: {:?}",
                meta.filename
            );
            continue;
        }
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                warn!("Deferred removing busy cache file {:?}: {err}", path);
                busy.push((key, meta));
            }
        }
    }
    busy
}

fn is_current_process_temp_file(name: &str, pid: u32) -> bool {
    let pid_token = format!(".{pid}.");
    name.contains(&pid_token)
}

/// Sweeps stale `.part`/`.tmp` and orphaned `.bin` files in `dir` outside any mutex.
/// Skips `.part`/`.tmp` files belonging to the current process PID so live concurrent writes
/// are never deleted mid-flight.
pub fn sweep_orphans_unlocked(
    dir: &Path,
    known_files: &HashSet<String>,
    protected_files: &HashSet<PathBuf>,
    sweep_tmp_files: bool,
) {
    let current_pid = std::process::id();
    if let Ok(read_dir) = fs::read_dir(dir) {
        for entry in read_dir.flatten() {
            let path = entry.path();
            if !path.is_file() || protected_files.contains(&path) {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name == "index.json" || name == "index.json.corrupt" || known_files.contains(name) {
                continue;
            }
            let is_stale_tmp = (name.ends_with(".part")
                || (sweep_tmp_files && name.ends_with(".tmp")))
                && !is_current_process_temp_file(name, current_pid);
            let is_orphan_bin = name.ends_with(".bin");
            if is_stale_tmp || is_orphan_bin {
                let _ = fs::remove_file(&path);
            }
        }
    }
}

pub fn write_file_atomic(
    tmp_path: &Path,
    final_path: &Path,
    bytes: &[u8],
    fsync: bool,
) -> Result<(), String> {
    let mut file = File::create(tmp_path).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    if fsync {
        file.sync_all().map_err(|e| e.to_string())?;
    }
    drop(file);
    fs::rename(tmp_path, final_path).map_err(|e| e.to_string())
}

pub fn persist_index_bytes(index_path: &Path, bytes: &[u8]) -> Result<(), String> {
    let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = index_path.with_extension(format!("json.{}.{}.tmp", std::process::id(), seq));
    if let Err(err) = write_file_atomic(&tmp, index_path, bytes, true) {
        let _ = fs::remove_file(&tmp);
        return Err(format!(
            "Failed persisting cache index {:?}: {err}",
            index_path
        ));
    }
    Ok(())
}

pub fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn is_valid_cache_filename(key: &str, filename: &str) -> bool {
    let digest = sha256_hex(key);
    if filename == format!("{digest}.bin") {
        return true;
    }
    filename
        .strip_prefix(&format!("{digest}."))
        .and_then(|s| s.strip_suffix(".bin"))
        .is_some_and(|nonce| nonce.len() == 32 && nonce.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::{is_valid_cache_filename, sha256_hex};

    #[test]
    fn validates_hashed_cache_filenames_and_rejects_traversal() {
        let key = "https://p1.music.126.net/cover.jpg";
        let digest = sha256_hex(key);
        assert!(is_valid_cache_filename(key, &format!("{digest}.bin")));
        assert!(is_valid_cache_filename(
            key,
            &format!("{digest}.0123456789abcdef0123456789abcdef.bin")
        ));
        assert!(!is_valid_cache_filename(key, "../escape.bin"));
        assert!(!is_valid_cache_filename(
            key,
            &format!("{digest}.short.bin")
        ));
        assert!(!is_valid_cache_filename(
            key,
            &format!("{digest}/../escape.bin")
        ));
        assert!(!is_valid_cache_filename(
            "other-key",
            &format!("{digest}.bin")
        ));
    }
}
