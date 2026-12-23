use std::net::{SocketAddr, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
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
        s.push_notice(
            "Color Picked",
            format!("{hex} copied"),
            None,
            NoticeKind::Clipboard,
        );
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

/// Toggle native Windows screen recording (Xbox Game Bar `Win+Alt+R`).
pub fn trigger_screen_recorder() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
        VK_LMENU, VK_LWIN,
    };
    const VK_R: u16 = 0x52;
    let key = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    windows::Win32::UI::Input::KeyboardAndMouse::KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [
        key(VK_LWIN.0, false),
        key(VK_LMENU.0, false),
        key(VK_R, false),
        key(VK_R, true),
        key(VK_LMENU.0, true),
        key(VK_LWIN.0, true),
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Toggle Windows Mobile Hotspot in the background if supported, otherwise open its Settings page.
pub fn toggle_mobile_hotspot() {
    std::thread::spawn(|| {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let ps = r#"
try {
    $profile = [Windows.Networking.Connectivity.NetworkInformation,Windows.Networking.Connectivity,ContentType=WindowsRuntime]::GetInternetConnectionProfile()
    if (-not $profile) { exit 2 }
    $mgr = [Windows.Networking.NetworkOperators.NetworkOperatorTetheringManager,Windows.Networking.NetworkOperators,ContentType=WindowsRuntime]::CreateFromConnectionProfile($profile)
    if ($mgr.TetheringOperationalState -eq 'On') {
        $null = $mgr.StopTetheringAsync()
    } else {
        $null = $mgr.StartTetheringAsync()
    }
    exit 0
} catch {
    exit 1
}
"#;
        let ok = Command::new("powershell.exe")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", ps])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            unsafe {
                let _ = ShellExecuteW(
                    HWND::default(),
                    w!("open"),
                    w!("ms-settings:network-mobilehotspot"),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                );
            }
        }
    });
}

/// Archive a file or directory into a `.zip` file placed right beside it.
/// Returns the created zip path on success.
pub fn archive_path_to_zip(source_path: &str) -> Result<String, String> {
    let src = Path::new(source_path);
    if !src.exists() {
        return Err("Source file or folder does not exist".to_string());
    }
    let parent = src.parent().unwrap_or_else(|| Path::new("."));
    let stem = src
        .file_stem()
        .or_else(|| src.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".to_string());
    let mut dest = parent.join(format!("{stem}.zip"));
    let mut n = 1u32;
    while dest.exists() && n < 100 {
        dest = parent.join(format!("{stem}_{n}.zip"));
        n += 1;
    }
    let src_esc = source_path.replace('\'', "''");
    let dest_str = dest.to_string_lossy().into_owned();
    let dest_esc = dest_str.replace('\'', "''");
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let cmd = format!(
        "Compress-Archive -LiteralPath '{src_esc}' -DestinationPath '{dest_esc}' -CompressionLevel Optimal -Force"
    );
    let status = Command::new("powershell.exe")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &cmd])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("Failed to invoke archiver: {e}"))?;
    if status.success() {
        Ok(dest_str)
    } else {
        Err("Compress-Archive failed".to_string())
    }
}

/// Open a URL or `mailto:` URI using the default Windows handler.
pub fn open_shell_uri(uri: &str) {
    let w: Vec<u16> = uri.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(w.as_ptr()),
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

/// Session / power commands offered by the Start menu power row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerCommand {
    Sleep,
    Restart,
    ShutDown,
    SignOut,
}

/// Run a power command. Restart / shut down / sign out use `shutdown.exe`, which
/// gives apps the normal chance to save; sleep goes through `SetSuspendState`.
pub fn run_power_command(cmd: PowerCommand) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let args: &[&str] = match cmd {
        PowerCommand::Sleep => {
            unsafe {
                let _ = windows::Win32::System::Power::SetSuspendState(false, false, false);
            }
            return;
        }
        PowerCommand::Restart => &["/r", "/t", "0"],
        PowerCommand::ShutDown => &["/s", "/t", "0"],
        PowerCommand::SignOut => &["/l"],
    };
    let _ = Command::new("shutdown.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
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

const RUN_SUBKEY: windows::core::PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_VALUE_NAME: windows::core::PCWSTR = w!("Win11Notch");
const LEGACY_RUN_VALUE_NAME: windows::core::PCWSTR = w!("NotchMonard");
const STARTUP_TASK_NAME: &str = "Win11Notch";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Build Task Scheduler XML for immediate logon startup (`Delay=PT0S`, `Priority=5`),
/// bypassing Windows Explorer's ~10s `CurrentVersion\Run` startup throttle.
fn build_startup_task_xml(exe_path: &Path) -> String {
    let cmd = xml_escape(&format!("\"{}\"", exe_path.display()));
    let work_dir = exe_path
        .parent()
        .map(|p| xml_escape(&p.display().to_string()))
        .unwrap_or_default();
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.3" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <Delay>PT0S</Delay>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>false</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{cmd}</Command>
      <WorkingDirectory>{work_dir}</WorkingDirectory>
    </Exec>
  </Actions>
</Task>"#
    )
}

