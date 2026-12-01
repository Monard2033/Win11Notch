use crate::config::PinnedApp;
use crate::theme::{resolve_font_family, Rgba, SurfacePalette};
use crate::ui::icons::{draw_icon, IconId};
use crate::win32::d2d::{Canvas, TextAlign};
use crate::win32::dpi;

use super::indexer::{icon_for_app_name, monogram_for, resolution_scale};
use super::{
    quick_action_spec, HitAction, HitRegion, QuickActionId, RectF, RenderConfigSig, SearchEntry,
    StartMenuInner, FEATURED_QUICK_ACTIONS,
};

#[derive(Debug, Clone)]
struct HomeTile {
    name: String,
    icon: Option<IconId>,
    action: HitAction,
}

fn build_home_tiles(pinned: &[PinnedApp]) -> Vec<HomeTile> {
    let mut tiles: Vec<HomeTile> = pinned
        .iter()
        .take(8)
        .map(|app| HomeTile {
            name: app.name.clone(),
            icon: icon_for_app_name(&app.name, &app.exe_path),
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
            action: HitAction::QuickAction(QuickActionId::TaskManager),
        });
    }
    tiles
}

impl StartMenuInner {
    pub(super) fn redraw(&mut self) -> bool {
        let (cfg, keep_awake) = match self.state.lock() {
            Ok(s) => (s.config.clone(), s.keep_awake_active),
            Err(_) => return false,
        };

        self.last_sig = Some(RenderConfigSig {
            surface: cfg.surface,
            font: cfg.font_family,
            higher_contrast: cfg.higher_contrast_text,
            keep_awake,
            pinned_len: cfg.taskbar_pinned_apps.len(),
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
                    &cfg.taskbar_pinned_apps,
                    hover_pos,
                    &mut regions,
                );
                draw_quick_actions(
                    c,
                    inset_x,
                    next_y,
                    inner_w,
                    body_bottom,
                    s,
                    &palette,
                    font,
                    keep_awake,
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
            "Search apps & commands...",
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
    pinned_apps: &[PinnedApp],
    hover_pos: Option<(f32, f32)>,
    regions: &mut Vec<HitRegion>,
) -> f32 {
    let mut cur_y = body_top;

    c.draw_text(
        "PINNED & QUICK APPS",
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

    let tiles = build_home_tiles(pinned_apps);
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
        c.fill_rounded_rect(
            badge_x, badge_y, badge_sz, badge_sz, badge_r, badge_r, badge_bg,
        );

        let icon_col = if hovered {
            palette.text_primary
        } else {
            palette.text_secondary
        };
        if let Some(icon_id) = tile.icon {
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

#[allow(clippy::too_many_arguments)]
fn draw_quick_actions(
    c: &Canvas<'_>,
    inset_x: f32,
    start_y: f32,
    inner_w: f32,
    body_bottom: f32,
    s: f32,
    palette: &SurfacePalette,
    font: &str,
    keep_awake: bool,
    hover_pos: Option<(f32, f32)>,
    regions: &mut Vec<HitRegion>,
) {
    let mut cur_y = start_y;

    c.draw_text(
        "QUICK ACTIONS",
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

    let avail_qa_h = (body_bottom - cur_y).max(120.0 * s);
    let qa_count = FEATURED_QUICK_ACTIONS.len();
    let qa_row_h = (avail_qa_h / qa_count as f32).clamp(24.0 * s, 32.0 * s);
    let divider_col = palette.border.with_alpha((palette.border.a * 0.55).max(0.05));

    for (idx, &qa_id) in FEATURED_QUICK_ACTIONS.iter().enumerate() {
        let Some(spec) = quick_action_spec(qa_id) else {
            continue;
        };
        let ry = cur_y + idx as f32 * qa_row_h;
        let rect = RectF::new(inset_x, ry, inner_w, qa_row_h);
        let hovered = hover_pos
            .map(|(x, y)| rect.contains(x, y))
            .unwrap_or(false);
        let next_hovered = if idx + 1 < qa_count {
            let next_rect = RectF::new(inset_x, ry + qa_row_h, inner_w, qa_row_h);
            hover_pos
                .map(|(x, y)| next_rect.contains(x, y))
                .unwrap_or(false)
        } else {
            false
        };

        if hovered {
            c.fill_rounded_rect(
                rect.x,
                rect.y + 1.0,
                rect.w,
                rect.h - 2.0,
                8.0 * s,
                8.0 * s,
                palette.card_hover,
            );
        }

        let row_cy = rect.y + rect.h * 0.5;
        let is_awake_on = qa_id == QuickActionId::KeepAwake && keep_awake;
        let icon_col = if is_awake_on {
            palette.accent
        } else if hovered {
            palette.text_primary
        } else {
            palette.text_secondary
        };
        draw_icon(
            c,
            spec.icon,
            rect.x + 15.0 * s,
            row_cy,
            14.0 * s,
            icon_col,
            1.4,
        );

        let label = if qa_id == QuickActionId::ToggleDarkMode {
            "Dark Mode"
        } else {
            spec.title
        };
        c.draw_text(
            label,
            rect.x + 34.0 * s,
            rect.y,
            rect.w - 110.0 * s,
            rect.h,
            font,
            12.5 * s,
            hovered,
            palette.text_primary,
            TextAlign::Left,
        );

        if qa_id == QuickActionId::KeepAwake {
            let pill_w = 34.0 * s;
            let pill_h = 18.0 * s;
            let pill_x = rect.x + rect.w - pill_w - 8.0 * s;
            let pill_y = row_cy - pill_h * 0.5;
            let (pill_bg, pill_fg, txt) = if keep_awake {
                (palette.pill_bg, palette.pill_fg, "ON")
            } else {
                (palette.card, palette.text_muted, "OFF")
            };
            c.fill_rounded_rect(
                pill_x,
                pill_y,
                pill_w,
                pill_h,
                pill_h * 0.5,
                pill_h * 0.5,
                pill_bg,
            );
            c.draw_text(
                txt,
                pill_x,
                pill_y,
                pill_w,
                pill_h,
                font,
                9.5 * s,
                true,
                pill_fg,
                TextAlign::Center,
            );
        } else {
            c.draw_text(
                spec.short_hint,
                rect.x + rect.w - 74.0 * s,
                rect.y,
                50.0 * s,
                rect.h,
                font,
                10.5 * s,
                false,
                palette.text_muted,
                TextAlign::Right,
            );
            draw_icon(
                c,
                IconId::ChevronRight,
                rect.x + rect.w - 13.0 * s,
                row_cy,
                10.0 * s,
                if hovered {
                    palette.text_secondary
                } else {
                    palette.text_muted
                },
                1.3,
            );
        }

        if idx + 1 < qa_count && !hovered && !next_hovered {
            let div_y = ry + qa_row_h;
            c.draw_line(
                rect.x + 34.0 * s,
                div_y,
                rect.x + rect.w - 8.0 * s,
                div_y,
                1.0,
                divider_col,
            );
        }

        regions.push(HitRegion {
            rect,
            action: HitAction::QuickAction(qa_id),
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
            c.fill_rounded_rect(
                badge_x, badge_y, badge_sz, badge_sz, badge_r, badge_r, badge_bg,
            );

            let icon_col = if is_selected || hovered {
                palette.text_primary
            } else {
                palette.text_secondary
            };
            if let Some(icon_id) = entry.icon {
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

    // Left: Open Windows Start fallback button
    let win_btn_w = (154.0 * s).min(inner_w * 0.54);
    let win_btn = RectF::new(inset_x, footer_y, win_btn_w, footer_h);
    let win_hov = hover_pos
        .map(|(x, y)| win_btn.contains(x, y))
        .unwrap_or(false);
    c.fill_rounded_rect(
        win_btn.x,
        win_btn.y,
        win_btn.w,
        win_btn.h,
        9.0 * s,
        9.0 * s,
        if win_hov {
            palette.card_hover
        } else {
            palette.card
        },
    );
    draw_icon(
        c,
        IconId::StartGrid,
        win_btn.x + 15.0 * s,
        win_btn.y + win_btn.h * 0.5,
        12.5 * s,
        if win_hov {
            palette.text_primary
        } else {
            palette.text_secondary
        },
        1.4,
    );
    c.draw_text(
        "Windows Start",
        win_btn.x + 28.0 * s,
        win_btn.y,
        win_btn.w - 34.0 * s,
        win_btn.h,
        font,
        11.5 * s,
        false,
        if win_hov {
            palette.text_primary
        } else {
            palette.text_secondary
        },
        TextAlign::Left,
    );
    regions.push(HitRegion {
        rect: win_btn,
        action: HitAction::OpenWindowsStart,
    });

    // Right: Lock + Settings buttons
    let settings_btn_w = 84.0 * s;
    let lock_btn_w = 68.0 * s;
    let btn_gap = 6.0 * s;

    let settings_btn = RectF::new(
        inset_x + inner_w - settings_btn_w,
        footer_y,
        settings_btn_w,
        footer_h,
    );
    let settings_hov = hover_pos
        .map(|(x, y)| settings_btn.contains(x, y))
        .unwrap_or(false);
    c.fill_rounded_rect(
        settings_btn.x,
        settings_btn.y,
        settings_btn.w,
        settings_btn.h,
        9.0 * s,
        9.0 * s,
        if settings_hov {
            palette.card_hover
        } else {
            palette.card
        },
    );
    draw_icon(
        c,
        IconId::Gear,
        settings_btn.x + 15.0 * s,
        settings_btn.y + settings_btn.h * 0.5,
        12.5 * s,
        if settings_hov {
            palette.text_primary
        } else {
            palette.text_secondary
        },
        1.4,
    );
    c.draw_text(
        "Settings",
        settings_btn.x + 26.0 * s,
        settings_btn.y,
        settings_btn.w - 30.0 * s,
        settings_btn.h,
        font,
        11.0 * s,
        false,
        if settings_hov {
            palette.text_primary
        } else {
            palette.text_secondary
        },
        TextAlign::Left,
    );
    regions.push(HitRegion {
        rect: settings_btn,
        action: HitAction::QuickAction(QuickActionId::OpenSettings),
    });

    let lock_btn = RectF::new(
        settings_btn.x - btn_gap - lock_btn_w,
        footer_y,
        lock_btn_w,
        footer_h,
    );
    let lock_hov = hover_pos
        .map(|(x, y)| lock_btn.contains(x, y))
        .unwrap_or(false);
    c.fill_rounded_rect(
        lock_btn.x,
        lock_btn.y,
        lock_btn.w,
        lock_btn.h,
        9.0 * s,
        9.0 * s,
        if lock_hov {
            palette.card_hover
        } else {
            palette.card
        },
    );
    draw_icon(
        c,
        IconId::Lock,
        lock_btn.x + 15.0 * s,
        lock_btn.y + lock_btn.h * 0.5,
        12.5 * s,
        if lock_hov {
            palette.text_primary
        } else {
            palette.text_secondary
        },
        1.4,
    );
    c.draw_text(
        "Lock",
        lock_btn.x + 26.0 * s,
        lock_btn.y,
        lock_btn.w - 30.0 * s,
        lock_btn.h,
        font,
        11.0 * s,
        false,
        if lock_hov {
            palette.text_primary
        } else {
            palette.text_secondary
        },
        TextAlign::Left,
    );
    regions.push(HitRegion {
        rect: lock_btn,
        action: HitAction::QuickAction(QuickActionId::LockPc),
    });
}
