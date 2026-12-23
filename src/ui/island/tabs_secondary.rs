use std::time::Instant;

use crate::config::AppConfig;
use crate::theme::{Rgba, SurfacePalette};
use crate::ui::icons::{self, IconId};
use crate::win32::d2d::{Canvas, TextAlign};

use super::{
    format_bytes, format_kbps, is_hovered, metric_load_color, push_hit, HitAction, HitRegion,
    LocalUiView, RenderSnapshot, SysSubTab,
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
    use crate::ui::layout::{fill_parent, fixed_height, fixed_width, flex_item, CssTree, NodeId};

    let hairline = (0.75 * scale).max(0.5);
    let card_bg = palette.ink(0.045);
    let card_border = palette.ink(0.08);
    let hdr_h = 22.0 * scale;
    let tabs = [
        (SysSubTab::Overview, "Overview"),
        (SysSubTab::Processes, "Processes"),
        (SysSubTab::Ports, "Ports"),
    ];

    let mut css = CssTree::new();
    let tab_nodes: [NodeId; 3] = [
        css.leaf(fixed_width(74.0 * scale)),
        css.leaf(fixed_width(74.0 * scale)),
        css.leaf(fixed_width(74.0 * scale)),
    ];
    let spacer = css.leaf(flex_item(1.0));
    let bat_node = css.leaf(fixed_width(48.0 * scale));
    let hdr_row = css.row(
        5.0 * scale,
        fixed_height(hdr_h),
        &[tab_nodes[0], tab_nodes[1], tab_nodes[2], spacer, bat_node],
    );
    let body_node = css.leaf(flex_item(1.0));
    let root = css.col(7.0 * scale, fill_parent(), &[hdr_row, body_node]);
    let layout = css.compute(root, x, y, w, h);

    for (i, (st, lbl)) in tabs.into_iter().enumerate() {
        let tr = layout.rect(tab_nodes[i]);
        draw_small_pill(
            canvas,
            tr.x,
            tr.y,
            tr.w,
            tr.h,
            lbl,
            sub_tab == st,
            scale,
            palette,
            font,
            hover_pos,
            hits,
            HitAction::SysSelectSubTab(st),
        );
    }

    // Battery status readout on top right if present (monochrome icon + percentage)
    if state.stats.has_battery {
        let br = layout.rect(bat_node);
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
            br.x + 6.0 * scale,
            br.cy(),
            13.0 * scale,
            bat_col,
            1.5 * scale,
        );
        canvas.draw_text(
            &bat_txt,
            br.x + 16.0 * scale,
            br.y,
            br.w - 16.0 * scale,
            br.h,
            font,
            10.5 * scale,
            true,
            bat_col,
            TextAlign::Right,
        );
    }

    let body_r = layout.rect(body_node);
    let body_y = body_r.y;
    let body_h = body_r.h.max(30.0);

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
            canvas.stroke_rounded_rect(
                x,
                body_y,
                w,
                top_h,
                10.0 * scale,
                10.0 * scale,
                hairline,
                card_border,
            );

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
            canvas.draw_rounded_bar(bar_x, bar_y, bar_w, 4.0 * scale, palette.ink(0.08));
            if cpu_pct > 0.5 {
                let fill_w = (bar_w * (cpu_pct / 100.0)).max(4.0 * scale);
                canvas.draw_rounded_bar(
                    bar_x,
                    bar_y - 1.0 * scale,
                    fill_w,
                    6.0 * scale,
                    cpu_col.with_alpha(0.24),
                );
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
            canvas.stroke_rounded_rect(
                x,
                rows_y,
                w,
                rows_h,
                10.0 * scale,
                10.0 * scale,
                hairline,
                card_border,
            );

            let kv_rows = [
                (
                    IconId::Grid,
                    "Memory",
                    format!(
                        "{:.1} / {:.0} GB ({:.0}%)",
                        state.stats.ram_used_gb, state.stats.ram_total_gb, state.stats.ram_percent
                    ),
                ),
                (
                    IconId::Globe,
                    "Network",
                    format!(
                        "↓ {}  ·  ↑ {}",
                        format_kbps(state.stats.net_down_kbps),
                        format_kbps(state.stats.net_up_kbps)
                    ),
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
                    canvas.draw_line(
                        x + 10.0 * scale,
                        ry,
                        x + w - 10.0 * scale,
                        ry,
                        hairline,
                        card_border,
                    );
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
            for (slot, proc_item) in state
                .stats
                .top_processes
                .iter()
                .skip(start)
                .take(5)
                .enumerate()
            {
                let ry = body_y + slot as f32 * (row_h + gap);
                canvas.fill_rounded_rect(x, ry, w, row_h, 7.0 * scale, 7.0 * scale, card_bg);
                canvas.stroke_rounded_rect(
                    x,
                    ry,
                    w,
                    row_h,
                    7.0 * scale,
                    7.0 * scale,
                    hairline,
                    card_border,
                );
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
                let kill_hov = is_hovered(
                    hover_pos,
                    kill_x,
                    ry + 2.0 * scale,
                    22.0 * scale,
                    row_h - 4.0 * scale,
                );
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
            draw_list_scrollbar(
                canvas,
                x + w + 0.5 * scale,
                body_y,
                body_h,
                start,
                5,
                total,
                scale,
            );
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
            // Show developer server ports first so localhost servers surface immediately without scrolling
            let mut ordered: Vec<&crate::state::PortEntry> =
                state.stats.open_ports.iter().collect();
            ordered.sort_by_key(|p| {
                (
                    !crate::services::system_monitor::is_dev_server_port(p.port),
                    p.port,
                    p.pid,
                )
            });

            let gap = 4.0 * scale;
            let row_h = ((body_h - gap * 4.0) / 5.0).max(21.0 * scale);
            let total = ordered.len();
            let start = offset.min(total.saturating_sub(5));
            let open_w = 42.0 * scale;
            let kill_w = 22.0 * scale;
            let btn_gap = 4.0 * scale;

            for (slot, port_item) in ordered.iter().skip(start).take(5).enumerate() {
                let ry = body_y + slot as f32 * (row_h + gap);
                let is_dev = crate::services::system_monitor::is_dev_server_port(port_item.port);
                let row_bg = if is_dev {
                    palette
                        .accent
                        .with_alpha(if palette.is_light { 0.10 } else { 0.12 })
                } else {
                    card_bg
                };
                let row_border = if is_dev {
                    palette.accent.with_alpha(0.32)
                } else {
                    card_border
                };
                canvas.fill_rounded_rect(x, ry, w, row_h, 7.0 * scale, 7.0 * scale, row_bg);
                canvas.stroke_rounded_rect(
                    x,
                    ry,
                    w,
                    row_h,
                    7.0 * scale,
                    7.0 * scale,
                    hairline,
                    row_border,
                );

                canvas.draw_text(
                    &format!(":{}", port_item.port),
                    x + 9.0 * scale,
                    ry,
                    50.0 * scale,
                    row_h,
                    font,
                    10.6 * scale,
                    true,
                    palette.accent,
                    TextAlign::Left,
                );

                let mut proc_x = x + 60.0 * scale;
                if is_dev {
                    let dev_w = 28.0 * scale;
                    let dev_h = (row_h - 6.0 * scale).clamp(12.0 * scale, 15.0 * scale);
                    let dev_y = ry + (row_h - dev_h) * 0.5;
                    canvas.fill_rounded_rect(
                        proc_x,
                        dev_y,
                        dev_w,
                        dev_h,
                        4.0 * scale,
                        4.0 * scale,
                        palette
                            .accent
                            .with_alpha(if palette.is_light { 0.20 } else { 0.26 }),
                    );
                    canvas.draw_text(
                        "DEV",
                        proc_x,
                        dev_y,
                        dev_w,
                        dev_h,
                        font,
                        7.6 * scale,
                        true,
                        palette.accent,
                        TextAlign::Center,
                    );
                    proc_x += dev_w + 6.0 * scale;
                }

                let kill_x = x + w - kill_w - 4.0 * scale;
                let open_x = kill_x - open_w - btn_gap;
                let addr_w = 68.0 * scale;
                let addr_x = open_x - addr_w - 6.0 * scale;
                let proc_w = (addr_x - proc_x - 6.0 * scale).max(40.0 * scale);

                canvas.draw_text(
                    &port_item.process_name,
                    proc_x,
                    ry,
                    proc_w,
                    row_h,
                    font,
                    10.2 * scale,
                    is_dev,
                    palette.text_primary,
                    TextAlign::Left,
                );
                canvas.draw_text(
                    &port_item.local_addr,
                    addr_x,
                    ry,
                    addr_w,
                    row_h,
                    font,
                    9.0 * scale,
                    false,
                    palette.text_muted,
                    TextAlign::Right,
                );

                // Clickable Open in browser button (`http://localhost:<port>`)
                let act_y = ry + 2.0 * scale;
                let act_h = (row_h - 4.0 * scale).max(15.0 * scale);
                let open_hov = is_hovered(hover_pos, open_x, act_y, open_w, act_h);
                canvas.fill_rounded_rect(
                    open_x,
                    act_y,
                    open_w,
                    act_h,
                    5.5 * scale,
                    5.5 * scale,
                    if open_hov {
                        palette.accent.with_alpha(0.32)
                    } else if is_dev {
                        palette.accent.with_alpha(0.18)
                    } else {
                        palette.ink(0.08)
                    },
                );
                canvas.draw_text(
                    "Open",
                    open_x,
                    act_y,
                    open_w,
                    act_h,
                    font,
                    8.6 * scale,
                    is_dev || open_hov,
                    if is_dev || open_hov {
                        palette.accent
                    } else {
                        palette.text_secondary
                    },
                    TextAlign::Center,
                );
                push_hit(
                    hits,
                    open_x,
                    ry,
                    open_w,
                    row_h,
                    HitAction::OpenLocalPort(port_item.port),
                );

                // Kill PID button (honors protected process safety in `kill_process_by_pid`)
                let kill_hov = is_hovered(hover_pos, kill_x, act_y, kill_w, act_h);
                canvas.fill_rounded_rect(
                    kill_x,
                    act_y,
                    kill_w,
                    act_h,
                    5.5 * scale,
                    5.5 * scale,
                    if kill_hov {
                        palette.danger.with_alpha(0.35)
                    } else {
                        palette.danger.with_alpha(0.14)
                    },
                );
                icons::draw_icon(
                    canvas,
                    IconId::Close,
                    kill_x + kill_w * 0.5,
                    ry + row_h * 0.5,
                    9.2 * scale,
                    palette.danger,
                    1.45 * scale,
                );
                push_hit(
                    hits,
                    kill_x,
                    ry,
                    kill_w + 2.0 * scale,
                    row_h,
                    HitAction::KillProcess(port_item.pid),
                );
            }
            draw_list_scrollbar(
                canvas,
                x + w + 0.5 * scale,
                body_y,
                body_h,
                start,
                5,
                total,
                scale,
            );
        }
    }
}

// --- Tab 8: Scratchpad & Snippets Vault ---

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
    view: &LocalUiView<'_>,
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    use crate::ui::layout::{fill_parent, fixed_height, fixed_width, flex_item, CssTree, NodeId};

    let hairline = (0.75 * scale).max(0.5);
    let tab_h = 22.0 * scale;
    let seg_total_w = 114.0 * scale;
    let seg_x = x + w - seg_total_w;

    // Segmented toggle on top-right: Notes | Snippets
    let draw_mode_toggle = |hits: &mut Option<&mut Vec<HitRegion>>| {
        let seg_r = tab_h * 0.5;
        canvas.fill_rounded_rect(
            seg_x,
            y,
            seg_total_w,
            tab_h,
            seg_r,
            seg_r,
            palette.ink(0.06),
        );
        canvas.stroke_rounded_rect(
            seg_x,
            y,
            seg_total_w,
            tab_h,
            seg_r,
            seg_r,
            hairline,
            palette.ink(0.12),
        );
        let half = (seg_total_w - 4.0 * scale) * 0.5;
        let inner_h = tab_h - 4.0 * scale;
        let inner_y = y + 2.0 * scale;
        for (idx, (lbl, is_snip)) in [("Notes", false), ("Snippets", true)]
            .into_iter()
            .enumerate()
        {
            let sx = seg_x + 2.0 * scale + idx as f32 * half;
            let active = view.notes_view_snippets == is_snip;
            let hov = is_hovered(hover_pos, sx, inner_y, half, inner_h);
            if active || hov {
                let bg = if active {
                    palette
                        .accent
                        .with_alpha(if palette.is_light { 0.22 } else { 0.30 })
                } else {
                    palette.ink(0.08)
                };
                canvas.fill_rounded_rect(
                    sx,
                    inner_y,
                    half,
                    inner_h,
                    inner_h * 0.5,
                    inner_h * 0.5,
                    bg,
                );
            }
            canvas.draw_text(
                lbl,
                sx,
                inner_y,
                half,
                inner_h,
                font,
                9.2 * scale,
                active,
                if active {
                    palette.text_primary
                } else {
                    palette.text_secondary
                },
                TextAlign::Center,
            );
            push_hit(hits, sx, y, half, tab_h, HitAction::SetNotesMode(is_snip));
        }
    };

    if view.notes_view_snippets {
        // Snippets / Prompt Vault view
        let count = view.snippets.len();
        let left_max_w = (seg_x - x - 8.0 * scale).max(120.0 * scale);
        let add_w = 88.0 * scale;
        let title_w = (left_max_w - add_w - 8.0 * scale).max(60.0 * scale);

        canvas.draw_text(
            &format!("Snippets ({count})"),
            x,
            y,
            title_w,
            tab_h,
            font,
            11.2 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        let add_x = x + title_w + 6.0 * scale;
        draw_icon_text_pill(
            canvas,
            add_x,
            y,
            add_w,
            tab_h,
            IconId::Plus,
            "From Clip",
            true,
            scale,
            palette,
            font,
            hover_pos,
            hits,
            HitAction::AddSnippetFromClip,
        );
        draw_mode_toggle(hits);

        let list_y = y + tab_h + 7.0 * scale;
        let list_h = (h - tab_h - 7.0 * scale).max(30.0 * scale);
        let card_bg = palette.ink(0.045);
        let card_border = palette.ink(0.08);

        if view.snippets.is_empty() {
            canvas.fill_rounded_rect(x, list_y, w, list_h, 10.0 * scale, 10.0 * scale, card_bg);
            canvas.stroke_rounded_rect(
                x,
                list_y,
                w,
                list_h,
                10.0 * scale,
                10.0 * scale,
                hairline,
                card_border,
            );
            canvas.draw_text(
                "No snippets yet — click + From Clip to save current clipboard text",
                x + 12.0 * scale,
                list_y,
                w - 24.0 * scale,
                list_h,
                font,
                10.6 * scale,
                false,
                palette.text_muted,
                TextAlign::Center,
            );
            return;
        }

        let gap = 5.0 * scale;
        let vis_slots = 4usize;
        let row_h = ((list_h - gap * (vis_slots - 1) as f32) / vis_slots as f32)
            .clamp(24.0 * scale, 34.0 * scale);
        let start = view.snippets_offset.min(count.saturating_sub(vis_slots));
        let del_w = 22.0 * scale;

        for (slot, snip) in view.snippets.iter().skip(start).take(vis_slots).enumerate() {
            let ry = list_y + slot as f32 * (row_h + gap);
            let row_w = w - del_w - 4.0 * scale;
            let row_hov = is_hovered(hover_pos, x, ry, row_w, row_h);
            canvas.fill_rounded_rect(
                x,
                ry,
                w,
                row_h,
                8.0 * scale,
                8.0 * scale,
                if row_hov { palette.ink(0.085) } else { card_bg },
            );
            canvas.stroke_rounded_rect(
                x,
                ry,
                w,
                row_h,
                8.0 * scale,
                8.0 * scale,
                hairline,
                if row_hov {
                    palette.accent.with_alpha(0.32)
                } else {
                    card_border
                },
            );

            // Trigger pill (e.g. /review)
            let trig_w = ((snip.trigger.chars().count() as f32 * 5.8 + 14.0) * scale)
                .clamp(44.0 * scale, 72.0 * scale);
            let trig_h = (row_h - 8.0 * scale).clamp(14.0 * scale, 19.0 * scale);
            let trig_x = x + 6.0 * scale;
            let trig_y = ry + (row_h - trig_h) * 0.5;
            canvas.fill_rounded_rect(
                trig_x,
                trig_y,
                trig_w,
                trig_h,
                5.0 * scale,
                5.0 * scale,
                palette
                    .accent
                    .with_alpha(if palette.is_light { 0.16 } else { 0.22 }),
            );
            canvas.draw_text(
                &snip.trigger,
                trig_x + 3.0 * scale,
                trig_y,
                trig_w - 6.0 * scale,
                trig_h,
                font,
                8.8 * scale,
                true,
                palette.accent,
                TextAlign::Center,
            );

            let del_x = x + w - del_w - 3.0 * scale;
            let cat_w = 50.0 * scale;
            let cat_x = del_x - cat_w - 4.0 * scale;
            let txt_x = trig_x + trig_w + 8.0 * scale;
            let txt_w = (cat_x - txt_x - 6.0 * scale).max(40.0 * scale);

            let preview_line: String = snip
                .content
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let top_h = row_h * 0.52;
            canvas.draw_text(
                &snip.title,
                txt_x,
                ry + 2.0 * scale,
                txt_w,
                top_h,
                font,
                9.8 * scale,
                true,
                palette.text_primary,
                TextAlign::Left,
            );
            canvas.draw_text(
                &preview_line,
                txt_x,
                ry + top_h - 2.0 * scale,
                txt_w,
                row_h - top_h,
                font,
                8.6 * scale,
                false,
                palette.text_muted,
                TextAlign::Left,
            );

            canvas.draw_text(
                &snip.category,
                cat_x,
                ry,
                cat_w,
                row_h,
                font,
                8.4 * scale,
                false,
                palette.text_secondary,
                TextAlign::Right,
            );

            push_hit(hits, x, ry, row_w, row_h, HitAction::CopySnippet(snip.id));

            let del_y = ry + 3.0 * scale;
            let del_h = (row_h - 6.0 * scale).max(16.0 * scale);
            let del_hov = is_hovered(hover_pos, del_x, del_y, del_w, del_h);
            if del_hov {
                canvas.fill_rounded_rect(
                    del_x,
                    del_y,
                    del_w,
                    del_h,
                    5.5 * scale,
                    5.5 * scale,
                    palette.danger.with_alpha(0.24),
                );
            }
            icons::draw_icon(
                canvas,
                IconId::Close,
                del_x + del_w * 0.5,
                ry + row_h * 0.5,
                9.2 * scale,
                palette.danger.with_alpha(if del_hov { 1.0 } else { 0.78 }),
                1.4 * scale,
            );
            push_hit(
                hits,
                del_x,
                ry,
                del_w + 3.0 * scale,
                row_h,
                HitAction::DeleteSnippet(snip.id),
            );
        }
        draw_list_scrollbar(
            canvas,
            x + w + 0.5 * scale,
            list_y,
            list_h,
            start,
            vis_slots,
            count,
            scale,
        );
        return;
    }

    // Standard Notes (Scratchpad) view
    let btn_h = 30.0 * scale;
    let tabs_avail_w = (seg_x - x - 8.0 * scale).max(120.0 * scale);
    let visible_tabs = state.scratchpad.tabs.len().min(5);
    let has_add = state.scratchpad.tabs.len() < 6;
    let add_w = if has_add { 24.0 * scale } else { 0.0 };
    let tab_gap = 4.0 * scale;
    let each_tab_w = ((tabs_avail_w - add_w - tab_gap * visible_tabs as f32)
        / visible_tabs.max(1) as f32)
        .clamp(44.0 * scale, 66.0 * scale);

    let mut css = CssTree::new();
    let tab_nodes: Vec<NodeId> = (0..visible_tabs)
        .map(|_| css.leaf(fixed_width(each_tab_w)))
        .collect();
    let add_node = if has_add {
        Some(css.leaf(fixed_width(24.0 * scale)))
    } else {
        None
    };
    let mut tab_children = tab_nodes.clone();
    if let Some(an) = add_node {
        tab_children.push(an);
    }
    let tabs_row = css.row(tab_gap, fixed_height(tab_h), &tab_children);
    let note_node = css.leaf(flex_item(1.0));
    let btn_nodes: [NodeId; 4] = [
        css.leaf(flex_item(1.0)),
        css.leaf(flex_item(1.0)),
        css.leaf(flex_item(1.0)),
        css.leaf(flex_item(1.0)),
    ];
    let btn_row = css.row(6.0 * scale, fixed_height(btn_h), &btn_nodes);
    let root = css.col(7.0 * scale, fill_parent(), &[tabs_row, note_node, btn_row]);
    let layout = css.compute(root, x, y, w, h);

    for (idx, tab) in state.scratchpad.tabs.iter().take(visible_tabs).enumerate() {
        let tr = layout.rect(tab_nodes[idx]);
        draw_small_pill(
            canvas,
            tr.x,
            tr.y,
            tr.w,
            tr.h,
            &tab.title,
            idx == state.scratchpad.active_tab,
            scale,
            palette,
            font,
            hover_pos,
            hits,
            HitAction::SelectScratchTab(idx),
        );
    }

    if let Some(an) = add_node {
        let ar = layout.rect(an);
        draw_icon_pill(
            canvas,
            ar.x,
            ar.y,
            ar.w,
            ar.h,
            IconId::Plus,
            false,
            scale,
            palette,
            hover_pos,
            hits,
            HitAction::AddScratchTab,
        );
    }

    draw_mode_toggle(hits);

    let nr = layout.rect(note_node);
    canvas.fill_rounded_rect(
        nr.x,
        nr.y,
        nr.w,
        nr.h,
        10.0 * scale,
        10.0 * scale,
        palette.ink(0.045),
    );
    canvas.stroke_rounded_rect(
        nr.x,
        nr.y,
        nr.w,
        nr.h,
        10.0 * scale,
        10.0 * scale,
        hairline,
        palette.ink(0.08),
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
            nr.x + 10.0 * scale,
            nr.y,
            nr.w - 20.0 * scale,
            nr.h,
            font,
            10.8 * scale,
            false,
            palette.text_muted,
            TextAlign::Center,
        );
    } else {
        canvas.draw_text_wrapped(
            content,
            nr.x + 10.0 * scale,
            nr.y + 8.0 * scale,
            nr.w - 20.0 * scale,
            nr.h - 16.0 * scale,
            font,
            11.0 * scale,
            false,
            palette.text_primary,
        );
    }

    let btns = [
        (
            IconId::Clipboard,
            "Paste Clip",
            false,
            HitAction::ScratchPasteClip,
        ),
        (IconId::Copy, "Copy Note", false, HitAction::ScratchCopy),
        (IconId::Trash, "Clear", false, HitAction::ScratchClear),
        (IconId::Download, "Save", true, HitAction::ScratchSave),
    ];
    for (i, (icon_id, lbl, accent, act)) in btns.into_iter().enumerate() {
        let br = layout.rect(btn_nodes[i]);
        draw_icon_text_pill(
            canvas, br.x, br.y, br.w, br.h, icon_id, lbl, accent, scale, palette, font, hover_pos,
            hits, act,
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
    use crate::ui::layout::{fill_parent, fixed_height, fixed_width, flex_item, CssTree};

    let hairline = (0.75 * scale).max(0.5);
    let card_bg = palette.ink(0.045);
    let card_border = palette.ink(0.08);
    let hdr_h = 22.0 * scale;
    let now = Instant::now();
    let active_count = state
        .agents
        .iter()
        .filter(|a| now.saturating_duration_since(a.updated_at).as_secs() < 30)
        .count();

    let mut css = CssTree::new();
    let title_node = css.leaf(fixed_width(82.0 * scale));
    let badge_node = if active_count > 0 {
        Some(css.leaf(fixed_width(44.0 * scale)))
    } else {
        None
    };
    let spacer = css.leaf(flex_item(1.0));
    let hook_node = css.leaf(fixed_width(78.0 * scale));
    let clear_done_node = if !state.agents.is_empty() {
        Some(css.leaf(fixed_width(64.0 * scale)))
    } else {
        None
    };
    let clear_node = css.leaf(fixed_width(44.0 * scale));
    let mut hdr_children = vec![title_node];
    if let Some(bn) = badge_node {
        hdr_children.push(bn);
    }
    hdr_children.push(spacer);
    hdr_children.push(hook_node);
    if let Some(cdn) = clear_done_node {
        hdr_children.push(cdn);
    }
    hdr_children.push(clear_node);
    let hdr_row = css.row(5.0 * scale, fixed_height(hdr_h), &hdr_children);
    let body_node = css.leaf(flex_item(1.0));
    let root = css.col(7.0 * scale, fill_parent(), &[hdr_row, body_node]);
    let layout = css.compute(root, x, y, w, h);

    let tr = layout.rect(title_node);
    canvas.draw_text(
        &format!("AI Agents ({})", state.agents.len()),
        tr.x,
        tr.y,
        tr.w + 40.0 * scale,
        tr.h,
        font,
        11.5 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );

    if let Some(bn) = badge_node {
        let br = layout.rect(bn);
        let badge_h = 16.0 * scale;
        let badge_y = br.y + (br.h - badge_h) * 0.5;
        canvas.fill_rounded_rect(
            br.x,
            badge_y,
            br.w,
            badge_h,
            8.0 * scale,
            8.0 * scale,
            palette.success.with_alpha(0.18),
        );
        canvas.draw_text(
            &format!("{active_count} live"),
            br.x,
            badge_y,
            br.w,
            badge_h,
            font,
            9.0 * scale,
            true,
            palette.success,
            TextAlign::Center,
        );
    }

    // Subtle, compact Hooks status pill in the header corner (clickable for hook setup)
    let hr = layout.rect(hook_node);
    let hook_hov = hover_pos
        .is_some_and(|(hx, hy)| hx >= hr.x && hx <= hr.right() && hy >= hr.y && hy <= hr.bottom());
    let hook_bg = if hook_hov {
        palette.ink(0.09)
    } else {
        palette.ink(0.035)
    };
    canvas.fill_rounded_rect(
        hr.x,
        hr.y + 1.0 * scale,
        hr.w,
        hr.h - 2.0 * scale,
        7.0 * scale,
        7.0 * scale,
        hook_bg,
    );
    let hook_dot = if active_count > 0 {
        palette.success
    } else {
        palette.text_muted
    };
    canvas.fill_circle(hr.x + 10.0 * scale, hr.cy(), 2.5 * scale, hook_dot);
    canvas.draw_text(
        &format!("Hooks :{}", cfg.ai_hook_port),
        hr.x + 16.0 * scale,
        hr.y,
        hr.w - 20.0 * scale,
        hr.h,
        font,
        9.2 * scale,
        false,
        if hook_hov {
            palette.text_secondary
        } else {
            palette.text_muted
        },
        TextAlign::Left,
    );
    if let Some(ref mut list) = hits {
        list.push(HitRegion {
            x: hr.x,
            y: hr.y,
            w: hr.w,
            h: hr.h,
            action: HitAction::OpenAgentSettings,
        });
    }

    if let Some(cdn) = clear_done_node {
        let cdr = layout.rect(cdn);
        draw_small_pill(
            canvas,
            cdr.x,
            cdr.y,
            cdr.w,
            cdr.h,
            "Clear done",
            false,
            scale,
            palette,
            font,
            hover_pos,
            hits,
            HitAction::ClearFinishedAgents,
        );
    }

    let cr = layout.rect(clear_node);
    draw_small_pill(
        canvas,
        cr.x,
        cr.y,
        cr.w,
        cr.h,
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
        canvas.stroke_rounded_rect(
            x,
            list_y,
            w,
            list_h,
            11.0 * scale,
            11.0 * scale,
            hairline,
            card_border,
        );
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
    let workspace_dir = crate::services::git_context::extract_workspace_dir(&hero.detail);
    let git_ctx = workspace_dir
        .as_deref()
        .and_then(crate::services::git_context::get_git_context_cached);
    let hero_h = if others_count == 0 {
        list_h.min(118.0 * scale)
    } else {
        76.0 * scale
    };
    let hero_hovered = hover_pos
        .is_some_and(|(hx, hy)| hx >= x && hx <= x + w && hy >= list_y && hy <= list_y + hero_h);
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
    let name_w =
        (hero.source.chars().count() as f32 * 7.2 * scale).clamp(62.0 * scale, 130.0 * scale);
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

    let mut badge_cursor_x = st_pill_x + st_pill_w + 6.0 * scale;
    let right_limit_x = x + w - right_hint_w - 8.0 * scale;

    if let Some(ref g) = git_ctx {
        let git_lbl = if g.dirty_count > 0 {
            format!("{} · {}", g.branch, g.dirty_count)
        } else {
            format!("{} ✓", g.branch)
        };
        let git_col = if g.dirty_count > 0 {
            palette.warning
        } else {
            palette.success
        };
        let est_w = ((git_lbl.chars().count() as f32 * 5.6 + 14.0) * scale)
            .clamp(48.0 * scale, 118.0 * scale);
        let avail = (right_limit_x - badge_cursor_x).max(0.0);
        if avail >= 44.0 * scale {
            let gw = est_w.min(avail);
            canvas.fill_rounded_rect(
                badge_cursor_x,
                st_pill_y,
                gw,
                st_pill_h,
                6.0 * scale,
                6.0 * scale,
                git_col.with_alpha(if palette.is_light { 0.16 } else { 0.22 }),
            );
            canvas.draw_text(
                &git_lbl,
                badge_cursor_x + 4.0 * scale,
                st_pill_y,
                gw - 8.0 * scale,
                st_pill_h,
                font,
                8.8 * scale,
                true,
                git_col,
                TextAlign::Center,
            );
            badge_cursor_x += gw + 5.0 * scale;
        }
    }

    if !hero.last_event.is_empty() && !hero.last_event.eq_ignore_ascii_case("update") {
        let ev_max_w = (right_limit_x - badge_cursor_x).max(0.0);
        if ev_max_w >= 46.0 * scale {
            let ev_w = ev_max_w.min(86.0 * scale);
            canvas.fill_rounded_rect(
                badge_cursor_x,
                st_pill_y,
                ev_w,
                st_pill_h,
                6.0 * scale,
                6.0 * scale,
                palette.ink(0.07),
            );
            canvas.draw_text(
                &hero.last_event,
                badge_cursor_x + 4.0 * scale,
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
        if hero_hovered {
            palette.text_primary
        } else {
            palette.text_muted
        },
        TextAlign::Right,
    );

    let act_bar_h = 20.0 * scale;
    let act_bar_y = list_y + hero_h - act_bar_h - 6.0 * scale;
    let detail_text = if hero.detail.is_empty() {
        format!("Active in {} — click to switch window", hero.source)
    } else {
        hero.detail.clone()
    };
    let det_y = list_y + 29.0 * scale;
    let det_w = (x + w - 12.0 * scale - tx).max(40.0);
    let det_avail_h = (act_bar_y - det_y - 3.0 * scale).max(16.0 * scale);
    if others_count == 0 && det_avail_h >= 28.0 * scale {
        canvas.draw_text_wrapped(
            &detail_text,
            tx,
            det_y,
            det_w,
            det_avail_h,
            font,
            10.2 * scale,
            false,
            palette.text_secondary,
        );
    } else {
        canvas.draw_text(
            &detail_text,
            tx,
            det_y,
            det_w,
            det_avail_h.min(18.0 * scale),
            font,
            9.8 * scale,
            false,
            palette.text_secondary,
            TextAlign::Left,
        );
    }

    // Hero Card Vibecoder Action Pills: Copy Context · Terminal · Editor (pushed AFTER FocusAgent so they win clicks)
    {
        let pill_gap = 6.0 * scale;
        let mut px = tx;
        let copy_w = 96.0 * scale;
        draw_icon_text_pill(
            canvas,
            px,
            act_bar_y,
            copy_w,
            act_bar_h,
            IconId::Copy,
            "Copy Context",
            false,
            scale,
            palette,
            font,
            hover_pos,
            hits,
            HitAction::AgentCopyContext {
                source: hero.source.clone(),
                status: hero.status.clone(),
                last_event: hero.last_event.clone(),
                detail: hero.detail.clone(),
            },
        );
        px += copy_w + pill_gap;

        if let Some(ref dir) = workspace_dir {
            let term_w = 78.0 * scale;
            draw_icon_text_pill(
                canvas,
                px,
                act_bar_y,
                term_w,
                act_bar_h,
                IconId::Terminal,
                "Terminal",
                false,
                scale,
                palette,
                font,
                hover_pos,
                hits,
                HitAction::AgentOpenTerminal(dir.clone()),
            );
            px += term_w + pill_gap;

            let ed_w = 68.0 * scale;
            draw_icon_text_pill(
                canvas,
                px,
                act_bar_y,
                ed_w,
                act_bar_h,
                IconId::Folder,
                "Editor",
                false,
                scale,
                palette,
                font,
                hover_pos,
                hits,
                HitAction::AgentOpenEditor(dir.clone()),
            );
        }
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

    for (slot, ag) in state
        .agents
        .iter()
        .skip(1 + start)
        .take(vis_slots)
        .enumerate()
    {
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
            if row_hov { palette.ink(0.09) } else { card_bg },
        );
        canvas.stroke_rounded_rect(
            x,
            ry,
            w,
            row_h,
            9.0 * scale,
            9.0 * scale,
            hairline,
            card_border,
        );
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
        let row_det = if ag.detail.is_empty() {
            &ag.last_event
        } else {
            &ag.detail
        };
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
            if row_hov {
                palette.text_primary
            } else {
                palette.text_muted
            },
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
    use crate::ui::layout::{fill_parent, fixed_height, flex_item, CssTree};

    let hairline = (0.75 * scale).max(0.5);
    let card_bg = palette.ink(0.045);
    let card_border = palette.ink(0.08);
    let master_h = 30.0 * scale;

    let mut css = CssTree::new();
    let master_node = css.leaf(fixed_height(master_h));
    let sub_hdr_node = css.leaf(fixed_height(18.0 * scale));
    let list_node = css.leaf(flex_item(1.0));
    let root = css.col(
        6.0 * scale,
        fill_parent(),
        &[master_node, sub_hdr_node, list_node],
    );
    let layout = css.compute(root, x, y, w, h);

    // Master Row
    let mr = layout.rect(master_node);
    canvas.fill_rounded_rect(
        mr.x,
        mr.y,
        mr.w,
        mr.h,
        9.0 * scale,
        9.0 * scale,
        palette.ink(0.07),
    );
    canvas.stroke_rounded_rect(
        mr.x,
        mr.y,
        mr.w,
        mr.h,
        9.0 * scale,
        9.0 * scale,
        hairline,
        palette.ink(0.12),
    );
    canvas.draw_text(
        "Master",
        mr.x + 10.0 * scale,
        mr.y,
        74.0 * scale,
        mr.h,
        font,
        11.2 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );
    draw_volume_row(
        canvas,
        mr.x + 86.0 * scale,
        mr.y,
        mr.w - 94.0 * scale,
        mr.h,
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

    let shr = layout.rect(sub_hdr_node);
    let sub_hdr_y = shr.y;
    let total = state.audio.sessions.len();
    let lr = layout.rect(list_node);
    let list_y = lr.y;
    let list_h = lr.h.max(20.0);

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
    draw_list_scrollbar(
        canvas,
        x + w + 0.5 * scale,
        list_y,
        list_h,
        start,
        4,
        total,
        scale,
    );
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
    use crate::ui::layout::{fill_parent, fixed_height, fixed_width, flex_item, CssTree};

    let hairline = (0.75 * scale).max(0.5);
    let card_bg = palette.ink(0.045);
    let card_border = palette.ink(0.08);
    let hdr_h = 22.0 * scale;

    let mut css = CssTree::new();
    let title_node = css.leaf(flex_item(1.0));
    let open_node = css.leaf(fixed_width(98.0 * scale));
    let hdr_row = css.row(6.0 * scale, fixed_height(hdr_h), &[title_node, open_node]);
    let list_node = css.leaf(flex_item(1.0));
    let root = css.col(7.0 * scale, fill_parent(), &[hdr_row, list_node]);
    let layout = css.compute(root, x, y, w, h);

    let tr = layout.rect(title_node);
    canvas.draw_text(
        &format!("Recent Downloads ({})", state.downloads.len()),
        tr.x,
        tr.y,
        tr.w,
        tr.h,
        font,
        11.5 * scale,
        true,
        palette.text_primary,
        TextAlign::Left,
    );
    let or = layout.rect(open_node);
    draw_icon_text_pill(
        canvas,
        or.x,
        or.y,
        or.w,
        or.h,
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

    let lr = layout.rect(list_node);
    let list_y = lr.y;
    let list_h = lr.h.max(20.0);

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
            if row_hov { palette.ink(0.08) } else { card_bg },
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
        let meta = format!(
            "{} · {}",
            format_bytes(item.size_bytes),
            item.modified_label
        );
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
        push_hit(
            hits,
            x,
            ry,
            w - 30.0 * scale,
            row_h,
            HitAction::OpenDownload(abs_idx),
        );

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
        push_hit(
            hits,
            exp_x,
            ry,
            26.0 * scale,
            row_h,
            HitAction::RevealDownload(abs_idx),
        );
    }
    draw_list_scrollbar(
        canvas,
        x + w + 0.5 * scale,
        list_y,
        list_h,
        start,
        4,
        total,
        scale,
    );
}

// --- Tab 12: Tools Quick Launchers & Window Snap Bar ---

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tab_tools(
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
    hover_pos: Option<(f32, f32)>,
    hits: &mut Option<&mut Vec<HitRegion>>,
) {
    use crate::services::window_snap::SnapLayout;
    use crate::ui::layout::{fill_parent, fixed_height, flex_item, CssTree, NodeId, Style};

    let hairline = (0.75 * scale).max(0.5);
    let snap_h = 24.0 * scale;
    let gap = 6.0 * scale;

    let mut css = CssTree::new();
    let snap_nodes: [NodeId; 5] = [
        css.leaf(flex_item(1.0)),
        css.leaf(flex_item(1.0)),
        css.leaf(flex_item(1.0)),
        css.leaf(flex_item(1.0)),
        css.leaf(flex_item(1.0)),
    ];
    let snap_row = css.row(5.0 * scale, fixed_height(snap_h), &snap_nodes);

    let tile_nodes: [NodeId; 10] = [
        css.leaf(Style::default()),
        css.leaf(Style::default()),
        css.leaf(Style::default()),
        css.leaf(Style::default()),
        css.leaf(Style::default()),
        css.leaf(Style::default()),
        css.leaf(Style::default()),
        css.leaf(Style::default()),
        css.leaf(Style::default()),
        css.leaf(Style::default()),
    ];
    let grid = css.grid(5, 2, gap, gap, flex_item(1.0), &tile_nodes);
    let root = css.col(7.0 * scale, fill_parent(), &[snap_row, grid]);
    let layout = css.compute(root, x, y, w, h);

    // Top Window Snap Bar: Left · Right · Center · Max · Next (strictly targets self.monitor_key)
    let snap_buttons = [
        ("Left", SnapLayout::LeftHalf, None),
        ("Right", SnapLayout::RightHalf, None),
        ("Center", SnapLayout::CenterFocus, None),
        ("Max", SnapLayout::Maximize, None),
        (
            "Next",
            SnapLayout::NextMonitor,
            Some(IconId::ArrowRightToLine),
        ),
    ];
    for (idx, (lbl, snap_layout, trailing_icon)) in snap_buttons.into_iter().enumerate() {
        let sr = layout.rect(snap_nodes[idx]);
        if let Some(ico) = trailing_icon {
            let hovered = is_hovered(hover_pos, sr.x, sr.y, sr.w, sr.h);
            let bg = if hovered {
                palette.ink(0.11)
            } else {
                palette.ink(0.055)
            };
            let fg = if hovered {
                palette.text_primary
            } else {
                palette.text_secondary
            };
            let r = (sr.h * 0.42).clamp(6.0 * scale, 10.0 * scale);
            canvas.fill_rounded_rect(sr.x, sr.y, sr.w, sr.h, r, r, bg);
            canvas.stroke_rounded_rect(
                sr.x,
                sr.y,
                sr.w,
                sr.h,
                r,
                r,
                1.0 * scale,
                palette.ink(0.18),
            );
            canvas.draw_text(
                lbl,
                sr.x + 2.0 * scale,
                sr.y,
                (sr.w - 19.0 * scale).max(10.0),
                sr.h,
                font,
                9.8 * scale,
                false,
                fg,
                TextAlign::Center,
            );
            icons::draw_icon(
                canvas,
                ico,
                sr.x + sr.w - 16.0 * scale,
                sr.y + sr.h * 0.5,
                13.5 * scale,
                fg,
                1.15 * scale,
            );
            push_hit(
                hits,
                sr.x,
                sr.y,
                sr.w,
                sr.h,
                HitAction::SnapWindow(snap_layout),
            );
        } else {
            draw_small_pill(
                canvas,
                sr.x,
                sr.y,
                sr.w,
                sr.h,
                lbl,
                false,
                scale,
                palette,
                font,
                hover_pos,
                hits,
                HitAction::SnapWindow(snap_layout),
            );
        }
    }

    let items: [(IconId, &str, String, bool, Option<Rgba>, HitAction); 10] = [
        (
            IconId::Moon,
            "Focus DND",
            if state.dnd_active {
                "Silenced".into()
            } else {
                "Off".into()
            },
            state.dnd_active,
            Some(Rgba::from_hex(0x818CF8)),
            HitAction::ToggleDnd,
        ),
        (
            IconId::Coffee,
            "Keep Awake",
            if state.keep_awake_active {
                "Awake".into()
            } else {
                "Off".into()
            },
            state.keep_awake_active,
            Some(Rgba::from_hex(0xF59E0B)),
            HitAction::ToggleKeepAwake,
        ),
        (
            IconId::Monitor,
            "Screen Rec",
            "Win+Alt+R".into(),
            false,
            Some(Rgba::from_hex(0xEF4444)),
            HitAction::TriggerScreenRecord,
        ),
        (
            IconId::Globe,
            "Hotspot",
            "Mobile AP".into(),
            false,
            Some(Rgba::from_hex(0x0EA5E9)),
            HitAction::ToggleHotspot,
        ),
        (
            IconId::Scissors,
            "Screen Snip",
            "Capture".into(),
            false,
            None,
            HitAction::TriggerSnip,
        ),
        (
            IconId::Lock,
            "Lock PC",
            "Lock screen".into(),
            false,
            None,
            HitAction::LockScreen,
        ),
        (
            IconId::Trash,
            "Recycle Bin",
            "Empty bin".into(),
            false,
            Some(Rgba::from_hex(0xEF4444)),
            HitAction::EmptyRecycleBin,
        ),
        (
            IconId::Cpu,
            "Gamer HUD",
            if cfg.gamer_overlay_enabled {
                "Visible".into()
            } else {
                "Hidden".into()
            },
            cfg.gamer_overlay_enabled,
            Some(Rgba::from_hex(0x22C55E)),
            HitAction::ToggleGamerOverlay,
        ),
        (
            IconId::Dock,
            "Taskbar",
            cfg.taskbar_position.label().into(),
            cfg.taskbar_enabled,
            None,
            HitAction::ToggleTaskbarPosition,
        ),
        (
            IconId::Apps,
            "Shape",
            cfg.shape.label().into(),
            false,
            None,
            HitAction::ToggleShape,
        ),
    ];

    for (idx, (icon_id, title, sub, active, tint, action)) in items.into_iter().enumerate() {
        let tr = layout.rect(tile_nodes[idx]);
        let (tx, ty, cw, ch) = (tr.x, tr.y, tr.w, tr.h);
        let hovered = is_hovered(hover_pos, tx, ty, cw, ch);

        let accent_tint = tint.unwrap_or(palette.accent);
        let bg = if active {
            accent_tint.with_alpha(if hovered { 0.24 } else { 0.16 })
        } else if hovered {
            palette.ink(0.095)
        } else {
            palette.ink(0.045)
        };
        let border = if active {
            accent_tint.with_alpha(0.42)
        } else if hovered {
            palette.ink(0.18)
        } else {
            palette.ink(0.08)
        };
        canvas.fill_rounded_rect(tx, ty, cw, ch, 10.0 * scale, 10.0 * scale, bg);
        canvas.stroke_rounded_rect(tx, ty, cw, ch, 10.0 * scale, 10.0 * scale, hairline, border);

        let icon_col = if active {
            accent_tint
        } else if hovered {
            palette.text_primary
        } else {
            palette.text_secondary
        };
        icons::draw_icon(
            canvas,
            icon_id,
            tx + 17.0 * scale,
            ty + 15.5 * scale,
            15.5 * scale,
            icon_col,
            1.15 * scale,
        );
        canvas.draw_text(
            title,
            tx + 8.0 * scale,
            ty + ch * 0.45,
            cw - 14.0 * scale,
            15.0 * scale,
            font,
            10.0 * scale,
            true,
            palette.text_primary,
            TextAlign::Left,
        );
        canvas.draw_text(
            &sub,
            tx + 8.0 * scale,
            ty + ch * 0.70,
            cw - 14.0 * scale,
            13.0 * scale,
            font,
            8.6 * scale,
            false,
            if active {
                accent_tint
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
        canvas.fill_rounded_rect(
            x,
            y + 2.0 * scale,
            icon_w,
            h - 4.0 * scale,
            6.0 * scale,
            6.0 * scale,
            palette.ink(0.08),
        );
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
        15.5 * scale,
        if muted {
            palette.danger
        } else {
            palette.text_secondary
        },
        1.15 * scale,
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
            if muted {
                palette.text_muted
            } else {
                palette.accent
            },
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
        palette.ink(0.16)
    } else if hovered {
        palette.ink(0.09)
    } else {
        palette.ink(0.05)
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
            palette.ink(0.34)
        } else {
            palette.ink(0.18)
        },
    );
    icons::draw_icon(
        canvas,
        icon,
        x + w * 0.5,
        y + h * 0.5,
        (h * 0.62).clamp(13.0 * scale, 16.5 * scale),
        fg,
        1.15 * scale,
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
        palette.ink(0.16)
    } else if hovered {
        palette.ink(0.09)
    } else {
        palette.ink(0.05)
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
            palette.ink(0.34)
        } else {
            palette.ink(0.18)
        },
    );
    let icon_sz = (h * 0.58).clamp(12.5 * scale, 14.5 * scale);
    icons::draw_icon(
        canvas,
        icon,
        x + 13.0 * scale,
        y + h * 0.5,
        icon_sz,
        fg,
        1.15 * scale,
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
        palette.ink(0.16)
    } else if hovered {
        palette.ink(0.09)
    } else {
        palette.ink(0.05)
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
            palette.ink(0.34)
        } else {
            palette.ink(0.18)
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
