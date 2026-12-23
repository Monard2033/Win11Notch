use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetTopWindow, GetWindow,
    GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed,
    SetForegroundWindow, SetWindowPos, ShowWindow, GWL_EXSTYLE, GW_HWNDNEXT, SWP_NOACTIVATE,
    SWP_NOZORDER, SW_MAXIMIZE, SW_RESTORE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

use crate::win32::dpi::{self, MonitorRect};
use crate::win32::from_wide_null;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapLayout {
    LeftHalf,
    RightHalf,
    CenterFocus,
    Maximize,
    NextMonitor,
}

/// Pure layout calculator mapping a monitor work area `(x, y, w, h)` to the snapped
/// visible frame `(x, y, w, h)`.
pub fn compute_snap_rect(layout: SnapLayout, work: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    let (wx, wy, ww, wh) = work;
    let ww = ww.max(1);
    let wh = wh.max(1);

    match layout {
        SnapLayout::LeftHalf => {
            let half_w = (ww / 2).max(1);
            (wx, wy, half_w, wh)
        }
        SnapLayout::RightHalf => {
            let half_w = (ww / 2).max(1);
            let right_w = (ww - half_w).max(1);
            (wx + half_w, wy, right_w, wh)
        }
        SnapLayout::CenterFocus => {
            let w = ((ww as f64 * 0.72).round() as i32).clamp(1, ww);
            let h = ((wh as f64 * 0.86).round() as i32).clamp(1, wh);
            let x = wx + (ww - w) / 2;
            let y = wy + (wh - h) / 2;
            (x, y, w, h)
        }
        SnapLayout::Maximize | SnapLayout::NextMonitor => (wx, wy, ww, wh),
    }
}

