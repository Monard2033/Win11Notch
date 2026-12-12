pub mod d2d;
pub mod dpi;
pub mod hotkeys;
pub mod jumplist;
pub mod taskbar_ctrl;
pub mod tray;

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{BOOL, HWND};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};

/// Convert a Rust `&str` into a null-terminated UTF-16 `Vec<u16>` suitable for Win32 `PCWSTR`.
pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Decode a null-terminated UTF-16 buffer into a Rust `String`.
pub fn from_wide_null(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Exclude or include a window from screen capture (OBS, screenshots, screen sharing)
/// using `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE / WDA_NONE)`.
pub fn set_capture_exclusion(hwnd: HWND, exclude: bool) {
    if hwnd.0.is_null() {
        return;
    }
    let affinity = if exclude {
        WDA_EXCLUDEFROMCAPTURE
    } else {
        WDA_NONE
    };
    unsafe {
        let _ = SetWindowDisplayAffinity(hwnd, affinity);
    }
}

/// Enable Windows 11/10 immersive dark titlebar frame via `DwmSetWindowAttribute`.
pub fn enable_dark_titlebar(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let enabled = BOOL(1);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &enabled as *const BOOL as *const c_void,
            size_of::<BOOL>() as u32,
        );
    }
}
