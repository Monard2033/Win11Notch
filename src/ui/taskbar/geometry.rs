use std::ffi::c_void;

use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use crate::config::{AppConfig, IslandShape, TaskbarLayout, TaskbarPosition};
use crate::win32::dpi::{self, MonitorRect};

use super::{DisplayApp, RectF, SNAP_THRESHOLD_PX, TOOLTIP_MARGIN_H, TOOLTIP_MARGIN_V};

#[inline]
pub(super) fn horiz_bar_h(cfg: &AppConfig) -> f32 {
    cfg.taskbar_horizontal_height.clamp(35, 100) as f32
}

#[inline]
pub(super) fn vert_bar_w(cfg: &AppConfig) -> f32 {
    cfg.taskbar_vertical_width.clamp(36, 100) as f32
}

#[derive(Debug, Clone, Copy)]
pub(super) struct HorizDockMetrics {
    pub(super) pad_x: f32,
    pub(super) grip_w: f32,
    pub(super) rot_w: f32,
    pub(super) btn_sz: f32,
    pub(super) slot_sz: f32,
    pub(super) slot_pitch: f32,
    pub(super) bell_w: f32,
    pub(super) clock_w: f32,
    pub(super) metrics_w: f32,
    pub(super) media_max_w: f32,
    pub(super) strip_w: f32,
}

