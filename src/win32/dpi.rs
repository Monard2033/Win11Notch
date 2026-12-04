use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{BOOL, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromPoint,
    MonitorFromWindow, DEVMODEW, ENUM_CURRENT_SETTINGS, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
    QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetCursorPos, GetDesktopWindow, GetForegroundWindow, GetShellWindow,
    GetSystemMetrics, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, IsZoomed, GWL_STYLE, MONITORINFOF_PRIMARY, SM_CXSCREEN, SM_CYSCREEN,
    WS_CAPTION, WS_THICKFRAME,
};

use super::from_wide_null;

/// Enable Per-Monitor DPI Awareness v2 for crisp scaling across multi-monitor setups.
pub fn init_dpi_awareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub work_left: i32,
    pub work_top: i32,
    pub work_right: i32,
    pub work_bottom: i32,
    pub is_primary: bool,
    pub dpi: u32,
}

impl MonitorRect {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(1)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(1)
    }

    pub fn work_width(&self) -> i32 {
        (self.work_right - self.work_left).max(1)
    }

    pub fn work_height(&self) -> i32 {
        (self.work_bottom - self.work_top).max(1)
    }

    pub fn scale(&self) -> f32 {
        (self.dpi as f32 / 96.0).max(1.0)
    }

    fn fallback() -> Self {
        let (w, h) = unsafe {
            let w = GetSystemMetrics(SM_CXSCREEN).max(1920);
            let h = GetSystemMetrics(SM_CYSCREEN).max(1080);
            (w, h)
        };
        Self {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
            work_left: 0,
            work_top: 0,
            work_right: w,
            work_bottom: h.saturating_sub(48),
            is_primary: true,
            dpi: 96,
        }
    }
}

fn monitor_rect_from_hmonitor(hmon: HMONITOR) -> Option<MonitorRect> {
    if hmon.0.is_null() {
        return None;
    }
    unsafe {
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return None;
        }
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        if dpi_x == 0 {
            dpi_x = 96;
        }
        Some(MonitorRect {
            left: mi.rcMonitor.left,
            top: mi.rcMonitor.top,
            right: mi.rcMonitor.right,
            bottom: mi.rcMonitor.bottom,
            work_left: mi.rcWork.left,
            work_top: mi.rcWork.top,
            work_right: mi.rcWork.right,
            work_bottom: mi.rcWork.bottom,
            is_primary: (mi.dwFlags & MONITORINFOF_PRIMARY) != 0,
            dpi: dpi_x,
        })
    }
}

/// Return the primary monitor's bounds, work area, and effective DPI.
pub fn primary_monitor() -> MonitorRect {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if let Some(m) = monitor_rect_from_hmonitor(hmon) {
            return m;
        }
    }
    all_monitors()
        .into_iter()
        .find(|m| m.is_primary)
        .unwrap_or_else(MonitorRect::fallback)
}

/// Query the live vertical refresh rate (Hz) for the monitor containing `(x, y)` (e.g. 60, 120, 240, 280).
pub fn monitor_refresh_hz_at(x: i32, y: i32) -> u32 {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        if !hmon.0.is_null() {
            let mut mi = MONITORINFOEXW::default();
            mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(hmon, &mut mi.monitorInfo).as_bool() {
                let mut dm = DEVMODEW {
                    dmSize: size_of::<DEVMODEW>() as u16,
                    ..Default::default()
                };
                if EnumDisplaySettingsW(
                    windows::core::PCWSTR(mi.szDevice.as_ptr()),
                    ENUM_CURRENT_SETTINGS,
                    &mut dm,
                )
                .as_bool()
                    && dm.dmDisplayFrequency >= 24
                {
                    return dm.dmDisplayFrequency.clamp(30, 500);
                }
            }
        }
        let mut dm = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut dm).as_bool()
            && dm.dmDisplayFrequency >= 24
        {
            return dm.dmDisplayFrequency.clamp(30, 500);
        }
    }
    60
}

