use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::UI::Shell::{
    SHEmptyRecycleBinW, ShellExecuteW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, SW_SHOWNORMAL,
    WM_SETTINGCHANGE,
};

use crate::services::clipboard;
use crate::state::{AppState, NoticeKind};

#[link(name = "user32")]
extern "system" {
    fn LockWorkStation() -> i32;
}

const CLR_INVALID: u32 = 0xFFFF_FFFF;

/// Prevent or allow display/system sleep for the calling thread via `SetThreadExecutionState`.
pub fn apply_keep_awake(enabled: bool) {
    let flags = if enabled {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    unsafe {
        let _ = SetThreadExecutionState(flags);
    }
}

/// Sample the screen pixel RGB directly underneath the current cursor position,
/// format it as `#RRGGBB`, and copy it to the Windows clipboard.
pub fn pick_color_under_cursor() -> Option<String> {
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return None;
        }
        let hdc = GetDC(HWND::default());
        if hdc.is_invalid() {
            return None;
        }
        let color = GetPixel(hdc, pt.x, pt.y);
        let _ = ReleaseDC(HWND::default(), hdc);

        if color.0 == CLR_INVALID {
            return None;
        }

        let r = (color.0 & 0xFF) as u8;
        let g = ((color.0 >> 8) & 0xFF) as u8;
        let b = ((color.0 >> 16) & 0xFF) as u8;
        let hex = format!("#{r:02X}{g:02X}{b:02X}");

        let _ = clipboard::set_clipboard_text(&hex);
        Some(hex)
    }
}

/// Pick color under cursor, store in shared state, add to clipboard history, and push a notice.
pub fn pick_color_and_notify(state: &AppState) -> Option<String> {
    let hex = pick_color_under_cursor()?;
    if let Ok(mut s) = state.lock() {
        s.color_picker_result = Some(hex.clone());
        s.add_clipboard_item(hex.clone(), false);
        s.push_notice("Color Picked", format!("{hex} copied"), None, NoticeKind::Clipboard);
        s.dirty_island = true;
    }
    Some(hex)
}

/// Launch the Windows 11 native Snipping Tool overlay (`ms-screenclip:`).
pub fn trigger_screenshot_snip() {
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            w!("open"),
            w!("ms-screenclip:"),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Lock the active Windows user session immediately.
pub fn lock_workstation() {
    unsafe {
        let _ = LockWorkStation();
    }
}

/// Silently empty the Windows Recycle Bin across all drives.
pub fn empty_recycle_bin() {
    unsafe {
        let _ = SHEmptyRecycleBinW(
            HWND::default(),
            PCWSTR::null(),
            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
        );
    }
}

/// Return `true` if Windows is currently using Light Mode for apps (`AppsUseLightTheme == 1`).
pub fn is_windows_light_theme() -> bool {
    let subkey = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let apps_val = w!("AppsUseLightTheme");
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_READ, &mut hkey).is_err() {
            return false;
        }
        let mut cur_light: u32 = 0;
        let mut data_len = std::mem::size_of::<u32>() as u32;
        let mut val_type = REG_VALUE_TYPE(0);
        let res = RegQueryValueExW(
            hkey,
            apps_val,
            None,
            Some(&mut val_type),
            Some((&mut cur_light as *mut u32) as *mut u8),
            Some(&mut data_len),
        );
        let _ = RegCloseKey(hkey);
        res.is_ok() && cur_light == 1
    }
}

