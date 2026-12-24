use crate::infra::atomic_json::write_json_atomic;
use std::fs;
use std::path::PathBuf;
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::netease::models::{QualityLevel, Track};

const MAX_PERSISTED_QUEUE: usize = 300;
#[cfg(test)]
static FLUSH_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub output_device_id: Option<String>,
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
    #[serde(default = "default_gapless_enabled")]
    pub gapless_enabled: bool,
    #[serde(default = "default_track_fade_enabled")]
    pub track_fade_enabled: bool,
    #[serde(default)]
    pub loudness_normalization: bool,
    #[serde(default = "default_audio_cache_mb")]
    pub audio_cache_limit_mb: u64,
    #[serde(default = "default_cover_cache_mb")]
    pub cover_cache_limit_mb: u64,
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f64,
}

fn default_minimize_to_tray() -> bool {
    true
}

fn default_eq_preset() -> String {
    "flat".to_string()
}

fn default_gapless_enabled() -> bool {
    true
}
fn default_track_fade_enabled() -> bool {
    true
}

fn default_audio_cache_mb() -> u64 {
    1024
}

fn default_cover_cache_mb() -> u64 {
    200
}

fn default_ui_scale() -> f64 {
    1.0
}

pub fn sanitize_ui_scale(scale: f64) -> f64 {
    if !scale.is_finite() {
        return 1.0;
    }
    if scale >= 1.15 {
        1.2
    } else if scale >= 1.05 {
        1.1
    } else {
        1.0
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            output_device_id: None,
            preferred_quality: QualityLevel::Lossless,
            skip_trial_tracks: false,
            follow_system_proxy: false,
            minimize_to_tray: default_minimize_to_tray(),
            eq_preset: default_eq_preset(),
            gapless_enabled: default_gapless_enabled(),
            track_fade_enabled: default_track_fade_enabled(),
            loudness_normalization: false,
            audio_cache_limit_mb: default_audio_cache_mb(),
            cover_cache_limit_mb: default_cover_cache_mb(),
            ui_scale: default_ui_scale(),
        }
    }
}

pub use crate::shell::window_geometry::WindowGeometry;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSnapshot {
    #[serde(default)]
    pub queue_keys: Vec<String>,
    #[serde(default)]
    pub shuffle_state: Option<ShuffleSnapshot>,
    pub queue: Vec<Track>,
    pub current_index: i32,
    pub volume: f32,
    pub muted: bool,
    pub play_mode: String,
    pub show_lyrics: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ShuffleSnapshot {
    #[serde(default)]
    pub order_keys: Vec<String>,
    #[serde(default)]
    pub cursor: usize,
}

impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            queue_keys: Vec::new(),
            shuffle_state: None,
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
    // Shared across settings/window writes, committed with the disk snapshot.
    #[serde(skip)]
    live_playback: Arc<PlaybackSnapshot>,
    #[serde(default)]
    pub device_id: Option<String>,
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
        let mut parsed: PersistedState = match fs::read_to_string(&path) {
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

        parsed.live_playback = Arc::new(parsed.playback.clone());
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
        self.update_and_flush(|state| {
            state.settings = settings;
        })
    }

    pub fn get_window_geometry(&self) -> Option<WindowGeometry> {
        self.state.lock().ok().and_then(|g| g.window.clone())
    }

    pub fn save_window_geometry(&self, geom: WindowGeometry) {
        if let Err(err) = self.update_and_flush(|state| {
            state.window = Some(geom);
        }) {
            tracing::warn!("Failed persisting window geometry: {err}");
        }
    }

    pub fn get_playback_snapshot(&self) -> PlaybackSnapshot {
        self.state
            .lock()
            .map(|g| Arc::clone(&g.live_playback))
            .map(|live| (*live).clone())
            .unwrap_or_default()
    }

    // The audio boundary has already occurred. Publish it immediately and
    // flush the latest state on the coordinator's blocking worker.
    pub(crate) fn commit_transition(&self, mut snapshot: PlaybackSnapshot) {
        sanitize_playback_snapshot(&mut snapshot);
        let mut disk = snapshot.clone();
        clamp_playback_snapshot(&mut disk, MAX_PERSISTED_QUEUE);
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.live_playback = Arc::new(snapshot);
        state.playback = disk;
    }
    pub(crate) fn flush_transition(&self) -> Result<(), String> {
        self.update_and_flush(|_| {})
    }

    pub fn save_playback_snapshot(&self, mut snapshot: PlaybackSnapshot) -> Result<(), String> {
        sanitize_playback_snapshot(&mut snapshot);
        let mut disk = snapshot.clone();
        clamp_playback_snapshot(&mut disk, MAX_PERSISTED_QUEUE);
        self.update_and_flush(|state| {
            state.live_playback = Arc::new(snapshot);
            state.playback = disk;
        })
    }

    /// Returns a persisted stable EAPI deviceId, generating and saving one on first launch.
    pub fn get_or_init_device_id<F>(&self, generator: F) -> String
    where
        F: FnOnce() -> String,
    {
        if let Ok(guard) = self.state.lock() {
            if let Some(id) = guard
                .device_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return id.to_string();
            }
        }
        let generated = generator();
        let saved = generated.clone();
        if let Err(err) = self.update_and_flush(|state| {
            if state
                .device_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
            {
                state.device_id = Some(saved);
            }
        }) {
            tracing::warn!("Failed persisting generated device_id: {err}");
        }
        self.state
            .lock()
            .ok()
            .and_then(|g| g.device_id.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(generated)
    }

    /// Atomically persists the mutated state to disk BEFORE committing it to memory,
    /// so any disk/IO failure never leaves runtime memory diverged from persisted state.
    fn update_and_flush<F>(&self, mutate: F) -> Result<(), String>
    where
        F: FnOnce(&mut PersistedState),
    {
        let _io_guard = self.io_lock.lock().map_err(|_| "state io lock poisoned")?;
        let mut candidate = {
            let guard = self.state.lock().map_err(|_| "state lock poisoned")?;
            guard.clone()
        };
        let prior = candidate.live_playback.clone();
        mutate(&mut candidate);
        write_json_atomic(&self.path, &candidate)?;
        let mut guard = self.state.lock().map_err(|_| "state lock poisoned")?;

        // A concurrent audio transition takes precedence over an older write.
        if !Arc::ptr_eq(&prior, &guard.live_playback) {
            candidate.live_playback = guard.live_playback.clone();
            candidate.playback = guard.playback.clone();
        }
        *guard = candidate;
        Ok(())
    }
}

