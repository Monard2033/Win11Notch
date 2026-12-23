//! Camera / microphone "in use" indicators (iOS-style privacy dots).
//!
//! Windows records capability use per app under
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\<capability>`:
//! packaged apps are direct subkeys, desktop apps live under `NonPackaged`
//! (exe path with `\` replaced by `#`). An app is *currently* using the device
//! when `LastUsedTimeStart != 0` and `LastUsedTimeStop == 0`.
//!
//! That store is not reliably updated on every build (it can stop recording
//! for months), so live microphone capture is also read from WASAPI: any
//! *active* session on a capture endpoint, with its process.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use windows::core::Interface;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::{
    eCapture, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
    IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    RRF_RT_REG_QWORD,
};

use crate::services::{sleep_interruptible, ComGuard};
use crate::state::{AppState, CallInfo, PrivacyState};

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
            RegEnumKeyExW(
                key,
                i,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
                None,
                PWSTR::null(),
                None,
                None,
            )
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
        last.trim_end_matches(".exe")
            .trim_end_matches(".EXE")
            .to_string()
    } else {
        // "Microsoft.WindowsCamera_8wekyb3d8bbwe" -> "WindowsCamera"
        let family = raw.split('_').next().unwrap_or(raw);
        family.rsplit('.').next().unwrap_or(family).to_string()
    }
}

/// One app currently using a capability.
struct InUse {
    name: String,
    /// Desktop app executable path (empty for packaged apps).
    exe_path: String,
    /// FILETIME (100ns since 1601) when the use started.
    started: u64,
    /// Capturing process (0 when only the registry reported the use).
    pid: u32,
}

fn in_use(capability: &str) -> Vec<InUse> {
    let mut out = Vec::new();
    let path = format!("{BASE}{capability}");
    let Some(root) = open(&path) else {
        return out;
    };
    for sub in subkeys(root) {
        if sub.eq_ignore_ascii_case("NonPackaged") {
            if let Some(np) = open(&format!("{path}\\NonPackaged")) {
                for app in subkeys(np) {
                    let started = qword(np, &app, "LastUsedTimeStart");
                    if started != 0 && qword(np, &app, "LastUsedTimeStop") == 0 {
                        out.push(InUse {
                            name: display_name(&app, true),
                            exe_path: app.replace('#', "\\"),
                            started,
                            pid: 0,
                        });
                    }
                }
                unsafe {
                    let _ = RegCloseKey(np);
                }
            }
        } else {
            let started = qword(root, &sub, "LastUsedTimeStart");
            if started != 0 && qword(root, &sub, "LastUsedTimeStop") == 0 {
                out.push(InUse {
                    name: display_name(&sub, false),
                    exe_path: String::new(),
                    started,
                    pid: 0,
                });
            }
        }
    }
    unsafe {
        let _ = RegCloseKey(root);
    }
    out
}

fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        (ok && len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Unix ms to FILETIME (100ns ticks since 1601).
fn unix_ms_to_filetime(ms: i64) -> u64 {
    ((ms + 11_644_473_600_000).max(0) as u64) * 10_000
}

/// `%APPDATA%\NotchMonard\capture_seen.json`: when each capturing process
/// (`path|pid`) was first seen, so a call keeps its real start time across a
/// restart of NotchMonard.
fn seen_store_path() -> std::path::PathBuf {
    crate::config::AppConfig::config_dir().join("capture_seen.json")
}

/// When each capturing process (`path|pid`) was first seen.
fn first_seen() -> &'static Mutex<HashMap<String, u64>> {
    static SEEN: std::sync::OnceLock<Mutex<HashMap<String, u64>>> = std::sync::OnceLock::new();
    SEEN.get_or_init(|| {
        let map = if cfg!(test) {
            HashMap::new()
        } else {
            std::fs::read_to_string(seen_store_path())
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default()
        };
        Mutex::new(map)
    })
}

fn save_seen(map: &HashMap<String, u64>) {
    if cfg!(test) {
        return;
    }
    let dir = crate::config::AppConfig::config_dir();
    if std::fs::create_dir_all(&dir).is_ok() {
        if let Ok(json) = serde_json::to_string(map) {
            let _ = std::fs::write(seen_store_path(), json);
        }
    }
}

