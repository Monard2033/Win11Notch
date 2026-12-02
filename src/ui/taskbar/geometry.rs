use std::ffi::c_void;

use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use crate::config::{AppConfig, IslandShape, TaskbarLayout, TaskbarPosition};
use crate::win32::dpi::{self, MonitorRect};

use super::{
    BOTTOM_BAR_H, DisplayApp, RectF, SIDE_BAR_W, SNAP_THRESHOLD_PX, TOOLTIP_MARGIN_H,
    TOOLTIP_MARGIN_V, TOP_BAR_H,
};

pub(super) fn taskbar_res_scale() -> f32 {
    let mon = dpi::primary_monitor();
    ((mon.height() as f32 / 1080.0) * 0.95).clamp(0.95, 1.45)
}

pub(super) fn work_area_drifted(
    pos: TaskbarPosition,
    thickness: i32,
    mon_left: i32,
    mon_top: i32,
) -> bool {
    let mut rc_work = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut rc_work as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    if !ok {
        return false;
    }
    let mon = dpi::primary_monitor();
    match pos {
        TaskbarPosition::Top => rc_work.top < mon_top + thickness - 2,
        TaskbarPosition::Bottom => rc_work.bottom > mon.bottom - thickness + 2,
        TaskbarPosition::Left => rc_work.left < mon_left + thickness - 2,
        TaskbarPosition::Right => rc_work.right > mon.right - thickness + 2,
        TaskbarPosition::Detached => false,
    }
}

pub(super) fn compute_window_geometry(
    cfg: &AppConfig,
    apps: &[DisplayApp],
    media_has_session: bool,
    is_dragging: bool,
    dyn_bar_h: f32,
) -> (i32, i32, u32, u32, RectF, bool) {
    let primary = dpi::primary_monitor();
    let s = taskbar_res_scale();
    let is_notch = cfg.taskbar_style == IslandShape::Notch;

    match cfg.taskbar_position {
        TaskbarPosition::Top => {
            let is_split = cfg.taskbar_layout == TaskbarLayout::Split;
            let margin_x = if is_split || !is_notch { (6.0 * s).round() as i32 } else { 0 };
            let margin_y = if !is_notch { (4.0 * s).round() as i32 } else { 0 };
            let w = (primary.width() - margin_x * 2).max(480) as u32;
            let bar_h = dyn_bar_h.max(TOP_BAR_H);
            let h = (bar_h + TOOLTIP_MARGIN_V * s).ceil() as u32;
            (
                primary.left + margin_x,
                primary.top + margin_y,
                w,
                h,
                RectF::new(0.0, 0.0, w as f32, bar_h),
                false,
            )
        }
        TaskbarPosition::Bottom => {
            let desired_w =
                estimate_horizontal_dock_width(cfg, apps.len(), media_has_session, false) * s;
            let max_w = (primary.width() - if is_notch { 0 } else { 16 }).max(480) as f32;
            let bar_w = desired_w.min(max_w);
            let bar_h = dyn_bar_h.max(BOTTOM_BAR_H);
            let win_w = bar_w.ceil() as u32;
            let margin_v = TOOLTIP_MARGIN_V * s;
            let win_h = (bar_h + margin_v).ceil() as u32;
            let edge_gap = if is_notch { 0 } else { (6.0 * s).round() as i32 };
            let x = primary.left + (primary.width() - win_w as i32) / 2;
            let y = primary.bottom - win_h as i32 - edge_gap;
            (
                x,
                y,
                win_w,
                win_h,
                RectF::new(0.0, margin_v, bar_w, bar_h),
                false,
            )
        }
        TaskbarPosition::Left => {
            let margin_h = (TOOLTIP_MARGIN_H * s).ceil();
            let desired_h =
                estimate_vertical_dock_height(cfg, apps.len(), media_has_session, false) * s;
            let max_h = (primary.height() - if is_notch { 0 } else { 16 }).max(320) as f32;
            let bar_h = desired_h.min(max_h);
            let bar_w = SIDE_BAR_W * s;
            let win_w = (bar_w + margin_h).ceil() as u32;
            let win_h = bar_h.ceil() as u32;
            let edge_gap = if is_notch { 0 } else { (6.0 * s).round() as i32 };
            let x = primary.left + edge_gap;
            let y = primary.top + (primary.height() - win_h as i32) / 2;
            (
                x,
                y,
                win_w,
                win_h,
                RectF::new(0.0, 0.0, bar_w, bar_h),
                true,
            )
        }
        TaskbarPosition::Right => {
            let margin_h_px = (TOOLTIP_MARGIN_H * s).ceil() as i32;
            let margin_h = margin_h_px as f32;
            let desired_h =
                estimate_vertical_dock_height(cfg, apps.len(), media_has_session, false) * s;
            let max_h = (primary.height() - if is_notch { 0 } else { 16 }).max(320) as f32;
            let bar_h = desired_h.min(max_h);
            let bar_w = SIDE_BAR_W * s;
            let win_w = (bar_w + margin_h).ceil() as u32;
            let win_h = bar_h.ceil() as u32;
            let edge_gap = if is_notch { 0 } else { (6.0 * s).round() as i32 };
            let x = primary.right - win_w as i32 - edge_gap;
            let y = primary.top + (primary.height() - win_h as i32) / 2;
            (
                x,
                y,
                win_w,
                win_h,
                RectF::new(margin_h, 0.0, bar_w, bar_h),
                true,
            )
        }
        TaskbarPosition::Detached => {
            let mon = dpi::monitor_from_point(cfg.taskbar_detached_x, cfg.taskbar_detached_y);
            if cfg.taskbar_detached_vertical {
                let margin_h_px = (TOOLTIP_MARGIN_H * s).ceil() as i32;
                let margin_h = margin_h_px as f32;
                let desired_h =
                    estimate_vertical_dock_height(cfg, apps.len(), media_has_session, true) * s;
                let max_h = (mon.height() - 40).max(300) as f32;
                let bar_h = desired_h.min(max_h);
                let bar_w = SIDE_BAR_W * s;
                let win_w = (bar_w + margin_h).ceil() as u32;
                let win_h = bar_h.ceil() as u32;
                let (x, y) = if is_dragging {
                    (cfg.taskbar_detached_x, cfg.taskbar_detached_y)
                } else {
                    (
                        cfg.taskbar_detached_x
                            .clamp(mon.left + 4, (mon.right - bar_w as i32 - 4).max(mon.left + 4)),
                        cfg.taskbar_detached_y
                            .clamp(mon.top + 4, (mon.bottom - win_h as i32 - 4).max(mon.top + 4)),
                    )
                };
                let on_right_half = x + (bar_w as i32) / 2 > (mon.left + mon.right) / 2;
                let (win_x, bar_x) = if on_right_half {
                    (x - margin_h_px, margin_h)
                } else {
                    (x, 0.0)
                };
                (
                    win_x,
                    y,
                    win_w,
                    win_h,
                    RectF::new(bar_x, 0.0, bar_w, bar_h),
                    true,
                )
            } else {
                let desired_w =
                    estimate_horizontal_dock_width(cfg, apps.len(), media_has_session, true);
                let max_w = (mon.width() - 40).max(400) as f32;
                let bar_w = desired_w.min(max_w);
                let bar_h = BOTTOM_BAR_H;
                let win_w = bar_w.ceil() as u32;
                let win_h = (bar_h + TOOLTIP_MARGIN_V).ceil() as u32;
                let (x, y) = if is_dragging {
                    (cfg.taskbar_detached_x, cfg.taskbar_detached_y)
                } else {
                    (
                        cfg.taskbar_detached_x
                            .clamp(mon.left + 4, (mon.right - win_w as i32 - 4).max(mon.left + 4)),
                        cfg.taskbar_detached_y
                            .clamp(mon.top + 4, (mon.bottom - bar_h as i32 - 4).max(mon.top + 4)),
                    )
                };
                (
                    x,
                    y,
                    win_w,
                    win_h,
                    RectF::new(0.0, 0.0, bar_w, bar_h),
                    false,
                )
            }
        }
    }
}

