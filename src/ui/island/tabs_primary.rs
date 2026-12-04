use crate::config::{
    AppConfig, ClipboardViewMode, MusicBackgroundStyle, MusicProgressStyle, VisualizerStyle,
};
use crate::state::{ClipboardItem, IslandTab, TimerMode};
use crate::theme::{Rgba, SurfacePalette};
use crate::ui::icons::{self, IconId};
use crate::win32::d2d::{Canvas, TextAlign};

use super::tabs_secondary::{
    draw_icon_pill, draw_icon_text_pill, draw_list_scrollbar, draw_small_pill, draw_volume_row,
};
use super::{
    format_bytes, format_mmss, is_hovered, notice_kind_color, parse_hex_rgba, push_hit,
    ClipboardFilter, HitAction, HitRegion, LocalUiView, RenderSnapshot,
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
    view: &LocalUiView<'_>,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let openness = view.openness;
    let phase = view.pulse_phase;
    let hairline = (0.75 * scale).max(0.5);

    if view.show_lyrics && cfg.lyrics_enabled && state.media.has_session {
        render_music_lyrics_panel(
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
            accent,
            openness,
            phase,
            view.lyric_scroll_pos,
            hover_pos,
            hits,
        );
        return;
    }

    let has_lyrics_content = cfg.lyrics_enabled
        && (!state.media.lyrics.lines.is_empty()
            || state.media.lyrics.loading
            || state.media.lyrics.plain_text.is_some()
            || !state.media.lyrics.current_line.is_empty());
    let art_sz = if has_lyrics_content {
        (h * 0.35).clamp(48.0 * scale, 120.0 * scale)
    } else {
        (h * 0.44).clamp(54.0 * scale, 150.0 * scale)
    };
    let art_y = y + 3.0 * scale;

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
    let scrub_y = art_y + art_sz + (if has_lyrics_content { 4.0 } else { 8.0 }) * scale;
    let scrub_h = if has_lyrics_content {
        22.0 * scale
    } else {
        26.0 * scale
    };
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
        draw_music_progress_bar(
            canvas,
            wave_x,
            scrub_y + 3.0 * scale,
            wave_w,
            scrub_h - 6.0 * scale,
            scale,
            cfg.music_progress_style,
            state.media.progress_ratio(),
            state.media.is_playing,
            phase,
            title,
            artist,
            &state.media.visualizer_bars,
            accent.lerp(Rgba::WHITE, 0.35),
            Rgba::WHITE.with_alpha(0.30),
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

    // Bottom bar: [Lyrics] on left, centered Volume slider, [Background] on right
    let vol_h = 22.0 * scale;
    let vol_y = y + h - vol_h;

    // Smooth Spotify/NotchPixel rolling lyrics (no container box -> more horizontal room + soft glow on active line)
    let stage_y = scrub_y + scrub_h + 3.0 * scale;
    let stage_h = (vol_y - stage_y - 3.0 * scale).max(0.0);

    if cfg.lyrics_enabled && openness >= 0.25 && stage_h >= 14.0 * scale && has_lyrics_content {
        let inner_x = x + 4.0 * scale;
        let inner_w = (w - 8.0 * scale).max(20.0);

        if state.media.lyrics.loading {
            canvas.draw_text(
                "Searching lyrics on LRCLIB...",
                inner_x,
                stage_y,
                inner_w,
                stage_h,
                font,
                11.0 * scale,
                false,
                palette.text_muted,
                TextAlign::Center,
            );
        } else if !state.media.lyrics.lines.is_empty() {
            draw_rolling_lyrics(
                canvas,
                inner_x,
                stage_y,
                inner_w,
                stage_h,
                scale,
                font,
                &state.media.lyrics.lines,
                view.lyric_scroll_pos,
                accent,
                palette,
                false,
            );
        } else if let Some(ref plain) = state.media.lyrics.plain_text {
            let line = plain
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("");
            canvas.draw_text(
                line,
                inner_x,
                stage_y,
                inner_w,
                stage_h,
                font,
                11.5 * scale,
                true,
                palette.text_primary,
                TextAlign::Center,
            );
        } else if !state.media.lyrics.current_line.is_empty() {
            canvas.draw_text(
                &state.media.lyrics.current_line,
                inner_x,
                stage_y,
                inner_w,
                stage_h,
                font,
                11.5 * scale,
                true,
                palette.text_primary,
                TextAlign::Center,
            );
        }
    } else if openness >= 0.25 && stage_h >= 24.0 * scale && state.media.has_session {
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
    } else if stage_h >= 24.0 * scale {
        let icon_sz = (stage_h * 0.46).clamp(14.0 * scale, 28.0 * scale);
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

    draw_icon_pill(
        canvas,
        x,
        vol_y,
        24.0 * scale,
        vol_h,
        IconId::Lyrics,
        cfg.lyrics_enabled,
        scale,
        palette,
        hover_pos,
        hits,
        HitAction::ToggleLyrics,
    );

    let vol_w = (136.0 * scale).min((w - 64.0 * scale).max(60.0));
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

    draw_icon_pill(
        canvas,
        x + w - 24.0 * scale,
        vol_y,
        24.0 * scale,
        vol_h,
        IconId::Palette,
        cfg.music_background == MusicBackgroundStyle::AlbumColours,
        scale,
        palette,
        hover_pos,
        hits,
        HitAction::ToggleMusicBackground,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_music_lyrics_panel(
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
    phase: f32,
    lyric_scroll_pos: f32,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    // Compact top header: mini cover + title/artist + Play/Pause + Close Lyrics
    let hdr_h = 30.0 * scale;
    let art_sz = 26.0 * scale;
    draw_album_art(
        canvas,
        x,
        y + 2.0 * scale,
        art_sz,
        art_sz,
        6.0 * scale,
        state.media.thumbnail_rgba.as_ref(),
        palette,
        scale,
    );
    let title = if state.media.title.is_empty() {
        "Now Playing"
    } else {
        state.media.title.as_str()
    };
    let artist = state.media.artist.as_str();
    let info_x = x + art_sz + 8.0 * scale;
    let right_ctrl_w = 56.0 * scale;
    let info_w = (w - art_sz - right_ctrl_w - 14.0 * scale).max(40.0);
    canvas.draw_text(
        title,
        info_x,
        y,
        info_w,
        16.0 * scale,
        font,
        11.2 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );
    if !artist.is_empty() {
        canvas.draw_text(
            artist,
            info_x,
            y + 15.0 * scale,
            info_w,
            14.0 * scale,
            font,
            9.6 * scale,
            false,
            palette.text_secondary,
            TextAlign::Left,
        );
    }

    draw_icon_pill(
        canvas,
        x + w - 52.0 * scale,
        y + 3.0 * scale,
        24.0 * scale,
        24.0 * scale,
        if state.media.is_playing {
            IconId::Pause
        } else {
            IconId::Play
        },
        false,
        scale,
        palette,
        hover_pos,
        hits,
        HitAction::MediaPlayPause,
    );
    draw_icon_pill(
        canvas,
        x + w - 24.0 * scale,
        y + 3.0 * scale,
        24.0 * scale,
        24.0 * scale,
        IconId::Close,
        false,
        scale,
        palette,
        hover_pos,
        hits,
        HitAction::ToggleLyrics,
    );

    // Middle smooth Spotify-style rolling lyrics view (containerless, full width)
    let scrub_h = 22.0 * scale;
    let scrub_y = y + h - scrub_h;
    let lyr_y = y + hdr_h + 6.0 * scale;
    let lyr_h = (scrub_y - lyr_y - 6.0 * scale).max(20.0);
    let inner_x = x + 6.0 * scale;
    let inner_w = (w - 12.0 * scale).max(20.0);

    let lines = &state.media.lyrics.lines;
    if state.media.lyrics.loading {
        canvas.draw_text(
            "Searching lyrics on LRCLIB...",
            inner_x,
            lyr_y,
            inner_w,
            lyr_h,
            font,
            11.5 * scale,
            false,
            palette.text_muted,
            TextAlign::Center,
        );
    } else if !lines.is_empty() {
        draw_rolling_lyrics(
            canvas,
            inner_x,
            lyr_y,
            inner_w,
            lyr_h,
            scale,
            font,
            lines,
            lyric_scroll_pos,
            accent,
            palette,
            true,
        );
    } else if let Some(ref plain) = state.media.lyrics.plain_text {
        canvas.draw_text_wrapped(
            plain,
            inner_x,
            lyr_y + 4.0 * scale,
            inner_w,
            (lyr_h - 8.0 * scale).max(12.0),
            font,
            10.8 * scale,
            false,
            palette.text_secondary,
        );
    } else {
        canvas.draw_text(
            "No synced lyrics found for this track",
            inner_x,
            lyr_y,
            inner_w,
            lyr_h,
            font,
            11.2 * scale,
            false,
            palette.text_muted,
            TextAlign::Center,
        );
    }

    // Bottom progress bar inside lyrics panel
    let time_w = 34.0 * scale;
    let wave_x = x + time_w + 6.0 * scale;
    let wave_w = (w - time_w * 2.0 - 12.0 * scale).max(40.0);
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
        9.5 * scale,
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
        9.5 * scale,
        false,
        palette.text_muted,
        TextAlign::Right,
    );
    if openness >= 0.25 {
        draw_music_progress_bar(
            canvas,
            wave_x,
            scrub_y + 2.0 * scale,
            wave_w,
            scrub_h - 4.0 * scale,
            scale,
            cfg.music_progress_style,
            state.media.progress_ratio(),
            state.media.is_playing,
            phase,
            title,
            artist,
            &state.media.visualizer_bars,
            accent.lerp(Rgba::WHITE, 0.35),
            Rgba::WHITE.with_alpha(0.30),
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
}

#[allow(clippy::too_many_arguments)]
fn draw_rolling_lyrics(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    font: &str,
    lines: &[(f64, String)],
    scroll_pos: f32,
    accent: Rgba,
    palette: &SurfacePalette,
    expanded_panel: bool,
) {
    let display_lines: Vec<&str> = lines
        .iter()
        .map(|(_, t)| t.trim())
        .filter(|t| !t.is_empty())
        .collect();
    if display_lines.is_empty() {
        return;
    }

    let scroll = scroll_pos.clamp(0.0, (display_lines.len() - 1) as f32);
    let pitch = if expanded_panel {
        (h / 4.2).clamp(20.0 * scale, 30.0 * scale)
    } else {
        (h / 3.0).clamp(16.0 * scale, 24.0 * scale)
    };
    let center_y = if expanded_panel {
        y + h * 0.36
    } else {
        y + h * 0.5
    };
    let muted_fs = if expanded_panel {
        10.8 * scale
    } else {
        (pitch * 0.48).clamp(8.8 * scale, 10.6 * scale)
    };
    let active_fs = if expanded_panel {
        13.6 * scale
    } else {
        (pitch * 0.62).clamp(11.4 * scale, 13.8 * scale)
    };

    let min_i = (scroll.floor() as isize - 2).max(0) as usize;
    let max_i = ((scroll.ceil() as isize + if expanded_panel { 4 } else { 2 })
        .min((display_lines.len() - 1) as isize)) as usize;

    canvas.push_clip(x, y, w, h);

    // Subtle soft glow behind the active center lyric position
    let glow_tint = accent.lerp(Rgba::WHITE, 0.38);
    canvas.fill_radial_glow(
        x + w * 0.5,
        center_y,
        w * 0.42,
        pitch * 0.85,
        glow_tint.with_alpha(0.20),
        Rgba::TRANSPARENT,
    );

    for idx in min_i..=max_i {
        let rel = idx as f32 - scroll;
        let cy = center_y + rel * pitch;
        let row_top = cy - pitch * 0.5;
        if row_top + pitch < y || row_top > y + h {
            continue;
        }

        let dist = rel.abs();
        let focus = (1.0 - dist).clamp(0.0, 1.0);
        let focus_smooth = focus * focus * (3.0 - 2.0 * focus);

        // Soft fade-out as lines approach the top or bottom boundary
        let top_fade = ((cy - y) / (pitch * 0.72)).clamp(0.0, 1.0);
        let bot_fade = (((y + h) - cy) / (pitch * 0.72)).clamp(0.0, 1.0);
        let edge_fade = top_fade.min(bot_fade);
        if edge_fade <= 0.02 {
            continue;
        }

        let font_sz = muted_fs + (active_fs - muted_fs) * focus_smooth;
        let base_alpha = 0.40 + (1.0 - 0.40) * focus_smooth;
        let alpha = (base_alpha * edge_fade).clamp(0.0, 1.0);
        let is_bold = focus_smooth > 0.45;
        let text_col = palette
            .text_secondary
            .lerp(palette.text_primary, focus_smooth)
            .with_alpha(alpha);

        // Subtle luminous halo on the currently active lyric line
        if focus_smooth > 0.35 {
            canvas.draw_text(
                display_lines[idx],
                x,
                row_top + 0.6 * scale,
                w,
                pitch,
                font,
                font_sz,
                is_bold,
                glow_tint.with_alpha(0.24 * focus_smooth * edge_fade),
                TextAlign::Center,
            );
        }

        canvas.draw_text(
            display_lines[idx],
            x,
            row_top,
            w,
            pitch,
            font,
            font_sz,
            is_bold,
            text_col,
            TextAlign::Center,
        );
    }

    canvas.pop_clip();
}

#[inline]
fn wave_envelope(t: f32) -> f32 {
    (t * std::f32::consts::PI).sin().max(0.0).sqrt()
}

/// Non-negative `0.0..=1.0` organic wave height used for Samsung One UI style layered progress ribbons.
#[inline]
fn oneui_wave_height(t: f32, u: f32, phase: f32, secondary: bool) -> f32 {
    let env = wave_envelope(t);
    let (h1, h2) = if secondary {
        let a = 0.5 + 0.5 * (u * 1.10 - phase * 0.78 + 0.85).sin();
        let b = 0.5 + 0.5 * (u * 2.15 + phase * 0.52 + 2.10).sin();
        (a, b)
    } else {
        let a = 0.5 + 0.5 * (u * 1.25 - phase * 0.95).sin();
        let b = 0.5 + 0.5 * (u * 2.45 + phase * 0.60 + 1.05).sin();
        (a, b)
    };
    let lobe = (0.64 * h1 + 0.36 * h2).clamp(0.0, 1.0);
    (env * (0.28 + 0.72 * lobe)).clamp(0.0, 1.0)
}

#[allow(clippy::too_many_arguments)]
fn draw_music_progress_bar(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    style: MusicProgressStyle,
    progress: f32,
    is_playing: bool,
    phase: f32,
    title: &str,
    artist: &str,
    viz_bars: &[f32],
    active_col: Rgba,
    inactive_col: Rgba,
) {
    let p = progress.clamp(0.0, 1.0);
    let cy = y + h * 0.5;
    let px = x + w * p;

    match style {
        MusicProgressStyle::YouTube => {
            let track_h = (3.0 * scale).max(2.2);
            let base_y = cy + 1.2 * scale;
            let yt_red = Rgba::from_rgb_u8(255, 42, 72);
            let yt_coral_front = Rgba::from_rgb_u8(255, 76, 98).with_alpha(0.76);
            let yt_pink_back = Rgba::from_rgb_u8(255, 132, 148).with_alpha(0.50);
            let yt_grey_track = Rgba::from_rgb_u8(168, 174, 186).with_alpha(0.38);

            // Remaining/unplayed grey pill track
            if p < 0.996 {
                let rem_x = px.max(x);
                let rem_w = (x + w - rem_x).max(track_h);
                canvas.draw_rounded_bar(rem_x, base_y - track_h * 0.5, rem_w, track_h, yt_grey_track);
            }

            // Played One UI 9 layered coral-red wave ribbon rising smoothly above the baseline
            let played_w = (px - x).max(0.0);
            if p > 0.002 && played_w > 0.5 {
                let fill_w = played_w.max(track_h).min(w);
                if is_playing && fill_w > 12.0 * scale {
                    let width_gain = (fill_w / (32.0 * scale)).clamp(0.0, 1.0);
                    let viz_energy = if viz_bars.is_empty() {
                        0.72
                    } else {
                        let sum: f32 = viz_bars.iter().take(6).copied().sum();
                        (0.58 + 0.42 * (sum / viz_bars.len().min(6) as f32)).clamp(0.45, 1.0)
                    };
                    let max_amp = ((base_y - y) + 1.5 * scale)
                        .clamp(5.0 * scale, 10.5 * scale)
                        * width_gain
                        * viz_energy;
                    let steps = ((fill_w / (2.5 * scale)).ceil() as usize).clamp(12, 96);
                    let freq_scale = 24.0 * scale.max(0.8);

                    let mut back_pts = Vec::with_capacity(steps + 3);
                    let mut front_pts = Vec::with_capacity(steps + 3);
                    back_pts.push((x, base_y));
                    front_pts.push((x, base_y));
                    for i in 0..=steps {
                        let t = i as f32 / steps as f32;
                        let sx = x + fill_w * t;
                        let u = (sx - x) / freq_scale;
                        let dy_back = oneui_wave_height(t, u, phase, true) * max_amp;
                        let dy_front = oneui_wave_height(t, u, phase, false) * (max_amp * 0.74);
                        back_pts.push((sx, base_y - dy_back));
                        front_pts.push((sx, base_y - dy_front));
                    }
                    back_pts.push((x + fill_w, base_y));
                    front_pts.push((x + fill_w, base_y));

                    canvas.fill_polygon(&back_pts, yt_pink_back);
                    canvas.fill_polygon(&front_pts, yt_coral_front);
                }

                // Crisp solid One UI / YouTube red baseline bar
                canvas.draw_rounded_bar(x, base_y - track_h * 0.5, fill_w, track_h, yt_red);
            }

            // One UI 9 thumb: white outer ring with solid red center dot
            canvas.fill_circle(px, base_y, 6.2 * scale, Rgba::BLACK.with_alpha(0.38));
            canvas.fill_circle(px, base_y, 5.3 * scale, Rgba::WHITE);
            canvas.fill_circle(px, base_y, 3.2 * scale, yt_red);
        }
        MusicProgressStyle::SongShape => {
            let mut wave_samples = [0.25f32; 64];
            let mut seed: u32 = 0x9E37_79B9;
            for b in title.bytes().chain(artist.bytes()) {
                seed = seed.wrapping_mul(1664525).wrapping_add(b as u32 + 1013904223);
            }
            for (i, s) in wave_samples.iter_mut().enumerate() {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let base = 0.22 + ((seed >> 16) & 0xFF) as f32 / 255.0 * 0.68;
                let live = if is_playing {
                    let v_idx = i % viz_bars.len().max(1);
                    viz_bars[v_idx].clamp(0.1, 1.0) * 0.35
                } else {
                    0.0
                };
                *s = (base * 0.78 + live).clamp(0.14, 1.0);
            }
            canvas.draw_dot_waveform_scrubber(x, y, w, h, p, &wave_samples, active_col, inactive_col);
        }
        MusicProgressStyle::Simple => {
            let track_h = (2.6 * scale).max(2.0);
            canvas.draw_rounded_bar(x, cy - track_h * 0.5, w, track_h, inactive_col);
            if p > 0.005 {
                canvas.draw_rounded_bar(x, cy - track_h * 0.5, (w * p).max(track_h), track_h, active_col);
            }
            canvas.fill_circle(px, cy, 4.6 * scale, Rgba::WHITE);
        }
        MusicProgressStyle::Wave => {
            let track_h = (2.2 * scale).max(1.5);
            if p < 0.995 {
                canvas.draw_rounded_bar(
                    px,
                    cy - track_h * 0.5,
                    (x + w - px).max(1.0),
                    track_h,
                    inactive_col,
                );
            }
            let played_w = (px - x).max(0.0);
            if played_w > 2.0 {
                let amp = if is_playing {
                    (h * 0.28).clamp(2.2 * scale, 5.0 * scale)
                } else {
                    0.0
                };
                let steps = ((played_w / (3.0 * scale)).ceil() as usize).clamp(4, 96);
                let mut pts = Vec::with_capacity(steps + 1);
                for i in 0..=steps {
                    let t = i as f32 / steps as f32;
                    let sx = x + played_w * t;
                    let envelope = wave_envelope(t);
                    let sy = cy + ((sx - x) * 0.14 / scale.max(0.8) - phase * 1.6).sin() * amp * envelope;
                    pts.push((sx, sy));
                }
                canvas.stroke_polyline(&pts, (2.2 * scale).max(1.6), active_col, false);
            }
            canvas.fill_circle(px, cy, 4.2 * scale, active_col.with_alpha(0.35));
            canvas.fill_circle(px, cy, 2.8 * scale, Rgba::WHITE);
        }
        MusicProgressStyle::Pixels => {
            let sq = (3.4 * scale).max(2.5);
            let step = sq * 1.65;
            let count = ((w / step).floor() as usize).max(6);
            for i in 0..count {
                let cx = x + (i as f32 + 0.5) * (w / count as f32);
                let t = (i as f32 + 0.5) / count as f32;
                let shimmer = if is_playing {
                    0.55 + 0.45 * (phase * 1.8 + i as f32 * 0.65).sin()
                } else {
                    0.85
                };
                let col = if t <= p {
                    active_col.with_alpha((0.55 + 0.45 * shimmer).clamp(0.4, 1.0))
                } else {
                    inactive_col.with_alpha(0.38)
                };
                let sz = if t <= p { sq * (0.82 + 0.25 * shimmer) } else { sq * 0.72 };
                canvas.fill_rounded_rect(
                    cx - sz * 0.5,
                    cy - sz * 0.5,
                    sz,
                    sz,
                    1.0 * scale,
                    1.0 * scale,
                    col,
                );
            }
            canvas.fill_rounded_rect(
                px - 4.0 * scale,
                cy - 4.0 * scale,
                8.0 * scale,
                8.0 * scale,
                2.0 * scale,
                2.0 * scale,
                Rgba::WHITE,
            );
        }
        MusicProgressStyle::Comet => {
            let track_h = (1.8 * scale).max(1.4);
            canvas.draw_rounded_bar(x, cy - track_h * 0.5, w, track_h, inactive_col.with_alpha(0.45));
            let played_w = (px - x).max(0.0);
            if played_w > 2.0 {
                // Tapered glowing comet tail
                for seg in 0..10 {
                    let t0 = seg as f32 / 10.0;
                    let t1 = (seg + 1) as f32 / 10.0;
                    let sx = x + played_w * t0;
                    let sw = played_w * (t1 - t0) + 1.0;
                    let sh = track_h * (0.7 + 1.15 * t1);
                    canvas.draw_rounded_bar(
                        sx,
                        cy - sh * 0.5,
                        sw,
                        sh,
                        active_col.with_alpha(0.25 + 0.75 * t1),
                    );
                }
                if is_playing {
                    // Trailing sparks shedding behind the comet head
                    for s_idx in 1..=4 {
                        let d = ((phase * 14.0 + s_idx as f32 * 5.3) % 24.0) * scale;
                        let sx = (px - d).max(x);
                        let sy = cy + ((phase * 3.1 + s_idx as f32 * 1.9).sin()) * 3.2 * scale;
                        let a = (1.0 - d / (24.0 * scale)).clamp(0.0, 1.0);
                        canvas.fill_circle(sx, sy, (1.5 * scale) * a, Rgba::WHITE.with_alpha(0.85 * a));
                    }
                }
            }
            let pulse = if is_playing { 0.8 + 0.25 * (phase * 2.0).sin() } else { 0.7 };
            canvas.fill_circle(px, cy, 6.5 * scale * pulse, active_col.with_alpha(0.32));
            canvas.fill_circle(px, cy, 3.6 * scale, Rgba::WHITE);
        }
        MusicProgressStyle::Hearts => {
            let n = 11usize;
            let heart_sz = (h * 0.72).clamp(8.5 * scale, 13.0 * scale);
            let pitch = w / n as f32;
            for i in 0..n {
                let cx = x + (i as f32 + 0.5) * pitch;
                let threshold = (i as f32 + 0.5) / n as f32;
                let filled = p >= threshold;
                let partial = !filled && p >= (i as f32 / n as f32);
                if filled {
                    canvas.draw_heart(cx, cy, heart_sz, active_col, None);
                } else if partial {
                    canvas.draw_heart(
                        cx,
                        cy,
                        heart_sz,
                        active_col.with_alpha(0.42),
                        Some((1.1 * scale, active_col)),
                    );
                } else {
                    canvas.draw_heart(
                        cx,
                        cy,
                        heart_sz,
                        inactive_col.with_alpha(0.18),
                        Some((1.0 * scale, inactive_col)),
                    );
                }
            }
        }
    }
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

    // Left: Two tall One UI 7 vertical pill controls (interactive Brightness pill + interactive Volume pill)
    let pill_w = (w * 0.135).clamp(46.0 * scale, 66.0 * scale);
    let pill_r = (pill_w * 0.44).min(24.0 * scale);
    let pills_total_w = pill_w * 2.0 + gap;

    // Pill 1: Interactive Vertical Monitor Brightness pill
    let bright_pct = state.stats.brightness_percent.unwrap_or(100).min(100);
    let bright_ratio = (bright_pct as f32 / 100.0).clamp(0.0, 1.0);
    let bright_x = x;
    let bright_hov = is_hovered(hover_pos, bright_x, y, pill_w, body_h);
    let pill_bg = Rgba::WHITE.with_alpha(if bright_hov { 0.11 } else { 0.065 });
    let pill_border = Rgba::WHITE.with_alpha(0.11);
    canvas.fill_rounded_rect(bright_x, y, pill_w, body_h, pill_r, pill_r, pill_bg);
    if bright_ratio > 0.02 {
        let fill_h = (body_h * bright_ratio).max(pill_r * 1.4).min(body_h);
        canvas.fill_rounded_rect(
            bright_x,
            y + body_h - fill_h,
            pill_w,
            fill_h,
            pill_r,
            pill_r,
            Rgba::WHITE.with_alpha(0.88),
        );
    }
    canvas.stroke_rounded_rect(
        bright_x,
        y,
        pill_w,
        body_h,
        pill_r,
        pill_r,
        hairline,
        pill_border,
    );
    canvas.draw_text(
        &format!("{bright_pct}%"),
        bright_x,
        y + 9.0 * scale,
        pill_w,
        16.0 * scale,
        font,
        10.5 * scale,
        true,
        if bright_ratio > 0.85 {
            Rgba::from_hex(0x111827)
        } else {
            palette.text_primary
        },
        TextAlign::Center,
    );
    icons::draw_icon(
        canvas,
        IconId::Brightness,
        bright_x + pill_w * 0.5,
        y + body_h - 17.0 * scale,
        15.0 * scale,
        if bright_ratio > 0.18 {
            Rgba::from_hex(0x111827)
        } else {
            palette.text_primary
        },
        1.6 * scale,
    );
    push_hit(hits, bright_x, y, pill_w, body_h, HitAction::VerticalBrightnessBar);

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
    let active_plan = state.stats.power_plan.unwrap_or(1).min(2) as usize;
    let pad = 3.0 * scale;
    let seg_w = (w - pad * 2.0) / 3.0;
    for (i, (label, act)) in segs.into_iter().enumerate() {
        let sx = x + pad + i as f32 * seg_w;
        let sy = bar_y + pad;
        let sh = footer_h - pad * 2.0;
        let selected = i == active_plan;
        let hov = is_hovered(hover_pos, sx, sy, seg_w, sh);
        if selected || hov {
            let fill = if selected {
                palette.accent.with_alpha(if hov { 0.34 } else { 0.24 })
            } else {
                Rgba::WHITE.with_alpha(0.11)
            };
            canvas.fill_rounded_rect(sx, sy, seg_w, sh, sh * 0.5, sh * 0.5, fill);
            if selected {
                canvas.stroke_rounded_rect(
                    sx,
                    sy,
                    seg_w,
                    sh,
                    sh * 0.5,
                    sh * 0.5,
                    hairline,
                    palette.accent.with_alpha(0.55),
                );
            }
        }
        canvas.draw_text(
            label,
            sx,
            sy,
            seg_w,
            sh,
            font,
            10.2 * scale,
            selected,
            if selected || hov {
                palette.text_primary
            } else {
                palette.text_secondary
            },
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
    let start = offset.min(count.saturating_sub(4));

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
            HitAction::OpenNotification {
                app: item.app.clone(),
                title: item.title.clone(),
                activation: item.activation.clone(),
            },
        );

        let kind_col = item
            .accent_color
            .unwrap_or_else(|| notice_kind_color(item.kind, palette));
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
    draw_list_scrollbar(canvas, x + w + 0.5 * scale, list_y, list_h, start, 4, count, scale);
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
    let start = view.files_offset.min(count.saturating_sub(4));
    for (slot, file) in state.shelf_files.iter().skip(start).take(4).enumerate() {
        let abs_idx = start + slot;
        let ry = body_y + slot as f32 * (row_h + row_gap);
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
        push_hit(hits, x, ry, w - 50.0 * scale, row_h, HitAction::OpenShelfFile(abs_idx));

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
        push_hit(hits, exp_x, ry, 22.0 * scale, row_h, HitAction::RevealShelfFile(abs_idx));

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
        push_hit(hits, rm_x, ry, 22.0 * scale, row_h, HitAction::RemoveShelfFile(abs_idx));
    }
    draw_list_scrollbar(canvas, x + w + 0.5 * scale, body_y, list_h, start, 4, count, scale);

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

#[derive(Clone, Copy)]
enum ClipKind {
    Text,
    Color,
    Image,
    File,
}

fn classify_clip_item(item: &ClipboardItem) -> ClipKind {
    if item.image_png.is_some() {
        ClipKind::Image
    } else if item.is_file_list {
        ClipKind::File
    } else if item.color_hex.is_some() {
        ClipKind::Color
    } else {
        ClipKind::Text
    }
}

fn format_clip_relative_age(updated_epoch_sec: i64, now_epoch_sec: i64) -> String {
    let diff = (now_epoch_sec - updated_epoch_sec).max(0);
    if diff < 45 {
        "Now".to_string()
    } else if diff < 3600 {
        format!("{}m", diff / 60)
    } else if diff < 86_400 {
        format!("{}h", diff / 3600)
    } else {
        format!("{}d", diff / 86_400)
    }
}

fn extract_file_card_info(text: &str) -> (String, String) {
    let paths: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let Some(first) = paths.first().copied() else {
        return ("File".to_string(), String::new());
    };
    let p = std::path::Path::new(first);
    let name = p
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(first)
        .to_string();
    let footer = if paths.len() > 1 {
        format!("{} files", paths.len())
    } else {
        p.parent()
            .and_then(|par| par.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("Local file")
            .to_string()
    };
    (name, footer)
}

fn draw_cards_view_icon(canvas: &Canvas<'_>, cx: f32, cy: f32, sz: f32, color: Rgba) {
    let col_w = (sz * 0.22).max(1.8);
    let gap = (sz * 0.12).max(1.2);
    let h = sz * 0.78;
    let total_w = col_w * 3.0 + gap * 2.0;
    let x0 = cx - total_w * 0.5;
    let y0 = cy - h * 0.5;
    for i in 0..3 {
        canvas.fill_rounded_rect(
            x0 + i as f32 * (col_w + gap),
            y0,
            col_w,
            h,
            col_w * 0.45,
            col_w * 0.45,
            color,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tab_clipboard(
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
    offset: usize,
    filter: ClipboardFilter,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let hdr_h = 22.0 * scale;
    let filtered: Vec<usize> = state
        .clipboard
        .iter()
        .enumerate()
        .filter(|(_, item)| filter.matches(item))
        .map(|(idx, _)| idx)
        .collect();
    let total_filtered = filtered.len();

    // Filter pills on left: All / Text / Images / Files
    let mut fx = x;
    let gap = 4.5 * scale;
    for &f in ClipboardFilter::ALL {
        let label = f.label();
        let pill_w = match f {
            ClipboardFilter::All => 34.0 * scale,
            ClipboardFilter::Text => 42.0 * scale,
            ClipboardFilter::Images => 54.0 * scale,
            ClipboardFilter::Files => 42.0 * scale,
        };
        let active = filter == f;
        let hov = is_hovered(hover_pos, fx, y, pill_w, hdr_h);
        let bg = if active {
            palette.accent.lerp(Rgba::WHITE, 0.12)
        } else if hov {
            Rgba::WHITE.with_alpha(0.13)
        } else {
            Rgba::WHITE.with_alpha(0.065)
        };
        canvas.fill_rounded_rect(fx, y, pill_w, hdr_h, hdr_h * 0.5, hdr_h * 0.5, bg);
        canvas.draw_text(
            label,
            fx,
            y,
            pill_w,
            hdr_h,
            font,
            10.0 * scale,
            active,
            if active { Rgba::WHITE } else { palette.text_secondary },
            TextAlign::Center,
        );
        push_hit(hits, fx, y, pill_w, hdr_h, HitAction::SetClipboardFilter(f));
        fx += pill_w + gap;
    }

    // Right controls: optional Compact pagination chevrons, Clear, and Cards/Compact toggle
    let toggle_w = 26.0 * scale;
    let toggle_x = x + w - toggle_w;
    let toggle_hov = is_hovered(hover_pos, toggle_x, y, toggle_w, hdr_h);
    canvas.fill_rounded_rect(
        toggle_x,
        y,
        toggle_w,
        hdr_h,
        7.0 * scale,
        7.0 * scale,
        Rgba::WHITE.with_alpha(if toggle_hov { 0.15 } else { 0.08 }),
    );
    canvas.stroke_rounded_rect(
        toggle_x,
        y,
        toggle_w,
        hdr_h,
        7.0 * scale,
        7.0 * scale,
        (0.75 * scale).max(0.5),
        Rgba::WHITE.with_alpha(0.14),
    );
    let tcx = toggle_x + toggle_w * 0.5;
    let tcy = y + hdr_h * 0.5;
    match cfg.clipboard_view_mode {
        ClipboardViewMode::Cards => {
            icons::draw_icon(
                canvas,
                IconId::Grid,
                tcx,
                tcy,
                11.5 * scale,
                palette.text_primary,
                1.4 * scale,
            );
        }
        ClipboardViewMode::Compact => {
            draw_cards_view_icon(canvas, tcx, tcy, 12.0 * scale, palette.text_primary);
        }
    }
    push_hit(hits, toggle_x, y, toggle_w, hdr_h, HitAction::ToggleClipboardViewMode);

    let mut right_cursor = toggle_x - 6.0 * scale;
    if total_filtered > 0 {
        let clear_w = 46.0 * scale;
        let clear_x = right_cursor - clear_w;
        draw_small_pill(
            canvas,
            clear_x,
            y,
            clear_w,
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
        right_cursor = clear_x - 6.0 * scale;
    }

    if cfg.clipboard_view_mode == ClipboardViewMode::Compact && total_filtered > 6 {
        let btn_w = 22.0 * scale;
        let next_x = right_cursor - btn_w;
        let prev_x = next_x - btn_w - 4.0 * scale;
        draw_icon_pill(
            canvas,
            prev_x,
            y,
            btn_w,
            hdr_h,
            IconId::ChevronLeft,
            false,
            scale,
            palette,
            hover_pos,
            hits,
            HitAction::ClipPage(-2),
        );
        draw_icon_pill(
            canvas,
            next_x,
            y,
            btn_w,
            hdr_h,
            IconId::ChevronRight,
            false,
            scale,
            palette,
            hover_pos,
            hits,
            HitAction::ClipPage(2),
        );
    }

    let body_y = y + hdr_h + 7.0 * scale;
    let body_h = (h - hdr_h - 7.0 * scale).max(24.0);

    if filtered.is_empty() {
        let empty_msg = match filter {
            ClipboardFilter::All => "Copy text, images, files, or #HEX colors to build history",
            ClipboardFilter::Text => "No copied text items yet",
            ClipboardFilter::Images => "No copied images yet",
            ClipboardFilter::Files => "No copied files yet",
        };
        canvas.draw_text(
            empty_msg,
            x,
            body_y,
            w,
            body_h,
            font,
            11.0 * scale,
            false,
            palette.text_muted,
            TextAlign::Center,
        );
        return;
    }

    let now_epoch = chrono::Utc::now().timestamp();
    match cfg.clipboard_view_mode {
        ClipboardViewMode::Cards => render_clipboard_cards(
            canvas,
            x,
            body_y,
            w,
            body_h,
            scale,
            state,
            &filtered,
            offset,
            now_epoch,
            palette,
            font,
            hover_pos,
            hits,
        ),
        ClipboardViewMode::Compact => render_clipboard_compact(
            canvas,
            x,
            body_y,
            w,
            body_h,
            scale,
            state,
            &filtered,
            offset,
            now_epoch,
            palette,
            font,
            hover_pos,
            hits,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_clipboard_cards(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    state: &RenderSnapshot,
    filtered: &[usize],
    offset: usize,
    now_epoch: i64,
    palette: &SurfacePalette,
    font: &str,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let hairline = (0.75 * scale).max(0.5);
    let gap = 8.0 * scale;
    let card_w = (w - gap * 2.0) / 3.0;
    let card_r = 10.0 * scale;
    let total = filtered.len();
    let max_start = total.saturating_sub(3);
    let start = offset.min(max_start);

    for (slot, &abs_idx) in filtered.iter().skip(start).take(3).enumerate() {
        let item = &state.clipboard[abs_idx];
        let cx = x + slot as f32 * (card_w + gap);
        let is_active = abs_idx == 0;
        let hov = is_hovered(hover_pos, cx, y, card_w, h);
        let kind = classify_clip_item(item);
        let age_str = format_clip_relative_age(item.updated_epoch_sec, now_epoch);

        let bg = if is_active {
            palette.accent.with_alpha(if hov { 0.16 } else { 0.11 })
        } else if hov {
            Rgba::WHITE.with_alpha(0.095)
        } else {
            Rgba::WHITE.with_alpha(0.052)
        };
        canvas.fill_rounded_rect(cx, y, card_w, h, card_r, card_r, bg);

        let hdr_h = 22.0 * scale;
        let (hdr_tint, hdr_fg, hdr_label) = match kind {
            ClipKind::Image => (
                Rgba::from_rgb_u8(34, 197, 94).with_alpha(0.20),
                Rgba::from_rgb_u8(110, 231, 183),
                "Image",
            ),
            ClipKind::File => (
                Rgba::from_rgb_u8(245, 158, 11).with_alpha(0.20),
                Rgba::from_rgb_u8(252, 211, 77),
                "File",
            ),
            ClipKind::Color => {
                let sw = item
                    .color_hex
                    .as_deref()
                    .and_then(parse_hex_rgba)
                    .unwrap_or(palette.accent);
                (sw.with_alpha(0.22), palette.text_primary, "Color")
            }
            ClipKind::Text => (
                Rgba::WHITE.with_alpha(0.075),
                palette.text_secondary,
                "Text",
            ),
        };

        canvas.push_clip(cx, y, card_w, hdr_h);
        canvas.fill_rounded_rect(cx, y, card_w, hdr_h + card_r, card_r, card_r, hdr_tint);
        canvas.pop_clip();
        canvas.draw_line(
            cx + 1.0,
            y + hdr_h,
            cx + card_w - 1.0,
            y + hdr_h,
            hairline,
            Rgba::WHITE.with_alpha(0.07),
        );

        // Header type badge + label + relative age
        let mut lx = cx + 8.0 * scale;
        match kind {
            ClipKind::Image => {
                icons::draw_icon(
                    canvas,
                    IconId::Monitor,
                    lx + 5.0 * scale,
                    y + hdr_h * 0.5,
                    10.5 * scale,
                    hdr_fg,
                    1.4 * scale,
                );
                lx += 14.0 * scale;
            }
            ClipKind::File => {
                icons::draw_icon(
                    canvas,
                    IconId::Folder,
                    lx + 5.0 * scale,
                    y + hdr_h * 0.5,
                    10.5 * scale,
                    hdr_fg,
                    1.4 * scale,
                );
                lx += 14.0 * scale;
            }
            ClipKind::Color => {
                let sw = item
                    .color_hex
                    .as_deref()
                    .and_then(parse_hex_rgba)
                    .unwrap_or(palette.accent);
                let sz = 9.0 * scale;
                canvas.fill_rounded_rect(
                    lx,
                    y + (hdr_h - sz) * 0.5,
                    sz,
                    sz,
                    2.5 * scale,
                    2.5 * scale,
                    sw,
                );
                lx += sz + 5.0 * scale;
            }
            ClipKind::Text => {
                canvas.draw_text(
                    "T",
                    lx,
                    y,
                    10.0 * scale,
                    hdr_h,
                    font,
                    10.0 * scale,
                    true,
                    hdr_fg,
                    TextAlign::Left,
                );
                lx += 12.0 * scale;
            }
        }

        let age_w = 28.0 * scale;
        canvas.draw_text(
            hdr_label,
            lx,
            y,
            (cx + card_w - age_w - 6.0 * scale - lx).max(20.0),
            hdr_h,
            font,
            10.0 * scale,
            true,
            hdr_fg,
            TextAlign::Left,
        );
        canvas.draw_text(
            &age_str,
            cx + card_w - age_w - 8.0 * scale,
            y,
            age_w,
            hdr_h,
            font,
            9.2 * scale,
            false,
            palette.text_muted,
            TextAlign::Right,
        );

        // Card main content body + footer
        let footer_h = 20.0 * scale;
        let footer_y = y + h - footer_h;
        let inner_x = cx + 8.0 * scale;
        let inner_w = (card_w - 16.0 * scale).max(20.0);
        let inner_y = y + hdr_h + 5.0 * scale;
        let inner_h = (footer_y - inner_y - 3.0 * scale).max(16.0);

        let footer_text = match kind {
            ClipKind::Image => {
                if let Some((iw, ih, ref rgba)) = item.image_thumb_rgba {
                    let aspect = if ih > 0 { iw as f32 / ih as f32 } else { 1.0 };
                    let (tw, th) = if aspect >= inner_w / inner_h {
                        (inner_w, (inner_w / aspect).max(14.0 * scale))
                    } else {
                        ((inner_h * aspect).max(14.0 * scale), inner_h)
                    };
                    let ix = cx + (card_w - tw) * 0.5;
                    let iy = inner_y + (inner_h - th) * 0.5;
                    let img_r = 5.5 * scale;
                    canvas.draw_rgba_bitmap(rgba, iw, ih, ix, iy, tw, th, img_r);
                    canvas.stroke_rounded_rect(
                        ix,
                        iy,
                        tw,
                        th,
                        img_r,
                        img_r,
                        hairline,
                        Rgba::WHITE.with_alpha(0.16),
                    );
                }
                if let Some((dw, dh)) = item.image_dims {
                    format!("{dw} × {dh}")
                } else {
                    "Image".to_string()
                }
            }
            ClipKind::File => {
                let (file_name, folder_label) = extract_file_card_info(&item.text);
                let badge_sz = 28.0 * scale;
                let bx = cx + (card_w - badge_sz) * 0.5;
                let by = inner_y + 2.0 * scale;
                canvas.fill_rounded_rect(
                    bx,
                    by,
                    badge_sz,
                    badge_sz,
                    7.0 * scale,
                    7.0 * scale,
                    Rgba::from_rgb_u8(245, 158, 11).with_alpha(0.22),
                );
                icons::draw_icon(
                    canvas,
                    IconId::Folder,
                    bx + badge_sz * 0.5,
                    by + badge_sz * 0.5,
                    15.0 * scale,
                    Rgba::from_rgb_u8(252, 211, 77),
                    1.6 * scale,
                );
                let text_y = by + badge_sz + 5.0 * scale;
                let text_h = (footer_y - text_y - 2.0 * scale).max(12.0);
                canvas.draw_text_wrapped(
                    &file_name,
                    inner_x,
                    text_y,
                    inner_w,
                    text_h,
                    font,
                    9.8 * scale,
                    false,
                    palette.text_primary,
                );
                folder_label
            }
            ClipKind::Color => {
                let sw = item
                    .color_hex
                    .as_deref()
                    .and_then(parse_hex_rgba)
                    .unwrap_or(palette.accent);
                let bar_h = 26.0 * scale;
                canvas.fill_rounded_rect(inner_x, inner_y, inner_w, bar_h, 6.0 * scale, 6.0 * scale, sw);
                canvas.stroke_rounded_rect(
                    inner_x,
                    inner_y,
                    inner_w,
                    bar_h,
                    6.0 * scale,
                    6.0 * scale,
                    hairline,
                    Rgba::WHITE.with_alpha(0.35),
                );
                let label_y = inner_y + bar_h + 6.0 * scale;
                canvas.draw_text_wrapped(
                    item.text.trim(),
                    inner_x,
                    label_y,
                    inner_w,
                    (footer_y - label_y).max(12.0),
                    font,
                    10.5 * scale,
                    true,
                    palette.text_primary,
                );
                "Color swatch".to_string()
            }
            ClipKind::Text => {
                let snippet: String = item.text.trim().chars().take(160).collect();
                canvas.draw_text_wrapped(
                    &snippet,
                    inner_x,
                    inner_y + 1.0 * scale,
                    inner_w,
                    inner_h - 2.0 * scale,
                    font,
                    10.0 * scale,
                    false,
                    palette.text_primary,
                );
                let chars = item.text.trim().chars().count();
                format!("{chars} chars")
            }
        };

        // Footer metadata + active status / pin star
        let pin_w = 22.0 * scale;
        let meta_w = (card_w - 16.0 * scale - pin_w).max(20.0);
        let meta_label = if is_active {
            format!("{footer_text} · Ready")
        } else {
            footer_text
        };
        canvas.draw_text(
            &meta_label,
            inner_x,
            footer_y,
            meta_w,
            footer_h,
            font,
            9.0 * scale,
            false,
            if is_active {
                palette.accent.lerp(Rgba::WHITE, 0.35)
            } else {
                palette.text_muted
            },
            TextAlign::Left,
        );

        let pin_x = cx + card_w - pin_w - 2.0 * scale;
        icons::draw_icon(
            canvas,
            if item.pinned { IconId::StarFilled } else { IconId::Star },
            pin_x + pin_w * 0.5,
            footer_y + footer_h * 0.5,
            10.5 * scale,
            if item.pinned {
                palette.warning
            } else {
                palette.text_muted
            },
            1.4 * scale,
        );

        // Card border drawn on top for crisp active indicator
        canvas.stroke_rounded_rect(
            cx,
            y,
            card_w,
            h,
            card_r,
            card_r,
            if is_active { 1.45 * scale } else { hairline },
            if is_active {
                palette.accent.lerp(Rgba::WHITE, 0.28)
            } else {
                Rgba::WHITE.with_alpha(0.09)
            },
        );

        push_hit(
            hits,
            cx,
            y,
            card_w,
            h - footer_h,
            HitAction::CopyClipboardItem(abs_idx),
        );
        push_hit(
            hits,
            cx,
            footer_y,
            card_w - pin_w - 2.0 * scale,
            footer_h,
            HitAction::CopyClipboardItem(abs_idx),
        );
        push_hit(
            hits,
            pin_x,
            footer_y,
            pin_w + 2.0 * scale,
            footer_h,
            HitAction::TogglePinClipboard(abs_idx),
        );
    }

    // Floating carousel arrows on left/right when scrolled or overflowing
    let nav_sz = 22.0 * scale;
    let nav_y = y + (h - nav_sz) * 0.5;
    if start > 0 {
        let nx = x + 3.0 * scale;
        let hov = is_hovered(hover_pos, nx, nav_y, nav_sz, nav_sz);
        canvas.fill_circle(
            nx + nav_sz * 0.5,
            nav_y + nav_sz * 0.5,
            nav_sz * 0.5,
            Rgba::BLACK.with_alpha(if hov { 0.78 } else { 0.58 }),
        );
        canvas.stroke_circle(
            nx + nav_sz * 0.5,
            nav_y + nav_sz * 0.5,
            nav_sz * 0.5,
            hairline,
            Rgba::WHITE.with_alpha(0.28),
        );
        icons::draw_icon(
            canvas,
            IconId::ChevronLeft,
            nx + nav_sz * 0.5,
            nav_y + nav_sz * 0.5,
            10.5 * scale,
            Rgba::WHITE,
            1.6 * scale,
        );
        push_hit(hits, nx, nav_y, nav_sz, nav_sz, HitAction::ClipPage(-1));
    }
    if start + 3 < total {
        let nx = x + w - nav_sz - 3.0 * scale;
        let hov = is_hovered(hover_pos, nx, nav_y, nav_sz, nav_sz);
        canvas.fill_circle(
            nx + nav_sz * 0.5,
            nav_y + nav_sz * 0.5,
            nav_sz * 0.5,
            Rgba::BLACK.with_alpha(if hov { 0.78 } else { 0.58 }),
        );
        canvas.stroke_circle(
            nx + nav_sz * 0.5,
            nav_y + nav_sz * 0.5,
            nav_sz * 0.5,
            hairline,
            Rgba::WHITE.with_alpha(0.28),
        );
        icons::draw_icon(
            canvas,
            IconId::ChevronRight,
            nx + nav_sz * 0.5,
            nav_y + nav_sz * 0.5,
            10.5 * scale,
            Rgba::WHITE,
            1.6 * scale,
        );
        push_hit(hits, nx, nav_y, nav_sz, nav_sz, HitAction::ClipPage(1));
    }
}

#[allow(clippy::too_many_arguments)]
fn render_clipboard_compact(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    state: &RenderSnapshot,
    filtered: &[usize],
    offset: usize,
    now_epoch: i64,
    palette: &SurfacePalette,
    font: &str,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let hairline = (0.75 * scale).max(0.5);
    let col_gap = 8.0 * scale;
    let row_gap = 6.0 * scale;
    let tile_w = (w - col_gap) * 0.5;
    let tile_h = ((h - row_gap * 2.0) / 3.0).max(28.0 * scale);
    let tile_r = 9.0 * scale;

    let max_start = filtered.len().saturating_sub(6);
    let start = offset.min(max_start);

    for (slot, &abs_idx) in filtered.iter().skip(start).take(6).enumerate() {
        let item = &state.clipboard[abs_idx];
        let col = slot % 2;
        let row = slot / 2;
        let tx = x + col as f32 * (tile_w + col_gap);
        let ty = y + row as f32 * (tile_h + row_gap);
        let is_active = abs_idx == 0;
        let hov = is_hovered(hover_pos, tx, ty, tile_w, tile_h);
        let kind = classify_clip_item(item);
        let age_str = format_clip_relative_age(item.updated_epoch_sec, now_epoch);

        let bg = if is_active {
            palette.accent.with_alpha(if hov { 0.16 } else { 0.11 })
        } else if hov {
            Rgba::WHITE.with_alpha(0.095)
        } else {
            Rgba::WHITE.with_alpha(0.05)
        };
        canvas.fill_rounded_rect(tx, ty, tile_w, tile_h, tile_r, tile_r, bg);

        let thumb_sz = (tile_h - 10.0 * scale).clamp(20.0 * scale, 30.0 * scale);
        let thumb_x = tx + 7.0 * scale;
        let thumb_y = ty + (tile_h - thumb_sz) * 0.5;
        let thumb_r = 6.0 * scale;

        match kind {
            ClipKind::Image => {
                if let Some((iw, ih, ref rgba)) = item.image_thumb_rgba {
                    let aspect = if ih > 0 { iw as f32 / ih as f32 } else { 1.0 };
                    let (dw, dh) = if aspect >= 1.0 {
                        (thumb_sz, (thumb_sz / aspect).max(10.0 * scale))
                    } else {
                        ((thumb_sz * aspect).max(10.0 * scale), thumb_sz)
                    };
                    canvas.draw_rgba_bitmap(
                        rgba,
                        iw,
                        ih,
                        thumb_x + (thumb_sz - dw) * 0.5,
                        thumb_y + (thumb_sz - dh) * 0.5,
                        dw,
                        dh,
                        thumb_r,
                    );
                }
                canvas.stroke_rounded_rect(
                    thumb_x,
                    thumb_y,
                    thumb_sz,
                    thumb_sz,
                    thumb_r,
                    thumb_r,
                    hairline,
                    Rgba::WHITE.with_alpha(0.18),
                );
            }
            ClipKind::Color => {
                let sw = item
                    .color_hex
                    .as_deref()
                    .and_then(parse_hex_rgba)
                    .unwrap_or(palette.accent);
                canvas.fill_rounded_rect(thumb_x, thumb_y, thumb_sz, thumb_sz, thumb_r, thumb_r, sw);
                canvas.stroke_rounded_rect(
                    thumb_x,
                    thumb_y,
                    thumb_sz,
                    thumb_sz,
                    thumb_r,
                    thumb_r,
                    hairline,
                    Rgba::WHITE.with_alpha(0.42),
                );
            }
            ClipKind::File => {
                canvas.fill_rounded_rect(
                    thumb_x,
                    thumb_y,
                    thumb_sz,
                    thumb_sz,
                    thumb_r,
                    thumb_r,
                    Rgba::from_rgb_u8(245, 158, 11).with_alpha(0.20),
                );
                icons::draw_icon(
                    canvas,
                    IconId::Folder,
                    thumb_x + thumb_sz * 0.5,
                    thumb_y + thumb_sz * 0.5,
                    13.0 * scale,
                    Rgba::from_rgb_u8(252, 211, 77),
                    1.5 * scale,
                );
            }
            ClipKind::Text => {
                canvas.fill_rounded_rect(
                    thumb_x,
                    thumb_y,
                    thumb_sz,
                    thumb_sz,
                    thumb_r,
                    thumb_r,
                    Rgba::WHITE.with_alpha(0.085),
                );
                canvas.draw_text(
                    "T",
                    thumb_x,
                    thumb_y,
                    thumb_sz,
                    thumb_sz,
                    font,
                    12.0 * scale,
                    true,
                    palette.text_secondary,
                    TextAlign::Center,
                );
            }
        }

        let (title_line, type_tag) = match kind {
            ClipKind::Image => (
                if let Some((dw, dh)) = item.image_dims {
                    format!("{dw} × {dh}")
                } else {
                    "Image".to_string()
                },
                "Image",
            ),
            ClipKind::File => (extract_file_card_info(&item.text).0, "File"),
            ClipKind::Color => (item.preview.clone(), "Color"),
            ClipKind::Text => (item.preview.clone(), "Text"),
        };

        let pin_w = 22.0 * scale;
        let text_x = thumb_x + thumb_sz + 8.0 * scale;
        let text_w = (tx + tile_w - pin_w - 4.0 * scale - text_x).max(30.0);
        let top_h = tile_h * 0.52;
        let sub_h = tile_h * 0.42;

        canvas.draw_text(
            &title_line,
            text_x,
            ty + 3.0 * scale,
            text_w,
            top_h,
            font,
            10.2 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        let sub_label = if is_active {
            format!("{type_tag} · {age_str} · Active")
        } else {
            format!("{type_tag} · {age_str}")
        };
        canvas.draw_text(
            &sub_label,
            text_x,
            ty + top_h - 1.0 * scale,
            text_w,
            sub_h,
            font,
            8.9 * scale,
            false,
            if is_active {
                palette.accent.lerp(Rgba::WHITE, 0.35)
            } else {
                palette.text_muted
            },
            TextAlign::Left,
        );

        let pin_x = tx + tile_w - pin_w - 3.0 * scale;
        icons::draw_icon(
            canvas,
            if item.pinned { IconId::StarFilled } else { IconId::Star },
            pin_x + pin_w * 0.5,
            ty + tile_h * 0.5,
            10.5 * scale,
            if item.pinned {
                palette.warning
            } else {
                palette.text_muted
            },
            1.4 * scale,
        );

        canvas.stroke_rounded_rect(
            tx,
            ty,
            tile_w,
            tile_h,
            tile_r,
            tile_r,
            if is_active { 1.4 * scale } else { hairline },
            if is_active {
                palette.accent.lerp(Rgba::WHITE, 0.28)
            } else {
                Rgba::WHITE.with_alpha(0.085)
            },
        );

        push_hit(
            hits,
            tx,
            ty,
            tile_w - pin_w - 3.0 * scale,
            tile_h,
            HitAction::CopyClipboardItem(abs_idx),
        );
        push_hit(
            hits,
            pin_x,
            ty,
            pin_w + 3.0 * scale,
            tile_h,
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

#[cfg(test)]
mod tests {
    use super::{
        extract_file_card_info, format_clip_relative_age, oneui_wave_height, wave_envelope,
        ClipboardFilter,
    };
    use crate::config::AppConfig;
    use crate::state::SharedState;

    #[test]
    fn wave_envelope_endpoints_are_finite_and_zero_tapered() {
        for steps in [4usize, 16, 48, 96] {
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let e = wave_envelope(t);
                assert!(e.is_finite(), "wave_envelope({t}) produced non-finite {e}");
                assert!((0.0..=1.0).contains(&e));
            }
            assert!(wave_envelope(1.0) < 1e-3);
        }
    }

    #[test]
    fn oneui_wave_height_is_bounded_and_tapers_to_zero() {
        for secondary in [false, true] {
            assert!(oneui_wave_height(0.0, 0.0, 1.5, secondary) < 1e-4);
            assert!(oneui_wave_height(1.0, 8.0, 1.5, secondary) < 1e-3);
            for i in 0..=32 {
                let t = i as f32 / 32.0;
                let v = oneui_wave_height(t, t * 6.0, 1.25, secondary);
                assert!(v.is_finite() && (0.0..=1.0).contains(&v));
            }
        }
    }

    #[test]
    fn clipboard_filter_promotion_and_relative_age_behave_correctly() {
        let mut st = SharedState::new(AppConfig::default());
        st.add_clipboard_item("hello world".to_string(), false);
        st.add_clipboard_item("C:\\Videos\\Recordings\\clip.mp4".to_string(), true);
        st.add_clipboard_image((899, 370), (2, 2, vec![255; 16]), vec![1, 2, 3, 4]);

        assert_eq!(st.clipboard.len(), 3);
        assert!(ClipboardFilter::Images.matches(&st.clipboard[0]));
        assert!(ClipboardFilter::Files.matches(&st.clipboard[1]));
        assert!(ClipboardFilter::Text.matches(&st.clipboard[2]));

        let promoted = st.promote_clipboard_item(2).expect("text item should exist");
        assert_eq!(promoted.text, "hello world");
        assert_eq!(st.clipboard[0].text, "hello world");

        let (fname, folder) = extract_file_card_info("C:\\Videos\\Recordings\\clip.mp4");
        assert_eq!(fname, "clip.mp4");
        assert_eq!(folder, "Recordings");

        assert_eq!(format_clip_relative_age(1000, 1020), "Now");
        assert_eq!(format_clip_relative_age(1000, 1000 + 22 * 60), "22m");
        assert_eq!(format_clip_relative_age(1000, 1000 + 7200), "2h");
    }
}
