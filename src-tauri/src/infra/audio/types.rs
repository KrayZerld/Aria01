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
    pub output_device_id: Option<String>,
    pub signal_path: Option<SignalPath>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OutputDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub sample_rate: Option<u32>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SignalPath {
    pub source_format: Option<String>,
    pub source_sample_rate: Option<u32>,
    pub source_channels: Option<u16>,
    pub output_sample_rate: Option<u32>,
    pub output_channels: Option<u16>,
    pub actual_device_id: Option<String>,
    pub actual_device_name: Option<String>,
    pub using_fallback: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AudioSnapshot {
    pub gapless_enabled: bool,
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
    pub output_device_id: Option<String>,
    pub signal_path: Option<SignalPath>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AudioWaveformEvent {
    pub active: bool,
    pub peak: f32,
    pub rms: f32,
    pub samples: Vec<f32>,
}

impl Default for AudioSnapshot {
    fn default() -> Self {
        Self {
            gapless_enabled: true,
            request_id: Default::default(),
            generation: Default::default(),
            epoch: Default::default(),
            event_seq: Default::default(),
            track_id: Default::default(),
            state: Default::default(),
            desired_playing: Default::default(),
            current_sec: Default::default(),
            duration_sec: Default::default(),
            seekable: Default::default(),
            volume: Default::default(),
            muted: Default::default(),
            waveform_enabled: Default::default(),
            track_fade_enabled: Default::default(),
            eq_preset: Default::default(),
            loudness_normalization: Default::default(),
            output_device_id: Default::default(),
            signal_path: Default::default(),
        }
    }
}

use crate::{
    commands::TrackMediaMeta,
    infra::state_store::PlaybackSnapshot,
    netease::models::{ResolvedAudio, Track},
};
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTransitionEvent {
    pub transition_seq: u64,
    pub prepare_id: u64,
    pub from_generation: u64,
    pub to_generation: u64,
    pub track_id: u64,
    pub target_index: Option<usize>,
    pub snapshot: AudioSnapshot,
    pub playback_snapshot: Option<PlaybackSnapshot>,
    pub resolved_audio: Option<ResolvedAudio>,
}
#[derive(Debug, Default)]
pub struct TransitionPlan {
    pub from_track_id: Option<u64>,
    pub prepare_id: u64,
    pub from_generation: u64,
    pub target_index: Option<usize>,
    pub track_meta: Option<TrackMediaMeta>,
    pub track: Option<Track>,
    pub resolved: Option<ResolvedAudio>,
    pub candidate: Option<PlaybackSnapshot>,
}
#[derive(Debug, Serialize)]
pub enum AudioEvent {
    #[serde(skip)]
    Transitioned(Box<(TransitionPlan, AudioSnapshot)>),
    Waveform(AudioWaveformEvent),
    State(AudioStateEvent),
    Progress(AudioProgressEvent),
}

#[derive(Debug)]
pub enum AudioCommand {
    SetGaplessEnabled(bool),
    ClearNext,
    PrepareNext {
        expected_generation: u64,
        expected_epoch: u64,
        prepare_id: u64,
        source: AudioSourceRef,
    },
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
    FadeOutAndPause {
        expected_generation: u64,
        operation_id: u64,
        duration_ms: u64,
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
    SetOutputDevice(Option<String>),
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
