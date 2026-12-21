use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindowBuilder};
use tracing::{info, warn};

use crate::commands::{AppState, WEB_LOGIN_WINDOW_LABEL};
use crate::infra::audio::types::AudioPlaybackState;
use crate::netease::models::{ResolvedAudio, UserProfile};

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const HIBERNATE_IDLE_DELAY_SECS: u64 = 60;
#[cfg(target_os = "windows")]
pub const WEBVIEW2_LOGIN_BROWSER_ARGS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI,HardwareMediaKeyHandling,MediaSessionService";
const REVEAL_FALLBACK_DELAY_MS: u64 = 350;
pub const MAX_HIBERNATE_NAV_HISTORY: usize = 100;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HibernateSnapshot {
    pub current_time_sec: f64,
    pub is_fm_mode: bool,
    pub hero_open: bool,
    pub queue_open: bool,
    #[serde(default)]
    pub nav_history: Vec<serde_json::Value>,
    #[serde(default)]
    pub nav_index: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WakeupPayload {
    pub hibernate_snapshot: Option<HibernateSnapshot>,
    pub pending_media_action: Option<String>,
    pub active_resolved_audio: Option<ResolvedAudio>,
    pub audio_snapshot: Option<crate::infra::audio::types::AudioSnapshot>,
    pub cached_profile: Option<UserProfile>,
}

struct CreatingMainGuard(Arc<AtomicBool>);

impl Drop for CreatingMainGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct MainReadyState {
    ready: bool,
    pending_media_action: Option<String>,
}

#[derive(Clone)]
pub struct HibernateController {
    busy_transition: Arc<AtomicBool>,
    is_playing: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    snapshot: Arc<Mutex<Option<HibernateSnapshot>>>,
    main_ready_state: Arc<Mutex<MainReadyState>>,
    cached_profile: Arc<Mutex<Option<UserProfile>>>,
    reveal_on_ready: Arc<AtomicBool>,
    pending_maximize: Arc<AtomicBool>,
    is_hibernated: Arc<AtomicBool>,
    is_creating_main: Arc<AtomicBool>,
}

impl Default for HibernateController {
    fn default() -> Self {
        Self::new()
    }
}

impl HibernateController {
    pub fn new() -> Self {
        Self {
            busy_transition: Arc::default(),
            is_playing: Arc::new(AtomicBool::new(false)),
            generation: Arc::new(AtomicU64::new(0)),
            snapshot: Arc::new(Mutex::new(None)),
            main_ready_state: Arc::new(Mutex::new(MainReadyState {
                ready: false,
                pending_media_action: None,
            })),
            cached_profile: Arc::new(Mutex::new(None)),
            reveal_on_ready: Arc::new(AtomicBool::new(false)),
            pending_maximize: Arc::new(AtomicBool::new(false)),
            is_hibernated: Arc::new(AtomicBool::new(false)),
            is_creating_main: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn sync_audio_state(&self, state: AudioPlaybackState) {
        use AudioPlaybackState::*;
        self.set_playing(matches!(state, Playing | Draining));
        self.busy_transition.store(
            matches!(state, Loading | Buffering | Seeking | Stopping),
            Ordering::SeqCst,
        );
    }

    fn can_destroy(&self) -> bool {
        !self.busy_transition.load(Ordering::SeqCst)
            && !self.is_creating_main.load(Ordering::Acquire)
    }

    fn begin_hibernation(&self) {
        self.mark_hibernated(true);
        self.mark_main_ready(false);
        self.mark_reveal_on_ready(false);
    }

    pub fn is_fm_mode(&self) -> bool {
        self.snapshot
            .lock()
            .ok()
            .is_some_and(|s| s.as_ref().is_some_and(|s| s.is_fm_mode))
    }

    pub fn update_snapshot_time(&self, current_time_sec: f64) {
        if let Ok(mut guard) = self.snapshot.lock() {
            if let Some(snapshot) = guard.as_mut() {
                snapshot.current_time_sec = current_time_sec;
            }
        }
    }

    #[cfg(test)]
    pub fn is_playing(&self) -> bool {
        self.is_playing.load(Ordering::SeqCst)
    }

    pub fn set_playing(&self, playing: bool) {
        self.is_playing.store(playing, Ordering::SeqCst);
    }

    pub fn is_hibernated(&self) -> bool {
        self.is_hibernated.load(Ordering::SeqCst)
    }

    pub fn is_main_ready(&self) -> bool {
        self.main_ready_state
            .lock()
            .map(|g| g.ready)
            .unwrap_or(false)
    }

    pub fn bump_generation(&self) -> u64 {
        self.generation
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1)
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn save_snapshot(&self, mut snapshot: HibernateSnapshot) {
        if snapshot.nav_history.len() > MAX_HIBERNATE_NAV_HISTORY {
            let excess = snapshot.nav_history.len() - MAX_HIBERNATE_NAV_HISTORY;
            snapshot.nav_history.drain(0..excess);
            snapshot.nav_index = snapshot.nav_index.saturating_sub(excess);
        }
        if !snapshot.nav_history.is_empty() {
            snapshot.nav_index = snapshot.nav_index.min(snapshot.nav_history.len() - 1);
        } else {
            snapshot.nav_index = 0;
        }
        if let Ok(mut guard) = self.snapshot.lock() {
            *guard = Some(snapshot);
        }
    }

    #[cfg(test)]
    pub fn set_pending_media_action(&self, action: String) {
        if let Ok(mut guard) = self.main_ready_state.lock() {
            guard.pending_media_action = Some(action);
        }
    }

    pub fn take_pending_media_action(&self) -> Option<String> {
        self.main_ready_state
            .lock()
            .ok()
            .and_then(|mut g| g.pending_media_action.take())
    }

    /// Atomically marks main WebView ready and drains any pending tray media action.
    pub fn mark_main_ready_and_take_pending(&self) -> Option<String> {
        self.main_ready_state.lock().ok().and_then(|mut g| {
            g.ready = true;
            g.pending_media_action.take()
        })
    }

    /// Atomically checks readiness and queues a tray media action when not ready.
    /// Returns `true` if main WebView is ready and the caller should emit immediately.
    pub fn queue_media_action_if_not_ready(&self, has_window: bool, action: &str) -> bool {
        if let Ok(mut guard) = self.main_ready_state.lock() {
            if has_window && guard.ready {
                return true;
            }
            guard.pending_media_action = Some(action.to_string());
            return false;
        }
        false
    }

    pub fn set_cached_profile(&self, profile: Option<UserProfile>) {
        if let Ok(mut guard) = self.cached_profile.lock() {
            *guard = profile;
        }
    }

    pub fn cached_profile(&self) -> Option<UserProfile> {
        self.cached_profile.lock().ok().and_then(|g| g.clone())
    }

    pub fn consume_wakeup(&self) -> WakeupPayload {
        let hibernate_snapshot = self.snapshot.lock().ok().and_then(|mut g| g.take());
        let pending_media_action = self.take_pending_media_action();
        let cached_profile = self.cached_profile();
        WakeupPayload {
            hibernate_snapshot,
            pending_media_action,
            active_resolved_audio: None,
            audio_snapshot: None,
            cached_profile,
        }
    }

    pub fn mark_reveal_on_ready(&self, reveal: bool) {
        self.reveal_on_ready.store(reveal, Ordering::SeqCst);
    }

    pub fn take_reveal_on_ready(&self) -> bool {
        self.reveal_on_ready.swap(false, Ordering::SeqCst)
    }

    pub fn set_pending_maximize(&self, maximized: bool) {
        self.pending_maximize.store(maximized, Ordering::SeqCst);
    }

    pub fn take_pending_maximize(&self) -> bool {
        self.pending_maximize.swap(false, Ordering::SeqCst)
    }

    pub fn mark_main_ready(&self, ready: bool) {
        if let Ok(mut guard) = self.main_ready_state.lock() {
            guard.ready = ready;
        }
    }

    pub fn mark_hibernated(&self, hibernated: bool) {
        self.is_hibernated.store(hibernated, Ordering::SeqCst);
    }

    fn try_begin_creating_main(&self) -> Option<CreatingMainGuard> {
        self.is_creating_main
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| CreatingMainGuard(Arc::clone(&self.is_creating_main)))
    }
}

/// Cancels any pending idle-hibernation timer.
pub fn cancel_idle_hibernate(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        state.hibernate.bump_generation();
    }
}

fn should_hibernate_now(app: &AppHandle, state: &AppState) -> bool {
    if state.is_quitting.load(Ordering::SeqCst) {
        return false;
    }
    if !state.state_store.get_settings().minimize_to_tray {
        return false;
    }
    if app.get_webview_window(WEB_LOGIN_WINDOW_LABEL).is_some() {
        return false;
    }
    match app.get_webview_window(MAIN_WINDOW_LABEL) {
        Some(win) => !win.is_visible().unwrap_or(true),
        None => false,
    }
}

/// Re-evaluates whether the main WebView should enter idle hibernation after `HIBERNATE_IDLE_DELAY_SECS`.
pub fn evaluate_idle_hibernate(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };

    let expected_gen = state.hibernate.bump_generation();
    if !should_hibernate_now(app, &state) {
        return;
    }

    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(HIBERNATE_IDLE_DELAY_SECS)).await;

        // Keep the original hidden deadline across brief seeks and buffering.
        loop {
            let (retry, wait) = tokio::sync::oneshot::channel();
            // Perform final verification and window destruction on the main event-loop thread
            // so it strictly serializes against tray clicks and window show/hide actions.
            let app_for_main = app_handle.clone();
            if let Err(err) = app_handle.run_on_main_thread(move || {
                let Some(state) = app_for_main.try_state::<AppState>() else {
                    return;
                };
                if state.hibernate.current_generation() != expected_gen {
                    return;
                }
                if !should_hibernate_now(&app_for_main, &state) {
                    return;
                }
                let Some(window) = app_for_main.get_webview_window(MAIN_WINDOW_LABEL) else {
                    return;
                };

                if !state.hibernate.can_destroy() || !state.audio.disable_waveform() {
                    let _ = retry.send(());
                    return;
                }
                crate::persist_window_and_cache_async(&window);
                let was_ready = state.hibernate.is_main_ready();
                state.hibernate.begin_hibernation();

                match window.destroy() {
                    Ok(()) => {
                        info!("Main WebView destroyed after idle grace period to release memory");
                    }
                    Err(err) => {
                        warn!("Failed destroying idle main WebView: {err}");
                        state.hibernate.mark_hibernated(false);
                        state.hibernate.mark_main_ready(was_ready);
                    }
                }
            }) {
                warn!("Failed scheduling main-thread WebView hibernation: {err}");
            }
            if wait.await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    });
}

