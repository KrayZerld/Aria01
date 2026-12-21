use std::sync::atomic::Ordering;

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Manager};

use crate::commands::AppState;
use crate::infra::audio::background::handle_media_action;
use crate::infra::hibernate::{cancel_idle_hibernate, ensure_main_window, evaluate_idle_hibernate};
use crate::shell::taskbar_theme::{is_light_taskbar, watch_taskbar_theme, TaskbarThemeWatcher};

const TRAY_ID: &str = "aria01-tray";
const DEFAULT_TRAY_TOOLTIP: &str = "Aria01";
// Windows NOTIFYICONDATAW.szTip holds at most 127 UTF-16 code units plus NUL.
const MAX_TRAY_TOOLTIP_UTF16_UNITS: usize = 127;
const THEME_THREAD_NAME: &str = "aria01-tray-theme-watch";
const MENU_SHOW: &str = "tray_show";
const MENU_TOGGLE: &str = "tray_toggle";
const MENU_PREV: &str = "tray_prev";
const MENU_NEXT: &str = "tray_next";
const MENU_QUIT: &str = "tray_quit";

const TRAY_ICON_DARK_BYTES: &[u8] = include_bytes!("../../icons/tray-dark.png");
const TRAY_ICON_LIGHT_BYTES: &[u8] = include_bytes!("../../icons/tray-light.png");

fn load_adaptive_tray_icon(is_light_taskbar: bool) -> Option<Image<'static>> {
    let bytes = if is_light_taskbar {
        TRAY_ICON_LIGHT_BYTES
    } else {
        TRAY_ICON_DARK_BYTES
    };
    Image::from_bytes(bytes).ok()
}

pub fn show_and_focus_main_window(app: &AppHandle) {
    ensure_main_window(app, true);
}

pub(crate) fn format_tray_tooltip(playing: bool, track_name: Option<&str>) -> String {
    if !playing {
        return DEFAULT_TRAY_TOOLTIP.to_string();
    }
    let Some(trimmed) = track_name.map(str::trim).filter(|s| !s.is_empty()) else {
        return DEFAULT_TRAY_TOOLTIP.to_string();
    };
    if trimmed.encode_utf16().count() <= MAX_TRAY_TOOLTIP_UTF16_UNITS {
        return trimmed.to_string();
    }
    let mut out = String::new();
    let mut units = 0usize;
    let limit = MAX_TRAY_TOOLTIP_UTF16_UNITS - 1;
    for ch in trimmed.chars() {
        let ch_units = ch.len_utf16();
        if units + ch_units > limit {
            break;
        }
        out.push(ch);
        units += ch_units;
    }
    out.push('…');
    out
}

pub fn update_tray_tooltip(app: &AppHandle, playing: bool, track_name: Option<&str>) {
    let tooltip = format_tray_tooltip(playing, track_name);
    let app_for_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = app_for_main.tray_by_id(TRAY_ID) {
            let _ = tray.set_tooltip(Some(tooltip));
        }
    });
}

fn toggle_main_window_visibility(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let visible = window.is_visible().unwrap_or(false);
        let minimized = window.is_minimized().unwrap_or(false);
        if visible && !minimized {
            crate::persist_window_and_cache_async(&window);
            let _ = window.hide();
            evaluate_idle_hibernate(app);
        } else {
            ensure_main_window(app, true);
        }
    } else {
        ensure_main_window(app, true);
    }
}

pub fn setup_tray(app: &App) -> Result<TaskbarThemeWatcher, Box<dyn std::error::Error>> {
    let show_item = MenuItem::with_id(app, MENU_SHOW, "显示窗口", true, None::<&str>)?;
    let toggle_item = MenuItem::with_id(app, MENU_TOGGLE, "播放 / 暂停", true, None::<&str>)?;
    let prev_item = MenuItem::with_id(app, MENU_PREV, "上一首", true, None::<&str>)?;
    let next_item = MenuItem::with_id(app, MENU_NEXT, "下一首", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT, "退出 Aria01", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &show_item,
            &toggle_item,
            &prev_item,
            &next_item,
            &sep,
            &quit_item,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(DEFAULT_TRAY_TOOLTIP)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            MENU_SHOW => show_and_focus_main_window(app),
            MENU_TOGGLE => handle_media_action(app, "toggle"),
            MENU_PREV => handle_media_action(app, "previous"),
            MENU_NEXT => handle_media_action(app, "next"),
            MENU_QUIT => {
                cancel_idle_hibernate(app);
                if let Some(state) = app.try_state::<AppState>() {
                    state.is_quitting.store(true, Ordering::SeqCst);
                }
                if let Some(login_win) =
                    app.get_webview_window(crate::commands::WEB_LOGIN_WINDOW_LABEL)
                {
                    let _ = login_win.close();
                }
                if let Some(window) = app.get_webview_window("main") {
                    crate::persist_window_and_cache_sync(&window);
                } else if let Some(state) = app.try_state::<AppState>() {
                    state.cache.flush_dirty_indexes();
                }
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main_window_visibility(tray.app_handle());
            }
        });

    let initial_light = is_light_taskbar();
    if let Some(icon) = load_adaptive_tray_icon(initial_light) {
        builder = builder.icon(icon);
    } else if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    } else if let Ok(icon) = Image::from_bytes(include_bytes!("../../icons/32x32.png")) {
        builder = builder.icon(icon);
    }

    builder.build(app)?;

    let app_handle = app.handle().clone();
    let watcher = watch_taskbar_theme(THEME_THREAD_NAME, initial_light, move |is_light| {
        let app_for_main = app_handle.clone();
        let _ = app_handle.run_on_main_thread(move || {
            if let (Some(tray), Some(icon)) = (
                app_for_main.tray_by_id(TRAY_ID),
                load_adaptive_tray_icon(is_light),
            ) {
                let _ = tray.set_icon(Some(icon));
            }
        });
    });

    Ok(watcher)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_tooltip_defaults_to_aria01_when_not_playing_or_empty() {
        assert_eq!(format_tray_tooltip(false, None), "Aria01");
        assert_eq!(format_tray_tooltip(false, Some("晴天")), "Aria01");
        assert_eq!(format_tray_tooltip(true, None), "Aria01");
        assert_eq!(format_tray_tooltip(true, Some("   ")), "Aria01");
    }

    #[test]
    fn tray_tooltip_shows_track_name_when_playing_and_truncates_safely() {
        assert_eq!(format_tray_tooltip(true, Some("  夜曲  ")), "夜曲");

        let long_name = "🎵".repeat(80);
        let formatted = format_tray_tooltip(true, Some(&long_name));
        assert!(formatted.ends_with('…'));
        assert!(formatted.encode_utf16().count() <= MAX_TRAY_TOOLTIP_UTF16_UNITS);
    }
}
