use serde::{Deserialize, Serialize};
use tauri::State;

use crate::commands::AppState;
use crate::error::AppError;
use crate::infra::audio::types::{
    AudioCommand, AudioErrorCode, AudioSnapshot, AudioSourceRef, EqPreset, OutputDeviceInfo,
    TransitionPlan,
};
use crate::infra::cache::CacheManager;
use crate::infra::sleep_timer::{SleepTimerMode, SleepTimerSetRequest, SleepTimerSnapshot};
use crate::netease::models::{ResolvedAudio, Track};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareNextRequest {
    pub expected_generation: u64,
    pub expected_epoch: u64,
    pub prepare_id: u64,
    pub source: AudioSourceRef,
    pub target_index: Option<usize>,
    pub track_meta: Option<TrackMediaMeta>,
    pub track: Option<Track>,
}

#[tauri::command]
pub async fn audio_set_gapless_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<AudioCommandResult, AppError> {
    Ok(to_command_result(
        state
            .audio
            .execute(AudioCommand::SetGaplessEnabled(enabled))
            .await,
    ))
}
#[tauri::command]
pub async fn audio_clear_next(state: State<'_, AppState>) -> Result<AudioCommandResult, AppError> {
    Ok(to_command_result(
        state.audio.execute(AudioCommand::ClearNext).await,
    ))
}
#[tauri::command]
pub async fn audio_prepare_next(
    state: State<'_, AppState>,
    request: PrepareNextRequest,
) -> Result<AudioCommandResult, AppError> {
    let PrepareNextRequest {
        expected_generation,
        expected_epoch,
        prepare_id,
        source,
        target_index,
        track_meta,
        track,
    } = request;
    if track.as_ref().is_some_and(|t| t.id != source.track_id) {
        return Err(AppError::invalid_input("预备曲目与音源 ID 不匹配"));
    }
    let key = CacheManager::audio_cache_key(source.track_id, &source.quality_key);
    let resolved = state.cache.get_registered_stream(&key).map(|s| s.metadata);
    let plan = TransitionPlan {
        from_track_id: None,
        prepare_id,
        from_generation: expected_generation,
        target_index,
        track_meta: track_meta.map(|m| m.cleaned(None)),
        track,
        resolved,
        candidate: None,
    };
    Ok(to_command_result(
        state
            .audio
            .prepare(
                AudioCommand::PrepareNext {
                    expected_generation,
                    expected_epoch,
                    prepare_id,
                    source,
                },
                plan,
            )
            .await,
    ))
}

#[tauri::command]
pub async fn sleep_timer_get(state: State<'_, AppState>) -> Result<SleepTimerSnapshot, AppError> {
    Ok(state.sleep_timer.request(None).await?.1)
}

#[tauri::command]
pub async fn sleep_timer_set(
    state: State<'_, AppState>,
    request: SleepTimerSetRequest,
) -> Result<SleepTimerSnapshot, AppError> {
    Ok(state.sleep_timer.request(Some(request)).await?.1)
}

