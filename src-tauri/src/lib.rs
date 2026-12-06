mod commands;
mod error;
mod infra;
mod netease;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{Manager, PhysicalPosition, PhysicalSize, WebviewWindow, WindowEvent};
use tracing::{info, warn};

use crate::commands::AppState;
use crate::infra::auth_store::AuthStore;
use crate::infra::cache::CacheManager;
use crate::infra::media_controls::MediaControlsManager;
use crate::infra::protocol::handle_aria_request;
use crate::infra::state_store::{StateStore, WindowGeometry};
use crate::infra::tray::{setup_tray, show_and_focus_main_window};
use crate::netease::client::NeteaseClient;
use crate::netease::resolver::NeteaseTrackResolver;

const MIN_LOGICAL_WIDTH: u32 = 920;
const MIN_LOGICAL_HEIGHT: u32 = 620;

fn is_valid_window_size(width: u32, height: u32, scale_factor: f64) -> bool {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let logical_w = (width as f64) / scale;
    let logical_h = (height as f64) / scale;
    logical_w >= (MIN_LOGICAL_WIDTH as f64) - 1.0 && logical_h >= (MIN_LOGICAL_HEIGHT as f64) - 1.0
}

pub(crate) fn persist_window_and_cache(window: &WebviewWindow) {
    let Some(state) = window.try_state::<AppState>() else {
        return;
    };
    let maximized = window.is_maximized().unwrap_or(false);
    let scale = window.scale_factor().unwrap_or(1.0);
    let normal_geom = state
        .last_normal_geometry
        .lock()
        .ok()
        .and_then(|g| g.clone());

    if let Some(mut geom) = normal_geom {
        geom.maximized = maximized;
        state.state_store.save_window_geometry(geom);
    } else if !maximized {
        if let (Ok(size), Ok(pos)) = (window.inner_size(), window.outer_position()) {
            if is_valid_window_size(size.width, size.height, scale) {
                state.state_store.save_window_geometry(WindowGeometry {
                    width: size.width,
                    height: size.height,
                    x: pos.x,
                    y: pos.y,
                    maximized: false,
                });
            }
        }
    }

    state.cache.flush_dirty_indexes();
}