impl HorizDockMetrics {
    pub(super) fn from_height(cfg: &AppConfig, bar_h: f32) -> Self {
        let detached = cfg.taskbar_position == TaskbarPosition::Detached;
        let t = ((bar_h - 35.0) / 65.0).clamp(0.0, 1.0);
        let pad_x = if !detached && cfg.taskbar_style == IslandShape::Notch {
            16.0 + t * 8.0
        } else {
            10.0 + t * 8.0
        };
        let slot_sz = (bar_h - 5.0).clamp(28.0, 82.0);
        let btn_sz = (bar_h - 7.0).clamp(26.0, 62.0);
        let clock_w = if bar_h >= 40.0 {
            // 2-line stacked Time / Date pill with +30% larger typography
            96.0 + t * 46.0
        } else {
            // 1-line "HH:MM · DD Mon" pill needs >=118px to avoid ellipsis
            118.0 + t * 20.0
        };
        Self {
            pad_x,
            grip_w: 16.0 + t * 6.0,
            rot_w: btn_sz.min(48.0),
            btn_sz,
            slot_sz,
            slot_pitch: slot_sz + (3.0 + t * 5.0),
            bell_w: btn_sz,
            clock_w,
            metrics_w: 116.0 + t * 46.0,
            media_max_w: 136.0 + t * 56.0,
            strip_w: 14.0 + t * 4.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct VertDockMetrics {
    pub(super) pad_y: f32,
    pub(super) grip_h: f32,
    pub(super) rot_h: f32,
    pub(super) start_sz: f32,
    pub(super) btn_sz: f32,
    pub(super) slot_sz: f32,
    pub(super) slot_pitch: f32,
    pub(super) clock_w: f32,
    pub(super) clock_h: f32,
    pub(super) met_w: f32,
    pub(super) met_h: f32,
    pub(super) strip_h: f32,
}

impl VertDockMetrics {
    pub(super) fn from_width(cfg: &AppConfig, bar_w: f32) -> Self {
        let detached = cfg.taskbar_position == TaskbarPosition::Detached;
        let t = ((bar_w - 36.0) / 64.0).clamp(0.0, 1.0);
        let pad_y = if !detached && cfg.taskbar_style == IslandShape::Notch {
            14.0 + t * 6.0
        } else {
            10.0 + t * 4.0
        };
        let slot_sz = (bar_w - 8.0 - t * 8.0).clamp(28.0, 80.0);
        let start_sz = (slot_sz * 0.92).clamp(26.0, 72.0);
        let btn_sz = (bar_w * 0.60).clamp(24.0, 56.0);
        let clock_w = (bar_w - 6.0).clamp(30.0, 88.0);
        let clock_h = if bar_w < 50.0 {
            34.0
        } else {
            38.0 + t * 18.0
        };
        let met_w = (bar_w - 6.0).clamp(30.0, 88.0);
        let met_h = if bar_w < 50.0 {
            32.0
        } else {
            36.0 + t * 14.0
        };
        Self {
            pad_y,
            grip_h: 14.0 + t * 6.0,
            rot_h: btn_sz.min(44.0),
            start_sz,
            btn_sz,
            slot_sz,
            slot_pitch: slot_sz + (3.0 + t * 5.0),
            clock_w,
            clock_h,
            met_w,
            met_h,
            strip_h: 14.0 + t * 4.0,
        }
    }
}

pub(super) fn taskbar_res_scale() -> f32 {
    let mon = dpi::primary_monitor();
    ((mon.height() as f32 / 1080.0) * 0.95).clamp(0.95, 1.45)
}

pub(super) fn work_area_drifted(
    pos: TaskbarPosition,
    thickness: i32,
    mon_left: i32,
    mon_top: i32,
    windows_tray_hidden: bool,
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
        TaskbarPosition::Top => {
            let target = mon_top + thickness;
            rc_work.top < target - 2 || (windows_tray_hidden && rc_work.top > target + 2)
        }
        TaskbarPosition::Bottom => {
            let target = mon.bottom - thickness;
            rc_work.bottom > target + 2 || (windows_tray_hidden && rc_work.bottom < target - 2)
        }
        TaskbarPosition::Left => {
            let target = mon_left + thickness;
            rc_work.left < target - 2 || (windows_tray_hidden && rc_work.left > target + 2)
        }
        TaskbarPosition::Right => {
            let target = mon.right - thickness;
            rc_work.right > target + 2 || (windows_tray_hidden && rc_work.right < target - 2)
        }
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
    let custom_h = horiz_bar_h(cfg);
    let custom_w = vert_bar_w(cfg);

    match cfg.taskbar_position {
        TaskbarPosition::Top => {
            let is_split = cfg.taskbar_layout == TaskbarLayout::Split;
            let margin_x = if is_split { (6.0 * s).round() as i32 } else { 0 };
            let margin_y = if is_split { 1 } else { 0 };
            let w = (primary.width() - margin_x * 2).max(480) as u32;
            let bar_h = dyn_bar_h.max(custom_h);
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
            let bar_h = dyn_bar_h.max(custom_h);
            let desired_w =
                estimate_horizontal_dock_width(cfg, apps.len(), media_has_session, false, bar_h);
            let max_w = (primary.width() - if is_notch { 0 } else { 16 }).max(480) as f32;
            let bar_w = desired_w.min(max_w);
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
            let bar_w = custom_w;
            let desired_h =
                estimate_vertical_dock_height(cfg, apps.len(), media_has_session, false, bar_w);
            let max_h = (primary.height() - if is_notch { 0 } else { 16 }).max(320) as f32;
            let bar_h = desired_h.min(max_h);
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
            let bar_w = custom_w;
            let desired_h =
                estimate_vertical_dock_height(cfg, apps.len(), media_has_session, false, bar_w);
            let max_h = (primary.height() - if is_notch { 0 } else { 16 }).max(320) as f32;
            let bar_h = desired_h.min(max_h);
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
                let bar_w = custom_w;
                let desired_h =
                    estimate_vertical_dock_height(cfg, apps.len(), media_has_session, true, bar_w);
                let max_h = (mon.height() - 40).max(300) as f32;
                let bar_h = desired_h.min(max_h);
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
                let bar_h = custom_h;
                let desired_w =
                    estimate_horizontal_dock_width(cfg, apps.len(), media_has_session, true, bar_h);
                let max_w = (mon.width() - 40).max(400) as f32;
                let bar_w = desired_w.min(max_w);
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
    bar_h: f32,
) -> f32 {
    let m = HorizDockMetrics::from_height(cfg, bar_h);
    let mut w = m.pad_x * 2.0;
    w += m.grip_w + 4.0;
    if detached {
        w += m.rot_w + 4.0;
    }
    w += m.btn_sz + 6.0; // start button + gap
    w += 9.0; // divider + gap
    let shown_apps = app_count.clamp(1, 14) as f32;
    w += shown_apps * m.slot_pitch;
    w += 10.0; // gap before right widgets
    if cfg.taskbar_show_media && media_has_session {
        w += m.media_max_w + 6.0;
    }
    if cfg.taskbar_show_metrics {
        w += m.metrics_w + 6.0;
    }
    w += (m.btn_sz + 4.0) * 3.0; // volume, dock, settings
    w += m.clock_w + 6.0; // clock + date
    w += m.bell_w + 4.0; // notification bell
    if cfg.taskbar_show_desktop_btn {
        w += m.strip_w + 8.0;
    }
    w
}

pub(super) fn estimate_vertical_dock_height(
    cfg: &AppConfig,
    app_count: usize,
    media_has_session: bool,
    detached: bool,
    bar_w: f32,
) -> f32 {
    let m = VertDockMetrics::from_width(cfg, bar_w);
    let mut h = m.pad_y * 2.0;
    h += m.grip_h + 4.0;
    if detached {
        h += m.rot_h + 4.0;
    }
    h += m.start_sz + 5.0; // start + gap
    h += 8.0; // sep
    let shown_apps = app_count.clamp(1, 12) as f32;
    h += shown_apps * m.slot_pitch;
    h += 10.0; // gap
    if cfg.taskbar_show_media && media_has_session {
        h += m.btn_sz + 4.0;
    }
    if cfg.taskbar_show_metrics {
        h += m.met_h + 4.0;
    }
    h += (m.btn_sz + 4.0) * 3.0; // volume, dock, settings
    h += m.clock_h + 4.0; // clock/date
    h += m.btn_sz + 4.0; // bell
    if cfg.taskbar_show_desktop_btn {
        h += m.strip_h + 8.0;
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
