//! OS-level integration: capturing the previously-focused window, restoring
//! focus to it, reading the cursor position, and inserting text either by
//! synthesizing keystrokes (SendInput on Windows via `enigo`) or, as a
//! fallback, through the clipboard — always saving and restoring whatever the
//! user already had on the clipboard.

use crate::error::{AppError, AppResult};
use crate::model::InsertOutcome;
use enigo::{Direction, Enigo, Key, Keyboard, Mouse, Settings};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as sys;

#[cfg(not(windows))]
mod unix;
#[cfg(not(windows))]
use unix as sys;

/// Opaque handle to the window that was focused before our popup opened.
#[derive(Debug, Clone, Copy)]
pub struct FocusHandle(pub isize);

/// Snapshot the currently focused window. Call this the instant the hotkey
/// fires, BEFORE showing/focusing the popup.
pub fn capture_focus() -> Option<FocusHandle> {
    sys::capture_focus()
}

/// Bring the previously-focused window back to the foreground. Best-effort.
pub fn restore_focus(handle: &FocusHandle) -> bool {
    sys::restore_focus(handle)
}

/// Physical screen coordinates of the mouse cursor.
pub fn cursor_position() -> Option<(i32, i32)> {
    // enigo gives us this cross-platform without extra OS code.
    let enigo = Enigo::new(&Settings::default()).ok()?;
    enigo.location().ok()
}

/// The modifier used for paste on this platform.
#[cfg(target_os = "macos")]
const PASTE_MOD: Key = Key::Meta;
#[cfg(not(target_os = "macos"))]
const PASTE_MOD: Key = Key::Control;

/// Insert `text` into the (already re-focused) target field.
///
/// Strategy:
/// 1. Restore focus to the original window.
/// 2. Type the text directly via SendInput (primary).
/// 3. If typing fails, fall back to a clipboard paste — saving and restoring
///    the user's existing clipboard around it.
/// 4. If even that fails, leave the text on the clipboard and tell the user.
pub fn insert_text(handle: Option<&FocusHandle>, text: &str) -> AppResult<InsertOutcome> {
    if let Some(h) = handle {
        restore_focus(h);
        // Give the OS a moment to actually move focus before we send input.
        std::thread::sleep(std::time::Duration::from_millis(90));
    }

    // Primary: type directly.
    match type_text(text) {
        Ok(()) => Ok(InsertOutcome {
            method: "typed".into(),
            restored_clipboard: false,
            message: "Inserted into the active field.".into(),
        }),
        Err(type_err) => paste_fallback(text, &type_err),
    }
}

fn type_text(text: &str) -> AppResult<()> {
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| AppError::Insert(format!("input backend unavailable: {e}")))?;
    enigo
        .text(text)
        .map_err(|e| AppError::Insert(format!("keystroke injection failed: {e}")))
}

/// A snapshot of the user's clipboard so we can put it back exactly.
///
/// We deliberately distinguish "held non-text/unknown content" from "was
/// empty": we must NEVER destroy a user's image/files/HTML just because we
/// couldn't read it as text.
enum ClipSnapshot {
    Text(String),
    Image(arboard::ImageData<'static>),
    /// Held content we can't read/reproduce with arboard (files, HTML, RTF).
    /// We must not clear it — replacing it with our text is the unavoidable
    /// cost of a paste, but we won't pretend we restored it.
    Unknown,
    Empty,
}

fn snapshot_clipboard(clip: &mut arboard::Clipboard) -> ClipSnapshot {
    match clip.get_text() {
        Ok(t) => return ClipSnapshot::Text(t),
        Err(arboard::Error::ContentNotAvailable) => {}
        Err(_) => return ClipSnapshot::Unknown,
    }
    match clip.get_image() {
        Ok(img) => ClipSnapshot::Image(img),
        Err(arboard::Error::ContentNotAvailable) => ClipSnapshot::Empty,
        Err(_) => ClipSnapshot::Unknown,
    }
}

fn paste_fallback(text: &str, primary_err: &AppError) -> AppResult<InsertOutcome> {
    // Save existing clipboard so we can restore it no matter what.
    let mut clip = match arboard::Clipboard::new() {
        Ok(c) => c,
        Err(e) => {
            return Err(AppError::Insert(format!(
                "typing failed ({primary_err}) and the clipboard is unavailable: {e}"
            )));
        }
    };
    let saved = snapshot_clipboard(&mut clip);

    if let Err(e) = clip.set_text(text.to_string()) {
        // We haven't changed anything the user can see yet.
        return Err(AppError::Insert(format!(
            "couldn't place text on the clipboard: {e}"
        )));
    }

    // Try to paste with the OS shortcut.
    let paste_ok = send_paste().is_ok();

    if paste_ok {
        // Let the paste consume the clipboard before we restore it.
        std::thread::sleep(std::time::Duration::from_millis(140));
        let restored = restore_clipboard(&mut clip, saved);
        return Ok(InsertOutcome {
            method: "pasted".into(),
            restored_clipboard: restored,
            message: if restored {
                "Direct typing was blocked, so it was pasted for you.".into()
            } else {
                "Pasted for you. Note: your previous clipboard content couldn't be restored.".into()
            },
        });
    }

    // Couldn't paste either — leave the text on the clipboard for the user and
    // deliberately do NOT restore, so they can paste it themselves.
    Ok(InsertOutcome {
        method: "clipboard".into(),
        restored_clipboard: false,
        message:
            "Couldn't insert automatically — copied to your clipboard, press Ctrl/Cmd+V to paste."
                .into(),
    })
}

/// Put the user's original clipboard back. Returns whether we faithfully
/// restored it. Critically, this NEVER destroys content we couldn't read.
fn restore_clipboard(clip: &mut arboard::Clipboard, saved: ClipSnapshot) -> bool {
    match saved {
        ClipSnapshot::Text(prev) => clip.set_text(prev).is_ok(),
        ClipSnapshot::Image(img) => clip.set_image(img).is_ok(),
        // It was genuinely empty before: clearing our text is a faithful restore.
        ClipSnapshot::Empty => clip.clear().is_ok(),
        // Held unreadable content: do NOT clear (would be destructive) and do
        // NOT claim we restored it. Our text stays on the clipboard.
        ClipSnapshot::Unknown => false,
    }
}

fn send_paste() -> AppResult<()> {
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| AppError::Insert(format!("input backend unavailable: {e}")))?;
    enigo
        .key(PASTE_MOD, Direction::Press)
        .and_then(|_| enigo.key(Key::Unicode('v'), Direction::Click))
        .and_then(|_| enigo.key(PASTE_MOD, Direction::Release))
        .map_err(|e| AppError::Insert(format!("paste shortcut failed: {e}")))
}
