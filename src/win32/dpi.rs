use std::ffi::c_void;
use std::mem::size_of;

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromPoint,
    MonitorFromWindow, DEVMODEW, ENUM_CURRENT_SETTINGS, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
    QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetAncestor, GetClassNameW, GetCursorPos, GetDesktopWindow,
    GetForegroundWindow, GetShellWindow, GetSystemMetrics, GetTopWindow, GetWindow, GetWindowLongW,
    GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, GA_ROOTOWNER,
    GWL_EXSTYLE, GWL_STYLE, GW_HWNDNEXT, GW_OWNER, MONITORINFOF_PRIMARY, SM_CXSCREEN, SM_CYSCREEN,
    WS_CAPTION, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_MAXIMIZEBOX,
    WS_MINIMIZEBOX, WS_POPUP, WS_THICKFRAME,
};

use super::from_wide_null;
use crate::state::MonitorWindowState;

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

/// Return the first non-primary monitor, if the user has more than one display.
pub fn secondary_monitor() -> Option<MonitorRect> {
    all_monitors().into_iter().find(|m| !m.is_primary)
}

/// Return the monitor that currently contains `hwnd` (falls back to primary).
pub fn monitor_from_window(hwnd: HWND) -> MonitorRect {
    if hwnd.0.is_null() {
        return primary_monitor();
    }
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        monitor_rect_from_hmonitor(hmon).unwrap_or_else(primary_monitor)
    }
}

/// Live work area of the display that hosts `mon` (includes AppBar reservations
/// on secondary monitors, unlike `SPI_GETWORKAREA` which is primary-only).
pub fn monitor_work_area(mon: &MonitorRect) -> Option<RECT> {
    unsafe {
        let hmon = MonitorFromPoint(
            POINT {
                x: mon.left + 1,
                y: mon.top + 1,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        if hmon.0.is_null() {
            return None;
        }
        let mut mi = MONITORINFO::default();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            Some(mi.rcWork)
        } else {
            None
        }
    }
}

/// Window rectangle of the native Windows taskbar that lives on `mon`, if any.
/// Used to keep docked work-area reservations in sync with the hidden native
/// taskbar strip Windows already accounts for on secondary displays.
pub fn native_tray_rect(mon: &MonitorRect) -> Option<RECT> {
    unsafe {
        let mut candidates: Vec<HWND> = Vec::with_capacity(4);
        if let Ok(primary) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            if !primary.0.is_null() {
                candidates.push(primary);
            }
        }
        let mut prev = HWND::default();
        loop {
            match FindWindowExW(
                HWND::default(),
                prev,
                w!("Shell_SecondaryTrayWnd"),
                PCWSTR::null(),
            ) {
                Ok(sec) if !sec.0.is_null() => {
                    candidates.push(sec);
                    prev = sec;
                }
                _ => break,
            }
        }
        for hwnd in candidates {
            let mut rc = RECT::default();
            if GetWindowRect(hwnd, &mut rc).is_ok() {
                let tray_mon = monitor_from_window(hwnd);
                if tray_mon.left == mon.left && tray_mon.top == mon.top {
                    return Some(rc);
                }
            }
        }
        None
    }
}

/// Stable key identifying a display by its virtual-screen origin.
#[inline]
pub fn monitor_key(mon: &MonitorRect) -> i64 {
    ((mon.left as i64) << 32) ^ ((mon.top as i64) & 0xFFFF_FFFF)
}

/// Which display a floating UI window (Island / Taskbar) should live on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonitorTarget {
    Primary,
    Secondary,
    /// Exactly one instance that follows the display under the mouse cursor.
    FollowCursor,
    /// Explicit index into the live `EnumDisplayMonitors` list.
    Index(u8),
}

impl MonitorTarget {
    /// Resolve the live monitor rectangle for this target, with safe fallbacks.
    pub fn resolve(self) -> MonitorRect {
        match self {
            MonitorTarget::Primary => primary_monitor(),
            MonitorTarget::Secondary => secondary_monitor().unwrap_or_else(primary_monitor),
            MonitorTarget::FollowCursor => {
                let (cx, cy) = cursor_pos();
                monitor_from_point(cx, cy)
            }
            MonitorTarget::Index(idx) => monitor_by_index(idx).unwrap_or_else(primary_monitor),
        }
    }