/// Toggle Windows 11 Dark / Light mode in HKCU Personalize registry keys and broadcast
/// `WM_SETTINGCHANGE`. Returns `Ok(true)` if Dark Mode is now enabled, `Ok(false)` for Light Mode.
pub fn toggle_windows_dark_mode() -> Result<bool, String> {
    let subkey = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let apps_val = w!("AppsUseLightTheme");
    let sys_val = w!("SystemUsesLightTheme");

    unsafe {
        let mut hkey = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey,
            0,
            KEY_READ | KEY_WRITE,
            &mut hkey,
        );
        if status.is_err() {
            let create_status = RegCreateKeyW(HKEY_CURRENT_USER, subkey, &mut hkey);
            if create_status.is_err() {
                return Err(format!(
                    "Failed to open or create Personalize registry key: {create_status:?}"
                ));
            }
        }

        let mut cur_light: u32 = 0;
        let mut data_len = std::mem::size_of::<u32>() as u32;
        let mut val_type = REG_VALUE_TYPE(0);
        let q_res = RegQueryValueExW(
            hkey,
            apps_val,
            None,
            Some(&mut val_type),
            Some((&mut cur_light as *mut u32) as *mut u8),
            Some(&mut data_len),
        );
        if q_res.is_err() {
            cur_light = 0;
        }

        let new_light: u32 = if cur_light == 0 { 1 } else { 0 };
        let bytes = new_light.to_le_bytes();

        let r1 = RegSetValueExW(hkey, apps_val, 0, REG_DWORD, Some(&bytes));
        let r2 = RegSetValueExW(hkey, sys_val, 0, REG_DWORD, Some(&bytes));
        let _ = RegCloseKey(hkey);

        if r1.is_err() || r2.is_err() {
            return Err("Failed to write theme registry values".to_string());
        }

        // Notify Explorer and UWP/WinUI apps of theme change
        let param = HSTRING::from("ImmersiveColorSet");
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(param.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            500,
            None,
        );

        Ok(new_light == 0)
    }
}

/// Fast 250ms loopback TCP probe to check if OBS WebSocket is listening on `127.0.0.1:<port>`.
pub fn probe_obs_websocket(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(250)).is_ok()
}

const RUN_SUBKEY: windows::core::PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_VALUE_NAME: windows::core::PCWSTR = w!("Win11Notch");

/// Enable or disable running Win11Notch at Windows user logon via
/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Win11Notch`.
pub fn set_run_at_startup(enabled: bool) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        if enabled {
            let open_res = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                RUN_SUBKEY,
                0,
                KEY_READ | KEY_WRITE,
                &mut hkey,
            );
            if open_res.is_err() {
                let create_res = RegCreateKeyW(HKEY_CURRENT_USER, RUN_SUBKEY, &mut hkey);
                if create_res.is_err() {
                    return Err(format!(
                        "Failed to open or create Run registry key: {create_res:?}"
                    ));
                }
            }

            let exe_path = std::env::current_exe()
                .map_err(|e| format!("Failed to resolve current executable path: {e}"))?;
            let quoted = format!("\"{}\"", exe_path.display());
            let bytes: Vec<u8> = quoted
                .encode_utf16()
                .chain(std::iter::once(0))
                .flat_map(|u| u.to_le_bytes())
                .collect();

            let set_res = RegSetValueExW(hkey, RUN_VALUE_NAME, 0, REG_SZ, Some(&bytes));
            let _ = RegCloseKey(hkey);
            if set_res.is_err() {
                return Err(format!("Failed to write Run registry value: {set_res:?}"));
            }
            Ok(())
        } else {
            let open_res = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                RUN_SUBKEY,
                0,
                KEY_WRITE,
                &mut hkey,
            );
            if open_res.is_err() {
                return Ok(());
            }
            let del_res = RegDeleteValueW(hkey, RUN_VALUE_NAME);
            let _ = RegCloseKey(hkey);
            if del_res.is_err() && del_res != ERROR_FILE_NOT_FOUND {
                return Err(format!("Failed to delete Run registry value: {del_res:?}"));
            }
            Ok(())
        }
    }
}

/// Return `true` if `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Win11Notch` is present.
pub fn is_run_at_startup_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_READ, &mut hkey).is_err() {
            return false;
        }
        let mut val_type = REG_VALUE_TYPE(0);
        let mut data_len: u32 = 0;
        let res = RegQueryValueExW(
            hkey,
            RUN_VALUE_NAME,
            None,
            Some(&mut val_type),
            None,
            Some(&mut data_len),
        );
        let _ = RegCloseKey(hkey);
        res.is_ok() && data_len > 2
    }
}
