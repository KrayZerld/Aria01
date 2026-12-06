use std::sync::atomic::Ordering;

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Emitter, Manager};

use crate::commands::AppState;

const MENU_SHOW: &str = "tray_show";
const MENU_TOGGLE: &str = "tray_toggle";
const MENU_PREV: &str = "tray_prev";
const MENU_NEXT: &str = "tray_next";
const MENU_QUIT: &str = "tray_quit";

pub fn show_and_focus_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn toggle_main_window_visibility(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let visible = window.is_visible().unwrap_or(false);
        let minimized = window.is_minimized().unwrap_or(false);
        if visible && !minimized {
            let _ = window.hide();
        } else {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }
}

pub fn setup_tray(app: &App) -> Result<(), Box<dyn std::error::Error>> {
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

    let mut builder = TrayIconBuilder::with_id("aria01-tray")
        .tooltip("Aria01")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            MENU_SHOW => show_and_focus_main_window(app),
            MENU_TOGGLE => {
                let _ = app.emit(
                    "aria://media-control",
                    serde_json::json!({ "action": "toggle" }),
                );
            }
            MENU_PREV => {
                let _ = app.emit(
                    "aria://media-control",
                    serde_json::json!({ "action": "previous" }),
                );
            }
            MENU_NEXT => {
                let _ = app.emit(
                    "aria://media-control",
                    serde_json::json!({ "action": "next" }),
                );
            }
            MENU_QUIT => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.is_quitting.store(true, Ordering::SeqCst);
                }
                if let Some(login_win) =
                    app.get_webview_window(crate::commands::WEB_LOGIN_WINDOW_LABEL)
                {
                    let _ = login_win.close();
                }
                if let Some(window) = app.get_webview_window("main") {
                    crate::persist_window_and_cache(&window);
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

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    } else if let Ok(icon) = Image::from_bytes(include_bytes!("../../icons/32x32.png")) {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}
