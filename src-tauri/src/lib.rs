mod commands;
mod domain;
mod error;
mod infra;
mod netease;
pub mod shell;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{Emitter, Manager, RunEvent, WebviewWindow, WindowEvent};
use tracing::{info, warn};

use crate::commands::AppState;
use crate::infra::audio::background;
use crate::infra::audio::types::{AudioCommand, AudioEvent, AudioPlaybackState, EqPreset};
use crate::infra::audio::{NativeAudioBackend, NativeAudioEngine, ProgressiveSourceOpener};
use crate::infra::auth_store::AuthStore;
use crate::infra::cache::CacheManager;
#[cfg(desktop)]
use crate::infra::hibernate::cancel_idle_hibernate;
use crate::infra::hibernate::{evaluate_idle_hibernate, HibernateController};
use crate::infra::protocol::handle_aria_request;
use crate::infra::smtc::{SmtcController, Timeline};
use crate::infra::state_store::StateStore;
#[cfg(desktop)]
use crate::infra::tray::{setup_tray, show_and_focus_main_window};
use crate::netease::client::NeteaseClient;
use crate::netease::crypto::generate_device_id;
use crate::netease::resolver::NeteaseTrackResolver;
#[cfg(desktop)]
use crate::shell::taskbar_theme::TaskbarThemeWatcher;
#[cfg(desktop)]
use crate::shell::window_geometry::{
    capture_window_geometry as shell_capture_window_geometry, is_valid_window_size,
    merge_window_geometry, restore_window_geometry, NormalBounds, WindowGeometry,
};

#[cfg(desktop)]
const MIN_LOGICAL_WIDTH: u32 = 920;
#[cfg(desktop)]
const MIN_LOGICAL_HEIGHT: u32 = 620;

#[cfg(desktop)]
struct TrayWatcherState(Mutex<Option<TaskbarThemeWatcher>>);

#[cfg(desktop)]
fn capture_window_geometry(window: &WebviewWindow, state: &AppState) -> Option<WindowGeometry> {
    let previous = state
        .last_normal_geometry
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .or_else(|| state.state_store.get_window_geometry());

    match shell_capture_window_geometry(window, MIN_LOGICAL_WIDTH, MIN_LOGICAL_HEIGHT) {
        Some(captured) => Some(merge_window_geometry(previous.as_ref(), captured)),
        None => previous,
    }
}

/// Non-blocking persistence for interactive GUI paths (hide-to-tray, tray toggle, idle hibernate).
/// Captures window geometry on the GUI thread, then offloads fsync/disk IO to Tokio's blocking pool.
pub(crate) fn persist_window_and_cache_async(window: &WebviewWindow) {
    let Some(state) = window.try_state::<AppState>() else {
        return;
    };
    #[cfg(desktop)]
    let geom = capture_window_geometry(window, &state);
    #[cfg(desktop)]
    let state_store = state.state_store.clone();
    let cache = state.cache.clone();

    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(desktop)]
        if let Some(geom) = geom {
            state_store.save_window_geometry(geom);
        }
        cache.flush_dirty_indexes();
    });
}

/// Synchronous persistence strictly for final process teardown (quit / non-tray close).
pub(crate) fn persist_window_and_cache_sync(window: &WebviewWindow) {
    let Some(state) = window.try_state::<AppState>() else {
        return;
    };
    #[cfg(desktop)]
    if let Some(geom) = capture_window_geometry(window, &state) {
        state.state_store.save_window_geometry(geom);
    }
    state.cache.flush_dirty_indexes();
}

#[cfg(desktop)]
pub(crate) fn restore_main_window_geometry(
    window: &WebviewWindow,
    geom: Option<&WindowGeometry>,
    allow_maximize: bool,
) {
    let Some(geom) = geom else {
        return;
    };
    let mut target = geom.clone();
    if !allow_maximize {
        target.maximized = false;
    }
    restore_window_geometry(window, &target, MIN_LOGICAL_WIDTH, MIN_LOGICAL_HEIGHT);
}

