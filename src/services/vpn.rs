use std::mem::size_of;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::ptr;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::services::sleep_interruptible;
use crate::state::{AppState, NoticeKind, VpnEntry};

const ERROR_SUCCESS: u32 = 0;
const ERROR_BUFFER_TOO_SMALL: u32 = 603;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Exact Windows SDK (`um/ras.h` with `#include <pshpack4.h>`) layout for `RASENTRYNAMEW`.
/// Total size on x64 Windows: 1048 bytes.
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
struct RASENTRYNAMEW {
    dw_size: u32,
    sz_entry_name: [u16; 257],
    dw_flags: u32,
    sz_phonebook_path: [u16; 261],
}

impl Default for RASENTRYNAMEW {
    fn default() -> Self {
        Self {
            dw_size: size_of::<Self>() as u32,
            sz_entry_name: [0; 257],
            dw_flags: 0,
            sz_phonebook_path: [0; 261],
        }
    }
}

/// Exact Windows SDK (`um/ras.h` with `#include <pshpack4.h>`) layout for `RASCONNW`.
/// Total size on x64 Windows: 1388 bytes.
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
struct RASCONNW {
    dw_size: u32,
    hrasconn: usize,
    sz_entry_name: [u16; 257],
    sz_device_type: [u16; 17],
    sz_device_name: [u16; 129],
    sz_phonebook: [u16; 260],
    dw_sub_entry: u32,
    guid_entry: [u8; 16],
    dw_flags: u32,
    luid: [u8; 8],
    guid_correlation_id: [u8; 16],
}

impl Default for RASCONNW {
    fn default() -> Self {
        Self {
            dw_size: size_of::<Self>() as u32,
            hrasconn: 0,
            sz_entry_name: [0; 257],
            sz_device_type: [0; 17],
            sz_device_name: [0; 129],
            sz_phonebook: [0; 260],
            dw_sub_entry: 0,
            guid_entry: [0; 16],
            dw_flags: 0,
            luid: [0; 8],
            guid_correlation_id: [0; 16],
        }
    }
}

#[link(name = "rasapi32")]
extern "system" {
    fn RasEnumEntriesW(
        reserved: *const u16,
        lpsz_phonebook: *const u16,
        lprasentryname: *mut RASENTRYNAMEW,
        lpcb: *mut u32,
        lpc_entries: *mut u32,
    ) -> u32;

    fn RasEnumConnectionsW(
        lprasconn: *mut RASCONNW,
        lpcb: *mut u32,
        lpc_connections: *mut u32,
    ) -> u32;

    fn RasHangUpW(hrasconn: usize) -> u32;
}

fn utf16_z_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

fn enumerate_ras_entries() -> Result<Vec<String>, u32> {
    let elem_size = size_of::<RASENTRYNAMEW>();
    let mut buf = vec![RASENTRYNAMEW::default(); 16];
    let mut cb = (buf.len() * elem_size) as u32;
    let mut count: u32 = 0;

    let mut rc = unsafe {
        RasEnumEntriesW(
            ptr::null(),
            ptr::null(),
            buf.as_mut_ptr(),
            &mut cb,
            &mut count,
        )
    };

    if rc == ERROR_BUFFER_TOO_SMALL && cb > 0 {
        let needed = (cb as usize).div_ceil(elem_size).max(1);
        buf = vec![RASENTRYNAMEW::default(); needed];
        cb = (buf.len() * elem_size) as u32;
        count = 0;
        rc = unsafe {
            RasEnumEntriesW(
                ptr::null(),
                ptr::null(),
                buf.as_mut_ptr(),
                &mut cb,
                &mut count,
            )
        };
    }

    if rc != ERROR_SUCCESS {
        return Err(rc);
    }

    let n = (count as usize).min(buf.len());
    let mut names = Vec::with_capacity(n);
    for entry in &buf[..n] {
        // Copy fixed array by value to avoid creating unaligned references into packed struct
        let raw_name = entry.sz_entry_name;
        let name = utf16_z_to_string(&raw_name);
        if !name.is_empty() && !names.iter().any(|existing: &String| existing.eq_ignore_ascii_case(&name)) {
            names.push(name);
        }
    }
    Ok(names)
}