    /// Resolve without falling back to the primary display. `None` means the
    /// display assigned to this index is currently gone (driver reset,
    /// disconnect), and the instance should keep its last known position
    /// instead of piling up on the primary display.
    pub fn resolve_existing(self) -> Option<MonitorRect> {
        match self {
            MonitorTarget::Index(idx) => monitor_by_index(idx),
            other => Some(other.resolve()),
        }
    }
}

/// Live `EnumDisplayMonitors` entry by index.
pub fn monitor_by_index(idx: u8) -> Option<MonitorRect> {
    all_monitors().get(idx as usize).copied()
}

/// Return current mouse cursor coordinates in virtual-screen pixels.
pub fn cursor_pos() -> (i32, i32) {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    (pt.x, pt.y)
}

/// Cheap fingerprint of the foreground window (handle + rect). The foreground
/// monitor uses it to skip the expensive full z-order fullscreen analysis while
/// the focused window has not moved or changed.
pub fn foreground_signature() -> (isize, i32, i32, i32, i32) {
    unsafe {
        let fg = GetForegroundWindow();
        let mut rc = RECT::default();
        if fg.0.is_null() || GetWindowRect(fg, &mut rc).is_err() {
            return (fg.0 as isize, 0, 0, 0, 0);
        }
        (fg.0 as isize, rc.left, rc.top, rc.right, rc.bottom)
    }
}

#[derive(Debug, Clone, Copy)]
struct WindowEval {
    hwnd: HWND,
    pid: u32,
    hmon: HMONITOR,
    mon_key: i64,
    rect: RECT,
    style: u32,
    ex_style: u32,
    covers_monitor: bool,
    is_fullscreen: bool,
    is_maximized: bool,
}

#[inline]
fn is_desktop_class(class_name: &str) -> bool {
    matches!(class_name, "Progman" | "WorkerW")
}

#[inline]
fn is_shell_ignored_class(class_name: &str) -> bool {
    matches!(
        class_name,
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
    )
}

#[inline]
fn is_known_menu_or_popup_class(class_name: &str) -> bool {
    if matches!(
        class_name,
        "#32768" | "ComboLBox" | "DropDown" | "tooltips_class32" | "SysShadow" | "IME" | "MSCTFIME UI"
    ) {
        return true;
    }
    let lower = class_name.to_ascii_lowercase();
    lower.contains("popup")
        || lower.contains("tooltip")
        || lower.contains("menu")
        || lower.contains("dropdown")
        || lower.contains("flyout")
}

/// Classify a non-covering, non-maximized foreground window:
/// returns `(is_transient_popup_or_dialog, allow_cross_process_zorder_fallback)`.
#[inline]
fn classify_foreground_window(
    class_name: &str,
    style: u32,
    ex_style: u32,
    covers_monitor: bool,
    is_maximized: bool,
) -> (bool, bool) {
    if covers_monitor || is_maximized {
        return (false, false);
    }
    let known_menu_cls = is_known_menu_or_popup_class(class_name);
    let is_popup_style = (style & WS_POPUP.0) != 0;
    let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
    let has_maxbox = (style & WS_MAXIMIZEBOX.0) != 0;
    let has_minbox = (style & WS_MINIMIZEBOX.0) != 0;
    let has_thickframe = (style & WS_THICKFRAME.0) != 0;
    let is_tool_or_noact = (ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0)) != 0;

    let is_transient = known_menu_cls
        || (!has_maxbox
            && !has_minbox
            && (is_popup_style || is_tool_or_noact || (!has_caption && !has_thickframe)));

    let allow_cross_process =
        known_menu_cls || (is_transient && !has_caption && !has_thickframe);

    (is_transient, allow_cross_process)
}

#[inline]
fn rects_overlap_or_near(a: RECT, b: RECT, margin: i32) -> bool {
    a.left <= b.right + margin
        && a.right >= b.left - margin
        && a.top <= b.bottom + margin
        && a.bottom >= b.top - margin
}

unsafe fn window_class_name(hwnd: HWND) -> String {
    let mut class_buf = [0u16; 128];
    let class_len = GetClassNameW(hwnd, &mut class_buf);
    if class_len > 0 {
        from_wide_null(&class_buf[..class_len as usize])
    } else {
        String::new()
    }
}