/// Snap the most recent valid non-NotchMonard normal window strictly inside the work area
/// of `target_monitor_key` (or move it to the next monitor for `SnapLayout::NextMonitor`).
/// Returns `true` if a window was found and repositioned.
pub fn snap_target_window(layout: SnapLayout, target_monitor_key: i64) -> bool {
    let monitors = dpi::all_monitors();
    if monitors.is_empty() {
        return false;
    }

    let Some(hwnd) = find_target_window(target_monitor_key) else {
        return false;
    };

    let target_mon = monitors
        .iter()
        .copied()
        .find(|m| dpi::monitor_key(m) == target_monitor_key)
        .unwrap_or_else(|| dpi::monitor_from_window(hwnd));

    match layout {
        SnapLayout::NextMonitor => snap_to_next_monitor(hwnd, &monitors),
        SnapLayout::Maximize => snap_maximize_on_monitor(hwnd, &target_mon),
        SnapLayout::LeftHalf | SnapLayout::RightHalf | SnapLayout::CenterFocus => {
            let work = work_tuple(&target_mon);
            let target_rect = compute_snap_rect(layout, work);
            unsafe {
                if IsZoomed(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let ok = set_visible_window_rect(hwnd, target_rect);
                let _ = SetForegroundWindow(hwnd);
                ok
            }
        }
    }
}

fn work_tuple(mon: &MonitorRect) -> (i32, i32, i32, i32) {
    (
        mon.work_left,
        mon.work_top,
        mon.work_width(),
        mon.work_height(),
    )
}

fn snap_maximize_on_monitor(hwnd: HWND, target_mon: &MonitorRect) -> bool {
    unsafe {
        let cur_mon = dpi::monitor_from_window(hwnd);
        let same_mon = dpi::monitor_key(&cur_mon) == dpi::monitor_key(target_mon);

        if !same_mon {
            if IsZoomed(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let work = work_tuple(target_mon);
            let staged = compute_snap_rect(SnapLayout::CenterFocus, work);
            let _ = set_visible_window_rect(hwnd, staged);
        }

        let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        let _ = SetForegroundWindow(hwnd);
        true
    }
}

fn snap_to_next_monitor(hwnd: HWND, monitors: &[MonitorRect]) -> bool {
    if monitors.len() < 2 {
        return false;
    }

    let cur_mon = dpi::monitor_from_window(hwnd);
    let cur_key = dpi::monitor_key(&cur_mon);
    let cur_idx = monitors
        .iter()
        .position(|m| dpi::monitor_key(m) == cur_key)
        .unwrap_or(0);
    let next_mon = monitors[(cur_idx + 1) % monitors.len()];

    unsafe {
        let was_maximized = IsZoomed(hwnd).as_bool();
        let cur_frame = visible_frame_rect(hwnd).unwrap_or(RECT {
            left: cur_mon.work_left,
            top: cur_mon.work_top,
            right: cur_mon.work_right,
            bottom: cur_mon.work_bottom,
        });

        if was_maximized {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }

        let src_w = cur_mon.work_width().max(1) as f64;
        let src_h = cur_mon.work_height().max(1) as f64;
        let dst_w = next_mon.work_width().max(1);
        let dst_h = next_mon.work_height().max(1);

        let target = if was_maximized {
            compute_snap_rect(SnapLayout::CenterFocus, work_tuple(&next_mon))
        } else {
            let rel_x = ((cur_frame.left - cur_mon.work_left) as f64 / src_w).clamp(0.0, 0.9);
            let rel_y = ((cur_frame.top - cur_mon.work_top) as f64 / src_h).clamp(0.0, 0.9);
            let rel_w =
                ((cur_frame.right - cur_frame.left).max(200) as f64 / src_w).clamp(0.15, 1.0);
            let rel_h =
                ((cur_frame.bottom - cur_frame.top).max(150) as f64 / src_h).clamp(0.15, 1.0);

            let new_w = ((dst_w as f64 * rel_w).round() as i32).clamp(200.min(dst_w), dst_w);
            let new_h = ((dst_h as f64 * rel_h).round() as i32).clamp(150.min(dst_h), dst_h);
            let max_x = next_mon.work_left + (dst_w - new_w);
            let max_y = next_mon.work_top + (dst_h - new_h);
            let new_x = (next_mon.work_left + (dst_w as f64 * rel_x).round() as i32)
                .clamp(next_mon.work_left, max_x);
            let new_y = (next_mon.work_top + (dst_h as f64 * rel_y).round() as i32)
                .clamp(next_mon.work_top, max_y);
            (new_x, new_y, new_w, new_h)
        };

        let ok = set_visible_window_rect(hwnd, target);
        if was_maximized {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        }
        let _ = SetForegroundWindow(hwnd);
        ok
    }
}

unsafe fn visible_frame_rect(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        &mut rect as *mut RECT as *mut c_void,
        size_of::<RECT>() as u32,
    )
    .is_ok()
    {
        return Some(rect);
    }
    if GetWindowRect(hwnd, &mut rect).is_ok() {
        Some(rect)
    } else {
        None
    }
}

unsafe fn set_visible_window_rect(hwnd: HWND, target: (i32, i32, i32, i32)) -> bool {
    let (tx, ty, tw, th) = target;

    // Compensate for Windows 10/11 invisible DWM resize borders so the visible frame
    // sits flush inside the monitor work area.
    let (dl, dt, dr, db) = {
        let mut win = RECT::default();
        let mut ext = RECT::default();
        if GetWindowRect(hwnd, &mut win).is_ok()
            && DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut ext as *mut RECT as *mut c_void,
                size_of::<RECT>() as u32,
            )
            .is_ok()
        {
            (
                (ext.left - win.left).clamp(0, 24),
                (ext.top - win.top).clamp(0, 24),
                (win.right - ext.right).clamp(0, 24),
                (win.bottom - ext.bottom).clamp(0, 24),
            )
        } else {
            (0, 0, 0, 0)
        }
    };

    SetWindowPos(
        hwnd,
        HWND::default(),
        tx - dl,
        ty - dt,
        (tw + dl + dr).max(1),
        (th + dt + db).max(1),
        SWP_NOZORDER | SWP_NOACTIVATE,
    )
    .is_ok()
}

