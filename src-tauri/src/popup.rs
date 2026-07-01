//! Show/hide and cursor-positioning for the popup window.

use crate::platform;
use crate::state::AppState;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};

pub const POPUP_LABEL: &str = "popup";
pub const EVT_POPUP_SHOWN: &str = "attest://popup-shown";

/// Capture the currently-focused window, then position and show the popup at
/// the cursor. Called from the global-hotkey handler.
pub fn show_at_cursor(app: &AppHandle) {
    // Debounce OS key-repeat so holding the hotkey doesn't re-trigger.
    let prior = platform::capture_focus();
    if let Some(state) = app.try_state::<AppState>() {
        {
            let mut last = state.last_shown.lock().unwrap();
            if let Some(t) = *last {
                if t.elapsed() < std::time::Duration::from_millis(500) {
                    return;
                }
            }
            *last = Some(std::time::Instant::now());
        }
        // 1) Record what was focused BEFORE we steal focus — but only if the
        // popup isn't already up, otherwise we'd capture our own window as the
        // insertion target.
        let already_visible = app
            .get_webview_window(POPUP_LABEL)
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);
        if !already_visible {
            *state.original_focus.lock().unwrap() = prior;
        }
    }

    let Some(win) = app.get_webview_window(POPUP_LABEL) else {
        return;
    };

    // 2) Position near the cursor, clamped to the monitor.
    if let Some((cx, cy)) = platform::cursor_position() {
        if let Some(pos) = clamp_to_monitor(&win, cx, cy) {
            let _ = win.set_position(pos);
        }
    }

    // 3) Show + focus, and tell the frontend to reset for a fresh query.
    let _ = win.show();
    let _ = win.set_focus();
    let _ = win.emit_to(POPUP_LABEL, EVT_POPUP_SHOWN, ());
}

pub fn hide(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(POPUP_LABEL) {
        let _ = win.hide();
    }
}

/// Re-show and focus the popup WITHOUT emitting `popup-shown`, so the frontend
/// keeps whatever state it's in (used to surface an insertion error/notice that
/// would otherwise render into a hidden window).
pub fn reveal(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(POPUP_LABEL) {
        let _ = win.show();
        let _ = win.set_focus();
    }
}

/// Place the popup just below-right of the cursor, nudged back on-screen so it
/// is always fully visible. Works in physical pixels to avoid DPI mismatch.
fn clamp_to_monitor(
    win: &tauri::WebviewWindow,
    cursor_x: i32,
    cursor_y: i32,
) -> Option<PhysicalPosition<i32>> {
    let size = win.outer_size().ok()?;
    let (w, h) = (size.width as i32, size.height as i32);

    let monitor = win
        .monitor_from_point(cursor_x as f64, cursor_y as f64)
        .ok()
        .flatten()
        .or_else(|| win.current_monitor().ok().flatten())
        .or_else(|| win.primary_monitor().ok().flatten());

    let (min_x, min_y, max_x, max_y) = match monitor {
        Some(m) => {
            let mp = m.position();
            let ms = m.size();
            (
                mp.x,
                mp.y,
                mp.x + ms.width as i32,
                mp.y + ms.height as i32,
            )
        }
        // No monitor info: don't clamp, just offset.
        None => (i32::MIN / 2, i32::MIN / 2, i32::MAX / 2, i32::MAX / 2),
    };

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
