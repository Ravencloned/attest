//! Non-Windows focus handling.
//!
//! On macOS, robust "restore focus to the exact previous app" requires the
//! Accessibility API; Phase 1 targets Windows first, so here we rely on the
//! popup hiding to return focus to the previously-active app, then type into it.
//! This module is the seam where the macOS Accessibility implementation lands.

use super::FocusHandle;

pub fn capture_focus() -> Option<FocusHandle> {
    None
}

pub fn restore_focus(_handle: &FocusHandle) -> bool {
    false
}
