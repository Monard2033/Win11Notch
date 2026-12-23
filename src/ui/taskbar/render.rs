use std::ffi::c_void;
use std::mem::size_of;
use std::ops::Range;

use chrono::{Datelike, NaiveDate, TimeDelta};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HALFTONE, HGDIOBJ, SRCCOPY,
};
use windows::Win32::Storage::Xps::PrintWindow;

use crate::config::{AppConfig, IslandAlignment, IslandShape, TaskbarLayout, TaskbarPosition};
use crate::services::calendar::CalendarEvent;
use crate::services::virtual_desktop::VirtualDesktopInfo;
use crate::state::{BackgroundApp, InputLang, NetworkKind, NetworkStatus};
use crate::theme::{Rgba, SurfacePalette};
use crate::ui::icons::{draw_icon, IconId};
use crate::win32::d2d::{Canvas, NotchEdge, TextAlign};

use super::geometry::{
    bar_corner_radius, taskbar_res_scale, HorizDockMetrics, VertDockMetrics, APPS_PANEL_CELL,
    APPS_PANEL_COLS, APPS_PANEL_GAP, APPS_PANEL_MAX, MAX_VDESKTOP_PILLS,
};
use super::{
    CalendarHitRegion, CalendarHitTarget, DisplayApp, HitRegion, HitTarget, RectF, SPLIT_GAP_W,
};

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
    net: &NetworkStatus,
    extras: &TrayExtras,
    time_str: &str,
    date_str: &str,
    island_w: f32,
    vdesktop: VirtualDesktopInfo,
    pinned_drag_src: Option<usize>,
    apps_panel_open: bool,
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
        p.ink(0.18)
    } else {
        p.ink(0.16)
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
            c.fill_notch_path(
                lw.x,
                lw.y,
                lw.w,
                lw.h,
                sh_r,
                pill_r,
                NotchEdge::Top,
                p.bg,
                Some((1.0, border_col)),
            );
            c.fill_notch_path(
                rw.x,
                rw.y,
                rw.w,
                rw.h,
                sh_r,
                pill_r,
                NotchEdge::Top,
                p.bg,
                Some((1.0, border_col)),
            );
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
        // Reserved strip below the Top Bar (bar + split margin + notch overhang) is computed in taskbar/mod.rs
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
        regions.push(HitRegion {
            rect: bar,
            target: HitTarget::Background,
            tooltip: None,
        });
        (bar, bar)
    };

    // --- LEFT SIDE: Drag grip + Start + Running/Pinned Apps ---
    let m = HorizDockMetrics::from_height(cfg, bar.h);
    let cy = bar.y + bar.h * 0.5;
    let pad_l = 12.0 + ((bar.h - 35.0).max(0.0) / 65.0) * 6.0;
    let mut x = left_wing.x + pad_l;

    // Drag/Detach grip
    let grip_w = m.grip_w;
    let btn_sz = m.btn_sz;
    let grip_rect = RectF::new(x, cy - btn_sz * 0.5, grip_w, btn_sz);
    draw_drag_grip(c, p, grip_rect, false, is_hovered(hover_pos, grip_rect));
    regions.push(HitRegion {
        rect: grip_rect,
        target: HitTarget::DragHandle,
        tooltip: Some("Drag to detach Taskbar (Right-click: Cycle edge)".to_string()),
    });
    x += grip_w + 4.0;

    // Start button (centered on cy)
    let start_rect = RectF::new(x, cy - btn_sz * 0.5, btn_sz, btn_sz);
    draw_start_button(c, p, start_rect, is_hovered(hover_pos, start_rect));
    regions.push(HitRegion {
        rect: start_rect,
        target: HitTarget::StartButton,
        tooltip: Some("Start (Right-click: Windows Start)".to_string()),
    });
    x += btn_sz + 6.0;

    let clock_w = if bar.h >= 40.0 {
        m.clock_w
    } else {
        m.clock_w.max(122.0)
    };
    let right_reserve = m.bell_w
        + clock_w
        + m.btn_sz * 3.0
        + extras_width(c, font, &m, extras)
        + if cfg.taskbar_show_desktop_btn {
            m.strip_w + 8.0
        } else {
            0.0
        }
        + 40.0;
    let max_app_right = if is_split {
        left_wing.x + left_wing.w - 14.0
    } else if cfg.island_enabled
        && cfg.island_alignment == IslandAlignment::Center
        && bar.w >= 960.0
    {
        (bar.x + bar.w * 0.5 - 144.0 * s).min(bar.x + bar.w - right_reserve)
    } else {
        bar.x + bar.w - right_reserve
    };

    // Virtual Desktop pills (`1 · 2 · 3`) when multiple desktops exist
    if vdesktop.count > 1 {
        x = draw_vdesktop_pills(
            c,
            p,
            font,
            x,
            cy,
            &m,
            max_app_right,
            vdesktop,
            hover_pos,
            regions,
        );
    }

    // Subtle divider
    let div_h = (bar.h * 0.56).clamp(18.0, 48.0);
    c.fill_rect(x, cy - div_h * 0.5, 1.0, div_h, p.border);
    x += 9.0;

    let slot_sz = m.slot_sz;
    let slot_pitch = m.slot_pitch;
    for app in apps {
        if x + slot_sz > max_app_right {
            break;
        }
        let slot = RectF::new(x, cy - slot_sz * 0.5, slot_sz, slot_sz);
        let is_drag_src = app.pinned_idx.is_some() && app.pinned_idx == pinned_drag_src;
        draw_app_slot(
            c,
            p,
            font,
            slot,
            app,
            is_hovered(hover_pos, slot),
            false,
            true,
            is_drag_src,
        );
        let tip = if app.is_pinned {
            format!("{} (Drag: reorder · Right-click: Jump List)", app.title)
        } else {
            format!("{} (Right-click: Jump List)", app.title)
        };
        regions.push(HitRegion {
            rect: slot,
            target: HitTarget::AppItem {
                hwnd: app.hwnd,
                exe_path: app.exe_path.clone(),
                name: app.name.clone(),
                is_pinned: app.is_pinned,
                pinned_idx: app.pinned_idx,
                group: app.group.clone(),
            },
            tooltip: Some(tip),
        });
        x += slot_pitch;
    }

    // --- RIGHT SIDE (laid out from right edge inward) ---
    let mut rx = right_wing.x + right_wing.w - 12.0;
    if cfg.taskbar_show_desktop_btn {
        let strip_w = m.strip_w;
        let strip = RectF::new(
            right_wing.x + right_wing.w - strip_w,
            right_wing.y,
            strip_w,
            right_wing.h,
        );
        if is_hovered(hover_pos, strip) {
            c.fill_rect(strip.x, strip.y, strip.w, strip.h, p.ink(0.12));
        }
        c.fill_rect(
            strip.x,
            strip.y + 6.0,
            1.0,
            (strip.h - 12.0).max(4.0),
            p.ink(0.16),
        );
        regions.push(HitRegion {
            rect: strip,
            target: HitTarget::ShowDesktop,
            tooltip: Some("Show Desktop".to_string()),
        });
        rx = strip.x - 8.0;
    }
    let min_right_x = if is_split {
        right_wing.x + 12.0
    } else if cfg.island_enabled
        && cfg.island_alignment == IslandAlignment::Center
        && bar.w >= 960.0
    {
        bar.x + bar.w * 0.5 + 144.0 * s
    } else {
        x + 14.0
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
        rx -= btn_sz + 4.0;
    }

    // 2. Clock & Date pill
    let pill_h = (bar.h - 4.0).clamp(28.0, 60.0);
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
            tooltip: Some("Calendar & Events (Right-click: Action Center)".to_string()),
        });
        rx -= clock_w + 6.0;
    }

    // 3. Network (Wi-Fi / Ethernet) — replaces the old Settings gear (Settings stays
    // reachable from the Island header, Start, tray and Alt+Shift+S) and the Detach
    // button (the left grip already detaches by drag; right-click it to cycle edges).
    let net_rect = RectF::new(rx - btn_sz, cy - btn_sz * 0.5, btn_sz, btn_sz);
    if net_rect.x >= min_right_x {
        draw_network_button(c, p, net_rect, net, is_hovered(hover_pos, net_rect));
        regions.push(HitRegion {
            rect: net_rect,
            target: HitTarget::Network,
            tooltip: Some(network_tooltip(net)),
        });
        rx -= btn_sz + 4.0;
    }

    // 4. Battery (laptops only)
    if let Some((pct, charging)) = extras.battery {
        let bw = battery_width(c, font, &m);
        let bat_rect = RectF::new(rx - bw, cy - btn_sz * 0.5, bw, btn_sz);
        if bat_rect.x >= min_right_x {
            draw_battery_button(
                c,
                p,
                font,
                bat_rect,
                pct,
                charging,
                is_hovered(hover_pos, bat_rect),
            );
            regions.push(HitRegion {
                rect: bat_rect,
                target: HitTarget::Battery,
                tooltip: Some(format!(
                    "Battery {:.0}%{} (Click: Battery settings)",
                    pct.clamp(0.0, 100.0),
                    if charging { " · charging" } else { "" }
                )),
            });
            rx -= bw + 4.0;
        }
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
        rx -= btn_sz + 4.0;
    }

    // 5b. Keyboard layout (input language)
    if !extras.lang.code.is_empty() {
        let lw = lang_width(c, font, &m, &extras.lang);
        let lang_rect = RectF::new(rx - lw, cy - btn_sz * 0.5, lw, btn_sz);
        if lang_rect.x >= min_right_x {
            draw_lang_button(
                c,
                p,
                font,
                lang_rect,
                &extras.lang,
                is_hovered(hover_pos, lang_rect),
            );
            regions.push(HitRegion {
                rect: lang_rect,
                target: HitTarget::InputLang,
                tooltip: Some(format!(
                    "{} (Click: switch layout · Win+Space)",
                    if extras.lang.name.is_empty() {
                        &extras.lang.code
                    } else {
                        &extras.lang.name
                    }
                )),
            });
            rx -= lw + 4.0;
        }
    }

    // 6. Expandable open-apps panel (with the Windows Settings shortcut)
    let apps_btn = RectF::new(rx - btn_sz, cy - btn_sz * 0.5, btn_sz, btn_sz);
    if apps_btn.x >= min_right_x {
        draw_apps_button(
            c,
            p,
            apps_btn,
            apps_panel_open,
            is_hovered(hover_pos, apps_btn),
        );
        regions.push(HitRegion {
            rect: apps_btn,
            target: HitTarget::ToggleAppsPanel,
            tooltip: Some("Background apps & Windows Settings".to_string()),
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
    net: &NetworkStatus,
    time_str: &str,
    date_str: &str,
    vdesktop: VirtualDesktopInfo,
    pinned_drag_src: Option<usize>,
    apps_panel_open: bool,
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

    let m = HorizDockMetrics::from_height(cfg, bar.h);
    let cy = bar.y + bar.h * 0.5;
    let mut x = bar.x + m.pad_x;

    // Drag handle
    let grip = RectF::new(x, cy - m.btn_sz * 0.5, m.grip_w, m.btn_sz);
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
    x += m.grip_w + 4.0;

    // Orientation rotate toggle when Detached
    if detached {
        let rot = RectF::new(x, cy - m.rot_w * 0.5, m.rot_w, m.rot_w);
        draw_rotate_button(c, p, font, rot, false, is_hovered(hover_pos, rot));
        regions.push(HitRegion {
            rect: rot,
            target: HitTarget::RotateDetached,
            tooltip: Some("Switch to Vertical dock".to_string()),
        });
        x += m.rot_w + 4.0;
    }

    // Start button
    let start_r = RectF::new(x, cy - m.btn_sz * 0.5, m.btn_sz, m.btn_sz);
    draw_start_button(c, p, start_r, is_hovered(hover_pos, start_r));
    regions.push(HitRegion {
        rect: start_r,
        target: HitTarget::StartButton,
        tooltip: Some("Start".to_string()),
    });
    x += m.btn_sz + 6.0;

    // Reserve right side controls first so we know exact space for pills + apps
    let mut right_needed = m.bell_w
        + 4.0
        + m.clock_w
        + 6.0
        + (m.btn_sz + 4.0) * 4.0
        + if cfg.taskbar_show_desktop_btn {
            m.strip_w + 8.0
        } else {
            0.0
        }
        + m.pad_x
        + 6.0;
    if cfg.taskbar_show_metrics {
        right_needed += m.metrics_w + 6.0;
    }
    if cfg.taskbar_show_media && media_has_session {
        right_needed += m.media_max_w + 6.0;
    }
    let max_app_right = (bar.x + bar.w - right_needed).max(x + m.slot_pitch);

    if vdesktop.count > 1 {
        x = draw_vdesktop_pills(
            c,
            p,
            font,
            x,
            cy,
            &m,
            max_app_right,
            vdesktop,
            hover_pos,
            regions,
        );
    }

    let div_h = (bar.h * 0.56).clamp(18.0, 48.0);
    c.fill_rect(x, cy - div_h * 0.5, 1.0, div_h, p.border);
    x += 8.0;

    for app in apps {
        if x + m.slot_sz > max_app_right {
            break;
        }
        let slot = RectF::new(x, cy - m.slot_sz * 0.5, m.slot_sz, m.slot_sz);
        let is_drag_src = app.pinned_idx.is_some() && app.pinned_idx == pinned_drag_src;
        draw_app_slot(
            c,
            p,
            font,
            slot,
            app,
            is_hovered(hover_pos, slot),
            false,
            false,
            is_drag_src,
        );
        regions.push(HitRegion {
            rect: slot,
            target: HitTarget::AppItem {
                hwnd: app.hwnd,
                exe_path: app.exe_path.clone(),
                name: app.name.clone(),
                is_pinned: app.is_pinned,
                pinned_idx: app.pinned_idx,
                group: app.group.clone(),
            },
            tooltip: Some(app.title.clone()),
        });
        x += m.slot_pitch;
    }

    // Right section (from right edge inward)
    let mut rx = bar.x + bar.w - m.pad_x;
    if cfg.taskbar_show_desktop_btn {
        let strip_w = m.strip_w;
        let strip = RectF::new(bar.x + bar.w - strip_w, bar.y, strip_w, bar.h);
        if is_hovered(hover_pos, strip) {
            c.fill_rect(strip.x, strip.y, strip.w, strip.h, p.ink(0.12));
        }
        c.fill_rect(
            strip.x,
            strip.y + 6.0,
            1.0,
            (strip.h - 12.0).max(4.0),
            p.ink(0.16),
        );
        regions.push(HitRegion {
            rect: strip,
            target: HitTarget::ShowDesktop,
            tooltip: Some("Show Desktop".to_string()),
        });
        rx = strip.x - 8.0;
    }
    let min_rx = x + 6.0;

    let bell = RectF::new(rx - m.bell_w, cy - m.bell_w * 0.5, m.bell_w, m.bell_w);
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
        rx -= m.bell_w + 4.0;
    }

    let pill_h = (bar.h - 7.0).clamp(26.0, 50.0);
    let clock = RectF::new(rx - m.clock_w, cy - pill_h * 0.5, m.clock_w, pill_h);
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
            tooltip: Some("Calendar & Events (Right-click: Action Center)".to_string()),
        });
        rx -= m.clock_w + 6.0;
    }

    let net_rect = RectF::new(rx - m.btn_sz, cy - m.btn_sz * 0.5, m.btn_sz, m.btn_sz);
    if net_rect.x >= min_rx {
        draw_network_button(c, p, net_rect, net, is_hovered(hover_pos, net_rect));
        regions.push(HitRegion {
            rect: net_rect,
            target: HitTarget::Network,
            tooltip: Some(network_tooltip(net)),
        });
        rx -= m.btn_sz + 4.0;
    }

    let dock = RectF::new(rx - m.btn_sz, cy - m.btn_sz * 0.5, m.btn_sz, m.btn_sz);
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
        rx -= m.btn_sz + 4.0;
    }

    let vol = RectF::new(rx - m.btn_sz, cy - m.btn_sz * 0.5, m.btn_sz, m.btn_sz);
    if vol.x >= min_rx {
        draw_volume_button(c, p, vol, audio_muted, is_hovered(hover_pos, vol));
        regions.push(HitRegion {
            rect: vol,
            target: HitTarget::VolumeQuick,
            tooltip: Some("Audio Controls".to_string()),
        });
        rx -= m.btn_sz + 4.0;
    }

    let apps_btn = RectF::new(rx - m.btn_sz, cy - m.btn_sz * 0.5, m.btn_sz, m.btn_sz);
    if apps_btn.x >= min_rx {
        draw_apps_button(
            c,
            p,
            apps_btn,
            apps_panel_open,
            is_hovered(hover_pos, apps_btn),
        );
        regions.push(HitRegion {
            rect: apps_btn,
            target: HitTarget::ToggleAppsPanel,
            tooltip: Some("Background apps & Windows Settings".to_string()),
        });
        rx -= m.btn_sz + 4.0;
    }

    if cfg.taskbar_show_metrics {
        let met = RectF::new(rx - m.metrics_w, cy - pill_h * 0.5, m.metrics_w, pill_h);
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
            rx -= m.metrics_w + 6.0;
        }
    }

    if cfg.taskbar_show_media && media_has_session {
        let avail = rx - min_rx;
        let mw = avail.clamp(0.0, m.media_max_w);
        if mw >= 48.0 {
            let med = RectF::new(rx - mw, cy - pill_h * 0.5, mw, pill_h);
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
    net: &NetworkStatus,
    time_str: &str,
    date_str: &str,
    pinned_drag_src: Option<usize>,
    hover_pos: Option<(f32, f32)>,
    snap_preview: Option<TaskbarPosition>,
    regions: &mut Vec<HitRegion>,
) {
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

    let m = VertDockMetrics::from_width(cfg, bar.w);
    let cx = bar.x + bar.w * 0.5;
    let mut y = bar.y + m.pad_y;

    // Drag grip
    let grip_w = m.btn_sz;
    let grip = RectF::new(cx - grip_w * 0.5, y, grip_w, m.grip_h);
    draw_drag_grip(c, p, grip, true, is_hovered(hover_pos, grip));
    regions.push(HitRegion {
        rect: grip,
        target: HitTarget::DragHandle,
        tooltip: Some("Drag to move or snap".to_string()),
    });
    y += m.grip_h + 4.0;

    // Rotate orientation toggle when Detached
    if detached {
        let rot = RectF::new(cx - m.rot_h * 0.5, y, m.rot_h, m.rot_h);
        draw_rotate_button(c, p, font, rot, true, is_hovered(hover_pos, rot));
        regions.push(HitRegion {
            rect: rot,
            target: HitTarget::RotateDetached,
            tooltip: Some("Switch to Horizontal dock".to_string()),
        });
        y += m.rot_h + 4.0;
    }

    // Start button
    let start_r = RectF::new(cx - m.start_sz * 0.5, y, m.start_sz, m.start_sz);
    draw_start_button(c, p, start_r, is_hovered(hover_pos, start_r));
    regions.push(HitRegion {
        rect: start_r,
        target: HitTarget::StartButton,
        tooltip: Some("Start".to_string()),
    });
    y += m.start_sz + 5.0;

    let div_w = (bar.w * 0.45).clamp(16.0, 48.0);
    c.fill_rect(cx - div_w * 0.5, y, div_w, 1.0, p.border);
    y += 7.0;

    // Calculate bottom cluster height
    let mut bottom_needed = m.pad_y
        + (m.btn_sz + 4.0) * 4.0
        + m.clock_h
        + 4.0
        + if cfg.taskbar_show_desktop_btn {
            m.strip_h + 8.0
        } else {
            0.0
        };
    if cfg.taskbar_show_metrics {
        bottom_needed += m.met_h + 4.0;
    }
    if cfg.taskbar_show_media && media_has_session {
        bottom_needed += m.btn_sz + 4.0;
    }
    let max_app_bottom = (bar.y + bar.h - bottom_needed).max(y + m.slot_pitch);

    for app in apps {
        if y + m.slot_sz > max_app_bottom {
            break;
        }
        let slot = RectF::new(cx - m.slot_sz * 0.5, y, m.slot_sz, m.slot_sz);
        let is_drag_src = app.pinned_idx.is_some() && app.pinned_idx == pinned_drag_src;
        draw_app_slot(
            c,
            p,
            font,
            slot,
            app,
            is_hovered(hover_pos, slot),
            true,
            !is_right,
            is_drag_src,
        );
        regions.push(HitRegion {
            rect: slot,
            target: HitTarget::AppItem {
                hwnd: app.hwnd,
                exe_path: app.exe_path.clone(),
                name: app.name.clone(),
                is_pinned: app.is_pinned,
                pinned_idx: app.pinned_idx,
                group: app.group.clone(),
            },
            tooltip: Some(app.title.clone()),
        });
        y += m.slot_pitch;
    }

    // Bottom vertical cluster (from bottom edge upward)
    let mut by = bar.y + bar.h - m.pad_y;
    if cfg.taskbar_show_desktop_btn {
        let strip_h = m.strip_h;
        let strip = RectF::new(bar.x, bar.y + bar.h - strip_h, bar.w, strip_h);
        if is_hovered(hover_pos, strip) {
            c.fill_rect(strip.x, strip.y, strip.w, strip.h, p.ink(0.12));
        }
        c.fill_rect(
            strip.x + 6.0,
            strip.y,
            (strip.w - 12.0).max(4.0),
            1.0,
            p.ink(0.16),
        );
        regions.push(HitRegion {
            rect: strip,
            target: HitTarget::ShowDesktop,
            tooltip: Some("Show Desktop".to_string()),
        });
        by = strip.y - 8.0;
    }
    let min_by = y + 6.0;

    let bell = RectF::new(cx - m.btn_sz * 0.5, by - m.btn_sz, m.btn_sz, m.btn_sz);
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
        by -= m.btn_sz + 4.0;
    }

    let clock = RectF::new(cx - m.clock_w * 0.5, by - m.clock_h, m.clock_w, m.clock_h);
    if clock.y >= min_by {
        if is_hovered(hover_pos, clock) {
            c.fill_rounded_rect(clock.x, clock.y, clock.w, clock.h, 8.0, 8.0, p.card_hover);
        }
        let time_fs = (m.clock_w * 0.25).clamp(9.5, 19.0);
        let date_fs = (m.clock_w * 0.19).clamp(8.0, 15.5);
        let top_h = m.clock_h * 0.52;
        let bot_h = m.clock_h - top_h;
        c.draw_text(
            time_str,
            clock.x + 1.0,
            clock.y + 2.0,
            (clock.w - 2.0).max(8.0),
            top_h,
            font,
            time_fs,
            true,
            p.text_primary,
            TextAlign::Center,
        );
        c.draw_text(
            date_str,
            clock.x + 1.0,
            clock.y + top_h - 1.0,
            (clock.w - 2.0).max(8.0),
            bot_h,
            font,
            date_fs,
            false,
            p.text_muted,
            TextAlign::Center,
        );
        regions.push(HitRegion {
            rect: clock,
            target: HitTarget::ClockDate,
            tooltip: Some("Calendar & Events (Right-click: Action Center)".to_string()),
        });
        by -= m.clock_h + 4.0;
    }

    let net_rect = RectF::new(cx - m.btn_sz * 0.5, by - m.btn_sz, m.btn_sz, m.btn_sz);
    if net_rect.y >= min_by {
        draw_network_button(c, p, net_rect, net, is_hovered(hover_pos, net_rect));
        regions.push(HitRegion {
            rect: net_rect,
            target: HitTarget::Network,
            tooltip: Some(network_tooltip(net)),
        });
        by -= m.btn_sz + 4.0;
    }

    let dock = RectF::new(cx - m.btn_sz * 0.5, by - m.btn_sz, m.btn_sz, m.btn_sz);
    if dock.y >= min_by {
        draw_dock_button(c, p, dock, detached, is_hovered(hover_pos, dock));
        regions.push(HitRegion {
            rect: dock,
            target: HitTarget::DockToggle,
            tooltip: Some("Toggle Top Bar / Detached".to_string()),
        });
        by -= m.btn_sz + 4.0;
    }

    let vol = RectF::new(cx - m.btn_sz * 0.5, by - m.btn_sz, m.btn_sz, m.btn_sz);
    if vol.y >= min_by {
        draw_volume_button(c, p, vol, audio_muted, is_hovered(hover_pos, vol));
        regions.push(HitRegion {
            rect: vol,
            target: HitTarget::VolumeQuick,
            tooltip: Some("Audio Controls".to_string()),
        });
        by -= m.btn_sz + 4.0;
    }

    if cfg.taskbar_show_metrics {
        let met = RectF::new(cx - m.met_w * 0.5, by - m.met_h, m.met_w, m.met_h);
        if met.y >= min_by {
            let bg = if is_hovered(hover_pos, met) {
                p.card_hover
            } else {
                p.card
            };
            c.fill_rounded_rect(met.x, met.y, met.w, met.h, 8.0, 8.0, bg);
            let cpu_fs = (m.met_w * 0.24).clamp(9.5, 17.5);
            let ram_fs = (m.met_w * 0.21).clamp(9.0, 15.5);
            let half_h = m.met_h * 0.5;
            c.draw_text(
                &format!("{:.0}%", cpu_pct),
                met.x + 1.0,
                met.y + 1.5,
                (met.w - 2.0).max(8.0),
                half_h,
                font,
                cpu_fs,
                true,
                p.accent,
                TextAlign::Center,
            );
            c.draw_text(
                &format!("{:.0}%", ram_pct),
                met.x + 1.0,
                met.y + half_h - 1.5,
                (met.w - 2.0).max(8.0),
                half_h,
                font,
                ram_fs,
                false,
                p.text_secondary,
                TextAlign::Center,
            );
            regions.push(HitRegion {
                rect: met,
                target: HitTarget::MetricsPill,
                tooltip: Some(format!("CPU {:.0}% · RAM {:.0}%", cpu_pct, ram_pct)),
            });
            by -= m.met_h + 4.0;
        }
    }

    if cfg.taskbar_show_media && media_has_session {
        let med = RectF::new(cx - m.btn_sz * 0.5, by - m.btn_sz, m.btn_sz, m.btn_sz);
        if med.y >= min_by {
            let bg = if is_hovered(hover_pos, med) {
                p.card_hover
            } else if media_playing {
                p.ink(0.11)
            } else {
                p.card
            };
            c.fill_rounded_rect(med.x, med.y, med.w, med.h, 8.0, 8.0, bg);
            draw_icon(
                c,
                if media_playing {
                    IconId::Pause
                } else {
                    IconId::Play
                },
                med.x + med.w * 0.5,
                med.y + med.h * 0.5,
                (m.btn_sz * 0.46).clamp(11.0, 24.0),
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
    if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, 6.0, 6.0, p.card_hover);
    }
    let col = if hovered {
        p.text_primary
    } else {
        p.text_muted
    };
    let cx = r.x + r.w * 0.5;
    let cy = r.y + r.h * 0.5;
    let icon_sz = (r.w.min(r.h) * 0.65).clamp(12.0, 26.0);
    draw_icon(c, IconId::DragGrip, cx, cy, icon_sz, col, 1.45);
}

fn draw_start_button(c: &Canvas<'_>, p: &SurfacePalette, r: RectF, hovered: bool) {
    let rad = (r.w.min(r.h) * 0.28).clamp(6.0, 14.0);
    let bg = if hovered {
        p.card_hover
    } else {
        p.card.with_alpha(p.card.a * 0.65)
    };
    c.fill_rounded_rect(r.x, r.y, r.w, r.h, rad, rad, bg);
    let col = if hovered && !p.is_light {
        Rgba::WHITE
    } else {
        p.text_primary
    };
    let icon_sz = (r.w.min(r.h) * 0.58).clamp(14.0, 36.0);
    draw_icon(
        c,
        IconId::StartGrid,
        r.x + r.w * 0.5,
        r.y + r.h * 0.5,
        icon_sz,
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
    drag_source: bool,
) {
    let slot_min = r.w.min(r.h);
    let rad = (slot_min * 0.26).clamp(6.0, 14.0);
    if drag_source {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, rad, rad, p.accent.with_alpha(0.18));
        c.stroke_rounded_rect(
            r.x + 0.75,
            r.y + 0.75,
            r.w - 1.5,
            r.h - 1.5,
            rad,
            rad,
            1.4,
            p.accent.with_alpha(0.85),
        );
    } else if app.is_active {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, rad, rad, p.ink(0.12));
        c.stroke_rounded_rect(
            r.x + 0.5,
            r.y + 0.5,
            r.w - 1.0,
            r.h - 1.0,
            rad,
            rad,
            1.0,
            p.ink(0.18),
        );
    } else if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, rad, rad, p.ink(0.16));
        c.stroke_rounded_rect(
            r.x + 0.5,
            r.y + 0.5,
            r.w - 1.0,
            r.h - 1.0,
            rad,
            rad,
            1.0,
            p.ink(0.28),
        );
    }

    let base_icon = (slot_min * 0.72).clamp(16.0, 68.0);
    let icon_size = if hovered {
        (base_icon + (slot_min * 0.08).clamp(1.5, 4.5)).min(slot_min - 3.5)
    } else {
        base_icon
    };
    let pill_nudge = (slot_min * 0.032).clamp(0.75, 1.5);
    let mut ix = r.x + (r.w - icon_size) * 0.5;
    let mut iy = r.y + (r.h - icon_size) * 0.5;
    if vertical {
        ix += if indicator_on_inner {
            pill_nudge
        } else {
            -pill_nudge
        };
    } else {
        iy -= pill_nudge;
    }

    if let Some((iw, ih, ref rgba)) = app.icon_rgba {
        // Draw unclipped native icon silhouette using its true alpha channel.
        c.draw_rgba_bitmap(rgba, iw, ih, ix, iy, icon_size, icon_size, 0.0);
    } else {
        // Fallback crisp monochrome monogram pill
        let badge_col = if app.is_active { p.ink(0.18) } else { p.card };
        let badge_r = (icon_size * 0.24).clamp(4.0, 12.0);
        c.fill_rounded_rect(ix, iy, icon_size, icon_size, badge_r, badge_r, badge_col);
        c.stroke_rounded_rect(
            ix, iy, icon_size, icon_size, badge_r, badge_r, 1.0, p.border,
        );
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
            (icon_size * 0.56).clamp(11.0, 32.0),
            true,
            p.text_primary,
            TextAlign::Center,
        );
    }

    // Window-count badge for grouped apps (top-right corner of the icon).
    if app.group.len() > 1 {
        let label = if app.group.len() > 9 {
            "9+".to_string()
        } else {
            app.group.len().to_string()
        };
        let bh = (slot_min * 0.34).clamp(11.0, 18.0);
        let bw = if label.len() > 1 { bh * 1.45 } else { bh };
        let bx = (ix + icon_size - bw * 0.62).min(r.x + r.w - bw);
        let by = (iy - bh * 0.30).max(r.y);
        c.fill_rounded_rect(
            bx - 1.2,
            by - 1.2,
            bw + 2.4,
            bh + 2.4,
            (bh + 2.4) * 0.5,
            (bh + 2.4) * 0.5,
            p.bg,
        );
        c.fill_rounded_rect(bx, by, bw, bh, bh * 0.5, bh * 0.5, p.accent);
        c.draw_text(
            &label,
            bx,
            by,
            bw,
            bh,
            font,
            (bh * 0.66).clamp(8.0, 12.0),
            true,
            Rgba::WHITE,
            TextAlign::Center,
        );
    }

    // NotchPixel-style pill indicator: bright white for active foreground, soft dim grey for running background
    if app.is_running {
        let ind_col = if app.is_active {
            Rgba::WHITE
        } else if app.is_minimized {
            p.ink(0.30)
        } else {
            p.ink(0.50)
        };
        let pill_len = if app.is_active {
            (slot_min * 0.38).clamp(10.0, 24.0)
        } else {
            (slot_min * 0.14).clamp(4.0, 8.0)
        };
        if vertical {
            let ind_x = if indicator_on_inner {
                r.x + 1.5
            } else {
                r.x + r.w - 4.0
            };
            c.fill_rounded_rect(
                ind_x,
                r.y + (r.h - pill_len) * 0.5,
                2.5,
                pill_len,
                1.25,
                1.25,
                ind_col,
            );
        } else {
            let ind_h = 2.5;
            let ind_x = r.x + (r.w - pill_len) * 0.5;
            let ind_y = r.y + r.h - ind_h - 1.0;
            c.fill_rounded_rect(
                ind_x - 1.0,
                ind_y - 1.0,
                pill_len + 2.0,
                ind_h + 2.0,
                2.0,
                2.0,
                Rgba::new(0.0, 0.0, 0.0, 0.45),
            );
            c.fill_rounded_rect(ind_x, ind_y, pill_len, ind_h, 1.25, 1.25, ind_col);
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
    let rad = (r.h * 0.28).clamp(6.0, 12.0);
    let bg = if hovered {
        p.card_hover
    } else if playing {
        p.ink(0.10)
    } else {
        p.card
    };
    c.fill_rounded_rect(r.x, r.y, r.w, r.h, rad, rad, bg);
    let icon_sz = (r.h * 0.48).clamp(12.0, 21.0);
    let fs = (r.h * 0.34).clamp(11.5, 16.0);
    draw_icon(
        c,
        if playing { IconId::Pause } else { IconId::Play },
        r.x + (r.h * 0.48).clamp(13.0, 22.0),
        r.y + r.h * 0.5,
        icon_sz,
        p.text_primary,
        1.45,
    );
    let label = if title.is_empty() { "Media" } else { title };
    let text_x = (r.h * 0.82).clamp(24.0, 40.0);
    c.draw_text(
        label,
        r.x + text_x,
        r.y,
        (r.w - text_x - 8.0).max(12.0),
        r.h,
        font,
        fs,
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
    let rad = (r.h * 0.28).clamp(6.0, 12.0);
    let bg = if hovered { p.card_hover } else { p.card };
    c.fill_rounded_rect(r.x, r.y, r.w, r.h, rad, rad, bg);
    let icon_sz = (r.h * 0.48).clamp(13.0, 22.0);
    draw_icon(
        c,
        IconId::Cpu,
        r.x + (r.h * 0.46).clamp(13.0, 21.0),
        r.y + r.h * 0.5,
        icon_sz,
        p.text_secondary,
        1.4,
    );
    let txt = format!("{:.0}% · {:.0}%", cpu, ram);
    let text_x = (r.h * 0.78).clamp(22.0, 36.0);
    let avail_w = (r.w - text_x - 6.0).max(16.0);
    let fs = (r.h * 0.34).clamp(11.5, 16.0).min(avail_w / 5.4);
    c.draw_text(
        &txt,
        r.x + text_x,
        r.y,
        avail_w,
        r.h,
        font,
        fs,
        true,
        p.text_secondary,
        TextAlign::Center,
    );
}

fn draw_volume_button(c: &Canvas<'_>, p: &SurfacePalette, r: RectF, muted: bool, hovered: bool) {
    let rad = (r.w.min(r.h) * 0.26).clamp(6.0, 13.0);
    if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, rad, rad, p.card_hover);
    }
    let col = if muted {
        p.text_muted
    } else if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    // Native Windows glyphs: Volume3 / Mute.
    draw_glyph(
        c,
        if muted { '\u{E74F}' } else { '\u{E995}' },
        r.x + r.w * 0.5,
        r.y + r.h * 0.5,
        tray_icon_px(r) * GLYPH_VOLUME_SCALE,
        col,
    );
}

