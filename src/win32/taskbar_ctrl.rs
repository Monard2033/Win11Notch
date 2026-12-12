use std::collections::HashMap;
use std::collections::HashSet;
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
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId, OpenProcess,
    QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, IsWindowEnabled, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_A, VK_LWIN, VK_N,
};
use windows::Win32::UI::Shell::{
    ExtractIconExW, SHAppBarMessage, SHGetFileInfoW, ShellExecuteW, ABE_BOTTOM, ABE_LEFT,
    ABE_RIGHT, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA, SHFILEINFOW,
    SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, DestroyIcon, EnumWindows, FindWindowExW,
    FindWindowW, GetClassLongPtrW, GetClassNameW, GetForegroundWindow, GetIconInfo, GetWindow,
    GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, PostMessageW,
    SendMessageTimeoutW, SendNotifyMessageW, SetForegroundWindow, SetWindowPos, ShowWindow,
    SwitchToThisWindow, SystemParametersInfoW, ASFW_ANY, GCLP_HICON, GCLP_HICONSM, GWL_EXSTYLE,
    GW_HWNDPREV, GW_OWNER, HICON, HWND_BROADCAST,
    HWND_TOPMOST, ICONINFO, ICON_BIG, ICON_SMALL, ICON_SMALL2, SMTO_ABORTIFHUNG, SPI_GETWORKAREA,
    SPI_SETWORKAREA, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOWNA,
    SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_CLOSE, WM_GETICON, WM_SETTINGCHANGE,
    WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use crate::config::TaskbarPosition;
use crate::state::{BackgroundApp, RunningApp};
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

/// At most one replace-mode `WM_SETTINGCHANGE(SPI_SETWORKAREA)` broadcast per 5s.
fn work_area_broadcast_allowed() -> bool {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let Ok(mut last) = LAST.lock() else {
        return false;
    };
    let ok = last
        .map(|t| t.elapsed() >= std::time::Duration::from_secs(5))
        .unwrap_or(true);
    if ok {
        *last = Some(std::time::Instant::now());
    }
    ok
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
        // Hidden secondary taskbars keep their Explorer AppBar reservation alive;
        // drop those dead strips so no empty space remains on secondary displays.
        for hwnd in secondary_tray_windows() {
            if IsWindowVisible(hwnd).as_bool() {
                continue;
            }
            let mut abd = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: hwnd,
                ..Default::default()
            };
            let _ = SHAppBarMessage(ABM_REMOVE, &mut abd);
        }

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

/// All secondary (non-primary) native taskbar windows.
fn secondary_tray_windows() -> Vec<HWND> {
    let mut out = Vec::new();
    let mut prev = HWND::default();
    loop {
        match unsafe {
            FindWindowExW(
                HWND::default(),
                prev,
                w!("Shell_SecondaryTrayWnd"),
                PCWSTR::null(),
            )
        } {
            Ok(sec) if !sec.0.is_null() => {
                out.push(sec);
                prev = sec;
            }
            _ => break,
        }
    }
    out
}

/// When the native taskbar is replaced/hidden, Explorer keeps its AppBar
/// registration alive on secondary displays. That dead reservation pushes our
/// own docked bar (and the monitor work area) below an empty strip, leaving a
/// visible wallpaper gap under the taskbar. Drop the hidden tray's AppBar entry
/// so our reservation can sit flush against the monitor edge.
pub fn reclaim_hidden_secondary_appbars(monitor: &MonitorRect) {
    for hwnd in secondary_tray_windows() {
        if unsafe { IsWindowVisible(hwnd).as_bool() } {
            continue;
        }
        let tray_mon = crate::win32::dpi::monitor_from_window(hwnd);
        if tray_mon.left != monitor.left || tray_mon.top != monitor.top {
            continue;
        }
        let mut abd = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            ..Default::default()
        };
        unsafe {
            let _ = SHAppBarMessage(ABM_REMOVE, &mut abd);
        }
    }
}

/// Re-register the native secondary taskbars' AppBar reservations that were
/// dropped by [`reclaim_hidden_secondary_appbars`], restoring their work area
/// strips when the native taskbar is shown again.
/// Drop AppBar registrations owned by our own docked bars. Called before the
/// native taskbar is restored so Explorer does not have to stack/shrink the
/// native secondary bar into whatever strip is left.
fn release_own_taskbar_appbars() {
    unsafe {
        let mut prev = HWND::default();
        loop {
            match FindWindowExW(
                HWND::default(),
                prev,
                w!("NotchMonardTaskbarClass"),
                PCWSTR::null(),
            ) {
                Ok(bar) if !bar.0.is_null() => {
                    prev = bar;
                    let mut abd = APPBARDATA {
                        cbSize: size_of::<APPBARDATA>() as u32,
                        hWnd: bar,
                        ..Default::default()
                    };
                    let _ = SHAppBarMessage(ABM_REMOVE, &mut abd);
                }
                _ => break,
            }
        }
    }
}

