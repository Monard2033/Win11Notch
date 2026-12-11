use crate::config::PinnedApp;
use crate::theme::{resolve_font_family, Rgba, SurfacePalette};
use crate::ui::icons::{draw_icon, IconId};
use crate::win32::d2d::{Canvas, TextAlign};
use crate::win32::dpi;

use super::indexer::{icon_for_app_name, monogram_for, resolution_scale};
use super::recent::{relative_age, RecentItem};
use super::{
    stats_signature, HitAction, HitRegion, QuickActionId, RectF, RenderConfigSig, SearchEntry, SearchTarget,
    StartMenuInner,
};

type Rgba32 = Option<(u32, u32, Vec<u8>)>;

#[derive(Debug, Clone)]
struct HomeTile {
    name: String,
    icon: Option<IconId>,
    /// Path the shell icon is extracted from (empty for built-in tiles).
    icon_path: String,
    action: HitAction,
}

/// Values shown in the system glance strip.
#[derive(Debug, Clone, Copy)]
struct Glance {
    cpu: f32,
    ram: f32,
    disk: f32,
    uptime_secs: u64,
}

fn build_home_tiles(pinned: &[PinnedApp]) -> Vec<HomeTile> {
    let mut tiles: Vec<HomeTile> = pinned
        .iter()
        .take(8)
        .map(|app| HomeTile {
            name: app.name.clone(),
            icon: icon_for_app_name(&app.name, &app.exe_path),
            icon_path: app.exe_path.clone(),
            action: HitAction::LaunchPath(app.exe_path.clone()),
        })
        .collect();

    if tiles.len() < 4
        && !tiles
            .iter()
            .any(|t| t.name.eq_ignore_ascii_case("Task Manager"))
    {
        tiles.push(HomeTile {
            name: "Task Mgr".to_string(),
            icon: Some(IconId::Cpu),
            icon_path: String::new(),
            action: HitAction::QuickAction(QuickActionId::TaskManager),
        });
    }
    tiles
}