pub(crate) fn apply_main_window_zoom(window: &WebviewWindow, ui_scale: f64) {
    let factor = crate::infra::state_store::sanitize_ui_scale(ui_scale);
    if let Err(err) = window.set_zoom(factor) {
        warn!("Failed applying main window UI zoom {factor}: {err}");
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aria01_lib=info,warn".into()),
        )
        .try_init();

    #[cfg(desktop)]
    shell::app_identity::bind_process_aumid();

    let builder = tauri::Builder::default();
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        show_and_focus_main_window(app);
    }));

    let app = builder
        .register_asynchronous_uri_scheme_protocol("aria", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn(async move {
                let Some(state) = app.try_state::<AppState>() else {
                    let mut resp = tauri::http::Response::new(b"Backend initializing".to_vec());
                    *resp.status_mut() = tauri::http::StatusCode::SERVICE_UNAVAILABLE;
                    responder.respond(resp);
                    return;
                };
                let netease = state.netease.clone();
                let cache = state.cache.clone();
                let response = handle_aria_request(request, netease, cache).await;
                responder.respond(response);
            });
        })
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("aria01"));
            let app_cache_dir = app
                .path()
                .app_cache_dir()
                .unwrap_or_else(|_| app_data_dir.join("cache"));

            let local_history =
                domain::listening_history::LocalHistoryStore::load(app_data_dir.clone());
            let state_store = StateStore::load(app_data_dir.clone());
            let settings = state_store.get_settings();
            let auth_store = AuthStore::new(app_data_dir.clone());
            let initial_cookie = auth_store.load_cookie();

            let device_id = state_store.get_or_init_device_id(generate_device_id);
            let netease = NeteaseClient::new(
                settings.follow_system_proxy,
                initial_cookie,
                Some(device_id),
            )
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            let resolver = Arc::new(NeteaseTrackResolver::new(netease.clone()));
            let cache = CacheManager::new(
                app_cache_dir,
                settings.cover_cache_limit_mb,
                settings.audio_cache_limit_mb,
            );
            let hibernate = HibernateController::new();
            let active_track_name = Arc::new(Mutex::new(None::<String>));
            let media_app = app.handle().clone();
            let identity_data_dir = app_data_dir.clone();
            let smtc = Arc::new(SmtcController::new(
                cache.clone(),
                move || {
                    #[cfg(desktop)]
                    shell::app_identity::register_windows_identity(&identity_data_dir);
                    #[cfg(not(desktop))]
                    let _ = &identity_data_dir;
                },
                move |action| {
                    background::handle_media_action(&media_app, action);
                },
            ));
            let mut timeline = Timeline::default();
            let media_progress = Arc::clone(&smtc);

            let app_for_audio = app.handle().clone();
            let hibernate_for_audio = hibernate.clone();
            let track_name_for_audio = Arc::clone(&active_track_name);
            let rt_handle = tauri::async_runtime::handle().inner().clone();
            let opener =
                ProgressiveSourceOpener::new(cache.clone(), netease.clone(), rt_handle.clone());
            let backend = NativeAudioBackend::new(opener);
            let audio = {
                let _guard = rt_handle.enter();
                let app_for_timer = app_for_audio.clone();
                NativeAudioEngine::with_timer(
                    backend,
                    move |event| match event {
                        AudioEvent::Transitioned(commit) => {
                            if let Some(state) = app_for_audio.try_state::<AppState>() {
                                let (plan, snapshot) = *commit;
                                timeline = Default::default();
                                timeline.state(snapshot.state, Some(0), &state.smtc);
                                if let Some(event) = state.background.commit(&state, plan, snapshot)
                                {
                                    let _ = app_for_audio.emit("aria://audio-transitioned", &event);
                                }
                            }
                        }
                        AudioEvent::Waveform(waveform) => {
                            let _ = app_for_audio.emit("aria://audio-waveform", &waveform);
                        }
                        AudioEvent::Progress(progress) => {
                            background::maybe_prepare(&app_for_audio, &progress);
                            if let Some(ms) = timeline.progress(&progress, &media_progress) {
                                if let Some(state) = app_for_audio.try_state::<AppState>() {
                                    state.fill_track_duration(ms);
                                }
                            }
                            if hibernate_for_audio.is_hibernated() {
                                hibernate_for_audio.update_snapshot_time(progress.current_sec);
                            }
                            let _ = app_for_audio.emit("aria://audio-progress", &progress);
                        }
                        AudioEvent::State(state_evt) => {
                            hibernate_for_audio.sync_audio_state(state_evt.state);
                            if let Some(state) = app_for_audio.try_state::<AppState>() {
                                state.sync_media_state(&mut timeline, &state_evt);
                            }
                            if state_evt.state != AudioPlaybackState::Ended
                                || !background::handle_ended(&app_for_audio, &state_evt)
                            {
                                let _ = app_for_audio.emit("aria://audio-state", &state_evt);
                            }
                            #[cfg(desktop)]
                            {
                                let is_playing = matches!(
                                    state_evt.state,
                                    AudioPlaybackState::Playing | AudioPlaybackState::Draining
                                );
                                let name = track_name_for_audio.lock().ok().and_then(|g| g.clone());
                                crate::infra::tray::update_tray_tooltip(
                                    &app_for_audio,
                                    is_playing,
                                    name.as_deref(),
                                );
                            }
                            #[cfg(not(desktop))]
                            let _ = &track_name_for_audio;
                        }
                    },
                    move |snapshot| {
                        let _ = app_for_timer.emit("aria://sleep-timer-changed", snapshot);
                    },
                )
            };

            let initial_playback = state_store.get_playback_snapshot();
            let initial_volume = initial_playback.volume.clamp(0.0, 1.0);
            let initial_muted = initial_playback.muted;
            let initial_track_fade = settings.track_fade_enabled;
            let initial_eq = match settings.eq_preset.as_str() {
                "vocal" => EqPreset::Vocal,
                "bass" => EqPreset::Bass,
                "lateNight" => EqPreset::LateNight,
                _ => EqPreset::Flat,
            };
            let initial_loudness = settings.loudness_normalization;
            rt_handle.block_on(async {
                let _ = audio
                    .execute(AudioCommand::SetOutputDevice(
                        settings.output_device_id.clone(),
                    ))
                    .await;
                let _ = audio
                    .execute(AudioCommand::SetGaplessEnabled(settings.gapless_enabled))
                    .await;
                let _ = audio.execute(AudioCommand::SetVolume(initial_volume)).await;
                let _ = audio.execute(AudioCommand::SetMuted(initial_muted)).await;
                let _ = audio
                    .execute(AudioCommand::SetTrackFade(initial_track_fade))
                    .await;
                let _ = audio.execute(AudioCommand::SetEqPreset(initial_eq)).await;
                let _ = audio
                    .execute(AudioCommand::SetLoudnessNormalization(initial_loudness))
                    .await;
            });

            #[cfg(not(desktop))]
            let initial_geom = None;
            #[cfg(desktop)]
            let initial_geom = state_store.get_window_geometry();
            let cache_for_startup = cache.clone();
            let cache_for_flusher = cache.clone();
            let is_quitting = Arc::new(AtomicBool::new(false));
            let is_quitting_for_flusher = Arc::clone(&is_quitting);

            let initial_ui_scale = settings.ui_scale;

            // Manage AppState BEFORE touching window geometry or spawning background tasks,
            // so window events (Resized/Moved/CloseRequested) and aria:// requests never race.
            app.manage(AppState {
                local_history,
                netease,
                resolver,
                auth_store,
                auth: Default::default(),
                cache,
                state_store,
                hibernate,
                sleep_timer: audio.sleep_timer(),
                audio,
                smtc,
                active_resolved_audio: Arc::default(),
                background: background::Coordinator::new(),
                active_track_meta: Mutex::default(),
                transport_lock: tokio::sync::Mutex::new(()),
                active_track_name,
                last_normal_geometry: Arc::new(Mutex::new(initial_geom.clone())),
                settings_write_lock: Arc::new(tokio::sync::Mutex::new(())),
                is_quitting,
            });

            // Restore persisted normal-state window geometry if valid for current DPI and visible on a monitor
            if let Some(window) = app.get_webview_window("main") {
                #[cfg(desktop)]
                restore_main_window_geometry(&window, initial_geom.as_ref(), true);
                apply_main_window_zoom(&window, initial_ui_scale);
            }

            // Defer disk orphan/missing-entry cache sweep off the GUI startup thread
            tauri::async_runtime::spawn(async move {
                if let Err(err) =
                    tokio::task::spawn_blocking(move || cache_for_startup.run_startup_maintenance())
                        .await
                {
                    warn!("Startup cache maintenance task failed: {err}");
                }
            });

            // Periodically flush dirty LRU access timestamps to disk without waking blocking pool while idle
            tauri::async_runtime::spawn(async move {
                let mut interval = tokio::time::interval(Duration::from_secs(10));
                interval.tick().await;
                loop {
                    interval.tick().await;
                    if is_quitting_for_flusher.load(Ordering::SeqCst) {
                        break;
                    }
                    if !cache_for_flusher.has_dirty_indexes() {
                        continue;
                    }
                    let c = cache_for_flusher.clone();
                    if let Err(err) =
                        tokio::task::spawn_blocking(move || c.flush_dirty_indexes()).await
                    {
                        warn!("Periodic cache index flush task failed: {err}");
                    }
                }
            });

            info!("Aria01 backend initialized");

            #[cfg(desktop)]
            match setup_tray(app) {
                Ok(watcher) => {
                    app.manage(TrayWatcherState(Mutex::new(Some(watcher))));
                }
                Err(err) => {
                    warn!("System tray setup failed: {err}");
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == commands::WEB_LOGIN_WINDOW_LABEL {
                if matches!(event, WindowEvent::Destroyed) {
                    evaluate_idle_hibernate(window.app_handle());
                }
                return;
            }
            if window.label() != "main" {
                return;
            }
            match event {
                WindowEvent::Destroyed => {
                    if let Some(state) = window.try_state::<AppState>() {
                        state.hibernate.mark_main_ready(false);
                        state
                            .background
                            .rollback(window.app_handle(), &state.hibernate);
                    }
                }
                #[cfg(desktop)]
                WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                    let maximized = window.is_maximized().unwrap_or(false);
                    let minimized = window.is_minimized().unwrap_or(false);
                    if !maximized && !minimized {
                        let scale = window.scale_factor().unwrap_or(1.0);
                        if let (Ok(size), Ok(pos)) = (window.inner_size(), window.outer_position())
                        {
                            if is_valid_window_size(
                                size.width,
                                size.height,
                                scale,
                                MIN_LOGICAL_WIDTH,
                                MIN_LOGICAL_HEIGHT,
                            ) {
                                if let Some(state) = window.try_state::<AppState>() {
                                    if let Ok(mut guard) = state.last_normal_geometry.lock() {
                                        *guard = Some(WindowGeometry::from_bounds(
                                            Some(NormalBounds {
                                                width: size.width,
                                                height: size.height,
                                                x: pos.x,
                                                y: pos.y,
                                            }),
                                            false,
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
                #[cfg(desktop)]
                WindowEvent::CloseRequested { api, .. } => {
                    let Some(state) = window.try_state::<AppState>() else {
                        return;
                    };
                    let quitting = state.is_quitting.load(Ordering::SeqCst);
                    let minimize_to_tray = state.state_store.get_settings().minimize_to_tray;
                    if !quitting && minimize_to_tray {
                        if let Some(webview_window) = window.app_handle().get_webview_window("main")
                        {
                            persist_window_and_cache_async(&webview_window);
                        }
                        api.prevent_close();
                        let _ = window.hide();
                        evaluate_idle_hibernate(window.app_handle());
                    } else {
                        if let Some(webview_window) = window.app_handle().get_webview_window("main")
                        {
                            persist_window_and_cache_sync(&webview_window);
                        }
                        state.is_quitting.store(true, Ordering::SeqCst);
                        cancel_idle_hibernate(window.app_handle());
                        if let Some(login_win) = window
                            .app_handle()
                            .get_webview_window(commands::WEB_LOGIN_WINDOW_LABEL)
                        {
                            let _ = login_win.close();
                        }
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::local_history_get,
            commands::local_history_record,
            commands::auth_get_account,
            commands::auth_web_login_open,
            commands::auth_web_login_check,
            commands::auth_web_login_close,
            commands::auth_import_cookie,
            commands::auth_cancel_flow,
            commands::auth_logout,
            commands::netease_daily_songs,
            commands::netease_personal_fm,
            commands::netease_user_playlists,
            commands::netease_playlist_detail,
            commands::netease_liked_ids,
            commands::netease_like_track,
            commands::netease_fm_trash,
            commands::netease_user_albums,
            commands::netease_search,
            commands::netease_album_detail,
            commands::netease_artist_detail,
            commands::netease_lyric,
            commands::audio_resolve,
            commands::audio_list_output_devices,
            commands::audio_set_output_device,
            commands::audio_prepare_next,
            commands::audio_clear_next,
            commands::audio_set_gapless_enabled,
            commands::audio_load,
            commands::audio_play,
            commands::audio_pause,
            commands::audio_stop,
            commands::sleep_timer_get,
            commands::sleep_timer_set,
            commands::sleep_timer_cancel,
            commands::audio_fade_out_and_stop,
            commands::audio_seek,
            commands::audio_set_volume,
            commands::audio_set_muted,
            commands::audio_set_track_fade,
            commands::audio_set_eq_preset,
            commands::audio_set_loudness_normalization,
            commands::audio_set_waveform_enabled,
            commands::audio_preload,
            commands::audio_clear_preload,
            commands::audio_get_snapshot,
            commands::cache_get_stats,
            commands::cache_clear,
            commands::settings_get,
            commands::settings_save,
            commands::session_load,
            commands::session_save,
            commands::session_save_hibernate,
            commands::session_consume_wakeup,
            commands::app_main_ready,
            commands::check_app_update,
            commands::open_release_url,
        ])
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(err) => {
            tracing::error!("Aria01 启动失败: {err}");
            std::process::exit(1);
        }
    };
    app.run(|app, event| match event {
        RunEvent::ExitRequested { code, api, .. } => {
            if let Some(state) = app.try_state::<AppState>() {
                let quitting = state.is_quitting.load(Ordering::SeqCst);
                #[cfg(not(desktop))]
                let keep_resident = false;
                #[cfg(desktop)]
                let keep_resident = state.hibernate.is_hibernated()
                    || state.state_store.get_settings().minimize_to_tray;
                // Only prevent implicit exit caused by all windows closing (code.is_none()).
                // Explicit exit requests (e.g. macOS Cmd+Q, OS shutdown, app.exit(code)) must always proceed.
                if code.is_none() && !quitting && keep_resident {
                    api.prevent_exit();
                } else {
                    state.is_quitting.store(true, Ordering::SeqCst);
                    state.smtc.shutdown();
                    let audio = state.audio.clone();
                    let _ = tauri::async_runtime::block_on(async move {
                        tokio::time::timeout(
                            Duration::from_millis(300),
                            audio.execute(AudioCommand::Shutdown),
                        )
                        .await
                    });
                    if let Some(window) = app.get_webview_window("main") {
                        persist_window_and_cache_sync(&window);
                    } else {
                        state.cache.flush_dirty_indexes();
                    }
                }
            }
        }
        #[cfg(desktop)]
        RunEvent::Exit => {
            if let Some(state) = app.try_state::<AppState>() {
                state.smtc.shutdown();
            }
            if let Some(state) = app.try_state::<TrayWatcherState>() {
                let watcher = state
                    .0
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .take();
                if let Some(mut watcher) = watcher {
                    watcher.stop();
                }
            }
        }
        _ => {}
    });
}