fn restore_secondary_tray_appbars() {
    release_own_taskbar_appbars();
    for hwnd in secondary_tray_windows() {
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rc) }.is_err() {
            continue;
        }
        if rc.right <= rc.left || rc.bottom <= rc.top {
            continue;
        }
        let tray_mon = crate::win32::dpi::monitor_from_window(hwnd);
        let u_edge = if rc.top <= tray_mon.top + 4 {
            ABE_TOP
        } else if rc.bottom >= tray_mon.bottom - 4 {
            ABE_BOTTOM
        } else if rc.left <= tray_mon.left + 4 {
            ABE_LEFT
        } else {
            ABE_RIGHT
        };
        let mut abd = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            uCallbackMessage: 0,
            uEdge: u_edge,
            rc,
            ..Default::default()
        };
        unsafe {
            let _ = SHAppBarMessage(ABM_NEW, &mut abd);
            abd.rc = rc;
            let _ = SHAppBarMessage(ABM_SETPOS, &mut abd);
        }
    }
    // Ask Explorer to recompute the per-monitor work areas now that the native
    // taskbar reservations exist again.
    unsafe {
        let _ = SendNotifyMessageW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(SPI_SETWORKAREA.0 as usize),
            LPARAM(0),
        );
    }
}

/// Clamp already-maximized windows on a display to the strip left free by our
/// docked bar. Windows only honors third-party AppBar work-area reservations on
/// the primary monitor, so on secondary displays the maximized windows have to
/// be nudged below/next to the bar manually.
pub fn clamp_maximized_around_bar(pos: TaskbarPosition, mon: &MonitorRect, bar: RECT) {
    let work = match pos {
        TaskbarPosition::Top => RECT {
            left: mon.left,
            top: bar.bottom,
            right: mon.right,
            bottom: mon.bottom,
        },
        TaskbarPosition::Bottom => RECT {
            left: mon.left,
            top: mon.top,
            right: mon.right,
            bottom: bar.top,
        },
        TaskbarPosition::Left => RECT {
            left: bar.right,
            top: mon.top,
            right: mon.right,
            bottom: mon.bottom,
        },
        TaskbarPosition::Right => RECT {
            left: mon.left,
            top: mon.top,
            right: bar.left,
            bottom: mon.bottom,
        },
        TaskbarPosition::Detached => return,
    };
    clamp_maximized_windows_to_work(work, mon, true);
}

/// Self-heal the native secondary taskbars after switching back to "Windows
/// Only": Explorer can shrink/reposition a secondary bar into the strip our own
/// docked bar used to reserve (leaving a thin black line at the top). When the
/// native taskbar is visible, restore its full strip and AppBar registration.
pub fn repair_native_taskbar_layout() {
    unsafe {
        let Ok(primary) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) else {
            return;
        };
        if primary.0.is_null() || !IsWindowVisible(primary).as_bool() {
            return;
        }
        let mut pr = RECT::default();
        if GetWindowRect(primary, &mut pr).is_err() {
            return;
        }
        let pmon = crate::win32::dpi::monitor_from_window(primary);
        if pr.right <= pr.left || pr.bottom <= pr.top {
            return;
        }
        let horizontal = (pr.right - pr.left) > (pr.bottom - pr.top) * 4;
        let primary_bottom = pr.bottom >= pmon.bottom - 8;
        let primary_left = !horizontal && pr.left <= pmon.left + 8;
        for hwnd in secondary_tray_windows() {
            if !IsWindowVisible(hwnd).as_bool() {
                continue;
            }
            let mon = crate::win32::dpi::monitor_from_window(hwnd);
            let dpi_ratio = mon.dpi as f32 / pmon.dpi.max(1) as f32;
            let expected = if horizontal {
                let th = (((pr.bottom - pr.top) as f32) * dpi_ratio)
                    .round()
                    .max(24.0) as i32;
                if primary_bottom {
                    RECT {
                        left: mon.left,
                        top: mon.bottom - th,
                        right: mon.right,
                        bottom: mon.bottom,
                    }
                } else {
                    RECT {
                        left: mon.left,
                        top: mon.top,
                        right: mon.right,
                        bottom: mon.top + th,
                    }
                }
            } else {
                let tw = (((pr.right - pr.left) as f32) * dpi_ratio)
                    .round()
                    .max(24.0) as i32;
                if primary_left {
                    RECT {
                        left: mon.left,
                        top: mon.top,
                        right: mon.left + tw,
                        bottom: mon.bottom,
                    }
                } else {
                    RECT {
                        left: mon.right - tw,
                        top: mon.top,
                        right: mon.right,
                        bottom: mon.bottom,
                    }
                }
            };
            let mut wr = RECT::default();
            if GetWindowRect(hwnd, &mut wr).is_err() {
                continue;
            }
            let matches = (wr.left - expected.left).abs() <= 2
                && (wr.top - expected.top).abs() <= 2
                && (wr.right - expected.right).abs() <= 2
                && (wr.bottom - expected.bottom).abs() <= 2;
            if matches {
                continue;
            }
            let _ = ShowWindow(hwnd, SW_SHOWNA);
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                expected.left,
                expected.top,
                expected.right - expected.left,
                expected.bottom - expected.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let u_edge = if horizontal {
                if primary_bottom {
                    ABE_BOTTOM
                } else {
                    ABE_TOP
                }
            } else if primary_left {
                ABE_LEFT
            } else {
                ABE_RIGHT
            };
            let mut abd = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                hWnd: hwnd,
                uEdge: u_edge,
                rc: expected,
                ..Default::default()
            };
            let _ = SHAppBarMessage(ABM_NEW, &mut abd);
            abd.rc = expected;
            let _ = SHAppBarMessage(ABM_SETPOS, &mut abd);
        }
    }
}

