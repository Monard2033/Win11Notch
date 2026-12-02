use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HALFTONE, HGDIOBJ, SRCCOPY,
};
use windows::Win32::Storage::Xps::PrintWindow;

use crate::config::{AppConfig, IslandAlignment, IslandShape, TaskbarLayout, TaskbarPosition};
use crate::theme::{Rgba, SurfacePalette};
use crate::ui::icons::{draw_icon, IconId};
use crate::win32::d2d::{Canvas, NotchEdge, TextAlign};

use super::geometry::{bar_corner_radius, taskbar_res_scale};
use super::{APP_SLOT_GAP, APP_SLOT_PAD, DisplayApp, HitRegion, HitTarget, RectF, SPLIT_GAP_W};

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_top_bar(
    c: &Canvas<'_>,
    cfg: &AppConfig,
    p: &SurfacePalette,
    font: &str,
    bar: RectF,
    apps: &[DisplayApp],
    _media_has_session: bool,
    _media_playing: bool,
    _media_title: &str,
    _cpu_pct: f32,
    _ram_pct: f32,
    audio_muted: bool,
    notif_count: usize,
    agent_attention: bool,
    time_str: &str,
    date_str: &str,
    island_w: f32,
    hover_pos: Option<(f32, f32)>,
    snap_preview: Option<TaskbarPosition>,
    regions: &mut Vec<HitRegion>,
) {
    let radius = bar_corner_radius(cfg, bar.h * 0.5);
    let s = taskbar_res_scale();
    let is_split = cfg.taskbar_layout == TaskbarLayout::Split && bar.w >= 860.0;
    let border_col = if snap_preview.is_some() {
        p.accent
    } else if is_split {
        Rgba::from_hex_alpha(0xFFFFFF, 0.18)
    } else {
        Rgba::from_hex_alpha(0xFFFFFF, 0.16)
    };

    let (left_wing, right_wing) = if is_split {
        let gap_w = if cfg.island_enabled {
            let base = if island_w > 1.0 {
                island_w + 24.0 * s
            } else {
                SPLIT_GAP_W * s
            };
            base.clamp(112.0 * s, (bar.w - 220.0 * s).max(160.0 * s))
        } else {
            0.0
        };
        let center_x = match cfg.island_alignment {
            IslandAlignment::Left => bar.x + 170.0 * s,
            IslandAlignment::Center => bar.x + bar.w * 0.5,
            IslandAlignment::Right => bar.x + bar.w - 170.0 * s,
        };
        let lw_w = (center_x - gap_w * 0.5 - bar.x).max(96.0 * s);
        let rw_x = (center_x + gap_w * 0.5).min(bar.x + bar.w - 110.0 * s);
        let rw_w = (bar.x + bar.w - rw_x).max(110.0 * s);
        let lw = RectF::new(bar.x, bar.y, lw_w, bar.h);
        let rw = RectF::new(rw_x, bar.y, rw_w, bar.h);
        let pill_r = (10.0 * s).min(bar.h * 0.5);
        if cfg.taskbar_style == IslandShape::Notch {
            let sh_r = (8.0 * s).min(bar.h * 0.3);
            c.fill_notch_path(lw.x, lw.y, lw.w, lw.h, sh_r, pill_r, NotchEdge::Top, p.bg, Some((1.0, border_col)));
            c.fill_notch_path(rw.x, rw.y, rw.w, rw.h, sh_r, pill_r, NotchEdge::Top, p.bg, Some((1.0, border_col)));
        } else {
            c.fill_rounded_rect(lw.x, lw.y, lw.w, lw.h, pill_r, pill_r, p.bg);
            c.stroke_rounded_rect(
                lw.x + 0.5,
                lw.y + 0.5,
                lw.w - 1.0,
                lw.h - 1.0,
                pill_r,
                pill_r,
                1.0,
                border_col,
            );
            c.fill_rounded_rect(rw.x, rw.y, rw.w, rw.h, pill_r, pill_r, p.bg);
            c.stroke_rounded_rect(
                rw.x + 0.5,
                rw.y + 0.5,
                rw.w - 1.0,
                rw.h - 1.0,
                pill_r,
                pill_r,
                1.0,
                border_col,
            );
        }
        // Distinct 1px boundary line under each Split wing (never crossing inside the Notch)
        let sep_col = p.accent.with_alpha(0.38);
        c.fill_rect(lw.x, bar.y + bar.h + 2.0, lw.w, 1.0, sep_col);
        c.fill_rect(rw.x, bar.y + bar.h + 2.0, rw.w, 1.0, sep_col);
        regions.push(HitRegion {
            rect: lw,
            target: HitTarget::Background,
            tooltip: None,
        });
        regions.push(HitRegion {
            rect: rw,
            target: HitTarget::Background,
            tooltip: None,
        });
        (lw, rw)
    } else {
        // Full continuous flush Top Bar spanning left-to-right with 1px crisp bottom hairline
        draw_bar_shell(c, cfg, p, bar, radius, NotchEdge::Top, border_col);
        let sep_col = p.accent.with_alpha(0.38);
        if cfg.island_enabled && island_w > 1.0 {
            let center_x = match cfg.island_alignment {
                IslandAlignment::Left => bar.x + 170.0 * s,
                IslandAlignment::Center => bar.x + bar.w * 0.5,
                IslandAlignment::Right => bar.x + bar.w - 170.0 * s,
            };
            let gap_half = (island_w + 16.0 * s) * 0.5;
            let gap_l = (center_x - gap_half).max(bar.x);
            let gap_r = (center_x + gap_half).min(bar.x + bar.w);
            if gap_l > bar.x {
                c.fill_rect(bar.x, bar.y + bar.h + 2.0, gap_l - bar.x, 1.0, sep_col);
            }
            if gap_r < bar.x + bar.w {
                c.fill_rect(gap_r, bar.y + bar.h + 2.0, (bar.x + bar.w) - gap_r, 1.0, sep_col);
            }
        } else {
            c.fill_rect(bar.x, bar.y + bar.h + 2.0, bar.w, 1.0, sep_col);
        }
        regions.push(HitRegion {
            rect: bar,
            target: HitTarget::Background,
            tooltip: None,
        });
        (bar, bar)
    };

    // --- LEFT SIDE: Drag grip + Start + Running/Pinned Apps ---
    let cy = bar.y + bar.h * 0.5;
    let pad_l = 14.0 * s;
    let mut x = left_wing.x + pad_l;

    // Drag/Detach grip
    let grip_w = 20.0 * s;
    let btn_sz = (bar.h - 6.0).clamp(26.0, 38.0 * s);
    let grip_rect = RectF::new(x, cy - btn_sz * 0.5, grip_w, btn_sz);
    draw_drag_grip(c, p, grip_rect, false, is_hovered(hover_pos, grip_rect));
    regions.push(HitRegion {
        rect: grip_rect,
        target: HitTarget::DragHandle,
        tooltip: Some("Drag to detach Taskbar".to_string()),
    });
    x += grip_w + 4.0 * s;

    // Start button (centered on cy)
    let start_rect = RectF::new(x, cy - btn_sz * 0.5, btn_sz, btn_sz);
    draw_start_button(c, p, start_rect, is_hovered(hover_pos, start_rect));
    regions.push(HitRegion {
        rect: start_rect,
        target: HitTarget::StartButton,
        tooltip: Some("Start (Right-click: Windows Start)".to_string()),
    });
    x += btn_sz + 6.0 * s;

    // Subtle divider
    c.fill_rect(x, cy - 10.0 * s, 1.0, 20.0 * s, p.border);
    x += 10.0 * s;

    let right_reserve = 340.0 * s;
    let max_app_right = if is_split {
        left_wing.x + left_wing.w - 14.0 * s
    } else if cfg.island_enabled
        && !cfg.hidden_until_hover
        && cfg.island_alignment == IslandAlignment::Center
        && bar.w >= 960.0
    {
        (bar.x + bar.w * 0.5 - 144.0 * s).min(bar.x + bar.w - right_reserve)
    } else {
        bar.x + bar.w - right_reserve
    };
    let icon_px = (bar.h - 2.0 * APP_SLOT_PAD - 8.0).clamp(20.0, 34.0 * s);
    let slot_sz = icon_px + 2.0 * APP_SLOT_PAD;
    let slot_pitch = slot_sz + APP_SLOT_GAP * s;
    for app in apps {
        if x + slot_sz > max_app_right {
            break;
        }
        let slot = RectF::new(x, cy - slot_sz * 0.5, slot_sz, slot_sz);
        draw_app_slot(c, p, font, slot, app, is_hovered(hover_pos, slot), false, true);
        let tip = if app.is_pinned {
            format!("{} (Right-click: Unpin)", app.title)
        } else {
            format!("{} (Right-click: Pin)", app.title)
        };
        regions.push(HitRegion {
            rect: slot,
            target: HitTarget::AppItem {
                hwnd: app.hwnd,
                exe_path: app.exe_path.clone(),
                name: app.name.clone(),
                is_pinned: app.is_pinned,
            },
            tooltip: Some(tip),
        });
        x += slot_pitch;
    }

    // --- RIGHT SIDE (laid out from right edge inward) ---
    let mut rx = right_wing.x + right_wing.w - 12.0 * s;
    if cfg.taskbar_show_desktop_btn {
        let strip_w = 14.0 * s;
        let strip = RectF::new(
            right_wing.x + right_wing.w - strip_w,
            right_wing.y,
            strip_w,
            right_wing.h,
        );
        if is_hovered(hover_pos, strip) {
            c.fill_rect(
                strip.x,
                strip.y,
                strip.w,
                strip.h,
                Rgba::from_hex_alpha(0xFFFFFF, 0.12),
            );
        }
        c.fill_rect(
            strip.x,
            strip.y + 6.0 * s,
            1.0,
            (strip.h - 12.0 * s).max(4.0),
            Rgba::from_hex_alpha(0xFFFFFF, 0.16),
        );
        regions.push(HitRegion {
            rect: strip,
            target: HitTarget::ShowDesktop,
            tooltip: Some("Show Desktop".to_string()),
        });
        rx = strip.x - 8.0 * s;
    }
    let min_right_x = if is_split {
        right_wing.x + 12.0 * s
    } else if cfg.island_enabled
        && !cfg.hidden_until_hover
        && cfg.island_alignment == IslandAlignment::Center
        && bar.w >= 960.0
    {
        bar.x + bar.w * 0.5 + 144.0 * s
    } else {
        x + 14.0 * s
    };

    // 1. Notification Bell
    let bell_rect = RectF::new(rx - btn_sz, cy - btn_sz * 0.5, btn_sz, btn_sz);
    if bell_rect.x >= min_right_x {
        draw_bell_button(
            c,
            p,
            font,
            bell_rect,
            notif_count,
            agent_attention,
            is_hovered(hover_pos, bell_rect),
        );
        regions.push(HitRegion {
            rect: bell_rect,
            target: HitTarget::NotificationBell,
            tooltip: Some("Notifications".to_string()),
        });
        rx -= btn_sz + 4.0 * s;
    }

    // 2. Clock & Date pill (14.5pt crisp, 142px wide)
    let clock_w = 142.0 * s;
    let pill_h = (30.0 * s).min(bar.h - 4.0);
    let clock_rect = RectF::new(rx - clock_w, cy - pill_h * 0.5, clock_w, pill_h);
    if clock_rect.x >= min_right_x {
        draw_clock_pill(
            c,
            p,
            font,
            clock_rect,
            time_str,
            date_str,
            is_hovered(hover_pos, clock_rect),
        );
        regions.push(HitRegion {
            rect: clock_rect,
            target: HitTarget::ClockDate,
            tooltip: Some("Clock & Timer (Right-click: Calendar)".to_string()),
        });
        rx -= clock_w + 6.0 * s;
    }

    // 3. Settings Gear
    let gear_rect = RectF::new(rx - btn_sz, cy - btn_sz * 0.5, btn_sz, btn_sz);
    if gear_rect.x >= min_right_x {
        draw_gear_button(c, p, gear_rect, is_hovered(hover_pos, gear_rect));
        regions.push(HitRegion {
            rect: gear_rect,
            target: HitTarget::SettingsGear,
            tooltip: Some("NotchMonard Settings".to_string()),
        });
        rx -= btn_sz + 4.0 * s;
    }

    // 4. Dock/Detach quick button
    let dock_rect = RectF::new(rx - btn_sz, cy - btn_sz * 0.5, btn_sz, btn_sz);
    if dock_rect.x >= min_right_x {
        draw_dock_button(c, p, dock_rect, false, is_hovered(hover_pos, dock_rect));
        regions.push(HitRegion {
            rect: dock_rect,
            target: HitTarget::DockToggle,
            tooltip: Some("Detach Taskbar (Right-click: Cycle edge)".to_string()),
        });
        rx -= btn_sz + 4.0 * s;
    }

    // 5. Volume / Quick Controls
    let vol_rect = RectF::new(rx - btn_sz, cy - btn_sz * 0.5, btn_sz, btn_sz);
    if vol_rect.x >= min_right_x {
        draw_volume_button(c, p, vol_rect, audio_muted, is_hovered(hover_pos, vol_rect));
        regions.push(HitRegion {
            rect: vol_rect,
            target: HitTarget::VolumeQuick,
            tooltip: Some("Audio Controls (Right-click: Mute)".to_string()),
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_horizontal_dock(
    c: &Canvas<'_>,
    cfg: &AppConfig,
    p: &SurfacePalette,
    font: &str,
    bar: RectF,
    apps: &[DisplayApp],
    media_has_session: bool,
    media_playing: bool,
    media_title: &str,
    cpu_pct: f32,
    ram_pct: f32,
    audio_muted: bool,
    notif_count: usize,
    agent_attention: bool,
    time_str: &str,
    date_str: &str,
    hover_pos: Option<(f32, f32)>,
    snap_preview: Option<TaskbarPosition>,
    regions: &mut Vec<HitRegion>,
) {
    let detached = cfg.taskbar_position == TaskbarPosition::Detached;
    let radius = bar_corner_radius(cfg, bar.h * 0.5);
    let border_col = if snap_preview.is_some() {
        p.accent
    } else if detached {
        p.accent.with_alpha(0.38)
    } else {
        p.border
    };

    if detached {
        c.fill_rounded_rect(bar.x, bar.y, bar.w, bar.h, radius, radius, p.bg);
        c.stroke_rounded_rect(
            bar.x + 0.5,
            bar.y + 0.5,
            bar.w - 1.0,
            bar.h - 1.0,
            radius,
            radius,
            1.0,
            border_col,
        );
    } else {
        draw_bar_shell(c, cfg, p, bar, radius, NotchEdge::Bottom, border_col);
    }

    regions.push(HitRegion {
        rect: bar,
        target: HitTarget::Background,
        tooltip: None,
    });

    let cy = bar.y + bar.h * 0.5;
    let mut x = bar.x
        + if !detached && cfg.taskbar_style == IslandShape::Notch {
            16.0
        } else {
            10.0
        };

    // Drag handle
    let grip = RectF::new(x, cy - 13.0, 16.0, 26.0);
    draw_drag_grip(c, p, grip, false, is_hovered(hover_pos, grip));
    regions.push(HitRegion {
        rect: grip,
        target: HitTarget::DragHandle,
        tooltip: Some(if detached {
            "Drag freely — snap near any edge".to_string()
        } else {
            "Drag off edge to detach".to_string()
        }),
    });
    x += 20.0;

    // Orientation rotate toggle when Detached
    if detached {
        let rot = RectF::new(x, cy - 13.0, 24.0, 26.0);
        draw_rotate_button(c, p, font, rot, false, is_hovered(hover_pos, rot));
        regions.push(HitRegion {
            rect: rot,
            target: HitTarget::RotateDetached,
            tooltip: Some("Switch to Vertical dock".to_string()),
        });
        x += 28.0;
    }

    // Start button
    let start_r = RectF::new(x, cy - 14.0, 28.0, 28.0);
    draw_start_button(c, p, start_r, is_hovered(hover_pos, start_r));
    regions.push(HitRegion {
        rect: start_r,
        target: HitTarget::StartButton,
        tooltip: Some("Start".to_string()),
    });
    x += 34.0;

    c.fill_rect(x, cy - 10.0, 1.0, 20.0, p.border);
    x += 8.0;

    // Reserve right side controls first so we know exact space for apps
    let mut right_needed = 32.0 + 96.0 + 30.0 + 30.0 + 30.0 + 16.0;
    if cfg.taskbar_show_metrics {
        right_needed += 108.0;
    }
    if cfg.taskbar_show_media && media_has_session {
        right_needed += 130.0;
    }
    let max_app_right = (bar.x + bar.w - right_needed).max(x + 36.0);

    for app in apps {
        if x + 36.0 > max_app_right {
            break;
        }
        let slot = RectF::new(x, cy - 16.0, 34.0, 32.0);
        draw_app_slot(c, p, font, slot, app, is_hovered(hover_pos, slot), false, false);
        regions.push(HitRegion {
            rect: slot,
            target: HitTarget::AppItem {
                hwnd: app.hwnd,
                exe_path: app.exe_path.clone(),
                name: app.name.clone(),
                is_pinned: app.is_pinned,
            },
            tooltip: Some(app.title.clone()),
        });
        x += 36.0;
    }

    // Right section (from right edge inward)
    let pad_r = if !detached && cfg.taskbar_style == IslandShape::Notch {
        16.0
    } else {
        10.0
    };
    let mut rx = bar.x + bar.w - pad_r;
    if cfg.taskbar_show_desktop_btn {
        let strip_w = 14.0;
        let strip = RectF::new(bar.x + bar.w - strip_w, bar.y, strip_w, bar.h);
        if is_hovered(hover_pos, strip) {
            c.fill_rect(
                strip.x,
                strip.y,
                strip.w,
                strip.h,
                Rgba::from_hex_alpha(0xFFFFFF, 0.12),
            );
        }
        c.fill_rect(
            strip.x,
            strip.y + 6.0,
            1.0,
            (strip.h - 12.0).max(4.0),
            Rgba::from_hex_alpha(0xFFFFFF, 0.16),
        );
        regions.push(HitRegion {
            rect: strip,
            target: HitTarget::ShowDesktop,
            tooltip: Some("Show Desktop".to_string()),
        });
        rx = strip.x - 8.0;
    }
    let min_rx = x + 6.0;

    let bell = RectF::new(rx - 28.0, cy - 14.0, 28.0, 28.0);
    if bell.x >= min_rx {
        draw_bell_button(
            c,
            p,
            font,
            bell,
            notif_count,
            agent_attention,
            is_hovered(hover_pos, bell),
        );
        regions.push(HitRegion {
            rect: bell,
            target: HitTarget::NotificationBell,
            tooltip: Some("Notifications".to_string()),
        });
        rx -= 32.0;
    }

    let clock = RectF::new(rx - 94.0, cy - 14.0, 94.0, 28.0);
    if clock.x >= min_rx {
        draw_clock_pill(
            c,
            p,
            font,
            clock,
            time_str,
            date_str,
            is_hovered(hover_pos, clock),
        );
        regions.push(HitRegion {
            rect: clock,
            target: HitTarget::ClockDate,
            tooltip: Some("Clock & Timer".to_string()),
        });
        rx -= 98.0;
    }

    let gear = RectF::new(rx - 26.0, cy - 13.0, 26.0, 26.0);
    if gear.x >= min_rx {
        draw_gear_button(c, p, gear, is_hovered(hover_pos, gear));
        regions.push(HitRegion {
            rect: gear,
            target: HitTarget::SettingsGear,
            tooltip: Some("Settings".to_string()),
        });
        rx -= 30.0;
    }

    let dock = RectF::new(rx - 26.0, cy - 13.0, 26.0, 26.0);
    if dock.x >= min_rx {
        draw_dock_button(c, p, dock, detached, is_hovered(hover_pos, dock));
        regions.push(HitRegion {
            rect: dock,
            target: HitTarget::DockToggle,
            tooltip: Some(if detached {
                "Dock to Top Bar (Right-click: Cycle)".to_string()
            } else {
                "Detach Taskbar (Right-click: Cycle)".to_string()
            }),
        });
        rx -= 30.0;
    }

    let vol = RectF::new(rx - 26.0, cy - 13.0, 26.0, 26.0);
    if vol.x >= min_rx {
        draw_volume_button(c, p, vol, audio_muted, is_hovered(hover_pos, vol));
        regions.push(HitRegion {
            rect: vol,
            target: HitTarget::VolumeQuick,
            tooltip: Some("Audio Controls".to_string()),
        });
        rx -= 30.0;
    }

    if cfg.taskbar_show_metrics {
        let met = RectF::new(rx - 102.0, cy - 13.0, 102.0, 26.0);
        if met.x >= min_rx {
            draw_metrics_pill(
                c,
                p,
                font,
                met,
                cpu_pct,
                ram_pct,
                is_hovered(hover_pos, met),
            );
            regions.push(HitRegion {
                rect: met,
                target: HitTarget::MetricsPill,
                tooltip: Some("System Metrics".to_string()),
            });
            rx -= 108.0;
        }
    }

    if cfg.taskbar_show_media && media_has_session {
        let avail = rx - min_rx;
        let mw = avail.clamp(0.0, 126.0);
        if mw >= 48.0 {
            let med = RectF::new(rx - mw, cy - 13.0, mw, 26.0);
            draw_media_pill(
                c,
                p,
                font,
                med,
                media_playing,
                media_title,
                is_hovered(hover_pos, med),
            );
            regions.push(HitRegion {
                rect: med,
                target: HitTarget::MediaPill,
                tooltip: Some("Play / Pause".to_string()),
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_vertical_dock(
    c: &Canvas<'_>,
    cfg: &AppConfig,
    p: &SurfacePalette,
    font: &str,
    bar: RectF,
    apps: &[DisplayApp],
    media_has_session: bool,
    media_playing: bool,
    cpu_pct: f32,
    ram_pct: f32,
    audio_muted: bool,
    notif_count: usize,
    agent_attention: bool,
    time_str: &str,
    date_str: &str,
    hover_pos: Option<(f32, f32)>,
    snap_preview: Option<TaskbarPosition>,
    regions: &mut Vec<HitRegion>,
) {
    let s = taskbar_res_scale();
    let detached = cfg.taskbar_position == TaskbarPosition::Detached;
    let is_right = cfg.taskbar_position == TaskbarPosition::Right;
    let radius = bar_corner_radius(cfg, bar.w * 0.5);
    let border_col = if snap_preview.is_some() {
        p.accent
    } else if detached {
        p.accent.with_alpha(0.38)
    } else {
        p.border
    };

    if detached {
        c.fill_rounded_rect(bar.x, bar.y, bar.w, bar.h, radius, radius, p.bg);
        c.stroke_rounded_rect(
            bar.x + 0.5,
            bar.y + 0.5,
            bar.w - 1.0,
            bar.h - 1.0,
            radius,
            radius,
            1.0,
            border_col,
        );
    } else {
        let edge = if is_right {
            NotchEdge::Right
        } else {
            NotchEdge::Left
        };
        draw_bar_shell(c, cfg, p, bar, radius, edge, border_col);
    }

    regions.push(HitRegion {
        rect: bar,
        target: HitTarget::Background,
        tooltip: None,
    });

    let cx = bar.x + bar.w * 0.5;
    let mut y = bar.y
        + if !detached && cfg.taskbar_style == IslandShape::Notch {
            16.0 * s
        } else {
            10.0 * s
        };

    // Drag grip
    let grip = RectF::new(cx - 13.0 * s, y, 26.0 * s, 16.0 * s);
    draw_drag_grip(c, p, grip, true, is_hovered(hover_pos, grip));
    regions.push(HitRegion {
        rect: grip,
        target: HitTarget::DragHandle,
        tooltip: Some("Drag to move or snap".to_string()),
    });
    y += 20.0 * s;

    // Rotate orientation toggle when Detached
    if detached {
        let rot = RectF::new(cx - 14.0 * s, y, 28.0 * s, 24.0 * s);
        draw_rotate_button(c, p, font, rot, true, is_hovered(hover_pos, rot));
        regions.push(HitRegion {
            rect: rot,
            target: HitTarget::RotateDetached,
            tooltip: Some("Switch to Horizontal dock".to_string()),
        });
        y += 28.0 * s;
    }

    // Start button
    let start_r = RectF::new(cx - 15.0 * s, y, 30.0 * s, 30.0 * s);
    draw_start_button(c, p, start_r, is_hovered(hover_pos, start_r));
    regions.push(HitRegion {
        rect: start_r,
        target: HitTarget::StartButton,
        tooltip: Some("Start".to_string()),
    });
    y += 35.0 * s;

    c.fill_rect(cx - 12.0 * s, y, 24.0 * s, 1.0, p.border);
    y += 7.0 * s;

    // Calculate bottom cluster height
    let mut bottom_needed = (32.0 + 48.0 + 30.0 + 30.0 + 30.0 + 22.0) * s;
    if cfg.taskbar_show_metrics {
        bottom_needed += 44.0 * s;
    }
    if cfg.taskbar_show_media && media_has_session {
        bottom_needed += 32.0 * s;
    }
    let max_app_bottom = (bar.y + bar.h - bottom_needed).max(y + 38.0 * s);

    for app in apps {
        if y + 36.0 * s > max_app_bottom {
            break;
        }
        let slot = RectF::new(cx - 17.0 * s, y, 34.0 * s, 34.0 * s);
        draw_app_slot(c, p, font, slot, app, is_hovered(hover_pos, slot), true, !is_right);
        regions.push(HitRegion {
            rect: slot,
            target: HitTarget::AppItem {
                hwnd: app.hwnd,
                exe_path: app.exe_path.clone(),
                name: app.name.clone(),
                is_pinned: app.is_pinned,
            },
            tooltip: Some(app.title.clone()),
        });
        y += 37.0 * s;
    }

    // Bottom vertical cluster (from bottom edge upward)
    let pad_b = if !detached && cfg.taskbar_style == IslandShape::Notch {
        16.0 * s
    } else {
        10.0 * s
    };
    let mut by = bar.y + bar.h - pad_b;
    if cfg.taskbar_show_desktop_btn {
        let strip_h = 14.0 * s;
        let strip = RectF::new(bar.x, bar.y + bar.h - strip_h, bar.w, strip_h);
        if is_hovered(hover_pos, strip) {
            c.fill_rect(
                strip.x,
                strip.y,
                strip.w,
                strip.h,
                Rgba::from_hex_alpha(0xFFFFFF, 0.12),
            );
        }
        c.fill_rect(
            strip.x + 6.0 * s,
            strip.y,
            (strip.w - 12.0 * s).max(4.0),
            1.0,
            Rgba::from_hex_alpha(0xFFFFFF, 0.16),
        );
        regions.push(HitRegion {
            rect: strip,
            target: HitTarget::ShowDesktop,
            tooltip: Some("Show Desktop".to_string()),
        });
        by = strip.y - 8.0 * s;
    }
    let min_by = y + 6.0 * s;

    let bell = RectF::new(cx - 15.0 * s, by - 28.0 * s, 30.0 * s, 28.0 * s);
    if bell.y >= min_by {
        draw_bell_button(
            c,
            p,
            font,
            bell,
            notif_count,
            agent_attention,
            is_hovered(hover_pos, bell),
        );
        regions.push(HitRegion {
            rect: bell,
            target: HitTarget::NotificationBell,
            tooltip: Some("Notifications".to_string()),
        });
        by -= 32.0 * s;
    }

    let clock_w = (bar.w - 10.0 * s).max(48.0 * s);
    let clock_h = 44.0 * s;
    let clock = RectF::new(cx - clock_w * 0.5, by - clock_h, clock_w, clock_h);
    if clock.y >= min_by {
        if is_hovered(hover_pos, clock) {
            c.fill_rounded_rect(
                clock.x,
                clock.y,
                clock.w,
                clock.h,
                8.0 * s,
                8.0 * s,
                p.card_hover,
            );
        }
        c.draw_text(
            time_str,
            clock.x,
            clock.y + 3.0 * s,
            clock.w,
            20.0 * s,
            font,
            15.5 * s,
            true,
            p.text_primary,
            TextAlign::Center,
        );
        c.draw_text(
            date_str,
            clock.x,
            clock.y + 23.0 * s,
            clock.w,
            18.0 * s,
            font,
            13.5 * s,
            false,
            p.text_muted,
            TextAlign::Center,
        );
        regions.push(HitRegion {
            rect: clock,
            target: HitTarget::ClockDate,
            tooltip: Some("Clock & Timer".to_string()),
        });
        by -= 48.0 * s;
    }

    let gear = RectF::new(cx - 14.0 * s, by - 26.0 * s, 28.0 * s, 26.0 * s);
    if gear.y >= min_by {
        draw_gear_button(c, p, gear, is_hovered(hover_pos, gear));
        regions.push(HitRegion {
            rect: gear,
            target: HitTarget::SettingsGear,
            tooltip: Some("Settings".to_string()),
        });
        by -= 30.0 * s;
    }

    let dock = RectF::new(cx - 14.0 * s, by - 26.0 * s, 28.0 * s, 26.0 * s);
    if dock.y >= min_by {
        draw_dock_button(c, p, dock, detached, is_hovered(hover_pos, dock));
        regions.push(HitRegion {
            rect: dock,
            target: HitTarget::DockToggle,
            tooltip: Some("Toggle Top Bar / Detached".to_string()),
        });
        by -= 30.0 * s;
    }

    let vol = RectF::new(cx - 14.0 * s, by - 26.0 * s, 28.0 * s, 26.0 * s);
    if vol.y >= min_by {
        draw_volume_button(c, p, vol, audio_muted, is_hovered(hover_pos, vol));
        regions.push(HitRegion {
            rect: vol,
            target: HitTarget::VolumeQuick,
            tooltip: Some("Audio Controls".to_string()),
        });
        by -= 30.0 * s;
    }

    if cfg.taskbar_show_metrics {
        let met_w = (bar.w - 12.0 * s).max(46.0 * s);
        let met_h = 40.0 * s;
        let met = RectF::new(cx - met_w * 0.5, by - met_h, met_w, met_h);
        if met.y >= min_by {
            let bg = if is_hovered(hover_pos, met) {
                p.card_hover
            } else {
                p.card
            };
            c.fill_rounded_rect(met.x, met.y, met.w, met.h, 8.0 * s, 8.0 * s, bg);
            c.draw_text(
                &format!("{:.0}%", cpu_pct),
                met.x,
                met.y + 3.0 * s,
                met.w,
                18.0 * s,
                font,
                14.5 * s,
                true,
                p.accent,
                TextAlign::Center,
            );
            c.draw_text(
                &format!("{:.0}%", ram_pct),
                met.x,
                met.y + 20.0 * s,
                met.w,
                17.0 * s,
                font,
                13.5 * s,
                false,
                p.text_secondary,
                TextAlign::Center,
            );
            regions.push(HitRegion {
                rect: met,
                target: HitTarget::MetricsPill,
                tooltip: Some(format!("CPU {:.0}% · RAM {:.0}%", cpu_pct, ram_pct)),
            });
            by -= 44.0 * s;
        }
    }

    if cfg.taskbar_show_media && media_has_session {
        let med = RectF::new(cx - 15.0 * s, by - 28.0 * s, 30.0 * s, 28.0 * s);
        if med.y >= min_by {
            let bg = if is_hovered(hover_pos, med) {
                p.card_hover
            } else if media_playing {
                Rgba::from_hex_alpha(0xFFFFFF, 0.11)
            } else {
                p.card
            };
            c.fill_rounded_rect(med.x, med.y, med.w, med.h, 8.0 * s, 8.0 * s, bg);
            draw_icon(
                c,
                if media_playing {
                    IconId::Pause
                } else {
                    IconId::Play
                },
                med.x + med.w * 0.5,
                med.y + med.h * 0.5,
                13.0 * s,
                p.text_primary,
                1.4,
            );
            regions.push(HitRegion {
                rect: med,
                target: HitTarget::MediaPill,
                tooltip: Some("Play / Pause".to_string()),
            });
        }
    }
}

fn draw_bar_shell(
    c: &Canvas<'_>,
    cfg: &AppConfig,
    p: &SurfacePalette,
    rect: RectF,
    radius: f32,
    edge: NotchEdge,
    border: Rgba,
) {
    if cfg.taskbar_style == IslandShape::Island {
        // Floating rounded pill silhouette
        let r = radius.max(8.0);
        c.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, r, r, p.bg);
        c.stroke_rounded_rect(
            rect.x + 0.5,
            rect.y + 0.5,
            rect.w - 1.0,
            rect.h - 1.0,
            r,
            r,
            1.0,
            border,
        );
        return;
    }

    // Edge-hugging concave Notch silhouette
    let sh_r = 10.0;
    let r = radius.max(6.0);
    match edge {
        NotchEdge::Top => {
            c.fill_rect(rect.x, rect.y, rect.w, rect.h, p.bg);
            c.fill_rect(rect.x, rect.y + rect.h - 1.0, rect.w, 1.0, border);
        }
        NotchEdge::Bottom | NotchEdge::Left | NotchEdge::Right => {
            c.fill_notch_path(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                sh_r,
                r,
                edge,
                p.bg,
                Some((1.0, border)),
            );
        }
    }
}

fn draw_drag_grip(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    r: RectF,
    _vertical_bar: bool,
    hovered: bool,
) {
    let s = taskbar_res_scale();
    if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, 6.0, 6.0, p.card_hover);
    }
    let col = if hovered { p.text_primary } else { p.text_muted };
    let cx = r.x + r.w * 0.5;
    let cy = r.y + r.h * 0.5;
    draw_icon(c, IconId::DragGrip, cx, cy, 15.5 * s, col, 1.45);
}

fn draw_start_button(c: &Canvas<'_>, p: &SurfacePalette, r: RectF, hovered: bool) {
    let s = taskbar_res_scale();
    let bg = if hovered {
        p.card_hover
    } else {
        p.card.with_alpha(p.card.a * 0.65)
    };
    c.fill_rounded_rect(r.x, r.y, r.w, r.h, 8.0 * s, 8.0 * s, bg);
    let col = if hovered { Rgba::WHITE } else { p.text_primary };
    draw_icon(
        c,
        IconId::StartGrid,
        r.x + r.w * 0.5,
        r.y + r.h * 0.5,
        17.0 * s,
        col,
        1.45,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_app_slot(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    font: &str,
    r: RectF,
    app: &DisplayApp,
    hovered: bool,
    vertical: bool,
    indicator_on_inner: bool,
) {
    let s = taskbar_res_scale();
    if app.is_active {
        c.fill_rounded_rect(
            r.x,
            r.y,
            r.w,
            r.h,
            8.0 * s,
            8.0 * s,
            Rgba::from_hex_alpha(0xFFFFFF, 0.12),
        );
        c.stroke_rounded_rect(
            r.x + 0.5,
            r.y + 0.5,
            r.w - 1.0,
            r.h - 1.0,
            8.0 * s,
            8.0 * s,
            1.0,
            Rgba::from_hex_alpha(0xFFFFFF, 0.18),
        );
    } else if hovered {
        c.fill_rounded_rect(
            r.x,
            r.y,
            r.w,
            r.h,
            8.0 * s,
            8.0 * s,
            Rgba::from_hex_alpha(0xFFFFFF, 0.16),
        );
        c.stroke_rounded_rect(
            r.x + 0.5,
            r.y + 0.5,
            r.w - 1.0,
            r.h - 1.0,
            8.0 * s,
            8.0 * s,
            1.0,
            Rgba::from_hex_alpha(0xFFFFFF, 0.28),
        );
    }

    let base_icon = (r.w.min(r.h) - 2.0 * APP_SLOT_PAD).clamp(14.0, 34.0 * s);
    let icon_size = if hovered {
        (base_icon + 2.5 * s).min(r.h)
    } else {
        base_icon
    };
    let ix = r.x + (r.w - icon_size) * 0.5;
    let iy = r.y + (r.h - icon_size) * 0.5;

    if let Some((iw, ih, ref rgba)) = app.icon_rgba {
        c.draw_rgba_bitmap(rgba, iw, ih, ix, iy, icon_size, icon_size, 6.0 * s);
    } else {
        // Fallback crisp monochrome monogram pill
        let badge_col = if app.is_active {
            Rgba::from_hex_alpha(0xFFFFFF, 0.18)
        } else {
            p.card
        };
        c.fill_rounded_rect(ix, iy, icon_size, icon_size, 6.0 * s, 6.0 * s, badge_col);
        c.stroke_rounded_rect(ix, iy, icon_size, icon_size, 6.0 * s, 6.0 * s, 1.0, p.border);
        let initial: String = app
            .name
            .chars()
            .find(|ch| ch.is_alphanumeric())
            .map(|ch| ch.to_uppercase().to_string())
            .unwrap_or_else(|| "A".to_string());
        c.draw_text(
            &initial,
            ix,
            iy,
            icon_size,
            icon_size,
            font,
            14.5 * s,
            true,
            p.text_primary,
            TextAlign::Center,
        );
    }

    // NotchPixel-style pill indicator: bright white (12px) for active foreground, soft dim grey (4px) for running background, none for unlaunched pinned
    if app.is_running {
        let ind_col = if app.is_active {
            Rgba::WHITE
        } else if app.is_minimized {
            Rgba::from_hex_alpha(0xFFFFFF, 0.30)
        } else {
            Rgba::from_hex_alpha(0xFFFFFF, 0.50)
        };
        if vertical {
            let ind_h = if app.is_active { 12.0 * s } else { 4.0 * s };
            let ind_x = if indicator_on_inner {
                r.x + 2.0
            } else {
                r.x + r.w - 4.5
            };
            c.fill_rounded_rect(
                ind_x,
                r.y + (r.h - ind_h) * 0.5,
                2.5,
                ind_h,
                1.25,
                1.25,
                ind_col,
            );
        } else {
            // Indicator pill tucked cleanly at the bottom edge of the slot so the centered icon stays balanced
            let ind_w = if app.is_active { 12.0 * s } else { 4.0 * s };
            let ind_h = 2.5;
            let ind_x = r.x + (r.w - ind_w) * 0.5;
            let ind_y = r.y + r.h - ind_h - 1.0;
            c.fill_rounded_rect(
                ind_x - 1.0,
                ind_y - 1.0,
                ind_w + 2.0,
                ind_h + 2.0,
                2.0,
                2.0,
                Rgba::new(0.0, 0.0, 0.0, 0.45),
            );
            c.fill_rounded_rect(ind_x, ind_y, ind_w, ind_h, 1.25, 1.25, ind_col);
        }
    }
}

fn draw_media_pill(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    font: &str,
    r: RectF,
    playing: bool,
    title: &str,
    hovered: bool,
) {
    let s = taskbar_res_scale();
    let bg = if hovered {
        p.card_hover
    } else if playing {
        Rgba::from_hex_alpha(0xFFFFFF, 0.10)
    } else {
        p.card
    };
    c.fill_rounded_rect(r.x, r.y, r.w, r.h, 8.0 * s, 8.0 * s, bg);
    draw_icon(
        c,
        if playing { IconId::Pause } else { IconId::Play },
        r.x + 15.0 * s,
        r.y + r.h * 0.5,
        14.0 * s,
        p.text_primary,
        1.45,
    );
    let label = if title.is_empty() { "Media" } else { title };
    c.draw_text(
        label,
        r.x + 28.0 * s,
        r.y,
        (r.w - 35.0 * s).max(12.0),
        r.h,
        font,
        13.5 * s,
        false,
        p.text_primary,
        TextAlign::Left,
    );
}

fn draw_metrics_pill(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    font: &str,
    r: RectF,
    cpu: f32,
    ram: f32,
    hovered: bool,
) {
    let s = taskbar_res_scale();
    let bg = if hovered { p.card_hover } else { p.card };
    c.fill_rounded_rect(r.x, r.y, r.w, r.h, 8.0 * s, 8.0 * s, bg);
    draw_icon(
        c,
        IconId::Cpu,
        r.x + 15.0 * s,
        r.y + r.h * 0.5,
        15.5 * s,
        p.text_secondary,
        1.4,
    );
    let txt = format!("{:.0}% · {:.0}%", cpu, ram);
    c.draw_text(
        &txt,
        r.x + 25.0 * s,
        r.y,
        r.w - 30.0 * s,
        r.h,
        font,
        13.5 * s,
        true,
        p.text_secondary,
        TextAlign::Center,
    );
}

fn draw_volume_button(c: &Canvas<'_>, p: &SurfacePalette, r: RectF, muted: bool, hovered: bool) {
    let s = taskbar_res_scale();
    if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, 7.0 * s, 7.0 * s, p.card_hover);
    }
    let col = if muted {
        p.text_muted
    } else if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    draw_icon(
        c,
        if muted {
            IconId::VolumeMute
        } else {
            IconId::VolumeHigh
        },
        r.x + r.w * 0.5,
        r.y + r.h * 0.5,
        17.0 * s,
        col,
        1.45,
    );
}

fn draw_dock_button(c: &Canvas<'_>, p: &SurfacePalette, r: RectF, detached: bool, hovered: bool) {
    let s = taskbar_res_scale();
    let bg = if hovered {
        p.card_hover
    } else if detached {
        Rgba::from_hex_alpha(0xFFFFFF, 0.10)
    } else {
        Rgba::TRANSPARENT
    };
    c.fill_rounded_rect(r.x, r.y, r.w, r.h, 7.0 * s, 7.0 * s, bg);
    let col = if detached || hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    draw_icon(
        c,
        if detached {
            IconId::Dock
        } else {
            IconId::Detach
        },
        r.x + r.w * 0.5,
        r.y + r.h * 0.5,
        17.0 * s,
        col,
        1.45,
    );
}

fn draw_rotate_button(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    _font: &str,
    r: RectF,
    is_vertical: bool,
    hovered: bool,
) {
    let s = taskbar_res_scale();
    if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, 6.0 * s, 6.0 * s, p.card_hover);
    }
    let col = if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    draw_icon(
        c,
        if is_vertical {
            IconId::Detach
        } else {
            IconId::Dock
        },
        r.x + r.w * 0.5,
        r.y + r.h * 0.5,
        16.0 * s,
        col,
        1.45,
    );
}

fn draw_gear_button(c: &Canvas<'_>, p: &SurfacePalette, r: RectF, hovered: bool) {
    let s = taskbar_res_scale();
    if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, 7.0 * s, 7.0 * s, p.card_hover);
    }
    let col = if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    draw_icon(
        c,
        IconId::Gear,
        r.x + r.w * 0.5,
        r.y + r.h * 0.5,
        17.0 * s,
        col,
        1.45,
    );
}

fn draw_clock_pill(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    font: &str,
    r: RectF,
    time_str: &str,
    date_str: &str,
    hovered: bool,
) {
    let s = taskbar_res_scale();
    if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, 7.0 * s, 7.0 * s, p.card_hover);
    }
    let txt = format!("{time_str} · {date_str}");
    c.draw_text(
        &txt,
        r.x + 4.0 * s,
        r.y,
        r.w - 8.0 * s,
        r.h,
        font,
        14.5 * s,
        true,
        p.text_primary,
        TextAlign::Center,
    );
}

