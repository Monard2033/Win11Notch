use crate::config::{AppConfig, VisualizerStyle};
use crate::state::{IslandTab, TimerMode};
use crate::theme::{Rgba, SurfacePalette};
use crate::ui::icons::{self, IconId};
use crate::win32::d2d::{Canvas, TextAlign};

use super::tabs_secondary::{draw_icon_pill, draw_icon_text_pill, draw_small_pill, draw_volume_row};
use super::{
    format_bytes, format_mmss, is_hovered, notice_kind_color, parse_hex_rgba, push_hit, HitAction,
    HitRegion, LocalUiView, RenderSnapshot,
};

pub(super) fn render_tab_music(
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
    openness: f32,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let hairline = (0.75 * scale).max(0.5);
    let art_sz = (h * 0.44).clamp(54.0 * scale, 68.0 * scale);
    let art_y = y + 4.0 * scale;

    draw_album_art(
        canvas,
        x,
        art_y,
        art_sz,
        art_sz,
        12.0 * scale,
        state.media.thumbnail_rgba.as_ref(),
        palette,
        scale,
    );

    // Overlapping monochrome source badge at bottom-right corner of album art
    let badge_sz = 20.0 * scale;
    let badge_x = x + art_sz - badge_sz * 0.72;
    let badge_y = art_y + art_sz - badge_sz * 0.72;
    canvas.fill_rounded_rect(
        badge_x,
        badge_y,
        badge_sz,
        badge_sz,
        6.0 * scale,
        6.0 * scale,
        Rgba::from_hex_alpha(0x0E0E12, 0.94),
    );
    canvas.stroke_rounded_rect(
        badge_x,
        badge_y,
        badge_sz,
        badge_sz,
        6.0 * scale,
        6.0 * scale,
        hairline,
        Rgba::WHITE.with_alpha(0.22),
    );
    icons::draw_icon(
        canvas,
        IconId::Music,
        badge_x + badge_sz * 0.5,
        badge_y + badge_sz * 0.5,
        10.5 * scale,
        palette.text_primary,
        1.4 * scale,
    );

    // Distinct circular glass transport buttons: Prev (32px) / Play-Pause (40px) / Next (32px)
    let side_d = 32.0 * scale;
    let main_d = 40.0 * scale;
    let ctrl_gap = 6.0 * scale;
    let ctrl_total_w = side_d * 2.0 + main_d + ctrl_gap * 2.0;
    let ctrl_x = x + w - ctrl_total_w;
    let ctrl_cy = art_y + art_sz * 0.5;

    let transport = [
        (IconId::Prev, HitAction::MediaPrev, side_d, 14.0 * scale),
        (
            if state.media.is_playing {
                IconId::Pause
            } else {
                IconId::Play
            },
            HitAction::MediaPlayPause,
            main_d,
            18.0 * scale,
        ),
        (IconId::Next, HitAction::MediaNext, side_d, 14.0 * scale),
    ];
    let mut bx = ctrl_x;
    for (i, (icon_id, action, d, isz)) in transport.into_iter().enumerate() {
        let is_main = i == 1;
        let by = ctrl_cy - d * 0.5;
        let hov = is_hovered(hover_pos, bx, by, d, d);
        let fill_a = match (is_main, hov) {
            (true, true) => 0.24,
            (true, false) => 0.16,
            (false, true) => 0.15,
            (false, false) => 0.08,
        };
        let border_a = if is_main { 0.34 } else { 0.20 };
        let border_w = if is_main { 1.2 * scale } else { 1.0 * scale };
        canvas.fill_circle(bx + d * 0.5, ctrl_cy, d * 0.5, Rgba::WHITE.with_alpha(fill_a));
        canvas.stroke_circle(
            bx + d * 0.5,
            ctrl_cy,
            d * 0.5 - border_w * 0.5,
            border_w,
            Rgba::WHITE.with_alpha(if hov { border_a + 0.12 } else { border_a }),
        );
        icons::draw_icon(
            canvas,
            icon_id,
            bx + d * 0.5,
            ctrl_cy,
            isz,
            if is_main || hov {
                palette.text_primary
            } else {
                palette.text_primary.with_alpha(0.85)
            },
            1.5 * scale,
        );
        push_hit(hits, bx, by, d, d, action);
        bx += d + ctrl_gap;
    }

    // Crisp white Title + muted Artist
    let info_x = x + art_sz + 14.0 * scale;
    let info_w = (ctrl_x - info_x - 10.0 * scale).max(40.0);
    let title = if state.media.has_session && !state.media.title.is_empty() {
        state.media.title.as_str()
    } else {
        "Nothing Playing"
    };
    let artist = if state.media.has_session {
        if !state.media.artist.is_empty() {
            state.media.artist.as_str()
        } else if !state.media.source_app.is_empty() {
            state.media.source_app.as_str()
        } else {
            "Active Media Session"
        }
    } else {
        "Start Spotify, YouTube, or any media app"
    };

    canvas.draw_text(
        title,
        info_x,
        art_y + art_sz * 0.14,
        info_w,
        20.0 * scale,
        font,
        13.0 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );
    canvas.draw_text(
        artist,
        info_x,
        art_y + art_sz * 0.50,
        info_w,
        17.0 * scale,
        font,
        10.8 * scale,
        false,
        palette.text_muted,
        TextAlign::Left,
    );

    // Dot-matrix waveform scrubber with elapsed (0:05) on left and remaining (-1:05) on right
    let scrub_y = art_y + art_sz + 14.0 * scale;
    let scrub_h = 26.0 * scale;
    let time_w = 36.0 * scale;
    let wave_x = x + time_w + 8.0 * scale;
    let wave_w = (w - time_w * 2.0 - 16.0 * scale).max(40.0);

    let elapsed_str = format_mmss(state.media.position_sec);
    let rem_sec = (state.media.duration_sec - state.media.position_sec).max(0.0);
    let remain_str = if state.media.duration_sec > 0.1 {
        format!("-{}", format_mmss(rem_sec))
    } else {
        "-0:00".to_string()
    };

    canvas.draw_text(
        &elapsed_str,
        x,
        scrub_y,
        time_w,
        scrub_h,
        font,
        10.0 * scale,
        false,
        palette.text_muted,
        TextAlign::Left,
    );
    canvas.draw_text(
        &remain_str,
        x + w - time_w,
        scrub_y,
        time_w,
        scrub_h,
        font,
        10.0 * scale,
        false,
        palette.text_muted,
        TextAlign::Right,
    );

    let _ = cfg;

    if openness >= 0.25 {
        // Build deterministic + live-reactive dot-matrix waveform samples
        let mut wave_samples = [0.25f32; 42];
        let mut seed: u32 = 0x9E37_79B9;
        for b in title.bytes().chain(artist.bytes()) {
            seed = seed.wrapping_mul(1664525).wrapping_add(b as u32 + 1013904223);
        }
        for (i, s) in wave_samples.iter_mut().enumerate() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let base = 0.22 + ((seed >> 16) & 0xFF) as f32 / 255.0 * 0.68;
            let live = if state.media.is_playing {
                let v_idx = i % state.media.visualizer_bars.len().max(1);
                state.media.visualizer_bars[v_idx].clamp(0.1, 1.0) * 0.35
            } else {
                0.0
            };
            *s = (base * 0.78 + live).clamp(0.14, 1.0);
        }

        let progress = state.media.progress_ratio();
        canvas.draw_dot_waveform_scrubber(
            wave_x,
            scrub_y + 3.0 * scale,
            wave_w,
            scrub_h - 6.0 * scale,
            progress,
            &wave_samples,
            palette.text_primary,
            Rgba::WHITE.with_alpha(0.20),
        );
    }
    push_hit(
        hits,
        wave_x,
        scrub_y - 2.0 * scale,
        wave_w,
        scrub_h + 4.0 * scale,
        HitAction::MediaSeekBar,
    );

    // Subtle slim volume slider at bottom
    let vol_h = 22.0 * scale;
    let vol_y = y + h - vol_h;
    draw_volume_row(
        canvas,
        x,
        vol_y,
        w,
        vol_h,
        scale,
        state.audio.master_volume,
        state.audio.master_muted,
        palette,
        font,
        hover_pos,
        hits,
        HitAction::ToggleMasterMute,
        HitAction::MasterVolumeBar,
    );
}

