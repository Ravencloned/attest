//! Windows-specific focus handling via Win32.

use super::FocusHandle;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE,
};

pub fn capture_focus() -> Option<FocusHandle> {
    // SAFETY: GetForegroundWindow is a simple read with no invariants.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        None
    } else {
        Some(FocusHandle(hwnd.0 as isize))
    }
}

pub fn restore_focus(handle: &FocusHandle) -> bool {
    let hwnd = HWND(handle.0 as *mut core::ffi::c_void);
    unsafe {
        // Un-minimize if needed, then bring to foreground.
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = BringWindowToTop(hwnd);
        let brought = SetForegroundWindow(hwnd).as_bool();
        let _ = SetFocus(hwnd);
        brought
    }
}