unsafe fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut c_void,
        size_of::<u32>() as u32,
    )
    .is_ok()
        && cloaked != 0
}

unsafe fn eval_window_state(
    hwnd: HWND,
    quns_fullscreen: bool,
    desktop: HWND,
    shell: HWND,
    current_pid: u32,
) -> Option<(WindowEval, String)> {
    if hwnd.0.is_null() || hwnd == desktop || hwnd == shell {
        return None;
    }
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || is_window_cloaked(hwnd) {
        return None;
    }

    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || pid == current_pid {
        return None;
    }

    let class_name = window_class_name(hwnd);
    if is_shell_ignored_class(&class_name) {
        return None;
    }

    let is_maximized = IsZoomed(hwnd).as_bool();

    // Prefer DWM extended frame bounds for accurate visible window rect (no invisible drop shadow).
    let mut rect = RECT::default();
    let dwm_ok = DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        &mut rect as *mut RECT as *mut c_void,
        size_of::<RECT>() as u32,
    )
    .is_ok();
    if !dwm_ok && GetWindowRect(hwnd, &mut rect).is_err() {
        return None;
    }
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return None;
    }

    let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mon = monitor_rect_from_hmonitor(hmon)?;

    let covers_monitor = rect.left <= mon.left + 2
        && rect.top <= mon.top + 2
        && rect.right >= mon.right - 2
        && rect.bottom >= mon.bottom - 2;

    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
    let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
    let has_thickframe = (style & WS_THICKFRAME.0) == WS_THICKFRAME.0;

    let work_has_strip = mon.work_top > mon.top + 8
        || mon.work_bottom < mon.bottom - 8
        || mon.work_left > mon.left + 8
        || mon.work_right < mon.right - 8;

    // A normal maximized window fits inside `work` (so `covers_monitor` is false whenever a
    // taskbar strip is reserved). A true fullscreen window (YouTube `F`, Brave `F11`, VLC, games)
    // expands past the taskbar strip to cover the entire monitor (`covers_monitor == true`),
    // even if Chromium keeps `WS_MAXIMIZE` / `WS_CAPTION` set while in HTML5 fullscreen.
    let is_fullscreen = covers_monitor
        && (quns_fullscreen
            || work_has_strip
            || (!is_maximized && (!has_caption || !has_thickframe)));

    Some((
        WindowEval {
            hwnd,
            pid,
            hmon,
            mon_key: monitor_key(&mon),
            rect,
            style,
            ex_style,
            covers_monitor,
            is_fullscreen,
            is_maximized: is_maximized && !is_fullscreen,
        },
        class_name,
    ))
}