// --- Tab 2: Controls (Vorssaint macOS Mini Cards + Monochrome Vector Tile Grid) ---

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tab_controls(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    state: &RenderSnapshot,
    palette: &SurfacePalette,
    font: &str,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let hairline = (0.75 * scale).max(0.5);
    let card_bg = Rgba::WHITE.with_alpha(0.045);
    let card_border = Rgba::WHITE.with_alpha(0.08);
    let top_h = 58.0 * scale;
    let top_gap = 8.0 * scale;
    let music_w = (w - top_gap) * 0.62;
    let clip_w = w - top_gap - music_w;
    let clip_x = x + music_w + top_gap;

    // Top-left: Vorssaint Music mini card
    canvas.fill_rounded_rect(x, y, music_w, top_h, 11.0 * scale, 11.0 * scale, card_bg);
    canvas.stroke_rounded_rect(
        x,
        y,
        music_w,
        top_h,
        11.0 * scale,
        11.0 * scale,
        hairline,
        card_border,
    );
    let m_art = 34.0 * scale;
    let m_art_y = y + (top_h - m_art) * 0.5;
    draw_album_art(
        canvas,
        x + 9.0 * scale,
        m_art_y,
        m_art,
        m_art,
        8.0 * scale,
        state.media.thumbnail_rgba.as_ref(),
        palette,
        scale,
    );
    let m_txt_x = x + 9.0 * scale + m_art + 9.0 * scale;
    let m_btn_sz = 30.0 * scale;
    let m_next_x = x + music_w - m_btn_sz - 8.0 * scale;
    let m_play_x = m_next_x - m_btn_sz - 4.0 * scale;
    let m_btn_y = y + (top_h - m_btn_sz) * 0.5;
    let m_txt_w = (m_play_x - m_txt_x - 6.0 * scale).max(20.0);

    let m_title = if state.media.has_session && !state.media.title.is_empty() {
        state.media.title.as_str()
    } else {
        "No Media"
    };
    let m_sub = if state.media.has_session && !state.media.artist.is_empty() {
        state.media.artist.as_str()
    } else {
        "Open Music"
    };
    canvas.draw_text(
        m_title,
        m_txt_x,
        y + 9.0 * scale,
        m_txt_w,
        17.0 * scale,
        font,
        11.0 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );
    canvas.draw_text(
        m_sub,
        m_txt_x,
        y + 26.0 * scale,
        m_txt_w,
        15.0 * scale,
        font,
        9.5 * scale,
        false,
        palette.text_muted,
        TextAlign::Left,
    );
    push_hit(
        hits,
        x,
        y,
        (m_play_x - x - 2.0 * scale).max(20.0),
        top_h,
        HitAction::SelectTab(IslandTab::Music),
    );

    for (bx, icon_id, action) in [
        (
            m_play_x,
            if state.media.is_playing {
                IconId::Pause
            } else {
                IconId::Play
            },
            HitAction::MediaPlayPause,
        ),
        (m_next_x, IconId::Next, HitAction::MediaNext),
    ] {
        let hov = is_hovered(hover_pos, bx, m_btn_y, m_btn_sz, m_btn_sz);
        let cx_b = bx + m_btn_sz * 0.5;
        let cy_b = m_btn_y + m_btn_sz * 0.5;
        let r_b = m_btn_sz * 0.5;
        canvas.fill_circle(
            cx_b,
            cy_b,
            r_b,
            Rgba::WHITE.with_alpha(if hov { 0.16 } else { 0.08 }),
        );
        canvas.stroke_circle(
            cx_b,
            cy_b,
            r_b - 0.5 * scale,
            1.0 * scale,
            Rgba::WHITE.with_alpha(if hov { 0.30 } else { 0.18 }),
        );
        icons::draw_icon(
            canvas,
            icon_id,
            cx_b,
            cy_b,
            13.0 * scale,
            palette.text_primary,
            1.5 * scale,
        );
        push_hit(hits, bx, m_btn_y, m_btn_sz, m_btn_sz, action);
    }

    // Top-right: Vorssaint Clipboard mini card
    let clip_hov = is_hovered(hover_pos, clip_x, y, clip_w, top_h);
    canvas.fill_rounded_rect(
        clip_x,
        y,
        clip_w,
        top_h,
        11.0 * scale,
        11.0 * scale,
        if clip_hov {
            Rgba::WHITE.with_alpha(0.08)
        } else {
            card_bg
        },
    );
    canvas.stroke_rounded_rect(
        clip_x,
        y,
        clip_w,
        top_h,
        11.0 * scale,
        11.0 * scale,
        hairline,
        card_border,
    );
    icons::draw_icon(
        canvas,
        IconId::Clipboard,
        clip_x + 17.0 * scale,
        y + 17.0 * scale,
        12.5 * scale,
        palette.text_secondary,
        1.5 * scale,
    );
    canvas.draw_text(
        "Clipboard",
        clip_x + 28.0 * scale,
        y + 8.0 * scale,
        clip_w - 36.0 * scale,
        16.0 * scale,
        font,
        10.5 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );
    let clip_preview = state
        .clipboard
        .first()
        .map(|c| c.preview.as_str())
        .unwrap_or("No copied items");
    canvas.draw_text(
        clip_preview,
        clip_x + 10.0 * scale,
        y + 27.0 * scale,
        clip_w - 20.0 * scale,
        16.0 * scale,
        font,
        9.6 * scale,
        false,
        palette.text_muted,
        TextAlign::Left,
    );
    push_hit(
        hits,
        clip_x,
        y,
        clip_w,
        top_h,
        if state.clipboard.is_empty() {
            HitAction::SelectTab(IslandTab::Clipboard)
        } else {
            HitAction::CopyClipboardItem(0)
        },
    );

    // Bottom: Vorssaint 6 clean circular-icon tiles in a single row with crisp labels underneath
    let grid_y = y + top_h + 10.0 * scale;
    let grid_h = (h - top_h - 10.0 * scale).max(56.0);
    let gap = 7.0 * scale;
    let cols = 6;
    let cell_w = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    let cell_h = grid_h;

    let color_swatch = state
        .color_picker_result
        .as_deref()
        .and_then(parse_hex_rgba);

    let tiles: [(IconId, &str, bool, Option<Rgba>, HitAction); 6] = [
        (
            IconId::Coffee,
            "Keep awake",
            state.keep_awake_active,
            None,
            HitAction::ToggleKeepAwake,
        ),
        (IconId::Scissors, "Snip", false, None, HitAction::TriggerSnip),
        (
            IconId::Eyedropper,
            "Color picker",
            false,
            color_swatch,
            HitAction::PickColor,
        ),
        (
            IconId::Moon,
            "Dark mode",
            false,
            None,
            HitAction::ToggleDarkMode,
        ),
        (
            if state.audio.mic_muted {
                IconId::MicMute
            } else {
                IconId::Mic
            },
            "Mic mute",
            state.audio.mic_muted,
            None,
            HitAction::ToggleMicMute,
        ),
        (IconId::Lock, "Lock", false, None, HitAction::LockScreen),
    ];

    for (idx, (icon_id, label, active, swatch, action)) in tiles.into_iter().enumerate() {
        let tx = x + idx as f32 * (cell_w + gap);
        let ty = grid_y;
        let hovered = is_hovered(hover_pos, tx, ty, cell_w, cell_h);

        let bg = if active {
            Rgba::WHITE.with_alpha(if hovered { 0.15 } else { 0.10 })
        } else if hovered {
            Rgba::WHITE.with_alpha(0.08)
        } else {
            Rgba::WHITE.with_alpha(0.04)
        };
        let border = if active {
            Rgba::WHITE.with_alpha(0.36)
        } else {
            Rgba::WHITE.with_alpha(0.08)
        };

        canvas.fill_rounded_rect(tx, ty, cell_w, cell_h, 12.0 * scale, 12.0 * scale, bg);
        canvas.stroke_rounded_rect(
            tx,
            ty,
            cell_w,
            cell_h,
            12.0 * scale,
            12.0 * scale,
            hairline,
            border,
        );

        let circle_r = (cell_h * 0.23).clamp(13.0 * scale, 18.0 * scale);
        let ccx = tx + cell_w * 0.5;
        let ccy = ty + cell_h * 0.38;
        canvas.fill_circle(
            ccx,
            ccy,
            circle_r,
            Rgba::WHITE.with_alpha(if active { 0.18 } else { 0.07 }),
        );
        icons::draw_icon(
            canvas,
            icon_id,
            ccx,
            ccy,
            circle_r * 0.95,
            if active || hovered {
                palette.text_primary
            } else {
                palette.text_secondary
            },
            1.5 * scale,
        );

        if let Some(sw) = swatch {
            canvas.fill_circle(tx + cell_w - 9.0 * scale, ty + 9.0 * scale, 4.0 * scale, sw);
            canvas.stroke_circle(
                tx + cell_w - 9.0 * scale,
                ty + 9.0 * scale,
                4.0 * scale,
                hairline,
                Rgba::WHITE.with_alpha(0.5),
            );
        }

        canvas.draw_text(
            label,
            tx + 3.0 * scale,
            ty + cell_h * 0.64,
            (cell_w - 6.0 * scale).max(16.0),
            cell_h * 0.30,
            font,
            10.2 * scale,
            active,
            if active || hovered {
                palette.text_primary
            } else {
                palette.text_secondary
            },
            TextAlign::Center,
        );

        push_hit(hits, tx, ty, cell_w, cell_h, action);
    }
}