pub(super) fn estimate_horizontal_dock_width(
    cfg: &AppConfig,
    app_count: usize,
    media_has_session: bool,
    detached: bool,
) -> f32 {
    let mut w = 24.0; // outer padding
    w += 20.0; // drag grip
    if detached {
        w += 28.0; // rotate button
    }
    w += 34.0; // start button
    w += 10.0; // sep
    let shown_apps = app_count.clamp(1, 14) as f32;
    w += shown_apps * 36.0;
    w += 12.0; // sep
    if cfg.taskbar_show_media && media_has_session {
        w += 136.0;
    }
    if cfg.taskbar_show_metrics {
        w += 110.0;
    }
    w += 30.0; // volume
    w += 30.0; // dock toggle
    w += 30.0; // settings
    w += 92.0; // clock + date
    w += 32.0; // bell
    w
}

pub(super) fn estimate_vertical_dock_height(
    cfg: &AppConfig,
    app_count: usize,
    media_has_session: bool,
    detached: bool,
) -> f32 {
    let mut h = 26.0;
    h += 20.0; // drag grip
    if detached {
        h += 28.0; // rotate button
    }
    h += 35.0; // start
    h += 7.0; // sep
    let shown_apps = app_count.clamp(1, 12) as f32;
    h += shown_apps * 37.0;
    h += 10.0; // gap
    if cfg.taskbar_show_media && media_has_session {
        h += 32.0;
    }
    if cfg.taskbar_show_metrics {
        h += 44.0;
    }
    h += 30.0; // volume
    h += 30.0; // dock toggle
    h += 30.0; // settings
    h += 48.0; // clock/date
    h += 32.0; // bell
    if cfg.taskbar_show_desktop_btn {
        h += 22.0;
    }
    h
}

pub(super) fn detect_edge_snap(cx: i32, cy: i32, mon: &MonitorRect) -> Option<TaskbarPosition> {
    let d_top = (cy - mon.top).abs();
    let d_bottom = (mon.bottom - cy).abs();
    let d_left = (cx - mon.left).abs();
    let d_right = (mon.right - cx).abs();

    let min_d = d_top.min(d_bottom).min(d_left).min(d_right);
    if min_d > SNAP_THRESHOLD_PX {
        return None;
    }
    if min_d == d_top {
        Some(TaskbarPosition::Top)
    } else if min_d == d_bottom {
        Some(TaskbarPosition::Bottom)
    } else if min_d == d_left {
        Some(TaskbarPosition::Left)
    } else {
        Some(TaskbarPosition::Right)
    }
}

pub(super) fn bar_corner_radius(cfg: &AppConfig, max_r: f32) -> f32 {
    let pct = (cfg.corner_percent as f32 / 100.0).clamp(0.0, 1.0);
    let s = taskbar_res_scale();
    (4.0 + pct * (10.0 * s - 4.0)).clamp(4.0, max_r)
}
