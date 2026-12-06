use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::netease::models::{QualityLevel, Track};

const MAX_PERSISTED_QUEUE: usize = 300;
static FLUSH_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub preferred_quality: QualityLevel,
    #[serde(default)]
    pub skip_trial_tracks: bool,
    #[serde(default)]
    pub follow_system_proxy: bool,
    #[serde(default = "default_minimize_to_tray")]
    pub minimize_to_tray: bool,
    #[serde(default = "default_eq_preset")]
    pub eq_preset: String,
    #[serde(default = "default_audio_cache_mb")]
    pub audio_cache_limit_mb: u64,
    #[serde(default = "default_cover_cache_mb")]
    pub cover_cache_limit_mb: u64,
}

fn default_minimize_to_tray() -> bool {
    true
}

fn default_eq_preset() -> String {
    "flat".to_string()
}

fn default_audio_cache_mb() -> u64 {
    1024
}

fn default_cover_cache_mb() -> u64 {
    200
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            preferred_quality: QualityLevel::Lossless,
            skip_trial_tracks: false,
            follow_system_proxy: false,
            minimize_to_tray: default_minimize_to_tray(),
            eq_preset: default_eq_preset(),
            audio_cache_limit_mb: default_audio_cache_mb(),
            cover_cache_limit_mb: default_cover_cache_mb(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowGeometry {
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub maximized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSnapshot {
    pub queue: Vec<Track>,
    pub current_index: i32,
    pub volume: f32,
    pub muted: bool,
    pub play_mode: String,
    pub show_lyrics: bool,
}

impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            queue: Vec::new(),
            current_index: -1,
            volume: 0.78,
            muted: false,
            play_mode: "sequence".to_string(),
            show_lyrics: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedState {
    #[serde(default)]
    pub settings: AppSettings,
    #[serde(default)]
    pub window: Option<WindowGeometry>,
    #[serde(default)]
    pub playback: PlaybackSnapshot,
}

#[derive(Clone)]
pub struct StateStore {
    path: PathBuf,
    state: Arc<Mutex<PersistedState>>,
    io_lock: Arc<Mutex<()>>,
}

impl StateStore {
    pub fn load(app_data_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&app_data_dir);
        let path = app_data_dir.join("state.json");
        let parsed: PersistedState = match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str(&raw) {
                Ok(state) => state,
                Err(err) => {
                    tracing::warn!(
                        "Persisted state {:?} is corrupted ({err}); backing up and resetting to defaults",
                        path
                    );
                    let corrupt_path = path.with_extension("json.corrupt");
                    let _ = fs::rename(&path, &corrupt_path);
                    PersistedState::default()
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => PersistedState::default(),
            Err(err) => {
                tracing::warn!("Failed reading persisted state {:?}: {err}", path);
                PersistedState::default()
            }
        };

        Self {
            path,
            state: Arc::new(Mutex::new(parsed)),
            io_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn get_settings(&self) -> AppSettings {
        self.state
            .lock()
            .map(|g| g.settings.clone())
            .unwrap_or_default()
    }

    pub fn save_settings(&self, settings: AppSettings) -> Result<(), String> {
        {
            let mut guard = self.state.lock().map_err(|_| "state lock poisoned")?;
            guard.settings = settings;
        }
        self.flush()
    }

    pub fn get_window_geometry(&self) -> Option<WindowGeometry> {
        self.state.lock().ok().and_then(|g| g.window.clone())
    }

    pub fn save_window_geometry(&self, geom: WindowGeometry) {
        if let Ok(mut guard) = self.state.lock() {
            guard.window = Some(geom);
        }
        if let Err(err) = self.flush() {
            tracing::warn!("Failed persisting window geometry: {err}");
        }
    }

    pub fn get_playback_snapshot(&self) -> PlaybackSnapshot {
        self.state
            .lock()
            .map(|g| g.playback.clone())
            .unwrap_or_default()
    }

    pub fn save_playback_snapshot(&self, mut snapshot: PlaybackSnapshot) -> Result<(), String> {
        clamp_playback_snapshot(&mut snapshot, MAX_PERSISTED_QUEUE);
        {
            let mut guard = self.state.lock().map_err(|_| "state lock poisoned")?;
            guard.playback = snapshot;
        }
        self.flush()
    }

    fn flush(&self) -> Result<(), String> {
        // Serialize disk writes so concurrent flush() calls never clobber the temp file or out-of-order overwrite state
        let _io_guard = self.io_lock.lock().map_err(|_| "state io lock poisoned")?;
        let json = {
            let guard = self.state.lock().map_err(|_| "state lock poisoned")?;
            serde_json::to_string_pretty(&*guard).map_err(|e| e.to_string())?
        };
        let seq = FLUSH_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = self
            .path
            .with_extension(format!("json.{}.{}.tmp", std::process::id(), seq));

        let write_res = (|| -> Result<(), String> {
            let mut file = File::create(&tmp).map_err(|e| e.to_string())?;
            file.write_all(json.as_bytes()).map_err(|e| e.to_string())?;
            file.sync_all().map_err(|e| e.to_string())?;
            drop(file);
            fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
        })();

        if write_res.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        write_res
    }
}

/// Keeps at most `max_len` items in the persisted queue while preserving `current_index` within bounds.
pub fn clamp_playback_snapshot(snapshot: &mut PlaybackSnapshot, max_len: usize) {
    let total = snapshot.queue.len();
    if total == 0 {
        snapshot.current_index = -1;
        return;
    }

    if total > max_len {
        let cur = if snapshot.current_index >= 0 && (snapshot.current_index as usize) < total {
            snapshot.current_index as usize
        } else {
            0
        };
        let half = max_len / 2;
        let start = if cur <= half {
            0
        } else if cur + (max_len - half) >= total {
            total - max_len
        } else {
            cur - half
        };
        let end = start + max_len;
        snapshot.queue = snapshot.queue[start..end].to_vec();
        snapshot.current_index = if snapshot.current_index >= 0
            && (snapshot.current_index as usize) < total
        {
            (cur - start) as i32
        } else {
            -1
        };
    } else if snapshot.current_index < 0 || (snapshot.current_index as usize) >= total {
        snapshot.current_index = -1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netease::models::{AlbumRef, QualityLevel};

    fn make_track(id: u64) -> Track {
        Track {
            id,
            name: format!("Track {id}"),
            artists: Vec::new(),
            album: AlbumRef {
                id: 1,
                name: "Album".into(),
                cover_url: String::new(),
            },
            duration_ms: 180_000,
            cover_url: String::new(),
            playable: true,
            is_vip: false,
            max_quality: QualityLevel::Lossless,
        }
    }

    #[test]
    fn clamp_preserves_current_track_when_truncating_large_queue() {
        let mut snap = PlaybackSnapshot {
            queue: (0..450).map(make_track).collect(),
            current_index: 380,
            ..Default::default()
        };

        clamp_playback_snapshot(&mut snap, 300);

        assert_eq!(snap.queue.len(), 300);
        assert!(snap.current_index >= 0 && (snap.current_index as usize) < 300);
        assert_eq!(snap.queue[snap.current_index as usize].id, 380);
    }

    #[test]
    fn concurrent_flushes_succeed_without_corrupting_state() {
        let dir = std::env::temp_dir().join(format!(
            "aria01_state_test_{}_{}",
            std::process::id(),
            FLUSH_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let store = StateStore::load(dir.clone());

        let handles: Vec<_> = (0..8)
            .map(|i| {
                let s = store.clone();
                std::thread::spawn(move || {
                    let cfg = AppSettings {
                        audio_cache_limit_mb: 512 + i,
                        ..Default::default()
                    };
                    s.save_settings(cfg).expect("flush should not fail");
                })
            })
            .collect();

        for h in handles {
            h.join().unwrap();
        }

        let reloaded = StateStore::load(dir.clone());
        let saved = reloaded.get_settings();
        assert!(saved.audio_cache_limit_mb >= 512 && saved.audio_cache_limit_mb < 520);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_settings_json_backfills_new_defaults() {
        let legacy = r#"{
            "preferredQuality": "exhigh",
            "skipTrialTracks": true,
            "followSystemProxy": false,
            "audioCacheLimitMb": 2048,
            "coverCacheLimitMb": 100
        }"#;
        let parsed: AppSettings = serde_json::from_str(legacy).unwrap();
        assert!(parsed.minimize_to_tray);
        assert_eq!(parsed.eq_preset, "flat");
        assert_eq!(parsed.audio_cache_limit_mb, 2048);
    }
}
