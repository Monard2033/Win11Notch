use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, IsWindowEnabled, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_A, VK_LWIN, VK_N,
};
use windows::Win32::UI::Shell::{
    ExtractIconExW, SHAppBarMessage, ShellExecuteW, ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP,
    ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, DestroyIcon, EnumWindows, FindWindowExW, FindWindowW, GetClassLongPtrW,
    GetClassNameW, GetForegroundWindow, GetIconInfo, GetWindow, GetWindowLongW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, IsZoomed, PostMessageW, SendMessageTimeoutW, SendNotifyMessageW,
    SetForegroundWindow, SetWindowPos, ShowWindow, SystemParametersInfoW, GCLP_HICON,
    GCLP_HICONSM, GWL_EXSTYLE, GW_OWNER, HICON, HWND_BROADCAST, HWND_TOPMOST, ICONINFO, ICON_BIG,
    ICON_SMALL, ICON_SMALL2, SMTO_ABORTIFHUNG, SPI_GETWORKAREA, SPI_SETWORKAREA, SWP_ASYNCWINDOWPOS,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOWNA, SW_SHOWNORMAL,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_CLOSE, WM_GETICON, WM_SETTINGCHANGE,
    WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use crate::config::TaskbarPosition;
use crate::state::RunningApp;
use crate::win32::dpi::{primary_monitor, MonitorRect};
use crate::win32::{from_wide_null, to_wide};

/// Safe RAII controller for hiding/restoring the Windows system taskbar
/// (`Shell_TrayWnd` and all `Shell_SecondaryTrayWnd` windows).
/// The native taskbar is truly disabled + hidden (never merely auto-hidden), and its
/// reserved work-area strip is reclaimed. Guarantees restoration on drop.
pub struct WindowsTaskbarGuard {
    hidden: bool,
    original_work_area: Option<RECT>,
    reclaimed_work_area: Option<RECT>,
}

impl Default for WindowsTaskbarGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsTaskbarGuard {
    pub fn new() -> Self {
        Self {
            hidden: false,
            original_work_area: None,
            reclaimed_work_area: None,
        }
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// Hide or restore the native Windows taskbar across all monitors, reclaiming
    /// the native taskbar's reserved work area when hidden and restoring it on show.
    pub fn set_hidden(&mut self, hide: bool) {
        if self.hidden == hide {
            return;
        }
        if hide {
            let (orig, reclaimed) = hide_windows_taskbar_and_reclaim_work_area();
            self.original_work_area = orig;
            self.reclaimed_work_area = reclaimed;
        } else {
            restore_windows_taskbar_and_state(self.original_work_area, self.reclaimed_work_area);
            self.original_work_area = None;
            self.reclaimed_work_area = None;
        }
        self.hidden = hide;
    }

    /// Explicitly restore the Windows taskbar if currently hidden.
    pub fn restore(&mut self) {
        if self.hidden {
            restore_windows_taskbar_and_state(self.original_work_area, self.reclaimed_work_area);
            self.original_work_area = None;
            self.reclaimed_work_area = None;
            self.hidden = false;
        }
    }
}

impl Drop for WindowsTaskbarGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Unconditionally restore the native Windows taskbar (`Shell_TrayWnd` and all
/// `Shell_SecondaryTrayWnd` windows) regardless of guard state. Used in panic
/// hooks and shutdown handlers so a crash can never leave the taskbar hidden.
pub fn force_restore_windows_taskbar() {
    restore_windows_taskbar_and_state(None, None);
}

/// Keep the native taskbar disabled + hidden if Explorer tries to re-show it.
pub fn enforce_windows_taskbar_hidden() {
    apply_windows_taskbar_visibility(false);
}

fn get_work_area() -> Option<RECT> {
    let mut rc = RECT::default();
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut rc as *mut RECT as *mut c_void),
            Default::default(),
        )
        .ok()?;
    }
    Some(rc)
}

fn set_work_area(rc: &mut RECT, broadcast: bool) {
    unsafe {
        if SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some(rc as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && broadcast
        {
            let _ = SendNotifyMessageW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(SPI_SETWORKAREA.0 as usize),
                LPARAM(0),
            );
        }
    }
}