fn draw_dock_button(c: &Canvas<'_>, p: &SurfacePalette, r: RectF, detached: bool, hovered: bool) {
    let rad = (r.w.min(r.h) * 0.26).clamp(6.0, 13.0);
    let bg = if hovered {
        p.card_hover
    } else if detached {
        p.ink(0.10)
    } else {
        Rgba::TRANSPARENT
    };
    c.fill_rounded_rect(r.x, r.y, r.w, r.h, rad, rad, bg);
    let col = if detached || hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    let icon_sz = tray_icon_px(r) * LINE_ICON_SCALE;
    draw_icon(
        c,
        if detached {
            IconId::Dock
        } else {
            IconId::Detach
        },
        r.x + r.w * 0.5,
        r.y + r.h * 0.5,
        icon_sz,
        col,
        1.45,
    );
}

fn draw_apps_button(c: &Canvas<'_>, p: &SurfacePalette, r: RectF, open: bool, hovered: bool) {
    let rad = (r.w.min(r.h) * 0.26).clamp(6.0, 13.0);
    if open {
        c.fill_rounded_rect(
            r.x,
            r.y,
            r.w,
            r.h,
            rad,
            rad,
            Rgba::from_hex_alpha(0x3B82F6, 0.30),
        );
        c.stroke_rounded_rect(
            r.x + 0.5,
            r.y + 0.5,
            r.w - 1.0,
            r.h - 1.0,
            rad,
            rad,
            1.0,
            Rgba::from_hex_alpha(0x60A5FA, 0.75),
        );
    } else if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, rad, rad, p.card_hover);
    }
    let col = if open || hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    let icon_sz = tray_icon_px(r) * APPS_ICON_SCALE;
    draw_icon(
        c,
        IconId::Apps,
        r.x + r.w * 0.5,
        r.y + r.h * 0.5,
        icon_sz,
        col,
        1.45,
    );
}

