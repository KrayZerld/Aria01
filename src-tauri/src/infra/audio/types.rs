use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
#[repr(u8)]
pub enum EqPreset {
    #[default]
    Flat,
    Vocal,
    Bass,
    LateNight,
}

impl EqPreset {
    pub(super) const ALL: [Self; 4] = [Self::Flat, Self::Vocal, Self::Bass, Self::LateNight];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum AudioErrorCode {
    SourceExpired,
    SourceUnavailable,
    NetworkTimeout,
    InvalidRange,
    CacheCorrupted,
    UnsupportedFormat,
    DecodeFailed,
    DeviceUnavailable,
    DeviceLost,
    SeekUnsupported,
    Cancelled,
    Superseded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
pub enum AudioPlaybackState {
    #[default]
    Idle,
    Loading,
    Buffering,
    Playing,
    Paused,
    Seeking,
    Draining,
    Ended,
    Stopping,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSourceRef {
    pub track_id: u64,
    pub quality_key: String,
    pub is_trial: bool,
    pub trial_start_ms: Option<u64>,
    pub trial_end_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioProgressEvent {
    pub request_id: u64,
    pub generation: u64,
    pub epoch: u64,
    pub event_seq: u64,
    pub current_sec: f64,
    pub duration_sec: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioStateEvent {
    pub request_id: u64,
    pub generation: u64,
    pub epoch: u64,
    pub event_seq: u64,
    pub state: AudioPlaybackState,
    pub error_code: Option<AudioErrorCode>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AudioSnapshot {
    pub request_id: u64,
    pub generation: u64,
    pub epoch: u64,
    pub event_seq: u64,
    pub track_id: Option<u64>,
    pub state: AudioPlaybackState,
    pub desired_playing: bool,
    pub current_sec: f64,
    pub duration_sec: Option<f64>,
    pub seekable: bool,
    pub volume: f32,
    pub muted: bool,
    pub waveform_enabled: bool,
    pub track_fade_enabled: bool,
    pub eq_preset: EqPreset,
    pub loudness_normalization: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AudioWaveformEvent {
    pub active: bool,
    pub peak: f32,
    pub rms: f32,
    pub samples: Vec<f32>,
}

#[derive(Debug, Serialize)]
pub enum AudioEvent {
    Waveform(AudioWaveformEvent),
    State(AudioStateEvent),
    Progress(AudioProgressEvent),
}

#[derive(Debug)]
pub enum AudioCommand {
    /// Strictly increasing per engine. Other transport commands target the returned generation.
    Load {
        request_id: u64,
        source: AudioSourceRef,
        auto_play: bool,
        start_ms: u64,
    },
    Play {
        expected_generation: u64,
    },
    Pause {
        expected_generation: u64,
    },
    Stop {
        expected_generation: u64,
    },
    FadeOutAndStop {
        expected_generation: u64,
        duration_ms: u64,
    },
    Seek {
        expected_generation: u64,
        position_ms: u64,
    },
    // Engine-wide preferences persist across tracks.
    SetVolume(f32),
    SetMuted(bool),
    SetWaveformEnabled(bool),
    SetTrackFade(bool),
    SetEqPreset(EqPreset),
    SetLoudnessNormalization(bool),
    Preload(AudioSourceRef),
    ClearPreload,
    GetSnapshot,
    Shutdown,
}