fn hide_windows_taskbar_and_reclaim_work_area() -> (Option<RECT>, Option<RECT>) {
    unsafe {
        let mut tray_rect = RECT::default();
        let has_tray_rect = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null())
            .ok()
            .filter(|h| !h.0.is_null())
            .is_some_and(|h| GetWindowRect(h, &mut tray_rect).is_ok());

        let original = get_work_area();
        apply_windows_taskbar_visibility(false);

        let Some(work_area) = original else {
            return (None, None);
        };
        let mon = primary_monitor();
        let mut new_rc = work_area;
        let mut changed = false;

        // Reclaim the strip on whichever edge Shell_TrayWnd occupied, without
        // clobbering any other AppBar reservation (e.g. our own Top bar).
        if has_tray_rect && tray_rect.right > tray_rect.left && tray_rect.bottom > tray_rect.top {
            let tray_h = tray_rect.bottom - tray_rect.top;
            let tray_w = tray_rect.right - tray_rect.left;
            if tray_rect.top >= mon.bottom - (tray_h + 16) && new_rc.bottom < mon.bottom - 4 {
                new_rc.bottom = mon.bottom;
                changed = true;
            } else if tray_rect.bottom <= mon.top + (tray_h + 16) && new_rc.top > mon.top + 4 {
                new_rc.top = mon.top;
                changed = true;
            } else if tray_rect.left >= mon.right - (tray_w + 16) && new_rc.right < mon.right - 4 {
                new_rc.right = mon.right;
                changed = true;
            } else if tray_rect.right <= mon.left + (tray_w + 16) && new_rc.left > mon.left + 4 {
                new_rc.left = mon.left;
                changed = true;
            }
        }
        if !changed {
            if new_rc.top > mon.top + 4 {
                new_rc.top = mon.top;
                changed = true;
            }
            if new_rc.bottom < mon.bottom - 4 {
                new_rc.bottom = mon.bottom;
                changed = true;
            }
            if new_rc.left > mon.left + 4 {
                new_rc.left = mon.left;
                changed = true;
            }
            if new_rc.right < mon.right - 4 {
                new_rc.right = mon.right;
                changed = true;
            }
        }

        if changed {
            set_work_area(&mut new_rc, false);
            clamp_maximized_windows_to_work(new_rc, &mon, true);
            (original, Some(new_rc))
        } else {
            clamp_maximized_windows_to_work(new_rc, &mon, true);
            (original, None)
        }
    }
}

/// While the native Windows taskbar is hidden/replaced without our own AppBar reservation,
/// ensure no stale Shell_TrayWnd work-area gap remains and snap already-maximized windows.
pub fn reclaim_work_area_if_replaced(monitor: &MonitorRect) {
    let Some(mut rc_work) = get_work_area() else {
        return;
    };
    let mut changed = false;
    if rc_work.top > monitor.top + 4 {
        rc_work.top = monitor.top;
        changed = true;
    }
    if rc_work.bottom < monitor.bottom - 4 {
        rc_work.bottom = monitor.bottom;
        changed = true;
    }
    if rc_work.left > monitor.left + 4 {
        rc_work.left = monitor.left;
        changed = true;
    }
    if rc_work.right < monitor.right - 4 {
        rc_work.right = monitor.right;
        changed = true;
    }
    if changed {
        set_work_area(&mut rc_work, false);
        clamp_maximized_windows_to_work(rc_work, monitor, true);
    }
}

fn restore_windows_taskbar_and_state(original: Option<RECT>, _reclaimed: Option<RECT>) {
    apply_windows_taskbar_visibility(true);

    let mon = primary_monitor();
    let mut target_work = if let Some(orig) = original {
        orig
    } else {
        // Compute native Windows work area from primary monitor minus restored Shell_TrayWnd edge.
        let mut work = RECT {
            left: mon.left,
            top: mon.top,
            right: mon.right,
            bottom: mon.bottom,
        };
        unsafe {
            if let Ok(primary) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
                let mut tray = RECT::default();
                if !primary.0.is_null() && GetWindowRect(primary, &mut tray).is_ok() {
                    let th = (tray.bottom - tray.top).max(0);
                    let tw = (tray.right - tray.left).max(0);
                    if th > 0 && th < mon.height() / 3 && tray.bottom >= mon.bottom - 8 {
                        work.bottom = tray.top.min(mon.bottom);
                    } else if th > 0 && th < mon.height() / 3 && tray.top <= mon.top + 8 {
                        work.top = tray.bottom.max(mon.top);
                    } else if tw > 0 && tw < mon.width() / 3 && tray.left <= mon.left + 8 {
                        work.left = tray.right.max(mon.left);
                    } else if tw > 0 && tw < mon.width() / 3 && tray.right >= mon.right - 8 {
                        work.right = tray.left.min(mon.right);
                    }
                }
            }
        }
        work
    };

    set_work_area(&mut target_work, true);
    clamp_maximized_windows_to_work(target_work, &mon, true);

    unsafe {
        let tray_settings = to_wide("TraySettings");
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(tray_settings.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            500,
            None,
        );
    }
}