fn find_target_window(target_monitor_key: i64) -> Option<HWND> {
    unsafe {
        let own_pid = GetCurrentProcessId();
        let desktop = GetDesktopWindow();
        let shell = GetShellWindow();

        // 1. Prefer current foreground window if it is a valid non-NotchMonard normal window.
        let fg = GetForegroundWindow();
        if is_valid_snap_window(fg, own_pid, desktop, shell) {
            return Some(fg);
        }

        // 2. Otherwise walk Z-order, preferring the topmost valid window on `target_monitor_key`.
        let mut first_any: Option<HWND> = None;
        let mut cur = GetTopWindow(HWND::default()).unwrap_or_default();
        let mut guard = 0usize;

        while !cur.0.is_null() && guard < 160 {
            guard += 1;
            if is_valid_snap_window(cur, own_pid, desktop, shell) {
                let mon = dpi::monitor_from_window(cur);
                if dpi::monitor_key(&mon) == target_monitor_key {
                    return Some(cur);
                }
                if first_any.is_none() {
                    first_any = Some(cur);
                }
            }
            cur = GetWindow(cur, GW_HWNDNEXT).unwrap_or_default();
        }

        first_any
    }
}

unsafe fn is_valid_snap_window(hwnd: HWND, own_pid: u32, desktop: HWND, shell: HWND) -> bool {
    if hwnd.0.is_null() || hwnd == desktop || hwnd == shell {
        return false;
    }
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
        return false;
    }

    let mut cloaked = 0u32;
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut c_void,
        size_of::<u32>() as u32,
    )
    .is_ok()
        && cloaked != 0
    {
        return false;
    }

    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || pid == own_pid {
        return false;
    }

    let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && (ex_style & WS_EX_APPWINDOW.0) == 0 {
        return false;
    }

    let mut class_buf = [0u16; 128];
    let len = GetClassNameW(hwnd, &mut class_buf);
    let class_name = if len > 0 {
        from_wide_null(&class_buf[..len as usize])
    } else {
        String::new()
    };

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
    ) {
        return false;
    }

    let mut rc = RECT::default();
    if GetWindowRect(hwnd, &mut rc).is_err() {
        return false;
    }
    (rc.right - rc.left) >= 80 && (rc.bottom - rc.top) >= 60
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_left_and_right_halves_inside_work_area() {
        // Simulated monitor with a 44px top docked taskbar and offset origin (1920, 0).
        let work = (1920, 44, 2560, 1396);
        let left = compute_snap_rect(SnapLayout::LeftHalf, work);
        let right = compute_snap_rect(SnapLayout::RightHalf, work);

        assert_eq!(left, (1920, 44, 1280, 1396));
        assert_eq!(right, (3200, 44, 1280, 1396));
        assert_eq!(left.0 + left.2, right.0);
        assert_eq!(left.2 + right.2, work.2);
    }

    #[test]
    fn computes_odd_width_halves_without_gap() {
        let work = (0, 40, 1365, 728);
        let left = compute_snap_rect(SnapLayout::LeftHalf, work);
        let right = compute_snap_rect(SnapLayout::RightHalf, work);

        assert_eq!(left.0, 0);
        assert_eq!(left.0 + left.2, right.0);
        assert_eq!(left.2 + right.2, 1365);
    }

    #[test]
    fn computes_center_focus_and_maximize() {
        let work = (0, 48, 1920, 1032);
        let center = compute_snap_rect(SnapLayout::CenterFocus, work);
        assert!(center.0 > work.0);
        assert!(center.1 > work.1);
        assert!(center.0 + center.2 <= work.0 + work.2);
        assert!(center.1 + center.3 <= work.1 + work.3);

        // Symmetric margins within 1px rounding
        let left_margin = center.0 - work.0;
        let right_margin = (work.0 + work.2) - (center.0 + center.2);
        assert!((left_margin - right_margin).abs() <= 1);

        let max_rect = compute_snap_rect(SnapLayout::Maximize, work);
        assert_eq!(max_rect, work);
    }
}
