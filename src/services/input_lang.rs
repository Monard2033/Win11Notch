//! Keyboard layout (input language) indicator for the taskbar.
//!
//! Windows keeps one active keyboard layout per thread, so the meaningful
//! value is the layout of the foreground window's thread (what the user is
//! typing into). Polled every 250 ms; switching posts
//! `WM_INPUTLANGCHANGEREQUEST` to that window, which is what the shell's own
//! input switcher does.

use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Globalization::{
    GetLocaleInfoEx, LCIDToLocaleName, LOCALE_SISO639LANGNAME2, LOCALE_SLOCALIZEDDISPLAYNAME,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, PostMessageW,
};

use crate::services::sleep_interruptible;
use crate::state::{AppState, InputLang};

const WM_INPUTLANGCHANGEREQUEST: u32 = 0x0050;

/// One installed keyboard layout.
#[derive(Debug, Clone)]
pub struct LayoutInfo {
    pub hkl: isize,
    /// Short code shown in the bar ("ENG", "RUS", "RON").
    pub code: String,
    /// Localized language name ("English (United States)").
    pub name: String,
}

fn locale_info(locale: &[u16], lctype: u32) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe {
        GetLocaleInfoEx(
            windows::core::PCWSTR(locale.as_ptr()),
            lctype,
            Some(&mut buf),
        )
    };
    if n <= 1 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..(n as usize - 1)])
}

/// `(code, name)` for a LANGID (low word of an HKL).
pub fn describe_langid(langid: u16) -> (String, String) {
    let mut name_buf = [0u16; 85];
    let n = unsafe { LCIDToLocaleName(langid as u32, Some(&mut name_buf), 0) };
    if n <= 1 {
        return (format!("{langid:04X}"), String::new());
    }
    let locale = &name_buf[..n as usize]; // includes the terminating NUL
    let code = locale_info(locale, LOCALE_SISO639LANGNAME2).to_uppercase();
    let name = locale_info(locale, LOCALE_SLOCALIZEDDISPLAYNAME);
    let code = if code.is_empty() {
        String::from_utf16_lossy(&locale[..2.min(locale.len())]).to_uppercase()
    } else {
        code
    };
    (code, name)
}

fn langid_of(hkl: HKL) -> u16 {
    (hkl.0 as usize & 0xFFFF) as u16
}

/// Layout of the window the user is typing into.
pub fn current() -> Option<(isize, InputLang)> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        let tid = GetWindowThreadProcessId(fg, None);
        let hkl = GetKeyboardLayout(tid);
        if hkl.0.is_null() {
            return None;
        }
        let (code, name) = describe_langid(langid_of(hkl));
        Some((hkl.0 as isize, InputLang { code, name }))
    }
}

/// All keyboard layouts installed for the user, in Windows' order.
pub fn installed_layouts() -> Vec<LayoutInfo> {
    unsafe {
        let count = GetKeyboardLayoutList(None);
        if count <= 0 {
            return Vec::new();
        }
        let mut list = vec![HKL::default(); count as usize];
        let got = GetKeyboardLayoutList(Some(&mut list));
        list.truncate(got.max(0) as usize);
        list.into_iter()
            .map(|hkl| {
                let (code, name) = describe_langid(langid_of(hkl));
                LayoutInfo {
                    hkl: hkl.0 as isize,
                    code,
                    name,
                }
            })
            .collect()
    }
}

/// Ask `target` (the window the user was typing into) to switch to `hkl`.
/// Windows only honours the request for the foreground window, so the caller
/// must give `target` the foreground first; the request goes to the control
/// with keyboard focus inside it (e.g. the text box of Notepad).
pub fn switch_to(target: isize, hkl: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{GetGUIThreadInfo, GUITHREADINFO};
    let hwnd = HWND(target as *mut core::ffi::c_void);
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let tid = GetWindowThreadProcessId(hwnd, None);
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let focus = if GetGUIThreadInfo(tid, &mut info).is_ok() && !info.hwndFocus.0.is_null() {
            info.hwndFocus
        } else {
            hwnd
        };
        let _ = PostMessageW(focus, WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(hkl));
    }
}

/// Poll the foreground keyboard layout (`nm-input-lang`, 250 ms).
pub fn spawn(state: AppState) {
    let _ = std::thread::Builder::new()
        .name("nm-input-lang".into())
        .spawn(move || {
            let mut last_hkl = 0isize;
            loop {
                if let Some((hkl, lang)) = current() {
                    if hkl != last_hkl {
                        last_hkl = hkl;
                        if let Ok(mut s) = state.lock() {
                            if s.input_lang != lang {
                                s.input_lang = lang;
                                s.dirty_taskbar = true;
                            }
                        }
                    }
                }
                if sleep_interruptible(&state, Duration::from_millis(250)) {
                    break;
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_known_languages_and_lists_layouts() {
        let (code, name) = describe_langid(0x0409);
        assert_eq!(code, "ENG");
        assert!(!name.is_empty());
        assert_eq!(describe_langid(0x0419).0, "RUS");
        let layouts = installed_layouts();
        eprintln!(
            "layouts: {:?}",
            layouts.iter().map(|l| format!("{} {}", l.code, l.name)).collect::<Vec<_>>()
        );
        assert!(!layouts.is_empty());
    }
}