fn enumerate_active_connections() -> Result<Vec<(String, usize)>, u32> {
    let elem_size = size_of::<RASCONNW>();
    let mut buf = vec![RASCONNW::default(); 16];
    let mut cb = (buf.len() * elem_size) as u32;
    let mut count: u32 = 0;

    let mut rc = unsafe { RasEnumConnectionsW(buf.as_mut_ptr(), &mut cb, &mut count) };

    if rc == ERROR_BUFFER_TOO_SMALL && cb > 0 {
        let needed = (cb as usize).div_ceil(elem_size).max(1);
        buf = vec![RASCONNW::default(); needed];
        cb = (buf.len() * elem_size) as u32;
        count = 0;
        rc = unsafe { RasEnumConnectionsW(buf.as_mut_ptr(), &mut cb, &mut count) };
    }

    if rc != ERROR_SUCCESS {
        return Err(rc);
    }

    let n = (count as usize).min(buf.len());
    let mut conns = Vec::with_capacity(n);
    for conn in &buf[..n] {
        let raw_name = conn.sz_entry_name;
        let handle = conn.hrasconn;
        let name = utf16_z_to_string(&raw_name);
        if !name.is_empty() {
            conns.push((name, handle));
        }
    }
    Ok(conns)
}

/// Enumerate all configured Windows RAS/VPN profiles and their live connection status.
pub fn enumerate_vpns() -> Vec<VpnEntry> {
    let mut names = enumerate_ras_entries().unwrap_or_default();
    let active = enumerate_active_connections().unwrap_or_default();

    for (conn_name, _) in &active {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(conn_name)) {
            names.push(conn_name.clone());
        }
    }

    names.sort_by_key(|a| a.to_ascii_lowercase());

    names
        .into_iter()
        .map(|name| {
            let connected = active.iter().any(|(c, _)| c.eq_ignore_ascii_case(&name));
            VpnEntry {
                name,
                connected,
                busy: false,
            }
        })
        .collect()
}

/// Merge freshly polled VPN entries with current state, preserving `busy` flags
/// for any in-flight connect/disconnect operations.
pub fn merge_vpn_entries(current: &[VpnEntry], polled: Vec<VpnEntry>) -> Vec<VpnEntry> {
    polled
        .into_iter()
        .map(|mut entry| {
            if let Some(prev) = current
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(&entry.name))
            {
                entry.busy = prev.busy;
            }
            entry
        })
        .collect()
}

/// Open the native Windows 11 VPN Settings page (`ms-settings:network-vpn`).
pub fn open_vpn_settings() {
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            w!("open"),
            w!("ms-settings:network-vpn"),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Connect or disconnect the named Windows VPN profile asynchronously on a short-lived worker thread.
pub fn toggle_vpn_async(state: AppState, name: String) {
    let was_connected = {
        let Ok(mut s) = state.lock() else {
            return;
        };
        let Some(entry) = s
            .vpn_entries
            .iter_mut()
            .find(|e| e.name.eq_ignore_ascii_case(&name))
        else {
            return;
        };
        if entry.busy {
            return;
        }
        entry.busy = true;
        let connected = entry.connected;
        s.dirty_island = true;
        connected
    };

    let _ = std::thread::Builder::new()
        .name("nm-vpn-op".into())
        .spawn(move || {
            let mut opened_interactive = false;
            let mut err_msg: Option<String> = None;

            if was_connected {
                let mut hung_up = false;
                if let Ok(active) = enumerate_active_connections() {
                    for (conn_name, handle) in active {
                        if conn_name.eq_ignore_ascii_case(&name) && handle != 0 {
                            let rc = unsafe { RasHangUpW(handle) };
                            if rc == ERROR_SUCCESS {
                                hung_up = true;
                            }
                        }
                    }
                }

                if hung_up {
                    // RAS hangup completes asynchronously; wait briefly for handle teardown.
                    let deadline = Instant::now() + Duration::from_millis(1200);
                    while Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(120));
                        let still_up = enumerate_active_connections()
                            .unwrap_or_default()
                            .iter()
                            .any(|(c, _)| c.eq_ignore_ascii_case(&name));
                        if !still_up {
                            break;
                        }
                    }
                }

                let still_connected = enumerate_active_connections()
                    .unwrap_or_default()
                    .iter()
                    .any(|(c, _)| c.eq_ignore_ascii_case(&name));
                if still_connected {
                    match Command::new("rasdial.exe")
                        .args([name.as_str(), "/DISCONNECT"])
                        .creation_flags(CREATE_NO_WINDOW)
                        .output()
                    {
                        Ok(out) if !out.status.success() => {
                            let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
                            let fallback = String::from_utf8_lossy(&out.stdout).trim().to_string();
                            let detail = if !msg.is_empty() { msg } else { fallback };
                            if !detail.is_empty() {
                                err_msg = Some(detail);
                            }
                        }
                        Err(e) => {
                            err_msg = Some(format!("Failed to disconnect: {e}"));
                        }
                        _ => {}
                    }
                }
            } else {
                match Command::new("rasdial.exe")
                    .args([name.as_str()])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output()
                {
                    Ok(out) if out.status.success() => {}
                    Ok(_) | Err(_) => {
                        // Credentials, MFA/2FA, or interactive prompt needed: hand off to native rasphone.exe
                        if Command::new("rasphone.exe")
                            .args(["-d", name.as_str()])
                            .spawn()
                            .is_ok()
                        {
                            opened_interactive = true;
                        } else {
                            err_msg = Some(format!("Could not connect to {name}"));
                        }
                    }
                }
            }

            let fresh = enumerate_vpns();
            let now_connected = fresh
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(&name))
                .is_some_and(|e| e.connected);

            if let Ok(mut s) = state.lock() {
                let mut merged = merge_vpn_entries(&s.vpn_entries, fresh);
                for entry in &mut merged {
                    if entry.name.eq_ignore_ascii_case(&name) {
                        entry.busy = false;
                    }
                }
                s.vpn_entries = merged;

                if opened_interactive {
                    s.push_notice(
                        "VPN Sign-In",
                        format!("Opened Windows prompt for {name}"),
                        None,
                        NoticeKind::Info,
                    );
                } else if let Some(err) = err_msg {
                    s.push_notice("VPN Error", err, None, NoticeKind::Warning);
                } else if now_connected && !was_connected {
                    s.push_notice(
                        "VPN Connected",
                        name.clone(),
                        None,
                        NoticeKind::Success,
                    );
                } else if !now_connected && was_connected {
                    s.push_notice(
                        "VPN Disconnected",
                        name.clone(),
                        None,
                        NoticeKind::Info,
                    );
                } else if was_connected {
                    s.push_notice(
                        "VPN",
                        format!("Still connected: {name}"),
                        None,
                        NoticeKind::Warning,
                    );
                } else {
                    s.push_notice(
                        "VPN",
                        format!("Could not connect: {name}"),
                        None,
                        NoticeKind::Warning,
                    );
                }
                s.dirty_island = true;
            }
        });
}