fn restore_windows_taskbar_and_state(original: Option<RECT>, _reclaimed: Option<RECT>) {
    apply_windows_taskbar_visibility(true);
    // Rebuild the per-monitor work-area reservations we reclaimed while the
    // native taskbar was hidden/replaced.
    restore_secondary_tray_appbars();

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

fn rect_eq(a: RECT, b: RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

/// Per-window clamp bookkeeping: (work area, frame we saw, last attempt, attempts).
type ClampHist = HashMap<isize, (RECT, RECT, std::time::Instant, u8)>;

fn clamp_history() -> &'static Mutex<ClampHist> {
    static HIST: OnceLock<Mutex<ClampHist>> = OnceLock::new();
    HIST.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Max re-tries for a maximized window that keeps (or puts back) its frame
/// inside the reserved strip, e.g. custom-frame apps like AnyDesk that compute
/// their own maximized rect from a cached work area.
const CLAMP_MAX_RETRIES: u8 = 3;
const CLAMP_RETRY_AFTER: std::time::Duration = std::time::Duration::from_millis(1500);
const CLAMP_BUDGET_RESET: std::time::Duration = std::time::Duration::from_secs(30);

/// Re-clamp maximized windows on `monitor` to the live work area. Cheap enough
/// for a ~500ms watchdog: windows already in place are skipped before any call.
pub fn clamp_maximized_to_current_work(monitor: &MonitorRect, fit_exact: bool) {
    if let Some(work) = crate::win32::dpi::monitor_work_area(monitor) {
        clamp_maximized_windows_to_work(work, monitor, fit_exact);
    }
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

        // Never repeatedly call SetWindowPos on a maximized window (such as Brave / Chromium /
        // Electron) that snaps its own custom frame bounds back by a few pixels — doing so every
        // 400ms immediately dismisses autofill dropdowns and context menus!
        // Exception: a window that really intrudes into the reserved strip (more than a
        // rounding pixel) gets a few spaced-out retries instead of being exempted forever.
        let key = hwnd.0 as isize;
        let now = std::time::Instant::now();
        if let Ok(mut hist) = clamp_history().lock() {
            let mut attempts = 0u8;
            if let Some(&(prev_work, prev_frame, at, n)) = hist.get(&key) {
                if rect_eq(prev_work, w) && rect_eq(prev_frame, frame) {
                    let real_intrusion = frame.top < w.top - 2
                        || frame.left < w.left - 2
                        || frame.bottom > w.bottom + 2
                        || frame.right > w.right + 2;
                    let budget_left = n < CLAMP_MAX_RETRIES || at.elapsed() >= CLAMP_BUDGET_RESET;
                    if !(real_intrusion && budget_left && at.elapsed() >= CLAMP_RETRY_AFTER) {
                        return BOOL(1);
                    }
                    attempts = if at.elapsed() >= CLAMP_BUDGET_RESET { 0 } else { n };
                }
            }
            if hist.len() > 128 {
                hist.clear();
            }
            hist.insert(key, (w, frame, now, attempts.saturating_add(1)));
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
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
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
    // Per-monitor: SPI_SETWORKAREA sets the work area of whichever display
    // contains the rect, so the same exact path serves secondary displays.
    let Some(mut rc_work) = crate::win32::dpi::monitor_work_area(monitor) else {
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
        // Apps that cache the work area (custom-frame apps like AnyDesk) only
        // re-read it on WM_SETTINGCHANGE. In replace mode we used to skip the
        // broadcast entirely, so they kept Explorer's stale 48px strip.
        // Rate-limited so an Explorer rewrite can never turn into a broadcast storm.
        let broadcast = !windows_tray_hidden || work_area_broadcast_allowed();
        set_work_area(&mut rc_work, broadcast);
    }

    if edge == TaskbarPosition::Detached {
        return;
    }

    let final_work = crate::win32::dpi::monitor_work_area(monitor).unwrap_or(rc_work);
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
        reclaim_hidden_tray: bool,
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

        // Explorer keeps the hidden native secondary taskbar's AppBar entry alive;
        // drop it so our own reservation is not pushed below the dead strip.
        if reclaim_hidden_tray {
            reclaim_hidden_secondary_appbars(monitor);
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
            let displaced_inward = match edge {
                TaskbarPosition::Top => abd.rc.top > monitor.top + 4,
                TaskbarPosition::Bottom => abd.rc.bottom < monitor.bottom - 4,
                TaskbarPosition::Left => abd.rc.left > monitor.left + 4,
                TaskbarPosition::Right => abd.rc.right < monitor.right - 4,
                TaskbarPosition::Detached => false,
            };

            if replace_windows_taskbar && displaced_inward {
                self.remove();
                self.direct_workarea = true;
                return Some(RECT {
                    left: monitor.left,
                    top: monitor.top,
                    right: monitor.right,
                    bottom: monitor.bottom,
                });
            }

            // In "Both" mode when the native Windows taskbar is ALSO docked on this exact
            // same edge (e.g. native Top taskbar + Win11Notch Top bar), ABM_QUERYPOS pushes
            // our rect inward past the native taskbar. Reserve ONLY the extra thickness beyond
            // what the native taskbar already claims — never double-stack another 50px strip!
            if !replace_windows_taskbar && displaced_inward {
                let extra = match edge {
                    TaskbarPosition::Top => (monitor.top + thickness) - abd.rc.top,
                    TaskbarPosition::Bottom => abd.rc.bottom - (monitor.bottom - thickness),
                    TaskbarPosition::Left => (monitor.left + thickness) - abd.rc.left,
                    TaskbarPosition::Right => abd.rc.right - (monitor.right - thickness),
                    TaskbarPosition::Detached => 0,
                };
                if extra <= 2 {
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
                match u_edge {
                    ABE_TOP => abd.rc.bottom = abd.rc.top + extra,
                    ABE_BOTTOM => abd.rc.top = abd.rc.bottom - extra,
                    ABE_LEFT => abd.rc.right = abd.rc.left + extra,
                    ABE_RIGHT => abd.rc.left = abd.rc.right - extra,
                    _ => {}
                }
                SHAppBarMessage(ABM_SETPOS, &mut abd);
                return Some(abd.rc);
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

// ---------------------------------------------------------------------------
// Background / tray apps
// ---------------------------------------------------------------------------

struct BgContext {
    own_pid: u32,
    best: HashMap<u32, BackgroundApp>,
    score: HashMap<u32, i32>,
}

fn window_title(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 1];
    let written = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if written <= 0 {
        String::new()
    } else {
        from_wide_null(&buf[..written as usize])
    }
}

fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len > 0 {
        from_wide_null(&buf[..len as usize])
    } else {
        String::new()
    }
}

/// Turn an executable stem into a readable label ("DSATray" -> "DSATray").
fn pretty_exe_name(stem: &str) -> String {
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn looks_like_placeholder_title(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    title.is_empty()
        || lower.contains("tray")
        || lower.contains("hidden")
        || lower.contains("messagewindow")
        || lower.contains("notif")
        || lower.contains("qtray")
        || lower.ends_with("_wnd")
        || lower == "mainwindow"
}

/// Utility/helper executables that own tray plumbing but are not user-facing
/// background apps (they would otherwise duplicate the parent app's icon).
fn is_background_helper(file_name: &str) -> bool {
    const HELPER_MARKERS: [&str; 8] = [
        "helper",
        "service",
        "agent",
        "framework",
        "notification",
        "nvcontainer",
        "nvs",
        "update",
    ];
    HELPER_MARKERS.iter().any(|m| file_name.contains(m))
}

/// Enumerate tray/background applications: processes that keep a notification-area
/// style helper window (tray/notify windows) without a normal taskbar button.
/// Icons come from the app's window/exe so no privileged tray internals are touched.
pub fn enumerate_background_apps() -> Vec<BackgroundApp> {
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut BgContext);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == ctx.own_pid {
            return BOOL(1);
        }
        let class = window_class(hwnd);
        let class_lower = class.to_ascii_lowercase();
        // Never surface shell/IME/tooltip plumbing.
        const IGNORE: [&str; 26] = [
            "tooltips_class32",
            "msctfime",
            "ime",
            ".net-broadcasteventwindow",
            "gdi+ hook window class",
            "oleddewndclass",
            "chrome_widgetwin_0",
            "windows.ui.",
            "systemtray_",
            "progman",
            "workerw",
            "shell_traywnd",
            "shell_secondarytraywnd",
            "notifyiconoverflowwindow",
            "toplevelwindowforoverflowxamlisland",
            "traynotifywnd",
            "traydummysearchcontrol",
            "applicationframehost",
            "windowsforms10.window.0.app",
            "temp_d3d_window",
            "msctfime ui",
            "dwm",
            "ms_webcheckmonitor",
            "miracastconnectionwindow",
            "start",
            "rebarwindow32",
        ];
        if IGNORE.iter().any(|needle| class_lower.contains(needle)) {
            return BOOL(1);
        }

        let title = window_title(hwnd);
        let haystack = format!("{} {}", class_lower, title.to_ascii_lowercase());
        if !(haystack.contains("tray") || haystack.contains("notif")) {
            return BOOL(1);
        }

        // Score the most representative window for this process.
        let visible = IsWindowVisible(hwnd).as_bool();
        let mut score = 0;
        if visible {
            score += 4;
        }
        if !title.trim().is_empty() {
            score += 3;
        }
        if class_lower.contains("tray") {
            score += 2;
        }
        let prev = ctx.score.get(&pid).copied().unwrap_or(i32::MIN);
        if score <= prev {
            return BOOL(1);
        }

        if let Some(existing) = ctx.best.get_mut(&pid) {
            if !looks_like_placeholder_title(&title) {
                existing.name = title.clone();
            }
            existing.hwnd = hwnd.0 as isize;
            existing.icon_rgba = get_cached_window_icon(hwnd, &existing.exe_path);
            ctx.score.insert(pid, score);
            return BOOL(1);
        }

        let exe_path = query_process_exe_path(pid).unwrap_or_default();
        // Skip Windows plumbing (svchost, runtime helpers, shell hosts).
        let lower_path = exe_path.to_ascii_lowercase();
        let file_name = Path::new(&exe_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if lower_path.is_empty()
            || lower_path.contains("\\windows\\system32\\")
            || lower_path.contains("\\windows\\syswow64\\")
            || file_name == "explorer.exe"
            || is_background_helper(&file_name)
        {
            return BOOL(1);
        }
        let stem = Path::new(&exe_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("App");
        let name = if looks_like_placeholder_title(&title) {
            pretty_exe_name(stem)
        } else {
            title.clone()
        };
        let icon_rgba = get_cached_window_icon(hwnd, &exe_path);
        ctx.score.insert(pid, score);
        ctx.best.insert(
            pid,
            BackgroundApp {
                pid,
                name,
                exe_path,
                hwnd: hwnd.0 as isize,
                icon_rgba,
            },
        );
        BOOL(1)
    }

    let mut ctx = unsafe {
        BgContext {
            own_pid: GetCurrentProcessId(),
            best: HashMap::new(),
            score: HashMap::new(),
        }
    };
    unsafe {
        let ptr = &mut ctx as *mut BgContext;
        let _ = EnumWindows(Some(enum_proc), LPARAM(ptr as isize));
    }

    let mut apps: Vec<BackgroundApp> = ctx.best.into_values().collect();

    // Always include NotchMonard itself (it owns a tray icon while the app runs).
    if let Ok(exe) = std::env::current_exe() {
        let exe_path = exe.to_string_lossy().to_string();
        let icon = get_cached_window_icon(HWND::default(), &exe_path);
        apps.push(BackgroundApp {
            pid: unsafe { GetCurrentProcessId() },
            name: "Win11Notch".to_string(),
            exe_path,
            hwnd: 0,
            icon_rgba: icon,
        });
    }

    apps.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut seen_exes: HashSet<String> = HashSet::new();
    apps.retain(|a| {
        let name = a.name.to_ascii_lowercase();
        let exe = a.exe_path.to_ascii_lowercase();
        if seen_names.contains(&name) || seen_exes.contains(&exe) {
            return false;
        }
        seen_names.insert(name);
        seen_exes.insert(exe);
        true
    });
    apps.truncate(15);
    apps
}

/// Pick the most useful real top-level application window of `pid` so a
/// background-app click can restore it to the foreground, ignoring tiny/hidden
/// tray message-sink and tool windows.
pub fn find_app_window(pid: u32) -> Option<isize> {
    struct FindCtx {
        pid: u32,
        best_score: i32,
        best: isize,
    }
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut FindCtx);
        let mut p = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut p));
        if p != ctx.pid {
            return BOOL(1);
        }
        let class = window_class(hwnd).to_ascii_lowercase();
        if class.starts_with("tooltips")
            || class.contains("msctf")
            || class == "ime"
            || class.contains("gdi+ hook")
            || class.contains(".net-broadcasteventwindow")
            || class.contains("tray")
            || class.contains("notif")
            || class.contains("hidden")
        {
            return BOOL(1);
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOOLWINDOW.0) != 0 {
            return BOOL(1);
        }
        // Only windows the app itself is showing (visible or minimized). Never
        // un-hide a hidden window: it is either an internal helper or a main
        // window the toolkit only repaints when the app shows it itself.
        if !IsWindowVisible(hwnd).as_bool() {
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
        // Owned by a visible window = a dialog/popup. WPF/WinForms main windows
        // with ShowInTaskbar=false are owned by an invisible parking window.
        let owner = GetWindow(hwnd, GW_OWNER).unwrap_or_default();
        if !owner.0.is_null() && IsWindowVisible(owner).as_bool() {
            return BOOL(1);
        }
        let minimized = IsIconic(hwnd).as_bool();
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return BOOL(1);
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if !minimized && (width <= 100 || height <= 80) {
            return BOOL(1);
        }
        // A real main window has a caption; untitled visible windows are toolkit
        // helpers (e.g. Qt's ThemeChangeObserverWindow).
        let title_len = GetWindowTextLengthW(hwnd);
        if title_len == 0 || class.contains("observer") {
            return BOOL(1);
        }
        let mut score = 100;
        if title_len > 0 {
            score += 10;
        }
        if score > ctx.best_score {
            ctx.best_score = score;
            ctx.best = hwnd.0 as isize;
        }
        BOOL(1)
    }
    let mut ctx = FindCtx {
        pid,
        best_score: -1,
        best: 0,
    };
    unsafe {
        let ptr = &mut ctx as *mut FindCtx;
        let _ = EnumWindows(Some(enum_proc), LPARAM(ptr as isize));
    }
    if ctx.best != 0 {
        Some(ctx.best)
    } else {
        None
    }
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
            monitor_key: crate::win32::dpi::monitor_key(&crate::win32::dpi::monitor_from_window(
                hwnd,
            )),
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

        // 4. Shell icon fallback: handles packed/exotic executables where
        // ExtractIconExW cannot resolve the RT_GROUP_ICON directly.
        if !exe_path.is_empty() {
            let wide = to_wide(exe_path);
            let mut info = SHFILEINFOW::default();
            let ok = SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                FILE_ATTRIBUTE_NORMAL,
                Some(&mut info as *mut SHFILEINFOW),
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            );
            if ok != 0 && !info.hIcon.0.is_null() {
                let rgba = hicon_to_rgba32(info.hIcon);
                let _ = DestroyIcon(info.hIcon);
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

/// Restoring and attaching thread input so `WS_EX_NOACTIVATE` / `MA_NOACTIVATE`
/// on the Notch bar never blocks bringing `hwnd` to the foreground.
///
/// A hidden window is never made visible: hidden windows are toolkit helpers
/// (Qt's `ThemeChangeObserverWindow` showed up as a blank white window) or main
/// windows that only their own app can show correctly (WPF paints nothing).
/// Use `activate_background_app` for apps that live in the tray.
pub fn focus_hwnd_force(hwnd: HWND) {
    unsafe {
        if !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let fg = GetForegroundWindow();
        let fg_thread = if !fg.is_invalid() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let cur_thread = GetCurrentThreadId();
        let target_thread = GetWindowThreadProcessId(hwnd, None);
        let attached_fg = fg_thread != 0
            && fg_thread != cur_thread
            && AttachThreadInput(cur_thread, fg_thread, true).as_bool();
        let attached_target = target_thread != 0
            && target_thread != cur_thread
            && target_thread != fg_thread
            && AttachThreadInput(cur_thread, target_thread, true).as_bool();
        SwitchToThisWindow(hwnd, true);
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached_target {
            let _ = AttachThreadInput(cur_thread, target_thread, false);
        }
        if attached_fg {
            let _ = AttachThreadInput(cur_thread, fg_thread, false);
        }
        if !IsZoomed(hwnd).as_bool() {
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_ok() {
                let mon = primary_monitor();
                let is_fullscreen = rect.left <= mon.left
                    && rect.top <= mon.top
                    && rect.right >= mon.right
                    && rect.bottom >= mon.bottom;
                // Keep restored windows' title bars out of the reserved strip.
                // Uses the live work area (DPI-aware) instead of a fixed 46px.
                let cx = (rect.left + rect.right) / 2;
                let on_primary = cx >= mon.left && cx < mon.right;
                let top_limit = get_work_area()
                    .map(|w| w.top)
                    .filter(|t| *t > mon.top && *t < mon.top + (mon.bottom - mon.top) / 4)
                    .unwrap_or(mon.top);
                if !is_fullscreen && on_primary && rect.top < top_limit {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND::default(),
                        rect.left,
                        top_limit,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }
}

/// Activate a background app's real application window (unhiding, restoring, and
/// attaching thread input so `MA_NOACTIVATE` on the Notch bar never blocks
/// activation), or launch `exe_path` for tray-only single-instance apps.
pub fn activate_background_app(pid: u32, exe_path: &str) {
    if let Some(h) = find_app_window(pid) {
        let hwnd = HWND(h as *mut c_void);
        if unsafe { IsWindow(hwnd).as_bool() } {
            focus_hwnd_force(hwnd);
            return;
        }
    }
    // The app lives only in the tray. Launch it again, as the Start menu would:
    // single-instance apps (Telegram, Viber, Discord, Steam...) hand the request
    // to the running instance, which shows its own window with its own code
    // (some keep the hidden window DWM-cloaked, which no outside call can undo).
    // Packaged (Store) apps must be launched through their AppUserModelID.
    if let Some(aumid) = process_app_user_model_id(pid) {
        launch_exe(&format!("shell:AppsFolder\\{aumid}"));
        return;
    }
    if !exe_path.trim().is_empty() {
        launch_exe_in_dir(exe_path);
    }
}

/// AppUserModelID of a packaged (MSIX / Store) process, `None` for desktop apps.
fn process_app_user_model_id(pid: u32) -> Option<String> {
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut len = 512u32;
        let mut buf = vec![0u16; len as usize];
        let rc = GetApplicationUserModelId(handle, &mut len, PWSTR(buf.as_mut_ptr()));
        let _ = CloseHandle(handle);
        if rc.is_err() || len == 0 {
            return None;
        }
        let text = from_wide_null(&buf[..(len as usize).min(buf.len())]);
        (!text.trim().is_empty()).then_some(text)
    }
}

/// Launch an executable with its own folder as the working directory (tray
/// apps often resolve resources relative to it).
fn launch_exe_in_dir(exe_path: &str) {
    let trimmed = exe_path.trim();
    let dir = Path::new(trimmed)
        .parent()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (file_w, dir_w) = (to_wide(trimmed), to_wide(&dir));
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(file_w.as_ptr()),
            PCWSTR::null(),
            if dir.is_empty() { PCWSTR::null() } else { PCWSTR(dir_w.as_ptr()) },
            SW_SHOWNORMAL,
        );
    }
}

/// Open Windows Explorer highlighting the executable for a background app.
pub fn open_file_location(exe_path: &str) {
    let trimmed = exe_path.trim();
    if trimmed.is_empty() {
        return;
    }
    let args = super::to_wide(&format!("/select,\"{trimmed}\""));
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            w!("open"),
            w!("explorer.exe"),
            PCWSTR(args.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Terminate a specific background app process by `pid` (never terminating ourselves).
pub fn quit_background_app(pid: u32) -> bool {
    unsafe {
        if pid == 0 || pid == GetCurrentProcessId() {
            return false;
        }
        let Ok(handle) = OpenProcess(PROCESS_TERMINATE, false, pid) else {
            return false;
        };
        let ok = TerminateProcess(handle, 0).is_ok();
        let _ = CloseHandle(handle);
        ok
    }
}

/// Return `Some(tray_hwnd)` if a visible native Windows taskbar (`Shell_TrayWnd` or
/// `Shell_SecondaryTrayWnd`) is currently stacked above `taskbar_hwnd` in Z-order AND
/// actually overlaps `taskbar_hwnd`'s screen rectangle (same monitor).
pub fn is_occluded_by_native_tray(taskbar_hwnd: HWND) -> Option<HWND> {
    if taskbar_hwnd.0.is_null() {
        return None;
    }
    unsafe {
        let mut my_rc = RECT::default();
        if GetWindowRect(taskbar_hwnd, &mut my_rc).is_err() {
            return None;
        }
        let mut cur = GetWindow(taskbar_hwnd, GW_HWNDPREV).unwrap_or_default();
        let mut guard = 0usize;
        while !cur.0.is_null() && guard < 48 {
            guard += 1;
            if IsWindowVisible(cur).as_bool() {
                let cls = window_class(cur);
                if cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" {
                    let mut tray_rc = RECT::default();
                    if GetWindowRect(cur, &mut tray_rc).is_ok()
                        && tray_rc.left < my_rc.right
                        && tray_rc.right > my_rc.left
                        && tray_rc.top < my_rc.bottom
                        && tray_rc.bottom > my_rc.top
                    {
                        return Some(cur);
                    }
                }
            }
            cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
        }
    }
    None
}

/// Raise `taskbar_hwnd` above the native Windows taskbar (`Shell_TrayWnd` /
/// `Shell_SecondaryTrayWnd`), and when docked at the top, keep every visible
/// `NotchMonard_IslandWindow` strictly above the Top Bar across all monitors.
pub fn raise_taskbar_above_native_tray(taskbar_hwnd: HWND, keep_islands_above: bool) {
    if taskbar_hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            taskbar_hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        if keep_islands_above {
            let mut island = HWND::default();
            for _ in 0..8 {
                island = FindWindowExW(
                    HWND::default(),
                    island,
                    w!("NotchMonard_IslandWindow"),
                    PCWSTR::null(),
                )
                .unwrap_or_default();
                if island.0.is_null() {
                    break;
                }
                if IsWindowVisible(island).as_bool() {
                    let _ = SetWindowPos(
                        island,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }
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

/// Close the foreground shell flyout with Escape (Notification Center closes on
/// Escape; activation is left with whatever the flyout handed it to).
pub fn close_flyout_with_escape() {
    if foreground_is_shell_flyout() {
        send_key_chord(&[windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE]);
    }
}

/// Window classes of Windows shell light-dismiss flyouts (Quick Settings /
/// Wi-Fi list, Notification Center + calendar, Start, input switcher, tray overflow).
const SHELL_FLYOUT_CLASSES: &[&str] = &[
    "ControlCenterWindow",
    "Windows.UI.Core.CoreWindow",
    "XamlExplorerHostIslandWindow",
    "Shell_InputSwitchTopLevelWindow",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
];

fn class_name_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Current foreground window handle (as `isize`, 0 if none).
pub fn foreground_hwnd() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

/// True when the foreground window is a shell flyout.
pub fn foreground_is_shell_flyout() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return false;
    }
    let cls = class_name_of(fg);
    SHELL_FLYOUT_CLASSES.iter().any(|c| *c == cls)
}

/// Close an open shell flyout by giving activation back to the window that
/// was active before it opened (or the desktop). Flyouts light-dismiss on
/// deactivation; Escape would only navigate back inside Quick Settings.
/// Our bar is WS_EX_NOACTIVATE, so clicks on it never deactivate the flyout.
pub fn dismiss_shell_flyout(restore_to: isize) {
    if !foreground_is_shell_flyout() {
        return;
    }
    let mut target = HWND(restore_to as *mut c_void);
    let usable = !target.0.is_null()
        && unsafe { IsWindow(target).as_bool() && IsWindowVisible(target).as_bool() }
        && !SHELL_FLYOUT_CLASSES.iter().any(|c| *c == class_name_of(target));
    if !usable {
        target = unsafe { windows::Win32::UI::WindowsAndMessaging::GetShellWindow() };
    }
    if !target.0.is_null() {
        focus_hwnd_force(target);
    }
}

/// Shell icon (32px) for any path the shell understands: `.exe`, `.lnk`,
/// documents and folders. Used for Start menu tiles and recent files.
pub fn extract_path_icon_rgba(path: &str) -> Option<(u32, u32, Vec<u8>)> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() > 6 && trimmed[..6].eq_ignore_ascii_case("shell:") {
        return extract_shell_item_icon_rgba(trimmed);
    }
    let wide = to_wide(trimmed);
    unsafe {
        let mut info = SHFILEINFOW::default();
        let ok = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info as *mut SHFILEINFOW),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ok == 0 || info.hIcon.0.is_null() {
            return None;
        }
        let rgba = hicon_to_rgba32(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        rgba
    }
}

/// Icon of a shell namespace item such as `shell:AppsFolder\<AUMID>`
/// (Store / packaged apps have no file path, so resolve a PIDL first).
fn extract_shell_item_icon_rgba(parsing_name: &str) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{SHParseDisplayName, SHGFI_PIDL};
    let wide = to_wide(parsing_name);
    unsafe {
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        if SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None).is_err()
            || pidl.is_null()
        {
            return None;
        }
        let mut info = SHFILEINFOW::default();
        let ok = SHGetFileInfoW(
            PCWSTR(pidl as *const u16),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info as *mut SHFILEINFOW),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_PIDL | SHGFI_ICON | SHGFI_LARGEICON,
        );
        windows::Win32::System::Com::CoTaskMemFree(Some(pidl as *const c_void));
        if ok == 0 || info.hIcon.0.is_null() {
            return None;
        }
        let rgba = hicon_to_rgba32(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        rgba
    }
}

/// Every app in the shell's "All apps" view (`shell:AppsFolder`), as
/// `(display name, launchable path)`. Unlike the Start Menu `.lnk` scan this
/// includes Microsoft Store / packaged apps (Calculator, Photos, WhatsApp...).
/// Must run on a thread with COM initialized.
pub fn enumerate_apps_folder() -> Vec<(String, String)> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Com::{CoTaskMemFree, IBindCtx};
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, SHGetKnownFolderItem,
        KF_FLAG_DEFAULT, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    };
    let mut out = Vec::new();
    unsafe {
        let Ok(folder) =
            SHGetKnownFolderItem::<_, IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, HANDLE::default())
        else {
            return out;
        };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None::<&IBindCtx>, &BHID_EnumItems) else {
            return out;
        };
        for _ in 0..4000 {
            let mut batch: [Option<IShellItem>; 1] = [None];
            let mut fetched = 0u32;
            if items.Next(&mut batch, Some(&mut fetched)).is_err() || fetched == 0 {
                break;
            }
            let Some(item) = batch[0].take() else {
                break;
            };
            let take = |sigdn| -> Option<String> {
                let p = item.GetDisplayName(sigdn).ok()?;
                let text = p.to_string().ok();
                CoTaskMemFree(Some(p.0 as *const c_void));
                text
            };
            if let (Some(name), Some(parsing)) = (take(SIGDN_NORMALDISPLAY), take(SIGDN_PARENTRELATIVEPARSING)) {
                out.push((name, format!("shell:AppsFolder\\{parsing}")));
            }
        }
    }
    out
}

/// Generic shell icon for a file *type* (by name/extension only, no disk access
/// and no shortcut-arrow overlay), e.g. `report.docx` -> Word document icon.
pub fn extract_file_type_icon_rgba(file_name: &str) -> Option<(u32, u32, Vec<u8>)> {
    let wide = to_wide(file_name.trim());
    unsafe {
        let mut info = SHFILEINFOW::default();
        let ok = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info as *mut SHFILEINFOW),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        );
        if ok == 0 || info.hIcon.0.is_null() {
            return None;
        }
        let rgba = hicon_to_rgba32(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        rgba
    }
}
/// Open a shell URI / protocol (e.g. `ms-availablenetworks:`, `ms-settings:...`).
pub fn open_shell_uri(uri: &str) {
    let wide: Vec<u16> = uri.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Open the native Windows 11 Settings app (`ms-settings:` protocol).
pub fn open_windows_settings() {
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:"),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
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

#[cfg(test)]
mod background_apps_live {
    #[test]
    #[ignore]
    fn list() {
        for a in super::enumerate_background_apps() {
            let aumid = super::process_app_user_model_id(a.pid);
            let win = super::find_app_window(a.pid);
            eprintln!("{} | pid {} | {} | aumid {:?} | window {:?}", a.name, a.pid, a.exe_path, aumid, win);
        }
    }
}
