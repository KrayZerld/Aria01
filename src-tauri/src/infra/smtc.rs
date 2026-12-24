use std::{
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
};

use super::{
    audio::types::{AudioPlaybackState, AudioProgressEvent},
    cache::CacheManager,
};
use crate::commands::TrackMediaMeta;

fn action(event: MediaControlEvent) -> Option<&'static str> {
    use MediaControlEvent::*;
    match event {
        Play => Some("play"),
        Pause => Some("pause"),
        Toggle => Some("toggle"),
        Next => Some("next"),
        Previous => Some("previous"),
        Stop => Some("stop"),
        _ => None,
    }
}

fn metadata(track: &TrackMediaMeta) -> MediaMetadata<'_> {
    MediaMetadata {
        title: (!track.title.is_empty()).then_some(track.title.as_str()),
        artist: track.artist.as_deref(),
        album: track.album.as_deref(),
        cover_url: track.cover_url.as_deref(),
        duration: track.duration_ms.map(Duration::from_millis),
    }
}

fn cached_cover(cache: &CacheManager, url: &str) -> Option<String> {
    let (path, _) = cache.get_cover(url)?;
    if !path.is_file() {
        return None;
    }
    // souvlaki 0.8.3 strips the prefix and passes the rest verbatim to StorageFile.
    #[cfg(windows)]
    return Some(format!("file://{}", path.to_str()?));
    #[cfg(not(windows))]
    Some(reqwest::Url::from_file_path(path).ok()?.to_string())
}

fn publish(controls: &mut MediaControls, cache: &CacheManager, track: &TrackMediaMeta) {
    let local = track
        .cover_url
        .as_deref()
        .and_then(|url| cached_cover(cache, url));
    let mut data = metadata(track);
    // The Windows updater retains omitted string properties across tracks.
    #[cfg(windows)]
    {
        data.title = Some(data.title.unwrap_or_default());
        data.artist = Some(data.artist.unwrap_or_default());
        data.album = Some(data.album.unwrap_or_default());
    }
    if let Some(url) = local.as_deref() {
        data.cover_url = Some(url);
        if controls.set_metadata(data.clone()).is_ok() {
            return;
        }
        data.cover_url = track.cover_url.as_deref();
    }
    if data.cover_url.is_some() && controls.set_metadata(data.clone()).is_ok() {
        return;
    }
    data.cover_url = None;
    if let Err(error) = controls.set_metadata(data) {
        tracing::warn!(?error, "Media metadata update failed");
    }
}

#[derive(Default)]
struct Updates {
    track: Option<TrackMediaMeta>,
    playback: Option<MediaPlayback>,
}

struct Worker {
    wake: mpsc::SyncSender<()>,
    done: mpsc::Receiver<()>,
    handle: thread::JoinHandle<()>,
}

#[derive(Default)]
pub struct SmtcController {
    pending: Arc<Mutex<Updates>>,
    worker: Mutex<Option<Worker>>,
}