/// Expandable "Open apps" flyout anchored to the Taskbar, with a Windows Settings shortcut.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_apps_panel(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    font: &str,
    panel: RectF,
    apps: &[BackgroundApp],
    s: f32,
    hover_pos: Option<(f32, f32)>,
    regions: &mut Vec<HitRegion>,
) {
    let radius = 14.0 * s;
    // Depth plate so the flyout reads clearly over any wallpaper/app.
    c.fill_rounded_rect(
        panel.x,
        panel.y + 2.0 * s,
        panel.w,
        panel.h,
        radius,
        radius,
        Rgba::from_hex_alpha(0x000000, 0.38),
    );
    c.fill_rounded_rect(panel.x, panel.y, panel.w, panel.h, radius, radius, p.bg);
    c.stroke_rounded_rect(
        panel.x + 0.5,
        panel.y + 0.5,
        panel.w - 1.0,
        panel.h - 1.0,
        radius,
        radius,
        1.0,
        p.border,
    );

    let pad = 12.0 * s;
    let close_sz = 20.0 * s;
    let y = panel.y + 9.0 * s;

    let shown = apps.len().min(APPS_PANEL_MAX);
    let header = format!("BACKGROUND APPS - {}", shown);
    c.draw_text(
        &header,
        panel.x + pad,
        y,
        (panel.w - pad * 2.0 - close_sz - 8.0 * s).max(40.0),
        18.0 * s,
        font,
        10.5 * s,
        true,
        p.text_muted,
        TextAlign::Left,
    );

    let close = RectF::new(
        panel.x + panel.w - pad - close_sz,
        y - 2.0 * s,
        close_sz,
        close_sz,
    );
    let close_hov = is_hovered(hover_pos, close);
    if close_hov {
        c.fill_rounded_rect(
            close.x,
            close.y,
            close.w,
            close.h,
            6.0 * s,
            6.0 * s,
            p.card_hover,
        );
    }
    draw_icon(
        c,
        IconId::Close,
        close.x + close.w * 0.5,
        close.y + close.h * 0.5,
        10.0 * s,
        if close_hov {
            p.text_primary
        } else {
            p.text_muted
        },
        1.5,
    );
    regions.push(HitRegion {
        rect: close,
        target: HitTarget::CloseAppsPanel,
        tooltip: None,
    });

    // Icon grid (5 per row), mirroring the native notification-area overflow.
    let grid_x = panel.x + pad;
    let grid_y = panel.y + 40.0 * s;
    let cell_pitch = (APPS_PANEL_CELL + APPS_PANEL_GAP) * s;
    let cell_sz = APPS_PANEL_CELL * s;
    if apps.is_empty() {
        c.draw_text(
            "No background apps",
            panel.x + pad,
            grid_y,
            panel.w - pad * 2.0,
            cell_sz,
            font,
            11.0 * s,
            false,
            p.text_muted,
            TextAlign::Left,
        );
    }
    for (idx, app) in apps.iter().take(shown).enumerate() {
        let col = (idx % APPS_PANEL_COLS) as f32;
        let row = (idx / APPS_PANEL_COLS) as f32;
        let cell = RectF::new(
            grid_x + col * cell_pitch,
            grid_y + row * cell_pitch,
            cell_sz,
            cell_sz,
        );
        let hov = is_hovered(hover_pos, cell);
        if hov {
            c.fill_rounded_rect(
                cell.x,
                cell.y,
                cell.w,
                cell.h,
                9.0 * s,
                9.0 * s,
                p.card_hover,
            );
        }
        let icon_sz = 22.0 * s;
        let ix = cell.x + (cell.w - icon_sz) * 0.5;
        let iy = cell.y + (cell.h - icon_sz) * 0.5;
        if let Some((iw, ih, ref rgba)) = app.icon_rgba {
            c.draw_rgba_bitmap(rgba, iw, ih, ix, iy, icon_sz, icon_sz, 0.0);
        } else {
            let initial = app
                .name
                .chars()
                .find(|ch| ch.is_alphanumeric())
                .map(|ch| ch.to_uppercase().to_string())
                .unwrap_or_else(|| "A".to_string());
            c.fill_rounded_rect(ix, iy, icon_sz, icon_sz, 5.0 * s, 5.0 * s, p.card);
            c.draw_text(
                &initial,
                ix,
                iy,
                icon_sz,
                icon_sz,
                font,
                10.0 * s,
                true,
                p.text_primary,
                TextAlign::Center,
            );
        }
        regions.push(HitRegion {
            rect: cell,
            target: HitTarget::BackgroundApp {
                pid: app.pid,
                exe_path: app.exe_path.clone(),
                name: app.name.clone(),
            },
            tooltip: Some(app.name.clone()),
        });
    }

    // Bottom "Windows Settings" shortcut
    let btn = RectF::new(
        panel.x + 8.0 * s,
        panel.y + panel.h - 40.0 * s,
        panel.w - 16.0 * s,
        30.0 * s,
    );
    let hov = is_hovered(hover_pos, btn);
    c.fill_rounded_rect(
        btn.x,
        btn.y,
        btn.w,
        btn.h,
        8.0 * s,
        8.0 * s,
        if hov { p.card_hover } else { p.card },
    );
    c.stroke_rounded_rect(btn.x, btn.y, btn.w, btn.h, 8.0 * s, 8.0 * s, 1.0, p.border);
    draw_icon(
        c,
        IconId::Gear,
        btn.x + 16.0 * s,
        btn.y + btn.h * 0.5,
        13.0 * s,
        p.text_secondary,
        1.4,
    );
    c.draw_text(
        "Windows Settings",
        btn.x + 30.0 * s,
        btn.y,
        (btn.w - 46.0 * s).max(40.0),
        btn.h,
        font,
        11.5 * s,
        true,
        p.text_primary,
        TextAlign::Left,
    );
    draw_icon(
        c,
        IconId::ChevronRight,
        btn.x + btn.w - 14.0 * s,
        btn.y + btn.h * 0.5,
        10.0 * s,
        p.text_muted,
        1.4,
    );
    regions.push(HitRegion {
        rect: btn,
        target: HitTarget::OpenWindowsSettings,
        tooltip: None,
    });
}
fn draw_rotate_button(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    _font: &str,
    r: RectF,
    is_vertical: bool,
    hovered: bool,
) {
    let rad = (r.w.min(r.h) * 0.26).clamp(6.0, 12.0);
    if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, rad, rad, p.card_hover);
    }
    let col = if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    let icon_sz = (r.w.min(r.h) * 0.56).clamp(13.0, 28.0);
    draw_icon(
        c,
        if is_vertical {
            IconId::Detach
        } else {
            IconId::Dock
        },
        r.x + r.w * 0.5,
        r.y + r.h * 0.5,
        icon_sz,
        col,
        1.45,
    );
}

