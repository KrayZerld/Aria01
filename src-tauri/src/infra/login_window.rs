use tauri::{
    AppHandle, Manager, Monitor, PhysicalPosition, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use crate::error::AppError;
use crate::infra::hibernate::cancel_idle_hibernate;
#[cfg(target_os = "windows")]
use crate::infra::hibernate::WEBVIEW2_LOGIN_BROWSER_ARGS;

pub const WEB_LOGIN_WINDOW_LABEL: &str = "netease-login";
pub const NETEASE_WEB_LOGIN_URL: &str = "https://music.163.com/";
const WEB_LOGIN_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const LOGIN_TARGET_WIDTH: f64 = 1220.0;
const LOGIN_TARGET_HEIGHT: f64 = 780.0;
const LOGIN_MIN_WIDTH: f64 = 960.0;
const LOGIN_MIN_HEIGHT: f64 = 640.0;
const LOGIN_WORK_AREA_RATIO: f64 = 0.92;
const LOGIN_DECOR_WIDTH_ALLOWANCE: f64 = 16.0;
const LOGIN_DECOR_HEIGHT_ALLOWANCE: f64 = 40.0;

#[derive(Clone, Copy)]
struct PhysicalWindowRect {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

fn compute_login_window_logical_size(
    work_area_w: u32,
    work_area_h: u32,
    scale_factor: f64,
) -> (f64, f64, f64, f64) {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let avail_w = (work_area_w as f64) / scale;
    let avail_h = (work_area_h as f64) / scale;

    let max_inner_w = (avail_w * LOGIN_WORK_AREA_RATIO - LOGIN_DECOR_WIDTH_ALLOWANCE).max(320.0);
    let max_inner_h = (avail_h * LOGIN_WORK_AREA_RATIO - LOGIN_DECOR_HEIGHT_ALLOWANCE).max(320.0);

    let width = LOGIN_TARGET_WIDTH.min(max_inner_w).round();
    let height = LOGIN_TARGET_HEIGHT.min(max_inner_h).round();
    let min_width = LOGIN_MIN_WIDTH.min(width).round();
    let min_height = LOGIN_MIN_HEIGHT.min(height).round();
    (width, height, min_width, min_height)
}

fn compute_centered_clamped_position(
    work_area: PhysicalWindowRect,
    anchor: Option<PhysicalWindowRect>,
    win_w: u32,
    win_h: u32,
) -> (i32, i32) {
    let target = match anchor {
        Some(a) if a.width > 0 && a.height > 0 => a,
        _ => work_area,
    };

    let desired_x = (target.x as i64) + (target.width as i64 - win_w as i64) / 2;
    let desired_y = (target.y as i64) + (target.height as i64 - win_h as i64) / 2;

    let wx = work_area.x as i64;
    let wy = work_area.y as i64;
    let max_x = wx + (work_area.width as i64 - win_w as i64).max(0);
    let max_y = wy + (work_area.height as i64 - win_h as i64).max(0);

    (
        desired_x.clamp(wx, max_x) as i32,
        desired_y.clamp(wy, max_y) as i32,
    )
}

fn is_window_center_in_any_work_area(
    monitors: &[Monitor],
    pos_x: i32,
    pos_y: i32,
    win_w: u32,
    win_h: u32,
) -> bool {
    if monitors.is_empty() {
        return true;
    }
    let center_x = (pos_x as i64) + (win_w as i64) / 2;
    let center_y = (pos_y as i64) + (win_h as i64) / 2;
    monitors.iter().any(|m| {
        let wa = m.work_area();
        let left = wa.position.x as i64;
        let top = wa.position.y as i64;
        let right = left + wa.size.width as i64;
        let bottom = top + wa.size.height as i64;
        center_x >= left && center_x <= right && center_y >= top && center_y <= bottom
    })
}

fn resolve_target_monitor_and_anchor(
    app: &AppHandle,
) -> (Option<Monitor>, Option<PhysicalWindowRect>) {
    if let Some(main_win) = app.get_webview_window("main") {
        let monitor = main_win
            .current_monitor()
            .ok()
            .flatten()
            .or_else(|| main_win.primary_monitor().ok().flatten());

        let visible = main_win.is_visible().unwrap_or(false);
        let minimized = main_win.is_minimized().unwrap_or(false);
        let anchor = if visible && !minimized {
            match (main_win.outer_position(), main_win.outer_size()) {
                (Ok(pos), Ok(size)) if size.width > 0 && size.height > 0 => {
                    Some(PhysicalWindowRect {
                        x: pos.x,
                        y: pos.y,
                        width: size.width,
                        height: size.height,
                    })
                }
                _ => None,
            }
        } else {
            None
        };
        return (monitor, anchor);
    }

    (app.primary_monitor().ok().flatten(), None)
}

fn center_login_window_on_anchor(
    win: &WebviewWindow,
    monitor: Option<&Monitor>,
    anchor: Option<PhysicalWindowRect>,
) {
    let Some(mon) = monitor else {
        let _ = win.center();
        return;
    };
    let wa = mon.work_area();
    if let Ok(outer) = win.outer_size() {
        let work_area = PhysicalWindowRect {
            x: wa.position.x,
            y: wa.position.y,
            width: wa.size.width,
            height: wa.size.height,
        };
        let (x, y) =
            compute_centered_clamped_position(work_area, anchor, outer.width, outer.height);
        let _ = win.set_position(PhysicalPosition::new(x, y));
    }
}

pub fn open_or_focus_web_login_window(app: &AppHandle) -> Result<(), AppError> {
    if let Some(existing) = app.get_webview_window(WEB_LOGIN_WINDOW_LABEL) {
        let _ = existing.unminimize();
        let _ = existing.show();

        if let (Ok(pos), Ok(size), Ok(monitors)) = (
            existing.outer_position(),
            existing.outer_size(),
            existing.available_monitors(),
        ) {
            if !is_window_center_in_any_work_area(&monitors, pos.x, pos.y, size.width, size.height)
            {
                let (monitor, anchor) = resolve_target_monitor_and_anchor(app);
                center_login_window_on_anchor(&existing, monitor.as_ref(), anchor);
            }
        }

        let _ = existing.set_focus();
        return Ok(());
    }

    let target_url =
        Url::parse(NETEASE_WEB_LOGIN_URL).map_err(|e| AppError::internal("解析登录页面地址", e))?;

    let (target_monitor, anchor) = resolve_target_monitor_and_anchor(app);
    let (width, height, min_width, min_height) = match target_monitor.as_ref() {
        Some(mon) => {
            let wa = mon.work_area();
            compute_login_window_logical_size(wa.size.width, wa.size.height, mon.scale_factor())
        }
        None => (
            LOGIN_TARGET_WIDTH,
            LOGIN_TARGET_HEIGHT,
            LOGIN_MIN_WIDTH,
            LOGIN_MIN_HEIGHT,
        ),
    };

    let builder = WebviewWindowBuilder::new(
        app,
        WEB_LOGIN_WINDOW_LABEL,
        WebviewUrl::External(target_url),
    )
    .title("登录网易云音乐 — Aria01")
    .inner_size(width, height)
    .min_inner_size(min_width, min_height)
    .visible(false)
    .decorations(true)
    .incognito(true)
    .user_agent(WEB_LOGIN_UA);

    #[cfg(target_os = "windows")]
    let builder = {
        let login_profile_dir = app
            .path()
            .app_cache_dir()
            .unwrap_or_else(|_| std::env::temp_dir().join("aria01"))
            .join("web-login-profile");
        builder
            .data_directory(login_profile_dir)
            .additional_browser_args(WEBVIEW2_LOGIN_BROWSER_ARGS)
    };

    let win = builder
        .build()
        .map_err(|e| AppError::internal("打开官方登录窗口", e))?;

    // Two-pass placement handles mixed-DPI multi-monitor transitions cleanly before reveal
    center_login_window_on_anchor(&win, target_monitor.as_ref(), anchor);
    center_login_window_on_anchor(&win, target_monitor.as_ref(), anchor);

    cancel_idle_hibernate(app);
    let _ = win.show();
    let _ = win.set_focus();

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_window_uses_full_target_size_on_large_display() {
        let (w, h, min_w, min_h) = compute_login_window_logical_size(2560, 1392, 1.5);
        assert_eq!((w, h), (1220.0, 780.0));
        assert_eq!((min_w, min_h), (960.0, 640.0));
    }

    #[test]
    fn login_window_scales_down_on_high_dpi_1080p_without_overflow() {
        let (w, h, min_w, min_h) = compute_login_window_logical_size(1920, 1020, 1.5);
        assert!((1100.0..=1220.0).contains(&w));
        assert!(h < 640.0);
        assert!(min_w <= w);
        assert!(min_h <= h);
    }

    #[test]
    fn centers_on_main_window_and_clamps_within_monitor_work_area() {
        let (x, y) = compute_centered_clamped_position(
            PhysicalWindowRect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1032,
            },
            Some(PhysicalWindowRect {
                x: 1200,
                y: 600,
                width: 1180,
                height: 760,
            }),
            1220,
            780,
        );
        assert_eq!(x, 700);
        assert_eq!(y, 252);

        let (sx, sy) = compute_centered_clamped_position(
            PhysicalWindowRect {
                x: -1920,
                y: 0,
                width: 1920,
                height: 1032,
            },
            Some(PhysicalWindowRect {
                x: -1550,
                y: 136,
                width: 1180,
                height: 760,
            }),
            1220,
            780,
        );
        assert_eq!(sx, -1570);
        assert_eq!(sy, 126);
    }
}
