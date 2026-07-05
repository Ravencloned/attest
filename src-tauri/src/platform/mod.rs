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
///
/// `pid` is the owning process at capture time: native window handles are
/// recycled by the OS, so before typing we re-verify the handle still belongs
/// to the same process — never type into a stranger that inherited the HWND.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusHandle {
    /// Native window handle (HWND on Windows).
    pub raw: isize,
    /// Owning process id at capture time (0 = unknown).
    pub pid: u32,
}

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

/// Insert `text` into the target field.
///
/// Strategy:
/// 1. Wait for the user's physically-held keys (Ctrl/Enter from the
///    Ctrl+Enter accept) to be released, so the target app doesn't interpret
///    our synthetic keystrokes as shortcut chords.
/// 2. Restore focus to the original window and VERIFY it is foreground; if it
///    isn't (window closed, focus stolen), never type blindly — degrade to the
///    clipboard-notice outcome instead.
/// 3. Type the text directly via SendInput (primary).
/// 4. If typing fails, fall back to a clipboard paste — saving the user's
///    existing clipboard and restoring it after the target had time to paste.
/// 5. If even that fails, leave the text on the clipboard and tell the user.
pub fn insert_text(handle: Option<&FocusHandle>, text: &str) -> AppResult<InsertOutcome> {
    // Rust-side boundary check, independent of anything the frontend does:
    // typed text goes to whatever field is focused, and in a terminal a
    // newline EXECUTES. All current artifacts are single-line by design, so
    // any control character here is hostile or a bug — refuse it outright.
    validate_insertable(text)?;

    sys::wait_modifiers_released();

    match handle {
        Some(h) => {
            restore_focus(h);
            // Give the OS a moment to actually move focus before we verify.
            std::thread::sleep(std::time::Duration::from_millis(90));
            // Authoritative check: is the original window really foreground
            // now? SetForegroundWindow's return value alone is unreliable in
            // both directions, so we re-check rather than trust it.
            if !sys::is_foreground(h) {
                return clipboard_notice(
                    text,
                    "The window you were in is gone or can't take focus",
                );
            }
        }
        None => {
            if cfg!(windows) {
                // On Windows we always capture a target; having none means we
                // can't know where the text would land. Don't type blindly.
                return clipboard_notice(text, "Attest couldn't identify the original window");
            }
            // On macOS/Linux there is no focus capture (yet): hiding the popup
            // hands focus back to the previous app. Give the WM a moment.
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    }

    // UIPI silently discards synthetic input sent to a higher-integrity
    // (admin) process — SendInput still reports success, so we must check
    // up front instead of "detecting" a failure that never surfaces.
    if sys::target_blocks_input(handle) {
        return clipboard_notice(
            text,
            "The target app is running as administrator, so Attest can't type into it",
        );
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

/// Find the first character that must never appear in artifact content,
/// wherever that content is headed (typed keystrokes, clipboard Copy, or the
/// popup itself). This is THE rule set — `commands::generate` applies it at
/// construction time and [`validate_insertable`] re-applies it at the OS
/// boundary, so the two paths can never drift apart.
///
/// Rejected:
/// - every C0/C1 control character (`char::is_control`): `\n` submits/executes
///   in terminals and chat apps, `\t` moves focus, ESC starts sequences;
/// - the Unicode line separators U+2028/U+2029 (line breaks `is_control` misses);
/// - Trojan Source (CVE-2021-42574) bidi controls, which are category Cf and
///   so pass `is_control`: they visually reorder text, letting a
///   pasted artifact read innocent while containing something else;
/// - zero-width characters, which hide content invisibly.
///
/// Deliberately NOT rejected: everything else — accents, CJK, emoji and all
/// other printable Unicode are legitimate. This applies to artifact CONTENT
/// only; explanations are never routed through it.
pub(crate) fn unsafe_content_char(text: &str) -> Option<char> {
    text.chars().find(|&c| {
        c.is_control() // all C0 + DEL + C1 controls
            || matches!(
                c,
                // U+2028 LINE SEPARATOR, U+2029 PARAGRAPH SEPARATOR — line
                // breaks that is_control() (Cc only) does not catch.
                '\u{2028}' | '\u{2029}'
                // U+061C ARABIC LETTER MARK — implicit bidi control.
                | '\u{061C}'
                // U+200E LEFT-TO-RIGHT MARK, U+200F RIGHT-TO-LEFT MARK.
                | '\u{200E}' | '\u{200F}'
                // U+202A..U+202E LRE/RLE/PDF/LRO/RLO — bidi embeddings and
                // overrides, the core Trojan Source reordering primitives.
                | '\u{202A}'..='\u{202E}'
                // U+2066..U+2069 LRI/RLI/FSI/PDI — bidi isolates.
                | '\u{2066}'..='\u{2069}'
                // U+200B ZERO WIDTH SPACE, U+200C ZWNJ, U+200D ZWJ —
                // invisible; can hide or split tokens undetectably.
                | '\u{200B}'..='\u{200D}'
                // U+2060 WORD JOINER — invisible.
                | '\u{2060}'
                // U+FEFF ZERO WIDTH NO-BREAK SPACE / BOM — invisible.
                | '\u{FEFF}'
                // U+00AD SOFT HYPHEN — invisible in most renderers.
                | '\u{00AD}'
                // U+034F COMBINING GRAPHEME JOINER — invisible.
                | '\u{034F}'
                // U+115F/U+1160 Hangul choseong/jungseong fillers — invisible.
                | '\u{115F}' | '\u{1160}'
                // U+17B4/U+17B5 Khmer inherent vowels — invisible.
                | '\u{17B4}' | '\u{17B5}'
                // U+180B..U+180F Mongolian variation/vowel separators.
                | '\u{180B}'..='\u{180F}'
                // U+FFF9..U+FFFB interlinear annotation controls.
                | '\u{FFF9}'..='\u{FFFB}'
                // U+E0000..U+E007F tag characters (deprecated, invisible).
                | '\u{E0000}'..='\u{E007F}'
                // Variation selectors (VS1-16 and supplement) — can alter
                // rendering invisibly.
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{E0100}'..='\u{E01EF}'
            )
    })
}

/// Reject text that is unsafe to synthesize as keystrokes or hand to the
/// clipboard — see [`unsafe_content_char`] for the (shared) rule set. Attest
/// artifacts are single-line and visually honest; anything else is a
/// malfunction we surface, not something we type.
fn validate_insertable(text: &str) -> AppResult<()> {
    if let Some(c) = unsafe_content_char(text) {
        return Err(AppError::Insert(format!(
            "the text contains a control or invisible/directional character (U+{:04X}) that \
             could trigger actions in the target app (a newline in a terminal executes) or hide \
             what is really pasted. Attest artifacts are single-line; nothing was typed.",
            c as u32
        )));
    }
    Ok(())
}

/// Terminal fallback: put `text` on the clipboard (deliberately NOT restoring
/// the previous contents — the text has to live somewhere the user can reach)
/// and tell the user exactly what happened and what to do.
fn clipboard_notice(text: &str, why: &str) -> AppResult<InsertOutcome> {
    let mut clip = arboard::Clipboard::new()
        .map_err(|e| AppError::Insert(format!("{why}, and the clipboard is unavailable: {e}")))?;
    clip.set_text(text.to_string()).map_err(|e| {
        AppError::Insert(format!("{why}, and copying to the clipboard failed: {e}"))
    })?;
    Ok(InsertOutcome {
        method: "clipboard".into(),
        restored_clipboard: false,
        message: format!(
            "{why} — copied to your clipboard instead (replacing its previous contents). Press Ctrl/Cmd+V to paste."
        ),
    })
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
    Files(Vec<std::path::PathBuf>),
    /// Held content we can't read/reproduce with arboard (HTML-only, RTF,
    /// app-custom formats). We must not clear it — replacing it with our text
    /// is the unavoidable cost of a paste, but we won't pretend we restored it.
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
        Ok(img) => return ClipSnapshot::Image(img),
        Err(arboard::Error::ContentNotAvailable) => {}
        Err(_) => return ClipSnapshot::Unknown,
    }
    match clip.get().file_list() {
        Ok(files) => return ClipSnapshot::Files(files),
        Err(arboard::Error::ContentNotAvailable) => {}
        Err(_) => return ClipSnapshot::Unknown,
    }
    // "Not available as text/image/files" does NOT mean empty (HTML-only, RTF,
    // custom formats). Only call it empty when the OS verifiably agrees;
    // Unknown takes the safe, non-destructive path.
    if sys::clipboard_is_empty() {
        ClipSnapshot::Empty
    } else {
        ClipSnapshot::Unknown
    }
}

/// Whether a snapshot is something [`restore_clipboard`] can faithfully put back.
fn snapshot_restorable(saved: &ClipSnapshot) -> bool {
    !matches!(saved, ClipSnapshot::Unknown)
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
    // Baseline the OS clipboard sequence number IMMEDIATELY after our own
    // write — before send_paste, whose key round-trip leaves a window where a
    // foreign write would otherwise get folded into "our" baseline and then
    // be stomped by the restore. `None` = this platform can't report it.
    let seq_after_set = sys::clipboard_sequence();

    // Try to paste with the OS shortcut.
    let paste_ok = send_paste().is_ok();

    if paste_ok {
        // The synthetic Ctrl/Cmd+V only ENQUEUES key events; the target app
        // reads the clipboard whenever it gets around to processing the paste.
        // Restoring on a short synchronous timer can race that and make the
        // target paste the user's OLD clipboard. So: restore on a detached
        // thread after ~900ms, and only if nothing else wrote to the clipboard
        // in the meantime (checked via the OS clipboard sequence number).
        //
        // Known limitation: the thread is detached, so if the app quits within
        // that ~900ms the restore is lost and our text stays on the clipboard.
        // Tauri has no async teardown hook for plain threads; a quit inside
        // this sub-second window is rare and the failure mode is benign
        // (clipboard holds the just-inserted text, nothing is destroyed).
        let restorable = snapshot_restorable(&saved);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(900));
            match seq_after_set {
                // Someone (maybe the user) wrote since — don't stomp it.
                Some(expected) if sys::clipboard_sequence() != Some(expected) => return,
                Some(_) => {}
                // No sequence counter on this platform: restore
                // unconditionally (best-effort; may stomp a concurrent write).
                None => {}
            }
            if let Ok(mut clip) = arboard::Clipboard::new() {
                let _ = restore_clipboard(&mut clip, saved);
            }
        });
        return Ok(InsertOutcome {
            method: "pasted".into(),
            restored_clipboard: restorable,
            message: if restorable {
                "Direct typing was blocked, so it was pasted for you. Your previous clipboard is restored right after.".into()
            } else {
                "Pasted for you. Note: your previous clipboard held content Attest can't re-create, so it wasn't restored.".into()
            },
        });
    }

    // Couldn't paste either — leave the text on the clipboard for the user and
    // deliberately do NOT restore, so they can paste it themselves.
    Ok(InsertOutcome {
        method: "clipboard".into(),
        restored_clipboard: false,
        message:
            "Couldn't insert automatically — copied to your clipboard (replacing its previous contents). Press Ctrl/Cmd+V to paste."
                .into(),
    })
}