fn network_tooltip(net: &NetworkStatus) -> String {
    format!(
        "{} (Click: Networks · Right-click: Menu & VPN)",
        crate::services::network::describe(net)
    )
}

/// Wi-Fi arcs filled up to the signal bars, a wired-network glyph for Ethernet,
/// dimmed arcs with a slash when disconnected, and an amber dot when the link
/// is up but Windows reports no Internet access.
fn draw_network_button(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    r: RectF,
    net: &NetworkStatus,
    hovered: bool,
) {
    let rad = (r.w.min(r.h) * 0.26).clamp(6.0, 13.0);
    if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, rad, rad, p.card_hover);
    }
    let on = if hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    let off = on.with_alpha(0.25);
    let sz = tray_icon_px(r);
    let stroke = (sz * 0.095).clamp(1.25, 2.2);
    let cx = r.x + r.w * 0.5;
    let cy = r.y + r.h * 0.5;

    // Native Windows glyphs (Segoe Fluent Icons), as in the system tray.
    match net.kind {
        NetworkKind::Ethernet | NetworkKind::Other => {
            draw_glyph(c, '\u{E839}', cx, cy, sz, on);
        }
        NetworkKind::Cellular => {
            let bars = 4;
            let bw = sz * 0.14;
            let gap = sz * 0.09;
            let total = bars as f32 * bw + (bars - 1) as f32 * gap;
            let base = cy + sz * 0.42;
            for i in 0..bars {
                let h = sz * (0.25 + 0.2 * i as f32);
                let x = cx - total * 0.5 + i as f32 * (bw + gap);
                c.fill_rounded_rect(x, base - h, bw, h, bw * 0.3, bw * 0.3, on);
            }
        }
        NetworkKind::Wifi => {
            // Full fan dimmed, the lit level on top (how the shell draws it).
            let lit = crate::services::network::wifi_bars(net.signal).max(1);
            let level = match lit {
                1 => '\u{E872}',
                2 => '\u{E873}',
                3 => '\u{E874}',
                _ => '\u{E701}',
            };
            let wsz = sz * GLYPH_WIFI_SCALE;
            if lit < 4 {
                draw_glyph(c, '\u{E701}', cx, cy, wsz, off);
            }
            draw_glyph(c, level, cx, cy, wsz, on);
        }
        NetworkKind::Disconnected => {
            // "No internet" globe.
            draw_glyph(c, '\u{F384}', cx, cy, sz, on);
        }
    }
    let _ = stroke;

    if net.kind != NetworkKind::Disconnected && !net.internet {
        let dot = (sz * 0.17).max(3.0);
        let dx = cx + sz * 0.42;
        let dy = cy - sz * 0.34;
        c.fill_circle(dx, dy, dot + 1.2, p.bg);
        c.fill_circle(dx, dy, dot, p.warning);
    }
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
    let rad = (r.h * 0.28).clamp(6.0, 13.0);
    if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, rad, rad, p.card_hover);
    }
    let avail_w = (r.w - 8.0).max(20.0);
    if r.h >= 33.0 {
        let time_fs = (r.h * 0.44).clamp(13.5, 25.0).min(avail_w * 0.27);
        let date_fs = (r.h * 0.33).clamp(11.0, 18.5).min(avail_w * 0.21);
        let top_h = r.h * 0.54;
        let bot_h = r.h - top_h;
        c.draw_text(
            time_str,
            r.x + 4.0,
            r.y + 0.5,
            avail_w,
            top_h,
            font,
            time_fs,
            true,
            p.text_primary,
            TextAlign::Center,
        );
        c.draw_text(
            date_str,
            r.x + 4.0,
            r.y + top_h - 1.5,
            avail_w,
            bot_h,
            font,
            date_fs,
            false,
            p.text_secondary,
            TextAlign::Center,
        );
    } else {
        let txt = format!("{time_str} · {date_str}");
        let fs = (r.h * 0.45).clamp(12.0, 15.0).min(avail_w / 7.5);
        c.draw_text(
            &txt,
            r.x + 4.0,
            r.y,
            avail_w,
            r.h,
            font,
            fs,
            true,
            p.text_primary,
            TextAlign::Center,
        );
    }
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
    let rad = (r.w.min(r.h) * 0.26).clamp(6.0, 13.0);
    if hovered {
        c.fill_rounded_rect(r.x, r.y, r.w, r.h, rad, rad, p.card_hover);
    }
    let cx = r.x + r.w * 0.5;
    let cy = r.y + r.h * 0.5;
    let col = if agent_attention || hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    let icon_sz = tray_icon_px(r) * LINE_ICON_SCALE;
    draw_icon(c, IconId::Bell, cx, cy, icon_sz, col, 1.6);

    if notif_count > 0 || agent_attention {
        let badge_off = icon_sz * 0.40;
        let badge_r = (icon_sz * 0.36).clamp(5.0, 9.0);
        let bx = cx + badge_off;
        let by = cy - badge_off;
        c.fill_circle(bx, by, badge_r, Rgba::WHITE);
        if notif_count > 0 {
            let label = if notif_count > 9 {
                "9+".to_string()
            } else {
                notif_count.to_string()
            };
            c.draw_text(
                &label,
                bx - badge_r,
                by - badge_r,
                badge_r * 2.0,
                badge_r * 2.0,
                font,
                (badge_r * 1.45).clamp(8.5, 13.0),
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
        p.ink(0.20),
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
        c.stroke_rounded_rect(tx, ty, t_w, t_h, 6.0 * s, 6.0 * s, 0.8, p.ink(0.12));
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
    let max_pill_w = (win_w - 8.0).max(40.0);
    let min_pill_w = (96.0 * s).min(max_pill_w);
    let pill_w = (tw + 22.0 * s).clamp(min_pill_w, max_pill_w);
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

/// Extra right-zone items of the Top Bar (keyboard layout, battery).
#[derive(Debug, Clone, Default)]
pub(super) struct TrayExtras {
    pub(super) lang: InputLang,
    /// `(percent, charging)` when the device has a battery.
    pub(super) battery: Option<(f32, bool)>,
}

fn lang_font_size(m: &HorizDockMetrics) -> f32 {
    ((m.btn_sz + 7.0) * TRAY_ICON_FRACTION * 0.70).clamp(10.0, 17.0)
}

fn lang_width(c: &Canvas<'_>, font: &str, m: &HorizDockMetrics, lang: &InputLang) -> f32 {
    let (tw, _) = c.measure_text(&lang.code, font, lang_font_size(m), true, 200.0, m.btn_sz);
    (tw + 14.0).max(m.btn_sz)
}

fn battery_width(c: &Canvas<'_>, font: &str, m: &HorizDockMetrics) -> f32 {
    let (tw, _) = c.measure_text("100%", font, lang_font_size(m), false, 200.0, m.btn_sz);
    let icon = (m.btn_sz + 7.0) * TRAY_ICON_FRACTION;
    icon * 1.12 + tw + 18.0
}

fn extras_width(c: &Canvas<'_>, font: &str, m: &HorizDockMetrics, extras: &TrayExtras) -> f32 {
    let mut w = 0.0;
    if !extras.lang.code.is_empty() {
        w += lang_width(c, font, m, &extras.lang) + 4.0;
    }
    if extras.battery.is_some() {
        w += battery_width(c, font, m) + 4.0;
    }
    w
}

fn draw_lang_button(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    font: &str,
    rect: RectF,
    lang: &InputLang,
    hovered: bool,
) {
    let r = (rect.h * 0.28).min(9.0);
    if hovered {
        c.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, r, r, p.ink(0.10));
    }
    let size = (tray_icon_px(rect) * 0.70).clamp(10.0, 17.0);
    c.draw_text(
        &lang.code,
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        font,
        size,
        true,
        if hovered {
            p.text_primary
        } else {
            p.text_secondary
        },
        TextAlign::Center,
    );
}

/// Battery glyph (outline + level fill, bolt when charging) and percentage.
fn draw_battery_button(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    font: &str,
    rect: RectF,
    pct: f32,
    charging: bool,
    hovered: bool,
) {
    let r = (rect.h * 0.28).min(9.0);
    if hovered {
        c.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, r, r, p.ink(0.10));
    }
    let level = (pct / 100.0).clamp(0.0, 1.0);
    let col = if charging {
        p.success
    } else if level <= 0.2 {
        p.danger
    } else {
        p.text_primary
    };
    let icon = tray_icon_px(rect);
    let body_w = icon * 1.05;
    let body_h = icon * 0.56;
    let bx = rect.x + 7.0;
    let by = rect.y + (rect.h - body_h) * 0.5;
    let stroke = (rect.h * 0.045).clamp(1.0, 1.6);
    c.stroke_rounded_rect(bx, by, body_w, body_h, 2.5, 2.5, stroke, p.text_secondary);
    c.fill_rounded_rect(
        bx + body_w + 0.5,
        by + body_h * 0.3,
        2.0,
        body_h * 0.4,
        1.0,
        1.0,
        p.text_secondary,
    );
    let inset = stroke + 1.2;
    let fill_w = ((body_w - inset * 2.0) * level).max(1.5);
    c.fill_rounded_rect(
        bx + inset,
        by + inset,
        fill_w,
        body_h - inset * 2.0,
        1.2,
        1.2,
        col,
    );
    if charging {
        // Small bolt over the cell.
        let cx = bx + body_w * 0.5;
        let cy = by + body_h * 0.5;
        let s = body_h * 0.42;
        let bolt_col = if p.is_light {
            Rgba::WHITE
        } else {
            Rgba::new(0.0, 0.0, 0.0, 0.85)
        };
        c.draw_line(
            cx + s * 0.25,
            cy - s,
            cx - s * 0.35,
            cy + s * 0.1,
            1.4,
            bolt_col,
        );
        c.draw_line(
            cx - s * 0.35,
            cy + s * 0.1,
            cx + s * 0.35,
            cy - s * 0.1,
            1.4,
            bolt_col,
        );
        c.draw_line(
            cx + s * 0.35,
            cy - s * 0.1,
            cx - s * 0.25,
            cy + s,
            1.4,
            bolt_col,
        );
    }
    let text_x = bx + body_w + 5.0;
    let size = (icon * 0.70).clamp(10.0, 17.0);
    c.draw_text(
        &format!("{:.0}%", pct.clamp(0.0, 100.0)),
        text_x,
        rect.y,
        (rect.x + rect.w - text_x).max(10.0),
        rect.h,
        font,
        size,
        false,
        if hovered {
            p.text_primary
        } else {
            p.text_secondary
        },
        TextAlign::Left,
    );
}

/// Icons differ in how much of their box they fill; these bring each one to
/// the same visible height, measured on screen.
const GLYPH_VOLUME_SCALE: f32 = 1.30;
const GLYPH_WIFI_SCALE: f32 = 1.12;
const LINE_ICON_SCALE: f32 = 1.30;
const APPS_ICON_SCALE: f32 = 1.55;

/// Share of the bar height the tray icons fill, leaving ~25 % padding above
/// and below, like the native taskbar's tray.
const TRAY_ICON_FRACTION: f32 = 0.40;

/// Right-zone tray icons share one size derived from the bar height (the
/// button is `bar_h - 7`).
fn tray_icon_px(r: RectF) -> f32 {
    ((r.h + 7.0) * TRAY_ICON_FRACTION).clamp(11.0, 30.0)
}

/// Windows' own icon font: Segoe Fluent Icons (Windows 11), MDL2 as fallback.
fn icon_font() -> &'static str {
    static FONT: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        if std::path::Path::new(&windir)
            .join("Fonts")
            .join("SegoeIcons.ttf")
            .exists()
        {
            "Segoe Fluent Icons"
        } else {
            "Segoe MDL2 Assets"
        }
    })
}

