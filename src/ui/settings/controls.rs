use std::collections::HashMap;

use chrono::Local;

use crate::config::{
    AppConfig, IslandAlignment, IslandShape, PetKind, RestingMode, TaskbarLayout,
    TaskbarPosition, VisualizerStyle,
};
use crate::theme::{Rgba, SurfacePalette};
use crate::ui::icons::{draw_icon, IconId};
use crate::win32::d2d::{Canvas, NotchEdge, TextAlign};

use super::{
    Action, BoolField, ClickTarget, RectF, SettingsPalette, SettingsSection, SettingsSnapshot,
    SliderId, Spring1, SIDEBAR_W,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_sidebar(
    c: &Canvas<'_>,
    h: f32,
    s: f32,
    font: &str,
    pal: &SettingsPalette,
    active: SettingsSection,
    hover: Option<(f32, f32)>,
    targets: &mut Vec<ClickTarget>,
) {
    let sidebar_w = SIDEBAR_W * s;
    c.fill_rect(0.0, 0.0, sidebar_w, h, pal.bg_sidebar);
    c.fill_rect(
        sidebar_w - 1.0,
        0.0,
        1.0,
        h,
        pal.border_card,
    );

    // Brand Header: sleek monochrome "W" badge + Win11Notch + version
    let badge = RectF::new(18.0 * s, 18.0 * s, 34.0 * s, 34.0 * s);
    c.fill_rounded_rect(
        badge.x,
        badge.y,
        badge.w,
        badge.h,
        8.0 * s,
        8.0 * s,
        pal.sidebar_badge_bg,
    );
    c.stroke_rounded_rect(
        badge.x,
        badge.y,
        badge.w,
        badge.h,
        8.0 * s,
        8.0 * s,
        1.0,
        pal.sidebar_badge_border,
    );
    c.draw_text(
        "W",
        badge.x,
        badge.y,
        badge.w,
        badge.h,
        font,
        16.0 * s,
        true,
        pal.sidebar_badge_fg,
        TextAlign::Center,
    );
    c.draw_text(
        "Win11Notch",
        60.0 * s,
        17.0 * s,
        170.0 * s,
        20.0 * s,
        font,
        15.5 * s,
        true,
        pal.text_primary,
        TextAlign::Left,
    );
    c.draw_text(
        concat!("v", env!("CARGO_PKG_VERSION")),
        60.0 * s,
        36.0 * s,
        170.0 * s,
        16.0 * s,
        font,
        11.5 * s,
        false,
        pal.text_muted,
        TextAlign::Left,
    );

    c.fill_rect(
        16.0 * s,
        64.0 * s,
        sidebar_w - 32.0 * s,
        1.0,
        pal.border_hairline,
    );

    let mut y = 76.0 * s;
    for &sec in SettingsSection::ALL {
        let item = RectF::new(10.0 * s, y, sidebar_w - 20.0 * s, 38.0 * s);
        let is_act = sec == active;
        let is_hov = hover.map(|(hx, hy)| item.contains(hx, hy)).unwrap_or(false);

        if is_act {
            c.fill_rounded_rect(
                item.x,
                item.y,
                item.w,
                item.h,
                8.0 * s,
                8.0 * s,
                pal.sidebar_active_bg,
            );
            // Crisp accent bar makes the active category unmistakable.
            c.fill_rounded_rect(
                item.x + 3.0 * s,
                item.y + 10.0 * s,
                3.0 * s,
                item.h - 20.0 * s,
                1.5 * s,
                1.5 * s,
                pal.sidebar_active_fg,
            );
            c.fill_circle(
                item.x + item.w - 12.0 * s,
                item.y + item.h * 0.5,
                3.0 * s,
                pal.sidebar_active_fg,
            );
        } else if is_hov {
            c.fill_rounded_rect(
                item.x,
                item.y,
                item.w,
                item.h,
                8.0 * s,
                8.0 * s,
                pal.sidebar_hover_bg,
            );
        }

        let fg = if is_act {
            pal.sidebar_active_fg
        } else if is_hov {
            pal.sidebar_hover_fg
        } else {
            pal.sidebar_fg
        };

        draw_icon(
            c,
            sec.icon(),
            item.x + 20.0 * s,
            item.y + item.h * 0.5,
            15.5 * s,
            fg,
            1.4,
        );
        c.draw_text(
            sec.label(),
            item.x + 40.0 * s,
            item.y,
            item.w - 58.0 * s,
            item.h,
            font,
            14.5 * s,
            is_act,
            fg,
            TextAlign::Left,
        );

        targets.push(ClickTarget {
            rect: item,
            action: Action::SelectSection(sec),
            in_content: false,
        });

        y += 42.0 * s;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_section_banner(
    c: &Canvas<'_>,
    x: f32,
    y: &mut f32,
    w: f32,
    view_h: f32,
    s: f32,
    font: &str,
    pal: &SettingsPalette,
    sec: SettingsSection,
    index: usize,
    total: usize,
    is_active: bool,
) {
    let header_h = 46.0 * s;
    let pre_gap = if index > 0 { 48.0 * s } else { 0.0 };
    let total_h = pre_gap + header_h + 16.0 * s;
    if *y + total_h < -28.0 || *y > view_h + 28.0 {
        *y += total_h;
        return;
    }
    if index > 0 {
        *y += 26.0 * s;
        // Bold Cross-Section divider bar with accented left anchor
        let div_h = (2.5 * s).max(2.0);
        c.fill_rounded_rect(
            x,
            *y,
            w,
            div_h,
            div_h * 0.5,
            div_h * 0.5,
            pal.border_control,
        );
        let accent_w = (68.0 * s).min(w * 0.25);
        c.fill_rounded_rect(
            x,
            *y,
            accent_w,
            div_h,
            div_h * 0.5,
            div_h * 0.5,
            if is_active {
                pal.slider_fill
            } else {
                pal.border_control_hover
            },
        );
        *y += 22.0 * s;
    }

    // Section header badge + bold Title + Subtitle + subtle section counter pill
    let badge_sz = 38.0 * s;
    c.fill_rounded_rect(
        x,
        *y + (header_h - badge_sz) * 0.5,
        badge_sz,
        badge_sz,
        9.0 * s,
        9.0 * s,
        pal.sidebar_badge_bg,
    );
    c.stroke_rounded_rect(
        x,
        *y + (header_h - badge_sz) * 0.5,
        badge_sz,
        badge_sz,
        9.0 * s,
        9.0 * s,
        1.0,
        pal.sidebar_badge_border,
    );
    draw_icon(
        c,
        sec.icon(),
        x + badge_sz * 0.5,
        *y + header_h * 0.5,
        17.5 * s,
        pal.text_primary,
        1.5,
    );

    let counter_w = 54.0 * s;
    let counter_h = 22.0 * s;
    let counter_x = x + w - counter_w;
    let counter_y = *y + 4.0 * s;
    c.fill_rounded_rect(
        counter_x,
        counter_y,
        counter_w,
        counter_h,
        6.0 * s,
        6.0 * s,
        pal.kbd_bg,
    );
    c.stroke_rounded_rect(
        counter_x,
        counter_y,
        counter_w,
        counter_h,
        6.0 * s,
        6.0 * s,
        1.0,
        pal.kbd_border,
    );
    c.draw_text(
        &format!("{:02}/{:02}", index + 1, total),
        counter_x,
        counter_y,
        counter_w,
        counter_h,
        font,
        11.0 * s,
        true,
        pal.kbd_fg,
        TextAlign::Center,
    );

    let text_x = x + badge_sz + 14.0 * s;
    let text_w = (w - badge_sz - counter_w - 24.0 * s).max(120.0);
    c.draw_text(
        sec.label(),
        text_x,
        *y - 2.0 * s,
        text_w,
        30.0 * s,
        font,
        24.0 * s,
        true,
        pal.text_primary,
        TextAlign::Left,
    );
    c.draw_text(
        sec.subtitle(),
        text_x,
        *y + 27.0 * s,
        text_w,
        20.0 * s,
        font,
        13.5 * s,
        false,
        pal.text_secondary,
        TextAlign::Left,
    );

    *y += header_h + 16.0 * s;
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_live_preview_banner(
    c: &Canvas<'_>,
    rect: RectF,
    s: f32,
    snap: &SettingsSnapshot,
    font: &str,
    pal: &SettingsPalette,
    show_taskbar_preview: bool,
    preview_open: bool,
    hover: Option<(f32, f32)>,
    targets: &mut Vec<ClickTarget>,
) {
    // Rich dark blue/purple wallpaper backdrop
    c.fill_vertical_gradient_rounded_rect(
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        14.0 * s,
        Rgba::from_hex(0x131D42),
        Rgba::from_hex(0x281748),
    );
    c.push_clip(rect.x, rect.y, rect.w, rect.h);
    // Soft ambient wallpaper orbs
    c.fill_circle(rect.x + rect.w * 0.22, rect.y + rect.h * 0.78, 90.0 * s, Rgba::from_hex_alpha(0x3B82F6, 0.16));
    c.fill_circle(rect.x + rect.w * 0.76, rect.y + rect.h * 0.35, 110.0 * s, Rgba::from_hex_alpha(0xA855F7, 0.15));
    c.fill_circle(rect.x + rect.w * 0.52, rect.y + rect.h * 0.95, 70.0 * s, Rgba::from_hex_alpha(0xEC4899, 0.10));

    let cfg = &snap.cfg;
    let p = SurfacePalette::from_style(cfg.surface, cfg.higher_contrast_text);
    let corner_f = (cfg.corner_percent as f32 / 100.0).clamp(0.0, 1.0);

    // Optional live miniature Taskbar preview (especially on Taskbar tab!)
    if show_taskbar_preview && cfg.taskbar_enabled {
        draw_mini_taskbar_preview(c, rect, cfg, &p, font);
    }

    // Live miniature Dynamic Island preview
    if cfg.island_enabled {
        let top_off = if cfg.shape == IslandShape::Notch {
            0.0
        } else {
            (4.0 + cfg.distance_from_top as f32 * 0.45) * s
        };
        let scale = if preview_open {
            (cfg.open_size_percent as f32 / 100.0).clamp(0.8, 1.2)
        } else {
            (cfg.size_percent as f32 / 100.0).clamp(0.75, 1.25)
        };

        let (iw, ih) = if preview_open {
            ((290.0 * s * scale).min(rect.w - 40.0 * s), (112.0 * s * scale).min(132.0 * s))
        } else {
            ((170.0 * s * scale).min(rect.w - 60.0 * s), (32.0 * s * scale).min(42.0 * s))
        };
        let ix = match cfg.island_alignment {
            IslandAlignment::Left => rect.x + 18.0 * s,
            IslandAlignment::Center => rect.x + (rect.w - iw) * 0.5,
            IslandAlignment::Right => rect.x + rect.w - iw - 18.0 * s,
        };
        let iy = rect.y + top_off;
        let ir = if preview_open {
            (6.0 + corner_f * 9.0) * s
        } else {
            (4.0 * s) + corner_f * (ih * 0.5 - 4.0 * s)
        };

        if cfg.shape == IslandShape::Notch {
            c.fill_notch_path(
                ix,
                iy,
                iw,
                ih,
                11.0 * s,
                ir.min(15.0 * s),
                NotchEdge::Top,
                p.bg,
                Some((1.0, p.border)),
            );
        } else {
            c.fill_rounded_rect(ix, iy, iw, ih, ir, ir, p.bg);
            c.stroke_rounded_rect(ix, iy, iw, ih, ir, ir, 1.0, p.border);
        }

        if preview_open {
            // Open Island Preview: mini tabs + Now Playing card + artwork glow + visualizer
            c.draw_text(
                "Music   Controls   Alerts   Files   Tools",
                ix + 14.0 * s,
                iy + 8.0 * s,
                iw - 28.0 * s,
                16.0 * s,
                font,
                10.5 * s,
                true,
                p.text_muted,
                TextAlign::Center,
            );
            c.fill_rounded_rect(ix + 14.0 * s, iy + 28.0 * s, iw - 28.0 * s, ih - 40.0 * s, 10.0 * s, 10.0 * s, p.card);
            c.fill_radial_glow(
                ix + 41.0 * s,
                iy + 55.0 * s,
                42.0 * s,
                32.0 * s,
                p.accent.with_alpha(0.32),
                Rgba::TRANSPARENT,
            );
            c.fill_vertical_gradient_rounded_rect(
                ix + 22.0 * s,
                iy + 36.0 * s,
                38.0 * s,
                38.0 * s,
                8.0 * s,
                p.accent,
                p.glow.with_alpha(0.9),
            );
            draw_icon(
                c,
                if snap.media_playing { IconId::Pause } else { IconId::Music },
                ix + 41.0 * s,
                iy + 55.0 * s,
                16.0 * s,
                Rgba::WHITE,
                1.5,
            );
            let title = if snap.media_title.is_empty() {
                "Midnight Synthwave"
            } else {
                &snap.media_title
            };
            let artist = if snap.media_artist.is_empty() {
                "Win11Notch Live Preview"
            } else {
                &snap.media_artist
            };
            c.draw_text(title, ix + 68.0 * s, iy + 38.0 * s, iw - 134.0 * s, 18.0 * s, font, 12.5 * s, true, p.text_primary, TextAlign::Left);
            c.draw_text(artist, ix + 68.0 * s, iy + 56.0 * s, iw - 134.0 * s, 15.0 * s, font, 10.5 * s, false, p.text_secondary, TextAlign::Left);
            draw_preview_visualizer(c, ix + iw - 56.0 * s, iy + 46.0 * s, 34.0 * s, 20.0 * s, cfg.visualizer_style, p.accent);
        } else {
            // Resting Island Preview
            let now_str = Local::now().format("%H:%M").to_string();
            match cfg.resting_mode {
                RestingMode::Nothing => {
                    c.fill_circle(ix + iw * 0.5, iy + ih * 0.5, 3.0 * s, p.text_muted.with_alpha(0.5));
                }
                RestingMode::Pet => {
                    draw_preview_pet(c, ix + iw * 0.5, iy + ih * 0.5, cfg.pet, p.accent, p.text_primary);
                }
                RestingMode::Clock => {
                    c.draw_text(&now_str, ix + 10.0 * s, iy, iw - 20.0 * s, ih, font, 13.0 * s, true, p.text_primary, TextAlign::Center);
                }
                RestingMode::Metrics => {
                    let txt = format!("CPU {:.0}% · RAM {:.0}%", snap.cpu_pct, snap.ram_used_gb);
                    c.draw_text(&txt, ix + 10.0 * s, iy, iw - 20.0 * s, ih, font, 11.0 * s, true, p.text_secondary, TextAlign::Center);
                }
                RestingMode::MusicMini => {
                    draw_icon(c, IconId::Music, ix + 20.0 * s, iy + ih * 0.5, 11.5 * s, p.text_primary, 1.4);
                    let lbl = if snap.media_title.is_empty() { "Now Playing" } else { &snap.media_title };
                    c.draw_text(lbl, ix + 31.0 * s, iy, iw - 77.0 * s, ih, font, 11.0 * s, false, p.text_primary, TextAlign::Left);
                    draw_preview_visualizer(c, ix + iw - 42.0 * s, iy + (ih - 12.0 * s) * 0.5, 28.0 * s, 12.0 * s, cfg.visualizer_style, p.accent);
                }
            }
        }
    }

    // Bottom-right interactive "Resting | Open" toggle pill
    let pill = RectF::new(rect.x + rect.w - 148.0 * s, rect.y + rect.h - 40.0 * s, 134.0 * s, 28.0 * s);
    c.fill_rounded_rect(pill.x, pill.y, pill.w, pill.h, 8.0 * s, 8.0 * s, Rgba::from_hex_alpha(0x060608, 0.80));
    c.stroke_rounded_rect(pill.x, pill.y, pill.w, pill.h, 8.0 * s, 8.0 * s, 1.0, Rgba::from_hex_alpha(0xFFFFFF, 0.14));

    let r_btn = RectF::new(pill.x + 2.0 * s, pill.y + 2.0 * s, 68.0 * s, 24.0 * s);
    let o_btn = RectF::new(pill.x + 70.0 * s, pill.y + 2.0 * s, 62.0 * s, 24.0 * s);

    for (btn, label, active, open_val) in [
        (r_btn, "Resting", !preview_open, false),
        (o_btn, "Open", preview_open, true),
    ] {
        let hov = hover.map(|(x, y)| btn.contains(x, y)).unwrap_or(false);
        if active {
            c.fill_rounded_rect(btn.x, btn.y, btn.w, btn.h, 6.0 * s, 6.0 * s, Rgba::WHITE);
        } else if hov {
            c.fill_rounded_rect(btn.x, btn.y, btn.w, btn.h, 6.0 * s, 6.0 * s, Rgba::from_hex_alpha(0xFFFFFF, 0.12));
        }
        let fg = if active {
            Rgba::from_hex(0x060608)
        } else {
            Rgba::from_hex(0xCBD5E1)
        };
        c.draw_text(label, btn.x, btn.y, btn.w, btn.h, font, 12.0 * s, true, fg, TextAlign::Center);
        targets.push(ClickTarget {
            rect: btn,
            action: Action::SetPreviewOpen(open_val),
            in_content: true,
        });
    }

    // Bottom-left NotchPixel live preview caption
    c.draw_text(
        "Live preview. Point at the island, play, skip, scrub.",
        rect.x + 16.0 * s,
        rect.y + rect.h - 32.0 * s,
        420.0 * s,
        20.0 * s,
        font,
        12.0 * s,
        false,
        Rgba::from_hex_alpha(0xFFFFFF, 0.72),
        TextAlign::Left,
    );

    c.pop_clip();
    c.stroke_rounded_rect(
        rect.x,
        rect.y,
        rect.w,
        rect.h,
        14.0 * s,
        14.0 * s,
        1.0,
        pal.banner_border,
    );
}

fn draw_mini_taskbar_preview(
    c: &Canvas<'_>,
    frame: RectF,
    cfg: &AppConfig,
    p: &SurfacePalette,
    font: &str,
) {
    let is_notch = cfg.taskbar_style == IslandShape::Notch;
    let ht = ((cfg.taskbar_horizontal_height.clamp(35, 60) - 35) as f32) / 25.0;
    let vt = ((cfg.taskbar_vertical_width.clamp(36, 100) - 36) as f32) / 64.0;
    let mini_h = 20.0 + ht * 22.0;
    let mini_w = 18.0 + vt * 22.0;
    match cfg.taskbar_position {
        TaskbarPosition::Top => {
            let h = mini_h;
            if cfg.taskbar_layout == TaskbarLayout::Split {
                let y = frame.y + 4.0;
                let lw = (frame.w - 196.0) * 0.5 - 12.0;
                if lw > 40.0 {
                    let pill_border = Rgba::from_hex_alpha(0xFFFFFF, 0.18);
                    c.fill_rounded_rect(frame.x + 8.0, y, lw, h, 8.0, 8.0, p.bg);
                    c.stroke_rounded_rect(frame.x + 8.0, y, lw, h, 8.0, 8.0, 1.0, pill_border);
                    c.fill_rounded_rect(frame.x + frame.w - 8.0 - lw, y, lw, h, 8.0, 8.0, p.bg);
                    c.stroke_rounded_rect(frame.x + frame.w - 8.0 - lw, y, lw, h, 8.0, 8.0, 1.0, pill_border);
                    let cy = y + h * 0.5;
                    draw_icon(c, IconId::DragGrip, frame.x + 20.0, cy, 9.0, p.text_muted, 1.2);
                    draw_icon(c, IconId::StartGrid, frame.x + 34.0, cy, 9.5, p.text_primary, 1.2);
                    for i in 0..3 {
                        c.fill_circle(frame.x + 50.0 + i as f32 * 13.0, cy, 3.2, if i == 0 { Rgba::WHITE } else { p.text_muted });
                    }
                    let rx = frame.x + frame.w - 12.0;
                    draw_icon(c, IconId::Bell, rx - 10.0, cy, 9.5, p.text_secondary, 1.2);
                    draw_icon(c, IconId::Gear, rx - 24.0, cy, 9.5, p.text_secondary, 1.2);
                    c.draw_text("12:00", rx - 66.0, y, 36.0, h, font, 9.0, false, p.text_secondary, TextAlign::Right);
                }
            } else {
                let y = frame.y;
                c.fill_rect(frame.x, y, frame.w, h, p.bg);
                c.fill_rect(frame.x, y + h - 1.0, frame.w, 1.0, Rgba::from_hex_alpha(0xFFFFFF, 0.16));
                let cy = y + h * 0.5;
                draw_icon(c, IconId::DragGrip, frame.x + 14.0, cy, 9.0, p.text_muted, 1.2);
                draw_icon(c, IconId::StartGrid, frame.x + 28.0, cy, 9.5, p.text_primary, 1.2);
                for i in 0..3 {
                    c.fill_circle(frame.x + 44.0 + i as f32 * 13.0, cy, 3.2, if i == 0 { Rgba::WHITE } else { p.text_muted });
                }
                let rx = frame.x + frame.w - 10.0;
                draw_icon(c, IconId::Bell, rx - 10.0, cy, 9.5, p.text_secondary, 1.2);
                draw_icon(c, IconId::Gear, rx - 24.0, cy, 9.5, p.text_secondary, 1.2);
                c.draw_text("12:00", rx - 66.0, y, 36.0, h, font, 9.0, false, p.text_secondary, TextAlign::Right);
            }
        }
        TaskbarPosition::Bottom => {
            let bw = (frame.w * 0.56).min(300.0);
            let bh = mini_h + 2.0;
            let bx = frame.x + (frame.w - bw) * 0.5;
            let by = if is_notch { frame.y + frame.h - bh } else { frame.y + frame.h - bh - 8.0 };
            if is_notch {
                c.fill_notch_path(bx, by, bw, bh, 8.0, 10.0, NotchEdge::Bottom, p.bg, Some((1.0, p.border)));
            } else {
                c.fill_rounded_rect(bx, by, bw, bh, 10.0, 10.0, p.bg);
                c.stroke_rounded_rect(bx, by, bw, bh, 10.0, 10.0, 1.0, p.border);
            }
            let cy = by + bh * 0.5;
            draw_icon(c, IconId::DragGrip, bx + 16.0, cy, 9.0, p.text_muted, 1.2);
            draw_icon(c, IconId::StartGrid, bx + 30.0, cy, 9.5, p.text_primary, 1.2);
            for i in 0..4 {
                c.fill_circle(bx + 50.0 + i as f32 * 14.0, cy, 3.2, if i == 0 { Rgba::WHITE } else { p.text_muted });
            }
            c.draw_text("12:00", bx + bw - 48.0, by, 38.0, bh, font, 9.0, false, p.text_secondary, TextAlign::Right);
        }
        TaskbarPosition::Left | TaskbarPosition::Right => {
            let bw = mini_w;
            let bh = 116.0;
            let bx = if cfg.taskbar_position == TaskbarPosition::Left {
                frame.x + if is_notch { 0.0 } else { 8.0 }
            } else {
                frame.x + frame.w - bw - if is_notch { 0.0 } else { 8.0 }
            };
            let by = frame.y + (frame.h - bh) * 0.5;
            c.fill_rounded_rect(bx, by, bw, bh, 9.0, 9.0, p.bg);
            c.stroke_rounded_rect(bx, by, bw, bh, 9.0, 9.0, 1.0, p.border);
            for i in 0..4 {
                c.fill_circle(bx + bw * 0.5, by + 22.0 + i as f32 * 22.0, 3.5, if i == 0 { Rgba::WHITE } else { p.text_muted });
            }
        }
        TaskbarPosition::Detached => {
            if cfg.taskbar_detached_vertical {
                let bx = frame.x + 48.0;
                let by = frame.y + 42.0;
                c.fill_rounded_rect(bx, by, mini_w, 96.0, 10.0, 10.0, p.bg);
                c.stroke_rounded_rect(bx, by, mini_w, 96.0, 10.0, 10.0, 1.2, Rgba::from_hex_alpha(0xFFFFFF, 0.28));
            } else {
                let bh = mini_h + 2.0;
                let bx = frame.x + 36.0;
                let by = frame.y + (frame.h - bh - 12.0).max(52.0);
                c.fill_rounded_rect(bx, by, 210.0, bh, 11.0, 11.0, p.bg);
                c.stroke_rounded_rect(bx, by, 210.0, bh, 11.0, 11.0, 1.2, Rgba::from_hex_alpha(0xFFFFFF, 0.28));
                let cy = by + bh * 0.5;
                draw_icon(c, IconId::DragGrip, bx + 16.0, cy, 9.0, p.text_muted, 1.2);
                draw_icon(c, IconId::Dock, bx + 30.0, cy, 9.5, p.text_secondary, 1.2);
                draw_icon(c, IconId::StartGrid, bx + 44.0, cy, 9.5, p.text_primary, 1.2);
                for i in 0..3 {
                    c.fill_circle(bx + 62.0 + i as f32 * 13.0, cy, 3.2, if i == 0 { Rgba::WHITE } else { p.text_muted });
                }
                c.draw_text("12:00", bx + 158.0, by, 40.0, bh, font, 9.0, false, p.text_primary, TextAlign::Right);
            }
        }
    }
}

fn draw_preview_visualizer(
    c: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    style: VisualizerStyle,
    color: Rgba,
) {
    let heights = [0.45f32, 0.92, 0.65, 1.0, 0.55, 0.80];
    let gap = 2.0;
    let bar_w = ((w - gap * (heights.len() as f32 - 1.0)) / heights.len() as f32).max(2.0);
    for (i, &frac) in heights.iter().enumerate() {
        let bx = x + i as f32 * (bar_w + gap);
        let bh = (h * frac).max(3.0);
        if style == VisualizerStyle::Bars {
            c.fill_rounded_rect(bx, y + h - bh, bar_w, bh, 1.5, 1.5, color);
        } else {
            let blocks = ((bh / 4.0).round() as i32).max(1);
            for b in 0..blocks {
                let by = y + h - (b as f32 + 1.0) * 4.0 + 1.0;
                c.fill_rounded_rect(bx, by, bar_w, 2.5, 0.8, 0.8, color);
            }
        }
    }
}

fn draw_preview_pet(c: &Canvas<'_>, cx: f32, cy: f32, kind: PetKind, accent: Rgba, fg: Rgba) {
    // Cute geometric mini-pet silhouette
    c.fill_circle(cx, cy + 1.0, 7.0, accent);
    match kind {
        PetKind::Cat => {
            c.fill_rounded_rect(cx - 6.5, cy - 8.5, 4.0, 5.0, 1.2, 1.2, accent);
            c.fill_rounded_rect(cx + 2.5, cy - 8.5, 4.0, 5.0, 1.2, 1.2, accent);
        }
        PetKind::Dog => {
            c.fill_rounded_rect(cx - 9.0, cy - 3.5, 3.5, 7.5, 1.5, 1.5, accent.with_alpha(0.85));
            c.fill_rounded_rect(cx + 5.5, cy - 3.5, 3.5, 7.5, 1.5, 1.5, accent.with_alpha(0.85));
        }
        PetKind::Bunny => {
            c.fill_rounded_rect(cx - 4.5, cy - 11.5, 3.0, 8.0, 1.5, 1.5, accent);
            c.fill_rounded_rect(cx + 1.5, cy - 11.5, 3.0, 8.0, 1.5, 1.5, accent);
        }
    }
    c.fill_circle(cx - 2.6, cy + 0.5, 1.2, Rgba::from_hex(0x0A0B0F));
    c.fill_circle(cx + 2.6, cy + 0.5, 1.2, Rgba::from_hex(0x0A0B0F));
    c.fill_circle(cx, cy + 3.0, 1.0, fg);
}

// ---------------------------------------------------------------------------
// Immediate-mode Settings Card & Control Builder
// ---------------------------------------------------------------------------

pub(super) struct UiBuilder<'a, 'b> {
    pub(super) c: &'a Canvas<'b>,
    pub(super) font: &'a str,
    pub(super) pal: &'a SettingsPalette,
    pub(super) s: f32,
    pub(super) x: f32,
    pub(super) w: f32,
    pub(super) y: f32,
    pub(super) view_h: f32,
    pub(super) hover: Option<(f32, f32)>,
    pub(super) targets: &'a mut Vec<ClickTarget>,
    pub(super) toggles: &'a mut HashMap<BoolField, Spring1>,
    pub(super) dt: f32,
    pub(super) animating: &'a mut bool,
    /// `false` while running the layout measurement pass (no canvas draws, no hit targets).
    pub(super) draw: bool,
    /// Screen Y of the measured section body (group rects are stored relative to it).
    pub(super) origin_y: f32,
    /// Completed group rectangles, filled by the measurement pass.
    pub(super) groups_out: Option<&'a mut Vec<RectF>>,
    /// Group rectangles measured for the current section, consumed by the draw pass.
    pub(super) group_rects: &'a [RectF],
    pub(super) group_idx: usize,
    pub(super) group_open: bool,
    pub(super) group_x0: f32,
    pub(super) group_w0: f32,
    pub(super) group_y0: f32,
}

impl<'a, 'b> UiBuilder<'a, 'b> {
    #[inline]
    pub(super) fn is_visible(&self, row_h: f32) -> bool {
        !self.draw || (self.y + row_h >= -28.0 && self.y <= self.view_h + 28.0)
    }

    #[inline]
    pub(super) fn is_drawing(&self) -> bool {
        self.draw
    }

    /// Starts a new visual card group. The card background is painted from the
    /// height measured in the first layout pass, so every group has a clear,
    /// high-contrast start/end boundary.
    pub(super) fn group_title(&mut self, title: &str) {
        let s = self.s;
        self.close_group();
        self.y += 14.0 * s;
        self.group_open = true;
        self.group_x0 = self.x;
        self.group_w0 = self.w;
        self.group_y0 = self.y;

        if self.draw {
            if let Some(mr) = self.group_rects.get(self.group_idx) {
                let r = RectF::new(self.group_x0, self.origin_y + mr.y, self.group_w0, mr.h);
                self.c.fill_rounded_rect(
                    r.x,
                    r.y,
                    r.w,
                    r.h,
                    13.0 * s,
                    13.0 * s,
                    self.pal.bg_card,
                );
                self.c.stroke_rounded_rect(
                    r.x + 0.5,
                    r.y + 0.5,
                    r.w - 1.0,
                    r.h - 1.0,
                    13.0 * s,
                    13.0 * s,
                    1.0,
                    self.pal.border_card,
                );
                // Accent tick marks the start of each settings group.
                self.c.fill_rounded_rect(
                    r.x + 4.0 * s,
                    r.y + 13.0 * s,
                    2.5 * s,
                    16.0 * s,
                    1.25 * s,
                    1.25 * s,
                    self.pal.slider_fill.with_alpha(0.85),
                );
            }
            self.group_idx += 1;
        }

        let inner_x = self.group_x0 + 12.0 * s;
        let inner_w = (self.group_w0 - 24.0 * s).max(80.0);
        if self.draw {
            self.c.draw_text(
                title,
                inner_x,
                self.y + 12.0 * s,
                inner_w,
                18.0 * s,
                self.font,
                11.5 * s,
                true,
                self.pal.text_muted,
                TextAlign::Left,
            );
        }
        self.y += 34.0 * s;
        self.x = inner_x;
        self.w = inner_w;
    }

    /// Closes the current group card and records its measured height.
    pub(super) fn close_group(&mut self) {
        if !self.group_open {
            return;
        }
        let s = self.s;
        self.group_open = false;
        self.x = self.group_x0;
        self.w = self.group_w0;
        self.y += 12.0 * s;
        if let Some(out) = self.groups_out.as_deref_mut() {
            out.push(RectF::new(0.0, self.group_y0, self.group_w0, self.y - self.group_y0));
        }
        self.y += 12.0 * s;
    }

    pub(super) fn flat_row(&self, h: f32) -> RectF {
        let r = RectF::new(self.x, self.y, self.w, h);
        if self.draw {
            self.c.fill_rect(
                r.x,
                r.y + r.h - 1.0,
                r.w,
                1.0,
                self.pal.border_hairline,
            );
        }
        r
    }

    pub(super) fn row_card_bg(&self, h: f32) -> RectF {
        let s = self.s;
        let r = RectF::new(self.x, self.y, self.w, h);
        if self.draw {
            self.c.fill_rounded_rect(r.x, r.y, r.w, r.h, 10.0 * s, 10.0 * s, self.pal.bg_control);
            self.c.stroke_rounded_rect(
                r.x + 0.5,
                r.y + 0.5,
                r.w - 1.0,
                r.h - 1.0,
                10.0 * s,
                10.0 * s,
                1.0,
                self.pal.border_hairline,
            );
        }
        r
    }

    pub(super) fn switch_row(&mut self, title: &str, subtitle: &str, value: bool, field: BoolField) {
        self.switch_row_locked(title, subtitle, value, field, false);
    }

    pub(super) fn switch_row_locked(
        &mut self,
        title: &str,
        subtitle: &str,
        value: bool,
        field: BoolField,
        locked: bool,
    ) {
        let s = self.s;
        let h = if subtitle.is_empty() { 54.0 * s } else { 68.0 * s };
        if !self.draw {
            self.y += h;
            return;
        }
        let target = if value { 1.0 } else { 0.0 };
        let spring = self.toggles.entry(field).or_insert(Spring1 { pos: target, vel: 0.0 });
        if spring.step(target, self.dt) {
            *self.animating = true;
        }
        let t = spring.pos;
        if !self.is_visible(h) {
            self.y += h;
            return;
        }

        let r = self.flat_row(h);
        self.draw_row_labels(r, title, subtitle, 78.0 * s);

        let sw_w = 48.0 * s;
        let sw_h = 26.0 * s;
        let sw = RectF::new(r.x + r.w - sw_w - 4.0 * s, r.y + (h - sw_h) * 0.5, sw_w, sw_h);
        let hov = !locked && self.is_hovered(sw);

        let tc = t.clamp(0.0, 1.0);

        let off = if hov {
            self.pal.switch_off_hover
        } else {
            self.pal.switch_off_bg
        };
        let on_col = if locked {
            Rgba::from_hex_alpha(0x6B7280, 0.55)
        } else {
            Rgba::from_hex(0x34C759)
        };
        let track_col = off.lerp(on_col, tc);
        self.c.fill_rounded_rect(sw.x, sw.y, sw.w, sw.h, sw_h * 0.5, sw_h * 0.5, track_col);
        if tc < 0.98 || locked {
            self.c.stroke_rounded_rect(
                sw.x,
                sw.y,
                sw.w,
                sw.h,
                sw_h * 0.5,
                sw_h * 0.5,
                1.0,
                self.pal.switch_off_border.with_alpha(if locked {
                    0.35
                } else {
                    self.pal.switch_off_border.a * (1.0 - tc)
                }),
            );
        }

        let knob_r = 9.5 * s;
        let left_cx = sw.x + sw_h * 0.5;
        let right_cx = sw.x + sw.w - sw_h * 0.5;
        let knob_cx = left_cx + (right_cx - left_cx) * t;
        let knob_cy = sw.y + sw_h * 0.5;
        self.c.fill_circle(
            knob_cx,
            knob_cy + 1.0 * s,
            knob_r + 0.5 * s,
            Rgba::new(0.0, 0.0, 0.0, if locked { 0.14 } else { 0.28 }),
        );
        self.c.fill_circle(
            knob_cx,
            knob_cy,
            knob_r,
            if locked { Rgba::WHITE.with_alpha(0.78) } else { Rgba::WHITE },
        );

        if !locked {
            self.targets.push(ClickTarget {
                rect: sw,
                action: Action::ToggleBool(field),
                in_content: true,
            });
        }
        self.y += h;
    }

    pub(super) fn slider_row(
        &mut self,
        title: &str,
        subtitle: &str,
        ratio: f32,
        readout: &str,
        id: SliderId,
    ) {
        let s = self.s;
        let h = if subtitle.is_empty() { 54.0 * s } else { 68.0 * s };
        if !self.draw || !self.is_visible(h) {
            self.y += h;
            return;
        }
        let r = self.flat_row(h);
        self.draw_row_labels(r, title, subtitle, 260.0 * s);

        let val_w = 64.0 * s;
        let val_x = r.x + r.w - val_w - 4.0 * s;
        self.c.draw_text(
            readout,
            val_x,
            r.y,
            val_w,
            h,
            self.font,
            13.5 * s,
            true,
            self.pal.text_primary,
            TextAlign::Right,
        );

        let track_w = 176.0 * s;
        let track_x = val_x - track_w - 14.0 * s;
        let track_cy = r.y + h * 0.5;
        let track_h = 4.0 * s;
        let hit_rect = RectF::new(track_x - 8.0 * s, r.y + 8.0 * s, track_w + 16.0 * s, h - 16.0 * s);
        let ratio = ratio.clamp(0.0, 1.0);

        self.c.fill_rounded_rect(
            track_x,
            track_cy - track_h * 0.5,
            track_w,
            track_h,
            track_h * 0.5,
            track_h * 0.5,
            self.pal.slider_track_bg,
        );
        self.c.fill_rounded_rect(
            track_x,
            track_cy - track_h * 0.5,
            (track_w * ratio).max(track_h),
            track_h,
            track_h * 0.5,
            track_h * 0.5,
            self.pal.slider_fill,
        );
        let thumb_x = track_x + track_w * ratio;
        let thumb_r = if self.is_hovered(hit_rect) { 8.5 * s } else { 7.5 * s };
        self.c.fill_circle(thumb_x, track_cy, thumb_r, self.pal.slider_thumb);
        self.c.stroke_circle(thumb_x, track_cy, thumb_r, 1.5, self.pal.slider_thumb_ring);

        self.targets.push(ClickTarget {
            rect: hit_rect,
            action: Action::SliderTrack {
                id,
                track_x,
                track_w,
            },
            in_content: true,
        });
        self.y += h;
    }

    /// Full-width segmented control stacked below its label. Used for options that
    /// would otherwise squeeze the row title into ellipsis.
    pub(super) fn segmented_row_stacked(
        &mut self,
        title: &str,
        subtitle: &str,
        items: &[(&str, bool, Option<Rgba>, Action)],
    ) {
        let s = self.s;
        let header_h = if subtitle.is_empty() { 42.0 * s } else { 58.0 * s };
        let h = header_h + 44.0 * s;
        if !self.draw || !self.is_visible(h) {
            self.y += h;
            return;
        }
        let r = self.flat_row(h);
        self.c.draw_text(
            title,
            r.x + 2.0 * s,
            r.y + 9.0 * s,
            r.w - 16.0 * s,
            22.0 * s,
            self.font,
            16.0 * s,
            true,
            self.pal.text_primary,
            TextAlign::Left,
        );
        if !subtitle.is_empty() {
            self.c.draw_text(
                subtitle,
                r.x + 2.0 * s,
                r.y + 31.0 * s,
                r.w - 16.0 * s,
                18.0 * s,
                self.font,
                13.5 * s,
                false,
                self.pal.text_secondary,
                TextAlign::Left,
            );
        }

        let cont_h = 34.0 * s;
        let cont_w = (items.len() as f32 * 170.0 * s)
            .min(r.w - 6.0 * s)
            .max(150.0 * s);
        // Wrapped controls hug the right edge, like `justify-content: flex-end`
        // with `flex-wrap: wrap` - never left-aligned under the labels.
        let cont = RectF::new(
            r.x + r.w - cont_w - 2.0 * s,
            r.y + header_h + 2.0 * s,
            cont_w,
            cont_h,
        );
        self.c.fill_rounded_rect(
            cont.x,
            cont.y,
            cont.w,
            cont.h,
            9.0 * s,
            9.0 * s,
            self.pal.pill_track_bg,
        );
        self.c.stroke_rounded_rect(
            cont.x,
            cont.y,
            cont.w,
            cont.h,
            9.0 * s,
            9.0 * s,
            1.0,
            self.pal.pill_track_border,
        );
        let pad = 3.0 * s;
        let each_w = (cont.w - pad * 2.0) / items.len().max(1) as f32;
        for (i, (label, active, dot, act)) in items.iter().enumerate() {
            let pill = RectF::new(
                cont.x + pad + i as f32 * each_w,
                cont.y + pad,
                each_w,
                cont.h - pad * 2.0,
            );
            self.draw_seg_pill(pill, label, *active, *dot, act.clone());
        }
        self.y += h;
    }

    pub(super) fn segmented_row(&mut self, title: &str, subtitle: &str, items: &[(&str, bool, Option<Rgba>, Action)]) {
        let s = self.s;
        let single_line = items.len() <= 5 && items.iter().all(|(l, _, _, _)| l.len() <= 18);
        if single_line {
            // If the subtitle cannot fit next to the pill group, use the stacked
            // full-width layout instead of silently ellipsizing the explanation.
            let max_share = if items.len() >= 5 { 0.68 } else { 0.62 };
            let per_item = match items.len() {
                0..=3 => 132.0,
                _ => 106.0,
            };
            let seg_w = (items.len() as f32 * per_item * s).min(self.w * max_share);
            let label_space = (self.w - seg_w - 34.0 * s).max(40.0);
            let needed = subtitle.chars().count() as f32 * 6.8 * s;
            if !subtitle.is_empty() && needed > label_space {
                self.segmented_row_stacked(title, subtitle, items);
                return;
            }
            let h = if subtitle.is_empty() { 56.0 * s } else { 68.0 * s };
            if !self.draw || !self.is_visible(h) {
                self.y += h;
                return;
            }
            let r = self.flat_row(h);
            self.draw_row_labels(r, title, subtitle, seg_w + 22.0 * s);

            let cont_h = 34.0 * s;
            let cont = RectF::new(r.x + r.w - seg_w - 4.0 * s, r.y + (h - cont_h) * 0.5, seg_w, cont_h);
            self.c.fill_rounded_rect(
                cont.x,
                cont.y,
                cont.w,
                cont.h,
                9.0 * s,
                9.0 * s,
                self.pal.pill_track_bg,
            );
            self.c.stroke_rounded_rect(
                cont.x,
                cont.y,
                cont.w,
                cont.h,
                9.0 * s,
                9.0 * s,
                1.0,
                self.pal.pill_track_border,
            );

            let pad = 3.0 * s;
            let each_w = (cont.w - pad * 2.0) / items.len().max(1) as f32;
            for (i, (label, active, dot, act)) in items.iter().enumerate() {
                let pill = RectF::new(cont.x + pad + i as f32 * each_w, cont.y + pad, each_w, cont.h - pad * 2.0);
                self.draw_seg_pill(pill, label, *active, *dot, act.clone());
            }
            self.y += h;
        } else {
            let cols = 5usize.min(items.len().max(1));
            let rows = (items.len() + cols - 1) / cols;
            let header_h = if subtitle.is_empty() { 38.0 * s } else { 52.0 * s };
            let row_step = 42.0 * s;
            let pill_h = 34.0 * s;
            let h = header_h + rows as f32 * row_step + 12.0 * s;
            if !self.draw || !self.is_visible(h) {
                self.y += h;
                return;
            }
            let r = self.flat_row(h);
            self.c.draw_text(
                title,
                r.x + 2.0 * s,
                r.y + 10.0 * s,
                r.w - 16.0 * s,
                22.0 * s,
                self.font,
                16.0 * s,
                true,
                self.pal.text_primary,
                TextAlign::Left,
            );
            if !subtitle.is_empty() {
                self.c.draw_text(
                    subtitle,
                    r.x + 2.0 * s,
                    r.y + 32.0 * s,
                    r.w - 16.0 * s,
                    18.0 * s,
                    self.font,
                    13.5 * s,
                    false,
                    self.pal.text_secondary,
                    TextAlign::Left,
                );
            }

            let grid_x = r.x + 2.0 * s;
            let grid_w = r.w - 6.0 * s;
            let gap = 8.0 * s;
            let cell_w = (grid_w - gap * (cols as f32 - 1.0)) / cols as f32;

            for (idx, (label, active, dot, act)) in items.iter().enumerate() {
                let row = idx / cols;
                let col = idx % cols;
                let pill = RectF::new(
                    grid_x + col as f32 * (cell_w + gap),
                    r.y + header_h + row as f32 * row_step,
                    cell_w,
                    pill_h,
                );
                if !*active {
                    self.c.fill_rounded_rect(
                        pill.x,
                        pill.y,
                        pill.w,
                        pill.h,
                        8.0 * s,
                        8.0 * s,
                        self.pal.pill_inactive_bg,
                    );
                    self.c.stroke_rounded_rect(
                        pill.x,
                        pill.y,
                        pill.w,
                        pill.h,
                        8.0 * s,
                        8.0 * s,
                        1.0,
                        self.pal.pill_track_border,
                    );
                }
                self.draw_seg_pill(pill, label, *active, *dot, act.clone());
            }
            self.y += h;
        }
    }

    fn draw_seg_pill(&mut self, pill: RectF, label: &str, active: bool, dot: Option<Rgba>, act: Action) {
        let s = self.s;
        let hov = self.is_hovered(pill);
        if active {
            self.c.fill_rounded_rect(pill.x, pill.y, pill.w, pill.h, 7.0 * s, 7.0 * s, self.pal.pill_active_bg);
        } else if hov {
            self.c.fill_rounded_rect(
                pill.x,
                pill.y,
                pill.w,
                pill.h,
                7.0 * s,
                7.0 * s,
                self.pal.pill_inactive_hover,
            );
        }

        let fg = if active {
            self.pal.pill_active_fg
        } else {
            self.pal.pill_inactive_fg
        };

        if let Some(dot_col) = dot {
            self.c.fill_circle(pill.x + 13.0 * s, pill.y + pill.h * 0.5, 5.0 * s, dot_col);
            self.c.stroke_circle(
                pill.x + 13.0 * s,
                pill.y + pill.h * 0.5,
                5.0 * s,
                1.0,
                self.pal.border_control,
            );
            self.c.draw_text(
                label,
                pill.x + 23.0 * s,
                pill.y,
                pill.w - 27.0 * s,
                pill.h,
                self.font,
                13.5 * s,
                active,
                fg,
                TextAlign::Left,
            );
        } else {
            self.c.draw_text(
                label,
                pill.x + 4.0 * s,
                pill.y,
                pill.w - 8.0 * s,
                pill.h,
                self.font,
                13.5 * s,
                active,
                fg,
                TextAlign::Center,
            );
        }

        self.targets.push(ClickTarget {
            rect: pill,
            action: act,
            in_content: true,
        });
    }

    pub(super) fn action_row(
        &mut self,
        title: &str,
        subtitle: &str,
        btn_label: &str,
        accent_bg: Option<Rgba>,
        action: Action,
    ) {
        let s = self.s;
        let h = if subtitle.is_empty() { 54.0 * s } else { 68.0 * s };
        if !self.draw || !self.is_visible(h) {
            self.y += h;
            return;
        }
        let r = self.flat_row(h);
        let btn_w = (btn_label.len() as f32 * 8.6 * s + 30.0 * s).clamp(110.0 * s, 240.0 * s);
        self.draw_row_labels(r, title, subtitle, btn_w + 20.0 * s);

        let btn_h = 34.0 * s;
        let btn = RectF::new(r.x + r.w - btn_w - 4.0 * s, r.y + (h - btn_h) * 0.5, btn_w, btn_h);
        self.draw_button(btn, btn_label, accent_bg, action);
        self.y += h;
    }

    pub(super) fn draw_button(&mut self, btn: RectF, label: &str, accent_bg: Option<Rgba>, action: Action) {
        if !self.draw {
            return;
        }
        let s = self.s;
        let hov = self.is_hovered(btn);
        let (bg, fg, border) = match accent_bg {
            Some(col) => {
                let fill = if self.pal.is_light {
                    let base_a = col.a.max(0.88);
                    col.with_alpha(if hov { (base_a + 0.12).min(1.0) } else { base_a })
                } else if hov {
                    col.with_alpha((col.a + 0.14).min(1.0))
                } else {
                    col
                };
                (
                    fill,
                    Rgba::WHITE,
                    if self.pal.is_light {
                        fill
                    } else if hov {
                        self.pal.border_control_hover
                    } else {
                        self.pal.border_control
                    },
                )
            }
            None => (
                if hov {
                    self.pal.bg_control_hover
                } else {
                    self.pal.bg_control
                },
                self.pal.text_primary,
                if hov {
                    self.pal.border_control_hover
                } else {
                    self.pal.border_control
                },
            ),
        };
        self.c.fill_rounded_rect(btn.x, btn.y, btn.w, btn.h, 8.0 * s, 8.0 * s, bg);
        self.c.stroke_rounded_rect(
            btn.x,
            btn.y,
            btn.w,
            btn.h,
            8.0 * s,
            8.0 * s,
            1.0,
            border,
        );
        self.c.draw_text(
            label,
            btn.x + 8.0 * s,
            btn.y,
            btn.w - 16.0 * s,
            btn.h,
            self.font,
            13.5 * s,
            true,
            fg,
            TextAlign::Center,
        );
        self.targets.push(ClickTarget {
            rect: btn,
            action,
            in_content: true,
        });
    }

    pub(super) fn info_banner(&mut self, title: &str, body: &str, accent: Rgba) {
        let s = self.s;
        let max_w = self.w;
        let inner_max = (max_w - 32.0 * s).max(80.0);
        // Measure the real text so the banner hugs its content instead of
        // spanning a wide, mostly empty strip on maximized windows.
        let (body_tw, body_th) = self
            .c
            .measure_text_wrapped(body, self.font, 13.0 * s, false, inner_max);
        let (title_tw, _) = self
            .c
            .measure_text(title, self.font, 14.5 * s, true, inner_max, 24.0 * s);
        let content_w = title_tw.max(body_tw);
        let min_banner_w = (320.0 * s).min(max_w);
        let banner_w = (content_w + 32.0 * s).clamp(min_banner_w, max_w);
        let body_w = (banner_w - 32.0 * s).max(80.0);
        let body_h = if banner_w < max_w - 1.0 {
            self.c
                .measure_text_wrapped(body, self.font, 13.0 * s, false, body_w)
                .1
                .max(18.0 * s)
        } else {
            body_th.max(18.0 * s)
        };
        let h = 32.0 * s + body_h + 12.0 * s;
        if !self.draw || !self.is_visible(h + 12.0 * s) {
            self.y += h + 12.0 * s;
            return;
        }
        let r = RectF::new(self.x, self.y, banner_w, h);
        self.c.fill_rounded_rect(
            r.x,
            r.y,
            r.w,
            r.h,
            11.0 * s,
            11.0 * s,
            accent.with_alpha(if self.pal.is_light { 0.09 } else { 0.11 }),
        );
        self.c.stroke_rounded_rect(r.x, r.y, r.w, r.h, 11.0 * s, 11.0 * s, 1.0, accent.with_alpha(0.32));
        self.c.draw_text(
            title,
            r.x + 16.0 * s,
            r.y + 9.0 * s,
            body_w,
            20.0 * s,
            self.font,
            14.5 * s,
            true,
            accent,
            TextAlign::Left,
        );
        self.c.draw_text_wrapped(
            body,
            r.x + 16.0 * s,
            r.y + 32.0 * s,
            body_w,
            body_h,
            self.font,
            13.0 * s,
            false,
            self.pal.text_body,
        );
        self.y += h + 12.0 * s;
    }

    pub(super) fn key_value_row(&mut self, key: &str, val: &str) {
        let s = self.s;
        let h = 50.0 * s;
        if !self.draw || !self.is_visible(h) {
            self.y += h;
            return;
        }
        let r = self.flat_row(h);
        self.c.draw_text(
            key,
            r.x + 2.0 * s,
            r.y,
            r.w * 0.55,
            h,
            self.font,
            15.0 * s,
            false,
            self.pal.text_body,
            TextAlign::Left,
        );
        let badge_w = (val.len() as f32 * 8.2 * s + 26.0 * s).clamp(74.0 * s, 260.0 * s);
        let badge_h = 30.0 * s;
        let br = RectF::new(r.x + r.w - badge_w - 4.0 * s, r.y + (h - badge_h) * 0.5, badge_w, badge_h);
        self.c.fill_rounded_rect(
            br.x,
            br.y,
            br.w,
            br.h,
            7.0 * s,
            7.0 * s,
            self.pal.kbd_bg,
        );
        self.c.stroke_rounded_rect(
            br.x,
            br.y,
            br.w,
            br.h,
            7.0 * s,
            br.h.min(7.0 * s),
            1.0,
            self.pal.kbd_border,
        );
        self.c.draw_text(
            val,
            br.x + 6.0 * s,
            br.y,
            br.w - 12.0 * s,
            br.h,
            self.font,
            13.0 * s,
            true,
            self.pal.kbd_fg,
            TextAlign::Center,
        );
        self.y += h;
    }

    pub(super) fn draw_row_labels(&self, r: RectF, title: &str, subtitle: &str, right_reserve: f32) {
        let s = self.s;
        let text_w = (r.w - right_reserve - 12.0 * s).max(100.0 * s);
        if subtitle.is_empty() {
            self.c.draw_text(
                title,
                r.x + 2.0 * s,
                r.y,
                text_w,
                r.h,
                self.font,
                16.0 * s,
                true,
                self.pal.text_primary,
                TextAlign::Left,
            );
        } else {
            self.c.draw_text(
                title,
                r.x + 2.0 * s,
                r.y + 11.0 * s,
                text_w,
                22.0 * s,
                self.font,
                16.0 * s,
                true,
                self.pal.text_primary,
                TextAlign::Left,
            );
            self.c.draw_text(
                subtitle,
                r.x + 2.0 * s,
                r.y + 36.0 * s,
                text_w,
                20.0 * s,
                self.font,
                13.5 * s,
                false,
                self.pal.text_secondary,
                TextAlign::Left,
            );
        }
    }

    fn is_hovered(&self, r: RectF) -> bool {
        self.hover.map(|(x, y)| r.contains(x, y)).unwrap_or(false)
    }

    pub(super) fn spacer(&mut self, px: f32) {
        self.y += px * self.s;
    }
}