fn set_tray_window_state(hwnd: HWND, visible: bool) {
    unsafe {
        if visible {
            let _ = EnableWindow(hwnd, true);
            let _ = ShowWindow(hwnd, SW_SHOWNA);
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        } else if IsWindowVisible(hwnd).as_bool() || IsWindowEnabled(hwnd).as_bool() {
            let _ = EnableWindow(hwnd, false);
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn apply_windows_taskbar_visibility(visible: bool) {
    unsafe {
        if let Ok(primary) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            if !primary.0.is_null() {
                set_tray_window_state(primary, visible);
            }
        }
        // Also handle secondary monitor taskbars
        let mut prev = HWND::default();
        loop {
            match FindWindowExW(
                HWND::default(),
                prev,
                w!("Shell_SecondaryTrayWnd"),
                PCWSTR::null(),
            ) {
                Ok(sec) if !sec.0.is_null() => {
                    set_tray_window_state(sec, visible);
                    prev = sec;
                }
                _ => break,
            }
        }
    }
}

struct ClampContext {
    own_pid: u32,
    work: RECT,
    monitor: RECT,
    fit_exact: bool,
}

fn clamp_maximized_windows_to_work(work: RECT, monitor: &MonitorRect, fit_exact: bool) {
    unsafe extern "system" fn clamp_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &*(lparam.0 as *const ClampContext);

        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || !IsZoomed(hwnd).as_bool()
        {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == ctx.own_pid {
            return BOOL(1);
        }
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && (ex_style & WS_EX_APPWINDOW.0) == 0 {
            return BOOL(1);
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            size_of::<u32>() as u32,
        );
        if cloaked != 0 {
            return BOOL(1);
        }

        let mut win = RECT::default();
        if GetWindowRect(hwnd, &mut win).is_err() {
            return BOOL(1);
        }
        let mut frame = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut frame as *mut RECT as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .is_err()
        {
            frame = win;
        }

        let cx = (frame.left + frame.right) / 2;
        let cy = (frame.top + frame.bottom) / 2;
        let m = ctx.monitor;
        if cx < m.left || cx >= m.right || cy < m.top || cy >= m.bottom {
            return BOOL(1);
        }

        let w = ctx.work;
        let overlaps = frame.top < w.top - 1
            || frame.left < w.left - 1
            || frame.bottom > w.bottom + 1
            || frame.right > w.right + 1;
        let has_stale_gap = ctx.fit_exact
            && ((frame.top - w.top).abs() > 2
                || (frame.bottom - w.bottom).abs() > 2
                || (frame.left - w.left).abs() > 2
                || (frame.right - w.right).abs() > 2);
        if !overlaps && !has_stale_gap {
            return BOOL(1);
        }

        let dl = frame.left - win.left;
        let dt = frame.top - win.top;
        let dr = win.right - frame.right;
        let db = win.bottom - frame.bottom;
        let target_left = w.left - dl;
        let target_top = w.top - dt;
        let target_w = (w.right - w.left) + dl + dr;
        let target_h = (w.bottom - w.top) + dt + db;

        let _ = SetWindowPos(
            hwnd,
            HWND::default(),
            target_left,
            target_top,
            target_w,
            target_h,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_ASYNCWINDOWPOS,
        );
        BOOL(1)
    }

    let ctx = ClampContext {
        own_pid: unsafe { GetCurrentProcessId() },
        work,
        monitor: RECT {
            left: monitor.left,
            top: monitor.top,
            right: monitor.right,
            bottom: monitor.bottom,
        },
        fit_exact,
    };
    unsafe {
        let _ = EnumWindows(Some(clamp_proc), LPARAM(&ctx as *const ClampContext as isize));
    }
}

/// Make sure `SPI_GETWORKAREA` honors our docked edge (and reclaims the native
/// taskbar's strip when it is hidden), then push or expand already-maximized windows
/// to match the exact reserved work area without stealing focus.
pub fn enforce_work_area_and_clamp_maximized(
    edge: TaskbarPosition,
    thickness: i32,
    monitor: &MonitorRect,
    windows_tray_hidden: bool,
) {
    let Some(mut rc_work) = get_work_area() else {
        return;
    };
    let thickness = thickness.max(0);
    let mut changed = false;

    match edge {
        TaskbarPosition::Top => {
            let target = monitor.top + thickness;
            if rc_work.top < target || (windows_tray_hidden && rc_work.top != target) {
                rc_work.top = target;
                changed = true;
            }
        }
        TaskbarPosition::Bottom => {
            let target = monitor.bottom - thickness;
            if rc_work.bottom > target || (windows_tray_hidden && rc_work.bottom != target) {
                rc_work.bottom = target;
                changed = true;
            }
        }
        TaskbarPosition::Left => {
            let target = monitor.left + thickness;
            if rc_work.left < target || (windows_tray_hidden && rc_work.left != target) {
                rc_work.left = target;
                changed = true;
            }
        }
        TaskbarPosition::Right => {
            let target = monitor.right - thickness;
            if rc_work.right > target || (windows_tray_hidden && rc_work.right != target) {
                rc_work.right = target;
                changed = true;
            }
        }
        TaskbarPosition::Detached => {}
    }

    // With the native taskbar hidden, reclaim any stale strip on the other edges.
    if windows_tray_hidden {
        if edge != TaskbarPosition::Bottom && rc_work.bottom < monitor.bottom - 4 {
            rc_work.bottom = monitor.bottom;
            changed = true;
        }
        if edge != TaskbarPosition::Top && rc_work.top > monitor.top + 4 {
            rc_work.top = monitor.top;
            changed = true;
        }
        if edge != TaskbarPosition::Left && rc_work.left > monitor.left + 4 {
            rc_work.left = monitor.left;
            changed = true;
        }
        if edge != TaskbarPosition::Right && rc_work.right < monitor.right - 4 {
            rc_work.right = monitor.right;
            changed = true;
        }
    }

    if changed {
        set_work_area(&mut rc_work, !windows_tray_hidden);
    }

    if edge == TaskbarPosition::Detached {
        return;
    }

    let final_work = get_work_area().unwrap_or(rc_work);
    clamp_maximized_windows_to_work(final_work, monitor, windows_tray_hidden);
}

/// Optional Windows AppBar space-reservation guard (`SHAppBarMessage`) for reserving
/// screen work area on `Top`, `Bottom`, `Left`, or `Right` monitor edges.
pub struct AppBarGuard {
    hwnd: HWND,
    callback_msg: u32,
    registered: bool,
    direct_workarea: bool,
}

impl AppBarGuard {
    pub fn new(hwnd: HWND, callback_msg: u32) -> Self {
        Self {
            hwnd,
            callback_msg,
            registered: false,
            direct_workarea: false,
        }
    }

    pub fn is_registered(&self) -> bool {
        self.registered || self.direct_workarea
    }

    /// Reserve work area on the specified docked edge, or release if `TaskbarPosition::Detached`.
    /// When `replace_windows_taskbar` is active and hidden `Shell_TrayWnd` still occupies that
    /// edge in Explorer's AppBar registry, avoids stacking `ABM_SETPOS` below it and delegates
    /// exact edge reservation to `SPI_SETWORKAREA`.
    pub fn reserve(
        &mut self,
        edge: TaskbarPosition,
        thickness: i32,
        monitor: &MonitorRect,
        replace_windows_taskbar: bool,
    ) -> Option<RECT> {
        if self.hwnd.0.is_null() {
            return None;
        }
        let u_edge = match edge {
            TaskbarPosition::Top => ABE_TOP,
            TaskbarPosition::Bottom => ABE_BOTTOM,
            TaskbarPosition::Left => ABE_LEFT,
            TaskbarPosition::Right => ABE_RIGHT,
            TaskbarPosition::Detached => {
                self.remove();
                return None;
            }
        };

        // When Replace Windows Taskbar is enabled, manage work-area directly via SPI_SETWORKAREA
        // instead of registering/removing an Explorer AppBar (which causes Explorer to re-show
        // Shell_TrayWnd and fight over the hidden native taskbar's slot).
        if replace_windows_taskbar {
            if self.registered {
                self.remove();
            }
            self.direct_workarea = true;
            return Some(RECT {
                left: monitor.left,
                top: monitor.top,
                right: monitor.right,
                bottom: monitor.bottom,
            });
        }

        let thickness = thickness.max(1);
        unsafe {
            let mut abd = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: self.hwnd,
                uCallbackMessage: self.callback_msg,
                uEdge: u_edge,
                rc: RECT {
                    left: monitor.left,
                    top: monitor.top,
                    right: monitor.right,
                    bottom: monitor.bottom,
                },
                ..Default::default()
            };

            if !self.registered {
                if SHAppBarMessage(ABM_NEW, &mut abd) == 0 {
                    if replace_windows_taskbar {
                        self.direct_workarea = true;
                    }
                    return None;
                }
                self.registered = true;
            }

            // Constrain initial rect to the desired edge before querying
            match u_edge {
                ABE_TOP => abd.rc.bottom = abd.rc.top + thickness,
                ABE_BOTTOM => abd.rc.top = abd.rc.bottom - thickness,
                ABE_LEFT => abd.rc.right = abd.rc.left + thickness,
                ABE_RIGHT => abd.rc.left = abd.rc.right - thickness,
                _ => {}
            }

            SHAppBarMessage(ABM_QUERYPOS, &mut abd);

            // Hidden Shell_TrayWnd keeps its AppBar entry inside explorer.exe; if Explorer
            // pushed our Top/Bottom/Left/Right strip inward, do NOT commit ABM_SETPOS on top
            // of that dead zone — manage SPI_SETWORKAREA directly instead.
            let displaced_by_hidden_tray = replace_windows_taskbar
                && match edge {
                    TaskbarPosition::Top => abd.rc.top > monitor.top + 4,
                    TaskbarPosition::Bottom => abd.rc.bottom < monitor.bottom - 4,
                    TaskbarPosition::Left => abd.rc.left > monitor.left + 4,
                    TaskbarPosition::Right => abd.rc.right < monitor.right - 4,
                    TaskbarPosition::Detached => false,
                };

            if displaced_by_hidden_tray {
                self.remove();
                self.direct_workarea = true;
                return Some(RECT {
                    left: monitor.left,
                    top: monitor.top,
                    right: monitor.right,
                    bottom: monitor.bottom,
                });
            }

            self.direct_workarea = false;
            // Re-enforce requested thickness after ABM_QUERYPOS adjusts around existing appbars
            match u_edge {
                ABE_TOP => abd.rc.bottom = abd.rc.top + thickness,
                ABE_BOTTOM => abd.rc.top = abd.rc.bottom - thickness,
                ABE_LEFT => abd.rc.right = abd.rc.left + thickness,
                ABE_RIGHT => abd.rc.left = abd.rc.right - thickness,
                _ => {}
            }

            SHAppBarMessage(ABM_SETPOS, &mut abd);
            Some(abd.rc)
        }
    }

    /// Release any reserved AppBar space cleanly.
    pub fn remove(&mut self) {
        self.direct_workarea = false;
        if !self.registered || self.hwnd.0.is_null() {
            self.registered = false;
            return;
        }
        unsafe {
            let mut abd = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: self.hwnd,
                ..Default::default()
            };
            SHAppBarMessage(ABM_REMOVE, &mut abd);
        }
        self.registered = false;
    }
}

