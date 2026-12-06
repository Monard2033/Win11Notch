use std::time::Instant;

use crate::config::AppConfig;
use crate::theme::{Rgba, SurfacePalette};
use crate::ui::icons::{self, IconId};
use crate::win32::d2d::{Canvas, TextAlign};

use super::{
    format_bytes, format_kbps, is_hovered, metric_load_color, push_hit, HitAction, HitRegion,
    RenderSnapshot, SysSubTab,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tab_system(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    state: &RenderSnapshot,
    palette: &SurfacePalette,
    font: &str,
    sub_tab: SysSubTab,
    offset: usize,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let hairline = (0.75 * scale).max(0.5);
    let card_bg = Rgba::WHITE.with_alpha(0.045);
    let card_border = Rgba::WHITE.with_alpha(0.08);
    let hdr_h = 22.0 * scale;
    let tabs = [
        (SysSubTab::Overview, "Overview"),
        (SysSubTab::Processes, "Processes"),
        (SysSubTab::Ports, "Ports"),
    ];
    let mut sx = x;
    for (st, lbl) in tabs {
        let sw = 74.0 * scale;
        draw_small_pill(
            canvas,
            sx,
            y,
            sw,
            hdr_h,
            lbl,
            sub_tab == st,
            scale,
            palette,
            font,
            hover_pos,
            hits,
            HitAction::SysSelectSubTab(st),
        );
        sx += sw + 5.0 * scale;
    }

    // Battery status readout on top right if present (monochrome icon + percentage)
    if state.stats.has_battery {
        let bat_col = if state.stats.battery_percent < 20.0 && !state.stats.battery_charging {
            palette.danger
        } else {
            Rgba::from_hex(0x34D399)
        };
        let bat_txt = if state.stats.battery_charging {
            format!("{:.0}%+", state.stats.battery_percent)
        } else {
            format!("{:.0}%", state.stats.battery_percent)
        };
        icons::draw_icon(
            canvas,
            IconId::Battery,
            x + w - 42.0 * scale,
            y + hdr_h * 0.5,
            13.0 * scale,
            bat_col,
            1.5 * scale,
        );
        canvas.draw_text(
            &bat_txt,
            x + w - 32.0 * scale,
            y,
            32.0 * scale,
            hdr_h,
            font,
            10.5 * scale,
            true,
            bat_col,
            TextAlign::Right,
        );
    }

    let body_y = y + hdr_h + 7.0 * scale;
    let body_h = (h - hdr_h - 7.0 * scale).max(30.0);

    match sub_tab {
        SysSubTab::Overview => {
            // Vorssaint Battery/System layout: large bold CPU/% + glowing green bar + smooth green sparkline on top,
            // plus divider-separated key-value rows below!
            let top_h = (body_h * 0.48).clamp(58.0 * scale, 72.0 * scale);
            let green = Rgba::from_hex(0x34D399);
            let cpu_pct = state.stats.cpu_percent.clamp(0.0, 100.0);
            let cpu_col = if cpu_pct >= 85.0 {
                palette.danger
            } else if cpu_pct >= 65.0 {
                palette.warning
            } else {
                green
            };

            canvas.fill_rounded_rect(x, body_y, w, top_h, 10.0 * scale, 10.0 * scale, card_bg);
            canvas.stroke_rounded_rect(x, body_y, w, top_h, 10.0 * scale, 10.0 * scale, hairline, card_border);

            let left_w = (w * 0.40).max(120.0 * scale);
            icons::draw_icon(
                canvas,
                IconId::Cpu,
                x + 15.0 * scale,
                body_y + 14.0 * scale,
                11.5 * scale,
                palette.text_muted,
                1.4 * scale,
            );
            canvas.draw_text(
                "CPU Load",
                x + 25.0 * scale,
                body_y + 7.0 * scale,
                left_w - 30.0 * scale,
                14.0 * scale,
                font,
                9.8 * scale,
                true,
                palette.text_muted,
                TextAlign::Left,
            );
            canvas.draw_text(
                &format!("{:.0}%", cpu_pct),
                x + 10.0 * scale,
                body_y + 21.0 * scale,
                left_w - 16.0 * scale,
                24.0 * scale,
                font,
                20.0 * scale,
                true,
                palette.text_primary,
                TextAlign::Left,
            );

            // Glowing green progress bar
            let bar_x = x + 10.0 * scale;
            let bar_y = body_y + top_h - 11.0 * scale;
            let bar_w = left_w - 20.0 * scale;
            canvas.draw_rounded_bar(bar_x, bar_y, bar_w, 4.0 * scale, Rgba::WHITE.with_alpha(0.08));
            if cpu_pct > 0.5 {
                let fill_w = (bar_w * (cpu_pct / 100.0)).max(4.0 * scale);
                canvas.draw_rounded_bar(bar_x, bar_y - 1.0 * scale, fill_w, 6.0 * scale, cpu_col.with_alpha(0.24));
                canvas.draw_rounded_bar(bar_x, bar_y, fill_w, 4.0 * scale, cpu_col);
            }

            // Smooth green sparkline on right half
            let sp_x = x + left_w + 6.0 * scale;
            let sp_w = (w - left_w - 16.0 * scale).max(40.0);
            draw_sparkline(
                canvas,
                sp_x,
                body_y + 10.0 * scale,
                sp_w,
                top_h - 20.0 * scale,
                scale,
                &state.stats.cpu_history,
                green,
                card_border,
            );

            // Divider-separated key-value rows below
            let rows_y = body_y + top_h + 7.0 * scale;
            let rows_h = (body_y + body_h - rows_y).max(36.0 * scale);
            canvas.fill_rounded_rect(x, rows_y, w, rows_h, 10.0 * scale, 10.0 * scale, card_bg);
            canvas.stroke_rounded_rect(x, rows_y, w, rows_h, 10.0 * scale, 10.0 * scale, hairline, card_border);

            let kv_rows = [
                (
                    IconId::Grid,
                    "Memory",
                    format!("{:.1} / {:.0} GB ({:.0}%)", state.stats.ram_used_gb, state.stats.ram_total_gb, state.stats.ram_percent),
                ),
                (
                    IconId::Globe,
                    "Network",
                    format!("↓ {}  ·  ↑ {}", format_kbps(state.stats.net_down_kbps), format_kbps(state.stats.net_up_kbps)),
                ),
                (
                    IconId::Folder,
                    "Primary Disk",
                    format!("{:.0}% used", state.stats.disk_percent),
                ),
            ];
            let rh = rows_h / kv_rows.len() as f32;
            for (i, (icon_id, key, val)) in kv_rows.into_iter().enumerate() {
                let ry = rows_y + i as f32 * rh;
                if i > 0 {
                    canvas.draw_line(x + 10.0 * scale, ry, x + w - 10.0 * scale, ry, hairline, card_border);
                }
                icons::draw_icon(
                    canvas,
                    icon_id,
                    x + 15.0 * scale,
                    ry + rh * 0.5,
                    11.0 * scale,
                    palette.text_muted,
                    1.4 * scale,
                );
                canvas.draw_text(
                    key,
                    x + 28.0 * scale,
                    ry,
                    w * 0.36,
                    rh,
                    font,
                    10.2 * scale,
                    false,
                    palette.text_secondary,
                    TextAlign::Left,
                );
                canvas.draw_text(
                    &val,
                    x + w * 0.42,
                    ry,
                    w * 0.58 - 10.0 * scale,
                    rh,
                    font,
                    10.2 * scale,
                    true,
                    palette.text_primary,
                    TextAlign::Right,
                );
            }
        }
        SysSubTab::Processes => {
            if state.stats.top_processes.is_empty() {
                canvas.draw_text(
                    "Sampling processes...",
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
            let gap = 4.0 * scale;
            let row_h = ((body_h - gap * 4.0) / 5.0).max(21.0 * scale);
            let total = state.stats.top_processes.len();
            let start = offset.min(total.saturating_sub(5));
            for (slot, proc_item) in state.stats.top_processes.iter().skip(start).take(5).enumerate() {
                let ry = body_y + slot as f32 * (row_h + gap);
                canvas.fill_rounded_rect(x, ry, w, row_h, 7.0 * scale, 7.0 * scale, card_bg);
                canvas.stroke_rounded_rect(x, ry, w, row_h, 7.0 * scale, 7.0 * scale, hairline, card_border);
                canvas.draw_text(
                    &proc_item.name,
                    x + 10.0 * scale,
                    ry,
                    w * 0.44,
                    row_h,
                    font,
                    10.5 * scale,
                    true,
                    palette.text_primary,
                    TextAlign::Left,
                );
                canvas.draw_text(
                    &format!("{:.1}%", proc_item.cpu_percent),
                    x + w * 0.46,
                    ry,
                    58.0 * scale,
                    row_h,
                    font,
                    10.2 * scale,
                    true,
                    metric_load_color(proc_item.cpu_percent, palette),
                    TextAlign::Right,
                );
                canvas.draw_text(
                    &format!("{:.0} MB", proc_item.memory_mb),
                    x + w * 0.62,
                    ry,
                    70.0 * scale,
                    row_h,
                    font,
                    10.0 * scale,
                    false,
                    palette.text_secondary,
                    TextAlign::Right,
                );

                let kill_x = x + w - 26.0 * scale;
                let kill_hov = is_hovered(hover_pos, kill_x, ry + 2.0 * scale, 22.0 * scale, row_h - 4.0 * scale);
                canvas.fill_rounded_rect(
                    kill_x,
                    ry + 2.0 * scale,
                    22.0 * scale,
                    row_h - 4.0 * scale,
                    6.0 * scale,
                    6.0 * scale,
                    if kill_hov {
                        palette.danger.with_alpha(0.35)
                    } else {
                        palette.danger.with_alpha(0.14)
                    },
                );
                icons::draw_icon(
                    canvas,
                    IconId::Close,
                    kill_x + 11.0 * scale,
                    ry + row_h * 0.5,
                    9.5 * scale,
                    palette.danger,
                    1.5 * scale,
                );
                push_hit(
                    hits,
                    kill_x,
                    ry,
                    24.0 * scale,
                    row_h,
                    HitAction::KillProcess(proc_item.pid),
                );
            }
            draw_list_scrollbar(canvas, x + w + 0.5 * scale, body_y, body_h, start, 5, total, scale);
        }
        SysSubTab::Ports => {
            if state.stats.open_ports.is_empty() {
                canvas.draw_text(
                    "No listening TCP ports found",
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
            let gap = 4.0 * scale;
            let row_h = ((body_h - gap * 4.0) / 5.0).max(21.0 * scale);
            let total = state.stats.open_ports.len();
            let start = offset.min(total.saturating_sub(5));
            for (slot, port_item) in state.stats.open_ports.iter().skip(start).take(5).enumerate() {
                let ry = body_y + slot as f32 * (row_h + gap);
                canvas.fill_rounded_rect(x, ry, w, row_h, 7.0 * scale, 7.0 * scale, card_bg);
                canvas.stroke_rounded_rect(x, ry, w, row_h, 7.0 * scale, 7.0 * scale, hairline, card_border);
                canvas.draw_text(
                    &format!(":{}", port_item.port),
                    x + 10.0 * scale,
                    ry,
                    58.0 * scale,
                    row_h,
                    font,
                    10.8 * scale,
                    true,
                    palette.accent,
                    TextAlign::Left,
                );
                canvas.draw_text(
                    &port_item.process_name,
                    x + 72.0 * scale,
                    ry,
                    w - 208.0 * scale,
                    row_h,
                    font,
                    10.5 * scale,
                    false,
                    palette.text_primary,
                    TextAlign::Left,
                );
                canvas.draw_text(
                    &port_item.local_addr,
                    x + w - 132.0 * scale,
                    ry,
                    76.0 * scale,
                    row_h,
                    font,
                    9.5 * scale,
                    false,
                    palette.text_muted,
                    TextAlign::Right,
                );
                canvas.draw_text(
                    &port_item.state,
                    x + w - 52.0 * scale,
                    ry,
                    44.0 * scale,
                    row_h,
                    font,
                    9.2 * scale,
                    true,
                    palette.success,
                    TextAlign::Right,
                );
            }
            draw_list_scrollbar(canvas, x + w + 0.5 * scale, body_y, body_h, start, 5, total, scale);
        }
    }
}

// --- Tab 8: Scratchpad ---

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tab_scratchpad(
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
    let tab_h = 22.0 * scale;
    let mut tx = x;
    for (idx, tab) in state.scratchpad.tabs.iter().take(6).enumerate() {
        let tw = 70.0 * scale;
        draw_small_pill(
            canvas,
            tx,
            y,
            tw,
            tab_h,
            &tab.title,
            idx == state.scratchpad.active_tab,
            scale,
            palette,
            font,
            hover_pos,
            hits,
            HitAction::SelectScratchTab(idx),
        );
        tx += tw + 5.0 * scale;
    }

    if state.scratchpad.tabs.len() < 6 {
        draw_icon_pill(
            canvas,
            tx,
            y,
            24.0 * scale,
            tab_h,
            IconId::Plus,
            false,
            scale,
            palette,
            hover_pos,
            hits,
            HitAction::AddScratchTab,
        );
    }

    let btn_h = 30.0 * scale;
    let note_y = y + tab_h + 7.0 * scale;
    let note_h = (h - tab_h - btn_h - 14.0 * scale).max(36.0 * scale);
    canvas.fill_rounded_rect(
        x,
        note_y,
        w,
        note_h,
        10.0 * scale,
        10.0 * scale,
        Rgba::WHITE.with_alpha(0.045),
    );
    canvas.stroke_rounded_rect(
        x,
        note_y,
        w,
        note_h,
        10.0 * scale,
        10.0 * scale,
        hairline,
        Rgba::WHITE.with_alpha(0.08),
    );

    let content = state
        .scratchpad
        .tabs
        .get(state.scratchpad.active_tab)
        .map(|t| t.content.as_str())
        .unwrap_or("");
    if content.trim().is_empty() {
        canvas.draw_text(
            "Empty note — click Paste Clip to append from clipboard",
            x + 10.0 * scale,
            note_y,
            w - 20.0 * scale,
            note_h,
            font,
            10.8 * scale,
            false,
            palette.text_muted,
            TextAlign::Center,
        );
    } else {
        canvas.draw_text_wrapped(
            content,
            x + 10.0 * scale,
            note_y + 8.0 * scale,
            w - 20.0 * scale,
            note_h - 16.0 * scale,
            font,
            11.0 * scale,
            false,
            palette.text_primary,
        );
    }

    let by = y + h - btn_h;
    let bw = (w - 18.0 * scale) / 4.0;
    let btns = [
        (IconId::Clipboard, "Paste Clip", false, HitAction::ScratchPasteClip),
        (IconId::Sparkles, "Copy Note", false, HitAction::ScratchCopy),
        (IconId::Trash, "Clear", false, HitAction::ScratchClear),
        (IconId::Download, "Save", true, HitAction::ScratchSave),
    ];
    for (i, (icon_id, lbl, accent, act)) in btns.into_iter().enumerate() {
        let bx = x + i as f32 * (bw + 6.0 * scale);
        draw_icon_text_pill(
            canvas, bx, by, bw, btn_h, icon_id, lbl, accent, scale, palette, font, hover_pos, hits,
            act,
        );
    }
}

// --- Tab 9: AI Agents ---

fn agent_status_color(ag: &crate::state::AgentSession, palette: &SurfacePalette) -> Rgba {
    let st_low = ag.status.to_ascii_lowercase();
    if ag.needs_attention || st_low == "waiting" {
        palette.warning
    } else if st_low == "error" || st_low == "failed" {
        palette.danger
    } else if st_low == "finished" || st_low == "done" {
        palette.success
    } else {
        palette.accent
    }
}

fn format_agent_age(age_secs: u64) -> String {
    if age_secs < 5 {
        "Now".to_string()
    } else if age_secs < 60 {
        format!("{age_secs}s")
    } else {
        format!("{}m", age_secs / 60)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tab_agents(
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
    pulse_phase: f32,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let hairline = (0.75 * scale).max(0.5);
    let card_bg = Rgba::WHITE.with_alpha(0.045);
    let card_border = Rgba::WHITE.with_alpha(0.08);
    let hdr_h = 22.0 * scale;
    let now = Instant::now();
    let active_count = state
        .agents
        .iter()
        .filter(|a| now.saturating_duration_since(a.updated_at).as_secs() < 30)
        .count();

    canvas.draw_text(
        &format!("AI Agents ({})", state.agents.len()),
        x,
        y,
        w * 0.34,
        hdr_h,
        font,
        11.5 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );

    if active_count > 0 {
        let badge_x = x + 88.0 * scale;
        let badge_w = 48.0 * scale;
        let badge_h = 16.0 * scale;
        let badge_y = y + (hdr_h - badge_h) * 0.5;
        canvas.fill_rounded_rect(
            badge_x,
            badge_y,
            badge_w,
            badge_h,
            8.0 * scale,
            8.0 * scale,
            palette.success.with_alpha(0.18),
        );
        canvas.draw_text(
            &format!("{active_count} live"),
            badge_x,
            badge_y,
            badge_w,
            badge_h,
            font,
            9.0 * scale,
            true,
            palette.success,
            TextAlign::Center,
        );
    }

    // Subtle, compact Hooks status pill in the header corner (clickable for hook setup)
    let hook_w = 88.0 * scale;
    let hook_x = x + w - hook_w - 54.0 * scale;
    let hook_hov = hover_pos
        .is_some_and(|(hx, hy)| hx >= hook_x && hx <= hook_x + hook_w && hy >= y && hy <= y + hdr_h);
    let hook_bg = if hook_hov {
        Rgba::WHITE.with_alpha(0.09)
    } else {
        Rgba::WHITE.with_alpha(0.035)
    };
    canvas.fill_rounded_rect(hook_x, y + 1.0 * scale, hook_w, hdr_h - 2.0 * scale, 7.0 * scale, 7.0 * scale, hook_bg);
    let hook_dot = if active_count > 0 { palette.success } else { palette.text_muted };
    canvas.fill_circle(hook_x + 10.0 * scale, y + hdr_h * 0.5, 2.5 * scale, hook_dot);
    canvas.draw_text(
        &format!("Hooks :{}", cfg.ai_hook_port),
        hook_x + 16.0 * scale,
        y,
        hook_w - 20.0 * scale,
        hdr_h,
        font,
        9.2 * scale,
        false,
        if hook_hov { palette.text_secondary } else { palette.text_muted },
        TextAlign::Left,
    );
    if let Some(ref mut list) = hits {
        list.push(HitRegion {
            x: hook_x,
            y,
            w: hook_w,
            h: hdr_h,
            action: HitAction::OpenAgentSettings,
        });
    }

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
        HitAction::ClearAgents,
    );

    let list_y = y + hdr_h + 8.0 * scale;
    let list_h = (h - hdr_h - 8.0 * scale).max(40.0);

    if state.agents.is_empty() {
        canvas.fill_rounded_rect(x, list_y, w, list_h, 11.0 * scale, 11.0 * scale, card_bg);
        canvas.stroke_rounded_rect(x, list_y, w, list_h, 11.0 * scale, 11.0 * scale, hairline, card_border);
        let cy = list_y + list_h * 0.34;
        icons::draw_icon(
            canvas,
            IconId::Terminal,
            x + w * 0.5,
            cy,
            16.0 * scale,
            palette.text_muted,
            1.4 * scale,
        );
        canvas.draw_text(
            "No active AI agent sessions",
            x + 16.0 * scale,
            cy + 14.0 * scale,
            w - 32.0 * scale,
            18.0 * scale,
            font,
            11.0 * scale,
            true,
            palette.text_secondary,
            TextAlign::Center,
        );
        canvas.draw_text(
            "Antigravity · Claude Code · Codex · Hermes",
            x + 16.0 * scale,
            cy + 32.0 * scale,
            w - 32.0 * scale,
            16.0 * scale,
            font,
            9.6 * scale,
            false,
            palette.text_muted,
            TextAlign::Center,
        );
        return;
    }

    // Primary spotlight card for the currently active / most recent Agentic App
    let hero = &state.agents[0];
    let others_count = state.agents.len().saturating_sub(1);
    let hero_h = if others_count == 0 {
        list_h.min(104.0 * scale)
    } else {
        60.0 * scale
    };
    let hero_hovered = hover_pos.is_some_and(|(hx, hy)| {
        hx >= x && hx <= x + w && hy >= list_y && hy <= list_y + hero_h
    });
    let st_col = agent_status_color(hero, palette);
    let hero_age = now.saturating_duration_since(hero.updated_at).as_secs();
    let hero_pulse = if hero_age < 30 {
        0.55 + 0.45 * pulse_phase.sin()
    } else {
        0.45
    };

    canvas.fill_rounded_rect(
        x,
        list_y,
        w,
        hero_h,
        11.0 * scale,
        11.0 * scale,
        st_col.with_alpha(if hero_hovered { 0.14 } else { 0.08 }),
    );
    canvas.stroke_rounded_rect(
        x,
        list_y,
        w,
        hero_h,
        11.0 * scale,
        11.0 * scale,
        (1.0 * scale).max(hairline),
        st_col.with_alpha(if hero_hovered { 0.50 } else { 0.24 }),
    );

    if let Some(ref mut list) = hits {
        list.push(HitRegion {
            x,
            y: list_y,
            w,
            h: hero_h,
            action: HitAction::FocusAgent {
                source: hero.source.clone(),
                detail: hero.detail.clone(),
            },
        });
    }

    // Left app icon badge + live pulse dot
    let icon_sz = 30.0 * scale;
    let icon_x = x + 11.0 * scale;
    let icon_y = list_y + 11.0 * scale;
    canvas.fill_rounded_rect(
        icon_x,
        icon_y,
        icon_sz,
        icon_sz,
        8.0 * scale,
        8.0 * scale,
        st_col.with_alpha(0.18),
    );
    icons::draw_icon(
        canvas,
        IconId::Terminal,
        icon_x + icon_sz * 0.5,
        icon_y + icon_sz * 0.5,
        14.0 * scale,
        st_col,
        1.5 * scale,
    );
    canvas.fill_circle(
        icon_x + icon_sz - 2.0 * scale,
        icon_y + 2.0 * scale,
        4.5 * scale,
        st_col.with_alpha(0.32 * hero_pulse),
    );
    canvas.fill_circle(
        icon_x + icon_sz - 2.0 * scale,
        icon_y + 2.0 * scale,
        2.6 * scale,
        st_col,
    );

    let tx = icon_x + icon_sz + 10.0 * scale;
    let right_hint_w = 82.0 * scale;
    let name_w = (hero.source.chars().count() as f32 * 7.2 * scale).clamp(62.0 * scale, 130.0 * scale);
    canvas.draw_text(
        &hero.source,
        tx,
        list_y + 8.0 * scale,
        name_w,
        20.0 * scale,
        font,
        12.4 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );

    let st_pill_x = tx + name_w + 6.0 * scale;
    let st_pill_w = 60.0 * scale;
    let st_pill_h = 17.0 * scale;
    let st_pill_y = list_y + 9.5 * scale;
    canvas.fill_rounded_rect(
        st_pill_x,
        st_pill_y,
        st_pill_w,
        st_pill_h,
        6.0 * scale,
        6.0 * scale,
        st_col.with_alpha(0.22),
    );
    canvas.draw_text(
        &hero.status,
        st_pill_x + 3.0 * scale,
        st_pill_y,
        st_pill_w - 6.0 * scale,
        st_pill_h,
        font,
        9.4 * scale,
        true,
        st_col,
        TextAlign::Center,
    );

    if !hero.last_event.is_empty() && !hero.last_event.eq_ignore_ascii_case("update") {
        let ev_x = st_pill_x + st_pill_w + 6.0 * scale;
        let ev_max_w = (x + w - right_hint_w - 6.0 * scale - ev_x).max(0.0);
        if ev_max_w >= 46.0 * scale {
            let ev_w = ev_max_w.min(92.0 * scale);
            canvas.fill_rounded_rect(
                ev_x,
                st_pill_y,
                ev_w,
                st_pill_h,
                6.0 * scale,
                6.0 * scale,
                Rgba::WHITE.with_alpha(0.07),
            );
            canvas.draw_text(
                &hero.last_event,
                ev_x + 4.0 * scale,
                st_pill_y,
                ev_w - 8.0 * scale,
                st_pill_h,
                font,
                9.0 * scale,
                false,
                palette.text_secondary,
                TextAlign::Center,
            );
        }
    }

    let focus_lbl = format!("{} · Focus ↗", format_agent_age(hero_age));
    canvas.draw_text(
        &focus_lbl,
        x + w - right_hint_w - 10.0 * scale,
        list_y + 8.0 * scale,
        right_hint_w,
        20.0 * scale,
        font,
        9.5 * scale,
        hero_hovered,
        if hero_hovered { palette.text_primary } else { palette.text_muted },
        TextAlign::Right,
    );

    let detail_text = if hero.detail.is_empty() {
        format!("Active in {} — click to switch window", hero.source)
    } else {
        hero.detail.clone()
    };
    let det_y = list_y + 30.0 * scale;
    let det_w = (x + w - 12.0 * scale - tx).max(40.0);
    if others_count == 0 && hero_h >= 78.0 * scale {
        canvas.draw_text_wrapped(
            &detail_text,
            tx,
            det_y,
            det_w,
            (hero_h - 36.0 * scale).max(20.0),
            font,
            10.4 * scale,
            false,
            palette.text_secondary,
        );
    } else {
        canvas.draw_text(
            &detail_text,
            tx,
            det_y,
            det_w,
            20.0 * scale,
            font,
            10.2 * scale,
            false,
            palette.text_secondary,
            TextAlign::Left,
        );
    }

    if others_count == 0 {
        return;
    }

    // Secondary clickable rows for remaining Agentic Apps
    let rows_y = list_y + hero_h + 7.0 * scale;
    let rows_h = (list_h - hero_h - 7.0 * scale).max(24.0);
    let gap = 4.0 * scale;
    let vis_slots = 2usize;
    let row_h = ((rows_h - gap) / vis_slots as f32).clamp(24.0 * scale, 32.0 * scale);
    let start = offset.min(others_count.saturating_sub(vis_slots));

    for (slot, ag) in state.agents.iter().skip(1 + start).take(vis_slots).enumerate() {
        let ry = rows_y + slot as f32 * (row_h + gap);
        let row_hov = hover_pos
            .is_some_and(|(hx, hy)| hx >= x && hx <= x + w && hy >= ry && hy <= ry + row_h);
        canvas.fill_rounded_rect(
            x,
            ry,
            w,
            row_h,
            9.0 * scale,
            9.0 * scale,
            if row_hov { Rgba::WHITE.with_alpha(0.09) } else { card_bg },
        );
        canvas.stroke_rounded_rect(x, ry, w, row_h, 9.0 * scale, 9.0 * scale, hairline, card_border);
        if let Some(ref mut list) = hits {
            list.push(HitRegion {
                x,
                y: ry,
                w,
                h: row_h,
                action: HitAction::FocusAgent {
                    source: ag.source.clone(),
                    detail: ag.detail.clone(),
                },
            });
        }

        let age_secs = now.saturating_duration_since(ag.updated_at).as_secs();
        let row_col = agent_status_color(ag, palette);
        let pulse = if age_secs < 30 {
            0.55 + 0.45 * pulse_phase.sin()
        } else {
            0.4
        };
        canvas.fill_circle(
            x + 12.0 * scale,
            ry + row_h * 0.5,
            5.0 * scale,
            row_col.with_alpha(0.28 * pulse),
        );
        canvas.fill_circle(x + 12.0 * scale, ry + row_h * 0.5, 3.0 * scale, row_col);

        canvas.draw_text(
            &ag.source,
            x + 22.0 * scale,
            ry,
            90.0 * scale,
            row_h,
            font,
            11.0 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );

        let pill_w = 64.0 * scale;
        let pill_h = 18.0 * scale;
        let pill_x = x + 114.0 * scale;
        let pill_y = ry + (row_h - pill_h) * 0.5;
        canvas.fill_rounded_rect(
            pill_x,
            pill_y,
            pill_w,
            pill_h,
            6.0 * scale,
            6.0 * scale,
            row_col.with_alpha(0.20),
        );
        canvas.draw_text(
            &ag.status,
            pill_x + 4.0 * scale,
            pill_y,
            pill_w - 8.0 * scale,
            pill_h,
            font,
            9.5 * scale,
            true,
            row_col,
            TextAlign::Center,
        );

        let det_x = pill_x + pill_w + 8.0 * scale;
        let det_w = (x + w - 52.0 * scale - det_x).max(30.0);
        let row_det = if ag.detail.is_empty() { &ag.last_event } else { &ag.detail };
        canvas.draw_text(
            row_det,
            det_x,
            ry,
            det_w,
            row_h,
            font,
            10.2 * scale,
            false,
            palette.text_secondary,
            TextAlign::Left,
        );

        let age_lbl = format_agent_age(age_secs);
        canvas.draw_text(
            &age_lbl,
            x + w - 48.0 * scale,
            ry,
            40.0 * scale,
            row_h,
            font,
            9.5 * scale,
            false,
            if row_hov { palette.text_primary } else { palette.text_muted },
            TextAlign::Right,
        );
    }
    draw_list_scrollbar(
        canvas,
        x + w + 0.5 * scale,
        rows_y,
        rows_h,
        start,
        vis_slots,
        others_count,
        scale,
    );
}

// --- Tab 10: Audio Mixer ---

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tab_mixer(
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
    // Master Row
    let master_h = 30.0 * scale;
    canvas.fill_rounded_rect(x, y, w, master_h, 9.0 * scale, 9.0 * scale, Rgba::WHITE.with_alpha(0.07));
    canvas.stroke_rounded_rect(x, y, w, master_h, 9.0 * scale, 9.0 * scale, hairline, Rgba::WHITE.with_alpha(0.12));
    canvas.draw_text(
        "Master",
        x + 10.0 * scale,
        y,
        74.0 * scale,
        master_h,
        font,
        11.2 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );
    draw_volume_row(
        canvas,
        x + 86.0 * scale,
        y,
        w - 94.0 * scale,
        master_h,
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

    let sub_hdr_y = y + master_h + 6.0 * scale;
    let total = state.audio.sessions.len();
    let list_y = sub_hdr_y + 18.0 * scale;
    let list_h = (y + h - list_y).max(20.0);

    canvas.draw_text(
        &format!("App Sessions ({total})"),
        x + 2.0 * scale,
        sub_hdr_y,
        w * 0.5,
        16.0 * scale,
        font,
        9.8 * scale,
        true,
        palette.text_muted,
        TextAlign::Left,
    );

    if total > 4 {
        draw_icon_pill(
            canvas,
            x + w - 54.0 * scale,
            sub_hdr_y - 1.0 * scale,
            24.0 * scale,
            17.0 * scale,
            IconId::ChevronLeft,
            false,
            scale,
            palette,
            hover_pos,
            hits,
            HitAction::MixerPage(-1),
        );
        draw_icon_pill(
            canvas,
            x + w - 26.0 * scale,
            sub_hdr_y - 1.0 * scale,
            24.0 * scale,
            17.0 * scale,
            IconId::ChevronRight,
            false,
            scale,
            palette,
            hover_pos,
            hits,
            HitAction::MixerPage(1),
        );
    }

    if state.audio.sessions.is_empty() {
        canvas.draw_text(
            "No active per-app audio sessions",
            x,
            list_y,
            w,
            list_h,
            font,
            11.0 * scale,
            false,
            palette.text_muted,
            TextAlign::Center,
        );
        return;
    }

    let gap = 4.0 * scale;
    let row_h = ((list_h - gap * 3.0) / 4.0).clamp(24.0 * scale, 30.0 * scale);
    let start = offset.min(total.saturating_sub(4));

    for (slot, sess) in state.audio.sessions.iter().skip(start).take(4).enumerate() {
        let ry = list_y + slot as f32 * (row_h + gap);
        canvas.fill_rounded_rect(x, ry, w, row_h, 8.0 * scale, 8.0 * scale, card_bg);
        canvas.stroke_rounded_rect(x, ry, w, row_h, 8.0 * scale, 8.0 * scale, hairline, card_border);
        canvas.draw_text(
            &sess.name,
            x + 10.0 * scale,
            ry,
            88.0 * scale,
            row_h,
            font,
            10.5 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );

        let ctrl_x = x + 100.0 * scale;
        let ctrl_w = (w - 108.0 * scale).max(80.0);
        draw_volume_row_with_peak(
            canvas,
            ctrl_x,
            ry,
            ctrl_w,
            row_h,
            scale,
            sess.volume,
            sess.muted,
            sess.peak,
            palette,
            font,
            hover_pos,
            hits,
            HitAction::ToggleSessionMute(sess.pid),
            HitAction::SessionVolumeBar(sess.pid),
        );
    }
    draw_list_scrollbar(canvas, x + w + 0.5 * scale, list_y, list_h, start, 4, total, scale);
}

// --- Tab 11: Downloads ---

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tab_downloads(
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
    canvas.draw_text(
        &format!("Recent Downloads ({})", state.downloads.len()),
        x,
        y,
        w * 0.6,
        hdr_h,
        font,
        11.5 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );
    draw_icon_text_pill(
        canvas,
        x + w - 98.0 * scale,
        y,
        98.0 * scale,
        hdr_h,
        IconId::Folder,
        "Open Folder",
        false,
        scale,
        palette,
        font,
        hover_pos,
        hits,
        HitAction::OpenDownloadsFolder,
    );

    let list_y = y + hdr_h + 7.0 * scale;
    let list_h = (h - hdr_h - 7.0 * scale).max(20.0);

    if state.downloads.is_empty() {
        canvas.draw_text(
            "No recent files in Downloads",
            x,
            list_y,
            w,
            list_h,
            font,
            11.0 * scale,
            false,
            palette.text_muted,
            TextAlign::Center,
        );
        return;
    }

    let gap = 5.0 * scale;
    let row_h = ((list_h - gap * 3.0) / 4.0).max(26.0 * scale);
    let total = state.downloads.len();
    let start = offset.min(total.saturating_sub(4));
    for (slot, item) in state.downloads.iter().skip(start).take(4).enumerate() {
        let abs_idx = start + slot;
        let ry = list_y + slot as f32 * (row_h + gap);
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
        canvas.stroke_rounded_rect(x, ry, w, row_h, 8.0 * scale, 8.0 * scale, hairline, card_border);

        icons::draw_icon(
            canvas,
            IconId::Download,
            x + 15.0 * scale,
            ry + row_h * 0.5,
            11.5 * scale,
            palette.text_secondary,
            1.5 * scale,
        );
        canvas.draw_text(
            &item.name,
            x + 28.0 * scale,
            ry,
            (w - 168.0 * scale).max(40.0),
            row_h,
            font,
            10.8 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        let meta = format!("{} · {}", format_bytes(item.size_bytes), item.modified_label);
        canvas.draw_text(
            &meta,
            x + w - 136.0 * scale,
            ry,
            104.0 * scale,
            row_h,
            font,
            9.5 * scale,
            false,
            palette.text_muted,
            TextAlign::Right,
        );
        push_hit(hits, x, ry, w - 30.0 * scale, row_h, HitAction::OpenDownload(abs_idx));

        let exp_x = x + w - 28.0 * scale;
        icons::draw_icon(
            canvas,
            IconId::Folder,
            exp_x + 12.0 * scale,
            ry + row_h * 0.5,
            11.5 * scale,
            palette.text_secondary,
            1.5 * scale,
        );
        push_hit(hits, exp_x, ry, 26.0 * scale, row_h, HitAction::RevealDownload(abs_idx));
    }
    draw_list_scrollbar(canvas, x + w + 0.5 * scale, list_y, list_h, start, 4, total, scale);
}

// --- Tab 12: Tools Quick Launchers ---

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tab_tools(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    cfg: &AppConfig,
    palette: &SurfacePalette,
    font: &str,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    let hairline = (0.75 * scale).max(0.5);
    let cols = 3;
    let rows = 2;
    let gap = 8.0 * scale;
    let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    let ch = (h - gap * (rows as f32 - 1.0)) / rows as f32;

    let items: [(IconId, &str, String, bool, HitAction); 6] = [
        (IconId::Gear, "Settings", "Full customization".into(), false, HitAction::OpenSettings),
        (
            IconId::Dock,
            "Taskbar Dock",
            format!("Now: {}", cfg.taskbar_position.label()),
            cfg.taskbar_enabled,
            HitAction::ToggleTaskbarPosition,
        ),
        (
            IconId::Monitor,
            "Gamer HUD",
            if cfg.gamer_overlay_enabled { "Visible".into() } else { "Hidden".into() },
            cfg.gamer_overlay_enabled,
            HitAction::ToggleGamerOverlay,
        ),
        (
            IconId::Palette,
            "Surface Style",
            cfg.surface.label().into(),
            false,
            HitAction::CycleSurface,
        ),
        (
            IconId::Apps,
            "Island Shape",
            cfg.shape.label().into(),
            false,
            HitAction::ToggleShape,
        ),
        (
            IconId::Scissors,
            "Screen Snip",
            "Capture & clip".into(),
            false,
            HitAction::TriggerSnip,
        ),
    ];

    for (idx, (icon_id, title, sub, active, action)) in items.into_iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        let tx = x + col as f32 * (cw + gap);
        let ty = y + row as f32 * (ch + gap);
        let hovered = is_hovered(hover_pos, tx, ty, cw, ch);

        let bg = if active {
            Rgba::WHITE.with_alpha(if hovered { 0.14 } else { 0.09 })
        } else if hovered {
            Rgba::WHITE.with_alpha(0.08)
        } else {
            Rgba::WHITE.with_alpha(0.045)
        };
        canvas.fill_rounded_rect(tx, ty, cw, ch, 11.0 * scale, 11.0 * scale, bg);
        canvas.stroke_rounded_rect(
            tx,
            ty,
            cw,
            ch,
            11.0 * scale,
            11.0 * scale,
            hairline,
            if active {
                Rgba::WHITE.with_alpha(0.32)
            } else {
                Rgba::WHITE.with_alpha(0.08)
            },
        );

        icons::draw_icon(
            canvas,
            icon_id,
            tx + 19.0 * scale,
            ty + 18.0 * scale,
            14.0 * scale,
            if active {
                palette.text_primary
            } else {
                palette.text_secondary
            },
            1.5 * scale,
        );
        canvas.draw_text(
            title,
            tx + 10.0 * scale,
            ty + ch * 0.48,
            cw - 18.0 * scale,
            16.0 * scale,
            font,
            11.5 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        canvas.draw_text(
            &sub,
            tx + 10.0 * scale,
            ty + ch * 0.72,
            cw - 18.0 * scale,
            14.0 * scale,
            font,
            9.8 * scale,
            false,
            if active {
                palette.text_primary
            } else {
                palette.text_muted
            },
            TextAlign::Left,
        );

        push_hit(hits, tx, ty, cw, ch, action);
    }
}

// ============================================================================
// Reusable Drawing Primitives (Album Art, Visualizer, Pet, QR, Sparkline, Sliders)
// ============================================================================


pub(super) fn draw_sparkline(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    samples: &[f32],
    color: Rgba,
    grid_color: Rgba,
) {
    // Baseline & mid guide
    canvas.draw_line(
        x,
        y + h * 0.5,
        x + w,
        y + h * 0.5,
        0.75 * scale,
        grid_color.with_alpha(grid_color.a * 0.5),
    );
    canvas.draw_line(x, y + h, x + w, y + h, 0.75 * scale, grid_color);

    if samples.len() < 2 {
        return;
    }
    let step_x = w / (samples.len() - 1) as f32;
    for i in 0..samples.len() - 1 {
        let x1 = x + i as f32 * step_x;
        let y1 = y + h * (1.0 - (samples[i].clamp(0.0, 100.0) / 100.0));
        let x2 = x + (i + 1) as f32 * step_x;
        let y2 = y + h * (1.0 - (samples[i + 1].clamp(0.0, 100.0) / 100.0));
        canvas.draw_line(x1, y1, x2, y2, 1.8 * scale, color);
    }

    if let Some(&last) = samples.last() {
        let lx = x + w;
        let ly = y + h * (1.0 - (last.clamp(0.0, 100.0) / 100.0));
        canvas.fill_circle(lx, ly, 3.0 * scale, color);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_volume_row(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    volume: f32,
    muted: bool,
    palette: &SurfacePalette,
    font: &str,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
    mute_action: HitAction,
    slider_action: HitAction,
) {
    draw_volume_row_with_peak(
        canvas,
        x,
        y,
        w,
        h,
        scale,
        volume,
        muted,
        0.0,
        palette,
        font,
        hover_pos,
        hits,
        mute_action,
        slider_action,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_volume_row_with_peak(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    volume: f32,
    muted: bool,
    peak: f32,
    palette: &SurfacePalette,
    font: &str,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
    mute_action: HitAction,
    slider_action: HitAction,
) {
    let icon_w = 24.0 * scale;
    let pct_w = 34.0 * scale;
    let slider_x = x + icon_w + 6.0 * scale;
    let slider_w = (w - icon_w - pct_w - 12.0 * scale).max(24.0 * scale);
    let cy = y + h * 0.5;
    let track_h = 6.0 * scale;

    let mute_hov = is_hovered(hover_pos, x, y, icon_w, h);
    if mute_hov {
        canvas.fill_rounded_rect(x, y + 2.0 * scale, icon_w, h - 4.0 * scale, 6.0 * scale, 6.0 * scale, Rgba::WHITE.with_alpha(0.08));
    }
    icons::draw_icon(
        canvas,
        if muted || volume <= 0.001 {
            IconId::VolumeMute
        } else {
            IconId::VolumeHigh
        },
        x + icon_w * 0.5,
        cy,
        12.0 * scale,
        if muted { palette.danger } else { palette.text_secondary },
        1.5 * scale,
    );
    push_hit(hits, x, y, icon_w, h, mute_action);

    // Track
    canvas.fill_rounded_rect(
        slider_x,
        cy - track_h * 0.5,
        slider_w,
        track_h,
        track_h * 0.5,
        track_h * 0.5,
        palette.card_hover,
    );

    // Subtle live audio peak overlay inside track
    if peak > 0.02 && !muted {
        let pw = (slider_w * peak.clamp(0.0, 1.0)).max(track_h);
        canvas.fill_rounded_rect(
            slider_x,
            cy - track_h * 0.5,
            pw,
            track_h,
            track_h * 0.5,
            track_h * 0.5,
            palette.success.with_alpha(0.32),
        );
    }

    let eff = if muted { 0.0 } else { volume.clamp(0.0, 1.0) };
    let fill_w = slider_w * eff;
    if fill_w > 1.0 {
        canvas.fill_rounded_rect(
            slider_x,
            cy - track_h * 0.5,
            fill_w.max(track_h),
            track_h,
            track_h * 0.5,
            track_h * 0.5,
            if muted { palette.text_muted } else { palette.accent },
        );
    }
    canvas.fill_circle(slider_x + fill_w, cy, 4.5 * scale, palette.text_primary);
    push_hit(hits, slider_x, y, slider_w, h, slider_action);

    let pct_str = if muted {
        "Mute".to_string()
    } else {
        format!("{:.0}%", volume.clamp(0.0, 1.0) * 100.0)
    };
    canvas.draw_text(
        &pct_str,
        x + w - pct_w,
        y,
        pct_w,
        h,
        font,
        10.0 * scale,
        true,
        palette.text_secondary,
        TextAlign::Right,
    );
}

#[allow(clippy::too_many_arguments)]
/// Draw a subtle thin vertical scrollbar thumb when a section list has items beyond the visible rows.
pub(super) fn draw_list_scrollbar(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    h: f32,
    offset: usize,
    visible: usize,
    total: usize,
    scale: f32,
) {
    if total <= visible || h <= 12.0 {
        return;
    }
    let bar_w = (2.0 * scale).max(1.5);
    let max_off = total.saturating_sub(visible).max(1);
    let ratio_h = (visible as f32 / total as f32).clamp(0.18, 0.85);
    let thumb_h = (h * ratio_h).max(12.0 * scale);
    let frac = (offset.min(max_off) as f32 / max_off as f32).clamp(0.0, 1.0);
    let thumb_y = y + (h - thumb_h) * frac;
    canvas.draw_rounded_bar(x, y, bar_w, h, Rgba::WHITE.with_alpha(0.06));
    canvas.draw_rounded_bar(x, thumb_y, bar_w, thumb_h, Rgba::WHITE.with_alpha(0.28));
}

pub(super) fn draw_icon_pill(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    icon: IconId,
    active: bool,
    scale: f32,
    palette: &SurfacePalette,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
    action: HitAction,
) {
    let border_w = 1.0 * scale;
    let hovered = is_hovered(hover_pos, x, y, w, h);
    let bg = if active {
        Rgba::WHITE.with_alpha(0.16)
    } else if hovered {
        Rgba::WHITE.with_alpha(0.09)
    } else {
        Rgba::WHITE.with_alpha(0.05)
    };
    let fg = if active || hovered {
        palette.text_primary
    } else {
        palette.text_secondary
    };
    let r = (h * 0.36).clamp(6.0 * scale, 10.0 * scale);
    canvas.fill_rounded_rect(x, y, w, h, r, r, bg);
    canvas.stroke_rounded_rect(
        x,
        y,
        w,
        h,
        r,
        r,
        border_w,
        if active {
            Rgba::WHITE.with_alpha(0.34)
        } else {
            Rgba::WHITE.with_alpha(0.18)
        },
    );
    icons::draw_icon(
        canvas,
        icon,
        x + w * 0.5,
        y + h * 0.5,
        (h * 0.54).clamp(9.0 * scale, 13.0 * scale),
        fg,
        1.5 * scale,
    );
    push_hit(hits, x, y, w, h, action);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_icon_text_pill(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    icon: IconId,
    label: &str,
    active: bool,
    scale: f32,
    palette: &SurfacePalette,
    font: &str,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
    action: HitAction,
) {
    let border_w = 1.0 * scale;
    let hovered = is_hovered(hover_pos, x, y, w, h);
    let bg = if active {
        Rgba::WHITE.with_alpha(0.16)
    } else if hovered {
        Rgba::WHITE.with_alpha(0.09)
    } else {
        Rgba::WHITE.with_alpha(0.05)
    };
    let fg = if active || hovered {
        palette.text_primary
    } else {
        palette.text_secondary
    };
    let r = (h * 0.36).clamp(6.0 * scale, 10.0 * scale);
    canvas.fill_rounded_rect(x, y, w, h, r, r, bg);
    canvas.stroke_rounded_rect(
        x,
        y,
        w,
        h,
        r,
        r,
        border_w,
        if active {
            Rgba::WHITE.with_alpha(0.34)
        } else {
            Rgba::WHITE.with_alpha(0.18)
        },
    );
    let icon_sz = (h * 0.50).clamp(9.0 * scale, 12.0 * scale);
    icons::draw_icon(
        canvas,
        icon,
        x + 13.0 * scale,
        y + h * 0.5,
        icon_sz,
        fg,
        1.5 * scale,
    );
    canvas.draw_text(
        label,
        x + 22.0 * scale,
        y,
        (w - 26.0 * scale).max(4.0),
        h,
        font,
        10.0 * scale,
        active,
        fg,
        TextAlign::Left,
    );
    push_hit(hits, x, y, w, h, action);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_small_pill(
    canvas: &Canvas<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    label: &str,
    active: bool,
    scale: f32,
    palette: &SurfacePalette,
    font: &str,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
    action: HitAction,
) {
    let border_w = 1.0 * scale;
    let hovered = is_hovered(hover_pos, x, y, w, h);
    let bg = if active {
        Rgba::WHITE.with_alpha(0.16)
    } else if hovered {
        Rgba::WHITE.with_alpha(0.09)
    } else {
        Rgba::WHITE.with_alpha(0.05)
    };
    let fg = if active || hovered {
        palette.text_primary
    } else {
        palette.text_secondary
    };
    let r = (h * 0.36).clamp(6.0 * scale, 10.0 * scale);
    canvas.fill_rounded_rect(x, y, w, h, r, r, bg);
    canvas.stroke_rounded_rect(
        x,
        y,
        w,
        h,
        r,
        r,
        border_w,
        if active {
            Rgba::WHITE.with_alpha(0.34)
        } else {
            Rgba::WHITE.with_alpha(0.18)
        },
    );
    canvas.draw_text(
        label,
        x + 4.0 * scale,
        y,
        (w - 8.0 * scale).max(4.0),
        h,
        font,
        10.0 * scale,
        active,
        fg,
        TextAlign::Center,
    );
    push_hit(hits, x, y, w, h, action);
}

// ============================================================================
