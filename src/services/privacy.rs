//! Camera / microphone "in use" indicators (iOS-style privacy dots).
//!
//! Windows records capability use per app under
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\<capability>`:
//! packaged apps are direct subkeys, desktop apps live under `NonPackaged`
//! (exe path with `\` replaced by `#`). An app is *currently* using the device
//! when `LastUsedTimeStart != 0` and `LastUsedTimeStop == 0`.

use std::time::Duration;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    RRF_RT_REG_QWORD,
};

use crate::services::sleep_interruptible;
use crate::state::{AppState, PrivacyState};

const BASE: &str =
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open(path: &str) -> Option<HKEY> {
    let w = wide(path);
    let mut key = HKEY::default();
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(w.as_ptr()), 0, KEY_READ, &mut key) };
    (rc == ERROR_SUCCESS).then_some(key)
}

fn subkeys(key: HKEY) -> Vec<String> {
    let mut out = Vec::new();
    for i in 0..512u32 {
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(key, i, PWSTR(buf.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None)
        };
        if rc != ERROR_SUCCESS {
            break;
        }
        out.push(String::from_utf16_lossy(&buf[..len as usize]));
    }
    out
}

fn qword(key: HKEY, sub: &str, name: &str) -> u64 {
    let (ws, wn) = (wide(sub), wide(name));
    let mut v: u64 = 0;
    let mut sz = std::mem::size_of::<u64>() as u32;
    let rc = unsafe {
        RegGetValueW(
            key,
            PCWSTR(ws.as_ptr()),
            PCWSTR(wn.as_ptr()),
            RRF_RT_REG_QWORD,
            None,
            Some(&mut v as *mut u64 as *mut _),
            Some(&mut sz),
        )
    };
    if rc == ERROR_SUCCESS {
        v
    } else {
        0
    }
}

/// Short display name from a consent-store subkey name.
fn display_name(raw: &str, non_packaged: bool) -> String {
    if non_packaged {
        // "C:#Program Files#Zoom#bin#Zoom.exe" -> "Zoom"
        let last = raw.rsplit('#').next().unwrap_or(raw);
        last.trim_end_matches(".exe").trim_end_matches(".EXE").to_string()
    } else {
        // "Microsoft.WindowsCamera_8wekyb3d8bbwe" -> "WindowsCamera"
        let family = raw.split('_').next().unwrap_or(raw);
        family.rsplit('.').next().unwrap_or(family).to_string()
    }
}

/// Apps currently using `capability` ("webcam" / "microphone").
pub fn apps_in_use(capability: &str) -> Vec<String> {
    let mut out = Vec::new();
    let path = format!("{BASE}{capability}");
    let Some(root) = open(&path) else {
        return out;
    };
    for sub in subkeys(root) {
        if sub.eq_ignore_ascii_case("NonPackaged") {
            if let Some(np) = open(&format!("{path}\\NonPackaged")) {
                for app in subkeys(np) {
                    if qword(np, &app, "LastUsedTimeStart") != 0 && qword(np, &app, "LastUsedTimeStop") == 0 {
                        out.push(display_name(&app, true));
                    }
                }
                unsafe {
                    let _ = RegCloseKey(np);
                }
            }
        } else if qword(root, &sub, "LastUsedTimeStart") != 0 && qword(root, &sub, "LastUsedTimeStop") == 0 {
            out.push(display_name(&sub, false));
        }
    }
    unsafe {
        let _ = RegCloseKey(root);
    }
    out.sort();
    out.dedup();
    out
}

pub fn poll() -> PrivacyState {
    PrivacyState {
        camera_apps: apps_in_use("webcam"),
        mic_apps: apps_in_use("microphone"),
    }
}

/// Spawn the privacy indicator poller (`nm-privacy`, 2s interval).
pub fn spawn(state: AppState) {
    let _ = std::thread::Builder::new()
        .name("nm-privacy".into())
        .spawn(move || loop {
            let p = poll();
            if let Ok(mut s) = state.lock() {
                if s.privacy != p {
                    s.privacy = p;
                    s.dirty_island = true;
                }
            }
            if sleep_interruptible(&state, Duration::from_secs(2)) {
                break;
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_live_poll() {
        assert_eq!(display_name(r"C:#Program Files#Zoom#bin#Zoom.exe", true), "Zoom");
        assert_eq!(display_name("Microsoft.WindowsCamera_8wekyb3d8bbwe", false), "WindowsCamera");
        let p = poll();
        eprintln!("privacy now: cam={:?} mic={:?}", p.camera_apps, p.mic_apps);
    }
}