impl Drop for AppBarGuard {
    fn drop(&mut self) {
        self.remove();
    }
}

type IconCache = HashMap<String, Option<(u32, u32, Vec<u8>)>>;

fn icon_cache() -> &'static Mutex<IconCache> {
    static CACHE: OnceLock<Mutex<IconCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

struct EnumContext {
    own_pid: u32,
    fg_hwnd: HWND,
    apps: Vec<RunningApp>,
}

/// Enumerate real visible top-level taskbar windows (excluding tool windows, cloaked UWP
/// windows, invisible windows, shell windows, and NotchMonard's own process).
pub fn enumerate_running_apps() -> Vec<RunningApp> {
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut EnumContext);

        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }

        // Filter out NotchMonard's own windows
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == ctx.own_pid {
            return BOOL(1);
        }

        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let is_app_window = (ex_style & WS_EX_APPWINDOW.0) != 0;
        let is_tool_window = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
        let is_no_activate = (ex_style & WS_EX_NOACTIVATE.0) != 0;

        if is_tool_window && !is_app_window {
            return BOOL(1);
        }
        if is_no_activate && !is_app_window {
            return BOOL(1);
        }

        // Owned windows do not appear on the taskbar unless WS_EX_APPWINDOW is set
        if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
            if !owner.0.is_null() && !is_app_window {
                return BOOL(1);
            }
        }

        // Filter out DWM-cloaked UWP / other-virtual-desktop windows
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            size_of::<u32>() as u32,
        );
        if cloaked != 0 {
            return BOOL(1);
        }

        // Must have a non-empty window title
        let title_len = GetWindowTextLengthW(hwnd);
        if title_len <= 0 {
            return BOOL(1);
        }
        let mut title_buf = vec![0u16; (title_len as usize) + 1];
        let written = GetWindowTextW(hwnd, &mut title_buf);
        if written <= 0 {
            return BOOL(1);
        }
        let title = from_wide_null(&title_buf[..written as usize]);
        if title.trim().is_empty() {
            return BOOL(1);
        }

        // Exclude known desktop/shell classes
        let mut class_buf = [0u16; 128];
        let class_len = GetClassNameW(hwnd, &mut class_buf);
        if class_len > 0 {
            let class_name = from_wide_null(&class_buf[..class_len as usize]);
            if matches!(
                class_name.as_str(),
                "Progman"
                    | "WorkerW"
                    | "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "Windows.UI.Core.CoreWindow"
            ) {
                return BOOL(1);
            }
        }

        let exe_path = query_process_exe_path(pid).unwrap_or_default();
        let exe_name = Path::new(&exe_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| title.clone());

        let icon_rgba = get_cached_window_icon(hwnd, &exe_path);

        ctx.apps.push(RunningApp {
            hwnd: hwnd.0 as isize,
            pid,
            title,
            exe_path,
            exe_name,
            is_active: hwnd == ctx.fg_hwnd,
            is_minimized: IsIconic(hwnd).as_bool(),
            icon_rgba,
        });

        BOOL(1)
    }

    let mut ctx = unsafe {
        EnumContext {
            own_pid: GetCurrentProcessId(),
            fg_hwnd: GetForegroundWindow(),
            apps: Vec::with_capacity(24),
        }
    };
    unsafe {
        let ptr = &mut ctx as *mut EnumContext;
        let _ = EnumWindows(Some(enum_proc), LPARAM(ptr as isize));
    }
    ctx.apps
}