/// Draw one icon-font glyph centred on `(cx, cy)` at `size` px.
fn draw_glyph(c: &Canvas<'_>, glyph: char, cx: f32, cy: f32, size: f32, color: Rgba) {
    let mut buf = [0u8; 4];
    let box_sz = size * 2.0;
    c.draw_text(
        glyph.encode_utf8(&mut buf),
        cx - box_sz * 0.5,
        cy - box_sz * 0.5,
        box_sz,
        box_sz,
        icon_font(),
        size,
        false,
        color,
        TextAlign::Center,
    );
}

#[inline]
fn contrast_on_accent(accent: Rgba) -> Rgba {
    let lum = 0.299 * accent.r + 0.587 * accent.g + 0.114 * accent.b;
    if lum > 0.62 {
        Rgba::from_hex(0x0A0B0F)
    } else {
        Rgba::WHITE
    }
}

/// Compute the 0-based visible desktop range (capped at `MAX_VDESKTOP_PILLS`),
/// sliding smoothly around `current_index` when more than 6 desktops exist.
pub(super) fn vdesktop_visible_range(count: usize, current_index: usize) -> Range<usize> {
    if count <= MAX_VDESKTOP_PILLS {
        return 0..count;
    }
    let start = current_index
        .saturating_sub(2)
        .min(count.saturating_sub(MAX_VDESKTOP_PILLS));
    start..(start + MAX_VDESKTOP_PILLS)
}

