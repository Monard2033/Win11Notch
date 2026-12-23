use chrono::Local;

use crate::config::{
    AppConfig, IslandShape, MusicBackgroundStyle, PetKind, RestingMode, SurfaceStyle,
    TaskbarPosition,
};
use crate::state::{ActiveNotice, IslandTab, PetAction, PetState, SharedState};
use crate::theme::{lerp_f32, resolve_font_family, Rgba, SurfacePalette};
use crate::ui::icons::{self, IconId};
use crate::win32::d2d::{
    extract_album_palette, extract_dominant_color, Canvas, NotchEdge, TextAlign,
};

use super::tabs_primary::{
    draw_album_art, draw_visualizer, render_tab_clipboard, render_tab_controls, render_tab_files,
    render_tab_music, render_tab_notifications, render_tab_timer,
};
use super::tabs_secondary::{
    render_tab_agents, render_tab_downloads, render_tab_mixer, render_tab_scratchpad,
    render_tab_system, render_tab_tools,
};
use super::{
    is_hovered, metric_load_color, notice_kind_color, notice_kind_icon, push_hit, ClipboardFilter,
    HitAction, HitRegion, LocalUiView, RenderSnapshot, SysSubTab,
};

/// Shared live Island preview renderer for `settings_window.rs` (renders the exact same
/// Notch/Island geometry, surface palette, resting mode, pet, visualizer, or expanded card).
#[allow(clippy::too_many_arguments)]
pub fn draw_island_preview(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    config: &AppConfig,
    state: &SharedState,
    open: bool,
) {
    if w <= 8.0 || h <= 8.0 {
        return;
    }

    let scale = if open {
        (w / 486.0).min(h / 228.0).clamp(0.45, 2.0)
    } else {
        (h / 34.0).min(w / 210.0).clamp(0.60, 2.0)
    };

    let dominant_glow = if state.media.has_session {
        state
            .media
            .thumbnail_rgba
            .as_ref()
            .filter(|(_, _, rgba)| !rgba.is_empty())
            .map(|(_, _, rgba)| extract_dominant_color(rgba))
    } else {
        None
    };

    let album_palette = if config.music_background == MusicBackgroundStyle::AlbumColours
        && state.media.has_session
    {
        state
            .media
            .thumbnail_rgba
            .as_ref()
            .filter(|(_, _, rgba)| !rgba.is_empty())
            .map(|(w, h, rgba)| extract_album_palette(*w, *h, rgba))
    } else {
        None
    };

    let active_tab_idx = IslandTab::ALL
        .iter()
        .position(|&t| t == state.active_tab)
        .unwrap_or(0) as f32;

    let preview_max_scroll = std::cell::Cell::new(0.0);
    let view = LocalUiView {
        sys_sub_tab: SysSubTab::Overview,
        show_qr: false,
        qr_matrix: None,
        notif_scroll_y: 0.0,
        notif_max_scroll_y: &preview_max_scroll,
        notif_app_filter: None,
        files_offset: 0,
        clip_scroll_y: 0.0,
        clip_max_scroll_y: &preview_max_scroll,
        clip_filter: ClipboardFilter::All,
        clip_search_focused: false,
        notes_view_snippets: false,
        snippets: &[],
        snippets_offset: 0,
        sys_offset: 0,
        agents_offset: 0,
        mixer_offset: 0,
        downloads_offset: 0,
        vpn_offset: 0,
        pulse_phase: 0.9,
        dominant_glow,
        album_palette,
        show_lyrics: false,
        lyric_scroll_pos: 0.0,
        tab_t: 1.0,
        tab_pill_x: active_tab_idx,
        openness: if open { 1.0 } else { 0.0 },
        stealth_mode: false,
        notif_banner_hovered: false,
    };

    let snap = RenderSnapshot::from_shared(state, 0);

    render_island_surface(
        canvas,
        x,
        y,
        w,
        h,
        scale,
        if open { 1.0 } else { 0.0 },
        config,
        &snap,
        &view,
        None,
        None,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_stealth_trigger(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    _cfg: &AppConfig,
    hits: &mut Vec<HitRegion>,
) {
    // Pure 0.0 alpha outside the capsule; render NotchPixel's sleek 88x5px minimal stealth bar
    let bar_w = (88.0 * scale).min(w);
    let bar_h = (5.0 * scale).min(h);
    let bx = x + (w - bar_w) * 0.5;
    let by = y + (4.0 * scale);
    let r = bar_h * 0.5;
    canvas.fill_rounded_rect(
        bx,
        by,
        bar_w,
        bar_h,
        r,
        r,
        Rgba::from_hex_alpha(0x060608, 0.92),
    );
    canvas.stroke_rounded_rect(
        bx,
        by,
        bar_w,
        bar_h,
        r,
        r,
        (1.0 * scale).max(0.75),
        Rgba::WHITE.with_alpha(0.24),
    );
    hits.push(HitRegion {
        x,
        y,
        w,
        h,
        action: HitAction::ExpandIsland,
    });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_island_surface(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    openness: f32,
    cfg: &AppConfig,
    state: &RenderSnapshot,
    view: &LocalUiView<'_>,
    hover_pos: Option<(f32, f32)>,
    mut hits: Option<&mut Vec<HitRegion>>,
) {
    let palette = SurfacePalette::for_config(&cfg);
    let font = resolve_font_family(cfg.font_family);
    let corner_t = (cfg.corner_percent as f32 / 100.0).clamp(0.0, 1.0);
    let o = openness.max(0.0);

    let expanded_r = lerp_f32(6.0 * scale, 15.0 * scale, corner_t);
    let slim_max_r = match cfg.shape {
        IslandShape::Notch => (h * 0.5).min(15.0 * scale),
        IslandShape::Island => h * 0.5,
    };
    let slim_r = lerp_f32(6.0 * scale, slim_max_r, corner_t);
    let height_expand_t = ((h - 44.0 * scale) / (20.0 * scale)).clamp(0.0, 1.0);
    let shape_t = o.max(height_expand_t).clamp(0.0, 1.0);
    let corner_r = lerp_f32(slim_r, expanded_r, shape_t);
    let shoulder_r = lerp_f32(6.0 * scale, 13.0 * scale, shape_t);
    let hairline = (0.75 * scale).max(0.5);
    let notice_pulse = if !view.stealth_mode {
        state.active_notice.as_ref().map(|notice| {
            let col = notice
                .accent_color
                .unwrap_or_else(|| notice_kind_color(notice.kind, &palette));
            let rem = notice
                .expires_at
                .saturating_duration_since(std::time::Instant::now())
                .as_secs_f32();
            let phase = (rem * 4.2).sin() * 0.5 + 0.5;
            (col, phase)
        })
    } else {
        None
    };
    let (border_w, border_col) = if let Some((col, phase)) = notice_pulse {
        if view.notif_banner_hovered {
            (2.2 * scale, col.with_alpha(0.76 + 0.24 * phase))
        } else {
            (2.0 * scale, col.with_alpha(0.40 + 0.60 * phase))
        }
    } else {
        (hairline, palette.ink(0.09))
    };

    // 1. Notice aura, drop shadow, and shell background fill
    match cfg.shape {
        IslandShape::Notch => {
            if let Some((col, phase)) = notice_pulse {
                for (spread, alpha) in [(10.0, 0.05), (6.0, 0.11), (3.0, 0.20)] {
                    let sp = spread * scale;
                    canvas.fill_notch_path(
                        x - sp,
                        y,
                        w + sp * 2.0,
                        h + sp,
                        shoulder_r,
                        corner_r + sp,
                        NotchEdge::Top,
                        col.with_alpha(alpha * phase),
                        None,
                    );
                }
            }
            canvas.fill_notch_path(
                x - 2.0 * scale,
                y,
                w + 4.0 * scale,
                h + 3.0 * scale,
                shoulder_r,
                corner_r + 2.0 * scale,
                NotchEdge::Top,
                Rgba::new(0.0, 0.0, 0.0, 0.22),
                None,
            );
            canvas.fill_notch_path(
                x,
                y,
                w,
                h,
                shoulder_r,
                corner_r,
                NotchEdge::Top,
                palette.bg,
                None,
            );
        }
        IslandShape::Island => {
            if let Some((col, phase)) = notice_pulse {
                for (spread, alpha) in [(10.0, 0.05), (6.0, 0.11), (3.0, 0.20)] {
                    let sp = spread * scale;
                    canvas.fill_rounded_rect(
                        x - sp,
                        y - sp * 0.4,
                        w + sp * 2.0,
                        h + sp * 1.4,
                        corner_r + sp,
                        corner_r + sp,
                        col.with_alpha(alpha * phase),
                    );
                }
            }
            canvas.fill_rounded_rect(
                x - 2.0 * scale,
                y + 2.0 * scale,
                w + 4.0 * scale,
                h + 3.0 * scale,
                corner_r + 2.0 * scale,
                corner_r + 2.0 * scale,
                Rgba::new(0.0, 0.0, 0.0, 0.22),
            );
            canvas.fill_rounded_rect(x, y, w, h, corner_r, corner_r, palette.bg);
        }
    }

    // 2. Push true geometric shell clip when expanded, radial glow, or closed album aurora is active
    let closed_media_aurora = openness < 0.08
        && !view.stealth_mode
        && cfg.music_background == MusicBackgroundStyle::AlbumColours
        && view.album_palette.is_some()
        && state.media.has_session
        && state.media.is_playing
        && state.active_notice.is_none()
        && !state.timer.running;
    let need_geom_clip = openness >= 0.08 || view.dominant_glow.is_some() || closed_media_aurora;
    let layer_clipped = if need_geom_clip {
        match cfg.shape {
            IslandShape::Notch => {
                canvas.push_notch_clip(x, y, w, h, shoulder_r, corner_r, NotchEdge::Top)
            }
            IslandShape::Island => canvas.push_rounded_rect_clip(x, y, w, h, corner_r, corner_r),
        }
    } else {
        false
    };

    // 3. Draw multi-color album streaks (Music card / closed media pill) or subtle radial glow.
    // On light surfaces the cover colours are washed toward white (dark covers
    // would otherwise turn the card grey) and the scrim is white, not black.
    let light = palette.is_light;
    let tint = |c: Rgba| if light { c.lerp(Rgba::WHITE, 0.45) } else { c };
    if openness >= 0.20
        && state.active_tab == IslandTab::Music
        && cfg.music_background == MusicBackgroundStyle::AlbumColours
    {
        if let Some([c0, c1, c2, c3]) = view.album_palette {
            let fade = o.clamp(0.0, 1.0);
            canvas.fill_radial_glow(
                x + w * 0.20,
                y + h * 0.28,
                w * 0.42,
                h * 0.52,
                tint(c0).with_alpha(0.36 * fade),
                Rgba::TRANSPARENT,
            );
            canvas.fill_radial_glow(
                x + w * 0.80,
                y + h * 0.26,
                w * 0.38,
                h * 0.48,
                tint(c1).with_alpha(0.30 * fade),
                Rgba::TRANSPARENT,
            );
            canvas.fill_radial_glow(
                x + w * 0.36,
                y + h * 0.82,
                w * 0.46,
                h * 0.48,
                tint(c2).with_alpha(0.34 * fade),
                Rgba::TRANSPARENT,
            );
            canvas.fill_radial_glow(
                x + w * 0.74,
                y + h * 0.78,
                w * 0.40,
                h * 0.46,
                tint(c3).with_alpha(0.28 * fade),
                Rgba::TRANSPARENT,
            );
            // Scrim keeps typography and buttons crisp over any cover: dark on
            // dark surfaces, white on light ones.
            let scrim = if light {
                Rgba::from_hex_alpha(0xFFFFFF, 0.34 * fade)
            } else {
                Rgba::from_hex_alpha(0x06060A, 0.26 * fade)
            };
            canvas.fill_rect(x, y, w, h, scrim);
        }
    } else if closed_media_aurora {
        if let Some([c0, _, c2, _]) = view.album_palette {
            canvas.fill_radial_glow(
                x + w * 0.28,
                y + h * 0.55,
                w * 0.34,
                h * 0.75,
                tint(c0).with_alpha(0.34),
                Rgba::TRANSPARENT,
            );
            canvas.fill_radial_glow(
                x + w * 0.74,
                y + h * 0.55,
                w * 0.34,
                h * 0.75,
                tint(c2).with_alpha(0.32),
                Rgba::TRANSPARENT,
            );
        }
    } else if openness >= 0.20 {
        if let Some(glow_col) = view.dominant_glow {
            let glow_alpha = match cfg.shape {
                IslandShape::Notch => {
                    if o > 0.2 {
                        0.26
                    } else {
                        0.20
                    }
                }
                IslandShape::Island => {
                    if o > 0.2 {
                        0.28
                    } else {
                        0.22
                    }
                }
            };
            // Keep radial ellipse strictly inscribed so edge_color=TRANSPARENT is reached before corners
            canvas.fill_radial_glow(
                x + w * 0.34,
                y + h * 0.50,
                w * 0.34,
                h * 0.45,
                tint(glow_col).with_alpha(glow_alpha),
                Rgba::TRANSPARENT,
            );
        }
    }

    // Inner safe content rect (Notch leaves room for concave shoulders)
    let side_inset = match cfg.shape {
        IslandShape::Notch => shoulder_r + 8.0 * scale,
        IslandShape::Island => 10.0 * scale,
    };
    let ix = x + side_inset;
    let iy = y + 4.0 * scale;
    let iw = (w - side_inset * 2.0).max(12.0);
    let ih = (h - 8.0 * scale).max(8.0);

    canvas.push_clip(ix - 2.0 * scale, y, iw + 4.0 * scale, h);

    if openness < 0.08 && !view.stealth_mode {
        if let Some(ref mut list) = hits {
            list.push(HitRegion {
                x,
                y,
                w,
                h,
                action: HitAction::ExpandIsland,
            });
        }
        render_collapsed_content(
            canvas,
            ix,
            iy,
            iw,
            ih,
            scale,
            cfg,
            state,
            &palette,
            font,
            view.pulse_phase,
            view.notif_banner_hovered,
            hover_pos,
            hits.as_deref_mut(),
        );
    } else if !view.stealth_mode || openness >= 0.08 {
        let open_scale = (cfg.open_size_percent as f32 / 100.0).clamp(0.80, 2.00);
        let content_scale = scale * lerp_f32(1.0, open_scale, 0.85);
        let fade = if view.stealth_mode && openness < 0.25 {
            ((openness - 0.08) / 0.17).clamp(0.0, 1.0)
        } else {
            1.0
        };
        if fade > 0.01 {
            canvas.set_alpha_mul(fade);
            render_expanded_content(
                canvas,
                ix,
                iy,
                iw,
                ih,
                content_scale,
                cfg,
                state,
                &palette,
                font,
                view,
                hover_pos,
                hits.as_deref_mut(),
            );
            canvas.set_alpha_mul(1.0);
        }
    }

    canvas.pop_clip();

    // 4. Pop geometric layer clip before drawing the outer shell border
    if layer_clipped {
        canvas.pop_layer_clip();
    }

    // 5. Outer border stroke + top specular rim cleanly framing clipped content
    match cfg.shape {
        IslandShape::Notch => {
            canvas.fill_notch_path(
                x,
                y,
                w,
                h,
                shoulder_r,
                corner_r,
                NotchEdge::Top,
                Rgba::TRANSPARENT,
                Some((border_w, border_col)),
            );
        }
        IslandShape::Island => {
            canvas.stroke_rounded_rect(x, y, w, h, corner_r, corner_r, border_w, border_col);

            // Subtle specular inner top highlight (stronger on Glass / Acrylic for rich frosted look)
            let inset = corner_r.min(w * 0.25);
            if w > inset * 2.0 + 8.0 * scale {
                let rim_alpha = match cfg.surface {
                    SurfaceStyle::Glass | SurfaceStyle::Acrylic => 0.14,
                    _ => 0.10,
                };
                canvas.draw_line(
                    x + inset,
                    y + 0.75 * scale,
                    x + w - inset,
                    y + 0.75 * scale,
                    hairline,
                    palette.ink(rim_alpha),
                );
            }
        }
    }

    // Orbiting Circular Quick Access Arc Buttons outside the card (when expanded & enabled)
    if cfg.orbit_buttons && openness > 0.35 && hits.is_some() {
        render_orbit_buttons(
            canvas, x, y, w, h, scale, openness, font, state, hover_pos, &mut hits,
        );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OrbitTooltipSide {
    Left,
    Right,
    Bottom,
}

/// Pure geometry helper for permanent orbit button label pills (`+2px` font size -> `23px` pill height).
/// Returns `(tip_x, tip_y, tip_w, tip_h)` in window-local physical pixels.
fn compute_orbit_label_rect(
    cx: f32,
    cy: f32,
    r: f32,
    text_w: f32,
    side: OrbitTooltipSide,
    scale: f32,
    win_w: f32,
    bottom_step: f32,
) -> (f32, f32, f32, f32) {
    let tip_h = 23.0 * scale;
    let margin = 4.0 * scale;
    match side {
        OrbitTooltipSide::Left => {
            let tip_w = (text_w + 14.0 * scale).max(40.0 * scale);
            let tip_x = (cx - r - 6.0 * scale - tip_w).max(margin);
            let tip_y = cy - tip_h * 0.5;
            (tip_x, tip_y, tip_w, tip_h)
        }
        OrbitTooltipSide::Right => {
            let tip_w = (text_w + 14.0 * scale).max(40.0 * scale);
            let tip_x = (cx + r + 6.0 * scale).min((win_w - tip_w - margin).max(margin));
            let tip_y = cy - tip_h * 0.5;
            (tip_x, tip_y, tip_w, tip_h)
        }
        OrbitTooltipSide::Bottom => {
            let max_w = (bottom_step - 4.0 * scale).max(40.0 * scale);
            let tip_w = (text_w + 12.0 * scale).clamp(36.0 * scale, max_w);
            let tip_x = (cx - tip_w * 0.5).clamp(margin, (win_w - tip_w - margin).max(margin));
            let tip_y = cy + r + 5.0 * scale;
            (tip_x, tip_y, tip_w, tip_h)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_orbit_buttons(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    openness: f32,
    font: &str,
    state: &RenderSnapshot,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let anim_t = ((openness - 0.35) / 0.65).clamp(0.0, 1.0);
    if anim_t <= 0.01 {
        return;
    }
    // Orbs follow the Taskbar & Notch theme: dark glass at night, white by day.
    let orb_pal = SurfacePalette::for_config(&state.config);
    let light = orb_pal.is_light;
    let btn_d = 47.0 * scale * (0.72 + 0.28 * anim_t);
    let r = btn_d * 0.5;
    let icon_sz = 23.0 * scale * (0.72 + 0.28 * anim_t);
    let stroke_w = 1.8 * scale;
    let rim_w = (1.0 * scale).max(0.75);
    let mut labels: Vec<(f32, f32, &str, OrbitTooltipSide, bool, bool)> = Vec::with_capacity(13);

    let draw_orb = |cx: f32,
                    cy: f32,
                    icon: IconId,
                    active: bool,
                    action: HitAction,
                    hits: &mut Option<&mut Vec<HitRegion>>|
     -> bool {
        let bx = cx - r;
        let by = cy - r;
        let hov = is_hovered(hover_pos, bx, by, btn_d, btn_d);
        canvas.fill_circle(
            cx,
            cy + 2.0 * scale,
            r + 1.0 * scale,
            Rgba::new(0.0, 0.0, 0.0, (if light { 0.12 } else { 0.24 }) * anim_t),
        );
        let fill = match (light, active) {
            (true, true) => orb_pal
                .accent_soft
                .lerp(Rgba::WHITE, 0.55)
                .with_alpha((if hov { 0.99 } else { 0.96 }) * anim_t),
            (true, false) => {
                Rgba::from_hex_alpha(0xFFFFFF, (if hov { 0.99 } else { 0.94 }) * anim_t)
            }
            (false, true) => {
                Rgba::from_hex_alpha(0x1C1C24, (if hov { 0.96 } else { 0.90 }) * anim_t)
            }
            (false, false) => {
                Rgba::from_hex_alpha(0x0E0E12, (if hov { 0.95 } else { 0.88 }) * anim_t)
            }
        };
        let rim = orb_pal.ink((if hov || active { 0.32 } else { 0.16 }) * anim_t);
        canvas.fill_circle(cx, cy, r, fill);
        canvas.stroke_circle(cx, cy, r, rim_w, rim);
        icons::draw_icon(
            canvas,
            icon,
            cx,
            cy,
            icon_sz,
            orb_pal.ink((if hov || active { 1.0 } else { 0.88 }) * anim_t),
            stroke_w,
        );
        push_hit(hits, bx, by, btn_d, btn_d, action);
        hov
    };

    // Left side: 3 circular buttons staggered in a gentle arc
    let left_items = [
        (
            IconId::Grid,
            state.active_tab == IslandTab::Controls,
            HitAction::SelectTab(IslandTab::Controls),
            "Controls",
        ),
        (
            IconId::Battery,
            state.active_tab == IslandTab::System,
            HitAction::SelectTab(IslandTab::System),
            "System",
        ),
        (
            IconId::Timer,
            state.active_tab == IslandTab::Timer,
            HitAction::SelectTab(IslandTab::Timer),
            "Timer",
        ),
    ];
    for (i, (icon, active, action, label)) in left_items.into_iter().enumerate() {
        let frac = (i as f32 + 0.5) / 3.0;
        let cy = y + h * (0.16 + frac * 0.68);
        let arc_offset = (if i == 1 { 42.0 } else { 35.0 }) * scale * anim_t;
        let cx = x - arc_offset;
        let hov = draw_orb(cx, cy, icon, active, action, hits);
        labels.push((cx, cy, label, OrbitTooltipSide::Left, hov, active));
    }

    // Right side: 3 circular buttons staggered in a gentle arc
    let right_items = [
        (
            IconId::VolumeHigh,
            state.active_tab == IslandTab::Mixer,
            HitAction::SelectTab(IslandTab::Mixer),
            "Mixer",
        ),
        (
            if state.audio.mic_muted {
                IconId::MicMute
            } else {
                IconId::Mic
            },
            state.audio.mic_muted,
            HitAction::ToggleMicMute,
            if state.audio.mic_muted {
                "Unmute Mic"
            } else {
                "Mute Mic"
            },
        ),
        (IconId::Gear, false, HitAction::OpenSettings, "Settings"),
    ];
    for (i, (icon, active, action, label)) in right_items.into_iter().enumerate() {
        let frac = (i as f32 + 0.5) / 3.0;
        let cy = y + h * (0.16 + frac * 0.68);
        let arc_offset = (if i == 1 { 42.0 } else { 35.0 }) * scale * anim_t;
        let cx = x + w + arc_offset;
        let hov = draw_orb(cx, cy, icon, active, action, hits);
        labels.push((cx, cy, label, OrbitTooltipSide::Right, hov, active));
    }

    // Bottom arc: 7 circular buttons evenly spaced along a subtle downward curve
    let bottom_items = [
        (
            IconId::Folder,
            state.active_tab == IslandTab::Files,
            HitAction::SelectTab(IslandTab::Files),
            "Files",
        ),
        (
            IconId::Sparkles,
            state.active_tab == IslandTab::Agents,
            HitAction::SelectTab(IslandTab::Agents),
            "AI Agents",
        ),
        (
            IconId::Music,
            state.active_tab == IslandTab::Music,
            HitAction::SelectTab(IslandTab::Music),
            "Music",
        ),
        (
            IconId::Clipboard,
            state.active_tab == IslandTab::Clipboard,
            HitAction::SelectTab(IslandTab::Clipboard),
            "Clipboard",
        ),
        (
            IconId::Monitor,
            state.active_tab == IslandTab::Downloads,
            HitAction::SelectTab(IslandTab::Downloads),
            "Downloads",
        ),
        (
            IconId::Eyedropper,
            false,
            HitAction::PickColor,
            "Color Picker",
        ),
        (
            IconId::Sliders,
            state.active_tab == IslandTab::Tools,
            HitAction::SelectTab(IslandTab::Tools),
            "Tools",
        ),
    ];
    let n = bottom_items.len() as f32;
    let span = (w + 36.0 * scale).max(260.0 * scale);
    let bottom_step = span / (n - 1.0);
    let start_x = x + (w - span) * 0.5;
    for (i, (icon, active, action, label)) in bottom_items.into_iter().enumerate() {
        let t = (i as f32) / (n - 1.0); // 0..1
        let cx = start_x + t * span;
        // Subtle downward curve: deeper at center, slightly higher at edges
        let curve = 1.0 - (2.0 * t - 1.0).powi(2);
        let cy = y + h + (30.0 + 8.0 * curve) * scale * anim_t;
        let hov = draw_orb(cx, cy, icon, active, action, hits);
        labels.push((cx, cy, label, OrbitTooltipSide::Bottom, hov, active));
    }

    // Permanent dark-glass label pills for all 13 orbit buttons (+2px font size: 12.5px)
    let font_sz = 12.5 * scale;
    let win_w = x * 2.0 + w;
    let border_w = (1.0 * scale).max(0.75);
    canvas.set_alpha_mul(anim_t);
    for (cx, cy, label, side, hov, active) in labels {
        let (tw, _) = canvas.measure_text(label, font, font_sz, false, 180.0 * scale, 28.0 * scale);
        let (tip_x, tip_y, tip_w, tip_h) =
            compute_orbit_label_rect(cx, cy, r, tw, side, scale, win_w, bottom_step);
        let tip_r = tip_h * 0.5;
        let highlighted = hov || active;
        let fill = match (light, highlighted) {
            (true, true) => Rgba::from_hex_alpha(0xFFFFFF, 0.99),
            (true, false) => Rgba::from_hex_alpha(0xFFFFFF, 0.94),
            (false, true) => Rgba::from_hex_alpha(0x1C1C24, 0.96),
            (false, false) => Rgba::from_hex_alpha(0x0E0E12, 0.90),
        };
        let border = orb_pal.ink(if highlighted { 0.34 } else { 0.16 });
        let text_col = orb_pal.ink(if highlighted { 1.0 } else { 0.92 });

        canvas.fill_rounded_rect(tip_x, tip_y, tip_w, tip_h, tip_r, tip_r, fill);
        canvas.stroke_rounded_rect(tip_x, tip_y, tip_w, tip_h, tip_r, tip_r, border_w, border);
        canvas.draw_text(
            label,
            tip_x,
            tip_y,
            tip_w,
            tip_h,
            font,
            font_sz,
            false,
            text_col,
            TextAlign::Center,
        );
    }
    canvas.set_alpha_mul(1.0);
}

// ============================================================================
// Collapsed / Resting State Rendering
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn render_collapsed_content(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    cfg: &AppConfig,
    state: &RenderSnapshot,
    palette: &SurfacePalette,
    font: &str,
    pulse_phase: f32,
    notif_banner_hovered: bool,
    hover_pos: Option<(f32, f32)>,
    hits: Option<&mut Vec<HitRegion>>,
) {
    render_collapsed_activity(
        canvas,
        x,
        y,
        w,
        h,
        scale,
        cfg,
        state,
        palette,
        font,
        pulse_phase,
        notif_banner_hovered,
        hover_pos,
        hits,
    );
    draw_privacy_dots(
        canvas,
        x,
        y,
        w,
        scale,
        &state.privacy,
        state.dnd_active,
        palette,
    );
}

/// iOS-style privacy indicators in the top-right corner of the collapsed
/// notch: green = camera in use, orange = microphone in use, muted moon = DND active.
fn draw_privacy_dots(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    scale: f32,
    privacy: &crate::state::PrivacyState,
    dnd_active: bool,
    palette: &SurfacePalette,
) {
    let mut dots: Vec<Rgba> = Vec::new();
    if !privacy.camera_apps.is_empty() {
        dots.push(Rgba::new(0.20, 0.84, 0.36, 1.0));
    }
    if !privacy.mic_apps.is_empty() {
        dots.push(Rgba::new(1.0, 0.62, 0.04, 1.0));
    }
    let r = 2.6 * scale;
    let mut cx = x + w - r;
    let cy = y + r + 0.5 * scale;
    for col in dots {
        canvas.fill_circle(cx, cy, r + 1.2 * scale, Rgba::new(0.0, 0.0, 0.0, 0.55));
        canvas.fill_circle(cx, cy, r, col);
        cx -= r * 2.0 + 3.0 * scale;
    }
    if dnd_active {
        let moon_col = if palette.is_light {
            Rgba::from_hex(0x6366F1).with_alpha(0.78)
        } else {
            Rgba::from_hex(0xA5B4FC).with_alpha(0.78)
        };
        let moon_cx = cx - 1.5 * scale;
        let moon_cy = cy + 0.5 * scale;
        canvas.fill_circle(moon_cx, moon_cy, 4.4 * scale, moon_col.with_alpha(0.16));
        icons::draw_icon(
            canvas,
            IconId::Moon,
            moon_cx,
            moon_cy,
            7.2 * scale,
            moon_col,
            1.2 * scale,
        );
    }
}

/// Human readable transfer rate.
fn format_rate(bps: u64) -> String {
    if bps >= 1024 * 1024 {
        format!("{:.1} MB/s", bps as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB/s", (bps as f64 / 1024.0).max(1.0))
    }
}

#[allow(clippy::too_many_arguments)]
fn render_collapsed_activity(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    cfg: &AppConfig,
    state: &RenderSnapshot,
    palette: &SurfacePalette,
    font: &str,
    pulse_phase: f32,
    notif_banner_hovered: bool,
    hover_pos: Option<(f32, f32)>,
    mut hits: Option<&mut Vec<HitRegion>>,
) {
    // Priority 1: Live transient notice / Volume / Brightness HUD
    if let Some(ref notice) = state.active_notice {
        let compact_single_line =
            cfg.taskbar_enabled && cfg.taskbar_position == TaskbarPosition::Top;
        render_collapsed_notice(
            canvas,
            x,
            y,
            w,
            h,
            scale,
            notice,
            compact_single_line,
            notif_banner_hovered,
            palette,
            font,
            hover_pos,
            hits,
        );
        return;
    }

    // Priority 1b: Live call (Telegram / Viber / Teams / Skype...)
    if let Some(ref call) = state.privacy.call {
        let cy = y + h * 0.5;
        let pulse = 0.65 + 0.35 * pulse_phase.sin();
        let green = palette.success;
        canvas.fill_circle(
            x + 7.0 * scale,
            cy,
            4.5 * scale,
            green.with_alpha(0.28 * pulse),
        );
        canvas.fill_circle(x + 7.0 * scale, cy, 2.8 * scale, green);
        icons::draw_icon(
            canvas,
            IconId::Phone,
            x + 21.0 * scale,
            cy,
            12.0 * scale,
            green,
            1.5 * scale,
        );
        let elapsed = call.elapsed_label(Local::now().timestamp_millis());
        let time_w = 54.0 * scale;
        let label = call.label();
        canvas.draw_text(
            &label,
            x + 31.0 * scale,
            y,
            (w - 31.0 * scale - time_w).max(10.0),
            h,
            font,
            12.0 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        canvas.draw_text(
            &elapsed,
            x + w - time_w,
            y,
            time_w - 4.0 * scale,
            h,
            font,
            12.0 * scale,
            true,
            green,
            TextAlign::Right,
        );
        if let Some(ref mut list) = hits {
            list.push(HitRegion {
                x,
                y,
                w,
                h,
                action: HitAction::FocusCall {
                    window: call.window,
                    pid: call.pid,
                    exe_path: call.exe_path.clone(),
                },
            });
        }
        return;
    }

    // Priority 2: Running Timer countdown (+ mini music indicator if playing)
    if state.timer.running {
        let pulse = 0.65 + 0.35 * pulse_phase.sin();
        let cy = y + h * 0.5;
        canvas.fill_circle(
            x + 7.0 * scale,
            cy,
            4.5 * scale,
            palette.success.with_alpha(0.28 * pulse),
        );
        canvas.fill_circle(x + 7.0 * scale, cy, 2.8 * scale, palette.success);
        icons::draw_icon(
            canvas,
            IconId::Timer,
            x + 21.0 * scale,
            cy,
            12.0 * scale,
            palette.text_secondary,
            1.5 * scale,
        );

        let time_str = state.timer.formatted_time();
        let music_active = state.media.has_session && state.media.is_playing;
        let text_w = if music_active {
            w - 70.0 * scale
        } else {
            w - 34.0 * scale
        };
        canvas.draw_text(
            &time_str,
            x + 31.0 * scale,
            y,
            text_w,
            h,
            font,
            12.0 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );

        if music_active {
            draw_visualizer(
                canvas,
                x + w - 34.0 * scale,
                y + 5.0 * scale,
                32.0 * scale,
                h - 10.0 * scale,
                scale,
                &state.media.visualizer_bars[..5],
                cfg.visualizer_style,
                palette,
            );
        }
        return;
    }

    // Priority 2b: 20-20-20 Eye-care break countdown pill
    if state.eye_care_break_remaining_sec > 0 {
        let secs = state.eye_care_break_remaining_sec;
        let pulse = 0.65 + 0.35 * pulse_phase.sin();
        let teal = Rgba::from_hex(0x2DD4BF);
        let cy = y + h * 0.5;
        canvas.fill_circle(
            x + 8.0 * scale,
            cy - 1.0 * scale,
            5.0 * scale,
            teal.with_alpha(0.30 * pulse),
        );
        canvas.fill_circle(x + 8.0 * scale, cy - 1.0 * scale, 2.8 * scale, teal);
        icons::draw_icon(
            canvas,
            IconId::Sparkles,
            x + 22.0 * scale,
            cy - 1.0 * scale,
            11.5 * scale,
            teal,
            1.4 * scale,
        );
        let label = format!("Eye break · {secs}s");
        canvas.draw_text(
            &label,
            x + 32.0 * scale,
            y - 1.5 * scale,
            (w - 36.0 * scale).max(20.0),
            h,
            font,
            11.4 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        let ratio = (secs as f32 / 20.0).clamp(0.0, 1.0);
        let track_x = x + 32.0 * scale;
        let track_w = (w - 38.0 * scale).max(20.0);
        let track_y = y + h - 3.5 * scale;
        canvas.fill_rounded_rect(
            track_x,
            track_y,
            track_w,
            2.0 * scale,
            1.0 * scale,
            1.0 * scale,
            palette.ink(0.14),
        );
        if ratio > 0.01 {
            canvas.fill_rounded_rect(
                track_x,
                track_y,
                (track_w * ratio).max(3.0 * scale),
                2.0 * scale,
                1.0 * scale,
                1.0 * scale,
                teal,
            );
        }
        if let Some(list) = hits {
            list.push(HitRegion {
                x,
                y,
                w,
                h,
                action: HitAction::ExpandToTab(IslandTab::Timer),
            });
        }
        return;
    }

    let recent_agent = if cfg.ai_agents_enabled {
        state
            .agents
            .iter()
            .find(|a| a.updated_at.elapsed().as_secs() < 30)
    } else {
        None
    };
    let urgent_agent = if cfg.ai_agents_enabled {
        state.agents.iter().find(|a| {
            a.updated_at.elapsed().as_secs() < 30
                && (a.needs_attention || a.status.eq_ignore_ascii_case("error"))
        })
    } else {
        None
    };

    // Priority 3: Urgent AI Agent alert (waiting for approval / error)
    if let Some(agent) = urgent_agent {
        let pulse = 0.6 + 0.4 * pulse_phase.sin();
        let dot_col = if agent.status.eq_ignore_ascii_case("error") {
            palette.danger
        } else {
            palette.warning
        };
        let cy = y + h * 0.5;
        canvas.fill_circle(
            x + 8.0 * scale,
            cy,
            5.5 * scale,
            dot_col.with_alpha(0.32 * pulse),
        );
        canvas.fill_circle(x + 8.0 * scale, cy, 3.0 * scale, dot_col);

        let label = format!("{} · {}", agent.source, agent.status);
        canvas.draw_text(
            &label,
            x + 18.0 * scale,
            y,
            (w - 22.0 * scale).max(10.0),
            h,
            font,
            11.5 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        return;
    }

    // Priority 3b: Live download activity (browser temp file still growing).
    if let Some(dl) = state.downloads.iter().find(|d| d.in_progress) {
        let cy = y + h * 0.5;
        let pulse = 0.55 + 0.45 * pulse_phase.sin();
        icons::draw_icon(
            canvas,
            IconId::Download,
            x + 9.0 * scale,
            cy - 1.0 * scale,
            12.5 * scale,
            palette.accent,
            1.6 * scale,
        );
        let name = dl
            .name
            .trim_end_matches(".crdownload")
            .trim_end_matches(".partial")
            .trim_end_matches(".part")
            .trim_end_matches(".download")
            .trim_end_matches(".opdownload");
        let name = if name.starts_with("Unconfirmed") || name.is_empty() {
            "Downloading"
        } else {
            name
        };
        let right = if dl.speed_bps > 0 {
            format!(
                "{} · {}",
                super::format_bytes(dl.size_bytes),
                format_rate(dl.speed_bps)
            )
        } else {
            super::format_bytes(dl.size_bytes)
        };
        let (rw, _) = canvas.measure_text(&right, font, 10.5 * scale, false, 400.0, h);
        let right_w = (rw + 4.0 * scale).min(w * 0.55);
        let text_x = x + 21.0 * scale;
        canvas.draw_text(
            name,
            text_x,
            y - 1.5 * scale,
            (w - right_w - 25.0 * scale).max(10.0),
            h,
            font,
            11.2 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        canvas.draw_text(
            &right,
            x + w - right_w,
            y - 1.5 * scale,
            right_w,
            h,
            font,
            10.5 * scale,
            false,
            palette.text_secondary,
            TextAlign::Right,
        );
        // Indeterminate progress: a sweeping highlight along a thin track.
        let track_y = y + h - 3.0 * scale;
        let track_w = w - 21.0 * scale;
        canvas.fill_rounded_rect(
            text_x,
            track_y,
            track_w,
            2.0 * scale,
            1.0 * scale,
            1.0 * scale,
            palette.text_muted.with_alpha(0.25),
        );
        let seg_w = track_w * 0.28;
        let t = (pulse_phase / std::f32::consts::TAU).rem_euclid(1.0);
        let seg_x = text_x + (track_w - seg_w) * t;
        canvas.fill_rounded_rect(
            seg_x,
            track_y,
            seg_w,
            2.0 * scale,
            1.0 * scale,
            1.0 * scale,
            palette.accent.with_alpha(0.7 + 0.3 * pulse),
        );
        if let Some(list) = hits {
            list.push(HitRegion {
                x,
                y,
                w,
                h,
                action: HitAction::ExpandToTab(IslandTab::Downloads),
            });
        }
        return;
    }

    // Priority 4: Playing Media (mini album art + optional title/artist + live 5-bar visualizer)
    // Music playback takes priority over routine background AI Agent "running" status.
    if state.media.has_session && state.media.is_playing {
        let art_sz = (h - 4.0 * scale).clamp(16.0 * scale, 26.0 * scale);
        let art_y = y + (h - art_sz) * 0.5;
        draw_album_art(
            canvas,
            x,
            art_y,
            art_sz,
            art_sz,
            5.0 * scale,
            state.media.thumbnail_rgba.as_ref(),
            palette,
            scale,
        );
        if recent_agent.is_some() {
            // Subtle AI activity beacon dot without displacing music playback UI
            let pulse = 0.6 + 0.4 * pulse_phase.sin();
            let bx = x + art_sz - 1.5 * scale;
            let by = art_y + art_sz - 1.5 * scale;
            canvas.fill_circle(bx, by, 4.2 * scale, palette.accent.with_alpha(0.30 * pulse));
            canvas.fill_circle(bx, by, 2.3 * scale, palette.accent);
        }

        let viz_w = 34.0 * scale;
        if cfg.show_song_title_closed && w > art_sz + viz_w + 40.0 * scale {
            let title_x = x + art_sz + 8.0 * scale;
            let title_w = (w - art_sz - viz_w - 14.0 * scale).max(16.0);
            let title = if state.media.title.is_empty() {
                "Now Playing"
            } else {
                &state.media.title
            };
            let display_label = if !state.media.artist.is_empty() && title_w >= 150.0 * scale {
                let combined = format!("{title} · {}", state.media.artist);
                let (cw, _) = canvas.measure_text(&combined, font, 11.2 * scale, true, 1000.0, h);
                if cw <= title_w * 1.15 {
                    combined
                } else {
                    title.to_string()
                }
            } else {
                title.to_string()
            };
            canvas.draw_text(
                &display_label,
                title_x,
                y,
                title_w,
                h,
                font,
                11.3 * scale,
                true,
                palette.text_primary,
                TextAlign::Left,
            );
        }

        draw_visualizer(
            canvas,
            x + w - viz_w,
            y + 4.0 * scale,
            viz_w,
            h - 8.0 * scale,
            scale,
            &state.media.visualizer_bars[..5],
            cfg.visualizer_style,
            palette,
        );
        return;
    }

    // Priority 5: Routine Active AI Agent session (< 30s old, shown when no media is playing)
    if let Some(agent) = recent_agent {
        let pulse = 0.6 + 0.4 * pulse_phase.sin();
        let dot_col = palette.accent;
        let cy = y + h * 0.5;
        canvas.fill_circle(
            x + 8.0 * scale,
            cy,
            5.5 * scale,
            dot_col.with_alpha(0.32 * pulse),
        );
        canvas.fill_circle(x + 8.0 * scale, cy, 3.0 * scale, dot_col);

        let label = format!("{} · {}", agent.source, agent.status);
        canvas.draw_text(
            &label,
            x + 18.0 * scale,
            y,
            (w - 22.0 * scale).max(10.0),
            h,
            font,
            11.5 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        return;
    }

    // Priority 5b: Upcoming local calendar meeting pill (lower than active notice/timer/media, higher than resting clock)
    if let Some((ref title, mins)) = state.upcoming_meeting {
        let cy = y + h * 0.5;
        let dot_col = if mins <= 5 {
            palette.warning
        } else {
            palette.accent
        };
        canvas.fill_circle(x + 8.0 * scale, cy, 4.4 * scale, dot_col.with_alpha(0.24));
        canvas.fill_circle(x + 8.0 * scale, cy, 2.6 * scale, dot_col);
        icons::draw_icon(
            canvas,
            IconId::Clock,
            x + 21.0 * scale,
            cy,
            11.2 * scale,
            dot_col,
            1.4 * scale,
        );
        let meeting_name = if title.trim().is_empty() {
            "Meeting"
        } else {
            title.trim()
        };
        let suffix = if mins <= 0 {
            "Now".to_string()
        } else {
            format!("{mins}m")
        };
        let label = format!("{meeting_name} · {suffix}");
        canvas.draw_text(
            &label,
            x + 31.0 * scale,
            y,
            (w - 35.0 * scale).max(20.0),
            h,
            font,
            11.2 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        return;
    }

    // Priority 6: Configured Resting Mode
    match cfg.resting_mode {
        RestingMode::Nothing => {
            // Minimal sleek NotchPixel resting pill with subtle hardware sensor accent
            let cy = y + h * 0.5;
            let lens_x = x + w - 12.0 * scale;
            canvas.fill_circle(lens_x, cy, 4.0 * scale, Rgba::new(0.08, 0.12, 0.22, 0.7));
            canvas.fill_circle(
                lens_x - 1.0 * scale,
                cy - 1.0 * scale,
                1.3 * scale,
                palette.accent.with_alpha(0.45),
            );
        }
        RestingMode::Pet => {
            let pet_cx = x
                + 16.0 * scale
                + (w - 32.0 * scale).max(10.0) * state.pet.x_norm.clamp(0.05, 0.95);
            let pet_cy = y + h * 0.54;
            draw_pet(canvas, pet_cx, pet_cy, scale, cfg.pet, &state.pet, palette);
            if let Some(ref mut list) = hits {
                list.push(HitRegion {
                    x: pet_cx - 18.0 * scale,
                    y,
                    w: 36.0 * scale,
                    h,
                    action: HitAction::InteractPet,
                });
            }
        }
        RestingMode::Clock => {
            let now = Local::now();
            let time_s = now.format("%H:%M").to_string();
            let date_s = now.format("%a, %b %d").to_string();
            // Grows with the docked bar: +50% at the smallest bar (35px), then
            // proportional to its height; never taller than the pill allows.
            let bar_h = if cfg.taskbar_enabled && cfg.taskbar_position == TaskbarPosition::Top {
                cfg.taskbar_horizontal_height.clamp(35, 60) as f32
            } else {
                35.0
            };
            let text_k = (1.5 * bar_h / 35.0).min(h * 0.46 / (12.5 * scale)).max(1.0);
            let time_px = 12.5 * scale * text_k;
            let dot_px = 12.0 * scale * text_k;
            let date_px = 11.0 * scale * text_k;
            let gap = 12.0 * scale * text_k;
            let time_w = canvas
                .measure_text(&time_s, font, time_px, true, 1000.0, h)
                .0;
            let date_w = canvas
                .measure_text(&date_s, font, date_px, false, 1000.0, h)
                .0;
            let total = time_w + gap + date_w;
            let start = x + ((w - total) * 0.5).max(0.0);
            canvas.draw_text(
                &time_s,
                start,
                y,
                time_w + 2.0,
                h,
                font,
                time_px,
                true,
                palette.text_primary,
                TextAlign::Left,
            );
            canvas.draw_text(
                "·",
                start + time_w,
                y,
                gap,
                h,
                font,
                dot_px,
                false,
                palette.text_muted,
                TextAlign::Center,
            );
            canvas.draw_text(
                &date_s,
                start + time_w + gap,
                y,
                (x + w - (start + time_w + gap)).max(10.0),
                h,
                font,
                date_px,
                false,
                palette.text_secondary,
                TextAlign::Left,
            );
        }
        RestingMode::Metrics => {
            let cpu_col = metric_load_color(state.stats.cpu_percent, palette);
            let half = w * 0.5;
            let cpu_txt = format!("CPU {:.0}%", state.stats.cpu_percent.clamp(0.0, 100.0));
            let ram_txt = format!("RAM {:.0}%", state.stats.ram_percent.clamp(0.0, 100.0));
            canvas.draw_text(
                &cpu_txt,
                x,
                y,
                half - 4.0 * scale,
                h,
                font,
                11.0 * scale,
                true,
                cpu_col,
                TextAlign::Right,
            );
            canvas.draw_text(
                "·",
                x + half - 4.0 * scale,
                y,
                8.0 * scale,
                h,
                font,
                11.0 * scale,
                false,
                palette.text_muted,
                TextAlign::Center,
            );
            canvas.draw_text(
                &ram_txt,
                x + half + 4.0 * scale,
                y,
                half - 4.0 * scale,
                h,
                font,
                11.0 * scale,
                true,
                palette.accent,
                TextAlign::Left,
            );
        }
        RestingMode::MusicMini => {
            let cy = y + h * 0.5;
            icons::draw_icon(
                canvas,
                IconId::Music,
                x + 12.0 * scale,
                cy,
                12.0 * scale,
                palette.text_secondary,
                1.5 * scale,
            );
            let label = if state.media.has_session && !state.media.title.is_empty() {
                state.media.title.as_str()
            } else {
                "Ready"
            };
            canvas.draw_text(
                label,
                x + 24.0 * scale,
                y,
                (w - 28.0 * scale).max(16.0),
                h,
                font,
                11.5 * scale,
                true,
                palette.text_secondary,
                TextAlign::Left,
            );
        }
    }
}

#[inline]
fn single_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            pending_space = true;
        } else {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(c);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn render_collapsed_notice(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    notice: &ActiveNotice,
    compact_single_line: bool,
    hovered: bool,
    palette: &SurfacePalette,
    font: &str,
    hover_pos: Option<(f32, f32)>,
    mut hits: Option<&mut Vec<HitRegion>>,
) {
    let accent = notice
        .accent_color
        .unwrap_or_else(|| notice_kind_color(notice.kind, palette));

    // Rich popped-down Notification Card for App Notifications
    if (h >= 60.0 * scale
        || (notice.kind == crate::state::NoticeKind::Notification && h >= 48.0 * scale))
        && notice.value.is_none()
    {
        let app_label = notice.app_name.as_deref().unwrap_or("Notification");
        let badge_sz = 18.0 * scale;
        canvas.fill_rounded_rect(
            x,
            y + 2.0 * scale,
            badge_sz,
            badge_sz,
            5.5 * scale,
            5.5 * scale,
            accent.with_alpha(0.22),
        );
        icons::draw_icon(
            canvas,
            notice_kind_icon(notice.kind),
            x + badge_sz * 0.5,
            y + 2.0 * scale + badge_sz * 0.5,
            10.5 * scale,
            accent,
            1.45 * scale,
        );
        canvas.draw_text(
            &single_line(app_label),
            x + badge_sz + 7.0 * scale,
            y + 2.0 * scale,
            (w - badge_sz - 36.0 * scale).max(40.0),
            badge_sz,
            font,
            10.2 * scale,
            true,
            palette.text_secondary,
            TextAlign::Left,
        );
        // Close button top-right
        let close_x = x + w - 20.0 * scale;
        let close_hov = is_hovered(
            hover_pos,
            close_x - 2.0 * scale,
            y,
            24.0 * scale,
            26.0 * scale,
        );
        if close_hov {
            canvas.fill_rounded_rect(
                close_x,
                y + 1.0 * scale,
                20.0 * scale,
                20.0 * scale,
                6.0 * scale,
                6.0 * scale,
                palette.ink(0.14),
            );
        }
        icons::draw_icon(
            canvas,
            IconId::Close,
            close_x + 10.0 * scale,
            y + 2.0 * scale + badge_sz * 0.5,
            9.5 * scale,
            if close_hov {
                palette.text_primary
            } else {
                palette.text_muted
            },
            1.5 * scale,
        );

        // Inverted hierarchy: subtle group/title context, prominent wrapped message body
        let text_w = (w - 4.0 * scale).max(60.0);
        let has_group = !notice.title.is_empty() && !notice.subtitle.is_empty();
        let hint_h = if hovered { 14.0 * scale } else { 0.0 };
        let body_y = if has_group {
            let group_col = accent.lerp(palette.text_secondary, 0.50).with_alpha(0.90);
            if hovered {
                let (_, measured_th) =
                    canvas.measure_text_wrapped(&notice.title, font, 10.5 * scale, false, text_w);
                let title_h = measured_th.clamp(14.0 * scale, 48.0 * scale);
                canvas.draw_text_wrapped(
                    &notice.title,
                    x,
                    y + 23.0 * scale,
                    text_w,
                    title_h,
                    font,
                    10.5 * scale,
                    false,
                    group_col,
                );
                y + 23.0 * scale + title_h + 4.0 * scale
            } else {
                canvas.draw_text(
                    &single_line(&notice.title),
                    x,
                    y + 22.0 * scale,
                    w,
                    15.0 * scale,
                    font,
                    10.2 * scale,
                    false,
                    group_col,
                    TextAlign::Left,
                );
                y + 38.0 * scale
            }
        } else {
            y + 23.0 * scale
        };

        let body_text = if !notice.subtitle.is_empty() {
            notice.subtitle.as_str()
        } else {
            notice.title.as_str()
        };
        let body_h = (y + h - body_y - hint_h - 3.0 * scale).max(18.0 * scale);
        if !body_text.is_empty() {
            canvas.draw_text_wrapped(
                body_text,
                x,
                body_y,
                text_w,
                body_h,
                font,
                12.5 * scale,
                false,
                palette.text_primary,
            );
        }

        if hovered {
            canvas.draw_text(
                "Click to open",
                x,
                y + h - hint_h - 1.0 * scale,
                (w - 2.0 * scale).max(40.0),
                hint_h,
                font,
                8.8 * scale,
                false,
                palette.text_muted,
                TextAlign::Right,
            );
        }

        if let Some(ref mut list) = hits {
            if let Some(ref app) = notice.app_name {
                list.push(HitRegion {
                    x,
                    y,
                    w,
                    h,
                    action: HitAction::OpenNotification {
                        app: app.clone(),
                        title: notice.title.clone(),
                        activation: notice.activation.clone(),
                    },
                });
            }
            list.push(HitRegion {
                x: close_x - 2.0 * scale,
                y,
                w: 24.0 * scale,
                h: 26.0 * scale,
                action: HitAction::DismissNotice,
            });
        }
        return;
    }

    let badge_sz = if compact_single_line {
        18.0 * scale
    } else {
        20.0 * scale
    };
    let badge_y = y + (h - badge_sz) * 0.5;
    canvas.fill_rounded_rect(
        x,
        badge_y,
        badge_sz,
        badge_sz,
        badge_sz * 0.5,
        badge_sz * 0.5,
        accent.with_alpha(0.20),
    );
    icons::draw_icon(
        canvas,
        notice_kind_icon(notice.kind),
        x + badge_sz * 0.5,
        badge_y + badge_sz * 0.5,
        if compact_single_line {
            10.5 * scale
        } else {
            11.5 * scale
        },
        accent,
        1.5 * scale,
    );

    let tx = x + badge_sz + 8.0 * scale;
    let tw = (w - badge_sz - 12.0 * scale).max(20.0);

    if let Some(val) = notice.value {
        let ratio = val.clamp(0.0, 1.0);
        if compact_single_line {
            let title_w = (tw * 0.32).min(76.0 * scale);
            let val_w = 34.0 * scale;
            let bar_x = tx + title_w + 6.0 * scale;
            let bar_w = (tw - title_w - val_w - 12.0 * scale).max(32.0 * scale);
            let bar_h = 5.0 * scale;
            let bar_y = y + (h - bar_h) * 0.5;
            canvas.draw_text(
                &notice.title,
                tx,
                y,
                title_w,
                h,
                font,
                10.5 * scale,
                true,
                palette.text_primary,
                TextAlign::Left,
            );
            canvas.fill_rounded_rect(
                bar_x,
                bar_y,
                bar_w,
                bar_h,
                bar_h * 0.5,
                bar_h * 0.5,
                palette.card_hover,
            );
            if ratio > 0.005 {
                canvas.fill_rounded_rect(
                    bar_x,
                    bar_y,
                    (bar_w * ratio).max(bar_h),
                    bar_h,
                    bar_h * 0.5,
                    bar_h * 0.5,
                    accent,
                );
            }
            canvas.draw_text(
                &notice.subtitle,
                tx + tw - val_w,
                y,
                val_w,
                h,
                font,
                10.0 * scale,
                true,
                accent,
                TextAlign::Right,
            );
        } else {
            // Top row: Title on left, Subtitle (%) on right
            canvas.draw_text(
                &notice.title,
                tx,
                y,
                tw * 0.65,
                h * 0.54,
                font,
                11.0 * scale,
                true,
                palette.text_primary,
                TextAlign::Left,
            );
            canvas.draw_text(
                &notice.subtitle,
                tx + tw * 0.65,
                y,
                tw * 0.35,
                h * 0.54,
                font,
                10.5 * scale,
                true,
                accent,
                TextAlign::Right,
            );
            // Bottom progress / volume bar
            let bar_h = 5.0 * scale;
            let bar_y = y + h * 0.68;
            canvas.fill_rounded_rect(
                tx,
                bar_y,
                tw,
                bar_h,
                bar_h * 0.5,
                bar_h * 0.5,
                palette.card_hover,
            );
            if ratio > 0.005 {
                canvas.fill_rounded_rect(
                    tx,
                    bar_y,
                    (tw * ratio).max(bar_h),
                    bar_h,
                    bar_h * 0.5,
                    bar_h * 0.5,
                    accent,
                );
            }
        }
    } else if compact_single_line {
        let combined = if notice.subtitle.is_empty() {
            single_line(&notice.title)
        } else {
            format!(
                "{} · {}",
                single_line(&notice.title),
                single_line(&notice.subtitle)
            )
        };
        canvas.draw_text(
            &combined,
            tx,
            y,
            tw,
            h,
            font,
            10.8 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
    } else {
        canvas.draw_text(
            &single_line(&notice.title),
            tx,
            y,
            tw,
            h * 0.52,
            font,
            11.2 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        canvas.draw_text(
            &single_line(&notice.subtitle),
            tx,
            y + h * 0.48,
            tw,
            h * 0.48,
            font,
            10.0 * scale,
            false,
            palette.text_secondary,
            TextAlign::Left,
        );
    }

    if let Some(ref mut list) = hits {
        if notice.kind == crate::state::NoticeKind::Notification {
            if let Some(ref app) = notice.app_name {
                list.push(HitRegion {
                    x,
                    y,
                    w: (w - 18.0 * scale).max(20.0),
                    h,
                    action: HitAction::OpenNotification {
                        app: app.clone(),
                        title: notice.title.clone(),
                        activation: notice.activation.clone(),
                    },
                });
            }
        }
        list.push(HitRegion {
            x: x + w - 18.0 * scale,
            y,
            w: 18.0 * scale,
            h,
            action: HitAction::DismissNotice,
        });
    }
}

// ============================================================================
// Expanded Card Rendering (Tab Strip + All 12 Interactive Tabs)
// ============================================================================

#[allow(clippy::too_many_arguments)]
/// Height (logical px) of the live-call strip under the Notifications tab bar;
/// that tab grows by `CALL_STRIP_H + 6` while a call is active.
pub(super) const CALL_STRIP_H: f32 = 34.0;

fn render_expanded_content(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    cfg: &AppConfig,
    state: &RenderSnapshot,
    palette: &SurfacePalette,
    font: &str,
    view: &LocalUiView<'_>,
    hover_pos: Option<(f32, f32)>,
    mut hits: Option<&mut Vec<HitRegion>>,
) {
    // 1. Top Monochrome Vector Tab Strip + Divider + Settings + Translucent Palette
    let strip_h = 30.0 * scale;
    let strip_y = y + 2.0 * scale;
    render_top_tab_strip(
        canvas,
        x,
        strip_y,
        w,
        strip_h,
        scale,
        state,
        view.tab_pill_x,
        view.pulse_phase,
        palette,
        font,
        hover_pos,
        &mut hits,
    );

    // Subtle 0.5px hairline divider under tab strip
    let div_y = strip_y + strip_h + 5.0 * scale;
    canvas.draw_line(
        x + 2.0 * scale,
        div_y,
        x + w - 2.0 * scale,
        div_y,
        (0.75 * scale).max(0.5),
        palette.ink(0.08),
    );

    // 1b. Live call strip on the Notifications tab: one click brings the call
    // window forward.
    let mut div_y = div_y;
    let call = state
        .privacy
        .call
        .as_ref()
        .filter(|_| state.active_tab == IslandTab::Notifications);
    if let Some(call) = call {
        let sh = CALL_STRIP_H * scale;
        let sy = div_y + 6.0 * scale;
        let sx = x + 2.0 * scale;
        let sw = (w - 4.0 * scale).max(40.0);
        let green = palette.success;
        let hovered = hover_pos.is_some_and(|(hx, hy)| hx >= sx && hx <= sx + sw && hy >= sy && hy <= sy + sh);
        canvas.fill_rounded_rect(
            sx,
            sy,
            sw,
            sh,
            sh * 0.5,
            sh * 0.5,
            green.with_alpha(if hovered { 0.24 } else { 0.15 }),
        );
        let cy = sy + sh * 0.5;
        let pulse = 0.65 + 0.35 * view.pulse_phase.sin();
        canvas.fill_circle(sx + 14.0 * scale, cy, 4.5 * scale, green.with_alpha(0.30 * pulse));
        canvas.fill_circle(sx + 14.0 * scale, cy, 2.8 * scale, green);
        icons::draw_icon(canvas, IconId::Phone, sx + 30.0 * scale, cy, 13.0 * scale, green, 1.5 * scale);
        let btn_w = 64.0 * scale;
        let time_w = 58.0 * scale;
        let text_x = sx + 42.0 * scale;
        canvas.draw_text(
            &call.label(),
            text_x,
            sy,
            (sw - (text_x - sx) - time_w - btn_w - 8.0 * scale).max(10.0),
            sh,
            font,
            12.5 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        canvas.draw_text(
            &call.elapsed_label(Local::now().timestamp_millis()),
            sx + sw - btn_w - time_w - 6.0 * scale,
            sy,
            time_w,
            sh,
            font,
            12.5 * scale,
            true,
            green,
            TextAlign::Right,
        );
        let bxx = sx + sw - btn_w - 4.0 * scale;
        let bh2 = sh - 8.0 * scale;
        canvas.fill_rounded_rect(bxx, sy + 4.0 * scale, btn_w, bh2, bh2 * 0.5, bh2 * 0.5, green.with_alpha(if hovered { 0.95 } else { 0.80 }));
        canvas.draw_text(
            "Show",
            bxx,
            sy + 4.0 * scale,
            btn_w,
            bh2,
            font,
            11.5 * scale,
            true,
            Rgba::new(1.0, 1.0, 1.0, 1.0),
            TextAlign::Center,
        );
        if let Some(ref mut list) = hits {
            list.push(HitRegion {
                x: sx,
                y: sy,
                w: sw,
                h: sh,
                action: HitAction::FocusCall {
                    window: call.window,
                    pid: call.pid,
                    exe_path: call.exe_path.clone(),
                },
            });
        }
        div_y = sy + sh;
    }

    // 2. Active Tab Body (smooth iOS/macOS easeOutCubic slide + fade)
    let bx = x + 2.0 * scale;
    let by = div_y + 7.0 * scale;
    let bw = (w - 4.0 * scale).max(20.0);
    let bh = (y + h - by - 3.0 * scale).max(20.0);

    let e = 1.0 - (1.0 - view.tab_t).powi(3); // easeOutCubic
    let slide_y = (1.0 - e) * 10.0 * scale;
    canvas.push_clip(bx, by - 2.0 * scale, bw, bh + 12.0 * scale);
    canvas.set_alpha_mul(e);
    let by = by + slide_y;

    let accent = view.dominant_glow.unwrap_or(palette.accent);
    match state.active_tab {
        IslandTab::Music => render_tab_music(
            canvas, bx, by, bw, bh, scale, cfg, state, palette, font, accent, view, hover_pos,
            &mut hits,
        ),
        IslandTab::Controls => render_tab_controls(
            canvas,
            bx,
            by,
            bw,
            bh,
            scale,
            state,
            palette,
            font,
            view.vpn_offset,
            hover_pos,
            &mut hits,
        ),
        IslandTab::Notifications => render_tab_notifications(
            canvas,
            bx,
            by,
            bw,
            bh,
            scale,
            cfg,
            state,
            palette,
            font,
            view.notif_scroll_y,
            view.notif_max_scroll_y,
            view.notif_app_filter,
            hover_pos,
            &mut hits,
        ),
        IslandTab::Files => render_tab_files(
            canvas, bx, by, bw, bh, scale, state, palette, font, view, hover_pos, &mut hits,
        ),
        IslandTab::Clipboard => render_tab_clipboard(
            canvas,
            bx,
            by,
            bw,
            bh,
            scale,
            cfg,
            state,
            palette,
            font,
            view.clip_scroll_y,
            view.clip_max_scroll_y,
            view.clip_filter,
            view.clip_search_focused,
            hover_pos,
            &mut hits,
        ),
        IslandTab::Timer => render_tab_timer(
            canvas, bx, by, bw, bh, scale, state, palette, font, hover_pos, &mut hits,
        ),
        IslandTab::System => render_tab_system(
            canvas,
            bx,
            by,
            bw,
            bh,
            scale,
            state,
            palette,
            font,
            view.sys_sub_tab,
            view.sys_offset,
            hover_pos,
            &mut hits,
        ),
        IslandTab::Scratchpad => render_tab_scratchpad(
            canvas, bx, by, bw, bh, scale, state, palette, font, view, hover_pos, &mut hits,
        ),
        IslandTab::Agents => render_tab_agents(
            canvas,
            bx,
            by,
            bw,
            bh,
            scale,
            cfg,
            state,
            palette,
            font,
            view.agents_offset,
            view.pulse_phase,
            hover_pos,
            &mut hits,
        ),
        IslandTab::Mixer => render_tab_mixer(
            canvas,
            bx,
            by,
            bw,
            bh,
            scale,
            state,
            palette,
            font,
            view.mixer_offset,
            hover_pos,
            &mut hits,
        ),
        IslandTab::Downloads => render_tab_downloads(
            canvas,
            bx,
            by,
            bw,
            bh,
            scale,
            state,
            palette,
            font,
            view.downloads_offset,
            hover_pos,
            &mut hits,
        ),
        IslandTab::Tools => render_tab_tools(
            canvas, bx, by, bw, bh, scale, cfg, state, palette, font, hover_pos, &mut hits,
        ),
    }

    canvas.set_alpha_mul(1.0);
    canvas.pop_clip();
}

fn tab_icon(tab: IslandTab) -> IconId {
    match tab {
        IslandTab::Music => IconId::Music,
        IslandTab::Controls => IconId::Grid,
        IslandTab::Notifications => IconId::Bell,
        IslandTab::Files => IconId::Folder,
        IslandTab::Clipboard => IconId::Clipboard,
        IslandTab::Timer => IconId::Timer,
        IslandTab::System => IconId::Cpu,
        IslandTab::Scratchpad => IconId::Note,
        IslandTab::Agents => IconId::Sparkles,
        IslandTab::Mixer => IconId::Sliders,
        IslandTab::Downloads => IconId::Download,
        IslandTab::Tools => IconId::Apps,
    }
}

#[derive(Clone, Copy)]
struct TabBadge {
    count: Option<usize>,
    color: Rgba,
    pulsing: bool,
}

fn tab_activity_badge(
    tab: IslandTab,
    state: &RenderSnapshot,
    palette: &SurfacePalette,
) -> Option<TabBadge> {
    match tab {
        IslandTab::Music if state.media.is_playing => Some(TabBadge {
            count: None,
            color: palette.accent,
            pulsing: true,
        }),
        IslandTab::Notifications if !state.notifications.is_empty() => Some(TabBadge {
            count: Some(state.notifications.len()),
            color: palette.danger,
            pulsing: false,
        }),
        IslandTab::Timer if state.timer.running || state.eye_care_break_remaining_sec > 0 => {
            Some(TabBadge {
                count: None,
                color: if state.eye_care_break_remaining_sec > 0 {
                    Rgba::from_hex(0x2DD4BF)
                } else {
                    Rgba::from_hex(0xF59E0B)
                },
                pulsing: true,
            })
        }
        IslandTab::Tools if state.dnd_active => Some(TabBadge {
            count: None,
            color: Rgba::from_hex(0x818CF8),
            pulsing: false,
        }),
        IslandTab::Files if !state.shelf_files.is_empty() => Some(TabBadge {
            count: Some(state.shelf_files.len()),
            color: palette.accent,
            pulsing: false,
        }),
        IslandTab::Downloads => {
            let now_epoch = chrono::Utc::now().timestamp();
            let mut recent_count = 0usize;
            let mut has_live = false;
            for d in &state.downloads {
                let age = now_epoch.saturating_sub(d.modified_epoch_sec);
                if d.in_progress || (d.modified_epoch_sec > 0 && age <= 15 * 60) {
                    recent_count += 1;
                    if d.in_progress || age <= 120 {
                        has_live = true;
                    }
                }
            }
            if recent_count > 0 {
                Some(TabBadge {
                    count: Some(recent_count),
                    color: palette.accent,
                    pulsing: has_live,
                })
            } else {
                None
            }
        }
        IslandTab::Agents => {
            let now = std::time::Instant::now();
            let mut live_count = 0usize;
            let mut has_error = false;
            let mut has_attention = false;
            for a in &state.agents {
                let age_secs = now.saturating_duration_since(a.updated_at).as_secs();
                let is_err = a.status.eq_ignore_ascii_case("error") && age_secs < 300;
                let is_running = a.status.eq_ignore_ascii_case("running") && age_secs < 180;
                let is_waiting = (a.status.eq_ignore_ascii_case("waiting") || a.needs_attention)
                    && age_secs < 300;
                if is_running || is_waiting || is_err {
                    live_count += 1;
                    if is_err {
                        has_error = true;
                    }
                    if a.needs_attention {
                        has_attention = true;
                    }
                }
            }
            if live_count > 0 {
                let color = if has_error {
                    palette.danger
                } else if has_attention {
                    Rgba::from_hex(0xF59E0B)
                } else {
                    Rgba::from_hex(0x22C55E)
                };
                Some(TabBadge {
                    count: Some(live_count),
                    color,
                    pulsing: true,
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_top_tab_strip(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    state: &RenderSnapshot,
    tab_pill_x: f32,
    pulse_phase: f32,
    palette: &SurfacePalette,
    font: &str,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let active_tab = state.active_tab;
    let util_btn_w = 30.0 * scale;
    let gap = 3.0 * scale;
    let util_area_w = util_btn_w * 2.0 + gap + 12.0 * scale;
    let tabs_area_w = (w - util_area_w).max(120.0 * scale);

    let tab_count = IslandTab::ALL.len();
    let tw = ((tabs_area_w - gap * (tab_count as f32 - 1.0)) / tab_count as f32).max(18.0 * scale);
    let icon_sz = 13.5 * scale;
    let stroke_w = 1.5 * scale;
    let pulse = (pulse_phase * 3.0).sin() * 0.5 + 0.5;

    // Sliding translucent highlight pill & crisp white dot for the active tab
    let pill_x = x + tab_pill_x * (tw + gap);
    canvas.fill_rounded_rect(
        pill_x,
        y,
        tw,
        h,
        7.0 * scale,
        7.0 * scale,
        palette.ink(0.08),
    );
    canvas.fill_circle(
        pill_x + tw * 0.5,
        y + h - 2.5 * scale,
        2.0 * scale,
        palette.text_primary,
    );

    let mut cx = x;
    for &tab in IslandTab::ALL {
        let is_active = tab == active_tab;
        let hovered = is_hovered(hover_pos, cx, y, tw, h);

        if hovered && !is_active {
            canvas.fill_rounded_rect(cx, y, tw, h, 7.0 * scale, 7.0 * scale, palette.ink(0.06));
        }

        let icon_col = if is_active || hovered {
            palette.text_primary
        } else {
            palette.text_muted
        };
        let icx = cx + tw * 0.5;
        let icy = y + h * 0.44;
        icons::draw_icon(canvas, tab_icon(tab), icx, icy, icon_sz, icon_col, stroke_w);

        // Live activity indicator: pulsing dot or count badge on tabs with running actions
        if let Some(badge) = tab_activity_badge(tab, state, palette) {
            let bx = icx + 6.5 * scale;
            let by = icy - 5.5 * scale;
            if let Some(n) = badge.count {
                let label = if n > 9 {
                    "9+".to_string()
                } else {
                    n.to_string()
                };
                let bh = 10.5 * scale;
                let bw = if n > 9 { 14.5 * scale } else { bh };
                let br = bh * 0.5;
                if badge.pulsing {
                    let expand = (1.0 + 2.2 * pulse) * scale;
                    canvas.fill_rounded_rect(
                        bx - bw * 0.5 - expand,
                        by - bh * 0.5 - expand,
                        bw + expand * 2.0,
                        bh + expand * 2.0,
                        br + expand,
                        br + expand,
                        badge.color.with_alpha(0.38 * (1.0 - pulse * 0.7)),
                    );
                }
                canvas.fill_rounded_rect(bx - bw * 0.5, by - bh * 0.5, bw, bh, br, br, badge.color);
                canvas.draw_text(
                    &label,
                    bx - bw * 0.5,
                    by - bh * 0.5,
                    bw,
                    bh,
                    font,
                    7.2 * scale,
                    true,
                    Rgba::WHITE,
                    TextAlign::Center,
                );
            } else {
                let r = 2.4 * scale;
                if badge.pulsing {
                    canvas.fill_circle(
                        bx,
                        by,
                        r + (2.4 * pulse) * scale,
                        badge.color.with_alpha(0.45 * (1.0 - pulse * 0.8)),
                    );
                }
                canvas.fill_circle(bx, by, r, badge.color);
            }
        }

        push_hit(hits, cx, y, tw, h, HitAction::SelectTab(tab));
        cx += tw + gap;
    }

    // Subtle 1px vertical divider + Gear (Settings) + translucent rounded-square Palette button on far right
    let right_x = x + w - (util_btn_w * 2.0 + gap);
    canvas.draw_line(
        right_x - 6.0 * scale,
        y + 4.0 * scale,
        right_x - 6.0 * scale,
        y + h - 4.0 * scale,
        1.0 * scale,
        palette.ink(0.10),
    );

    let gear_hovered = is_hovered(hover_pos, right_x, y, util_btn_w, h);
    canvas.fill_rounded_rect(
        right_x,
        y,
        util_btn_w,
        h,
        8.0 * scale,
        8.0 * scale,
        palette.ink(if gear_hovered { 0.14 } else { 0.06 }),
    );
    canvas.stroke_rounded_rect(
        right_x,
        y,
        util_btn_w,
        h,
        8.0 * scale,
        8.0 * scale,
        1.0 * scale,
        palette.ink(if gear_hovered { 0.28 } else { 0.18 }),
    );
    icons::draw_icon(
        canvas,
        IconId::Gear,
        right_x + util_btn_w * 0.5,
        y + h * 0.5,
        14.0 * scale,
        if gear_hovered {
            palette.text_primary
        } else {
            palette.text_secondary
        },
        stroke_w,
    );
    push_hit(hits, right_x, y, util_btn_w, h, HitAction::OpenSettings);

    let pal_x = right_x + util_btn_w + gap;
    let pal_hovered = is_hovered(hover_pos, pal_x, y, util_btn_w, h);
    canvas.fill_rounded_rect(
        pal_x,
        y,
        util_btn_w,
        h,
        8.0 * scale,
        8.0 * scale,
        palette.ink(if pal_hovered { 0.16 } else { 0.08 }),
    );
    canvas.stroke_rounded_rect(
        pal_x,
        y,
        util_btn_w,
        h,
        8.0 * scale,
        8.0 * scale,
        1.0 * scale,
        palette.ink(if pal_hovered { 0.30 } else { 0.18 }),
    );
    icons::draw_icon(
        canvas,
        IconId::Palette,
        pal_x + util_btn_w * 0.5,
        y + h * 0.5,
        13.5 * scale,
        palette.text_primary,
        stroke_w,
    );
    push_hit(hits, pal_x, y, util_btn_w, h, HitAction::CycleSurface);
}

// --- Tab 1: Music (NotchPixel Artwork-Tinted Glass + Dot-Matrix Waveform Scrubber) ---

#[allow(clippy::too_many_arguments)]

fn draw_pet(
    canvas: &Canvas<'_>,
    cx: f32,
    cy: f32,
    scale: f32,
    kind: PetKind,
    pet: &PetState,
    palette: &SurfacePalette,
) {
    let dir = if pet.facing_right { 1.0_f32 } else { -1.0_f32 };
    let bob = if pet.action == PetAction::Walk {
        ((pet.frame as f32 * 0.55).sin().abs()) * -1.8 * scale
    } else {
        0.0
    };
    let y0 = cy + bob;

    let (body_col, ear_inner, accent_col) = match kind {
        PetKind::Cat => (
            Rgba::from_hex(0xF5D0A9),
            Rgba::from_hex(0xFB7185),
            palette.accent,
        ),
        PetKind::Dog => (
            Rgba::from_hex(0xD6A77A),
            Rgba::from_hex(0x9A6B46),
            palette.danger,
        ),
        PetKind::Bunny => (
            Rgba::from_hex(0xF8FAFC),
            Rgba::from_hex(0xF9A8D4),
            palette.accent,
        ),
    };

    // Tail
    let wag = ((pet.frame as f32 * 0.6).sin()) * 2.0 * scale;
    match kind {
        PetKind::Bunny => {
            canvas.fill_circle(
                cx - dir * 9.5 * scale,
                y0 + 2.0 * scale,
                3.0 * scale,
                Rgba::WHITE,
            );
        }
        _ => {
            canvas.draw_line(
                cx - dir * 7.5 * scale,
                y0 + 1.0 * scale,
                cx - dir * 12.0 * scale,
                y0 - 4.0 * scale + wag,
                2.0 * scale,
                body_col,
            );
        }
    }

    // Body
    canvas.fill_rounded_rect(
        cx - 8.5 * scale,
        y0 - 2.0 * scale,
        17.0 * scale,
        9.0 * scale,
        4.5 * scale,
        4.5 * scale,
        body_col,
    );

    // Animated legs
    let stride = if pet.action == PetAction::Walk {
        ((pet.frame as f32 * 0.7).sin()) * 2.2 * scale
    } else {
        0.0
    };
    canvas.fill_rounded_rect(
        cx - 5.5 * scale + stride,
        y0 + 5.5 * scale,
        3.2 * scale,
        3.5 * scale,
        1.5 * scale,
        1.5 * scale,
        body_col,
    );
    canvas.fill_rounded_rect(
        cx + 2.5 * scale - stride,
        y0 + 5.5 * scale,
        3.2 * scale,
        3.5 * scale,
        1.5 * scale,
        1.5 * scale,
        body_col,
    );

    // Head
    let hx = cx + dir * 6.5 * scale;
    let hy = y0 - 3.5 * scale;
    canvas.fill_circle(hx, hy, 5.8 * scale, body_col);

    // Ears
    match kind {
        PetKind::Cat => {
            canvas.fill_rounded_rect(
                hx - 4.2 * scale,
                hy - 8.2 * scale,
                3.2 * scale,
                4.8 * scale,
                1.2 * scale,
                1.2 * scale,
                body_col,
            );
            canvas.fill_rounded_rect(
                hx + 1.0 * scale,
                hy - 8.2 * scale,
                3.2 * scale,
                4.8 * scale,
                1.2 * scale,
                1.2 * scale,
                body_col,
            );
            canvas.fill_circle(hx - 2.6 * scale, hy - 5.8 * scale, 1.0 * scale, ear_inner);
            canvas.fill_circle(hx + 2.6 * scale, hy - 5.8 * scale, 1.0 * scale, ear_inner);
        }
        PetKind::Dog => {
            // Floppy ears + collar dot
            canvas.fill_rounded_rect(
                hx - 6.2 * scale,
                hy - 3.2 * scale,
                2.8 * scale,
                6.2 * scale,
                1.4 * scale,
                1.4 * scale,
                ear_inner,
            );
            canvas.fill_rounded_rect(
                hx + 3.4 * scale,
                hy - 3.2 * scale,
                2.8 * scale,
                6.2 * scale,
                1.4 * scale,
                1.4 * scale,
                ear_inner,
            );
            canvas.fill_rounded_rect(
                cx + dir * 2.0 * scale,
                y0 + 1.0 * scale,
                4.0 * scale,
                1.8 * scale,
                0.9 * scale,
                0.9 * scale,
                accent_col,
            );
        }
        PetKind::Bunny => {
            // Tall bunny ears
            canvas.fill_rounded_rect(
                hx - 3.4 * scale,
                hy - 11.5 * scale,
                2.8 * scale,
                7.5 * scale,
                1.4 * scale,
                1.4 * scale,
                body_col,
            );
            canvas.fill_rounded_rect(
                hx + 0.8 * scale,
                hy - 11.5 * scale,
                2.8 * scale,
                7.5 * scale,
                1.4 * scale,
                1.4 * scale,
                body_col,
            );
            canvas.fill_rounded_rect(
                hx - 2.7 * scale,
                hy - 10.2 * scale,
                1.4 * scale,
                5.0 * scale,
                0.7 * scale,
                0.7 * scale,
                ear_inner,
            );
            canvas.fill_rounded_rect(
                hx + 1.5 * scale,
                hy - 10.2 * scale,
                1.4 * scale,
                5.0 * scale,
                0.7 * scale,
                0.7 * scale,
                ear_inner,
            );
        }
    }

    // Eyes
    let eye_col = Rgba::from_hex(0x111827);
    let eye_x1 = hx + dir * 1.4 * scale;
    let eye_x2 = hx + dir * 3.8 * scale;
    if pet.action == PetAction::Blink || pet.action == PetAction::Nap {
        canvas.draw_line(
            eye_x1 - 1.0 * scale,
            hy - 0.5 * scale,
            eye_x1 + 1.0 * scale,
            hy - 0.5 * scale,
            1.2 * scale,
            eye_col,
        );
        canvas.draw_line(
            eye_x2 - 1.0 * scale,
            hy - 0.5 * scale,
            eye_x2 + 1.0 * scale,
            hy - 0.5 * scale,
            1.2 * scale,
            eye_col,
        );
    } else {
        canvas.fill_circle(eye_x1, hy - 0.8 * scale, 1.15 * scale, eye_col);
        canvas.fill_circle(eye_x2, hy - 0.8 * scale, 1.15 * scale, eye_col);
    }

    // Tiny nose
    canvas.fill_circle(
        hx + dir * 3.2 * scale,
        hy + 1.2 * scale,
        0.9 * scale,
        ear_inner,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orbit_labels_never_overlap_or_clip_across_open_sizes() {
        let scale = 1.0f32;
        let pad_x = (14.0 + 56.0 + 104.0) * scale; // 174.0
        let pad_bottom = (16.0 + 52.0 + 36.0) * scale; // 104.0
        let btn_d = 47.0 * scale;
        let r = btn_d * 0.5;

        for open_pct in [80u32, 100, 125, 160, 200] {
            let open_scale = open_pct as f32 / 100.0;
            let w = 510.0 * open_scale * scale;
            let h = 236.0 * open_scale * scale;
            let x = pad_x;
            let y = 0.0f32;
            let win_w = x * 2.0 + w;
            let win_h = h + pad_bottom;

            // Left labels must sit strictly left of their circle and inside window
            for (i, text_w) in [(0, 52.0), (1, 46.0), (2, 38.0)] {
                let cx = x - (if i == 1 { 42.0 } else { 35.0 }) * scale;
                let cy = y + h * (0.16 + ((i as f32 + 0.5) / 3.0) * 0.68);
                let (lx, ly, lw, lh) = compute_orbit_label_rect(
                    cx,
                    cy,
                    r,
                    text_w * scale,
                    OrbitTooltipSide::Left,
                    scale,
                    win_w,
                    80.0 * scale,
                );
                assert!(
                    lx >= 3.9 * scale,
                    "left label clipped at open_pct={open_pct}"
                );
                assert!(
                    lx + lw <= cx - r - 5.5 * scale,
                    "left label overlapped circle at open_pct={open_pct}: right={} circle_left={}",
                    lx + lw,
                    cx - r
                );
                assert!(ly >= 0.0 && ly + lh <= win_h);
            }

            // Right labels (including longest "Unmute Mic") must sit strictly right of circle and inside window
            for (i, text_w) in [(0, 36.0), (1, 74.0), (2, 50.0)] {
                let cx = x + w + (if i == 1 { 42.0 } else { 35.0 }) * scale;
                let cy = y + h * (0.16 + ((i as f32 + 0.5) / 3.0) * 0.68);
                let (rx, ry, rw, rh) = compute_orbit_label_rect(
                    cx,
                    cy,
                    r,
                    text_w * scale,
                    OrbitTooltipSide::Right,
                    scale,
                    win_w,
                    80.0 * scale,
                );
                assert!(
                    rx >= cx + r + 5.5 * scale,
                    "right label overlapped circle at open_pct={open_pct}: left={} circle_right={}",
                    rx,
                    cx + r
                );
                assert!(
                    rx + rw <= win_w - 3.9 * scale,
                    "right label clipped at open_pct={open_pct}: right={} win_w={}",
                    rx + rw,
                    win_w
                );
                assert!(ry >= 0.0 && ry + rh <= win_h);
            }

            // Bottom 7 labels must never overlap horizontally and must stay inside pad_bottom
            let n = 7.0f32;
            let span = (w + 36.0 * scale).max(260.0 * scale);
            let step = span / (n - 1.0);
            let start_x = x + (w - span) * 0.5;
            let bottom_text_ws = [32.0, 58.0, 38.0, 62.0, 68.0, 76.0, 36.0];
            let mut prev_right = f32::NEG_INFINITY;
            for (i, tw) in bottom_text_ws.into_iter().enumerate() {
                let t = i as f32 / (n - 1.0);
                let cx = start_x + t * span;
                let curve = 1.0 - (2.0 * t - 1.0).powi(2);
                let cy = y + h + (30.0 + 8.0 * curve) * scale;
                let (bx, by, bw, bh) = compute_orbit_label_rect(
                    cx,
                    cy,
                    r,
                    tw * scale,
                    OrbitTooltipSide::Bottom,
                    scale,
                    win_w,
                    step,
                );
                assert!(bx >= 3.9 * scale && bx + bw <= win_w - 3.9 * scale);
                assert!(
                    by + bh <= win_h,
                    "bottom label clipped vertically at open_pct={open_pct}: bottom={} win_h={}",
                    by + bh,
                    win_h
                );
                assert!(
                    bx >= prev_right + 2.0 * scale,
                    "bottom label {i} overlapped previous at open_pct={open_pct}: bx={bx} prev_right={prev_right}"
                );
                prev_right = bx + bw;
            }
        }
    }

    #[test]
    fn tab_icon_maps_agents_to_sparkles_and_scratchpad_to_note() {
        assert_eq!(tab_icon(IslandTab::Agents), IconId::Sparkles);
        assert_eq!(tab_icon(IslandTab::Scratchpad), IconId::Note);
    }

    #[test]
    fn upgraded_tabs_and_collapsed_activities_render_cleanly_in_dark_and_light() {
        use std::cell::Cell;

        use crate::services::snippets::default_snippets;
        use crate::state::{PortEntry, ShelfFile};
        use crate::win32::d2d::{D2dEngine, LayeredSurface};

        let engine = D2dEngine::new().expect("D2dEngine should initialize");
        let surface =
            LayeredSurface::new(&engine, 860, 420).expect("LayeredSurface should initialize");
        let snips = default_snippets();
        let max_scroll = Cell::new(0.0f32);

        for style in [SurfaceStyle::Glass, SurfaceStyle::PureWhite] {
            let mut cfg = AppConfig::default();
            cfg.surface = style;
            cfg.eye_care_enabled = true;
            cfg.dnd_active = true;

            let mut shared = SharedState::new(cfg.clone());
            shared.dnd_active = true;
            shared.focus_sessions_today = 3;
            shared.focus_minutes_today = 75;
            shared.upcoming_meeting = Some(("Sprint Sync".to_string(), 5));
            shared.clipboard_search = "http".to_string();
            shared.add_clipboard_item("https://example.com/api?q=1".to_string(), false);
            shared.add_clipboard_item(r#"{"ok":true,"count":42}"#.to_string(), false);
            shared.add_clipboard_item("#3B82F6".to_string(), false);
            shared.shelf_files.push(ShelfFile {
                path: r"C:\Temp\report.pdf".to_string(),
                name: "report.pdf".to_string(),
                size_bytes: 204_800,
                is_dir: false,
            });
            shared.stats.open_ports.push(PortEntry {
                protocol: "TCP".to_string(),
                local_addr: "127.0.0.1".to_string(),
                port: 5173,
                pid: 12345,
                process_name: "vite.exe".to_string(),
                state: "LISTEN".to_string(),
            });
            shared.upsert_agent_session(
                "Claude Code".to_string(),
                "running".to_string(),
                "Working in C:\\Users".to_string(),
                "Edit".to_string(),
                false,
            );
            shared.active_notice = None;

            // Collapsed upcoming meeting + DND moon
            let snap_meeting = RenderSnapshot::from_shared(&shared, 0);
            let view_collapsed = LocalUiView {
                sys_sub_tab: SysSubTab::Ports,
                show_qr: false,
                qr_matrix: None,
                notif_scroll_y: 0.0,
                notif_max_scroll_y: &max_scroll,
                notif_app_filter: None,
                files_offset: 0,
                clip_scroll_y: 0.0,
                clip_max_scroll_y: &max_scroll,
                clip_filter: ClipboardFilter::All,
                clip_search_focused: true,
                notes_view_snippets: true,
                snippets: &snips,
                snippets_offset: 0,
                sys_offset: 0,
                agents_offset: 0,
                mixer_offset: 0,
                downloads_offset: 0,
                vpn_offset: 0,
                pulse_phase: 0.7,
                dominant_glow: None,
                album_palette: None,
                show_lyrics: false,
                lyric_scroll_pos: 0.0,
                tab_t: 1.0,
                tab_pill_x: 0.0,
                openness: 0.0,
                stealth_mode: false,
                notif_banner_hovered: false,
            };
            let mut hits = Vec::new();
            assert!(surface
                .draw(&engine, |canvas| {
                    render_island_surface(
                        canvas,
                        30.0,
                        8.0,
                        250.0,
                        38.0,
                        1.0,
                        0.0,
                        &cfg,
                        &snap_meeting,
                        &view_collapsed,
                        None,
                        Some(&mut hits),
                    );
                })
                .is_ok());

            // Collapsed 20-20-20 eye break
            shared.eye_care_break_remaining_sec = 18;
            let snap_eye = RenderSnapshot::from_shared(&shared, 0);
            assert!(surface
                .draw(&engine, |canvas| {
                    render_island_surface(
                        canvas,
                        30.0,
                        8.0,
                        230.0,
                        38.0,
                        1.0,
                        0.0,
                        &cfg,
                        &snap_eye,
                        &view_collapsed,
                        None,
                        Some(&mut hits),
                    );
                })
                .is_ok());

            // Expanded tabs: Clipboard, Files, Timer, System(Ports), Scratchpad(Snippets), Agents, Tools
            for tab in [
                IslandTab::Clipboard,
                IslandTab::Files,
                IslandTab::Timer,
                IslandTab::System,
                IslandTab::Scratchpad,
                IslandTab::Agents,
                IslandTab::Tools,
            ] {
                shared.active_tab = tab;
                let snap = RenderSnapshot::from_shared(&shared, 0);
                let view_open = LocalUiView {
                    openness: 1.0,
                    ..view_collapsed
                };
                hits.clear();
                let res = surface.draw(&engine, |canvas| {
                    render_island_surface(
                        canvas,
                        40.0,
                        10.0,
                        510.0,
                        236.0,
                        1.0,
                        1.0,
                        &cfg,
                        &snap,
                        &view_open,
                        Some((200.0, 110.0)),
                        Some(&mut hits),
                    );
                });
                assert!(res.is_ok(), "render failed for {style:?} / {tab:?}");
                assert!(
                    !hits.is_empty(),
                    "expected interactive hit regions for {tab:?}"
                );
            }
        }
    }
}