fn query_process_exe_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if ok && len > 0 {
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        } else {
            None
        }
    }
}

fn get_cached_window_icon(hwnd: HWND, exe_path: &str) -> Option<(u32, u32, Vec<u8>)> {
    let is_uwp_host = exe_path
        .to_ascii_lowercase()
        .ends_with("applicationframehost.exe");
    let cache_key = if !exe_path.is_empty() && !is_uwp_host {
        exe_path.to_ascii_lowercase()
    } else {
        format!("hwnd:{:#x}", hwnd.0 as usize)
    };

    if let Ok(guard) = icon_cache().lock() {
        if let Some(cached) = guard.get(&cache_key) {
            return cached.clone();
        }
    }

    let extracted = extract_window_icon_rgba(hwnd, exe_path);

    if let Ok(mut guard) = icon_cache().lock() {
        if guard.len() >= 256 {
            guard.clear();
        }
        guard.insert(cache_key, extracted.clone());
    }
    extracted
}

fn extract_window_icon_rgba(hwnd: HWND, exe_path: &str) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        // 1. Try WM_GETICON with short timeout so hung apps never stall the UI thread.
        let mut icon_raw: usize = 0;
        for &kind in &[ICON_BIG, ICON_SMALL2, ICON_SMALL] {
            let mut result: usize = 0;
            let sent = SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(kind as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                40,
                Some(&mut result),
            );
            if sent.0 != 0 && result != 0 {
                icon_raw = result;
                break;
            }
        }

        // 2. Fallback to window class icon
        if icon_raw == 0 {
            let cls = GetClassLongPtrW(hwnd, GCLP_HICON);
            if cls != 0 {
                icon_raw = cls;
            } else {
                icon_raw = GetClassLongPtrW(hwnd, GCLP_HICONSM);
            }
        }

        if icon_raw != 0 {
            let hicon = HICON(icon_raw as *mut c_void);
            if let Some(rgba) = hicon_to_rgba32(hicon) {
                return Some(rgba);
            }
        }

        // 3. Fallback to ExtractIconExW from executable path (we own the returned HICON)
        if !exe_path.is_empty() {
            let wide = to_wide(exe_path);
            let mut large = HICON::default();
            let count = ExtractIconExW(PCWSTR(wide.as_ptr()), 0, Some(&mut large), None, 1);
            if count > 0 && !large.0.is_null() {
                let rgba = hicon_to_rgba32(large);
                let _ = DestroyIcon(large);
                return rgba;
            }
        }

        None
    }
}

