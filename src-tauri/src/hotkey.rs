//! Global-shortcut registration. The accelerator uses Tauri's format, e.g.
//! `CmdOrCtrl+Shift+A`.

use std::str::FromStr;
use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};
use tauri_plugin_log::log;

/// Register `accelerator` as the (single) global hotkey, replacing any prior
/// registration. Returns a human message on failure.
pub fn register(app: &AppHandle, accelerator: &str) -> Result<(), String> {
    let shortcut =
        Shortcut::from_str(accelerator).map_err(|e| format!("not a valid accelerator: {e}"))?;
    let gs = app.global_shortcut();
    if let Err(e) = gs.unregister_all() {
        // Not fatal on its own — the register below is what decides success —
        // but a stale registration lingering is worth a trace.
        log::warn!("unregistering previous hotkeys failed: {e}");
    }
    gs.register(shortcut).map_err(|e| e.to_string())
}