/// Processes with an active session on any microphone (needs COM on this thread).
fn active_capture_sessions() -> Vec<InUse> {
    let mut paths: Vec<(String, u32)> = Vec::new();
    unsafe {
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return Vec::new();
        };
        let Ok(devices) = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else {
            return Vec::new();
        };
        for d in 0..devices.GetCount().unwrap_or(0) {
            let Ok(dev) = devices.Item(d) else { continue };
            let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                continue;
            };
            let Ok(sessions) = mgr.GetSessionEnumerator() else {
                continue;
            };
            for i in 0..sessions.GetCount().unwrap_or(0) {
                let Ok(ctrl) = sessions.GetSession(i) else {
                    continue;
                };
                if ctrl.GetState().ok() != Some(AudioSessionStateActive) {
                    continue;
                }
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let pid = ctrl2.GetProcessId().unwrap_or(0);
                if pid == 0 || pid == std::process::id() {
                    continue;
                }
                if let Some(path) = process_path(pid) {
                    if !paths.iter().any(|(p, _)| p.eq_ignore_ascii_case(&path)) {
                        paths.push((path, pid));
                    }
                }
            }
        }
    }
    let now = unix_ms_to_filetime(chrono::Local::now().timestamp_millis());
    let Ok(mut seen) = first_seen().lock() else {
        return Vec::new();
    };
    let key = |path: &str, pid: u32| format!("{}|{pid}", path.to_ascii_lowercase());
    let before = seen.len();
    seen.retain(|k, _| paths.iter().any(|(p, pid)| key(p, *pid) == *k));
    let mut changed = seen.len() != before;
    let list = paths
        .into_iter()
        .map(|(path, pid)| {
            let k = key(&path, pid);
            if !seen.contains_key(&k) {
                seen.insert(k.clone(), now);
                changed = true;
            }
            let started = seen[&k];
            let name = std::path::Path::new(&path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            InUse {
                name,
                exe_path: path,
                started,
                pid,
            }
        })
        .collect();
    if changed {
        save_seen(&seen);
    }
    list
}

/// Registry entries plus live WASAPI capture sessions, one per app.
fn mic_in_use() -> Vec<InUse> {
    let mut list = in_use("microphone");
    for live in active_capture_sessions() {
        if !list.iter().any(|u| u.name.eq_ignore_ascii_case(&live.name)) {
            list.push(live);
        }
    }
    list
}

fn names(list: &[InUse]) -> Vec<String> {
    let mut out: Vec<String> = list.iter().map(|u| u.name.clone()).collect();
    out.sort();
    out.dedup();
    out
}

/// Apps currently using `capability` ("webcam" / "microphone").
pub fn apps_in_use(capability: &str) -> Vec<String> {
    names(&in_use(capability))
}

/// Display name of a known call app, from its exe / package name.
fn call_app_name(raw: &str) -> Option<&'static str> {
    const APPS: &[(&str, &str)] = &[
        ("telegram", "Telegram"),
        ("viber", "Viber"),
        ("teams", "Teams"),
        ("skype", "Skype"),
        ("whatsapp", "WhatsApp"),
        ("discord", "Discord"),
        ("zoom", "Zoom"),
        ("signal", "Signal"),
        ("slack", "Slack"),
        ("webex", "Webex"),
        ("ciscocollabhost", "Webex"),
        ("messenger", "Messenger"),
    ];
    let lower = raw.to_ascii_lowercase();
    APPS.iter()
        .find(|(key, _)| lower.contains(key))
        .map(|(_, name)| *name)
}

/// FILETIME (100ns ticks since 1601) to Unix milliseconds.
fn filetime_to_unix_ms(ft: u64) -> i64 {
    (ft / 10_000) as i64 - 11_644_473_600_000
}

/// The most recently started call app holding the microphone, if any.
fn detect_call(mic: &[InUse], cam: &[InUse]) -> Option<CallInfo> {
    let u = mic
        .iter()
        .filter(|u| call_app_name(&u.name).is_some())
        .max_by_key(|u| u.started)?;
    let app = call_app_name(&u.name)?;
    let (window, peer) = call_window(u.pid, app);
    Some(CallInfo {
        app: app.to_string(),
        exe_path: u.exe_path.clone(),
        pid: u.pid,
        window,
        peer,
        started_unix_ms: filetime_to_unix_ms(u.started),
        video: cam.iter().any(|c| call_app_name(&c.name) == Some(app)),
    })
}