#[allow(clippy::too_many_arguments)]
fn draw_vdesktop_pills(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    font: &str,
    mut x: f32,
    cy: f32,
    m: &HorizDockMetrics,
    max_right: f32,
    info: VirtualDesktopInfo,
    hover_pos: Option<(f32, f32)>,
    regions: &mut Vec<HitRegion>,
) -> f32 {
    let range = vdesktop_visible_range(info.count, info.current_index);
    let pill_h = (m.btn_sz * 0.78).clamp(20.0, 36.0);
    let base_w = (pill_h * 0.96).clamp(20.0, 34.0);
    let rad = (pill_h * 0.34).clamp(5.0, 10.0);
    let fs = (pill_h * 0.48).clamp(10.0, 16.0);
    let gap = 3.0;
    let mut drew_any = false;

    for idx in range {
        let label = (idx + 1).to_string();
        let pill_w = if label.len() > 1 {
            base_w + 5.0
        } else {
            base_w
        };
        if x + pill_w + 10.0 > max_right {
            break;
        }
        let rect = RectF::new(x, cy - pill_h * 0.5, pill_w, pill_h);
        let active = idx == info.current_index;
        let hov = is_hovered(hover_pos, rect);

        if active {
            c.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, rad, rad, p.accent);
        } else {
            let bg = if hov { p.card_hover } else { p.card };
            c.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, rad, rad, bg);
            c.stroke_rounded_rect(
                rect.x + 0.5,
                rect.y + 0.5,
                rect.w - 1.0,
                rect.h - 1.0,
                rad,
                rad,
                0.85,
                if hov { p.ink(0.26) } else { p.border },
            );
        }

        let fg = if active {
            contrast_on_accent(p.accent)
        } else if hov {
            p.text_primary
        } else {
            p.text_secondary
        };
        c.draw_text(
            &label,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            font,
            fs,
            active,
            fg,
            TextAlign::Center,
        );
        regions.push(HitRegion {
            rect,
            target: HitTarget::VirtualDesktopPill(idx),
            tooltip: Some(format!(
                "Desktop {} of {} (Click: switch · Scroll: step)",
                idx + 1,
                info.count
            )),
        });
        x += pill_w + gap;
        drew_any = true;
    }

    if drew_any {
        x += 3.0;
    }
    x
}