/// Convert an `HICON` into an uncropped straight-alpha RGBA8 buffer using its native bitmap dimensions.
pub unsafe fn hicon_to_rgba32(hicon: HICON) -> Option<(u32, u32, Vec<u8>)> {
    let mut info = ICONINFO::default();
    if GetIconInfo(hicon, &mut info).is_err() {
        return None;
    }

    let result = (|| -> Option<(u32, u32, Vec<u8>)> {
        let is_mono = info.hbmColor.0.is_null();
        let (src_w, src_h, mask_full_h) = if !is_mono {
            let mut bm = BITMAP::default();
            if GetObjectW(
                HGDIOBJ(info.hbmColor.0),
                size_of::<BITMAP>() as i32,
                Some(&mut bm as *mut BITMAP as *mut c_void),
            ) == 0
            {
                return None;
            }
            (bm.bmWidth, bm.bmHeight.abs(), 0i32)
        } else if !info.hbmMask.0.is_null() {
            let mut mask_bm = BITMAP::default();
            if GetObjectW(
                HGDIOBJ(info.hbmMask.0),
                size_of::<BITMAP>() as i32,
                Some(&mut mask_bm as *mut BITMAP as *mut c_void),
            ) == 0
            {
                return None;
            }
            let mh = mask_bm.bmHeight.abs();
            (mask_bm.bmWidth, (mh / 2).max(1), mh)
        } else {
            return None;
        };

        if src_w <= 0 || src_h <= 0 || src_w > 1024 || src_h > 1024 {
            return None;
        }

        let screen_dc = GetDC(HWND::default());
        let mem_dc = CreateCompatibleDC(screen_dc);
        ReleaseDC(HWND::default(), screen_dc);
        if mem_dc.0.is_null() {
            return None;
        }

        let pixel_count = (src_w as usize) * (src_h as usize);
        let pixel_bytes = pixel_count * 4;
        let mut color_bgra = vec![0u8; pixel_bytes];

        if !is_mono {
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: src_w,
                biHeight: -src_h, // top-down at full native dimensions
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };

            let got_color = GetDIBits(
                mem_dc,
                info.hbmColor,
                0,
                src_h as u32,
                Some(color_bgra.as_mut_ptr() as *mut c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            ) != 0;

            if !got_color {
                let _ = DeleteDC(mem_dc);
                return None;
            }

            // Check whether the color bitmap actually carries an alpha channel.
            let has_alpha = color_bgra.chunks_exact(4).any(|px| px[3] != 0);

            if !has_alpha {
                let mut applied_mask = false;
                if !info.hbmMask.0.is_null() {
                    let mut mask_bm = BITMAP::default();
                    if GetObjectW(
                        HGDIOBJ(info.hbmMask.0),
                        size_of::<BITMAP>() as i32,
                        Some(&mut mask_bm as *mut BITMAP as *mut c_void),
                    ) != 0
                        && mask_bm.bmWidth == src_w
                        && mask_bm.bmHeight.abs() >= src_h
                    {
                        let mh = mask_bm.bmHeight.abs();
                        let mut mask_bmi = BITMAPINFO::default();
                        mask_bmi.bmiHeader = BITMAPINFOHEADER {
                            biSize: size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: src_w,
                            biHeight: -mh,
                            biPlanes: 1,
                            biBitCount: 32,
                            biCompression: BI_RGB.0,
                            ..Default::default()
                        };
                        let mut mask_bgra = vec![0u8; (src_w as usize) * (mh as usize) * 4];
                        if GetDIBits(
                            mem_dc,
                            info.hbmMask,
                            0,
                            mh as u32,
                            Some(mask_bgra.as_mut_ptr() as *mut c_void),
                            &mut mask_bmi,
                            DIB_RGB_COLORS,
                        ) != 0
                        {
                            for (c, m) in color_bgra
                                .chunks_exact_mut(4)
                                .zip(mask_bgra[..pixel_bytes].chunks_exact(4))
                            {
                                // In Win32 icon masks, black (0) = opaque, white (255) = transparent
                                c[3] = if m[0] == 0 { 255 } else { 0 };
                            }
                            applied_mask = true;
                        }
                    }
                }
                if !applied_mask {
                    for c in color_bgra.chunks_exact_mut(4) {
                        c[3] = 255;
                    }
                }
            }
        } else {
            let mut mask_bmi = BITMAPINFO::default();
            mask_bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: src_w,
                biHeight: -mask_full_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let mut full_bgra = vec![0u8; (src_w as usize) * (mask_full_h as usize) * 4];
            let got_mask = GetDIBits(
                mem_dc,
                info.hbmMask,
                0,
                mask_full_h as u32,
                Some(full_bgra.as_mut_ptr() as *mut c_void),
                &mut mask_bmi,
                DIB_RGB_COLORS,
            ) != 0;
            if !got_mask {
                let _ = DeleteDC(mem_dc);
                return None;
            }
            let xor_offset = if mask_full_h >= src_h * 2 {
                pixel_bytes
            } else {
                0
            };
            for i in 0..pixel_count {
                let off = i * 4;
                let and_black = full_bgra[off] == 0;
                let xr = full_bgra[xor_offset + off + 2];
                let xg = full_bgra[xor_offset + off + 1];
                let xb = full_bgra[xor_offset + off];
                if and_black {
                    color_bgra[off] = xb;
                    color_bgra[off + 1] = xg;
                    color_bgra[off + 2] = xr;
                    color_bgra[off + 3] = 255;
                } else if xr != 0 || xg != 0 || xb != 0 {
                    color_bgra[off] = 255;
                    color_bgra[off + 1] = 255;
                    color_bgra[off + 2] = 255;
                    color_bgra[off + 3] = 210;
                } else {
                    color_bgra[off..off + 4].fill(0);
                }
            }
        }

        let _ = DeleteDC(mem_dc);

        // Swizzle BGRA -> RGBA
        let mut rgba = vec![0u8; pixel_bytes];
        for (src, dst) in color_bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = src[3];
        }

        let w = src_w as u32;
        let h = src_h as u32;
        if w > 96 || h > 96 {
            let max_dim = w.max(h) as f32;
            let scale = 64.0 / max_dim;
            let dw = ((w as f32 * scale).round() as u32).max(1);
            let dh = ((h as f32 * scale).round() as u32).max(1);
            return Some((dw, dh, downsample_rgba_bilinear(&rgba, w, h, dw, dh)));
        }

        Some((w, h, rgba))
    })();

    if !info.hbmColor.0.is_null() {
        let _ = DeleteObject(HGDIOBJ(info.hbmColor.0));
    }
    if !info.hbmMask.0.is_null() {
        let _ = DeleteObject(HGDIOBJ(info.hbmMask.0));
    }

    result
}