/// Spawn the lightweight background VPN state poller (`nm-vpn`, 2.5s interval).
pub fn spawn(state: AppState) {
    let _ = std::thread::Builder::new()
        .name("nm-vpn".into())
        .spawn(move || {
            loop {
                let polled = enumerate_vpns();
                if let Ok(mut s) = state.lock() {
                    let merged = merge_vpn_entries(&s.vpn_entries, polled);
                    if merged != s.vpn_entries {
                        s.vpn_entries = merged;
                        s.dirty_island = true;
                    }
                }
                if sleep_interruptible(&state, Duration::from_millis(2500)) {
                    break;
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ras_struct_sizes_match_windows_x64_sdk() {
        assert_eq!(size_of::<RASENTRYNAMEW>(), 1048);
        assert_eq!(size_of::<RASCONNW>(), 1388);
    }

    #[test]
    fn live_ras_enum_apis_succeed() {
        let entries_res = enumerate_ras_entries();
        assert!(
            entries_res.is_ok(),
            "RasEnumEntriesW failed with code {:?}",
            entries_res.err()
        );
        let conns_res = enumerate_active_connections();
        assert!(
            conns_res.is_ok(),
            "RasEnumConnectionsW failed with code {:?}",
            conns_res.err()
        );
    }

    #[test]
    fn merge_vpn_entries_preserves_busy_flag() {
        let current = vec![
            VpnEntry {
                name: "Work VPN".to_string(),
                connected: false,
                busy: true,
            },
            VpnEntry {
                name: "Home".to_string(),
                connected: true,
                busy: false,
            },
        ];
        let polled = vec![
            VpnEntry {
                name: "Home".to_string(),
                connected: false,
                busy: false,
            },
            VpnEntry {
                name: "Work VPN".to_string(),
                connected: true,
                busy: false,
            },
            VpnEntry {
                name: "New Profile".to_string(),
                connected: false,
                busy: false,
            },
        ];
        let merged = merge_vpn_entries(&current, polled);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].name, "Home");
        assert!(!merged[0].connected);
        assert!(!merged[0].busy);
        assert_eq!(merged[1].name, "Work VPN");
        assert!(merged[1].connected);
        assert!(merged[1].busy);
        assert_eq!(merged[2].name, "New Profile");
        assert!(!merged[2].busy);
    }
}
