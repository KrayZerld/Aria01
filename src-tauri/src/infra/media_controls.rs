use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig};
use tauri::{AppHandle, Emitter, Manager};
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

#[derive(Clone, Default)]
pub struct MediaControlsManager {
    inner: Arc<Mutex<Option<MediaControls>>>,
}

impl MediaControlsManager {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(None)),
        }
    }

    fn ensure_initialized(&self, app: &AppHandle) {
        let mut guard = match self.inner.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if guard.is_some() {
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
                } else {
                    info!("Initialized souvlaki system media controls");
                    *guard = Some(controls);
                }
            }
            Err(err) => {
                warn!("System media controls unavailable: {err:?}");
            }
        }
    }

    pub fn update_metadata(&self, app: &AppHandle, input: MediaMetadataInput) {
        self.ensure_initialized(app);
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(controls) = guard.as_mut() {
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

    pub fn update_playback(&self, app: &AppHandle, input: MediaPlaybackInput) {
        self.ensure_initialized(app);
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(controls) = guard.as_mut() {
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
}
