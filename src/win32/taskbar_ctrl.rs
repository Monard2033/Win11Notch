use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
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
    GCLP_HICONSM, GWL_EXSTYLE, GW_OWNER, HICON, HWND_BROADCAST, ICONINFO, ICON_BIG, ICON_SMALL,
    ICON_SMALL2, SMTO_ABORTIFHUNG, SPI_GETWORKAREA, SPI_SETWORKAREA, SWP_ASYNCWINDOWPOS,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOWNA,
    SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_CLOSE, WM_GETICON, WM_SETTINGCHANGE,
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

fn set_work_area(rc: &mut RECT) {
    unsafe {
        if SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some(rc as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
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
        if has_tray_rect {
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
        } else if new_rc.bottom < mon.bottom - 4 {
            new_rc.bottom = mon.bottom;
            changed = true;
        }

        if changed {
            set_work_area(&mut new_rc);
            (original, Some(new_rc))
        } else {
            (original, None)
        }
    }
}

fn restore_windows_taskbar_and_state(original: Option<RECT>, reclaimed: Option<RECT>) {
    apply_windows_taskbar_visibility(true);

    // Restore only the edges we reclaimed, keeping any other reservation intact.
    if let (Some(orig), Some(rec)) = (original, reclaimed) {
        if let Some(mut cur) = get_work_area() {
            if rec.left != orig.left {
                cur.left = orig.left;
            }
            if rec.top != orig.top {
                cur.top = orig.top;
            }
            if rec.right != orig.right {
                cur.right = orig.right;
            }
            if rec.bottom != orig.bottom {
                cur.bottom = orig.bottom;
            }
            set_work_area(&mut cur);
        }
    }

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
}

/// Make sure `SPI_GETWORKAREA` honors our docked edge (and reclaims the native
/// taskbar's strip when it is hidden), then push already-maximized windows that
/// overlap the reserved edge back inside the work area without stealing focus.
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
            if rc_work.top < monitor.top + thickness {
                rc_work.top = monitor.top + thickness;
                changed = true;
            }
        }
        TaskbarPosition::Bottom => {
            if rc_work.bottom > monitor.bottom - thickness {
                rc_work.bottom = monitor.bottom - thickness;
                changed = true;
            }
        }
        TaskbarPosition::Left => {
            if rc_work.left < monitor.left + thickness {
                rc_work.left = monitor.left + thickness;
                changed = true;
            }
        }
        TaskbarPosition::Right => {
            if rc_work.right > monitor.right - thickness {
                rc_work.right = monitor.right - thickness;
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
        set_work_area(&mut rc_work);
    }

    if edge == TaskbarPosition::Detached {
        return;
    }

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
        if !overlaps {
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
        work: get_work_area().unwrap_or(rc_work),
        monitor: RECT {
            left: monitor.left,
            top: monitor.top,
            right: monitor.right,
            bottom: monitor.bottom,
        },
    };
    unsafe {
        let _ = EnumWindows(Some(clamp_proc), LPARAM(&ctx as *const ClampContext as isize));
    }
}

/// Optional Windows AppBar space-reservation guard (`SHAppBarMessage`) for reserving
/// screen work area on `Top`, `Bottom`, `Left`, or `Right` monitor edges.
pub struct AppBarGuard {
    hwnd: HWND,
    callback_msg: u32,
    registered: bool,
}

impl AppBarGuard {
    pub fn new(hwnd: HWND, callback_msg: u32) -> Self {
        Self {
            hwnd,
            callback_msg,
            registered: false,
        }
    }

    pub fn is_registered(&self) -> bool {
        self.registered
    }

    /// Reserve work area on the specified docked edge, or release if `TaskbarPosition::Detached`.
    /// Returns the final accepted screen `RECT` if reserved.
    pub fn reserve(
        &mut self,
        edge: TaskbarPosition,
        thickness: i32,
        monitor: &MonitorRect,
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

/// Convert an `HICON` into a crisp 32x32 straight-alpha RGBA8 buffer via `GetIconInfo` + `GetDIBits`.
unsafe fn hicon_to_rgba32(hicon: HICON) -> Option<(u32, u32, Vec<u8>)> {
    const ICON_SIZE: i32 = 32;

    let mut info = ICONINFO::default();
    if GetIconInfo(hicon, &mut info).is_err() {
        return None;
    }

    let result = (|| -> Option<(u32, u32, Vec<u8>)> {
        let screen_dc = GetDC(HWND::default());
        let mem_dc = CreateCompatibleDC(screen_dc);
        ReleaseDC(HWND::default(), screen_dc);
        if mem_dc.0.is_null() {
            return None;
        }

        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: ICON_SIZE,
            biHeight: -ICON_SIZE, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        let pixel_bytes = (ICON_SIZE * ICON_SIZE * 4) as usize;
        let mut color_bgra = vec![0u8; pixel_bytes];

        let got_color = if !info.hbmColor.0.is_null() {
            GetDIBits(
                mem_dc,
                info.hbmColor,
                0,
                ICON_SIZE as u32,
                Some(color_bgra.as_mut_ptr() as *mut c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            ) != 0
        } else {
            false
        };

        if !got_color {
            let _ = DeleteDC(mem_dc);
            return None;
        }

        // Check whether the color bitmap actually carries an alpha channel.
        let has_alpha = color_bgra.chunks_exact(4).any(|px| px[3] != 0);

        if !has_alpha && !info.hbmMask.0.is_null() {
            let mut mask_bgra = vec![0u8; pixel_bytes];
            let got_mask = GetDIBits(
                mem_dc,
                info.hbmMask,
                0,
                ICON_SIZE as u32,
                Some(mask_bgra.as_mut_ptr() as *mut c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            ) != 0;
            if got_mask {
                for (c, m) in color_bgra
                    .chunks_exact_mut(4)
                    .zip(mask_bgra.chunks_exact(4))
                {
                    // In Win32 icon masks, black (0) = opaque, white (255) = transparent
                    c[3] = if m[0] == 0 { 255 } else { 0 };
                }
            } else {
                for c in color_bgra.chunks_exact_mut(4) {
                    c[3] = 255;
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

        Some((ICON_SIZE as u32, ICON_SIZE as u32, rgba))
    })();

    if !info.hbmColor.0.is_null() {
        let _ = DeleteObject(HGDIOBJ(info.hbmColor.0));
    }
    if !info.hbmMask.0.is_null() {
        let _ = DeleteObject(HGDIOBJ(info.hbmMask.0));
    }

    result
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
