use std::sync::atomic::{AtomicU32, Ordering};

use crate::config::{AppConfig, IslandShape, TaskbarLayout, TaskbarPosition};
use crate::win32::dpi::{self, MonitorRect};

use super::{DisplayApp, RectF, SNAP_THRESHOLD_PX, TOOLTIP_MARGIN_H, TOOLTIP_MARGIN_V};

#[inline]
pub(super) fn horiz_bar_h(cfg: &AppConfig) -> f32 {
    cfg.taskbar_horizontal_height.clamp(35, 60) as f32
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
        let clock_h = if bar_w < 50.0 { 34.0 } else { 38.0 + t * 18.0 };
        let met_w = (bar_w - 6.0).clamp(30.0, 88.0);
        let met_h = if bar_w < 50.0 { 32.0 } else { 36.0 + t * 14.0 };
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

/// Render scale for the Taskbar instance that is currently drawing.
/// The UI is single-threaded, so each instance publishes its own display scale
/// right before `draw()` and all `taskbar_res_scale()` callers pick it up.
static ACTIVE_RENDER_SCALE_BITS: AtomicU32 = AtomicU32::new(0);
/// DPI scale of the display currently being rendered (1.0 at 96 DPI, 1.25 at 120).
/// Kept separate from the resolution render scale so rounded corners keep the
/// same apparent size on every monitor instead of growing with resolution.
static ACTIVE_DPI_SCALE_BITS: AtomicU32 = AtomicU32::new(0);

pub(super) fn set_active_render_scale(scale: f32) {
    ACTIVE_RENDER_SCALE_BITS.store(scale.to_bits(), Ordering::Relaxed);
}

pub(super) fn set_active_dpi_scale(scale: f32) {
    ACTIVE_DPI_SCALE_BITS.store(scale.to_bits(), Ordering::Relaxed);
}

pub(super) fn taskbar_dpi_scale() -> f32 {
    let bits = ACTIVE_DPI_SCALE_BITS.load(Ordering::Relaxed);
    if bits == 0 {
        (dpi::primary_monitor().dpi as f32 / 96.0).clamp(0.85, 2.0)
    } else {
        f32::from_bits(bits)
    }
}

/// Per-display layout scale. True DPI awareness: physical sizes grow exactly
/// with the monitor DPI, so the dock, clock, icons and flyouts look identical
/// on a 1080p@100% and a 2K@125% display. Resolution is intentionally not
/// part of the formula - mixing it in made the same UI render smaller on
/// high-DPI screens.
pub(super) fn taskbar_res_scale_for(mon: &MonitorRect) -> f32 {
    (mon.dpi as f32 / 96.0).clamp(0.85, 2.0)
}

pub(super) fn taskbar_res_scale() -> f32 {
    let bits = ACTIVE_RENDER_SCALE_BITS.load(Ordering::Relaxed);
    if bits == 0 {
        taskbar_res_scale_for(&dpi::primary_monitor())
    } else {
        f32::from_bits(bits)
    }
}

/// Background-app icon grid: 5 columns, up to 3 rows.
pub(super) const APPS_PANEL_COLS: usize = 5;
pub(super) const APPS_PANEL_MAX: usize = 15;
pub(super) const APPS_PANEL_CELL: f32 = 40.0;
pub(super) const APPS_PANEL_GAP: f32 = 6.0;

/// Whether the expandable "Background apps" panel is supported for the dock edge.
pub(super) fn apps_panel_supported(cfg: &AppConfig) -> bool {
    match cfg.taskbar_position {
        TaskbarPosition::Top | TaskbarPosition::Bottom => true,
        TaskbarPosition::Detached => !cfg.taskbar_detached_vertical,
        TaskbarPosition::Left | TaskbarPosition::Right => false,
    }
}

pub(super) fn apps_panel_width(s: f32) -> f32 {
    (24.0
        + APPS_PANEL_COLS as f32 * APPS_PANEL_CELL
        + (APPS_PANEL_COLS as f32 - 1.0) * APPS_PANEL_GAP)
        * s
}

/// Rows needed by the background-app icon grid.
pub(super) fn apps_panel_rows(count: usize) -> usize {
    let count = count.clamp(1, APPS_PANEL_MAX);
    (count + APPS_PANEL_COLS - 1) / APPS_PANEL_COLS
}

/// Height of the background-apps panel: header + icon grid + settings shortcut.
pub(super) fn apps_panel_height(count: usize, s: f32) -> f32 {
    let rows = apps_panel_rows(count);
    let grid_h = rows as f32 * APPS_PANEL_CELL + (rows as f32 - 1.0) * APPS_PANEL_GAP;
    // 12 pad + 20 header + 8 gap + grid + 10 gap + 34 settings + 12 pad
    (96.0 + grid_h) * s
}

pub(super) fn work_area_drifted(
    pos: TaskbarPosition,
    thickness: i32,
    mon: &MonitorRect,
    windows_tray_hidden: bool,
) -> bool {
    let Some(rc_work) = dpi::monitor_work_area(mon) else {
        return false;
    };
    let mut top_target = mon.top + thickness;
    let mut bottom_target = mon.bottom - thickness;
    let mut left_target = mon.left + thickness;
    let mut right_target = mon.right - thickness;
    // Only factor in the native Windows taskbar's strip when it is actually visible
    // ("Both" mode). When hidden/replaced, `enforce_work_area_and_clamp_maximized`
    // targets `mon.top + thickness` directly — comparing against the hidden tray's
    // stale rect would cause an infinite 1.5s re-reserve & re-clamp loop!
    if !windows_tray_hidden {
        if let Some(tray) = dpi::native_tray_rect(mon) {
            if tray.top <= mon.top + 4 {
                top_target = top_target.max(tray.bottom);
            }
            if tray.bottom >= mon.bottom - 4 {
                bottom_target = bottom_target.min(tray.top);
            }
            if tray.left <= mon.left + 4 {
                left_target = left_target.max(tray.right);
            }
            if tray.right >= mon.right - 4 {
                right_target = right_target.min(tray.left);
            }
        }
    }
    // Any intrusion into the reserved strip counts as drift (even 1-2px):
    // Explorer re-applies the hidden native taskbar's 48-logical-px strip,
    // which at 125% is exactly 2px short of our bar + notch overhang, so a
    // symmetric tolerance let maximized apps (AnyDesk) sit under the notch.
    // Over-reservation keeps a small tolerance to avoid rounding loops.
    match pos {
        TaskbarPosition::Top => rc_work.top < top_target || rc_work.top - top_target > 2,
        TaskbarPosition::Bottom => {
            rc_work.bottom > bottom_target || bottom_target - rc_work.bottom > 2
        }
        TaskbarPosition::Left => rc_work.left < left_target || rc_work.left - left_target > 2,
        TaskbarPosition::Right => rc_work.right > right_target || right_target - rc_work.right > 2,
        TaskbarPosition::Detached => false,
    }
}

/// Secondary-display watchdog: the native taskbar strip Windows keeps on those
/// monitors means we cannot force an exact work-area size there. Only flag a
/// real overlap between the reserved work area and our docked bar.
pub(super) fn work_area_overlaps_bar(
    pos: TaskbarPosition,
    mon: &MonitorRect,
    bar_x: i32,
    bar_y: i32,
    bar_w: i32,
    bar_h: i32,
) -> bool {
    let Some(rc_work) = dpi::monitor_work_area(mon) else {
        return false;
    };
    match pos {
        TaskbarPosition::Top => rc_work.top < bar_y + bar_h - 2,
        TaskbarPosition::Bottom => rc_work.bottom > bar_y + 2,
        TaskbarPosition::Left => rc_work.left < bar_x + bar_w - 2,
        TaskbarPosition::Right => rc_work.right > bar_x + 2,
        TaskbarPosition::Detached => false,
    }
}

/// Maximum number of virtual desktop pills rendered inline next to Start.
pub(super) const MAX_VDESKTOP_PILLS: usize = 6;

/// Width reserved for inline virtual desktop pills (`1`, `2`, `3`, ...) next to Start.
pub(super) fn vdesktop_pills_width(m: &HorizDockMetrics, vdesktop_count: usize) -> f32 {
    if vdesktop_count <= 1 {
        return 0.0;
    }
    let shown = vdesktop_count.min(MAX_VDESKTOP_PILLS) as f32;
    let pill_h = (m.btn_sz * 0.78).clamp(20.0, 36.0);
    let pill_w = (pill_h * 0.96).clamp(20.0, 34.0);
    shown * pill_w + (shown - 1.0).max(0.0) * 3.0 + 6.0
}

/// Compute screen-space `(x, y)` for the per-monitor Calendar popup anchored to `clock_screen`,
/// strictly clamped within `mon`'s bounds so it never leaks onto an adjacent display.
pub(super) fn compute_calendar_popup_rect(
    clock_screen: RectF,
    pos: TaskbarPosition,
    detached_vertical: bool,
    mon: &MonitorRect,
    popup_w: u32,
    popup_h: u32,
    s: f32,
) -> (i32, i32) {
    let pw = popup_w as i32;
    let ph = popup_h as i32;
    let gap = (8.0 * s).round() as i32;
    let pad = (8.0 * s).round() as i32;

    let min_x = mon.left + pad;
    let max_x = (mon.right - pw - pad).max(min_x);
    let min_y = mon.top + pad;
    let max_y = (mon.bottom - ph - pad).max(min_y);

    let cx = (clock_screen.x + clock_screen.w * 0.5).round() as i32;
    let cy = (clock_screen.y + clock_screen.h * 0.5).round() as i32;

    let (raw_x, raw_y) = match pos {
        TaskbarPosition::Top => (
            // Right-align near clock pill edge so it hugs the right tray cleanly
            (clock_screen.x + clock_screen.w).round() as i32 - pw,
            (clock_screen.y + clock_screen.h).round() as i32 + gap,
        ),
        TaskbarPosition::Bottom => (
            (clock_screen.x + clock_screen.w).round() as i32 - pw,
            clock_screen.y.round() as i32 - ph - gap,
        ),
        TaskbarPosition::Left => (
            (clock_screen.x + clock_screen.w).round() as i32 + gap,
            cy - ph / 2,
        ),
        TaskbarPosition::Right => (clock_screen.x.round() as i32 - pw - gap, cy - ph / 2),
        TaskbarPosition::Detached => {
            if detached_vertical {
                let on_right = cx > (mon.left + mon.right) / 2;
                let rx = if on_right {
                    clock_screen.x.round() as i32 - pw - gap
                } else {
                    (clock_screen.x + clock_screen.w).round() as i32 + gap
                };
                (rx, cy - ph / 2)
            } else {
                let on_bottom = cy > (mon.top + mon.bottom) / 2;
                let ry = if on_bottom {
                    clock_screen.y.round() as i32 - ph - gap
                } else {
                    (clock_screen.y + clock_screen.h).round() as i32 + gap
                };
                ((clock_screen.x + clock_screen.w).round() as i32 - pw, ry)
            }
        }
    };

    (raw_x.clamp(min_x, max_x), raw_y.clamp(min_y, max_y))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compute_window_geometry(
    cfg: &AppConfig,
    apps: &[DisplayApp],
    media_has_session: bool,
    is_dragging: bool,
    dyn_bar_h: f32,
    primary: &MonitorRect,
    s: f32,
    apps_panel_extra: f32,
    vdesktop_count: usize,
) -> (i32, i32, u32, u32, RectF, bool) {
    let is_notch = cfg.taskbar_style == IslandShape::Notch;
    let panel_extra = if apps_panel_extra > 0.0 && apps_panel_supported(cfg) {
        // Attached directly under/above the bar so the cursor never crosses a
        // transparent gap (which would fire WM_MOUSELEAVE and close the flyout).
        apps_panel_extra + 2.0 * s
    } else {
        0.0
    };
    let margin_v = TOOLTIP_MARGIN_V * s;
    let expanded_margin = margin_v.max(panel_extra);
    // DPI-scale the dock's physical thickness so it keeps the same apparent
    // size on every display (a 45px bar becomes 56px at 125% scaling).
    let custom_h = horiz_bar_h(cfg) * s;
    let custom_w = vert_bar_w(cfg) * s;
    let dyn_bar_h = dyn_bar_h * s;

    match cfg.taskbar_position {
        TaskbarPosition::Top => {
            let is_split = cfg.taskbar_layout == TaskbarLayout::Split;
            let margin_x = if is_split {
                (6.0 * s).round() as i32
            } else {
                0
            };
            let margin_y = if is_split { 1 } else { 0 };
            let w = (primary.width() - margin_x * 2).max(480) as u32;
            let bar_h = dyn_bar_h.max(custom_h);
            let h = (bar_h + expanded_margin).ceil() as u32;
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
            let desired_w = estimate_horizontal_dock_width(
                cfg,
                apps.len(),
                media_has_session,
                false,
                bar_h,
                vdesktop_count,
            );
            let max_w = (primary.width() - if is_notch { 0 } else { 16 }).max(480) as f32;
            let bar_w = desired_w.min(max_w);
            let win_w = bar_w.ceil() as u32;
            let win_h = (bar_h + expanded_margin).ceil() as u32;
            let edge_gap = if is_notch {
                0
            } else {
                (6.0 * s).round() as i32
            };
            let x = primary.left + (primary.width() - win_w as i32) / 2;
            let y = primary.bottom - win_h as i32 - edge_gap;
            let bar_y = (win_h as f32 - bar_h).max(0.0);
            (
                x,
                y,
                win_w,
                win_h,
                RectF::new(0.0, bar_y, bar_w, bar_h),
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
            let edge_gap = if is_notch {
                0
            } else {
                (6.0 * s).round() as i32
            };
            let x = primary.left + edge_gap;
            let y = primary.top + (primary.height() - win_h as i32) / 2;
            (x, y, win_w, win_h, RectF::new(0.0, 0.0, bar_w, bar_h), true)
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
            let edge_gap = if is_notch {
                0
            } else {
                (6.0 * s).round() as i32
            };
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
                        cfg.taskbar_detached_x.clamp(
                            mon.left + 4,
                            (mon.right - bar_w as i32 - 4).max(mon.left + 4),
                        ),
                        cfg.taskbar_detached_y.clamp(
                            mon.top + 4,
                            (mon.bottom - win_h as i32 - 4).max(mon.top + 4),
                        ),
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
                let desired_w = estimate_horizontal_dock_width(
                    cfg,
                    apps.len(),
                    media_has_session,
                    true,
                    bar_h,
                    vdesktop_count,
                );
                let max_w = (mon.width() - 40).max(400) as f32;
                let bar_w = desired_w.min(max_w);
                let win_w = bar_w.ceil() as u32;
                let win_h = (bar_h + expanded_margin).ceil() as u32;
                let (x, y) = if is_dragging {
                    (cfg.taskbar_detached_x, cfg.taskbar_detached_y)
                } else {
                    (
                        cfg.taskbar_detached_x.clamp(
                            mon.left + 4,
                            (mon.right - win_w as i32 - 4).max(mon.left + 4),
                        ),
                        cfg.taskbar_detached_y.clamp(
                            mon.top + 4,
                            (mon.bottom - bar_h as i32 - 4).max(mon.top + 4),
                        ),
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
    vdesktop_count: usize,
) -> f32 {
    let m = HorizDockMetrics::from_height(cfg, bar_h);
    let mut w = m.pad_x * 2.0;
    w += m.grip_w + 4.0;
    if detached {
        w += m.rot_w + 4.0;
    }
    w += m.btn_sz + 6.0; // start button + gap
    w += vdesktop_pills_width(&m, vdesktop_count);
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
    w += (m.btn_sz + 4.0) * 4.0; // volume, apps panel, dock, settings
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
    // 4..10 logical px, DPI-scaled so 1080p@100% and 2K@125% look identical.
    let dpi = taskbar_dpi_scale();
    ((4.0 + pct * 6.0) * dpi).clamp(4.0, max_r)
}
