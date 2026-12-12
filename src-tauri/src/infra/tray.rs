use std::sync::atomic::Ordering;

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Manager};

use crate::commands::AppState;
use crate::infra::hibernate::{
    cancel_idle_hibernate, dispatch_tray_media_action, ensure_main_window, evaluate_idle_hibernate,
};

const TRAY_ID: &str = "aria01-tray";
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

#[cfg(target_os = "windows")]
mod win_taskbar_theme {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use std::ptr;

    type Hkey = isize;
    // Win32 sign-extends predefined registry handles from a 32-bit LONG.
    const HKEY_CURRENT_USER: Hkey = -2147483647i32 as isize;
    const KEY_READ: u32 = 0x0002_0019;
    const KEY_NOTIFY: u32 = 0x0010;
    const REG_DWORD: u32 = 4;
    const REG_NOTIFY_CHANGE_LAST_SET: u32 = 0x0000_0004;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            hkey: Hkey,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut Hkey,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: Hkey,
            lp_value_name: *const u16,
            lp_reserved: *mut u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegNotifyChangeKeyValue(
            hkey: Hkey,
            b_watch_subtree: i32,
            dw_notify_filter: u32,
            h_event: RawHandle,
            f_asynchronous: i32,
        ) -> i32;
        fn RegCloseKey(hkey: Hkey) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateEventW(
            attributes: *const std::ffi::c_void,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> RawHandle;
        fn WaitForSingleObject(handle: RawHandle, milliseconds: u32) -> u32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    const SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    const VALUE_NAME: &str = "SystemUsesLightTheme";

    fn query_from_hkey(hkey: Hkey) -> Option<bool> {
        let value_name = to_wide(VALUE_NAME);
        let mut reg_type: u32 = 0;
        let mut data: u32 = 0;
        let mut data_len: u32 = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegQueryValueExW(
                hkey,
                value_name.as_ptr(),
                ptr::null_mut(),
                &mut reg_type,
                &mut data as *mut u32 as *mut u8,
                &mut data_len,
            )
        };
        if status == 0 && reg_type == REG_DWORD {
            Some(data != 0)
        } else {
            None
        }
    }

    pub fn is_light_taskbar() -> bool {
        let subkey = to_wide(SUBKEY);
        let mut hkey: Hkey = 0;
        let open_status =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
        if open_status != 0 {
            return false;
        }
        let result = query_from_hkey(hkey).unwrap_or(false);
        unsafe {
            RegCloseKey(hkey);
        }
        result
    }

    pub fn watch_taskbar_theme<F>(initial_light: bool, mut on_change: F)
    where
        F: FnMut(bool) + Send + 'static,
    {
        let _ = std::thread::Builder::new()
            .name("aria01-tray-theme-watch".to_string())
            .spawn(move || {
                let raw = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) };
                if raw.is_null() {
                    return;
                }
                // SAFETY: CreateEventW returned a new, non-null auto-reset event.
                let event = unsafe { OwnedHandle::from_raw_handle(raw) };
                let subkey = to_wide(SUBKEY);
                let mut hkey: Hkey = 0;
                let open_status = unsafe {
                    RegOpenKeyExW(
                        HKEY_CURRENT_USER,
                        subkey.as_ptr(),
                        0,
                        KEY_READ | KEY_NOTIFY,
                        &mut hkey,
                    )
                };
                if open_status != 0 {
                    return;
                }
                let mut last = initial_light;
                loop {
                    // Arm before reading so changes during the read or callback stay signaled.
                    let status = unsafe {
                        RegNotifyChangeKeyValue(
                            hkey,
                            0,
                            REG_NOTIFY_CHANGE_LAST_SET,
                            event.as_raw_handle(),
                            1,
                        )
                    };
                    if status != 0 {
                        break;
                    }
                    if let Some(current) = query_from_hkey(hkey) {
                        if current != last {
                            last = current;
                            on_change(current);
                        }
                    }
                    if unsafe { WaitForSingleObject(event.as_raw_handle(), u32::MAX) } != 0 {
                        break;
                    }
                }
                unsafe {
                    RegCloseKey(hkey);
                }
            });
    }
}

#[cfg(not(target_os = "windows"))]
mod win_taskbar_theme {
    pub fn is_light_taskbar() -> bool {
        false
    }

    pub fn watch_taskbar_theme<F>(_initial_light: bool, _on_change: F)
    where
        F: FnMut(bool) + Send + 'static,
    {
    }
}

pub fn show_and_focus_main_window(app: &AppHandle) {
    ensure_main_window(app, true);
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

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Aria01")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            MENU_SHOW => show_and_focus_main_window(app),
            MENU_TOGGLE => dispatch_tray_media_action(app, "toggle"),
            MENU_PREV => dispatch_tray_media_action(app, "previous"),
            MENU_NEXT => dispatch_tray_media_action(app, "next"),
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

    let initial_light = win_taskbar_theme::is_light_taskbar();
    if let Some(icon) = load_adaptive_tray_icon(initial_light) {
        builder = builder.icon(icon);
    } else if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    } else if let Ok(icon) = Image::from_bytes(include_bytes!("../../icons/32x32.png")) {
        builder = builder.icon(icon);
    }

    builder.build(app)?;

    let app_handle = app.handle().clone();
    win_taskbar_theme::watch_taskbar_theme(initial_light, move |is_light| {
        if let (Some(tray), Some(icon)) = (
            app_handle.tray_by_id(TRAY_ID),
            load_adaptive_tray_icon(is_light),
        ) {
            let _ = tray.set_icon(Some(icon));
        }
    });

    Ok(())
}