/// Enumerate all connected display monitors.
pub fn all_monitors() -> Vec<MonitorRect> {
    unsafe extern "system" fn enum_proc(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let list = &mut *(lparam.0 as *mut Vec<MonitorRect>);
        if let Some(m) = monitor_rect_from_hmonitor(hmon) {
            list.push(m);
        }
        BOOL(1)
    }

    let mut monitors: Vec<MonitorRect> = Vec::with_capacity(4);
    unsafe {
        let ptr = &mut monitors as *mut Vec<MonitorRect>;
        let _ = EnumDisplayMonitors(HDC::default(), None, Some(enum_proc), LPARAM(ptr as isize));
    }
    if monitors.is_empty() {
        monitors.push(MonitorRect::fallback());
    }
    monitors
}

/// Return the monitor nearest to virtual-screen coordinates `(x, y)`.
pub fn monitor_from_point(x: i32, y: i32) -> MonitorRect {
    unsafe {
        let hmon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        monitor_rect_from_hmonitor(hmon).unwrap_or_else(primary_monitor)
    }
}

/// Return current mouse cursor coordinates in virtual-screen pixels.
pub fn cursor_pos() -> (i32, i32) {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

/// Detect whether the active foreground window (excluding desktop, shell, and our own process)
/// is currently `(is_fullscreen, is_maximized)`.
pub fn detect_foreground_state() -> (bool, bool) {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return (false, false);
        }
        if fg == GetDesktopWindow() || fg == GetShellWindow() {
            return (false, false);
        }
        if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return (false, false);
        }

        // Ignore NotchMonard's own floating overlays (Island, Taskbar, Start Menu),
        // while allowing a maximized Settings window (`IsZoomed`) to count as maximized.
        let mut fg_pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if fg_pid == GetCurrentProcessId() {
            return (false, IsZoomed(fg).as_bool());
        }

        // Exclude Windows shell desktop/taskbar classes.
        let mut class_buf = [0u16; 128];
        let class_len = GetClassNameW(fg, &mut class_buf);
        if class_len > 0 {
            let class_name = from_wide_null(&class_buf[..class_len as usize]);
            if matches!(
                class_name.as_str(),
                "Progman"
                    | "WorkerW"
                    | "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "NotifyIconOverflowWindow"
                    | "TaskListThumbnailWnd"
                    | "Windows.UI.Core.CoreWindow"
                    | "XamlExplorerHostIslandWindow"
                    | "MultitaskingViewFrame"
                    | "TaskSwitcherWnd"
                    | "ForegroundStaging"
                    | "SearchHost"
                    | "Windows.UI.Input.InputSite.WindowClass"
            ) {
                return (false, false);
            }
        }

        let is_maximized = IsZoomed(fg).as_bool();

        // Prefer DWM extended frame bounds for accurate visible window rect (no invisible drop shadow).
        let mut rect = RECT::default();
        let dwm_ok = DwmGetWindowAttribute(
            fg,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .is_ok();
        if !dwm_ok && GetWindowRect(fg, &mut rect).is_err() {
            return (false, is_maximized);
        }

        let hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let Some(mon) = monitor_rect_from_hmonitor(hmon) else {
            return (false, is_maximized);
        };

        let covers_monitor = rect.left <= mon.left + 2
            && rect.top <= mon.top + 2
            && rect.right >= mon.right - 2
            && rect.bottom >= mon.bottom - 2;

        let style = GetWindowLongW(fg, GWL_STYLE) as u32;
        let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
        let has_thickframe = (style & WS_THICKFRAME.0) == WS_THICKFRAME.0;

        // Check Windows Shell's official user notification state (only true for real D3D/busy fullscreen).
        let quns_fullscreen = SHQueryUserNotificationState()
            .map(|st| {
                st == QUNS_RUNNING_D3D_FULL_SCREEN
                    || st == QUNS_BUSY
                    || st == QUNS_PRESENTATION_MODE
            })
            .unwrap_or(false);

        // A maximized desktop window (`IsZoomed(fg)`) like Antigravity/Electron/Brave is NEVER
        // treated as exclusive fullscreen unless Shell explicitly reports D3D/presentation fullscreen.
        let is_fullscreen = covers_monitor
            && (quns_fullscreen || (!is_maximized && (!has_caption || !has_thickframe)));

        (is_fullscreen, is_maximized && !is_fullscreen)
    }
}