/// The call's own window and the peer's name from its title. Call apps
/// (Telegram, Viber...) open the call in a second, smaller top-level window
/// titled with the contact; with a single window, that window is used.
fn call_window(pid: u32, app: &str) -> (isize, String) {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible, GWL_EXSTYLE, WS_EX_TOOLWINDOW,
    };
    struct Ctx {
        pid: u32,
        found: Vec<(isize, i64, bool, String)>,
    }
    unsafe extern "system" fn proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        let mut wpid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut wpid));
        if wpid != ctx.pid || !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        if (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0) != 0 {
            return BOOL(1);
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut core::ffi::c_void,
            4,
        );
        if cloaked != 0 {
            return BOOL(1);
        }
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(hwnd, &mut buf);
        if n <= 0 {
            return BOOL(1);
        }
        let title = String::from_utf16_lossy(&buf[..n as usize]);
        let iconic = IsIconic(hwnd).as_bool();
        let mut r = RECT::default();
        let _ = GetWindowRect(hwnd, &mut r);
        let area = ((r.right - r.left) as i64) * ((r.bottom - r.top) as i64);
        if !iconic && area < 200 * 150 {
            return BOOL(1);
        }
        ctx.found.push((hwnd.0 as isize, area, iconic, title));
        BOOL(1)
    }
    if pid == 0 {
        return (0, String::new());
    }
    let mut ctx = Ctx { pid, found: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(proc), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    match ctx.found.len() {
        0 => (0, String::new()),
        1 => (ctx.found[0].0, String::new()),
        _ => {
            // Smallest restored window = the call window (the main one is larger).
            let pick = ctx
                .found
                .iter()
                .filter(|w| !w.2)
                .min_by_key(|w| w.1)
                .or_else(|| ctx.found.first())
                .cloned()
                .unwrap_or_default();
            let title = pick.3.trim().trim_start_matches('\u{200e}').trim().to_string();
            let peer = if title.to_ascii_lowercase().contains(&app.to_ascii_lowercase()) {
                String::new()
            } else {
                title
            };
            (pick.0, peer)
        }
    }
}

pub fn poll() -> PrivacyState {
    let cam = in_use("webcam");
    let mic = mic_in_use();
    PrivacyState {
        call: detect_call(&mic, &cam),
        camera_apps: names(&cam),
        mic_apps: names(&mic),
    }
}

/// Spawn the privacy indicator poller (`nm-privacy`, 2s interval; 1s during a
/// call so the notch's call timer ticks).
pub fn spawn(state: AppState) {
    let _ = std::thread::Builder::new()
        .name("nm-privacy".into())
        .spawn(move || {
            let _com = ComGuard::init_mta();
            loop {
                let p = poll();
                let in_call = p.call.is_some();
                if let Ok(mut s) = state.lock() {
                    if s.privacy != p || in_call {
                        s.privacy = p;
                        s.dirty_island = true;
                    }
                }
                let wait = if in_call {
                    Duration::from_secs(1)
                } else {
                    Duration::from_secs(2)
                };
                if sleep_interruptible(&state, wait) {
                    break;
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_live_poll() {
        assert_eq!(
            display_name(r"C:#Program Files#Zoom#bin#Zoom.exe", true),
            "Zoom"
        );
        assert_eq!(
            display_name("Microsoft.WindowsCamera_8wekyb3d8bbwe", false),
            "WindowsCamera"
        );
        assert_eq!(call_app_name("Telegram"), Some("Telegram"));
        assert_eq!(call_app_name("MSTeams"), Some("Teams"));
        assert_eq!(call_app_name("WhatsAppDesktop"), Some("WhatsApp"));
        assert_eq!(call_app_name("obs64"), None);
        // 2024-01-01T00:00:00Z
        assert_eq!(
            filetime_to_unix_ms(133_485_408_000_000_000),
            1_704_067_200_000
        );
        let _com = ComGuard::init_mta();
        assert_eq!(
            unix_ms_to_filetime(1_704_067_200_000),
            133_485_408_000_000_000
        );
        let p = poll();
        eprintln!("privacy now: cam={:?} mic={:?} call={:?}", p.camera_apps, p.mic_apps, p.call);
    }
}