/// Crisp accent insertion bar shown while drag-reordering pinned taskbar apps.
pub(super) fn draw_pinned_drag_indicator(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    ind: RectF,
    vertical: bool,
) {
    // Soft glow halo
    c.fill_rounded_rect(
        ind.x - 1.5,
        ind.y - 1.5,
        ind.w + 3.0,
        ind.h + 3.0,
        3.0,
        3.0,
        p.accent.with_alpha(0.32),
    );
    // Core crisp bar
    c.fill_rounded_rect(ind.x, ind.y, ind.w, ind.h, 1.5, 1.5, p.accent);
    // End-cap dots for clear visual anchoring
    let cap_r = 2.6;
    if vertical {
        let cy = ind.y + ind.h * 0.5;
        c.fill_circle(ind.x, cy, cap_r, p.accent);
        c.fill_circle(ind.x + ind.w, cy, cap_r, p.accent);
    } else {
        let cx = ind.x + ind.w * 0.5;
        c.fill_circle(cx, ind.y, cap_r, p.accent);
        c.fill_circle(cx, ind.y + ind.h, cap_r, p.accent);
    }
}

/// Build the 42-cell (6 weeks × 7 days, Monday-first) calendar grid for `(year, month)`.
pub(super) fn calendar_grid_cells(year: i32, month: u32) -> [NaiveDate; 42] {
    let first = NaiveDate::from_ymd_opt(year, month, 1)
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
    let offset = first.weekday().num_days_from_monday() as i64;
    let start = first - TimeDelta::days(offset);
    let mut out = [first; 42];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = start + TimeDelta::days(i as i64);
    }
    out
}

/// Compute scaled `(width, height)` for the floating Calendar + Selected Day Events popup.
pub(super) fn calendar_popup_size(day_event_count: usize, s: f32) -> (u32, u32) {
    let w = (296.0 * s).round().max(240.0) as u32;
    let shown_rows = day_event_count.clamp(1, 4) as f32;
    let extra_more = if day_event_count > 4 { 18.0 } else { 0.0 };
    // Top pad 14 + header 30 + gap 8 + weekday 20 + 6*32 grid (192) + gap 8 + div 1 + gap 10
    // + date subheader 20 + gap 6 + rows*(36+5) + extra_more + bottom pad 14
    let h_logical = 14.0
        + 30.0
        + 8.0
        + 20.0
        + 192.0
        + 8.0
        + 1.0
        + 10.0
        + 20.0
        + 6.0
        + shown_rows * 41.0
        + extra_more
        + 12.0;
    let h = (h_logical * s).round().max(320.0) as u32;
    (w, h)
}

fn month_name(month: u32) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