/// Evaluate EVERY connected display independently and return a sorted `Vec<MonitorWindowState>`
/// keyed by `monitor_key`.
///
/// For the monitor hosting the active foreground window, transient popups / context menus /
/// owned dialogs (e.g. Telegram right-click menus or Chromium dropdowns) are resolved to their
/// underlying application window so per-monitor stealth & fullscreen policies never flicker.
/// Every other monitor is evaluated independently from its own topmost visible application window.
pub fn detect_all_monitor_states() -> Vec<MonitorWindowState> {
    unsafe {
        let desktop = GetDesktopWindow();
        let shell = GetShellWindow();
        let current_pid = GetCurrentProcessId();
        let total_monitors = all_monitors().len().max(1);

        let quns = SHQueryUserNotificationState().ok();
        let quns_d3d_exclusive = quns == Some(QUNS_RUNNING_D3D_FULL_SCREEN);
        let quns_fullscreen = matches!(
            quns,
            Some(QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_BUSY | QUNS_PRESENTATION_MODE)
        );

        let make_state = |eval: &WindowEval, cls: &str, is_fg_mon: bool| -> MonitorWindowState {
            let gaming_fullscreen = if eval.is_fullscreen {
                let exe = process_exe_name_for_pid(eval.pid);
                classify_gaming_fullscreen(true, is_fg_mon && quns_d3d_exclusive, cls, &exe)
            } else {
                false
            };
            MonitorWindowState {
                monitor_key: eval.mon_key,
                fullscreen: eval.is_fullscreen,
                maximized: eval.is_maximized,
                gaming_fullscreen,
            }
        };

        let mut states: Vec<MonitorWindowState> = Vec::with_capacity(total_monitors);

        // 1. Resolve the active foreground window first (including owner/popup fallback)
        //    so its monitor always reflects the underlying application cleanly.
        if let Some((fg_eval, fg_cls)) =
            resolve_foreground_eval(quns_fullscreen, desktop, shell, current_pid)
        {
            states.push(make_state(&fg_eval, &fg_cls, true));
        }

        // 2. Scan remaining monitors independently in Z-order (topmost normal window per display).
        let mut cur = GetTopWindow(HWND::default()).unwrap_or_default();
        let mut guard = 0usize;
        while !cur.0.is_null() && guard < 160 && states.len() < total_monitors {
            guard += 1;
            if let Some((ev, cls)) = eval_window_state(cur, false, desktop, shell, current_pid) {
                let is_tool = (ev.ex_style & WS_EX_TOOLWINDOW.0) != 0
                    && (ev.ex_style & WS_EX_APPWINDOW.0) == 0;
                let (is_transient, _) = classify_foreground_window(
                    &cls,
                    ev.style,
                    ev.ex_style,
                    ev.covers_monitor,
                    ev.is_maximized,
                );
                if !is_tool
                    && !is_transient
                    && !states.iter().any(|s| s.monitor_key == ev.mon_key)
                {
                    states.push(make_state(&ev, &cls, false));
                }
            }
            cur = GetWindow(cur, GW_HWNDNEXT).unwrap_or_default();
        }

        states.sort_by_key(|s| s.monitor_key);
        states
    }
}

unsafe fn resolve_foreground_eval(
    quns_fullscreen: bool,
    desktop: HWND,
    shell: HWND,
    current_pid: u32,
) -> Option<(WindowEval, String)> {
    let fg = GetForegroundWindow();
    if fg.0.is_null() || fg == desktop || fg == shell {
        return None;
    }
    if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
        return None;
    }

    let mut fg_pid = 0u32;
    GetWindowThreadProcessId(fg, Some(&mut fg_pid));
    if fg_pid == current_pid {
        // Our own overlay/Settings window: let Z-order scan inspect the underlying app,
        // unless Settings itself is maximized on its monitor.
        if IsZoomed(fg).as_bool() {
            let hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
            if let Some(mon) = monitor_rect_from_hmonitor(hmon) {
                return Some((
                    WindowEval {
                        hwnd: fg,
                        pid: fg_pid,
                        hmon,
                        mon_key: monitor_key(&mon),
                        rect: RECT::default(),
                        style: 0,
                        ex_style: 0,
                        covers_monitor: false,
                        is_fullscreen: false,
                        is_maximized: true,
                    },
                    String::new(),
                ));
            }
        }
        return None;
    }

    let (fg_eval, fg_class) =
        eval_window_state(fg, quns_fullscreen, desktop, shell, current_pid)?;

    if fg_eval.is_fullscreen || fg_eval.is_maximized {
        return Some((fg_eval, fg_class));
    }

    // Tier 1: Walk explicit Win32 owner chain (`GW_OWNER`, plus `GA_ROOTOWNER` fallback)
    let mut cur = fg;
    for _ in 0..8 {
        let mut owner = GetWindow(cur, GW_OWNER).unwrap_or_default();
        if owner.0.is_null() && cur == fg {
            let root_owner = GetAncestor(fg, GA_ROOTOWNER);
            if !root_owner.0.is_null() && root_owner != fg {
                owner = root_owner;
            }
        }
        if owner.0.is_null() || owner == cur || owner == fg {
            break;
        }
        if let Some((owner_eval, owner_cls)) =
            eval_window_state(owner, quns_fullscreen, desktop, shell, current_pid)
        {
            if (owner_eval.hmon == fg_eval.hmon
                || rects_overlap_or_near(owner_eval.rect, fg_eval.rect, 32))
                && (owner_eval.is_fullscreen || owner_eval.is_maximized)
            {
                return Some((owner_eval, owner_cls));
            }
        }
        cur = owner;
    }

    // Tier 2 & 3: Unowned in-app popups (Qt context menus, Chromium dropdowns, `#32768`)
    let (is_transient, allow_cross_process) = classify_foreground_window(
        &fg_class,
        fg_eval.style,
        fg_eval.ex_style,
        fg_eval.covers_monitor,
        fg_eval.is_maximized,
    );
    if is_transient {
        let mut zcur = GetWindow(fg, GW_HWNDNEXT).unwrap_or_default();
        let mut guard = 0usize;
        let mut first_cross_pid: Option<(WindowEval, String)> = None;
        while !zcur.0.is_null() && guard < 160 {
            guard += 1;
            if zcur != fg {
                let cls = window_class_name(zcur);
                if is_desktop_class(&cls)
                    && IsWindowVisible(zcur).as_bool()
                    && !is_window_cloaked(zcur)
                {
                    break;
                }
                if let Some((cand_eval, cand_cls)) =
                    eval_window_state(zcur, quns_fullscreen, desktop, shell, current_pid)
                {
                    if cand_eval.hmon == fg_eval.hmon
                        || rects_overlap_or_near(cand_eval.rect, fg_eval.rect, 32)
                    {
                        let (cand_transient, _) = classify_foreground_window(
                            &cand_cls,
                            cand_eval.style,
                            cand_eval.ex_style,
                            cand_eval.covers_monitor,
                            cand_eval.is_maximized,
                        );
                        if !cand_transient {
                            if cand_eval.pid == fg_eval.pid {
                                return Some((cand_eval, cand_cls));
                            }
                            if allow_cross_process
                                && first_cross_pid.is_none()
                                && rects_overlap_or_near(cand_eval.rect, fg_eval.rect, 32)
                            {
                                first_cross_pid = Some((cand_eval, cand_cls));
                            }
                        }
                    }
                }
            }
            zcur = GetWindow(zcur, GW_HWNDNEXT).unwrap_or_default();
        }
        if allow_cross_process {
            if let Some(found) = first_cross_pid {
                return Some(found);
            }
        }
    }

    Some((fg_eval, fg_class))
}