fn downsample_rgba_bilinear(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let mut dst = vec![0u8; (dw as usize) * (dh as usize) * 4];
    for dy in 0..dh {
        let sy_f = ((dy as f32 + 0.5) * sh as f32 / dh as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = sy_f.floor() as u32;
        let y1 = (y0 + 1).min(sh - 1);
        let fy = sy_f - y0 as f32;
        for dx in 0..dw {
            let sx_f =
                ((dx as f32 + 0.5) * sw as f32 / dw as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = sx_f.floor() as u32;
            let x1 = (x0 + 1).min(sw - 1);
            let fx = sx_f - x0 as f32;

            let p00 = ((y0 * sw + x0) * 4) as usize;
            let p10 = ((y0 * sw + x1) * 4) as usize;
            let p01 = ((y1 * sw + x0) * 4) as usize;
            let p11 = ((y1 * sw + x1) * 4) as usize;

            let w00 = (1.0 - fx) * (1.0 - fy);
            let w10 = fx * (1.0 - fy);
            let w01 = (1.0 - fx) * fy;
            let w11 = fx * fy;

            let a = src[p00 + 3] as f32 * w00
                + src[p10 + 3] as f32 * w10
                + src[p01 + 3] as f32 * w01
                + src[p11 + 3] as f32 * w11;

            let out = ((dy * dw + dx) * 4) as usize;
            if a > 0.5 {
                for ch in 0..3 {
                    let premul = (src[p00 + ch] as f32 * src[p00 + 3] as f32) * w00
                        + (src[p10 + ch] as f32 * src[p10 + 3] as f32) * w10
                        + (src[p01 + ch] as f32 * src[p01 + 3] as f32) * w01
                        + (src[p11 + ch] as f32 * src[p11 + 3] as f32) * w11;
                    dst[out + ch] = (premul / a).round().clamp(0.0, 255.0) as u8;
                }
            }
            dst[out + 3] = a.round().clamp(0.0, 255.0) as u8;
        }
    }
    dst
}

/// Focus a window (restoring if minimized), or minimize it if it is already the active foreground window.
pub fn focus_or_toggle_window(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    let h = HWND(hwnd as *mut c_void);
    unsafe {
        if !IsWindow(h).as_bool() {
            return;
        }
        if GetForegroundWindow() == h && !IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_MINIMIZE);
            return;
        }
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
    }
}