fn reveal_existing_main_window(app: &AppHandle, window: &tauri::WebviewWindow) {
    cancel_idle_hibernate(app);
    let _ = window.show();
    let _ = window.unminimize();
    if let Some(state) = app.try_state::<AppState>() {
        if state.hibernate.take_pending_maximize() {
            let _ = window.maximize();
        }
    }
    let _ = window.set_focus();
}

/// Ensures the `"main"` WebView window exists (strictly dispatched on the main GUI thread).
/// - When `reveal` is `true`, shows and focuses it (smoothly after mount or fallback timeout on cold rebuild).
/// - When `reveal` is `false`, keeps it hidden in the background (e.g., for silent tray playback wakeup).
pub fn ensure_main_window(app: &AppHandle, reveal: bool) {
    let app_handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || {
        ensure_main_window_on_main_thread(&app_handle, reveal);
    }) {
        warn!("Failed dispatching ensure_main_window to main thread: {err}");
    }
}

fn ensure_main_window_on_main_thread(app: &AppHandle, reveal: bool) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };

    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        if reveal {
            state.hibernate.mark_reveal_on_ready(false);
            reveal_existing_main_window(app, &window);
        }
        return;
    }

    if reveal {
        state.hibernate.mark_reveal_on_ready(true);
    }

    // Prevent duplicate concurrent rebuilds without holding a mutex across main-thread dispatch
    let Some(_guard) = state.hibernate.try_begin_creating_main() else {
        return;
    };

    // Re-check after acquiring creation guard
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        if reveal || state.hibernate.take_reveal_on_ready() {
            reveal_existing_main_window(app, &window);
        }
        return;
    }

    let Some(window_config) = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == MAIN_WINDOW_LABEL)
        .or_else(|| app.config().app.windows.first())
        .cloned()
    else {
        warn!("No main window configuration found for rebuild");
        return;
    };

    state.hibernate.bump_generation();
    state.hibernate.mark_main_ready(false);

    let builder = match WebviewWindowBuilder::from_config(app, &window_config) {
        Ok(b) => b.visible(false),
        Err(err) => {
            warn!("Failed constructing main window builder from config: {err}");
            return;
        }
    };

    match builder.build() {
        Ok(window) => {
            state.hibernate.mark_hibernated(false);
            #[cfg(desktop)]
            {
                let geom = state.state_store.get_window_geometry().or_else(|| {
                    state
                        .last_normal_geometry
                        .lock()
                        .ok()
                        .and_then(|g| g.clone())
                });
                // Never call maximize() while hidden (Win32 SW_MAXIMIZE forces the window visible).
                // Defer maximize until reveal_existing_main_window runs.
                let should_maximize = geom.as_ref().map(|g| g.maximized).unwrap_or(false);
                state.hibernate.set_pending_maximize(should_maximize);
                crate::restore_main_window_geometry(&window, geom.as_ref(), false);
            }
            crate::apply_main_window_zoom(&window, state.state_store.get_settings().ui_scale);
            info!("Rebuilt main WebView on demand (reveal={reveal})");

            if state.hibernate.is_main_ready() {
                if state.hibernate.take_reveal_on_ready() {
                    reveal_existing_main_window(app, &window);
                }
            } else if reveal || state.hibernate.reveal_on_ready.load(Ordering::SeqCst) {
                // Fallback timer ensures window still appears even if frontend takes longer than expected
                let app_fallback = app.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(REVEAL_FALLBACK_DELAY_MS)).await;
                    let app_for_main = app_fallback.clone();
                    if let Err(err) = app_fallback.run_on_main_thread(move || {
                        let Some(state) = app_for_main.try_state::<AppState>() else {
                            return;
                        };
                        if state.hibernate.take_reveal_on_ready() {
                            if let Some(win) = app_for_main.get_webview_window(MAIN_WINDOW_LABEL) {
                                reveal_existing_main_window(&app_for_main, &win);
                            }
                        }
                    }) {
                        warn!("Failed scheduling main-thread fallback reveal: {err}");
                    }
                });
            }
        }
        Err(err) => {
            warn!("Failed rebuilding main WebView window: {err}");
            state.hibernate.mark_hibernated(true);
            state.hibernate.mark_reveal_on_ready(false);
        }
    }
}

