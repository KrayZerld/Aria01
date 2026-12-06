#[cfg(not(target_os = "macos"))]
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig};
use tauri::{AppHandle, Emitter, Manager};
#[cfg(not(target_os = "macos"))]
use tracing::debug;
use tracing::{info, warn};

#[cfg(target_os = "windows")]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaControlPayload {
    pub action: String,
    pub position_ms: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaMetadataInput {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover_url: Option<String>,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaPlaybackInput {
    pub playing: bool,
    pub position_ms: u64,
}

#[derive(Default)]
enum ControlsState {
    #[default]
    Uninitialized,
    Ready(MediaControls),
    Failed,
}

#[cfg(not(target_os = "macos"))]
enum MediaCommand {
    Metadata(AppHandle, MediaMetadataInput),
    Playback(AppHandle, MediaPlaybackInput),
}

#[derive(Clone, Default)]
pub struct MediaControlsManager {
    inner: Arc<Mutex<ControlsState>>,
    #[cfg(not(target_os = "macos"))]
    worker_tx: Arc<Mutex<Option<SyncSender<MediaCommand>>>>,
}

impl MediaControlsManager {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(ControlsState::Uninitialized)),
            #[cfg(not(target_os = "macos"))]
            worker_tx: Arc::new(Mutex::new(None)),
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn send_to_worker(&self, cmd: MediaCommand) {
        let sender = {
            let Ok(mut slot) = self.worker_tx.lock() else {
                return;
            };
            if let Some(ref tx) = *slot {
                tx.clone()
            } else {
                let (tx, rx) = mpsc::sync_channel::<MediaCommand>(64);
                let mgr = self.clone();
                if let Err(err) = std::thread::Builder::new()
                    .name("aria-smtc".into())
                    .spawn(move || {
                        while let Ok(item) = rx.recv() {
                            match item {
                                MediaCommand::Metadata(app, input) => {
                                    mgr.apply_metadata_sync(&app, input);
                                }
                                MediaCommand::Playback(app, input) => {
                                    mgr.apply_playback_sync(&app, input);
                                }
                            }
                        }
                    })
                {
                    warn!("Failed to spawn system media controls worker thread: {err}");
                    return;
                }
                *slot = Some(tx.clone());
                tx
            }
        };

        if let Err(TrySendError::Full(_)) = sender.try_send(cmd) {
            debug!("Dropping stale system media control update because worker queue is full");
        }
    }

    fn ensure_initialized_locked(state: &mut ControlsState, app: &AppHandle) {
        if !matches!(state, ControlsState::Uninitialized) {
            return;
        }

        #[cfg(target_os = "windows")]
        let hwnd = app.get_webview_window("main").and_then(|win| {
            win.window_handle().ok().and_then(|h| match h.as_raw() {
                RawWindowHandle::Win32(w) => Some(w.hwnd.get() as *mut std::ffi::c_void),
                _ => None,
            })
        });

        #[cfg(not(target_os = "windows"))]
        let hwnd = None;

        let config = PlatformConfig {
            dbus_name: "aria01_music_player",
            display_name: "Aria01",
            hwnd,
        };

        match MediaControls::new(config) {
            Ok(mut controls) => {
                let app_handle = app.clone();
                if let Err(err) = controls.attach(move |event: MediaControlEvent| {
                    let payload = match event {
                        MediaControlEvent::Play => Some(MediaControlPayload {
                            action: "play".into(),
                            position_ms: None,
                        }),
                        MediaControlEvent::Pause => Some(MediaControlPayload {
                            action: "pause".into(),
                            position_ms: None,
                        }),
                        MediaControlEvent::Toggle => Some(MediaControlPayload {
                            action: "toggle".into(),
                            position_ms: None,
                        }),
                        MediaControlEvent::Next => Some(MediaControlPayload {
                            action: "next".into(),
                            position_ms: None,
                        }),
                        MediaControlEvent::Previous => Some(MediaControlPayload {
                            action: "previous".into(),
                            position_ms: None,
                        }),
                        MediaControlEvent::Stop => Some(MediaControlPayload {
                            action: "stop".into(),
                            position_ms: None,
                        }),
                        MediaControlEvent::SetPosition(MediaPosition(dur)) => {
                            Some(MediaControlPayload {
                                action: "seek".into(),
                                position_ms: Some(dur.as_millis() as u64),
                            })
                        }
                        _ => None,
                    };

                    if let Some(p) = payload {
                        let _ = app_handle.emit("aria://media-control", p);
                    }
                }) {
                    warn!("Failed to attach souvlaki media control listener: {err:?}");
                    *state = ControlsState::Failed;
                } else {
                    info!("Initialized souvlaki system media controls");
                    *state = ControlsState::Ready(controls);
                }
            }
            Err(err) => {
                warn!("System media controls unavailable (disabling further retries): {err:?}");
                *state = ControlsState::Failed;
            }
        }
    }

    fn apply_metadata_sync(&self, app: &AppHandle, input: MediaMetadataInput) {
        if let Ok(mut guard) = self.inner.lock() {
            Self::ensure_initialized_locked(&mut guard, app);
            if let ControlsState::Ready(controls) = &mut *guard {
                let meta = MediaMetadata {
                    title: Some(input.title.as_str()),
                    artist: Some(input.artist.as_str()),
                    album: Some(input.album.as_str()),
                    cover_url: input.cover_url.as_deref(),
                    duration: input.duration_ms.map(Duration::from_millis),
                };
                let _ = controls.set_metadata(meta);
            }
        }
    }

    fn apply_playback_sync(&self, app: &AppHandle, input: MediaPlaybackInput) {
        if let Ok(mut guard) = self.inner.lock() {
            Self::ensure_initialized_locked(&mut guard, app);
            if let ControlsState::Ready(controls) = &mut *guard {
                let progress = Some(MediaPosition(Duration::from_millis(input.position_ms)));
                let playback = if input.playing {
                    MediaPlayback::Playing { progress }
                } else {
                    MediaPlayback::Paused { progress }
                };
                let _ = controls.set_playback(playback);
            }
        }
    }

    pub fn update_metadata(&self, app: &AppHandle, input: MediaMetadataInput) {
        #[cfg(target_os = "macos")]
        {
            let mgr = self.clone();
            let app_handle = app.clone();
            let app_for_closure = app_handle.clone();
            let _ = app_handle.run_on_main_thread(move || {
                mgr.apply_metadata_sync(&app_for_closure, input);
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.send_to_worker(MediaCommand::Metadata(app.clone(), input));
        }
    }

    pub fn update_playback(&self, app: &AppHandle, input: MediaPlaybackInput) {
        #[cfg(target_os = "macos")]
        {
            let mgr = self.clone();
            let app_handle = app.clone();
            let app_for_closure = app_handle.clone();
            let _ = app_handle.run_on_main_thread(move || {
                mgr.apply_playback_sync(&app_for_closure, input);
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.send_to_worker(MediaCommand::Playback(app.clone(), input));
        }
    }
}