fn draw_bell_button(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    font: &str,
    r: RectF,
    notif_count: usize,
    agent_attention: bool,
    hovered: bool,
) {
    let s = taskbar_res_scale();
    if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, 7.0 * s, 7.0 * s, p.card_hover);
    }
    let cx = r.x + r.w * 0.5;
    let cy = r.y + r.h * 0.5;
    let col = if agent_attention || hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    draw_icon(c, IconId::Bell, cx, cy, 17.0 * s, col, 1.45);

    if notif_count > 0 || agent_attention {
        let bx = cx + 7.0 * s;
        let by = cy - 7.0 * s;
        c.fill_circle(bx, by, 6.5 * s, Rgba::WHITE);
        if notif_count > 0 {
            let label = if notif_count > 9 {
                "9+".to_string()
            } else {
                notif_count.to_string()
            };
            c.draw_text(
                &label,
                bx - 6.0 * s,
                by - 6.0 * s,
                12.0 * s,
                12.0 * s,
                font,
                9.5 * s,
                true,
                Rgba::from_hex(0x060608),
                TextAlign::Center,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_tooltip_near(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    font: &str,
    target: RectF,
    bar: RectF,
    win_w: f32,
    win_h: f32,
    cfg: &AppConfig,
    text: &str,
) {
    let s = taskbar_res_scale();
    let tip_fs = 13.0 * s;
    let (tw, _) = c.measure_text(text, font, tip_fs, false, 280.0 * s, 24.0 * s);
    let pill_w = (tw + 18.0 * s).clamp(56.0 * s, 280.0 * s);
    let pill_h = 26.0 * s;

    let (tx, ty) = match cfg.taskbar_position {
        TaskbarPosition::Top => {
            let x = (target.x + target.w * 0.5 - pill_w * 0.5)
                .clamp(4.0, (win_w - pill_w - 4.0).max(4.0));
            let y = (bar.y + bar.h + 4.0).min(win_h - pill_h - 1.0);
            (x, y)
        }
        TaskbarPosition::Detached if !cfg.taskbar_detached_vertical => {
            let x = (target.x + target.w * 0.5 - pill_w * 0.5)
                .clamp(4.0, (win_w - pill_w - 4.0).max(4.0));
            let y = (bar.y + bar.h + 4.0).min(win_h - pill_h - 1.0);
            (x, y)
        }
        TaskbarPosition::Bottom => {
            let x = (target.x + target.w * 0.5 - pill_w * 0.5)
                .clamp(4.0, (win_w - pill_w - 4.0).max(4.0));
            let y = (bar.y - pill_h - 4.0).max(1.0);
            (x, y)
        }
        TaskbarPosition::Right => {
            let x = (bar.x - pill_w - 6.0 * s).max(2.0);
            let y = (target.y + target.h * 0.5 - pill_h * 0.5)
                .clamp(4.0, (win_h - pill_h - 4.0).max(4.0));
            (x, y)
        }
        TaskbarPosition::Detached if cfg.taskbar_detached_vertical && bar.x > 1.0 => {
            let x = (bar.x - pill_w - 6.0 * s).max(2.0);
            let y = (target.y + target.h * 0.5 - pill_h * 0.5)
                .clamp(4.0, (win_h - pill_h - 4.0).max(4.0));
            (x, y)
        }
        _ => {
            let x = (bar.x + bar.w + 6.0 * s).min((win_w - pill_w - 2.0).max(2.0));
            let y = (target.y + target.h * 0.5 - pill_h * 0.5)
                .clamp(4.0, (win_h - pill_h - 4.0).max(4.0));
            (x, y)
        }
    };

    c.fill_rounded_rect(
        tx,
        ty,
        pill_w,
        pill_h,
        8.0 * s,
        8.0 * s,
        p.bg.with_alpha(0.95),
    );
    c.stroke_rounded_rect(tx, ty, pill_w, pill_h, 8.0 * s, 8.0 * s, 1.0, p.border);
    c.draw_text(
        text,
        tx + 8.0 * s,
        ty,
        pill_w - 16.0 * s,
        pill_h,
        font,
        tip_fs,
        false,
        p.text_primary,
        TextAlign::Center,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_window_preview_card(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    font: &str,
    target: RectF,
    bar: RectF,
    win_w: f32,
    win_h: f32,
    cfg: &AppConfig,
    title: &str,
    thumb: Option<&(u32, u32, Vec<u8>)>,
    preview_t: f32,
    hover_pos: Option<(f32, f32)>,
) -> RectF {
    let s = taskbar_res_scale();
    let e = 1.0 - (1.0 - preview_t.clamp(0.0, 1.0)).powi(3);
    let slide = (1.0 - e) * 6.0 * s;
    let card_w = (190.0 * s).min((win_w - 8.0).max(120.0));
    let has_thumb = thumb.is_some();
    let card_h = if has_thumb { 118.0 * s } else { 42.0 * s };

    let (cx, cy) = match cfg.taskbar_position {
        TaskbarPosition::Top => {
            let x = (target.x + target.w * 0.5 - card_w * 0.5)
                .clamp(4.0, (win_w - card_w - 4.0).max(4.0));
            let y = bar.y + bar.h + 8.0 * s - slide;
            (x, y)
        }
        TaskbarPosition::Detached if !cfg.taskbar_detached_vertical => {
            let x = (target.x + target.w * 0.5 - card_w * 0.5)
                .clamp(4.0, (win_w - card_w - 4.0).max(4.0));
            let y = bar.y + bar.h + 8.0 * s - slide;
            (x, y)
        }
        TaskbarPosition::Bottom => {
            let x = (target.x + target.w * 0.5 - card_w * 0.5)
                .clamp(4.0, (win_w - card_w - 4.0).max(4.0));
            let y = (bar.y - card_h - 8.0 * s + slide).max(1.0);
            (x, y)
        }
        TaskbarPosition::Right => {
            let x = (bar.x - card_w - 8.0 * s + slide).max(2.0);
            let y = (target.y + target.h * 0.5 - card_h * 0.5)
                .clamp(4.0, (win_h - card_h - 4.0).max(4.0));
            (x, y)
        }
        TaskbarPosition::Detached if cfg.taskbar_detached_vertical && bar.x > 1.0 => {
            let x = (bar.x - card_w - 8.0 * s + slide).max(2.0);
            let y = (target.y + target.h * 0.5 - card_h * 0.5)
                .clamp(4.0, (win_h - card_h - 4.0).max(4.0));
            (x, y)
        }
        _ => {
            let x = (bar.x + bar.w + 8.0 * s - slide).min((win_w - card_w - 2.0).max(2.0));
            let y = (target.y + target.h * 0.5 - card_h * 0.5)
                .clamp(4.0, (win_h - card_h - 4.0).max(4.0));
            (x, y)
        }
    };

    c.set_alpha_mul(e);
    let r = 10.0 * s;
    c.fill_rounded_rect(cx, cy, card_w, card_h, r, r, p.bg.with_alpha(0.96));
    c.stroke_rounded_rect(
        cx + 0.5,
        cy + 0.5,
        card_w - 1.0,
        card_h - 1.0,
        r,
        r,
        1.0,
        Rgba::from_hex_alpha(0xFFFFFF, 0.20),
    );

    let hdr_h = 24.0 * s;
    let close_sz = 18.0 * s;
    let close_rect = RectF::new(
        cx + card_w - close_sz - 6.0 * s,
        cy + (hdr_h - close_sz) * 0.5,
        close_sz,
        close_sz,
    );
    let close_hov = is_hovered(hover_pos, close_rect);
    if close_hov {
        c.fill_rounded_rect(
            close_rect.x,
            close_rect.y,
            close_rect.w,
            close_rect.h,
            5.0,
            5.0,
            Rgba::from_hex_alpha(0xFF453A, 0.35),
        );
    }
    draw_icon(
        c,
        IconId::Close,
        close_rect.x + close_rect.w * 0.5,
        close_rect.y + close_rect.h * 0.5,
        9.0 * s,
        if close_hov {
            Rgba::WHITE
        } else {
            p.text_secondary
        },
        1.4,
    );
    c.draw_text(
        title,
        cx + 8.0 * s,
        cy + 2.0 * s,
        card_w - close_sz - 20.0 * s,
        hdr_h,
        font,
        12.0 * s,
        true,
        p.text_primary,
        TextAlign::Left,
    );

    if let Some((tw, th, ref rgba)) = thumb {
        let tx = cx + 6.0 * s;
        let ty = cy + hdr_h + 2.0 * s;
        let t_w = card_w - 12.0 * s;
        let t_h = card_h - hdr_h - 8.0 * s;
        c.draw_rgba_bitmap(rgba, *tw, *th, tx, ty, t_w, t_h, 6.0 * s);
        c.stroke_rounded_rect(
            tx,
            ty,
            t_w,
            t_h,
            6.0 * s,
            6.0 * s,
            0.8,
            Rgba::from_hex_alpha(0xFFFFFF, 0.12),
        );
    }

    c.set_alpha_mul(1.0);
    close_rect
}

pub(super) fn capture_window_thumbnail_rgba(
    hwnd_val: isize,
    dst_w: u32,
    dst_h: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsWindow};
    let hwnd = HWND(hwnd_val as *mut c_void);
    unsafe {
        if !IsWindow(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_err() {
            return None;
        }
        let src_w = rc.right - rc.left;
        let src_h = rc.bottom - rc.top;
        if src_w < 32 || src_h < 32 {
            return None;
        }

        let screen_dc = GetDC(HWND::default());
        if screen_dc.0.is_null() {
            return None;
        }
        let src_dc = CreateCompatibleDC(screen_dc);
        let dst_dc = CreateCompatibleDC(screen_dc);
        let src_bmp = CreateCompatibleBitmap(screen_dc, src_w, src_h);
        let dst_bmp = CreateCompatibleBitmap(screen_dc, dst_w as i32, dst_h as i32);
        if src_dc.0.is_null() || dst_dc.0.is_null() || src_bmp.0.is_null() || dst_bmp.0.is_null() {
            if !src_bmp.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(src_bmp.0));
            }
            if !dst_bmp.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(dst_bmp.0));
            }
            if !src_dc.0.is_null() {
                let _ = DeleteDC(src_dc);
            }
            if !dst_dc.0.is_null() {
                let _ = DeleteDC(dst_dc);
            }
            ReleaseDC(HWND::default(), screen_dc);
            return None;
        }

        let old_src = SelectObject(src_dc, HGDIOBJ(src_bmp.0));
        let old_dst = SelectObject(dst_dc, HGDIOBJ(dst_bmp.0));

        // PW_RENDERFULLCONTENT = 2 captures DWM/DirectComposition-backed windows cleanly
        let ok = PrintWindow(
            hwnd,
            src_dc,
            windows::Win32::Storage::Xps::PRINT_WINDOW_FLAGS(2),
        )
        .as_bool();
        let mut rgba = None;
        if ok {
            let _ = SetStretchBltMode(dst_dc, HALFTONE);
            let _ = StretchBlt(
                dst_dc,
                0,
                0,
                dst_w as i32,
                dst_h as i32,
                src_dc,
                0,
                0,
                src_w,
                src_h,
                SRCCOPY,
            );
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: dst_w as i32,
                    biHeight: -(dst_h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut buf = vec![0u8; (dst_w * dst_h * 4) as usize];
            if GetDIBits(
                dst_dc,
                dst_bmp,
                0,
                dst_h,
                Some(buf.as_mut_ptr() as *mut c_void),
                &mut bi,
                DIB_RGB_COLORS,
            ) != 0
            {
                let mut has_non_black = false;
                for px in buf.chunks_exact_mut(4) {
                    let b = px[0];
                    let g = px[1];
                    let r = px[2];
                    if r > 2 || g > 2 || b > 2 {
                        has_non_black = true;
                    }
                    px[0] = r;
                    px[1] = g;
                    px[2] = b;
                    px[3] = 255;
                }
                if has_non_black {
                    rgba = Some((dst_w, dst_h, buf));
                }
            }
        }

        SelectObject(src_dc, old_src);
        SelectObject(dst_dc, old_dst);
        let _ = DeleteObject(HGDIOBJ(src_bmp.0));
        let _ = DeleteObject(HGDIOBJ(dst_bmp.0));
        let _ = DeleteDC(src_dc);
        let _ = DeleteDC(dst_dc);
        ReleaseDC(HWND::default(), screen_dc);
        rgba
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_floating_badge(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    font: &str,
    bar: RectF,
    win_w: f32,
    win_h: f32,
    cfg: &AppConfig,
    text: &str,
    accent: bool,
) {
    let s = taskbar_res_scale();
    let badge_fs = 13.0 * s;
    let (tw, _) = c.measure_text(text, font, badge_fs, true, 300.0 * s, 24.0 * s);
    let pill_w = (tw + 22.0 * s).clamp(96.0 * s, win_w.max(96.0) - 8.0);
    let pill_h = 26.0 * s;
    let tx = (bar.x + (bar.w - pill_w) * 0.5).clamp(4.0, (win_w - pill_w - 4.0).max(4.0));
    let ty = if cfg.taskbar_position == TaskbarPosition::Bottom {
        (bar.y - pill_h - 4.0).max(1.0)
    } else {
        (bar.y + bar.h + 4.0).min((win_h - pill_h - 1.0).max(1.0))
    };
    let fill = if accent { p.accent } else { p.bg };
    let fg = if accent {
        Rgba::from_hex(0x0A0B0F)
    } else {
        p.text_primary
    };
    c.fill_rounded_rect(tx, ty, pill_w, pill_h, 8.0 * s, 8.0 * s, fill);
    c.draw_text(
        text,
        tx + 8.0 * s,
        ty,
        pill_w - 16.0 * s,
        pill_h,
        font,
        badge_fs,
        true,
        fg,
        TextAlign::Center,
    );
}

fn is_hovered(hover: Option<(f32, f32)>, r: RectF) -> bool {
    hover.map(|(x, y)| r.contains(x, y)).unwrap_or(false)
}