fn is_position_on_any_monitor(
    monitors: &[tauri::Monitor],
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> bool {
    if monitors.is_empty() {
        return false;
    }
    let center_x = x.saturating_add((width / 2) as i32);
    let center_y = y.saturating_add((height / 2) as i32);
    monitors.iter().any(|m| {
        let pos = m.position();
        let size = m.size();
        let right = pos.x.saturating_add(size.width as i32);
        let bottom = pos.y.saturating_add(size.height as i32);
        center_x >= pos.x && center_x <= right && center_y >= pos.y && center_y <= bottom
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aria01_lib=info,warn".into()),
        )
        .try_init();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_and_focus_main_window(app);
        }))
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

            let state_store = StateStore::load(app_data_dir.clone());
            let settings = state_store.get_settings();
            let auth_store = AuthStore::new(app_data_dir);
            let initial_cookie = auth_store.load_cookie();

            let netease = NeteaseClient::new(settings.follow_system_proxy, initial_cookie)
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)?;
            let resolver = Arc::new(NeteaseTrackResolver::new(netease.clone()));
            let cache = CacheManager::new(
                app_cache_dir,
                settings.cover_cache_limit_mb,
                settings.audio_cache_limit_mb,
            );
            let media_controls = MediaControlsManager::new();

            let initial_geom = state_store.get_window_geometry();
            let cache_for_flusher = cache.clone();

            // Manage AppState BEFORE touching window geometry or spawning background tasks,
            // so window events (Resized/Moved/CloseRequested) and aria:// requests never race.
            app.manage(AppState {
                netease,
                resolver,
                auth_store,
                cache,
                state_store,
                media_controls,
                last_normal_geometry: Arc::new(Mutex::new(initial_geom.clone())),
                is_quitting: Arc::new(AtomicBool::new(false)),
            });

            // Restore persisted normal-state window geometry if valid for current DPI and visible on a monitor
            if let Some(window) = app.get_webview_window("main") {
                let scale = window.scale_factor().unwrap_or(1.0);
                if let Some(ref geom) = initial_geom {
                    if is_valid_window_size(geom.width, geom.height, scale) {
                        let _ = window.set_size(PhysicalSize::new(geom.width, geom.height));
                        if let Ok(monitors) = window.available_monitors() {
                            if is_position_on_any_monitor(
                                &monitors,
                                geom.x,
                                geom.y,
                                geom.width,
                                geom.height,
                            ) {
                                let _ =
                                    window.set_position(PhysicalPosition::new(geom.x, geom.y));
                            }
                        }
                        if geom.maximized {
                            let _ = window.maximize();
                        }
                    }
                }
            }

            // Periodically flush dirty LRU access timestamps to disk without blocking hot paths
            tauri::async_runtime::spawn(async move {
                let mut interval = tokio::time::interval(Duration::from_secs(10));
                interval.tick().await;
                loop {
                    interval.tick().await;
                    let c = cache_for_flusher.clone();
                    if let Err(err) = tokio::task::spawn_blocking(move || c.flush_dirty_indexes()).await {
                        warn!("Periodic cache index flush task failed: {err}");
                    }
                }
            });

            info!("Aria01 backend initialized");

            if let Err(err) = setup_tray(app) {
                warn!("System tray setup failed: {err}");
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            match event {
                WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                    let maximized = window.is_maximized().unwrap_or(false);
                    let minimized = window.is_minimized().unwrap_or(false);
                    if !maximized && !minimized {
                        let scale = window.scale_factor().unwrap_or(1.0);
                        if let (Ok(size), Ok(pos)) = (window.inner_size(), window.outer_position()) {
                            if is_valid_window_size(size.width, size.height, scale) {
                                if let Some(state) = window.try_state::<AppState>() {
                                    if let Ok(mut guard) = state.last_normal_geometry.lock() {
                                        *guard = Some(WindowGeometry {
                                            width: size.width,
                                            height: size.height,
                                            x: pos.x,
                                            y: pos.y,
                                            maximized: false,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
                WindowEvent::CloseRequested { api, .. } => {
                    if let Some(webview_window) = window.app_handle().get_webview_window("main") {
                        persist_window_and_cache(&webview_window);
                    }
                    let Some(state) = window.try_state::<AppState>() else {
                        return;
                    };
                    let quitting = state.is_quitting.load(Ordering::SeqCst);
                    let minimize_to_tray = state.state_store.get_settings().minimize_to_tray;
                    if !quitting && minimize_to_tray {
                        api.prevent_close();
                        let _ = window.hide();
                    } else if let Some(login_win) =
                        window.app_handle().get_webview_window(commands::WEB_LOGIN_WINDOW_LABEL)
                    {
                        let _ = login_win.close();
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::auth_get_account,
            commands::auth_web_login_open,
            commands::auth_web_login_check,
            commands::auth_web_login_close,
            commands::auth_import_cookie,
            commands::auth_logout,
            commands::netease_daily_songs,
            commands::netease_personal_fm,
            commands::netease_user_playlists,
            commands::netease_playlist_detail,
            commands::netease_liked_ids,
            commands::netease_like_track,
            commands::netease_fm_trash,
            commands::netease_scrobble,
            commands::netease_subscribe_playlist,
            commands::netease_user_albums,
            commands::netease_subscribe_album,
            commands::netease_recent_songs,
            commands::netease_search,
            commands::netease_album_detail,
            commands::netease_artist_detail,
            commands::netease_lyric,
            commands::audio_resolve,
            commands::cache_get_stats,
            commands::cache_clear,
            commands::settings_get,
            commands::settings_save,
            commands::session_load,
            commands::session_save,
            commands::media_sync_metadata,
            commands::media_sync_playback,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Aria01");
}