/// Called by frontend once initial mount, media listener binding & wakeup restoration have settled.
pub fn handle_main_ready(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };

    // Atomically mark main WebView ready and drain any tray media action queued before ready
    // so handle_media_action() can never slip an action in between check and flush.
    if let Some(action) = state.hibernate.mark_main_ready_and_take_pending() {
        let _ = app.emit(
            "aria://media-control",
            serde_json::json!({ "action": action }),
        );
    }

    if state.hibernate.take_reveal_on_ready() {
        let app_for_main = app.clone();
        if let Err(err) = app.run_on_main_thread(move || {
            if let Some(window) = app_for_main.get_webview_window(MAIN_WINDOW_LABEL) {
                reveal_existing_main_window(&app_for_main, &window);
            }
        }) {
            warn!("Failed dispatching main-ready reveal to main thread: {err}");
        }
    } else {
        evaluate_idle_hibernate(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hibernation_preserves_playback_and_defers_transitions() {
        use AudioPlaybackState::*;
        let ctrl = HibernateController::new();
        for state in [Loading, Seeking, Stopping, Buffering] {
            ctrl.sync_audio_state(state);
            assert!(!ctrl.can_destroy());
        }
        for state in [Idle, Error, Ended, Paused, Draining, Playing] {
            ctrl.sync_audio_state(state);
            assert!(ctrl.can_destroy());
        }
        ctrl.begin_hibernation();
        assert!(ctrl.is_hibernated());
        assert!(ctrl.is_playing());
        let _creating = ctrl.try_begin_creating_main();
        assert!(!ctrl.can_destroy());
    }

    #[test]
    fn generation_bump_invalidates_prior_timers() {
        let ctrl = HibernateController::new();
        let g1 = ctrl.bump_generation();
        assert_eq!(ctrl.current_generation(), g1);

        let g2 = ctrl.bump_generation();
        assert_ne!(g1, g2);
        assert_eq!(ctrl.current_generation(), g2);
    }

    #[test]
    fn wakeup_payload_consumes_snapshot_and_pending_action_once() {
        let ctrl = HibernateController::new();
        let snap = HibernateSnapshot {
            current_time_sec: 102.5,
            is_fm_mode: true,
            hero_open: true,
            queue_open: false,
            nav_history: vec![serde_json::json!({ "page": "fm" })],
            nav_index: 0,
        };
        ctrl.save_snapshot(snap.clone());
        assert!(ctrl.is_fm_mode());
        ctrl.update_snapshot_time(0.0);
        let snap = HibernateSnapshot {
            current_time_sec: 0.0,
            ..snap
        };
        ctrl.set_pending_media_action("toggle".into());

        let first = ctrl.consume_wakeup();
        assert_eq!(first.hibernate_snapshot, Some(snap));
        assert_eq!(first.pending_media_action.as_deref(), Some("toggle"));

        let second = ctrl.consume_wakeup();
        assert!(second.hibernate_snapshot.is_none());
        assert!(second.pending_media_action.is_none());
    }

    #[test]
    fn pending_media_action_keeps_latest_request_only() {
        let ctrl = HibernateController::new();
        ctrl.set_pending_media_action("toggle".into());
        ctrl.set_pending_media_action("next".into());

        let payload = ctrl.consume_wakeup();
        assert_eq!(payload.pending_media_action.as_deref(), Some("next"));
    }

    #[test]
    fn creating_main_guard_prevents_reentry_and_releases_on_drop() {
        let ctrl = HibernateController::new();
        let guard = ctrl.try_begin_creating_main();
        assert!(guard.is_some());
        assert!(ctrl.try_begin_creating_main().is_none());

        drop(guard);
        assert!(ctrl.try_begin_creating_main().is_some());
    }

    #[test]
    fn cached_profile_persists_across_wakeups_until_cleared() {
        let ctrl = HibernateController::new();
        let profile = UserProfile {
            user_id: 1001,
            nickname: "Captain".into(),
            avatar_url: "https://example.com/a.jpg".into(),
            vip_type: 11,
        };
        ctrl.set_cached_profile(Some(profile.clone()));

        let first = ctrl.consume_wakeup();
        assert_eq!(first.cached_profile.as_ref().map(|p| p.user_id), Some(1001));

        let second = ctrl.consume_wakeup();
        assert_eq!(
            second.cached_profile.as_ref().map(|p| p.user_id),
            Some(1001)
        );

        ctrl.set_cached_profile(None);
        assert!(ctrl.consume_wakeup().cached_profile.is_none());
    }

    #[test]
    fn take_pending_media_action_flushes_actions_queued_after_wakeup_consume() {
        let ctrl = HibernateController::new();
        ctrl.set_pending_media_action("toggle".into());
        assert_eq!(
            ctrl.consume_wakeup().pending_media_action.as_deref(),
            Some("toggle")
        );

        // Action arrives between session_consume_wakeup and app_main_ready
        ctrl.set_pending_media_action("next".into());
        assert_eq!(ctrl.take_pending_media_action().as_deref(), Some("next"));
        assert!(ctrl.take_pending_media_action().is_none());
    }

    #[test]
    fn save_snapshot_clamps_oversized_nav_history_and_adjusts_index() {
        let ctrl = HibernateController::new();
        let history: Vec<serde_json::Value> = (0..150)
            .map(|i| serde_json::json!({ "page": "playlist", "id": i }))
            .collect();
        ctrl.save_snapshot(HibernateSnapshot {
            current_time_sec: 12.0,
            is_fm_mode: false,
            hero_open: false,
            queue_open: false,
            nav_history: history,
            nav_index: 120,
        });

        let snap = ctrl.consume_wakeup().hibernate_snapshot.unwrap();
        assert_eq!(snap.nav_history.len(), MAX_HIBERNATE_NAV_HISTORY);
        // 50 oldest items dropped -> index 120 shifts to 70, pointing to playlist id 120
        assert_eq!(snap.nav_index, 70);
        assert_eq!(snap.nav_history[snap.nav_index]["id"], 120);
    }

    #[test]
    fn queue_media_action_and_mark_ready_are_atomic() {
        let ctrl = HibernateController::new();
        assert!(!ctrl.queue_media_action_if_not_ready(true, "toggle"));
        assert_eq!(
            ctrl.mark_main_ready_and_take_pending().as_deref(),
            Some("toggle")
        );
        assert!(ctrl.is_main_ready());
        // Once ready with an existing window, action should emit immediately instead of queueing
        assert!(ctrl.queue_media_action_if_not_ready(true, "next"));
        assert!(ctrl.take_pending_media_action().is_none());
        // If window is missing even when ready flag was set, must queue safely
        assert!(!ctrl.queue_media_action_if_not_ready(false, "previous"));
        assert_eq!(
            ctrl.take_pending_media_action().as_deref(),
            Some("previous")
        );
    }
}
