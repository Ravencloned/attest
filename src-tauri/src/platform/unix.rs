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

/// No focus capture on this platform yet, so there is nothing to verify —
/// callers only reach this with a handle on Windows.
pub fn is_foreground(_handle: &FocusHandle) -> bool {
    true
}

/// Best-effort seam. Without an OS-level key-state API wired up here we just
/// give the user a beat to let go of the Ctrl/Cmd+Enter chord.
pub fn wait_modifiers_released() {
    std::thread::sleep(std::time::Duration::from_millis(120));
}

/// UIPI is a Windows concept; nothing equivalent to pre-check here.
pub fn target_blocks_input(_handle: Option<&FocusHandle>) -> bool {
    false
}

/// We can't verifiably distinguish "empty" from "holds formats arboard can't
/// read" off-Windows, so answer conservatively: the caller then treats the
/// clipboard as Unknown and never destructively clears it.
pub fn clipboard_is_empty() -> bool {
    false
}

/// No clipboard write-counter is available off-Windows, and pretending with a
/// constant would make the "did someone else write since?" guard always pass
/// dishonestly. `None` = unsupported: the caller restores unconditionally
/// (best-effort — it may stomp a clipboard write that raced the ~900ms delay).
pub fn clipboard_sequence() -> Option<u32> {
    None
}