/// Render the interactive Calendar + Selected Day Events popup onto its dedicated `LayeredSurface`.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_calendar_popup(
    c: &Canvas<'_>,
    p: &SurfacePalette,
    font: &str,
    w: f32,
    h: f32,
    s: f32,
    view_year: i32,
    view_month: u32,
    today: NaiveDate,
    selected: NaiveDate,
    event_days: &[bool; 32],
    day_events: &[CalendarEvent],
    hover_pos: Option<(f32, f32)>,
    regions: &mut Vec<CalendarHitRegion>,
) {
    let radius = 14.0 * s;
    let card_x = 2.0 * s;
    let card_y = 2.0 * s;
    let card_w = (w - 4.0 * s).max(120.0);
    let card_h = (h - 6.0 * s).max(160.0);

    // Subtle elevation shadow + themed card body
    c.fill_rounded_rect(
        card_x,
        card_y + 2.5 * s,
        card_w,
        card_h,
        radius,
        radius,
        Rgba::from_hex_alpha(0x000000, if p.is_light { 0.16 } else { 0.42 }),
    );
    c.fill_rounded_rect(card_x, card_y, card_w, card_h, radius, radius, p.bg);
    c.stroke_rounded_rect(
        card_x + 0.5,
        card_y + 0.5,
        card_w - 1.0,
        card_h - 1.0,
        radius,
        radius,
        1.0,
        p.border,
    );

    let pad = 14.0 * s;
    let inner_x = card_x + pad;
    let inner_w = card_w - pad * 2.0;
    let mut y = card_y + 12.0 * s;

    // --- Header: Month YYYY + optional "Today" jump pill + < > nav buttons ---
    let hdr_h = 28.0 * s;
    let nav_sz = 26.0 * s;
    let next_rect = RectF::new(
        inner_x + inner_w - nav_sz,
        y + (hdr_h - nav_sz) * 0.5,
        nav_sz,
        nav_sz,
    );
    let prev_rect = RectF::new(next_rect.x - nav_sz - 4.0 * s, next_rect.y, nav_sz, nav_sz);

    let show_today_pill =
        view_year != today.year() || view_month != today.month() || selected != today;
    let today_pill_w = if show_today_pill { 46.0 * s } else { 0.0 };
    let title_max_w = (prev_rect.x - inner_x - today_pill_w - 10.0 * s).max(80.0 * s);

    let title = format!("{} {}", month_name(view_month), view_year);
    c.draw_text(
        &title,
        inner_x,
        y,
        title_max_w,
        hdr_h,
        font,
        13.5 * s,
        true,
        p.text_primary,
        TextAlign::Left,
    );

    if show_today_pill {
        let pill_h = 21.0 * s;
        let pill_rect = RectF::new(
            prev_rect.x - today_pill_w - 6.0 * s,
            y + (hdr_h - pill_h) * 0.5,
            today_pill_w,
            pill_h,
        );
        let hov = is_hovered(hover_pos, pill_rect);
        c.fill_rounded_rect(
            pill_rect.x,
            pill_rect.y,
            pill_rect.w,
            pill_rect.h,
            pill_h * 0.5,
            pill_h * 0.5,
            if hov {
                p.accent.with_alpha(0.28)
            } else {
                p.card
            },
        );
        c.stroke_rounded_rect(
            pill_rect.x + 0.5,
            pill_rect.y + 0.5,
            pill_rect.w - 1.0,
            pill_rect.h - 1.0,
            pill_h * 0.5,
            pill_h * 0.5,
            0.85,
            if hov { p.accent } else { p.border },
        );
        c.draw_text(
            "Today",
            pill_rect.x,
            pill_rect.y,
            pill_rect.w,
            pill_rect.h,
            font,
            10.0 * s,
            true,
            if hov { p.accent } else { p.text_secondary },
            TextAlign::Center,
        );
        regions.push(CalendarHitRegion {
            rect: pill_rect,
            target: CalendarHitTarget::JumpToday,
        });
    }

    for (rect, icon, target) in [
        (prev_rect, IconId::ChevronLeft, CalendarHitTarget::PrevMonth),
        (
            next_rect,
            IconId::ChevronRight,
            CalendarHitTarget::NextMonth,
        ),
    ] {
        let hov = is_hovered(hover_pos, rect);
        if hov {
            c.fill_rounded_rect(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                7.0 * s,
                7.0 * s,
                p.card_hover,
            );
        }
        draw_icon(
            c,
            icon,
            rect.x + rect.w * 0.5,
            rect.y + rect.h * 0.5,
            11.5 * s,
            if hov {
                p.text_primary
            } else {
                p.text_secondary
            },
            1.6,
        );
        regions.push(CalendarHitRegion { rect, target });
    }

    y += hdr_h + 6.0 * s;

    // --- Weekday headers: Mon..Sun ---
    let cell_w = inner_w / 7.0;
    let wd_h = 20.0 * s;
    const WEEKDAYS: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
    for (col, wd) in WEEKDAYS.iter().enumerate() {
        let col_x = inner_x + col as f32 * cell_w;
        let col_fg = if col >= 5 {
            p.text_muted.with_alpha(0.75)
        } else {
            p.text_muted
        };
        c.draw_text(
            wd,
            col_x,
            y,
            cell_w,
            wd_h,
            font,
            10.5 * s,
            true,
            col_fg,
            TextAlign::Center,
        );
    }
    y += wd_h;

    // --- 6×7 Day grid ---
    let cells = calendar_grid_cells(view_year, view_month);
    let cell_h = 32.0 * s;
    let accent_fg = contrast_on_accent(p.accent);
    for (i, date) in cells.iter().enumerate() {
        let col = (i % 7) as f32;
        let row = (i / 7) as f32;
        let rect = RectF::new(inner_x + col * cell_w, y + row * cell_h, cell_w, cell_h);
        let in_month = date.year() == view_year && date.month() == view_month;
        let is_today = *date == today;
        let is_selected = *date == selected;
        let hov = is_hovered(hover_pos, rect);
        let has_event = in_month && event_days[date.day().min(31) as usize];

        let cx = rect.x + rect.w * 0.5;
        let cy = rect.y + rect.h * 0.46;
        let circle_r = (cell_w.min(cell_h) * 0.42).clamp(11.0 * s, 15.0 * s);

        if is_today {
            c.fill_circle(cx, cy, circle_r, p.accent);
            if is_selected {
                c.stroke_circle(
                    cx,
                    cy,
                    circle_r + 1.6 * s,
                    1.2 * s,
                    p.accent.with_alpha(0.65),
                );
            }
        } else if is_selected {
            c.fill_rounded_rect(
                rect.x + 2.0 * s,
                rect.y + 1.5 * s,
                rect.w - 4.0 * s,
                rect.h - 3.0 * s,
                8.0 * s,
                8.0 * s,
                p.card_hover,
            );
            c.stroke_rounded_rect(
                rect.x + 2.5 * s,
                rect.y + 2.0 * s,
                rect.w - 5.0 * s,
                rect.h - 4.0 * s,
                8.0 * s,
                8.0 * s,
                1.15 * s,
                p.accent.with_alpha(0.75),
            );
        } else if hov {
            c.fill_rounded_rect(
                rect.x + 2.0 * s,
                rect.y + 1.5 * s,
                rect.w - 4.0 * s,
                rect.h - 3.0 * s,
                8.0 * s,
                8.0 * s,
                p.card,
            );
        }

        let fg = if is_today {
            accent_fg
        } else if !in_month {
            p.text_muted.with_alpha(0.38)
        } else if is_selected || hov {
            p.text_primary
        } else {
            p.text_secondary
        };

        let day_txt = date.day().to_string();
        c.draw_text(
            &day_txt,
            rect.x,
            rect.y,
            rect.w,
            rect.h * 0.92,
            font,
            11.5 * s,
            is_today || is_selected,
            fg,
            TextAlign::Center,
        );

        if has_event {
            let dot_col = if is_today {
                accent_fg.with_alpha(0.92)
            } else {
                p.accent
            };
            c.fill_circle(cx, rect.y + rect.h - 4.0 * s, 2.0 * s, dot_col);
        }

        regions.push(CalendarHitRegion {
            rect,
            target: CalendarHitTarget::DayCell(*date),
        });
    }

    y += 6.0 * cell_h + 7.0 * s;

    // --- Hairline divider ---
    c.fill_rect(inner_x, y, inner_w, 1.0, p.border);
    y += 9.0 * s;

    // --- Selected day subheader ---
    let sub_h = 18.0 * s;
    let day_header = if selected == today {
        format!("Today · {}", selected.format("%a, %d %b"))
    } else {
        selected.format("%a, %d %b %Y").to_string()
    };
    c.draw_text(
        &day_header,
        inner_x,
        y,
        inner_w - 48.0 * s,
        sub_h,
        font,
        11.0 * s,
        true,
        p.text_secondary,
        TextAlign::Left,
    );
    if !day_events.is_empty() {
        let cnt_txt = format!(
            "{} {}",
            day_events.len(),
            if day_events.len() == 1 {
                "event"
            } else {
                "events"
            }
        );
        c.draw_text(
            &cnt_txt,
            inner_x + inner_w - 58.0 * s,
            y,
            58.0 * s,
            sub_h,
            font,
            10.0 * s,
            false,
            p.text_muted,
            TextAlign::Right,
        );
    }
    y += sub_h + 6.0 * s;

    // --- Events list (up to 4 events) ---
    let row_h = 36.0 * s;
    let row_gap = 5.0 * s;
    if day_events.is_empty() {
        c.fill_rounded_rect(inner_x, y, inner_w, row_h, 8.0 * s, 8.0 * s, p.card);
        c.draw_text(
            "No events scheduled",
            inner_x + 10.0 * s,
            y,
            inner_w - 20.0 * s,
            row_h,
            font,
            11.0 * s,
            false,
            p.text_muted,
            TextAlign::Center,
        );
    } else {
        for ev in day_events.iter().take(4) {
            c.fill_rounded_rect(inner_x, y, inner_w, row_h, 8.0 * s, 8.0 * s, p.card);
            // Left accent stripe
            c.fill_rounded_rect(
                inner_x + 4.0 * s,
                y + 6.0 * s,
                3.0 * s,
                row_h - 12.0 * s,
                1.5 * s,
                1.5 * s,
                p.accent,
            );
            let tx = inner_x + 13.0 * s;
            let tw = (inner_w - 20.0 * s).max(40.0);
            c.draw_text(
                &ev.title,
                tx,
                y + 3.0 * s,
                tw,
                16.5 * s,
                font,
                11.5 * s,
                true,
                p.text_primary,
                TextAlign::Left,
            );
            let time_part = if ev.all_day {
                "All day".to_string()
            } else {
                format!(
                    "{} – {}",
                    ev.start_local.format("%H:%M"),
                    ev.end_local.format("%H:%M")
                )
            };
            let meta = if ev.location.is_empty() {
                time_part
            } else {
                format!("{time_part} · {}", ev.location)
            };
            c.draw_text(
                &meta,
                tx,
                y + 19.0 * s,
                tw,
                14.0 * s,
                font,
                9.8 * s,
                false,
                p.text_muted,
                TextAlign::Left,
            );
            y += row_h + row_gap;
        }
        if day_events.len() > 4 {
            let more = format!("+{} more", day_events.len() - 4);
            c.draw_text(
                &more,
                inner_x,
                y - 1.0 * s,
                inner_w,
                15.0 * s,
                font,
                10.0 * s,
                false,
                p.text_muted,
                TextAlign::Center,
            );
        }
    }
}