// --- Tab 3: Notifications ---

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tab_notifications(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    state: &RenderSnapshot,
    palette: &SurfacePalette,
    font: &str,
    offset: usize,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let hairline = (0.75 * scale).max(0.5);
    let card_bg = Rgba::WHITE.with_alpha(0.045);
    let card_border = Rgba::WHITE.with_alpha(0.08);
    let hdr_h = 22.0 * scale;
    let count = state.notifications.len();
    canvas.draw_text(
        &format!("Notifications ({count})"),
        x,
        y,
        w * 0.5,
        hdr_h,
        font,
        11.5 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );

    if count > 4 {
        draw_icon_pill(
            canvas,
            x + w - 122.0 * scale,
            y,
            24.0 * scale,
            hdr_h,
            IconId::ChevronLeft,
            false,
            scale,
            palette,
            hover_pos,
            hits,
            HitAction::NotifPage(-1),
        );
        draw_icon_pill(
            canvas,
            x + w - 94.0 * scale,
            y,
            24.0 * scale,
            hdr_h,
            IconId::ChevronRight,
            false,
            scale,
            palette,
            hover_pos,
            hits,
            HitAction::NotifPage(1),
        );
    }

    if count > 0 {
        draw_small_pill(
            canvas,
            x + w - 64.0 * scale,
            y,
            64.0 * scale,
            hdr_h,
            "Clear All",
            false,
            scale,
            palette,
            font,
            hover_pos,
            hits,
            HitAction::ClearAllNotifications,
        );
    }

    let list_y = y + hdr_h + 6.0 * scale;
    let list_h = (h - hdr_h - 6.0 * scale).max(20.0);

    if state.notifications.is_empty() {
        canvas.draw_text(
            "All caught up — no notifications",
            x,
            list_y,
            w,
            list_h,
            font,
            11.5 * scale,
            false,
            palette.text_muted,
            TextAlign::Center,
        );
        return;
    }

    let row_gap = 5.0 * scale;
    let row_h = ((list_h - row_gap * 3.0) / 4.0).max(26.0 * scale);
    let start = offset.min(count.saturating_sub(1));

    for (slot, item) in state.notifications.iter().skip(start).take(4).enumerate() {
        let ry = list_y + slot as f32 * (row_h + row_gap);
        canvas.fill_rounded_rect(x, ry, w, row_h, 9.0 * scale, 9.0 * scale, card_bg);
        canvas.stroke_rounded_rect(x, ry, w, row_h, 9.0 * scale, 9.0 * scale, hairline, card_border);

        let kind_col = notice_kind_color(item.kind, palette);
        canvas.fill_circle(x + 11.0 * scale, ry + row_h * 0.5, 3.2 * scale, kind_col);

        let badge_w = 64.0 * scale;
        canvas.draw_text(
            &item.app,
            x + 20.0 * scale,
            ry,
            badge_w,
            row_h,
            font,
            9.8 * scale,
            true,
            kind_col,
            TextAlign::Left,
        );

        let body_x = x + 88.0 * scale;
        let body_w = (w - 156.0 * scale).max(40.0);
        let summary = if item.body.is_empty() {
            item.title.clone()
        } else {
            format!("{} — {}", item.title, item.body)
        };
        canvas.draw_text(
            &summary,
            body_x,
            ry,
            body_w,
            row_h,
            font,
            10.8 * scale,
            false,
            palette.text_primary,
            TextAlign::Left,
        );

        canvas.draw_text(
            &item.timestamp,
            x + w - 66.0 * scale,
            ry,
            38.0 * scale,
            row_h,
            font,
            9.5 * scale,
            false,
            palette.text_muted,
            TextAlign::Right,
        );

        let close_x = x + w - 24.0 * scale;
        let close_hov = is_hovered(hover_pos, close_x, ry + 3.0 * scale, 20.0 * scale, row_h - 6.0 * scale);
        if close_hov {
            canvas.fill_rounded_rect(
                close_x,
                ry + 3.0 * scale,
                20.0 * scale,
                row_h - 6.0 * scale,
                6.0 * scale,
                6.0 * scale,
                palette.danger.with_alpha(0.28),
            );
        }
        icons::draw_icon(
            canvas,
            IconId::Close,
            close_x + 10.0 * scale,
            ry + row_h * 0.5,
            10.0 * scale,
            if close_hov {
                palette.danger
            } else {
                palette.text_muted
            },
            1.5 * scale,
        );
        push_hit(
            hits,
            close_x,
            ry,
            22.0 * scale,
            row_h,
            HitAction::DismissNotification(item.id),
        );
    }
}

