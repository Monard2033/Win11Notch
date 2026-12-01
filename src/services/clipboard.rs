use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

use crate::services::should_quit;
use crate::state::{AppState, NoticeKind};

const CF_UNICODETEXT_U32: u32 = 13;
const CF_HDROP_U32: u32 = 15;
const MAX_CLIPBOARD_CHARS: usize = 65_536;

/// Sequence number recorded right after NotchMonard itself writes to the clipboard.
static LAST_SELF_SEQ: AtomicU32 = AtomicU32::new(0);

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Result<Self, String> {
        for _ in 0..4 {
            if unsafe { OpenClipboard(HWND::default()) }.is_ok() {
                return Ok(Self);
            }
            thread::sleep(Duration::from_millis(15));
        }
        Err("Failed to open Windows clipboard".to_string())
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Spawn the lightweight clipboard sequence-number watcher (350ms polling, 0% work when unchanged).
pub fn spawn(state: AppState) {
    let _ = thread::Builder::new()
        .name("nm-clipboard".into())
        .spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_loop(state);
            }));
        });
}

fn run_loop(state: AppState) {
    let mut last_seq = unsafe { GetClipboardSequenceNumber() };

    loop {
        if should_quit(&state) {
            break;
        }

        let seq = unsafe { GetClipboardSequenceNumber() };
        if seq != 0 && seq != last_seq {
            last_seq = seq;

            let enabled = state
                .lock()
                .map(|s| s.config.clipboard_history_enabled)
                .unwrap_or(false);

            if enabled {
                let is_self_write = LAST_SELF_SEQ.load(Ordering::Relaxed) == seq;
                if let Some((text, is_file_list)) = read_clipboard_content() {
                    if let Ok(mut s) = state.lock() {
                        s.add_clipboard_item(text.clone(), is_file_list);
                        if !is_self_write {
                            let preview: String = text
                                .trim()
                                .lines()
                                .next()
                                .unwrap_or("")
                                .chars()
                                .take(44)
                                .collect();
                            if !preview.is_empty() {
                                let title = if is_file_list {
                                    "Copied Files"
                                } else {
                                    "Copied"
                                };
                                s.push_notice(title, preview, None, NoticeKind::Clipboard);
                            }
                        }
                    }
                }
            }
        }

        thread::sleep(Duration::from_millis(350));
    }
}

/// Read current clipboard text (`CF_UNICODETEXT`) or copied file paths (`CF_HDROP`).
fn read_clipboard_content() -> Option<(String, bool)> {
    let _guard = ClipboardGuard::open().ok()?;

    // 1. Prefer Unicode text
    if let Ok(handle) = unsafe { GetClipboardData(CF_UNICODETEXT_U32) } {
        if !handle.0.is_null() {
            let hglobal = HGLOBAL(handle.0);
            let ptr = unsafe { GlobalLock(hglobal) } as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                unsafe {
                    while len < MAX_CLIPBOARD_CHARS && *ptr.add(len) != 0 {
                        len += 1;
                    }
                }
                let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
                let text = String::from_utf16_lossy(slice);
                unsafe {
                    let _ = GlobalUnlock(hglobal);
                }
                if !text.trim().is_empty() {
                    return Some((text, false));
                }
            }
        }
    }

    // 2. Fallback: copied file list (CF_HDROP)
    if let Ok(handle) = unsafe { GetClipboardData(CF_HDROP_U32) } {
        if !handle.0.is_null() {
            let hdrop = HDROP(handle.0);
            let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
            if count > 0 {
                let capped = count.min(24);
                let mut paths = Vec::with_capacity(capped as usize);
                for idx in 0..capped {
                    let chars = unsafe { DragQueryFileW(hdrop, idx, None) };
                    if chars == 0 || chars > 4096 {
                        continue;
                    }
                    let mut buf = vec![0u16; (chars + 1) as usize];
                    let written = unsafe { DragQueryFileW(hdrop, idx, Some(&mut buf)) };
                    if written > 0 {
                        let os = OsString::from_wide(&buf[..written as usize]);
                        paths.push(os.to_string_lossy().into_owned());
                    }
                }
                if !paths.is_empty() {
                    return Some((paths.join("\n"), true));
                }
            }
        }
    }

    None
}

/// Write UTF-8 text cleanly to the Windows clipboard as `CF_UNICODETEXT`.
pub fn set_clipboard_text(text: &str) -> Result<(), String> {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = utf16.len() * std::mem::size_of::<u16>();

    let _guard = ClipboardGuard::open()?;
    unsafe {
        EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;

        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len)
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let dst = GlobalLock(hmem) as *mut u16;
        if dst.is_null() {
            let _ = GlobalFree(hmem);
            return Err("GlobalLock failed".to_string());
        }

        std::ptr::copy_nonoverlapping(utf16.as_ptr(), dst, utf16.len());
        let _ = GlobalUnlock(hmem);

        if let Err(e) = SetClipboardData(CF_UNICODETEXT_U32, HANDLE(hmem.0)) {
            let _ = GlobalFree(hmem);
            return Err(format!("SetClipboardData failed: {e}"));
        }

        let new_seq = GetClipboardSequenceNumber();
        LAST_SELF_SEQ.store(new_seq, Ordering::Relaxed);
    }

    Ok(())
}