fn is_scheduled_task_current(exe_path: &Path) -> bool {
    let Ok(out) = Command::new("schtasks.exe")
        .args(["/Query", "/TN", STARTUP_TASK_NAME, "/XML"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let xml = String::from_utf8_lossy(&out.stdout);
    let exe_str = exe_path.display().to_string();
    xml.contains(&exe_str) && xml.contains("<Delay>PT0S</Delay>")
}

fn remove_run_registry_entries() {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_SUBKEY, 0, KEY_WRITE, &mut hkey).is_ok() {
            let _ = RegDeleteValueW(hkey, RUN_VALUE_NAME);
            let _ = RegDeleteValueW(hkey, LEGACY_RUN_VALUE_NAME);
            let _ = RegCloseKey(hkey);
        }
    }
}

fn write_run_registry_fallback(exe_path: &Path) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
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
    }
}

/// Enable or disable running Win11Notch immediately at Windows user logon.
///
/// Uses a Task Scheduler `LogonTrigger` (`Delay=PT0S`, `Priority=5`) so Win11Notch
/// launches as soon as the desktop session initializes instead of waiting ~10s for
/// Explorer's `CurrentVersion\Run` startup delay; falls back to `HKCU\...\Run` if needed.
pub fn set_run_at_startup(enabled: bool) -> Result<(), String> {
    if enabled {
        let exe_path = std::env::current_exe()
            .map_err(|e| format!("Failed to resolve current executable path: {e}"))?;

        if is_scheduled_task_current(&exe_path) {
            remove_run_registry_entries();
            return Ok(());
        }

        let xml = build_startup_task_xml(&exe_path);
        let xml_path = std::env::temp_dir().join("Win11Notch_startup_task.xml");
        let utf16_bytes: Vec<u8> = [0xFFu8, 0xFEu8]
            .into_iter()
            .chain(xml.encode_utf16().flat_map(|u| u.to_le_bytes()))
            .collect();

        if std::fs::write(&xml_path, utf16_bytes).is_ok() {
            let status = Command::new("schtasks.exe")
                .args([
                    "/Create",
                    "/TN",
                    STARTUP_TASK_NAME,
                    "/XML",
                    &xml_path.display().to_string(),
                    "/F",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            let _ = std::fs::remove_file(&xml_path);
            if status.is_ok_and(|s| s.success()) {
                // Remove delayed HKCU\...\Run entries so Windows doesn't launch a second copy 10s later.
                remove_run_registry_entries();
                return Ok(());
            }
        }

        write_run_registry_fallback(&exe_path)
    } else {
        let _ = Command::new("schtasks.exe")
            .args(["/Delete", "/TN", STARTUP_TASK_NAME, "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        remove_run_registry_entries();
        Ok(())
    }
}

/// Return `true` if either the instant `Win11Notch` Scheduled Task or `HKCU\...\Run\Win11Notch` is present.
pub fn is_run_at_startup_enabled() -> bool {
    if Command::new("schtasks.exe")
        .args(["/Query", "/TN", STARTUP_TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return true;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_task_xml_uses_zero_delay_logon_trigger_and_escapes_path() {
        let xml = build_startup_task_xml(Path::new(r"C:\Program Files\Win11Notch\Win11Notch.exe"));
        assert!(xml.contains("<Delay>PT0S</Delay>"));
        assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(xml.contains("<Priority>5</Priority>"));
        assert!(xml.contains(r"&quot;C:\Program Files\Win11Notch\Win11Notch.exe&quot;"));
    }
}