// --- Tab 4: Files Shelf + Send to Phone QR ---

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tab_files(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    state: &RenderSnapshot,
    palette: &SurfacePalette,
    font: &str,
    view: &LocalUiView<'_>,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let hairline = (0.75 * scale).max(0.5);
    let card_bg = Rgba::WHITE.with_alpha(0.045);
    let card_border = Rgba::WHITE.with_alpha(0.08);
    let hdr_h = 22.0 * scale;
    let count = state.shelf_files.len();
    canvas.draw_text(
        &format!("Files Shelf ({count})"),
        x,
        y,
        w * 0.45,
        hdr_h,
        font,
        11.5 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );

    let qr_btn_w = 112.0 * scale;
    let qr_btn_x = if count > 0 && !view.show_qr {
        x + w - qr_btn_w - 54.0 * scale
    } else {
        x + w - qr_btn_w
    };
    draw_icon_text_pill(
        canvas,
        qr_btn_x,
        y,
        qr_btn_w,
        hdr_h,
        if view.show_qr { IconId::Folder } else { IconId::Phone },
        if view.show_qr { "Back to Files" } else { "Send to Phone" },
        view.show_qr,
        scale,
        palette,
        font,
        hover_pos,
        hits,
        HitAction::ToggleSendToPhoneQr,
    );

    if count > 0 && !view.show_qr {
        draw_small_pill(
            canvas,
            x + w - 48.0 * scale,
            y,
            48.0 * scale,
            hdr_h,
            "Clear",
            false,
            scale,
            palette,
            font,
            hover_pos,
            hits,
            HitAction::ClearShelfFiles,
        );
    }

    let body_y = y + hdr_h + 7.0 * scale;
    let body_h = (h - hdr_h - 7.0 * scale).max(30.0);

    if view.show_qr {
        // Send to Phone QR View
        let qr_box = (body_h - 4.0 * scale).min(138.0 * scale);
        canvas.fill_rounded_rect(x, body_y, qr_box, qr_box, 10.0 * scale, 10.0 * scale, Rgba::WHITE);

        if let Some(matrix) = view.qr_matrix {
            draw_qr_matrix(canvas, x + 7.0 * scale, body_y + 7.0 * scale, qr_box - 14.0 * scale, matrix);
        } else {
            canvas.draw_text(
                "Starting\nLAN Server...",
                x + 6.0 * scale,
                body_y + 6.0 * scale,
                qr_box - 12.0 * scale,
                qr_box - 12.0 * scale,
                font,
                10.0 * scale,
                true,
                Rgba::BLACK,
                TextAlign::Center,
            );
        }

        let info_x = x + qr_box + 14.0 * scale;
        let info_w = (w - qr_box - 14.0 * scale).max(60.0);

        canvas.draw_text(
            "Local Wi-Fi Transfer",
            info_x,
            body_y + 2.0 * scale,
            info_w,
            20.0 * scale,
            font,
            13.0 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        canvas.draw_text_wrapped(
            "Scan QR on your phone (same Wi-Fi) to download parked files or upload photos & links straight to your PC.",
            info_x,
            body_y + 24.0 * scale,
            info_w,
            52.0 * scale,
            font,
            10.2 * scale,
            false,
            palette.text_secondary,
        );

        let url_str = state
            .send_to_phone_url
            .as_deref()
            .unwrap_or("Enable Send to Phone in Settings");
        let url_y = body_y + 82.0 * scale;
        let url_h = 26.0 * scale;
        let url_hov = is_hovered(hover_pos, info_x, url_y, info_w, url_h);
        canvas.fill_rounded_rect(
            info_x,
            url_y,
            info_w,
            url_h,
            8.0 * scale,
            8.0 * scale,
            if url_hov { palette.card_hover } else { palette.card },
        );
        canvas.stroke_rounded_rect(
            info_x,
            url_y,
            info_w,
            url_h,
            8.0 * scale,
            8.0 * scale,
            1.0 * scale,
            palette.accent.with_alpha(0.45),
        );
        canvas.draw_text(
            url_str,
            info_x + 8.0 * scale,
            url_y,
            info_w - 16.0 * scale,
            url_h,
            font,
            10.5 * scale,
            true,
            palette.accent,
            TextAlign::Center,
        );
        push_hit(hits, info_x, url_y, info_w, url_h, HitAction::CopySendToPhoneUrl);

        canvas.draw_text(
            &format!("{count} file(s) ready · Click URL to copy"),
            info_x,
            url_y + url_h + 5.0 * scale,
            info_w,
            16.0 * scale,
            font,
            9.5 * scale,
            false,
            palette.text_muted,
            TextAlign::Left,
        );
        return;
    }

    // Standard Files Shelf List + Drop Hint
    let hint_h = 24.0 * scale;
    let list_h = (body_h - hint_h - 6.0 * scale).max(20.0);

    if state.shelf_files.is_empty() {
        canvas.fill_rounded_rect(
            x,
            body_y,
            w,
            body_h,
            12.0 * scale,
            12.0 * scale,
            palette.card.with_alpha(palette.card.a * 0.6),
        );
        canvas.stroke_rounded_rect(
            x,
            body_y,
            w,
            body_h,
            12.0 * scale,
            12.0 * scale,
            1.2 * scale,
            palette.accent.with_alpha(0.35),
        );
        canvas.draw_text(
            "Drop files anywhere onto the Island to park them here",
            x + 12.0 * scale,
            body_y,
            w - 24.0 * scale,
            body_h,
            font,
            11.5 * scale,
            false,
            palette.text_secondary,
            TextAlign::Center,
        );
        return;
    }

    let row_gap = 4.0 * scale;
    let row_h = ((list_h - row_gap * 3.0) / 4.0).clamp(24.0 * scale, 32.0 * scale);
    for (idx, file) in state.shelf_files.iter().take(4).enumerate() {
        let ry = body_y + idx as f32 * (row_h + row_gap);
        let row_hov = is_hovered(hover_pos, x, ry, w - 50.0 * scale, row_h);
        canvas.fill_rounded_rect(
            x,
            ry,
            w,
            row_h,
            8.0 * scale,
            8.0 * scale,
            if row_hov { Rgba::WHITE.with_alpha(0.08) } else { card_bg },
        );
        canvas.stroke_rounded_rect(
            x,
            ry,
            w,
            row_h,
            8.0 * scale,
            8.0 * scale,
            hairline,
            card_border,
        );

        icons::draw_icon(
            canvas,
            if file.is_dir { IconId::Folder } else { IconId::Clipboard },
            x + 15.0 * scale,
            ry + row_h * 0.5,
            12.0 * scale,
            palette.text_secondary,
            1.5 * scale,
        );
        canvas.draw_text(
            &file.name,
            x + 28.0 * scale,
            ry,
            (w - 134.0 * scale).max(40.0),
            row_h,
            font,
            11.0 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        let sz = if file.is_dir {
            "Folder".to_string()
        } else {
            format_bytes(file.size_bytes)
        };
        canvas.draw_text(
            &sz,
            x + w - 102.0 * scale,
            ry,
            48.0 * scale,
            row_h,
            font,
            9.8 * scale,
            false,
            palette.text_muted,
            TextAlign::Right,
        );
        push_hit(hits, x, ry, w - 50.0 * scale, row_h, HitAction::OpenShelfFile(idx));

        // Reveal in Explorer button
        let exp_x = x + w - 48.0 * scale;
        icons::draw_icon(
            canvas,
            IconId::Folder,
            exp_x + 11.0 * scale,
            ry + row_h * 0.5,
            11.5 * scale,
            palette.text_secondary,
            1.5 * scale,
        );
        push_hit(hits, exp_x, ry, 22.0 * scale, row_h, HitAction::RevealShelfFile(idx));

        // Remove button
        let rm_x = x + w - 24.0 * scale;
        icons::draw_icon(
            canvas,
            IconId::Close,
            rm_x + 11.0 * scale,
            ry + row_h * 0.5,
            10.5 * scale,
            palette.danger.with_alpha(0.85),
            1.5 * scale,
        );
        push_hit(hits, rm_x, ry, 22.0 * scale, row_h, HitAction::RemoveShelfFile(idx));
    }

    // Bottom drop-zone hint
    let hy = body_y + list_h + 5.0 * scale;
    canvas.draw_text(
        "Drop more files here · Click to open · Right-click to reveal",
        x,
        hy,
        w,
        hint_h,
        font,
        9.5 * scale,
        false,
        palette.text_muted,
        TextAlign::Center,
    );
}

// --- Tab 5: Clipboard History ---

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tab_clipboard(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    state: &RenderSnapshot,
    palette: &SurfacePalette,
    font: &str,
    offset: usize,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let hairline = (0.75 * scale).max(0.5);
    let card_bg = Rgba::WHITE.with_alpha(0.045);
    let card_border = Rgba::WHITE.with_alpha(0.08);
    let hdr_h = 22.0 * scale;
    let count = state.clipboard.len();
    canvas.draw_text(
        &format!("Clipboard ({count})"),
        x,
        y,
        w * 0.5,
        hdr_h,
        font,
        11.5 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );

    if count > 4 {
        draw_icon_pill(
            canvas,
            x + w - 110.0 * scale,
            y,
            24.0 * scale,
            hdr_h,
            IconId::ChevronLeft,
            false,
            scale,
            palette,
            hover_pos,
            hits,
            HitAction::ClipPage(-1),
        );
        draw_icon_pill(
            canvas,
            x + w - 82.0 * scale,
            y,
            24.0 * scale,
            hdr_h,
            IconId::ChevronRight,
            false,
            scale,
            palette,
            hover_pos,
            hits,
            HitAction::ClipPage(1),
        );
    }

    if count > 0 {
        draw_small_pill(
            canvas,
            x + w - 52.0 * scale,
            y,
            52.0 * scale,
            hdr_h,
            "Clear",
            false,
            scale,
            palette,
            font,
            hover_pos,
            hits,
            HitAction::ClearClipboard,
        );
    }

    let list_y = y + hdr_h + 6.0 * scale;
    let list_h = (h - hdr_h - 6.0 * scale).max(20.0);

    if state.clipboard.is_empty() {
        canvas.draw_text(
            "Copy text, images, or #HEX colors to build history",
            x,
            list_y,
            w,
            list_h,
            font,
            11.5 * scale,
            false,
            palette.text_muted,
            TextAlign::Center,
        );
        return;
    }

    let row_gap = 5.0 * scale;
    let row_h = ((list_h - row_gap * 3.0) / 4.0).max(26.0 * scale);
    let start = offset.min(count.saturating_sub(1));

    for (slot, item) in state.clipboard.iter().skip(start).take(4).enumerate() {
        let abs_idx = start + slot;
        let ry = list_y + slot as f32 * (row_h + row_gap);
        let row_hov = is_hovered(hover_pos, x, ry, w - 28.0 * scale, row_h);
        canvas.fill_rounded_rect(
            x,
            ry,
            w,
            row_h,
            8.0 * scale,
            8.0 * scale,
            if row_hov { Rgba::WHITE.with_alpha(0.08) } else { card_bg },
        );
        canvas.stroke_rounded_rect(
            x,
            ry,
            w,
            row_h,
            8.0 * scale,
            8.0 * scale,
            hairline,
            card_border,
        );

        let mut tx = x + 10.0 * scale;
        if let Some((iw, ih, ref rgba)) = item.image_thumb_rgba {
            let max_th = (row_h - 8.0 * scale).max(16.0 * scale);
            let max_tw = (max_th * 1.5).min(48.0 * scale);
            let aspect = if ih > 0 { iw as f32 / ih as f32 } else { 1.0 };
            let (tw, th) = if aspect >= max_tw / max_th {
                (max_tw, (max_tw / aspect).max(10.0 * scale))
            } else {
                ((max_th * aspect).max(10.0 * scale), max_th)
            };
            let ty = ry + (row_h - th) * 0.5;
            let r = 4.0 * scale;
            canvas.draw_rgba_bitmap(rgba, iw, ih, tx, ty, tw, th, r);
            canvas.stroke_rounded_rect(
                tx,
                ty,
                tw,
                th,
                r,
                r,
                hairline,
                Rgba::WHITE.with_alpha(0.18),
            );
            tx += tw + 8.0 * scale;
        } else if let Some(sw_col) = item.color_hex.as_deref().and_then(parse_hex_rgba) {
            let sw = 14.0 * scale;
            let sy = ry + (row_h - sw) * 0.5;
            canvas.fill_rounded_rect(tx, sy, sw, sw, 4.0 * scale, 4.0 * scale, sw_col);
            canvas.stroke_rounded_rect(
                tx,
                sy,
                sw,
                sw,
                4.0 * scale,
                4.0 * scale,
                hairline,
                Rgba::WHITE.with_alpha(0.5),
            );
            tx += sw + 8.0 * scale;
        } else if item.is_file_list {
            icons::draw_icon(
                canvas,
                IconId::Folder,
                tx + 7.0 * scale,
                ry + row_h * 0.5,
                11.5 * scale,
                palette.text_secondary,
                1.5 * scale,
            );
            tx += 18.0 * scale;
        }

        let preview_w = (x + w - 74.0 * scale - tx).max(40.0);
        let label = if let Some((dw, dh)) = item.image_dims {
            format!("Image · {dw}×{dh}")
        } else {
            item.preview.clone()
        };
        canvas.draw_text(
            &label,
            tx,
            ry,
            preview_w,
            row_h,
            font,
            10.8 * scale,
            false,
            palette.text_primary,
            TextAlign::Left,
        );

        canvas.draw_text(
            &item.timestamp,
            x + w - 70.0 * scale,
            ry,
            38.0 * scale,
            row_h,
            font,
            9.5 * scale,
            false,
            palette.text_muted,
            TextAlign::Right,
        );

        push_hit(
            hits,
            x,
            ry,
            w - 28.0 * scale,
            row_h,
            HitAction::CopyClipboardItem(abs_idx),
        );

        // Pin star toggle
        let pin_x = x + w - 26.0 * scale;
        icons::draw_icon(
            canvas,
            if item.pinned { IconId::StarFilled } else { IconId::Star },
            pin_x + 12.0 * scale,
            ry + row_h * 0.5,
            11.5 * scale,
            if item.pinned {
                palette.warning
            } else {
                palette.text_muted
            },
            1.4 * scale,
        );
        push_hit(
            hits,
            pin_x,
            ry,
            26.0 * scale,
            row_h,
            HitAction::TogglePinClipboard(abs_idx),
        );
    }
}

// --- Tab 6: Timer / Pomodoro / Stopwatch ---

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tab_timer(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    state: &RenderSnapshot,
    palette: &SurfacePalette,
    font: &str,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    // Top mode selector
    let seg_h = 24.0 * scale;
    let modes = [
        (TimerMode::Pomodoro, "Pomodoro"),
        (TimerMode::Countdown, "Countdown"),
        (TimerMode::Stopwatch, "Stopwatch"),
    ];
    let seg_w = (w - 12.0 * scale) / 3.0;
    for (i, (mode, label)) in modes.into_iter().enumerate() {
        let sx = x + i as f32 * (seg_w + 6.0 * scale);
        draw_small_pill(
            canvas,
            sx,
            y,
            seg_w,
            seg_h,
            label,
            state.timer.mode == mode,
            scale,
            palette,
            font,
            hover_pos,
            hits,
            HitAction::TimerSetMode(mode),
        );
    }

    // Center large clock readout + progress bar
    let clock_y = y + seg_h + 10.0 * scale;
    let clock_str = state.timer.formatted_time();
    canvas.draw_text(
        &clock_str,
        x,
        clock_y,
        w,
        42.0 * scale,
        font,
        32.0 * scale,
        true,
        palette.text_primary,
        TextAlign::Center,
    );

    let sub_str = match state.timer.mode {
        TimerMode::Pomodoro => format!(
            "{} · {} session(s) completed",
            state.timer.pomodoro_phase.label(),
            state.timer.pomodoro_completed
        ),
        TimerMode::Countdown => {
            if state.timer.running {
                "Counting down...".to_string()
            } else {
                "Ready".to_string()
            }
        }
        TimerMode::Stopwatch => {
            if state.timer.running {
                "Running".to_string()
            } else {
                "Paused".to_string()
            }
        }
    };
    canvas.draw_text(
        &sub_str,
        x,
        clock_y + 42.0 * scale,
        w,
        16.0 * scale,
        font,
        10.2 * scale,
        false,
        palette.text_secondary,
        TextAlign::Center,
    );

    // Progress bar
    let prog_y = clock_y + 64.0 * scale;
    let prog_h = 6.0 * scale;
    let ratio = state.timer.progress_ratio();
    canvas.fill_rounded_rect(
        x + 24.0 * scale,
        prog_y,
        w - 48.0 * scale,
        prog_h,
        3.0 * scale,
        3.0 * scale,
        palette.card_hover,
    );
    if ratio > 0.005 {
        canvas.fill_rounded_rect(
            x + 24.0 * scale,
            prog_y,
            ((w - 48.0 * scale) * ratio).max(prog_h),
            prog_h,
            3.0 * scale,
            3.0 * scale,
            if state.timer.running {
                palette.success
            } else {
                palette.accent
            },
        );
    }

    // Bottom row: Start/Pause + Reset + Quick Presets (5m, 15m, 25m, 45m)
    let btn_h = 30.0 * scale;
    let btn_y = y + h - btn_h;

    draw_icon_text_pill(
        canvas,
        x,
        btn_y,
        88.0 * scale,
        btn_h,
        if state.timer.running { IconId::Pause } else { IconId::Play },
        if state.timer.running { "Pause" } else { "Start" },
        true,
        scale,
        palette,
        font,
        hover_pos,
        hits,
        HitAction::TimerToggle,
    );
    draw_small_pill(
        canvas,
        x + 94.0 * scale,
        btn_y,
        62.0 * scale,
        btn_h,
        "Reset",
        false,
        scale,
        palette,
        font,
        hover_pos,
        hits,
        HitAction::TimerReset,
    );

    let presets = [(5 * 60, "5m"), (15 * 60, "15m"), (25 * 60, "25m"), (45 * 60, "45m")];
    let pw = 46.0 * scale;
    let p_gap = 5.0 * scale;
    let start_px = x + w - (pw * 4.0 + p_gap * 3.0);
    for (i, (secs, lbl)) in presets.into_iter().enumerate() {
        let px = start_px + i as f32 * (pw + p_gap);
        draw_small_pill(
            canvas,
            px,
            btn_y,
            pw,
            btn_h,
            lbl,
            false,
            scale,
            palette,
            font,
            hover_pos,
            hits,
            HitAction::TimerPreset(secs),
        );
    }
}

// --- Tab 7: System (Overview + Processes + Ports) ---


pub(super) fn draw_album_art(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    thumb: Option<&(u32, u32, Vec<u8>)>,
    palette: &SurfacePalette,
    scale: f32,
) {
    let hairline = (0.75 * scale).max(0.5);
    if let Some((iw, ih, rgba)) = thumb {
        canvas.draw_rgba_bitmap(rgba, *iw, *ih, x, y, w, h, r);
        canvas.stroke_rounded_rect(x, y, w, h, r, r, hairline, Rgba::WHITE.with_alpha(0.14));
    } else {
        let top = Rgba::WHITE.with_alpha(0.12);
        let bot = Rgba::WHITE.with_alpha(0.04);
        canvas.fill_vertical_gradient_rounded_rect(x, y, w, h, r, top, bot);
        canvas.stroke_rounded_rect(x, y, w, h, r, r, hairline, Rgba::WHITE.with_alpha(0.10));
        icons::draw_icon(
            canvas,
            IconId::Music,
            x + w * 0.5,
            y + h * 0.5,
            (h * 0.44).clamp(11.0 * scale, 28.0 * scale),
            palette.text_secondary,
            1.5 * scale,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_visualizer(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    bars: &[f32],
    style: VisualizerStyle,
    palette: &SurfacePalette,
) {
    if bars.is_empty() || w <= 2.0 || h <= 2.0 {
        return;
    }
    let count = bars.len();
    let gap = 2.0 * scale;
    let bw = ((w - gap * (count as f32 - 1.0)) / count as f32).max(2.0 * scale);

    for (i, &lvl) in bars.iter().enumerate() {
        let norm = lvl.clamp(0.08, 1.0);
        let bx = x + i as f32 * (bw + gap);
        let col = palette
            .accent
            .lerp(Rgba::WHITE, (i as f32 / count as f32) * 0.28);

        match style {
            VisualizerStyle::Bars => {
                let bh = (h * norm).max(3.0 * scale);
                let by = y + (h - bh) * 0.5;
                canvas.fill_rounded_rect(bx, by, bw, bh, bw * 0.5, bw * 0.5, col);
            }
            VisualizerStyle::Pixels => {
                let seg_h = 2.6 * scale;
                let seg_gap = 1.6 * scale;
                let max_segs = ((h + seg_gap) / (seg_h + seg_gap)).floor().max(1.0) as usize;
                let lit = ((max_segs as f32 * norm).round() as usize).clamp(1, max_segs);
                for s in 0..lit {
                    let sy = y + h - (s as f32 + 1.0) * seg_h - s as f32 * seg_gap;
                    let seg_col = if s + 1 == max_segs {
                        Rgba::WHITE.with_alpha(0.92)
                    } else {
                        col
                    };
                    canvas.fill_rounded_rect(bx, sy, bw, seg_h, 1.0 * scale, 1.0 * scale, seg_col);
                }
            }
        }
    }
}


pub(super) fn draw_qr_matrix(canvas: &Canvas<'_>, x: f32, y: f32, size: f32, matrix: &[Vec<bool>]) {
    let n = matrix.len();
    if n == 0 || size <= 4.0 {
        return;
    }
    let cell = size / n as f32;
    for (row_idx, row) in matrix.iter().enumerate() {
        for (col_idx, &dark) in row.iter().enumerate() {
            if dark {
                canvas.fill_rect(
                    x + col_idx as f32 * cell,
                    y + row_idx as f32 * cell,
                    cell + 0.35,
                    cell + 0.35,
                    Rgba::BLACK,
                );
            }
        }
    }
}