/// Gracefully request a window to close via `PostMessageW(WM_CLOSE)`.
pub fn close_window(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    let h = HWND(hwnd as *mut c_void);
    unsafe {
        if IsWindow(h).as_bool() {
            let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Launch an executable, shortcut, or shell alias via `ShellExecuteW`.
pub fn launch_exe(exe_path: &str) {
    let trimmed = exe_path.trim();
    if trimmed.is_empty() {
        return;
    }
    let wide = to_wide(trimmed);
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Open the Windows Start menu by synthesizing a `VK_LWIN` tap via `SendInput`.
pub fn open_windows_start_menu() {
    send_key_chord(&[VK_LWIN]);
}

/// Open Windows 11 Notification Center / Calendar (`Win+N`) via `SendInput`.
pub fn open_windows_action_center() {
    send_key_chord(&[VK_LWIN, VK_N]);
}

/// Open Windows 11 Quick Settings (`Win+A`) via `SendInput`.
pub fn open_windows_quick_settings() {
    send_key_chord(&[VK_LWIN, VK_A]);
}

fn send_key_chord(keys: &[VIRTUAL_KEY]) {
    if keys.is_empty() {
        return;
    }
    let mut inputs = Vec::with_capacity(keys.len() * 2);
    for &vk in keys {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    ..Default::default()
                },
            },
        });
    }
    for &vk in keys.iter().rev() {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: KEYEVENTF_KEYUP,
                    ..Default::default()
                },
            },
        });
    }
    unsafe {
        let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}