#[tauri::command]
pub async fn sleep_timer_cancel(
    state: State<'_, AppState>,
) -> Result<SleepTimerSnapshot, AppError> {
    sleep_timer_set(
        state,
        SleepTimerSetRequest {
            mode: SleepTimerMode::Off,
            minutes: None,
        },
    )
    .await
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TrackMediaMeta {
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub cover_url: Option<String>,
    pub duration_ms: Option<u64>,
}

impl TrackMediaMeta {
    pub(crate) fn cleaned(self, legacy_name: Option<String>) -> Self {
        fn clean(value: String) -> Option<String> {
            let value = value.trim();
            (!value.is_empty() && !value.contains('\0')).then(|| value.to_owned())
        }
        Self {
            title: clean(self.title)
                .or_else(|| legacy_name.and_then(clean))
                .unwrap_or_default(),
            artist: self.artist.and_then(clean),
            album: self.album.and_then(clean),
            cover_url: self.cover_url.and_then(|raw| {
                let url = crate::infra::protocol::validate_cover_url(raw.trim()).ok()?;
                (url.scheme() == "https" && url.port().is_none()).then(|| url.to_string())
            }),
            duration_ms: self
                .duration_ms
                .filter(|&ms| ms > 0 && ms <= i64::MAX as u64 / 10_000),
        }
    }
}

// The engine emits Loading/Seeking before replying, without a position in the
// event. Stage the arguments until that event so rejected commands change nothing.
#[derive(Default)]
pub struct ActiveTrack {
    pub track: Option<Track>,
    pub meta: TrackMediaMeta,
    pub pending_load: Option<PendingLoad>,
    pub pending_seek: Option<(u64, u64)>,
}

#[derive(Default)]
pub struct PendingLoad {
    request_id: u64,
    meta: TrackMediaMeta,
    start_ms: u64,
    resolved: Option<ResolvedAudio>,
}

impl AppState {
    // Caller holds transport_lock until the controller acknowledges the transition.
    pub(crate) async fn load_track(
        &self,
        request_id: u64,
        source: AudioSourceRef,
        meta: TrackMediaMeta,
        auto_play: bool,
        start_ms: u64,
    ) -> Result<AudioSnapshot, AudioErrorCode> {
        let key = CacheManager::audio_cache_key(source.track_id, &source.quality_key);
        let resolved = self.cache.get_registered_stream(&key).map(|s| s.metadata);
        self.active_track_meta
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending_load = Some(PendingLoad {
            request_id,
            meta,
            start_ms,
            resolved,
        });
        self.audio
            .execute(AudioCommand::Load {
                request_id,
                source,
                auto_play,
                start_ms,
            })
            .await
    }

    pub(crate) async fn seek_track(
        &self,
        expected_generation: u64,
        position_ms: u64,
    ) -> Result<AudioSnapshot, AudioErrorCode> {
        self.active_track_meta
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending_seek = Some((expected_generation, position_ms));
        self.audio
            .execute(AudioCommand::Seek {
                expected_generation,
                position_ms,
            })
            .await
    }

    pub(crate) fn fill_track_duration(&self, ms: u64) {
        let mut track = self
            .active_track_meta
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if track.meta.duration_ms.is_none() {
            track.meta.duration_ms = Some(ms);
            self.smtc.update_metadata(track.meta.clone());
        }
    }

    pub(crate) fn sync_media_state(
        &self,
        timeline: &mut crate::infra::smtc::Timeline,
        event: &crate::infra::audio::types::AudioStateEvent,
    ) {
        use crate::infra::audio::types::AudioPlaybackState::*;
        let mut track = self
            .active_track_meta
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut position = None;
        match event.state {
            Loading => {
                track.track = None;
                let PendingLoad {
                    meta,
                    start_ms,
                    resolved,
                    ..
                } = track
                    .pending_load
                    .take()
                    .filter(|load| load.request_id == event.request_id)
                    .unwrap_or_default();
                *self
                    .active_track_name
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) =
                    (!meta.title.is_empty()).then(|| meta.title.clone());
                track.meta = meta;
                *self
                    .active_resolved_audio
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = resolved;
                self.smtc.update_metadata(track.meta.clone());
                position = Some(start_ms);
            }
            Idle => {
                *self
                    .active_resolved_audio
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = None;
                self.hibernate.update_snapshot_time(0.0);
            }
            Seeking => {
                position = track
                    .pending_seek
                    .take()
                    .filter(|(generation, _)| *generation == event.generation)
                    .map(|(_, ms)| ms);
            }
            Playing | Draining | Paused => self.smtc.update_metadata(track.meta.clone()),
            _ => {}
        }
        drop(track);
        timeline.state(event.state, position, &self.smtc);
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioCommandResult {
    pub snapshot: Option<AudioSnapshot>,
    pub error_code: Option<AudioErrorCode>,
    pub message: Option<String>,
}

fn audio_error_message(code: AudioErrorCode) -> &'static str {
    match code {
        AudioErrorCode::SourceExpired => "音频直链已过期，正在尝试刷新音源",
        AudioErrorCode::SourceUnavailable => "音频源暂不可用",
        AudioErrorCode::NetworkTimeout => "音频流网络请求超时",
        AudioErrorCode::InvalidRange => "音频流分片范围异常",
        AudioErrorCode::CacheCorrupted => "本地音频缓存已损坏",
        AudioErrorCode::UnsupportedFormat => "暂不支持该音频格式",
        AudioErrorCode::DecodeFailed => "音频解码失败",
        AudioErrorCode::DeviceUnavailable => "未找到可用的音频输出设备",
        AudioErrorCode::DeviceLost => "音频输出设备已断开，正在尝试恢复",
        AudioErrorCode::SeekUnsupported => "当前流不支持进度跳转",
        AudioErrorCode::Cancelled => "播放请求已取消",
        AudioErrorCode::Superseded => "播放指令已被更新的请求替代",
    }
}

fn to_command_result(res: Result<AudioSnapshot, AudioErrorCode>) -> AudioCommandResult {
    match res {
        Ok(snapshot) => AudioCommandResult {
            snapshot: Some(snapshot),
            error_code: None,
            message: None,
        },
        Err(code) => AudioCommandResult {
            snapshot: None,
            error_code: Some(code),
            message: Some(audio_error_message(code).to_string()),
        },
    }
}

#[tauri::command]
pub async fn audio_load(
    state: State<'_, AppState>,
    request_id: u64,
    source: AudioSourceRef,
    track_name: Option<String>,
    track_meta: Option<TrackMediaMeta>,
    auto_play: bool,
    start_ms: u64,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let meta = track_meta.unwrap_or_default().cleaned(track_name);
    let _transport = state.transport_lock.lock().await;
    Ok(to_command_result(
        state
            .load_track(request_id, source, meta, auto_play, start_ms)
            .await,
    ))
}

#[tauri::command]
pub async fn audio_play(
    state: State<'_, AppState>,
    expected_generation: u64,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let res = state
        .audio
        .execute(AudioCommand::Play {
            expected_generation,
        })
        .await;
    Ok(to_command_result(res))
}

#[tauri::command]
pub async fn audio_pause(
    state: State<'_, AppState>,
    expected_generation: u64,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let res = state
        .audio
        .execute(AudioCommand::Pause {
            expected_generation,
        })
        .await;
    Ok(to_command_result(res))
}

#[tauri::command]
pub async fn audio_stop(
    state: State<'_, AppState>,
    expected_generation: u64,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let res = state
        .audio
        .execute(AudioCommand::Stop {
            expected_generation,
        })
        .await;
    Ok(to_command_result(res))
}

#[tauri::command]
pub async fn audio_fade_out_and_stop(
    state: State<'_, AppState>,
    expected_generation: u64,
    duration_ms: u64,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let res = state
        .audio
        .execute(AudioCommand::FadeOutAndStop {
            expected_generation,
            duration_ms,
        })
        .await;
    Ok(to_command_result(res))
}

#[tauri::command]
pub async fn audio_seek(
    state: State<'_, AppState>,
    expected_generation: u64,
    position_ms: u64,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let _transport = state.transport_lock.lock().await;
    Ok(to_command_result(
        state.seek_track(expected_generation, position_ms).await,
    ))
}

#[tauri::command]
pub async fn audio_set_volume(
    state: State<'_, AppState>,
    volume: f32,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let res = state.audio.execute(AudioCommand::SetVolume(volume)).await;
    Ok(to_command_result(res))
}

#[tauri::command]
pub async fn audio_set_muted(
    state: State<'_, AppState>,
    muted: bool,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let res = state.audio.execute(AudioCommand::SetMuted(muted)).await;
    Ok(to_command_result(res))
}

#[tauri::command]
pub async fn audio_set_track_fade(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let res = state
        .audio
        .execute(AudioCommand::SetTrackFade(enabled))
        .await;
    Ok(to_command_result(res))
}

#[tauri::command]
pub async fn audio_set_eq_preset(
    state: State<'_, AppState>,
    preset: EqPreset,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let res = state.audio.execute(AudioCommand::SetEqPreset(preset)).await;
    Ok(to_command_result(res))
}

#[tauri::command]
pub async fn audio_set_loudness_normalization(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let res = state
        .audio
        .execute(AudioCommand::SetLoudnessNormalization(enabled))
        .await;
    Ok(to_command_result(res))
}

#[tauri::command]
pub async fn audio_set_waveform_enabled(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let mut res = state
        .audio
        .execute(AudioCommand::SetWaveformEnabled(
            enabled && !state.hibernate.is_hibernated(),
        ))
        .await;
    // An IPC already waiting for channel capacity may outlive its WebView.
    if enabled && state.hibernate.is_hibernated() {
        res = state
            .audio
            .execute(AudioCommand::SetWaveformEnabled(false))
            .await;
    }
    Ok(to_command_result(res))
}

#[tauri::command]
pub async fn audio_preload(
    state: State<'_, AppState>,
    source: AudioSourceRef,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let res = state.audio.execute(AudioCommand::Preload(source)).await;
    Ok(to_command_result(res))
}

#[tauri::command]
pub async fn audio_clear_preload(
    state: State<'_, AppState>,
) -> Result<AudioCommandResult, crate::error::AppError> {
    let res = state.audio.execute(AudioCommand::ClearPreload).await;
    Ok(to_command_result(res))
}

#[tauri::command]
pub async fn audio_get_snapshot(
    state: State<'_, AppState>,
) -> Result<AudioCommandResult, crate::error::AppError> {
    state.background.flush().await;
    let res = state.audio.execute(AudioCommand::GetSnapshot).await;
    Ok(to_command_result(res))
}

#[tauri::command]
pub async fn audio_list_output_devices() -> Result<Vec<OutputDeviceInfo>, AppError> {
    tauri::async_runtime::spawn_blocking(crate::infra::audio::list_output_devices)
        .await
        .map_err(|e| AppError::internal("枚举音频输出设备", e))?
        .map_err(|e| AppError::internal("枚举音频输出设备", e))
}

#[tauri::command]
pub async fn audio_set_output_device(
    state: State<'_, AppState>,
    device_id: Option<String>,
) -> Result<AudioSnapshot, AppError> {
    state
        .audio
        .execute(AudioCommand::SetOutputDevice(
            device_id.filter(|id| !id.trim().is_empty()),
        ))
        .await
        .map_err(|e| AppError::internal("切换音频输出设备", audio_error_message(e)))
}