fn process_exe_name_for_pid(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 260];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    }
}

/// Returns `true` if the window class or executable belongs to a known non-game desktop
/// application (IDEs like Antigravity/VS Code, browsers, chat clients, terminals, media
/// players, productivity tools) so `Disable Notch while gaming` never hides the Island on them.
fn is_non_game_desktop_app(class_name: &str, exe_name: &str) -> bool {
    let cls_non_game = matches!(
        class_name,
        "Chrome_WidgetWin_1"
            | "Chrome_WidgetWin_0"
            | "MozillaWindowClass"
            | "ApplicationFrameWindow"
            | "CabinetWClass"
            | "CASCADIA_HOSTING_WINDOW_CLASS"
            | "ConsoleWindowClass"
            | "Qt5QWindowIcon"
            | "Qt6QWindowIcon"
            | "Notepad"
            | "OpusApp"
            | "XLMAIN"
            | "PPTFrameClass"
    );
    if cls_non_game {
        return true;
    }
    let exe = exe_name.trim().to_ascii_lowercase();
    matches!(
        exe.as_str(),
        "antigravity.exe"
            | "code.exe"
            | "code - insiders.exe"
            | "cursor.exe"
            | "windsurf.exe"
            | "brave.exe"
            | "chrome.exe"
            | "msedge.exe"
            | "firefox.exe"
            | "opera.exe"
            | "vivaldi.exe"
            | "arc.exe"
            | "telegram.exe"
            | "discord.exe"
            | "slack.exe"
            | "teams.exe"
            | "ms-teams.exe"
            | "olk.exe"
            | "outlook.exe"
            | "spotify.exe"
            | "vlc.exe"
            | "mpv.exe"
            | "potplayermini64.exe"
            | "explorer.exe"
            | "windowsterminal.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "cmd.exe"
            | "obs64.exe"
            | "obs32.exe"
            | "notion.exe"
            | "obsidian.exe"
            | "figma.exe"
            | "devenv.exe"
            | "idea64.exe"
            | "pycharm64.exe"
            | "rider64.exe"
            | "webstorm64.exe"
            | "clion64.exe"
            | "goland64.exe"
            | "androidstudio64.exe"
            | "photoshop.exe"
            | "premiere.exe"
            | "afterfx.exe"
            | "blender.exe"
            | "lightshot.exe"
            | "snippingtool.exe"
            | "mstsc.exe"
            | "anydesk.exe"
            | "rustdesk.exe"
            | "teamviewer.exe"
    )
}

