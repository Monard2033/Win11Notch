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

#[allow(clippy::too_many_arguments)]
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
    accent: Rgba,
    openness: f32,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let hairline = (0.75 * scale).max(0.5);
    let art_sz = (h * 0.44).clamp(54.0 * scale, 150.0 * scale);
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

    // Typographic hierarchy centered vertically beside album art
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

    let t_sz = (art_sz * 0.14).max(13.0 * scale);
    let a_sz = (art_sz * 0.09).max(10.8 * scale);
    let (tw, th) = canvas.measure_text(title, font, t_sz, true, info_w, t_sz * 3.0);
    let line_h = th.max(t_sz * 1.22);
    let title_h = if tw > info_w { line_h * 2.0 } else { line_h };
    let artist_h = (a_sz * 1.32).max(15.0 * scale);

    let has_chip = state.media.has_session && !state.media.source_app.is_empty();
    let chip_fs = (a_sz * 0.86).max(9.2 * scale);
    let chip_h = (chip_fs * 1.55).max(15.0 * scale);
    let gap1 = 2.5 * scale;
    let gap2 = if has_chip { 4.5 * scale } else { 0.0 };
    let total_info_h = title_h + gap1 + artist_h + gap2 + if has_chip { chip_h } else { 0.0 };
    let info_top = art_y + ((art_sz - total_info_h) * 0.5).max(0.0);

    canvas.draw_text_wrapped(
        title,
        info_x,
        info_top,
        info_w,
        title_h,
        font,
        t_sz,
        true,
        palette.text_primary,
    );
    let artist_y = info_top + title_h + gap1;
    canvas.draw_text(
        artist,
        info_x,
        artist_y,
        info_w,
        artist_h,
        font,
        a_sz,
        false,
        palette.text_muted,
        TextAlign::Left,
    );
    if has_chip {
        let app = state.media.source_app.as_str();
        let (app_tw, _) = canvas.measure_text(app, font, chip_fs, true, info_w, chip_h);
        let chip_pad_x = 7.0 * scale;
        let chip_w = (app_tw + chip_pad_x * 2.0).min(info_w);
        let chip_y = artist_y + artist_h + gap2;
        let chip_r = chip_h * 0.5;
        canvas.fill_rounded_rect(
            info_x,
            chip_y,
            chip_w,
            chip_h,
            chip_r,
            chip_r,
            accent.with_alpha(0.18),
        );
        canvas.draw_text(
            app,
            info_x,
            chip_y,
            chip_w,
            chip_h,
            font,
            chip_fs,
            true,
            accent.lerp(Rgba::WHITE, 0.4),
            TextAlign::Center,
        );
    }

    // Dot-matrix waveform scrubber with elapsed (0:05) on left and remaining (-1:05) on right
    let scrub_y = art_y + art_sz + 8.0 * scale;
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

    if openness >= 0.25 {
        // Build deterministic + live-reactive dot-matrix waveform samples (dense NotchPixel style)
        let mut wave_samples = [0.25f32; 64];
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
            accent.lerp(Rgba::WHITE, 0.35),
            Rgba::WHITE.with_alpha(0.32),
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

    // Compact centered volume slider at bottom
    let vol_h = 22.0 * scale;
    let vol_y = y + h - vol_h;

    // 3-tier Stage zone between scrubber and volume row
    let stage_y = scrub_y + scrub_h + 6.0 * scale;
    let stage_h = (vol_y - stage_y - 4.0 * scale).max(0.0);
    let (lyric, lyric_color) = if !state.media.lyrics.current_line.is_empty() {
        (
            state.media.lyrics.current_line.as_str(),
            palette.text_secondary,
        )
    } else if state.media.lyrics.loading {
        ("Fetching lyrics...", palette.text_muted)
    } else {
        ("", palette.text_muted)
    };

    if cfg.lyrics_enabled && openness >= 0.25 && !lyric.is_empty() && stage_h >= 14.0 * scale {
        let ls = (stage_h * 0.22).clamp(10.5 * scale, 18.0 * scale);
        canvas.draw_text(
            lyric,
            x + 8.0 * scale,
            stage_y,
            (w - 16.0 * scale).max(20.0),
            stage_h,
            font,
            ls,
            false,
            lyric_color,
            TextAlign::Center,
        );
    } else if openness >= 0.25 && stage_h >= 36.0 * scale && state.media.has_session {
        draw_stage_visualizer(
            canvas,
            x + 8.0 * scale,
            stage_y,
            (w - 16.0 * scale).max(20.0),
            stage_h,
            scale,
            &state.media.visualizer_bars,
            state.media.is_playing,
            accent.lerp(Rgba::WHITE, 0.25),
        );
    } else if stage_h >= 30.0 * scale {
        let icon_sz = (stage_h * 0.42).clamp(16.0 * scale, 32.0 * scale);
        icons::draw_icon(
            canvas,
            IconId::Music,
            x + w * 0.5,
            stage_y + stage_h * 0.5,
            icon_sz,
            palette.text_muted.with_alpha(0.55),
            1.6 * scale,
        );
    }

    let vol_w = (136.0 * scale).min(w);
    let vol_x = x + (w - vol_w) * 0.5;
    draw_volume_row(
        canvas,
        vol_x,
        vol_y,
        vol_w,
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

#[allow(clippy::too_many_arguments)]
fn draw_stage_visualizer(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    bars: &[f32],
    is_playing: bool,
    color: Rgba,
) {
    if w <= 8.0 || h <= 8.0 || bars.is_empty() {
        return;
    }
    const N: usize = 48;
    let base_y = y + h * 0.72;
    let max_up_h = (base_y - y - 2.0 * scale).max(6.0 * scale);
    let max_ref_h = (y + h - base_y - 2.0 * scale).max(2.0 * scale);
    let slot_w = w / N as f32;
    let bar_w = (slot_w * 0.56).clamp(1.5 * scale, 4.5 * scale);
    let last_idx = bars.len() - 1;

    for i in 0..N {
        let u = (i as f32 / (N - 1) as f32) * last_idx as f32;
        let idx0 = (u.floor() as usize).min(last_idx);
        let idx1 = (idx0 + 1).min(last_idx);
        let frac = u - idx0 as f32;
        let mu = (1.0 - (frac * std::f32::consts::PI).cos()) * 0.5;
        let amp = if is_playing {
            (bars[idx0] * (1.0 - mu) + bars[idx1] * mu).clamp(0.08, 1.0)
        } else {
            0.12
        };

        let bar_h = (amp * max_up_h).max(bar_w);
        let bar_x = x + i as f32 * slot_w + (slot_w - bar_w) * 0.5;
        canvas.draw_rounded_bar(
            bar_x,
            base_y - bar_h,
            bar_w,
            bar_h,
            color.with_alpha(0.75 + 0.25 * amp),
        );

        let ref_h = (bar_h * 0.34).min(max_ref_h).max(bar_w * 0.6);
        canvas.draw_rounded_bar(
            bar_x,
            base_y + 1.5 * scale,
            bar_w,
            ref_h,
            color.with_alpha(0.14 + 0.10 * amp),
        );
    }
}

// --- Tab 2: Controls (Samsung One UI 7 Style: Vertical Pills + 2x3 Tile Grid + Power Strip) ---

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
    let gap = 8.0 * scale;
    let footer_h = 30.0 * scale;
    let body_h = (h - footer_h - gap).max(90.0 * scale);

    // Left: Two tall One UI 7 vertical pill controls (CPU/Power telemetry pill + interactive Volume pill)
    let pill_w = (w * 0.135).clamp(46.0 * scale, 66.0 * scale);
    let pill_r = (pill_w * 0.44).min(24.0 * scale);
    let pills_total_w = pill_w * 2.0 + gap;

    // Pill 1: System / CPU Load vertical pill (clicking opens System tab)
    let cpu_ratio = (state.stats.cpu_percent / 100.0).clamp(0.0, 1.0);
    let cpu_x = x;
    let cpu_hov = is_hovered(hover_pos, cpu_x, y, pill_w, body_h);
    let pill_bg = Rgba::WHITE.with_alpha(if cpu_hov { 0.11 } else { 0.065 });
    let pill_border = Rgba::WHITE.with_alpha(0.11);
    canvas.fill_rounded_rect(cpu_x, y, pill_w, body_h, pill_r, pill_r, pill_bg);
    if cpu_ratio > 0.02 {
        let fill_h = (body_h * cpu_ratio).max(pill_r * 1.4).min(body_h);
        canvas.fill_rounded_rect(
            cpu_x,
            y + body_h - fill_h,
            pill_w,
            fill_h,
            pill_r,
            pill_r,
            palette.accent.with_alpha(0.75),
        );
    }
    canvas.stroke_rounded_rect(cpu_x, y, pill_w, body_h, pill_r, pill_r, hairline, pill_border);
    canvas.draw_text(
        &format!("{}%", state.stats.cpu_percent.round() as u32),
        cpu_x,
        y + 9.0 * scale,
        pill_w,
        16.0 * scale,
        font,
        10.5 * scale,
        true,
        palette.text_primary,
        TextAlign::Center,
    );
    icons::draw_icon(
        canvas,
        IconId::Cpu,
        cpu_x + pill_w * 0.5,
        y + body_h - 17.0 * scale,
        15.0 * scale,
        palette.text_primary,
        1.5 * scale,
    );
    push_hit(hits, cpu_x, y, pill_w, body_h, HitAction::SelectTab(IslandTab::System));

    // Pill 2: Interactive Vertical Master Volume pill
    let vol_x = x + pill_w + gap;
    let vol_ratio = if state.audio.master_muted {
        0.0
    } else {
        state.audio.master_volume.clamp(0.0, 1.0)
    };
    let vol_hov = is_hovered(hover_pos, vol_x, y, pill_w, body_h);
    canvas.fill_rounded_rect(
        vol_x,
        y,
        pill_w,
        body_h,
        pill_r,
        pill_r,
        Rgba::WHITE.with_alpha(if vol_hov { 0.11 } else { 0.065 }),
    );
    if vol_ratio > 0.02 {
        let fill_h = (body_h * vol_ratio).max(pill_r * 1.4).min(body_h);
        canvas.fill_rounded_rect(
            vol_x,
            y + body_h - fill_h,
            pill_w,
            fill_h,
            pill_r,
            pill_r,
            Rgba::WHITE.with_alpha(0.88),
        );
    }
    canvas.stroke_rounded_rect(vol_x, y, pill_w, body_h, pill_r, pill_r, hairline, pill_border);
    canvas.draw_text(
        &format!("{}%", (vol_ratio * 100.0).round() as u32),
        vol_x,
        y + 9.0 * scale,
        pill_w,
        16.0 * scale,
        font,
        10.5 * scale,
        true,
        if vol_ratio > 0.85 {
            Rgba::from_hex(0x111827)
        } else {
            palette.text_primary
        },
        TextAlign::Center,
    );
    icons::draw_icon(
        canvas,
        if state.audio.master_muted || vol_ratio <= 0.01 {
            IconId::VolumeMute
        } else {
            IconId::VolumeHigh
        },
        vol_x + pill_w * 0.5,
        y + body_h - 17.0 * scale,
        15.0 * scale,
        if vol_ratio > 0.18 {
            Rgba::from_hex(0x111827)
        } else {
            palette.text_primary
        },
        1.6 * scale,
    );
    push_hit(hits, vol_x, y, pill_w, body_h, HitAction::VerticalMasterVolumeBar);

    // Right: 2x3 One UI 7 rounded tile grid with circular colored icon badges + title + status
    let grid_x = x + pills_total_w + gap;
    let grid_w = (w - pills_total_w - gap).max(160.0 * scale);
    let cols = 3usize;
    let rows = 2usize;
    let tile_w = (grid_w - gap * (cols as f32 - 1.0)) / cols as f32;
    let tile_h = (body_h - gap * (rows as f32 - 1.0)) / rows as f32;
    let tile_r = 14.0 * scale;

    let bat_sub = if !state.stats.has_battery || state.stats.battery_charging {
        "Plugged in".to_string()
    } else {
        "On battery".to_string()
    };
    let bat_title = if state.stats.has_battery {
        format!("{}%", state.stats.battery_percent.round() as u32)
    } else {
        "AC Power".to_string()
    };

    let tiles: [(IconId, &str, String, bool, Rgba, HitAction); 6] = [
        (
            IconId::Coffee,
            "Keep awake",
            if state.keep_awake_active { "On".into() } else { "Off".into() },
            state.keep_awake_active,
            Rgba::from_hex(0x3B82F6),
            HitAction::ToggleKeepAwake,
        ),
        (
            IconId::Moon,
            "Dark mode",
            "Theme".into(),
            false,
            Rgba::from_hex(0x8B5CF6),
            HitAction::ToggleDarkMode,
        ),
        (
            if state.audio.mic_muted { IconId::MicMute } else { IconId::Mic },
            "Mic",
            if state.audio.mic_muted { "Muted".into() } else { "Live".into() },
            state.audio.mic_muted,
            Rgba::from_hex(0xEF4444),
            HitAction::ToggleMicMute,
        ),
        (
            if state.audio.master_muted { IconId::VolumeMute } else { IconId::VolumeHigh },
            "Sound",
            if state.audio.master_muted { "Muted".into() } else { "On".into() },
            !state.audio.master_muted,
            Rgba::from_hex(0x0EA5E9),
            HitAction::ToggleMasterMute,
        ),
        (
            IconId::Scissors,
            "Snip",
            "Capture".into(),
            false,
            Rgba::from_hex(0xF59E0B),
            HitAction::TriggerSnip,
        ),
        (
            IconId::Battery,
            &bat_title,
            bat_sub,
            !state.stats.has_battery || state.stats.battery_charging,
            Rgba::from_hex(0x22C55E),
            HitAction::SelectTab(IslandTab::System),
        ),
    ];

    for (idx, (icon_id, title, sub, active, badge_col, action)) in tiles.into_iter().enumerate() {
        let col_i = idx % cols;
        let row_i = idx / cols;
        let tx = grid_x + col_i as f32 * (tile_w + gap);
        let ty = y + row_i as f32 * (tile_h + gap);
        let hov = is_hovered(hover_pos, tx, ty, tile_w, tile_h);

        let t_bg = if active {
            badge_col.with_alpha(if hov { 0.24 } else { 0.18 })
        } else if hov {
            Rgba::WHITE.with_alpha(0.11)
        } else {
            Rgba::WHITE.with_alpha(0.065)
        };
        let t_border = if active {
            badge_col.with_alpha(0.38)
        } else {
            Rgba::WHITE.with_alpha(0.10)
        };

        canvas.fill_rounded_rect(tx, ty, tile_w, tile_h, tile_r, tile_r, t_bg);
        canvas.stroke_rounded_rect(tx, ty, tile_w, tile_h, tile_r, tile_r, hairline, t_border);

        let badge_d = (tile_h * 0.42).clamp(20.0 * scale, 28.0 * scale);
        let bx = tx + 9.0 * scale;
        let by = ty + 7.0 * scale;
        canvas.fill_circle(
            bx + badge_d * 0.5,
            by + badge_d * 0.5,
            badge_d * 0.5,
            if active {
                badge_col
            } else {
                Rgba::WHITE.with_alpha(0.14)
            },
        );
        icons::draw_icon(
            canvas,
            icon_id,
            bx + badge_d * 0.5,
            by + badge_d * 0.5,
            badge_d * 0.54,
            Rgba::WHITE,
            1.4 * scale,
        );

        let text_x = tx + 9.0 * scale;
        let text_w = (tile_w - 16.0 * scale).max(20.0);
        let title_y = by + badge_d + 2.0 * scale;
        canvas.draw_text(
            title,
            text_x,
            title_y,
            text_w,
            14.0 * scale,
            font,
            10.4 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        canvas.draw_text(
            &sub,
            text_x,
            title_y + 12.0 * scale,
            text_w,
            13.0 * scale,
            font,
            9.2 * scale,
            false,
            palette.text_secondary,
            TextAlign::Left,
        );

        push_hit(hits, tx, ty, tile_w, tile_h, action);
    }

    // Bottom: Full-width One UI 7 Power Profile segmented pill (Battery | Balanced | Performance)
    let bar_y = y + body_h + gap;
    let bar_r = footer_h * 0.5;
    canvas.fill_rounded_rect(x, bar_y, w, footer_h, bar_r, bar_r, Rgba::WHITE.with_alpha(0.065));
    canvas.stroke_rounded_rect(x, bar_y, w, footer_h, bar_r, bar_r, hairline, Rgba::WHITE.with_alpha(0.10));

    let segs = [
        ("Battery", HitAction::SetPowerPlan(0)),
        ("Balanced", HitAction::SetPowerPlan(1)),
        ("Performance", HitAction::SetPowerPlan(2)),
    ];
    let pad = 3.0 * scale;
    let seg_w = (w - pad * 2.0) / 3.0;
    for (i, (label, act)) in segs.into_iter().enumerate() {
        let sx = x + pad + i as f32 * seg_w;
        let sy = bar_y + pad;
        let sh = footer_h - pad * 2.0;
        let hov = is_hovered(hover_pos, sx, sy, seg_w, sh);
        if hov || i == 1 {
            canvas.fill_rounded_rect(
                sx,
                sy,
                seg_w,
                sh,
                sh * 0.5,
                sh * 0.5,
                Rgba::WHITE.with_alpha(if hov { 0.18 } else { 0.11 }),
            );
        }
        canvas.draw_text(
            label,
            sx,
            sy,
            seg_w,
            sh,
            font,
            10.2 * scale,
            i == 1,
            palette.text_primary,
            TextAlign::Center,
        );
        push_hit(hits, sx, sy, seg_w, sh, act);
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
        let row_click_w = (w - 26.0 * scale).max(20.0);
        let row_hov = is_hovered(hover_pos, x, ry, row_click_w, row_h);
        canvas.fill_rounded_rect(
            x,
            ry,
            w,
            row_h,
            9.0 * scale,
            9.0 * scale,
            if row_hov {
                Rgba::WHITE.with_alpha(0.085)
            } else {
                card_bg
            },
        );
        canvas.stroke_rounded_rect(x, ry, w, row_h, 9.0 * scale, 9.0 * scale, hairline, card_border);
        push_hit(
            hits,
            x,
            ry,
            row_click_w,
            row_h,
            HitAction::OpenNotificationApp(item.app.clone()),
        );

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
        if *iw != *ih && *iw > 0 && *ih > 0 && (w - h).abs() < 2.0 {
            // Center-crop ("cover" 1:1) non-square video/album thumbnails so they never stretch
            let side = (*iw).min(*ih);
            let ox = (*iw - side) / 2;
            let oy = (*ih - side) / 2;
            let mut cropped = Vec::with_capacity((side * side * 4) as usize);
            let row_bytes = (side * 4) as usize;
            let src_stride = (*iw * 4) as usize;
            for r_idx in 0..side as usize {
                let start = (oy as usize + r_idx) * src_stride + (ox as usize) * 4;
                if start + row_bytes <= rgba.len() {
                    cropped.extend_from_slice(&rgba[start..start + row_bytes]);
                }
            }
            canvas.draw_rgba_bitmap(&cropped, side, side, x, y, w, h, r);
        } else {
            canvas.draw_rgba_bitmap(rgba, *iw, *ih, x, y, w, h, r);
        }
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
