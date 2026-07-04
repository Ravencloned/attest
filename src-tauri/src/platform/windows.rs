//! Windows-specific focus handling and input-safety checks via Win32.

use super::FocusHandle;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::System::DataExchange::{CountClipboardFormats, GetClipboardSequenceNumber};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindow,
    SetForegroundWindow, ShowWindow, SW_RESTORE,
};

fn to_hwnd(handle: &FocusHandle) -> HWND {
    HWND(handle.raw as *mut core::ffi::c_void)
}

/// The process id currently owning `hwnd` (0 if it can't be resolved).
fn hwnd_pid(hwnd: HWND) -> u32 {
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

/// HWNDs are recycled: a destroyed window's handle can be handed to a brand
/// new window in a different process. The stored pid lets us detect that —
/// a mismatch means "the window we captured is gone", never "close enough".
fn same_owner(handle: &FocusHandle) -> bool {
    handle.pid != 0 && hwnd_pid(to_hwnd(handle)) == handle.pid
}

pub fn capture_focus() -> Option<FocusHandle> {
    // SAFETY: GetForegroundWindow is a simple read with no invariants.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        None
    } else {
        Some(FocusHandle {
            raw: hwnd.0 as isize,
            pid: hwnd_pid(hwnd),
        })
    }
}

pub fn restore_focus(handle: &FocusHandle) -> bool {
    let hwnd = to_hwnd(handle);
    unsafe {
        if !IsWindow(hwnd).as_bool() || !same_owner(handle) {
            return false; // target window no longer exists (or was recycled)
        }
        // Un-minimize if needed, then bring to foreground. (SetFocus is
        // deliberately absent: it is a documented no-op on another process's
        // windows; SetForegroundWindow already directs keyboard input.)
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = BringWindowToTop(hwnd);
        SetForegroundWindow(hwnd).as_bool()
    }
}

/// Is `handle` the current foreground window, still owned by the process it
/// belonged to at capture time? This is the gate right before we synthesize
/// keystrokes, so the recycled-HWND check here is the one that matters.
pub fn is_foreground(handle: &FocusHandle) -> bool {
    unsafe { GetForegroundWindow() == to_hwnd(handle) && same_owner(handle) }
}

/// Block (bounded at ~1s) until the user's physically-held chord keys are
/// released. Accept is Ctrl/Cmd+Enter, so at the instant we start typing the
/// user usually still holds Ctrl — and the target app would read our
/// synthetic keystrokes as Ctrl+<char> shortcuts. Enter matters too: held, it
/// autorepeats into the re-focused target. Waiting (rather than injecting
/// fake key-ups) avoids desyncing logical vs physical keyboard state.
pub fn wait_modifiers_released() {
    const KEYS: [i32; 6] = [
        VK_CONTROL.0 as i32,
        VK_SHIFT.0 as i32,
        VK_MENU.0 as i32,
        VK_LWIN.0 as i32,
        VK_RWIN.0 as i32,
        VK_RETURN.0 as i32,
    ];
    for _ in 0..100 {
        let any_down = KEYS
            .iter()
            .any(|&vk| unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0);
        if !any_down {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // Timed out — proceed best-effort.
}

/// Would synthetic input to the target be silently discarded by UIPI?
///
/// UIPI blocks SendInput from a lower-integrity process to a higher-integrity
/// (elevated) one, and neither SendInput nor GetLastError reports it — the
/// one insertion failure mode with zero detection. So we check up front: if
/// Attest itself is not elevated but the target process is (or we can't even
/// query it, which protected/elevated processes commonly cause), typing would
/// vanish into nothing.
pub fn target_blocks_input(handle: Option<&FocusHandle>) -> bool {
    unsafe {
        // If we are elevated ourselves, UIPI never blocks us.
        if process_is_elevated(GetCurrentProcess()).unwrap_or(false) {
            return false;
        }
        let hwnd = match handle {
            Some(h) => to_hwnd(h),
            None => GetForegroundWindow(),
        };
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return false; // can't resolve — let the normal path try
        }
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(proc_handle) => {
                let elevated = process_is_elevated(proc_handle).unwrap_or(true);
                let _ = CloseHandle(proc_handle);
                elevated
            }
            // Access denied usually means a protected/elevated process.
            Err(_) => true,
        }
    }
}

unsafe fn process_is_elevated(process: HANDLE) -> Option<bool> {
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::OpenProcessToken;

    let mut token = HANDLE::default();
    OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
    let mut elevation = TOKEN_ELEVATION::default();
    let mut len = 0u32;
    let res = GetTokenInformation(
        token,
        TokenElevation,
        Some(&mut elevation as *mut _ as *mut core::ffi::c_void),
        std::mem::size_of::<TOKEN_ELEVATION>() as u32,
        &mut len,
    );
    let _ = CloseHandle(token);
    res.ok()?;
    Some(elevation.TokenIsElevated != 0)
}

/// Is the clipboard verifiably empty (zero formats)? Anything else must be
/// treated as content we can't read rather than as empty.
pub fn clipboard_is_empty() -> bool {
    unsafe { CountClipboardFormats() == 0 }
}

/// Monotonic counter the OS bumps on every clipboard write. Lets the delayed
/// restore detect (and yield to) any newer clipboard content.
pub fn clipboard_sequence() -> Option<u32> {
    Some(unsafe { GetClipboardSequenceNumber() })
}