impl SmtcController {
    pub fn new(
        cache: CacheManager,
        before_init: impl FnOnce() + Send + 'static,
        dispatch: impl Fn(&'static str) + Send + 'static,
    ) -> Self {
        Self::spawn(move |rx, pending| {
            before_init();
            #[cfg(windows)]
            let Some(window) = win::Window::create() else {
                tracing::warn!("SMTC window unavailable");
                return;
            };
            let config = PlatformConfig {
                display_name: "Aria01",
                dbus_name: "Aria01",
                #[cfg(windows)]
                hwnd: Some(window.0),
                #[cfg(not(windows))]
                hwnd: None,
            };
            // Declared after window so Drop detaches controls before DestroyWindow.
            let mut controls = match MediaControls::new(config) {
                Ok(controls) => controls,
                Err(error) => {
                    tracing::warn!(?error, "System media controls unavailable");
                    return;
                }
            };
            if let Err(error) = controls.attach(move |event| {
                if let Some(value) = action(event) {
                    dispatch(value);
                }
            }) {
                tracing::warn!(?error, "Media key registration failed");
                return;
            }
            let mut last_track = None;
            loop {
                #[cfg(windows)]
                {
                    win::pump();
                    match rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(()) => (),
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                #[cfg(not(windows))]
                if rx.recv().is_err() {
                    break;
                }
                let updates =
                    std::mem::take(&mut *pending.lock().unwrap_or_else(|e| e.into_inner()));
                if let Some(track) = updates.track {
                    if last_track.as_ref() != Some(&track) {
                        publish(&mut controls, &cache, &track);
                        last_track = Some(track);
                    }
                }
                if let Some(playback) = updates.playback {
                    if let Err(error) = controls.set_playback(playback) {
                        tracing::warn!(?error, "Media playback update failed");
                    }
                }
            }
        })
    }

    fn spawn(run: impl FnOnce(mpsc::Receiver<()>, Arc<Mutex<Updates>>) + Send + 'static) -> Self {
        let controller = Self::default();
        let pending = controller.pending.clone();
        let (wake, rx) = mpsc::sync_channel(1);
        let (tx, done) = mpsc::channel();
        match thread::Builder::new()
            .name("aria-smtc".into())
            .spawn(move || {
                run(rx, pending);
                let _ = tx.send(());
            }) {
            Ok(handle) => {
                *controller.worker.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some(Worker { wake, done, handle })
            }
            Err(error) => tracing::warn!(?error, "Media thread unavailable"),
        }
        controller
    }

    // Coalesce pending writes even if the OS is slow to load artwork.
    fn update(&self, apply: impl FnOnce(&mut Updates)) {
        let worker = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(worker) = worker.as_ref() {
            apply(&mut self.pending.lock().unwrap_or_else(|e| e.into_inner()));
            let _ = worker.wake.try_send(());
        }
    }

    pub fn update_metadata(&self, track: TrackMediaMeta) {
        self.update(|pending| pending.track = Some(track.cleaned(None)));
    }

    pub fn update_playback(&self, playback: MediaPlayback) {
        self.update(|pending| pending.playback = Some(playback));
    }

    pub fn shutdown(&self) {
        let worker = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(Worker { wake, done, handle }) = worker {
            drop(wake);
            if matches!(
                done.recv_timeout(Duration::from_millis(300)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                tracing::warn!("Media worker still closing after 300 ms");
            } else {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for SmtcController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Default)]
pub struct Timeline {
    state: AudioPlaybackState,
    position: Duration,
    last_progress: Option<Instant>,
    duration_reported: bool,
}

impl Timeline {
    pub fn state(
        &mut self,
        state: AudioPlaybackState,
        position_ms: Option<u64>,
        smtc: &SmtcController,
    ) {
        self.state = state;
        if state == AudioPlaybackState::Loading {
            self.duration_reported = false;
        }
        if let Some(ms) = position_ms {
            self.position = Duration::from_millis(ms);
        }
        self.last_progress = None;
        self.sync(smtc);
    }

    // Older clients only send trackName. Report the first usable decoder duration per load.
    pub fn progress(&mut self, event: &AudioProgressEvent, smtc: &SmtcController) -> Option<u64> {
        self.position = Duration::try_from_secs_f64(event.current_sec).unwrap_or_default();
        if self
            .last_progress
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
        {
            self.last_progress = Some(Instant::now());
            self.sync(smtc);
        }
        if self.duration_reported {
            return None;
        }
        let ms = Duration::try_from_secs_f64(event.duration_sec?)
            .ok()?
            .as_millis();
        if ms == 0 || ms > i64::MAX as u128 / 10_000 {
            return None;
        }
        self.duration_reported = true;
        Some(ms as u64)
    }

    fn sync(&self, smtc: &SmtcController) {
        use AudioPlaybackState::*;
        let progress = Some(MediaPosition(
            self.position
                .min(Duration::from_millis(i64::MAX as u64 / 10_000)),
        ));
        smtc.update_playback(match self.state {
            Playing | Draining => MediaPlayback::Playing { progress },
            Paused => MediaPlayback::Paused { progress },
            Idle | Ended | Error => MediaPlayback::Stopped,
            _ => return,
        });
    }
}

#[cfg(windows)]
mod win {
    use std::{ffi::c_void, ptr::null_mut};

    type Handle = *mut c_void;

    #[repr(C)]
    #[derive(Default)]
    struct Msg {
        hwnd: Handle,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        point: [i32; 2],
        private: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: Handle,
            menu: Handle,
            instance: Handle,
            param: Handle,
        ) -> Handle;
        fn DestroyWindow(hwnd: Handle) -> i32;
        fn PeekMessageW(msg: *mut Msg, hwnd: Handle, min: u32, max: u32, remove: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
    }

    #[link(name = "runtimeobject")]
    extern "system" {
        fn RoInitialize(kind: u32) -> i32;
        fn RoUninitialize();
    }

    pub struct Window(pub Handle);

    impl Window {
        pub fn create() -> Option<Self> {
            const RO_INIT_MULTITHREADED: u32 = 1;
            const WS_POPUP: u32 = 0x80000000;
            let class = [83u16, 84, 65, 84, 73, 67, 0]; // built-in STATIC
                                                        // SAFETY: the class is NUL terminated, with no parent or WS_VISIBLE.
                                                        // This worker owns the HWND and balances every successful WinRT init.
            unsafe {
                if RoInitialize(RO_INIT_MULTITHREADED) < 0 {
                    return None;
                }
                let hwnd = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    std::ptr::null(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                );
                if hwnd.is_null() {
                    RoUninitialize();
                    return None;
                }
                Some(Self(hwnd))
            }
        }
    }

    pub fn pump() {
        let mut msg = Msg::default();
        // SAFETY: PeekMessageW initializes MSG before dispatch on the owning thread.
        unsafe {
            for _ in 0..64 {
                if PeekMessageW(&mut msg, null_mut(), 0, 0, 1) == 0 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            // SAFETY: Window is !Send and created only after successful RoInitialize.
            unsafe {
                DestroyWindow(self.0);
                RoUninitialize();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_and_maps_track_and_legacy_name() {
        let track: TrackMediaMeta = serde_json::from_value(serde_json::json!({
            "title":"  Title ", "artist":" Artist ", "album":"  ",
            "coverUrl":" https://p1.music.126.net/art.jpg ", "durationMs":12345
        }))
        .unwrap();
        let track = track.cleaned(Some("legacy".into()));
        assert_eq!(
            metadata(&track),
            MediaMetadata {
                title: Some("Title"),
                artist: Some("Artist"),
                album: None,
                cover_url: Some("https://p1.music.126.net/art.jpg"),
                duration: Some(Duration::from_millis(12345)),
            }
        );
        let legacy = TrackMediaMeta::default().cleaned(Some("  legacy ".into()));
        assert_eq!(metadata(&legacy).title, Some("legacy"));
        for url in [
            "file:///secret",
            "http://p1.music.126.net/x",
            "https://localhost/x",
            "https://user@p1.music.126.net/x",
        ] {
            let invalid = TrackMediaMeta {
                title: " ".into(),
                artist: Some(" ".into()),
                album: None,
                cover_url: Some(url.into()),
                duration_ms: Some(u64::MAX),
            }
            .cleaned(None);
            assert_eq!(metadata(&invalid), MediaMetadata::default());
        }
    }

    #[test]
    fn media_key_actions() {
        use MediaControlEvent::*;
        assert_eq!(action(Play), Some("play"));
        assert_eq!(action(Pause), Some("pause"));
        assert_eq!(action(Toggle), Some("toggle"));
        assert_eq!(action(Next), Some("next"));
        assert_eq!(action(Previous), Some("previous"));
        assert_eq!(action(Stop), Some("stop"));
        assert_eq!(action(Quit), None);
    }

    #[test]
    fn headless_updates_and_concurrent_shutdown() {
        for controller in [
            SmtcController::default(),
            SmtcController::spawn(|_, _| {}),
            SmtcController::spawn(|rx, _| while rx.recv().is_ok() {}),
        ] {
            let barrier = std::sync::Barrier::new(4);
            thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        barrier.wait();
                        for _ in 0..16 {
                            controller.update_metadata(TrackMediaMeta::default());
                            controller.update_playback(MediaPlayback::Stopped);
                        }
                        controller.shutdown();
                        controller.update_playback(MediaPlayback::Stopped);
                        controller.shutdown();
                    });
                }
            });
            assert!(controller.worker.lock().unwrap().is_none());
        }
    }

    #[test]
    fn timeline_throttles_progress_but_keeps_latest_position_for_pause_and_seek() {
        use AudioPlaybackState::*;
        let controller = SmtcController::spawn(|rx, _| while rx.recv().is_ok() {});
        let latest = || controller.pending.lock().unwrap().playback.clone().unwrap();
        let mut timeline = Timeline::default();
        timeline.state(Playing, Some(500), &controller);
        let mut event = AudioProgressEvent {
            request_id: 1,
            generation: 1,
            epoch: 0,
            event_seq: 2,
            current_sec: 1.0,
            duration_sec: None,
        };
        assert_eq!(timeline.progress(&event, &controller), None);
        event.current_sec = 1.5;
        event.duration_sec = Some(180.5);
        assert_eq!(timeline.progress(&event, &controller), Some(180500));
        assert_eq!(timeline.progress(&event, &controller), None);
        let at = |ms| Some(MediaPosition(Duration::from_millis(ms)));
        assert_eq!(latest(), MediaPlayback::Playing { progress: at(1000) });
        timeline.state(Paused, None, &controller);
        assert_eq!(latest(), MediaPlayback::Paused { progress: at(1500) });
        timeline.state(Seeking, Some(4500), &controller);
        timeline.state(Draining, None, &controller);
        assert_eq!(latest(), MediaPlayback::Playing { progress: at(4500) });
        for state in [Ended, Idle, Error] {
            timeline.state(state, None, &controller);
            assert_eq!(latest(), MediaPlayback::Stopped);
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn native_window_smoke() {
        let window = win::Window::create().expect("hidden window");
        let mut controls = MediaControls::new(PlatformConfig {
            display_name: "Aria01",
            dbus_name: "Aria01",
            hwnd: Some(window.0),
        })
        .expect("GetForWindow");
        controls.attach(|_| {}).unwrap();
        controls.set_playback(MediaPlayback::Stopped).unwrap();
        win::pump();
    }
}