/// Normalizes volume and play_mode fields before persisting to disk.
pub fn sanitize_playback_snapshot(snapshot: &mut PlaybackSnapshot) {
    if snapshot.current_index as usize >= snapshot.queue.len() {
        snapshot.current_index = -1;
    }
    if snapshot.queue_keys.len() != snapshot.queue.len() || snapshot.queue_keys.is_empty() {
        snapshot.queue_keys.clear();
        snapshot.shuffle_state = None;
    }
    if !snapshot.volume.is_finite() {
        snapshot.volume = 0.78;
    } else {
        snapshot.volume = snapshot.volume.clamp(0.0, 1.0);
    }
    snapshot.play_mode = match snapshot.play_mode.as_str() {
        "sequence" | "loopOne" | "shuffle" => snapshot.play_mode.clone(),
        _ => "sequence".to_string(),
    };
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
        if snapshot.queue_keys.len() == total {
            snapshot.queue_keys = snapshot.queue_keys[start..end].to_vec();
            let kept: std::collections::HashSet<_> = snapshot.queue_keys.iter().collect();
            snapshot.shuffle_state = snapshot.shuffle_state.take().and_then(|mut deck| {
                let current = snapshot.queue_keys.get(cur - start)?;
                deck.order_keys.retain(|key| kept.contains(key));
                deck.cursor = deck.order_keys.iter().position(|key| key == current)?;
                Some(deck)
            });
        }
        snapshot.current_index =
            if snapshot.current_index >= 0 && (snapshot.current_index as usize) < total {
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
    fn live_queue_survives_other_writes_while_disk_keeps_300() {
        let dir = std::env::temp_dir().join(format!("aria-live-{}", rand::random::<u128>()));
        let store = StateStore::load(dir.clone());
        let keys: Vec<_> = (0..500).map(|i| i.to_string()).collect();
        store
            .save_playback_snapshot(PlaybackSnapshot {
                queue: (0..500).map(make_track).collect(),
                queue_keys: keys.clone(),
                current_index: 410,
                play_mode: "shuffle".into(),
                shuffle_state: Some(ShuffleSnapshot {
                    order_keys: keys,
                    cursor: 410,
                }),
                ..Default::default()
            })
            .unwrap();
        store.save_settings(Default::default()).unwrap();
        let live = store.get_playback_snapshot();
        assert_eq!(live.queue.len(), 500);
        assert_eq!(live.shuffle_state.unwrap().cursor, 410);
        let disk = StateStore::load(dir.clone()).get_playback_snapshot();
        assert_eq!(disk.queue.len(), 300);
        assert_eq!(disk.queue[disk.current_index as usize].id, 410);
        let deck = disk.shuffle_state.unwrap();
        assert_eq!(deck.order_keys, disk.queue_keys);
        assert_eq!(deck.order_keys[deck.cursor], "410");
        fs::remove_dir_all(dir).unwrap();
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
    fn output_device_id_is_optional_and_roundtrips_in_camel_case() {
        let mut settings: AppSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.output_device_id, None);
        settings.output_device_id = Some("wasapi:usb".into());
        let json = serde_json::to_value(&settings).unwrap();
        assert_eq!(json["outputDeviceId"], "wasapi:usb");
        assert_eq!(
            serde_json::from_value::<AppSettings>(json)
                .unwrap()
                .output_device_id,
            settings.output_device_id
        );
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
        assert_eq!(parsed.output_device_id, None);
        assert!(parsed.minimize_to_tray);
        assert_eq!(parsed.eq_preset, "flat");
        assert!(parsed.track_fade_enabled);
        assert!(parsed.gapless_enabled);
        assert!(!parsed.loudness_normalization);
        assert_eq!(parsed.audio_cache_limit_mb, 2048);
    }

    #[test]
    fn legacy_state_json_with_removed_mcp_and_dj_fields_deserializes_cleanly() {
        let legacy = r#"{
            "settings": {
                "preferredQuality": "hires",
                "mcpBridgeEnabled": true,
                "uiScale": 1.1
            },
            "playback": {
                "queue": [],
                "currentIndex": -1,
                "volume": 0.65,
                "muted": false,
                "playMode": "shuffle",
                "showLyrics": true,
                "djPicks": {
                    "101": { "reason": "legacy dj", "pickedAt": 123, "source": "mcp" }
                }
            }
        }"#;
        let parsed: PersistedState = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.settings.preferred_quality, QualityLevel::Hires);
        assert!((parsed.settings.ui_scale - 1.1).abs() < f64::EPSILON);
        assert_eq!(parsed.playback.play_mode, "shuffle");
        assert!((parsed.playback.volume - 0.65).abs() < f32::EPSILON);
    }

    #[test]
    fn failed_disk_flush_never_pollutes_in_memory_state() {
        let dir = std::env::temp_dir().join(format!(
            "aria01_state_fail_{}_{}",
            std::process::id(),
            FLUSH_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let store = StateStore::load(dir.clone());
        let initial = AppSettings {
            audio_cache_limit_mb: 768,
            skip_trial_tracks: false,
            ..Default::default()
        };
        store.save_settings(initial.clone()).unwrap();

        // Remove parent directory so creating temp file fails deterministically
        fs::remove_dir_all(&dir).unwrap();

        let bad_update = AppSettings {
            audio_cache_limit_mb: 4096,
            skip_trial_tracks: true,
            ..Default::default()
        };
        assert!(store.save_settings(bad_update).is_err());

        // In-memory state must remain untouched when persistence fails
        let after = store.get_settings();
        assert_eq!(after.audio_cache_limit_mb, 768);
        assert!(!after.skip_trial_tracks);
    }

    #[test]
    fn save_playback_snapshot_sanitizes_invalid_volume_and_play_mode() {
        let dir = std::env::temp_dir().join(format!(
            "aria01_state_sanitize_{}_{}",
            std::process::id(),
            FLUSH_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let store = StateStore::load(dir.clone());

        store
            .save_playback_snapshot(PlaybackSnapshot {
                volume: f32::NAN,
                play_mode: "invalid_mode".into(),
                ..Default::default()
            })
            .unwrap();
        let reloaded = StateStore::load(dir.clone()).get_playback_snapshot();
        assert!((reloaded.volume - 0.78).abs() < f32::EPSILON);
        assert_eq!(reloaded.play_mode, "sequence");

        store
            .save_playback_snapshot(PlaybackSnapshot {
                volume: 2.5,
                play_mode: "shuffle".into(),
                ..Default::default()
            })
            .unwrap();
        let clamped = store.get_playback_snapshot();
        assert!((clamped.volume - 1.0).abs() < f32::EPSILON);
        assert_eq!(clamped.play_mode, "shuffle");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_ui_scale_snaps_to_allowed_presets() {
        assert_eq!(sanitize_ui_scale(f64::NAN), 1.0);
        assert_eq!(sanitize_ui_scale(0.5), 1.0);
        assert_eq!(sanitize_ui_scale(1.0), 1.0);
        assert_eq!(sanitize_ui_scale(1.08), 1.1);
        assert_eq!(sanitize_ui_scale(1.1), 1.1);
        assert_eq!(sanitize_ui_scale(1.18), 1.2);
        assert_eq!(sanitize_ui_scale(2.5), 1.2);
    }
}