impl StartMenuInner {
    pub(super) fn redraw(&mut self) -> bool {
        let (cfg, keep_awake, glance, stats_sig) = match self.state.lock() {
            Ok(s) => (
                s.config.clone(),
                s.keep_awake_active,
                Glance {
                    cpu: s.stats.cpu_percent,
                    ram: s.stats.ram_percent,
                    disk: s.stats.disk_percent,
                    uptime_secs: unsafe {
                        windows::Win32::System::SystemInformation::GetTickCount64()
                    } / 1000,
                },
                stats_signature(&s.stats),
            ),
            Err(_) => return false,
        };

        self.last_sig = Some(RenderConfigSig {
            surface: cfg.surface,
            font: cfg.font_family,
            higher_contrast: cfg.higher_contrast_text,
            keep_awake,
            pinned_len: cfg.taskbar_pinned_apps.len(),
            stats_sig,
        });

        let mon = dpi::monitor_from_point(self.win_x + (self.win_w as i32 / 2), self.win_y);
        let s = resolution_scale(&mon);

        if self.surface.resize(self.win_w, self.win_h).is_err() {
            return false;
        }

        let is_search = !self.query.trim().is_empty();
        if is_search {
            self.refresh_search_results(&cfg.taskbar_pinned_apps);
        }

        let palette = SurfacePalette::from_style(cfg.surface, cfg.higher_contrast_text);
        let font = resolve_font_family(cfg.font_family);
        let query_str = self.query.clone();
        let selected_idx = self.selected_idx;
        let scroll_offset = self.scroll_offset;
        let cursor_on = self.cursor_on;
        let hover_pos = self.hover_pos;
        let results_snapshot = if is_search {
            self.cached_results.clone()
        } else {
            Vec::new()
        };

        // Home data + shell icons are resolved before drawing (cached per path).
        let tiles = build_home_tiles(&cfg.taskbar_pinned_apps);
        let tile_icons: Vec<Rgba32> = tiles
            .iter()
            .map(|t| {
                if t.icon_path.is_empty() {
                    None
                } else {
                    self.cached_icon(&t.icon_path)
                }
            })
            .collect();
        // Real app icons for the visible search rows (apps, pinned, Store apps).
        let result_icons: Vec<Rgba32> = results_snapshot
            .iter()
            .enumerate()
            .map(|(i, e)| match &e.target {
                SearchTarget::LaunchPath { path } if i < scroll_offset + 16 => self.cached_icon(path),
                _ => None,
            })
            .collect();
        let recent = self.recent_items.clone();
        let recent_icons: Vec<Rgba32> = if is_search {
            Vec::new()
        } else {
            recent.iter().map(|r| self.cached_type_icon(&r.name)).collect()
        };
        let power_armed = self.power_armed.map(|(id, _)| id);
        let _ = keep_awake;

        let mut regions = Vec::with_capacity(32);
        let mut computed_vis_rows = self.visible_search_rows;

        let win_w = self.win_w as f32;
        let win_h = self.win_h as f32;
        let engine = self.engine.clone();

        let draw_res = self.surface.draw(&engine, |c| {
            c.clear(Rgba::TRANSPARENT);

            // Card inset by 2px so the 1px rounded hairline border never clips and outer pixels stay pure 0.0 alpha.
            let pad_outer = 2.0;
            let cx = pad_outer;
            let cy = pad_outer;
            let cw = (win_w - pad_outer * 2.0).max(100.0);
            let ch = (win_h - pad_outer * 2.0).max(120.0);
            let corner_r = (20.0 * s).min(cw * 0.16).min(ch * 0.16);

            let glass_top = palette
                .bg
                .lerp(Rgba::from_hex(0x1E222E), 0.16)
                .with_alpha((palette.bg.a + 0.05).min(0.97));
            let glass_bot = palette.bg.with_alpha((palette.bg.a + 0.07).min(0.98));
            c.fill_vertical_gradient_rounded_rect(cx, cy, cw, ch, corner_r, glass_top, glass_bot);
            c.stroke_rounded_rect(cx, cy, cw, ch, corner_r, corner_r, 1.0, palette.border);

            let inset_x = cx + 16.0 * s;
            let inner_w = (cw - 32.0 * s).max(80.0);
            let top_y = cy + 14.0 * s;

            // --- 1. Top Search Bar ---
            let search_h = 38.0 * s;
            draw_search_bar(
                c,
                inset_x,
                top_y,
                inner_w,
                search_h,
                s,
                &palette,
                font,
                &query_str,
                is_search,
                cursor_on,
                hover_pos,
                &mut regions,
            );

            // --- Footer Geometry (anchored to bottom of card) ---
            let footer_h = 34.0 * s;
            let footer_y = cy + ch - 12.0 * s - footer_h;
            let body_top = top_y + search_h + 12.0 * s;
            let body_bottom = footer_y - 10.0 * s;

            // --- 2. Body: Default Home Grid + Quick Actions OR Live Search Results ---
            if !is_search {
                let next_y = draw_pinned_grid(
                    c,
                    inset_x,
                    body_top,
                    inner_w,
                    s,
                    &palette,
                    font,
                    &tiles,
                    &tile_icons,
                    hover_pos,
                    &mut regions,
                );
                let next_y = draw_glance_strip(
                    c, inset_x, next_y, inner_w, s, &palette, font, glance, hover_pos, &mut regions,
                );
                draw_recent_files(
                    c,
                    inset_x,
                    next_y,
                    inner_w,
                    body_bottom,
                    s,
                    &palette,
                    font,
                    &recent,
                    &recent_icons,
                    hover_pos,
                    &mut regions,
                );
            } else {
                computed_vis_rows = draw_search_results(
                    c,
                    inset_x,
                    body_top,
                    inner_w,
                    body_bottom,
                    s,
                    &palette,
                    font,
                    &results_snapshot,
                    &result_icons,
                    selected_idx,
                    scroll_offset,
                    hover_pos,
                    &mut regions,
                );
            }

            // --- 3. Bottom Bar Footer ---
            draw_footer_bar(
                c,
                inset_x,
                footer_y,
                inner_w,
                footer_h,
                s,
                &palette,
                font,
                power_armed,
                hover_pos,
                &mut regions,
            );
        });

        self.visible_search_rows = computed_vis_rows;
        self.hit_regions = regions;

        if draw_res.is_err() {
            return false;
        }
        self.surface
            .present(self.hwnd, self.win_x, self.win_y)
            .is_ok()
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_search_bar(
    c: &Canvas<'_>,
    inset_x: f32,
    top_y: f32,
    inner_w: f32,
    search_h: f32,
    s: f32,
    palette: &SurfacePalette,
    font: &str,
    query_str: &str,
    is_search: bool,
    cursor_on: bool,
    hover_pos: Option<(f32, f32)>,
    regions: &mut Vec<HitRegion>,
) {
    let search_r = 11.0 * s;
    let search_bg = palette.card.with_alpha((palette.card.a + 0.10).min(0.95));
    let search_border = palette.border.with_alpha((palette.border.a + 0.08).min(0.45));
    c.fill_rounded_rect(inset_x, top_y, inner_w, search_h, search_r, search_r, search_bg);
    c.stroke_rounded_rect(
        inset_x,
        top_y,
        inner_w,
        search_h,
        search_r,
        search_r,
        1.0,
        search_border,
    );

    let icon_cx = inset_x + 17.0 * s;
    let icon_cy = top_y + search_h * 0.5;
    draw_icon(
        c,
        IconId::Search,
        icon_cx,
        icon_cy,
        14.5 * s,
        if is_search {
            palette.text_primary
        } else {
            palette.text_secondary
        },
        1.5 * s.sqrt(),
    );

    let clear_w = if !query_str.is_empty() { 26.0 * s } else { 0.0 };
    let text_x = inset_x + 34.0 * s;
    let text_w = (inner_w - 42.0 * s - clear_w).max(24.0);
    let font_sz = 13.0 * s;

    if query_str.is_empty() {
        if cursor_on {
            let cur_h = 16.0 * s;
            c.draw_rounded_bar(
                text_x,
                icon_cy - cur_h * 0.5,
                1.6 * s.max(1.0),
                cur_h,
                palette.text_primary.with_alpha(0.92),
            );
        }
        c.draw_text(
            "Search apps, settings · =12*7 · ?web",
            text_x + 4.0 * s,
            top_y,
            text_w - 4.0 * s,
            search_h,
            font,
            font_sz,
            false,
            palette.text_muted,
            TextAlign::Left,
        );
    } else {
        c.draw_text(
            query_str,
            text_x,
            top_y,
            text_w,
            search_h,
            font,
            font_sz,
            false,
            palette.text_primary,
            TextAlign::Left,
        );
        if cursor_on {
            let (tw, _) = c.measure_text(query_str, font, font_sz, false, text_w, search_h);
            let cur_x = (text_x + tw + 2.0 * s).min(text_x + text_w - 2.0);
            let cur_h = 16.0 * s;
            c.draw_rounded_bar(
                cur_x,
                icon_cy - cur_h * 0.5,
                1.7 * s.max(1.0),
                cur_h,
                palette.accent,
            );
        }

        let clear_rect = RectF::new(
            inset_x + inner_w - 30.0 * s,
            top_y + (search_h - 24.0 * s) * 0.5,
            24.0 * s,
            24.0 * s,
        );
        let clear_hov = hover_pos
            .map(|(x, y)| clear_rect.contains(x, y))
            .unwrap_or(false);
        if clear_hov {
            c.fill_rounded_rect(
                clear_rect.x,
                clear_rect.y,
                clear_rect.w,
                clear_rect.h,
                6.0 * s,
                6.0 * s,
                palette.card_hover,
            );
        }
        draw_icon(
            c,
            IconId::Close,
            clear_rect.x + clear_rect.w * 0.5,
            clear_rect.y + clear_rect.h * 0.5,
            11.0 * s,
            if clear_hov {
                palette.text_primary
            } else {
                palette.text_muted
            },
            1.4,
        );
        regions.push(HitRegion {
            rect: clear_rect,
            action: HitAction::ClearQuery,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pinned_grid(
    c: &Canvas<'_>,
    inset_x: f32,
    body_top: f32,
    inner_w: f32,
    s: f32,
    palette: &SurfacePalette,
    font: &str,
    tiles: &[HomeTile],
    tile_icons: &[Rgba32],
    hover_pos: Option<(f32, f32)>,
    regions: &mut Vec<HitRegion>,
) -> f32 {
    let mut cur_y = body_top;

    c.draw_text(
        "PINNED",
        inset_x + 2.0 * s,
        cur_y,
        inner_w,
        14.0 * s,
        font,
        10.0 * s,
        true,
        palette.text_muted,
        TextAlign::Left,
    );
    cur_y += 18.0 * s;

    let cols = 4usize;
    let tile_gap = 8.0 * s;
    let tile_w = (inner_w - tile_gap * (cols as f32 - 1.0)) / cols as f32;
    let rows = ((tiles.len() + cols - 1) / cols).max(1);
    let tile_h = if rows > 1 { 53.0 * s } else { 64.0 * s };

    for (i, tile) in tiles.iter().enumerate() {
        let col = i % cols;
        let row = i / cols;
        let tx = inset_x + col as f32 * (tile_w + tile_gap);
        let ty = cur_y + row as f32 * (tile_h + tile_gap * 0.75);
        let rect = RectF::new(tx, ty, tile_w, tile_h);
        let hovered = hover_pos
            .map(|(x, y)| rect.contains(x, y))
            .unwrap_or(false);

        let fill = if hovered {
            palette.card_hover
        } else {
            palette.card
        };
        let tr = 11.0 * s;
        c.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, tr, tr, fill);
        if hovered {
            c.stroke_rounded_rect(
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                tr,
                tr,
                1.0,
                palette.border,
            );
        }

        let badge_sz = if rows > 1 { 24.0 * s } else { 28.0 * s };
        let badge_x = rect.x + (rect.w - badge_sz) * 0.5;
        let badge_y = rect.y + if rows > 1 { 6.0 * s } else { 9.0 * s };
        let badge_r = 7.5 * s;
        let badge_bg = if hovered {
            palette.text_primary.with_alpha(0.14)
        } else {
            palette.text_primary.with_alpha(0.08)
        };
        let icon_col = if hovered {
            palette.text_primary
        } else {
            palette.text_secondary
        };
        if let Some((iw, ih, rgba)) = tile_icons.get(i).and_then(|o| o.as_ref()) {
            // Real application icon (shell), slightly larger than the glyph badge.
            let isz = badge_sz * 1.08;
            let ix = rect.x + (rect.w - isz) * 0.5;
            c.draw_rgba_bitmap(rgba, *iw, *ih, ix, badge_y - (isz - badge_sz) * 0.5, isz, isz, 0.0);
        } else if let Some(icon_id) = tile.icon {
            c.fill_rounded_rect(
                badge_x, badge_y, badge_sz, badge_sz, badge_r, badge_r, badge_bg,
            );
            draw_icon(
                c,
                icon_id,
                badge_x + badge_sz * 0.5,
                badge_y + badge_sz * 0.5,
                badge_sz * 0.56,
                icon_col,
                1.4,
            );
        } else {
            c.fill_rounded_rect(
                badge_x, badge_y, badge_sz, badge_sz, badge_r, badge_r, badge_bg,
            );
            let mono = monogram_for(&tile.name);
            c.draw_text(
                &mono,
                badge_x,
                badge_y,
                badge_sz,
                badge_sz,
                font,
                10.5 * s,
                true,
                icon_col,
                TextAlign::Center,
            );
        }

        let label_y = badge_y + badge_sz + 3.0 * s;
        let label_h = (rect.y + rect.h - label_y - 3.0 * s).max(12.0 * s);
        c.draw_text(
            &tile.name,
            rect.x + 4.0 * s,
            label_y,
            rect.w - 8.0 * s,
            label_h,
            font,
            10.5 * s,
            false,
            if hovered {
                palette.text_primary
            } else {
                palette.text_secondary
            },
            TextAlign::Center,
        );

        regions.push(HitRegion {
            rect,
            action: tile.action.clone(),
        });
    }

    cur_y
        + rows as f32 * tile_h
        + (rows.saturating_sub(1) as f32) * (tile_gap * 0.75)
        + 12.0 * s
}

fn gauge_color(palette: &SurfacePalette, pct: f32) -> Rgba {
    if pct >= 90.0 {
        palette.danger
    } else if pct >= 75.0 {
        palette.warning
    } else {
        palette.accent
    }
}

fn format_uptime(secs: u64) -> String {
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3600;
    let m = (secs % 3600) / 60;
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m")
    }
}

/// One-row system glance: CPU / RAM / Disk gauges + uptime. Click opens Task Manager.
#[allow(clippy::too_many_arguments)]
fn draw_glance_strip(
    c: &Canvas<'_>,
    inset_x: f32,
    start_y: f32,
    inner_w: f32,
    s: f32,
    palette: &SurfacePalette,
    font: &str,
    g: Glance,
    hover_pos: Option<(f32, f32)>,
    regions: &mut Vec<HitRegion>,
) -> f32 {
    let h = 34.0 * s;
    let strip = RectF::new(inset_x, start_y, inner_w, h);
    let hovered = hover_pos.map(|(x, y)| strip.contains(x, y)).unwrap_or(false);
    let r = 10.0 * s;
    c.fill_rounded_rect(
        strip.x,
        strip.y,
        strip.w,
        strip.h,
        r,
        r,
        if hovered { palette.card_hover } else { palette.card },
    );

    let cells: [(&str, String, Option<f32>); 4] = [
        ("CPU", format!("{:.0}%", g.cpu), Some(g.cpu)),
        ("RAM", format!("{:.0}%", g.ram), Some(g.ram)),
        ("Disk C:", format!("{:.0}%", g.disk), Some(g.disk)),
        ("Uptime", format_uptime(g.uptime_secs), None),
    ];
    let cell_w = strip.w / cells.len() as f32;
    for (i, (label, value, pct)) in cells.iter().enumerate() {
        let cx = strip.x + i as f32 * cell_w;
        if i > 0 {
            c.fill_rect(cx, strip.y + 8.0 * s, 1.0, strip.h - 16.0 * s, palette.border);
        }
        c.draw_text(
            label,
            cx + 10.0 * s,
            strip.y + 3.0 * s,
            cell_w - 14.0 * s,
            13.0 * s,
            font,
            9.0 * s,
            false,
            palette.text_muted,
            TextAlign::Left,
        );
        c.draw_text(
            value,
            cx + 10.0 * s,
            strip.y + 14.0 * s,
            cell_w - 14.0 * s,
            14.0 * s,
            font,
            11.5 * s,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        if let Some(p) = pct {
            let bw = (cell_w - 20.0 * s).max(10.0);
            let by = strip.y + strip.h - 5.5 * s;
            let bh = 2.4 * s;
            c.fill_rounded_rect(cx + 10.0 * s, by, bw, bh, bh * 0.5, bh * 0.5, palette.text_primary.with_alpha(0.10));
            let fw = bw * (p / 100.0).clamp(0.0, 1.0);
            c.fill_rounded_rect(cx + 10.0 * s, by, fw, bh, bh * 0.5, bh * 0.5, gauge_color(palette, *p));
        }
    }
    regions.push(HitRegion {
        rect: strip,
        action: HitAction::QuickAction(QuickActionId::TaskManager),
    });
    start_y + h + 12.0 * s
}

/// Recently used files from the shell Recent folder (newest first).
#[allow(clippy::too_many_arguments)]
fn draw_recent_files(
    c: &Canvas<'_>,
    inset_x: f32,
    start_y: f32,
    inner_w: f32,
    body_bottom: f32,
    s: f32,
    palette: &SurfacePalette,
    font: &str,
    items: &[RecentItem],
    icons: &[Rgba32],
    hover_pos: Option<(f32, f32)>,
    regions: &mut Vec<HitRegion>,
) {
    let mut cur_y = start_y;
    c.draw_text(
        "RECENT FILES",
        inset_x + 2.0 * s,
        cur_y,
        inner_w,
        14.0 * s,
        font,
        10.0 * s,
        true,
        palette.text_muted,
        TextAlign::Left,
    );
    // "Show all" opens the shell Recent folder in Explorer.
    let all_w = 64.0 * s;
    let all = RectF::new(inset_x + inner_w - all_w, cur_y - 2.0 * s, all_w, 18.0 * s);
    let all_hov = hover_pos.map(|(x, y)| all.contains(x, y)).unwrap_or(false);
    c.draw_text(
        "Show all",
        all.x,
        all.y,
        all.w - 12.0 * s,
        all.h,
        font,
        10.0 * s,
        all_hov,
        if all_hov { palette.text_primary } else { palette.text_muted },
        TextAlign::Right,
    );
    draw_icon(
        c,
        IconId::ChevronRight,
        all.x + all.w - 5.0 * s,
        all.y + all.h * 0.5,
        9.0 * s,
        if all_hov { palette.text_primary } else { palette.text_muted },
        1.3,
    );
    regions.push(HitRegion {
        rect: all,
        action: HitAction::LaunchPath("shell:recent".to_string()),
    });
    cur_y += 18.0 * s;

    if items.is_empty() {
        c.draw_text(
            "Files you open will show up here",
            inset_x,
            cur_y,
            inner_w,
            (body_bottom - cur_y).clamp(20.0 * s, 60.0 * s),
            font,
            11.0 * s,
            false,
            palette.text_muted,
            TextAlign::Center,
        );
        return;
    }

    let row_h = 31.0 * s;
    let max_rows = ((body_bottom - cur_y) / row_h).floor().max(0.0) as usize;
    let now = std::time::SystemTime::now();
    for (i, item) in items.iter().take(max_rows).enumerate() {
        let rect = RectF::new(inset_x, cur_y + i as f32 * row_h, inner_w, row_h);
        let hovered = hover_pos.map(|(x, y)| rect.contains(x, y)).unwrap_or(false);
        if hovered {
            c.fill_rounded_rect(rect.x, rect.y + 1.0, rect.w, rect.h - 2.0, 8.0 * s, 8.0 * s, palette.card_hover);
        }
        let icon_sz = 18.0 * s;
        let ix = rect.x + 8.0 * s;
        let iy = rect.y + (rect.h - icon_sz) * 0.5;
        match icons.get(i).and_then(|o| o.as_ref()) {
            Some((iw, ih, rgba)) => c.draw_rgba_bitmap(rgba, *iw, *ih, ix, iy, icon_sz, icon_sz, 0.0),
            None => draw_icon(
                c,
                IconId::Note,
                ix + icon_sz * 0.5,
                iy + icon_sz * 0.5,
                icon_sz * 0.8,
                palette.text_secondary,
                1.4,
            ),
        }
        let age = relative_age(item.modified, now);
        let age_w = 66.0 * s;
        c.draw_text(
            &item.name,
            ix + icon_sz + 9.0 * s,
            rect.y,
            rect.w - icon_sz - age_w - 26.0 * s,
            rect.h,
            font,
            11.5 * s,
            hovered,
            palette.text_primary,
            TextAlign::Left,
        );
        c.draw_text(
            &age,
            rect.x + rect.w - age_w - 8.0 * s,
            rect.y,
            age_w,
            rect.h,
            font,
            10.0 * s,
            false,
            palette.text_muted,
            TextAlign::Right,
        );
        regions.push(HitRegion {
            rect,
            action: HitAction::OpenRecent(item.path.clone()),
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_search_results(
    c: &Canvas<'_>,
    inset_x: f32,
    body_top: f32,
    inner_w: f32,
    body_bottom: f32,
    s: f32,
    palette: &SurfacePalette,
    font: &str,
    results_snapshot: &[SearchEntry],
    result_icons: &[Rgba32],
    selected_idx: usize,
    scroll_offset: usize,
    hover_pos: Option<(f32, f32)>,
    regions: &mut Vec<HitRegion>,
) -> usize {
    let count_label = if results_snapshot.is_empty() {
        "NO MATCHES".to_string()
    } else {
        format!("RESULTS · {}", results_snapshot.len())
    };
    c.draw_text(
        &count_label,
        inset_x + 2.0 * s,
        body_top,
        inner_w,
        14.0 * s,
        font,
        10.0 * s,
        true,
        palette.text_muted,
        TextAlign::Left,
    );

    let list_y = body_top + 20.0 * s;
    let list_h = (body_bottom - list_y).max(40.0);
    let row_h = 38.0 * s;
    let row_gap = 3.0 * s;
    let stride = row_h + row_gap;
    let vis_rows = ((list_h + row_gap) / stride).floor().max(1.0) as usize;

    if results_snapshot.is_empty() {
        let mid_y = list_y + list_h * 0.36;
        draw_icon(
            c,
            IconId::Search,
            inset_x + inner_w * 0.5,
            mid_y,
            24.0 * s,
            palette.text_muted,
            1.5,
        );
        c.draw_text(
            "No matching apps or commands",
            inset_x,
            mid_y + 20.0 * s,
            inner_w,
            20.0 * s,
            font,
            13.0 * s,
            false,
            palette.text_secondary,
            TextAlign::Center,
        );
        c.draw_text(
            "Press Esc to clear search",
            inset_x,
            mid_y + 42.0 * s,
            inner_w,
            16.0 * s,
            font,
            11.0 * s,
            false,
            palette.text_muted,
            TextAlign::Center,
        );
    } else {
        let needs_scroll = results_snapshot.len() > vis_rows;
        let row_w = if needs_scroll {
            inner_w - 8.0 * s
        } else {
            inner_w
        };

        c.push_clip(inset_x - 2.0, list_y, inner_w + 4.0, list_h);
        for (local_i, entry) in results_snapshot
            .iter()
            .enumerate()
            .skip(scroll_offset)
            .take(vis_rows)
        {
            let slot = local_i - scroll_offset;
            let ry = list_y + slot as f32 * stride;
            let rect = RectF::new(inset_x, ry, row_w, row_h);
            let is_selected = local_i == selected_idx;
            let hovered = hover_pos
                .map(|(x, y)| rect.contains(x, y))
                .unwrap_or(false);

            let r = 9.0 * s;
            if is_selected {
                let sel_fill = palette.card_hover;
                c.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, r, r, sel_fill);
                c.stroke_rounded_rect(
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    r,
                    r,
                    1.0,
                    palette.border.with_alpha((palette.border.a + 0.12).min(0.45)),
                );
                // Crisp left selection indicator bar
                c.draw_rounded_bar(
                    rect.x + 4.0 * s,
                    rect.y + 8.0 * s,
                    3.0 * s.max(2.0),
                    rect.h - 16.0 * s,
                    palette.accent,
                );
            } else if hovered {
                c.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, r, r, palette.card);
            }

            let badge_sz = 24.0 * s;
            let badge_x = rect.x + 12.0 * s;
            let badge_y = rect.y + (rect.h - badge_sz) * 0.5;
            let badge_r = 6.5 * s;
            let badge_bg = if is_selected {
                palette.text_primary.with_alpha(0.14)
            } else {
                palette.text_primary.with_alpha(0.08)
            };
            let real_icon = result_icons.get(local_i).and_then(|i| i.as_ref());
            if real_icon.is_none() {
                c.fill_rounded_rect(
                    badge_x, badge_y, badge_sz, badge_sz, badge_r, badge_r, badge_bg,
                );
            }

            let icon_col = if is_selected || hovered {
                palette.text_primary
            } else {
                palette.text_secondary
            };
            if let Some((iw, ih, rgba)) = real_icon {
                c.draw_rgba_bitmap(rgba, *iw, *ih, badge_x, badge_y, badge_sz, badge_sz, 0.0);
            } else if let Some(icon_id) = entry.icon {
                draw_icon(
                    c,
                    icon_id,
                    badge_x + badge_sz * 0.5,
                    badge_y + badge_sz * 0.5,
                    badge_sz * 0.56,
                    icon_col,
                    1.4,
                );
            } else {
                let mono = monogram_for(&entry.title);
                c.draw_text(
                    &mono,
                    badge_x,
                    badge_y,
                    badge_sz,
                    badge_sz,
                    font,
                    10.0 * s,
                    true,
                    icon_col,
                    TextAlign::Center,
                );
            }

            let title_x = badge_x + badge_sz + 10.0 * s;
            let tag_w = 54.0 * s;
            let title_w = (rect.x + rect.w - title_x - tag_w - 8.0 * s).max(40.0);
            c.draw_text(
                &entry.title,
                title_x,
                rect.y,
                title_w,
                rect.h,
                font,
                12.5 * s,
                is_selected,
                palette.text_primary,
                TextAlign::Left,
            );

            c.draw_text(
                entry.category.label(),
                rect.x + rect.w - tag_w - 8.0 * s,
                rect.y,
                tag_w,
                rect.h,
                font,
                10.0 * s,
                false,
                if is_selected {
                    palette.text_secondary
                } else {
                    palette.text_muted
                },
                TextAlign::Right,
            );

            regions.push(HitRegion {
                rect,
                action: HitAction::SelectSearchRow(local_i),
            });
        }
        c.pop_clip();

        if needs_scroll {
            let total = results_snapshot.len() as f32;
            let track_x = inset_x + inner_w - 3.0 * s;
            let thumb_h = ((vis_rows as f32 / total) * list_h).max(20.0 * s);
            let max_off = (results_snapshot.len() - vis_rows).max(1) as f32;
            let thumb_y = list_y + (scroll_offset as f32 / max_off) * (list_h - thumb_h);
            c.draw_rounded_bar(
                track_x,
                thumb_y,
                3.0 * s.max(2.0),
                thumb_h,
                palette.text_muted.with_alpha(0.55),
            );
        }
    }

    vis_rows
}

#[allow(clippy::too_many_arguments)]
fn draw_footer_bar(
    c: &Canvas<'_>,
    inset_x: f32,
    footer_y: f32,
    inner_w: f32,
    footer_h: f32,
    s: f32,
    palette: &SurfacePalette,
    font: &str,
    power_armed: Option<QuickActionId>,
    hover_pos: Option<(f32, f32)>,
    regions: &mut Vec<HitRegion>,
) {
    let footer_div_y = footer_y - 4.0 * s;
    c.draw_line(
        inset_x,
        footer_div_y,
        inset_x + inner_w,
        footer_div_y,
        1.0,
        palette.border.with_alpha((palette.border.a * 0.6).max(0.06)),
    );

    // Right: icon-only power row. Restart / Shut down arm on the first click.
    let power: [(QuickActionId, IconId, &str); 4] = [
        (QuickActionId::LockPc, IconId::Lock, "Lock"),
        (QuickActionId::Sleep, IconId::Moon, "Sleep"),
        (QuickActionId::Restart, IconId::Restart, "Restart"),
        (QuickActionId::ShutDown, IconId::Power, "Shut down"),
    ];
    let btn = footer_h;
    let gap = 6.0 * s;
    let row_w = btn * power.len() as f32 + gap * (power.len() as f32 - 1.0);
    let mut bx = inset_x + inner_w - row_w;
    let mut armed_label: Option<&str> = None;
    for (id, icon, label) in power {
        let rect = RectF::new(bx, footer_y, btn, btn);
        let hov = hover_pos.map(|(x, y)| rect.contains(x, y)).unwrap_or(false);
        let armed = power_armed == Some(id);
        if armed {
            armed_label = Some(label);
        }
        let fill = if armed {
            palette.danger.with_alpha(0.85)
        } else if hov {
            palette.card_hover
        } else {
            palette.card
        };
        c.fill_rounded_rect(rect.x, rect.y, rect.w, rect.h, 9.0 * s, 9.0 * s, fill);
        draw_icon(
            c,
            icon,
            rect.x + rect.w * 0.5,
            rect.y + rect.h * 0.5,
            14.0 * s,
            if armed {
                Rgba::WHITE
            } else if hov {
                palette.text_primary
            } else {
                palette.text_secondary
            },
            1.5,
        );
        regions.push(HitRegion {
            rect,
            action: HitAction::QuickAction(id),
        });
        bx += btn + gap;
    }

    // Left: Windows' own Start / All apps, or the confirmation prompt while armed.
    let left_w = (inner_w - row_w - 10.0 * s).max(60.0 * s);
    let win_btn = RectF::new(inset_x, footer_y, left_w, footer_h);
    if let Some(label) = armed_label {
        c.draw_text(
            &format!("Click {label} again to confirm"),
            win_btn.x + 4.0 * s,
            win_btn.y,
            win_btn.w - 8.0 * s,
            win_btn.h,
            font,
            11.0 * s,
            true,
            palette.danger.lerp(Rgba::WHITE, 0.25),
            TextAlign::Left,
        );
        return;
    }
    let win_hov = hover_pos.map(|(x, y)| win_btn.contains(x, y)).unwrap_or(false);
    c.fill_rounded_rect(
        win_btn.x,
        win_btn.y,
        win_btn.w,
        win_btn.h,
        9.0 * s,
        9.0 * s,
        if win_hov { palette.card_hover } else { palette.card },
    );
    let fg = if win_hov { palette.text_primary } else { palette.text_secondary };
    draw_icon(c, IconId::StartGrid, win_btn.x + 15.0 * s, win_btn.y + win_btn.h * 0.5, 12.5 * s, fg, 1.4);
    c.draw_text(
        "All apps",
        win_btn.x + 28.0 * s,
        win_btn.y,
        win_btn.w - 34.0 * s,
        win_btn.h,
        font,
        11.5 * s,
        false,
        fg,
        TextAlign::Left,
    );
    regions.push(HitRegion {
        rect: win_btn,
        action: HitAction::OpenWindowsStart,
    });
}