/// Put the user's original clipboard back. Returns whether we faithfully
/// restored it. Critically, this NEVER destroys content we couldn't read.
fn restore_clipboard(clip: &mut arboard::Clipboard, saved: ClipSnapshot) -> bool {
    match saved {
        ClipSnapshot::Text(prev) => clip.set_text(prev).is_ok(),
        ClipSnapshot::Image(img) => clip.set_image(img).is_ok(),
        ClipSnapshot::Files(files) => clip.set().file_list(&files).is_ok(),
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
    let pressed = enigo
        .key(PASTE_MOD, Direction::Press)
        .and_then(|_| enigo.key(Key::Unicode('v'), Direction::Click));
    // ALWAYS release the modifier, even if the 'v' failed — otherwise Ctrl/Cmd
    // is left logically stuck down system-wide.
    let released = enigo.key(PASTE_MOD, Direction::Release);
    pressed
        .and(released)
        .map_err(|e| AppError::Insert(format!("paste shortcut failed: {e}")))
}

#[cfg(test)]
mod tests {
    use super::{unsafe_content_char, validate_insertable};

    #[test]
    fn plain_single_line_text_is_insertable() {
        assert!(validate_insertable("0 18 * * 1-5").is_ok());
        assert!(validate_insertable("^\\d{4}-\\d{2}-\\d{2}$").is_ok());
        assert!(validate_insertable(".items[] | select(.ok) // \"café\"").is_ok());
        assert!(validate_insertable("").is_ok());
    }

    #[test]
    fn legitimate_unicode_is_never_rejected() {
        // The deny-list targets controls and invisibles ONLY — accents, CJK,
        // RTL letters and emoji are ordinary printable text and must pass.
        for text in [
            "café-crème_naïve",
            "日本語のクエリ",
            "SELECT '中文' FROM 표",
            "مرحبا-שלום", // RTL scripts themselves are fine; only bidi CONTROLS are not
            "status == \"🎉\"",
        ] {
            assert!(validate_insertable(text).is_ok(), "{text:?}");
            assert_eq!(unsafe_content_char(text), None, "{text:?}");
        }
    }

    #[test]
    fn control_characters_are_rejected() {
        // \n typed into a terminal executes; \r, \t, ESC and C1 codes are
        // just as hostile. Every one must be refused with a typed error.
        for text in [
            "rm -rf /\n",
            "line1\r\nline2",
            "tab\there",
            "\u{1b}[2Jcleared",
            "nul\u{0}byte",
            "c1\u{85}next-line",
            "u2028\u{2028}split",
            "u2029\u{2029}split",
        ] {
            let err = validate_insertable(text).unwrap_err();
            let v = serde_json::to_value(&err).unwrap();
            assert_eq!(v["code"], "insert", "{text:?}");
        }
    }

    #[test]
    fn trojan_source_bidi_controls_are_rejected() {
        // CVE-2021-42574: bidi controls are category Cf, so is_control()
        // misses them — a visually-innocent artifact could paste reordered.
        // One probe per rejected code point.
        for c in [
            '\u{061C}', // ARABIC LETTER MARK
            '\u{200E}', // LEFT-TO-RIGHT MARK
            '\u{200F}', // RIGHT-TO-LEFT MARK
            '\u{202A}', // LRE
            '\u{202B}', // RLE
            '\u{202C}', // PDF
            '\u{202D}', // LRO
            '\u{202E}', // RLO
            '\u{2066}', // LRI
            '\u{2067}', // RLI
            '\u{2068}', // FSI
            '\u{2069}', // PDI
        ] {
            let text = format!("user_{c}exe.txt");
            assert_eq!(unsafe_content_char(&text), Some(c), "U+{:04X}", c as u32);
            let err = validate_insertable(&text).unwrap_err();
            let v = serde_json::to_value(&err).unwrap();
            assert_eq!(v["code"], "insert", "U+{:04X}", c as u32);
        }
    }

    #[test]
    fn zero_width_characters_are_rejected() {
        // Invisible characters can hide content or split tokens undetectably.
        for c in [
            '\u{200B}', // ZERO WIDTH SPACE
            '\u{200C}', // ZERO WIDTH NON-JOINER
            '\u{200D}', // ZERO WIDTH JOINER
            '\u{2060}', // WORD JOINER
            '\u{FEFF}', // ZERO WIDTH NO-BREAK SPACE / BOM
        ] {
            let text = format!("in{c}visible");
            assert_eq!(unsafe_content_char(&text), Some(c), "U+{:04X}", c as u32);
            let err = validate_insertable(&text).unwrap_err();
            let v = serde_json::to_value(&err).unwrap();
            assert_eq!(v["code"], "insert", "U+{:04X}", c as u32);
        }
    }
}