fn classify_gaming_fullscreen(
    is_fullscreen: bool,
    quns_d3d_exclusive: bool,
    class_name: &str,
    exe_name: &str,
) -> bool {
    if !is_fullscreen {
        return false;
    }
    if quns_d3d_exclusive {
        return true;
    }
    !is_non_game_desktop_app(class_name, exe_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::WS_OVERLAPPEDWINDOW;

    #[test]
    fn classifies_non_game_desktop_apps_vs_fullscreen_games() {
        // Antigravity / Electron / Brave / Telegram in F11 fullscreen must NOT trigger gaming blackout
        assert!(!classify_gaming_fullscreen(
            true,
            false,
            "Chrome_WidgetWin_1",
            "antigravity.exe"
        ));
        assert!(!classify_gaming_fullscreen(
            true,
            false,
            "Chrome_WidgetWin_1",
            "brave.exe"
        ));
        assert!(!classify_gaming_fullscreen(
            true,
            false,
            "Qt662QWindowIcon",
            "telegram.exe"
        ));
        // Borderless DX12 game (e.g. Battlefield 6 / CS2) triggers gaming blackout
        assert!(classify_gaming_fullscreen(
            true,
            false,
            "Battlefield 6",
            "bf6.exe"
        ));
        // Exclusive D3D fullscreen always triggers gaming blackout
        assert!(classify_gaming_fullscreen(
            true,
            true,
            "SDL_app",
            "cs2.exe"
        ));
        // Non-fullscreen never triggers gaming blackout
        assert!(!classify_gaming_fullscreen(false, false, "Battlefield 6", "bf6.exe"));
    }

    #[test]
    fn popup_and_menu_classification_handles_qt_chromium_and_dialogs() {
        // Standard Win32 context menu (#32768) and Qt6 Telegram right-click popup
        assert_eq!(
            classify_foreground_window("#32768", WS_POPUP.0, 0, false, false),
            (true, true)
        );
        assert_eq!(
            classify_foreground_window(
                "Qt662QWindowPopupDropShadowSaveBits",
                WS_POPUP.0,
                WS_EX_TOOLWINDOW.0,
                false,
                false
            ),
            (true, true)
        );
        // Frameless Chromium popup menu (WS_POPUP without min/max/caption/thickframe)
        assert_eq!(
            classify_foreground_window("Chrome_WidgetWin_1", WS_POPUP.0, 0, false, false),
            (true, true)
        );
        // Reaction pill or floating tooltip using WS_EX_TOOLWINDOW / WS_EX_NOACTIVATE
        assert_eq!(
            classify_foreground_window(
                "Qt662QWindow",
                0,
                WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0,
                false,
                false
            ),
            (true, true)
        );
        // Fixed modal dialog (#32770 Save As / Confirm with caption): transient for owner/same-PID,
        // but does NOT leak cross-process to unrelated background apps
        assert_eq!(
            classify_foreground_window("#32770", WS_POPUP.0 | WS_CAPTION.0, 0, false, false),
            (true, false)
        );
        // Resizable browser PiP / normal app window is NEVER misclassified as transient popup
        assert_eq!(
            classify_foreground_window(
                "Chrome_WidgetWin_1",
                WS_OVERLAPPEDWINDOW.0,
                0,
                false,
                false
            ),
            (false, false)
        );
    }

    #[test]
    fn rect_overlap_handles_edge_offset_menus() {
        let main_win = RECT {
            left: 0,
            top: 60,
            right: 1920,
            bottom: 1080,
        };
        let inside_popup = RECT {
            left: 700,
            top: 400,
            right: 920,
            bottom: 650,
        };
        let upper_bar_spilling = RECT {
            left: 650,
            top: 32,
            right: 960,
            bottom: 58,
        };
        assert!(rects_overlap_or_near(main_win, inside_popup, 32));
        assert!(rects_overlap_or_near(main_win, upper_bar_spilling, 32));
    }
}
