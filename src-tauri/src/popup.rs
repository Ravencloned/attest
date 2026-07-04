//! Show/hide and cursor-positioning for the popup window.

use crate::platform;
use crate::state::{lock_or_recover, AppState};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};
use tauri_plugin_log::log;

pub const POPUP_LABEL: &str = "popup";
pub const EVT_POPUP_SHOWN: &str = "attest://popup-shown";

/// Capture the currently-focused window, then position and show the popup at
/// the cursor. Called from the global-hotkey handler.
pub fn show_at_cursor(app: &AppHandle) {
    show_at_cursor_impl(app, true);
}

/// Show the popup from the tray menu. The foreground window at that moment is
/// the taskbar/shell — NOT something the user wants text typed into — so we
/// deliberately clear the insertion target; Accept then falls back to the
/// clipboard notice instead of typing into the taskbar.
pub fn show_from_tray(app: &AppHandle) {
    show_at_cursor_impl(app, false);
}

fn show_at_cursor_impl(app: &AppHandle, capture_target: bool) {
    // Capture BEFORE any window work so we never record our own popup.
    let prior = platform::capture_focus();

    let Some(win) = app.get_webview_window(POPUP_LABEL) else {
        return;
    };

    if let Some(state) = app.try_state::<AppState>() {
        // Debounce OS key-repeat so holding the hotkey doesn't re-trigger.
        {
            let mut last = lock_or_recover(&state.last_shown);
            if let Some(t) = *last {
                if t.elapsed() < std::time::Duration::from_millis(500) {
                    return;
                }
            }
            *last = Some(std::time::Instant::now());
        }

        if capture_target {
            // Record the insertion target. If the captured foreground window
            // is our own popup (it was already open and focused), keep the
            // previous target; in every other case `prior` is the real one —
            // including when the popup is open but the user has since clicked
            // into a different app.
            let prior_is_popup = matches!(
                (prior, popup_handle(&win)),
                (Some(p), Some(own)) if p == own
            );
            if !prior_is_popup {
                *lock_or_recover(&state.original_focus) = prior;
            }
        } else {
            *lock_or_recover(&state.original_focus) = None;
        }
    }

    // Position near the cursor, clamped so the popup stays fully on-screen
    // even after it grows to its maximum height.
    if let Some((cx, cy)) = platform::cursor_position() {
        if let Some(pos) = clamp_to_monitor(&win, cx, cy) {
            if let Err(e) = win.set_position(pos) {
                log::warn!("popup positioning failed: {e}");
            }
        }
    }

    // Show + focus, and tell the frontend to reset for a fresh query. These
    // are UI-visible: a popup that fails to appear or reset must leave a
    // trace in the log, not vanish.
    if let Err(e) = win.show() {
        log::error!("popup show failed: {e}");
    }
    if let Err(e) = win.set_focus() {
        log::warn!("popup focus failed: {e}");
    }
    if let Err(e) = win.emit_to(POPUP_LABEL, EVT_POPUP_SHOWN, ()) {
        log::warn!("popup-shown event failed: {e}");
    }
}

/// The popup's own OS window handle, for comparing against the captured
/// foreground window.
#[cfg(windows)]
fn popup_handle(win: &tauri::WebviewWindow) -> Option<platform::FocusHandle> {
    win.hwnd().ok().map(|h| platform::FocusHandle {
        raw: h.0 as isize,
        pid: std::process::id(),
    })
}

#[cfg(not(windows))]
fn popup_handle(_win: &tauri::WebviewWindow) -> Option<platform::FocusHandle> {
    None
}

pub fn hide(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(POPUP_LABEL) {
        if let Err(e) = win.hide() {
            log::warn!("popup hide failed: {e}");
        }
    }
}

/// Re-show and focus the popup WITHOUT emitting `popup-shown`, so the frontend
/// keeps whatever state it's in (used to surface an insertion error/notice that
/// would otherwise render into a hidden window).
pub fn reveal(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(POPUP_LABEL) {
        if let Err(e) = win.show() {
            // The error/notice the reveal was meant to surface is now
            // invisible — this is the worst silent-failure path, log loudly.
            log::error!("popup reveal failed (an error panel may be hidden): {e}");
        }
        if let Err(e) = win.set_focus() {
            log::warn!("popup reveal focus failed: {e}");
        }
    }
}

/// Slide the popup back inside its monitor's work area using its CURRENT size.
/// Called whenever the frontend autosize grows the window, so expansion can
/// never push the Accept button off-screen.
pub fn reclamp(win: &tauri::WebviewWindow) {
    let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) else {
        return;
    };
    let Some((min_x, min_y, max_x, max_y)) = monitor_bounds(win, pos.x, pos.y) else {
        return;
    };
    let (w, h) = (size.width as i32, size.height as i32);
    let x = pos.x.clamp(min_x, (max_x - w).max(min_x));
    let y = pos.y.clamp(min_y, (max_y - h).max(min_y));
    if x != pos.x || y != pos.y {
        if let Err(e) = win.set_position(PhysicalPosition::new(x, y)) {
            log::warn!("popup reclamp failed: {e}");
        }
    }
}

/// The work area (screen minus taskbar/dock) of the monitor containing the
/// given point, in physical pixels.
fn monitor_bounds(win: &tauri::WebviewWindow, x: i32, y: i32) -> Option<(i32, i32, i32, i32)> {
    let monitor = win
        .monitor_from_point(x as f64, y as f64)
        .ok()
        .flatten()
        .or_else(|| win.current_monitor().ok().flatten())
        .or_else(|| win.primary_monitor().ok().flatten())?;
    let wa = monitor.work_area();
    Some((
        wa.position.x,
        wa.position.y,
        wa.position.x + wa.size.width as i32,
        wa.position.y + wa.size.height as i32,
    ))
}

/// Place the popup just below-right of the cursor, nudged back on-screen so it
/// is always fully visible at its CURRENT size. As the popup grows (autosize),
/// [`reclamp`] runs on every resize and slides it back inside the work area, so
/// the proof panel and Accept button can never end up off-screen. Works in
/// physical pixels to avoid DPI mismatch.
fn clamp_to_monitor(
    win: &tauri::WebviewWindow,
    cursor_x: i32,
    cursor_y: i32,
) -> Option<PhysicalPosition<i32>> {
    let size = win.outer_size().ok()?;
    let (w, h) = (size.width as i32, size.height as i32);

    let (min_x, min_y, max_x, max_y) = monitor_bounds(win, cursor_x, cursor_y)
        // No monitor info: don't clamp, just offset.
        .unwrap_or((i32::MIN / 2, i32::MIN / 2, i32::MAX / 2, i32::MAX / 2));

    let mut x = cursor_x + 12;
    let mut y = cursor_y + 18;
    if x + w > max_x {
        x = (cursor_x - w - 12).max(min_x);
    }
    if y + h > max_y {
        y = (cursor_y - h - 12).max(min_y);
    }
    x = x.clamp(min_x, (max_x - w).max(min_x));
    y = y.clamp(min_y, (max_y - h).max(min_y));

    Some(PhysicalPosition::new(x, y))
}
