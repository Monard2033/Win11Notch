use windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F;

use crate::theme::Rgba;
use crate::win32::d2d::Canvas;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconId {
    Music,
    Globe,
    Bell,
    Terminal,
    Folder,
    Clipboard,
    Grid,
    Sliders,
    Apps,
    Phone,
    Headphones,
    Gear,
    Palette,
    Play,
    Pause,
    Prev,
    Next,
    VolumeHigh,
    VolumeMute,
    Mic,
    MicMute,
    Battery,
    Coffee,
    Eyedropper,
    Scissors,
    Pin,
    Lock,
    Trash,
    Moon,
    StartGrid,
    DragGrip,
    Clock,
    Search,
    ChevronLeft,
    ChevronRight,
    Close,
    Plus,
    Star,
    StarFilled,
    Timer,
    Download,
    Cpu,
    Brightness,
    Detach,
    Dock,
    Monitor,
    Laptop,
    Sparkles,
    Lyrics,
    Shield,
    Note,
    Copy,
    Power,
    Restart,
    ArrowRightToLine,
}

/// Draws a smooth, fixed-position, shape-conforming drop-shadow glow behind `IconId::Prev`
/// or `IconId::Next` by dilating the exact bar + triangle geometry in place with round strokes
/// (zero positional shift, zero circular halo, zero ghosting).
pub fn draw_transport_glow(
    canvas: &Canvas<'_>,
    id: IconId,
    cx: f32,
    cy: f32,
    size: f32,
    color: Rgba,
    scale: f32,
) {
    let p = |dx: f32, dy: f32| (cx + dx * size, cy + dy * size);
    let bar_w = (0.095 * size).max(1.4);
    let bar_h = 0.48 * size;
    let bar_y0 = cy - bar_h * 0.5 + bar_w * 0.5;
    let bar_y1 = cy + bar_h * 0.5 - bar_w * 0.5;

    let (bar_cx, tri) = match id {
        IconId::Prev => (
            (cx - 0.27 * size).round() + bar_w * 0.5,
            [p(0.26, -0.24), p(-0.12, 0.0), p(0.26, 0.24)],
        ),
        IconId::Next => (
            (cx + 0.175 * size).round() + bar_w * 0.5,
            [p(-0.26, -0.24), p(0.12, 0.0), p(-0.26, 0.24)],
        ),
        _ => return,
    };

    // 7 concentric in-place stroke dilations: smooth soft spread strictly hugging the icon silhouette
    for &(spread, alpha) in &[
        (16.0_f32, 0.022_f32),
        (12.5_f32, 0.032_f32),
        (9.5_f32, 0.045_f32),
        (7.0_f32, 0.060_f32),
        (4.8_f32, 0.075_f32),
        (3.0_f32, 0.090_f32),
        (1.6_f32, 0.105_f32),
    ] {
        let sw = spread * scale;
        let col = color.with_alpha(alpha * color.a);
        canvas.draw_line(bar_cx, bar_y0, bar_cx, bar_y1, bar_w + sw, col);
        canvas.stroke_polyline(&tri, sw, col, true);
    }
}

/// Snap a coordinate to a physical half-pixel center so 1px strokes render crisp on 1080p (1x DPI).
#[inline]
fn snap_half(v: f32) -> f32 {
    v.floor() + 0.5
}

/// Draw a crisp monochrome anti-aliased Lucide-grade vector icon centered at `(cx, cy)` within `size x size`.
///
/// Stroke weights are automatically calibrated into hairline range (~1.0–1.25px at small icon sizes,
/// matching `IconId::Lyrics`), and horizontal/vertical edges are snapped to half-pixels so icons stay
/// sharp on 96 DPI (1080p) displays without muddy 2px antialiasing smears.
pub fn draw_icon(
    canvas: &Canvas<'_>,
    icon: IconId,
    cx: f32,
    cy: f32,
    size: f32,
    color: Rgba,
    stroke_w: f32,
) {
    if size <= 1.0 || color.a <= 0.001 {
        return;
    }
    // Calibrate stroke width so small UI icons (11–18px) stay razor-sharp like `IconId::Lyrics`.
    let sw = if size <= 18.0 {
        (stroke_w * 0.72).clamp(1.0, 1.25)
    } else if size <= 24.0 {
        (stroke_w * 0.80).clamp(1.15, 1.55)
    } else {
        (stroke_w * 0.85).clamp(1.3, 2.1)
    };
    let thin = (sw * 0.90).max(1.0);
    // Pixel-align straight lines when stroke is near 1px so edges never straddle two physical pixels.
    let scx = snap_half(cx);
    let scy = snap_half(cy);
    let snap = |v: f32| if sw <= 1.45 { snap_half(v) } else { v };
    let p = |nx: f32, ny: f32| -> (f32, f32) { (cx + nx * size, cy + ny * size) };
    let sp = |nx: f32, ny: f32| -> (f32, f32) { (snap(cx + nx * size), snap(cy + ny * size)) };
    let pt = |nx: f32, ny: f32| -> D2D_POINT_2F {
        D2D_POINT_2F {
            x: cx + nx * size,
            y: cy + ny * size,
        }
    };

    match icon {
        IconId::Music => {
            // Crisp open-spaced double eighth note
            let nr = (0.095 * size).max(1.2);
            let x1 = snap(cx - 0.12 * size);
            let x2 = snap(cx + 0.23 * size);
            let y1 = snap(cy + 0.20 * size);
            let y2 = snap(cy + 0.14 * size);
            let t1 = snap(cy - 0.24 * size);
            let t2 = snap(cy - 0.32 * size);
            canvas.stroke_circle(x1 - nr * 0.78, y1, nr, sw, color);
            canvas.stroke_circle(x2 - nr * 0.78, y2, nr, sw, color);
            canvas.stroke_polyline(&[(x1, y1), (x1, t1), (x2, t2), (x2, y2)], sw, color, false);
        }

        IconId::Globe => {
            // Clean Lucide globe: outer circle + single equator + single sleek vertical ellipse
            // (removes the cramped center vertical axis that smeared at 13–15px on 1080p)
            let r = (0.37 * size).round();
            canvas.stroke_circle(scx, scy, r, sw, color);
            canvas.draw_line(scx - r + 0.5, scy, scx + r - 0.5, scy, thin, color);
            let mx = r * 0.44;
            stroke_bezier_arc(
                canvas,
                D2D_POINT_2F { x: scx, y: scy - r },
                D2D_POINT_2F {
                    x: scx - mx * 1.32,
                    y: scy - r * 0.46,
                },
                D2D_POINT_2F {
                    x: scx - mx * 1.32,
                    y: scy + r * 0.46,
                },
                D2D_POINT_2F { x: scx, y: scy + r },
                thin,
                color,
            );
            stroke_bezier_arc(
                canvas,
                D2D_POINT_2F { x: scx, y: scy - r },
                D2D_POINT_2F {
                    x: scx + mx * 1.32,
                    y: scy - r * 0.46,
                },
                D2D_POINT_2F {
                    x: scx + mx * 1.32,
                    y: scy + r * 0.46,
                },
                D2D_POINT_2F { x: scx, y: scy + r },
                thin,
                color,
            );
        }

        IconId::Bell => {
            // Smooth Lucide bell with open breathing room and crisp base bar
            let base_y = snap(cy + 0.16 * size);
            let top_y = snap(cy - 0.28 * size);
            let bw = 0.29 * size;
            stroke_bezier_arc(
                canvas,
                D2D_POINT_2F {
                    x: cx - bw,
                    y: base_y,
                },
                D2D_POINT_2F {
                    x: cx - bw * 0.72,
                    y: base_y - 0.10 * size,
                },
                D2D_POINT_2F {
                    x: cx - bw * 0.66,
                    y: top_y,
                },
                D2D_POINT_2F { x: scx, y: top_y },
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                D2D_POINT_2F { x: scx, y: top_y },
                D2D_POINT_2F {
                    x: cx + bw * 0.66,
                    y: top_y,
                },
                D2D_POINT_2F {
                    x: cx + bw * 0.72,
                    y: base_y - 0.10 * size,
                },
                D2D_POINT_2F {
                    x: cx + bw,
                    y: base_y,
                },
                sw,
                color,
            );
            canvas.draw_line(
                snap(cx - 0.34 * size),
                base_y,
                snap(cx + 0.34 * size),
                base_y,
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                D2D_POINT_2F {
                    x: scx - 0.09 * size,
                    y: base_y + 0.09 * size,
                },
                D2D_POINT_2F {
                    x: scx - 0.04 * size,
                    y: base_y + 0.19 * size,
                },
                D2D_POINT_2F {
                    x: scx + 0.04 * size,
                    y: base_y + 0.19 * size,
                },
                D2D_POINT_2F {
                    x: scx + 0.09 * size,
                    y: base_y + 0.09 * size,
                },
                sw,
                color,
            );
        }

        IconId::Terminal => {
            let l = snap(cx - 0.37 * size);
            let t = snap(cy - 0.27 * size);
            let r = snap(cx + 0.37 * size);
            let b = snap(cy + 0.27 * size);
            canvas.stroke_rounded_rect(l, t, r - l, b - t, 0.09 * size, 0.09 * size, sw, color);
            canvas.stroke_polyline(
                &[sp(-0.19, -0.10), sp(-0.05, 0.02), sp(-0.19, 0.14)],
                sw,
                color,
                false,
            );
            let uy = snap(cy + 0.14 * size);
            canvas.draw_line(
                snap(cx + 0.03 * size),
                uy,
                snap(cx + 0.21 * size),
                uy,
                sw,
                color,
            );
        }

        IconId::Folder => {
            let l = snap(cx - 0.36 * size);
            let r = snap(cx + 0.36 * size);
            let t = snap(cy - 0.24 * size);
            let tab_y = snap(cy - 0.13 * size);
            let b = snap(cy + 0.25 * size);
            let tab_x1 = snap(cx - 0.11 * size);
            let tab_x2 = snap(cx - 0.01 * size);
            let rad = (0.07 * size).clamp(1.0, 2.0);
            canvas.stroke_polyline(
                &[
                    (l, t + rad),
                    (l + rad, t),
                    (tab_x1, t),
                    (tab_x2, tab_y),
                    (r - rad, tab_y),
                    (r, tab_y + rad),
                    (r, b - rad),
                    (r - rad, b),
                    (l + rad, b),
                    (l, b - rad),
                ],
                sw,
                color,
                true,
            );
        }

        IconId::Clipboard => {
            let l = snap(cx - 0.28 * size);
            let r = snap(cx + 0.28 * size);
            let t = snap(cy - 0.26 * size);
            let b = snap(cy + 0.34 * size);
            let cl = snap(cx - 0.12 * size);
            let cr = snap(cx + 0.12 * size);
            let ct = snap(cy - 0.34 * size);
            let cb = snap(cy - 0.20 * size);
            // Draw outer board stopping cleanly at clip edges (no double-drawn overlap!)
            let rad = (0.07 * size).clamp(1.0, 2.0);
            canvas.stroke_polyline(
                &[
                    (cl, t),
                    (l + rad, t),
                    (l, t + rad),
                    (l, b - rad),
                    (l + rad, b),
                    (r - rad, b),
                    (r, b - rad),
                    (r, t + rad),
                    (r - rad, t),
                    (cr, t),
                ],
                sw,
                color,
                false,
            );
            canvas.stroke_rounded_rect(
                cl,
                ct,
                cr - cl,
                cb - ct,
                0.04 * size,
                0.04 * size,
                sw,
                color,
            );
            let ly1 = snap(cy - 0.02 * size);
            let ly2 = snap(cy + 0.14 * size);
            canvas.draw_line(
                snap(cx - 0.13 * size),
                ly1,
                snap(cx + 0.13 * size),
                ly1,
                thin,
                color,
            );
            canvas.draw_line(
                snap(cx - 0.13 * size),
                ly2,
                snap(cx + 0.07 * size),
                ly2,
                thin,
                color,
            );
        }

        IconId::Grid => {
            let s = (0.26 * size).round();
            let gap = (0.14 * size).round().max(2.0);
            let total = s * 2.0 + gap;
            let x0 = snap(cx - total * 0.5);
            let y0 = snap(cy - total * 0.5);
            let r = (0.06 * size).clamp(1.0, 2.0);
            canvas.stroke_rounded_rect(x0, y0, s, s, r, r, sw, color);
            canvas.stroke_rounded_rect(x0 + s + gap, y0, s, s, r, r, sw, color);
            canvas.stroke_rounded_rect(x0, y0 + s + gap, s, s, r, r, sw, color);
            canvas.stroke_rounded_rect(x0 + s + gap, y0 + s + gap, s, s, r, r, sw, color);
        }

        IconId::Sliders => {
            let l = snap(cx - 0.35 * size);
            let r = snap(cx + 0.35 * size);
            let kr = (0.075 * size).max(1.2);
            for (y_off, knob_x) in [(-0.23_f32, -0.10_f32), (0.0, 0.14), (0.23, -0.04)] {
                let y = snap(cy + y_off * size);
                let kx = snap(cx + knob_x * size);
                // Split lines around open hollow knob so nothing crowds inside
                canvas.draw_line(l, y, kx - kr, y, sw, color);
                canvas.draw_line(kx + kr, y, r, y, sw, color);
                canvas.stroke_circle(kx, y, kr, sw, color);
            }
        }

        IconId::Apps => {
            let r = (0.058 * size).clamp(0.9, 1.5);
            let step = (0.25 * size).round().max(3.0);
            for gy in [-1.0_f32, 0.0, 1.0] {
                for gx in [-1.0_f32, 0.0, 1.0] {
                    canvas.fill_circle(scx + gx * step, scy + gy * step, r, color);
                }
            }
        }

        IconId::Phone => {
            let l = snap(cx - 0.21 * size);
            let r = snap(cx + 0.21 * size);
            let t = snap(cy - 0.35 * size);
            let b = snap(cy + 0.35 * size);
            canvas.stroke_rounded_rect(l, t, r - l, b - t, 0.08 * size, 0.08 * size, sw, color);
            let hy = snap(cy + 0.23 * size);
            canvas.draw_line(
                snap(cx - 0.06 * size),
                hy,
                snap(cx + 0.06 * size),
                hy,
                sw,
                color,
            );
        }

        IconId::Headphones => {
            stroke_bezier_arc(
                canvas,
                pt(-0.31, 0.06),
                pt(-0.31, -0.35),
                pt(0.31, -0.35),
                pt(0.31, 0.06),
                sw,
                color,
            );
            let l = snap(cx - 0.34 * size);
            let r_ear = snap(cx + 0.20 * size);
            let ey = snap(cy + 0.02 * size);
            let ew = (0.14 * size).round().max(2.0);
            let eh = (0.26 * size).round().max(3.0);
            canvas.stroke_rounded_rect(l, ey, ew, eh, 0.05 * size, 0.05 * size, sw, color);
            canvas.stroke_rounded_rect(r_ear, ey, ew, eh, 0.05 * size, 0.05 * size, sw, color);
        }

        IconId::Gear => {
            // Clean single Lucide-style gear: crisp inner ring + slim well-separated outer teeth
            let r_in = (0.13 * size).max(1.6);
            let r_body = 0.25 * size;
            let r_tip = 0.38 * size;
            canvas.stroke_circle(scx, scy, r_in, sw, color);
            canvas.stroke_circle(scx, scy, r_body, sw, color);
            for i in 0..8 {
                let a = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (s, c) = a.sin_cos();
                canvas.draw_line(
                    scx + c * (r_body + 0.01 * size),
                    scy + s * (r_body + 0.01 * size),
                    scx + c * r_tip,
                    scy + s * r_tip,
                    sw,
                    color,
                );
            }
        }

        IconId::Palette => {
            // Razor-sharp minimalist Lucide palette: thin outer circle + 3 spacious distinct dots
            // (replaces the 4 tiny sub-pixel dots + overlapping thumb ring that blurred on 1080p)
            let r = (0.37 * size).round();
            canvas.stroke_circle(scx, scy, r, sw, color);
            let dot_r = (0.062 * size).clamp(1.0, 1.5);
            canvas.fill_circle(scx - r * 0.42, scy - r * 0.22, dot_r, color);
            canvas.fill_circle(scx + r * 0.02, scy - r * 0.46, dot_r, color);
            canvas.fill_circle(scx + r * 0.42, scy - r * 0.14, dot_r, color);
            // Crisp clean single hollow thumb dot at bottom-right
            canvas.stroke_circle(
                scx + r * 0.12,
                scy + r * 0.36,
                (0.095 * size).max(1.3),
                thin,
                color,
            );
        }

        IconId::Play => {
            canvas.fill_polygon(&[p(-0.18, -0.27), p(0.28, 0.0), p(-0.18, 0.27)], color);
        }

        IconId::Pause => {
            let bw = (0.13 * size).max(1.8);
            let bh = 0.54 * size;
            canvas.draw_rounded_bar((cx - 0.21 * size).round(), cy - bh * 0.5, bw, bh, color);
            canvas.draw_rounded_bar((cx + 0.08 * size).round(), cy - bh * 0.5, bw, bh, color);
        }

        IconId::Prev => {
            let bar_w = (0.095 * size).max(1.4);
            let bar_h = 0.48 * size;
            canvas.draw_rounded_bar(
                (cx - 0.27 * size).round(),
                cy - bar_h * 0.5,
                bar_w,
                bar_h,
                color,
            );
            canvas.fill_polygon(&[p(0.26, -0.24), p(-0.12, 0.0), p(0.26, 0.24)], color);
        }

        IconId::Next => {
            let bar_w = (0.095 * size).max(1.4);
            let bar_h = 0.48 * size;
            canvas.fill_polygon(&[p(-0.26, -0.24), p(0.12, 0.0), p(-0.26, 0.24)], color);
            canvas.draw_rounded_bar(
                (cx + 0.175 * size).round(),
                cy - bar_h * 0.5,
                bar_w,
                bar_h,
                color,
            );
        }

        IconId::VolumeHigh => {
            // Crisp Lucide open-outline speaker (replaces heavy filled blob!) + 2 spaced arcs
            let bx = snap(cx - 0.34 * size);
            let mx = snap(cx - 0.20 * size);
            let fx = snap(cx + 0.01 * size);
            let y_top = snap(cy - 0.11 * size);
            let y_bot = snap(cy + 0.11 * size);
            let y_hi = snap(cy - 0.27 * size);
            let y_lo = snap(cy + 0.27 * size);
            canvas.stroke_polyline(
                &[
                    (bx, y_top),
                    (mx, y_top),
                    (fx, y_hi),
                    (fx, y_lo),
                    (mx, y_bot),
                    (bx, y_bot),
                ],
                sw,
                color,
                true,
            );
            stroke_bezier_arc(
                canvas,
                D2D_POINT_2F {
                    x: fx + 0.13 * size,
                    y: cy - 0.13 * size,
                },
                D2D_POINT_2F {
                    x: fx + 0.22 * size,
                    y: cy - 0.05 * size,
                },
                D2D_POINT_2F {
                    x: fx + 0.22 * size,
                    y: cy + 0.05 * size,
                },
                D2D_POINT_2F {
                    x: fx + 0.13 * size,
                    y: cy + 0.13 * size,
                },
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                D2D_POINT_2F {
                    x: fx + 0.23 * size,
                    y: cy - 0.24 * size,
                },
                D2D_POINT_2F {
                    x: fx + 0.38 * size,
                    y: cy - 0.10 * size,
                },
                D2D_POINT_2F {
                    x: fx + 0.38 * size,
                    y: cy + 0.10 * size,
                },
                D2D_POINT_2F {
                    x: fx + 0.23 * size,
                    y: cy + 0.24 * size,
                },
                sw,
                color,
            );
        }

        IconId::VolumeMute => {
            // Crisp Lucide open-outline speaker + clean spaced X
            let bx = snap(cx - 0.34 * size);
            let mx = snap(cx - 0.20 * size);
            let fx = snap(cx + 0.01 * size);
            let y_top = snap(cy - 0.11 * size);
            let y_bot = snap(cy + 0.11 * size);
            let y_hi = snap(cy - 0.27 * size);
            let y_lo = snap(cy + 0.27 * size);
            canvas.stroke_polyline(
                &[
                    (bx, y_top),
                    (mx, y_top),
                    (fx, y_hi),
                    (fx, y_lo),
                    (mx, y_bot),
                    (bx, y_bot),
                ],
                sw,
                color,
                true,
            );
            canvas.draw_line(
                cx + 0.16 * size,
                cy - 0.11 * size,
                cx + 0.36 * size,
                cy + 0.11 * size,
                sw,
                color,
            );
            canvas.draw_line(
                cx + 0.36 * size,
                cy - 0.11 * size,
                cx + 0.16 * size,
                cy + 0.11 * size,
                sw,
                color,
            );
        }

        IconId::Mic => {
            let cw = (0.22 * size).round().max(3.0);
            let ch = (0.38 * size).round().max(5.0);
            canvas.stroke_rounded_rect(
                snap(scx - cw * 0.5),
                snap(cy - 0.34 * size),
                cw,
                ch,
                cw * 0.5,
                cw * 0.5,
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                D2D_POINT_2F {
                    x: scx - 0.24 * size,
                    y: cy - 0.01 * size,
                },
                D2D_POINT_2F {
                    x: scx - 0.24 * size,
                    y: cy + 0.27 * size,
                },
                D2D_POINT_2F {
                    x: scx + 0.24 * size,
                    y: cy + 0.27 * size,
                },
                D2D_POINT_2F {
                    x: scx + 0.24 * size,
                    y: cy - 0.01 * size,
                },
                sw,
                color,
            );
            let by = snap(cy + 0.35 * size);
            canvas.draw_line(scx, snap(cy + 0.21 * size), scx, by, sw, color);
            canvas.draw_line(
                snap(scx - 0.13 * size),
                by,
                snap(scx + 0.13 * size),
                by,
                sw,
                color,
            );
        }

        IconId::MicMute => {
            draw_icon(
                canvas,
                IconId::Mic,
                cx,
                cy,
                size,
                color.with_alpha(color.a * 0.48),
                stroke_w,
            );
            canvas.draw_line(
                cx - 0.32 * size,
                cy - 0.32 * size,
                cx + 0.32 * size,
                cy + 0.32 * size,
                sw,
                color,
            );
        }

        IconId::Battery => {
            let l = snap(cx - 0.36 * size);
            let t = snap(cy - 0.20 * size);
            let bw = (0.62 * size).round();
            let bh = (0.40 * size).round();
            canvas.stroke_rounded_rect(l, t, bw, bh, 0.07 * size, 0.07 * size, sw, color);
            canvas.fill_rounded_rect(
                l + 2.0,
                t + 2.0,
                (bw - 4.0) * 0.68,
                (bh - 4.0).max(1.5),
                1.0,
                1.0,
                color,
            );
            let cap_x = snap(l + bw + 2.0);
            canvas.draw_line(
                cap_x,
                snap(cy - 0.08 * size),
                cap_x,
                snap(cy + 0.08 * size),
                sw,
                color,
            );
        }

        IconId::Coffee => {
            let l = snap(cx - 0.28 * size);
            let t = snap(cy - 0.08 * size);
            let cw = (0.44 * size).round();
            let ch = (0.37 * size).round();
            canvas.stroke_rounded_rect(l, t, cw, ch, 0.05 * size, 0.12 * size, sw, color);
            stroke_bezier_arc(
                canvas,
                D2D_POINT_2F {
                    x: l + cw,
                    y: t + ch * 0.16,
                },
                D2D_POINT_2F {
                    x: l + cw + 0.18 * size,
                    y: t + ch * 0.16,
                },
                D2D_POINT_2F {
                    x: l + cw + 0.18 * size,
                    y: t + ch * 0.72,
                },
                D2D_POINT_2F {
                    x: l + cw,
                    y: t + ch * 0.72,
                },
                sw,
                color,
            );
            let sy0 = snap(t - 0.10 * size);
            let sy1 = snap(t - 0.24 * size);
            let sx1 = snap(l + cw * 0.32);
            let sx2 = snap(l + cw * 0.68);
            canvas.draw_line(sx1, sy0, sx1, sy1, thin, color);
            canvas.draw_line(sx2, sy0, sx2, sy1, thin, color);
        }

        IconId::Eyedropper => {
            canvas.stroke_polyline(
                &[
                    p(-0.28, 0.28),
                    p(-0.22, 0.10),
                    p(0.09, -0.21),
                    p(0.21, -0.09),
                    p(-0.10, 0.22),
                ],
                sw,
                color,
                true,
            );
            canvas.draw_line(
                cx + 0.04 * size,
                cy - 0.27 * size,
                cx + 0.27 * size,
                cy - 0.04 * size,
                sw,
                color,
            );
            canvas.stroke_circle(cx + 0.23 * size, cy - 0.23 * size, 0.095 * size, sw, color);
        }

        IconId::Scissors => {
            let hr = (0.105 * size).max(1.3);
            canvas.stroke_circle(cx - 0.21 * size, cy - 0.18 * size, hr, sw, color);
            canvas.stroke_circle(cx - 0.21 * size, cy + 0.18 * size, hr, sw, color);
            canvas.draw_line(
                cx - 0.11 * size,
                cy - 0.11 * size,
                cx + 0.30 * size,
                cy + 0.20 * size,
                sw,
                color,
            );
            canvas.draw_line(
                cx - 0.11 * size,
                cy + 0.11 * size,
                cx + 0.30 * size,
                cy - 0.20 * size,
                sw,
                color,
            );
        }

        IconId::Pin => {
            let ty = snap(cy - 0.29 * size);
            let hy = snap(cy + 0.08 * size);
            canvas.draw_line(
                snap(scx - 0.16 * size),
                ty,
                snap(scx + 0.16 * size),
                ty,
                sw,
                color,
            );
            canvas.stroke_polyline(
                &[
                    (snap(scx - 0.11 * size), ty),
                    (snap(scx - 0.11 * size), snap(cy - 0.04 * size)),
                    (snap(scx - 0.23 * size), hy),
                    (snap(scx + 0.23 * size), hy),
                    (snap(scx + 0.11 * size), snap(cy - 0.04 * size)),
                    (snap(scx + 0.11 * size), ty),
                ],
                sw,
                color,
                false,
            );
            canvas.draw_line(scx, hy, scx, snap(cy + 0.34 * size), sw, color);
        }

        IconId::Power => {
            let r = (0.33 * size).round();
            let pts: Vec<(f32, f32)> = (0..=28)
                .map(|k| {
                    let a = (128.0 + 284.0 * k as f32 / 28.0_f32).to_radians();
                    (scx + r * a.cos(), scy + 0.03 * size - r * a.sin())
                })
                .collect();
            canvas.stroke_polyline(&pts, sw, color, false);
            canvas.draw_line(
                scx,
                snap(cy - 0.38 * size),
                scx,
                snap(cy - 0.02 * size),
                sw,
                color,
            );
        }

        IconId::Restart => {
            let r = (0.31 * size).round();
            let pts: Vec<(f32, f32)> = (0..=28)
                .map(|k| {
                    let a = (58.0 - 296.0 * k as f32 / 28.0_f32).to_radians();
                    (scx + r * a.cos(), scy - r * a.sin())
                })
                .collect();
            canvas.stroke_polyline(&pts, sw, color, false);
            let ex = scx + r * (58.0_f32).to_radians().cos();
            let ey = scy - r * (58.0_f32).to_radians().sin();
            let h = 0.17 * size;
            canvas.stroke_polyline(
                &[
                    (ex - h, ey - 0.02 * size),
                    (ex + 0.01 * size, ey),
                    (ex + 0.03 * size, ey - h),
                ],
                sw,
                color,
                false,
            );
        }

        IconId::Lock => {
            let l = snap(cx - 0.25 * size);
            let t = snap(cy - 0.04 * size);
            let bw = (0.50 * size).round();
            let bh = (0.37 * size).round();
            canvas.stroke_rounded_rect(l, t, bw, bh, 0.07 * size, 0.07 * size, sw, color);
            let sh = bw * 0.32;
            stroke_bezier_arc(
                canvas,
                D2D_POINT_2F { x: scx - sh, y: t },
                D2D_POINT_2F {
                    x: scx - sh,
                    y: cy - 0.34 * size,
                },
                D2D_POINT_2F {
                    x: scx + sh,
                    y: cy - 0.34 * size,
                },
                D2D_POINT_2F { x: scx + sh, y: t },
                sw,
                color,
            );
            canvas.draw_line(
                scx,
                snap(t + bh * 0.38),
                scx,
                snap(t + bh * 0.64),
                sw,
                color,
            );
        }

        IconId::Trash => {
            // Razor-sharp Lucide trash can: crisp half-pixel horizontal lid + clean open trapezoid
            // + single centered minimal inner rib or two widely spaced straight vertical bars
            let lid_y = snap(cy - 0.19 * size);
            let top_l = snap(cx - 0.31 * size);
            let top_r = snap(cx + 0.31 * size);
            canvas.draw_line(top_l, lid_y, top_r, lid_y, sw, color);

            let hl = snap(cx - 0.10 * size);
            let hr = snap(cx + 0.10 * size);
            let ht = snap(cy - 0.32 * size);
            canvas.stroke_polyline(
                &[(hl, lid_y), (hl, ht), (hr, ht), (hr, lid_y)],
                sw,
                color,
                false,
            );

            let bl = snap(cx - 0.21 * size);
            let br = snap(cx + 0.21 * size);
            let bot_y = snap(cy + 0.31 * size);
            let rad = (0.06 * size).clamp(1.0, 2.0);
            canvas.stroke_polyline(
                &[
                    (bl, lid_y),
                    (bl, bot_y - rad),
                    (bl + rad, bot_y),
                    (br - rad, bot_y),
                    (br, bot_y - rad),
                    (br, lid_y),
                ],
                sw,
                color,
                false,
            );
            // Two widely spaced, perfectly vertical half-pixel bars (zero slanting mud!)
            let ix1 = snap(scx - 0.085 * size);
            let ix2 = snap(scx + 0.085 * size);
            let iy0 = snap(lid_y + 0.12 * size);
            let iy1 = snap(bot_y - 0.12 * size);
            if (ix2 - ix1) >= 2.5 && (iy1 - iy0) >= 2.5 {
                canvas.draw_line(ix1, iy0, ix1, iy1, thin, color);
                canvas.draw_line(ix2, iy0, ix2, iy1, thin, color);
            }
        }

        IconId::Moon => {
            // Smooth cubic-bezier crescent moon (replaces jagged straight-line polygon!)
            stroke_bezier_arc(
                canvas,
                pt(0.08, -0.32),
                pt(-0.34, -0.26),
                pt(-0.34, 0.28),
                pt(0.14, 0.30),
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                pt(0.08, -0.32),
                pt(-0.08, -0.10),
                pt(-0.04, 0.18),
                pt(0.14, 0.30),
                sw,
                color,
            );
        }

        IconId::StartGrid => {
            let s = (0.28 * size).round();
            let gap = (0.12 * size).round().max(1.5);
            let total = s * 2.0 + gap;
            let x0 = (cx - total * 0.5).round();
            let y0 = (cy - total * 0.5).round();
            let r = (0.04 * size).clamp(0.5, 1.5);
            canvas.fill_rounded_rect(x0, y0, s, s, r, r, color);
            canvas.fill_rounded_rect(x0 + s + gap, y0, s, s, r, r, color);
            canvas.fill_rounded_rect(x0, y0 + s + gap, s, s, r, r, color);
            canvas.fill_rounded_rect(x0 + s + gap, y0 + s + gap, s, s, r, r, color);
        }

        IconId::DragGrip => {
            let r = (0.055 * size).clamp(0.8, 1.3);
            let dy = (0.22 * size).round().max(2.5);
            let dx = (0.12 * size).round().max(2.0);
            for gy in [-1.0_f32, 0.0, 1.0] {
                for gx in [-1.0_f32, 1.0] {
                    canvas.fill_circle(scx + gx * dx, scy + gy * dy, r, color);
                }
            }
        }

        IconId::Clock => {
            let r = (0.35 * size).round();
            canvas.stroke_circle(scx, scy, r, sw, color);
            canvas.stroke_polyline(
                &[
                    (scx, snap(scy - r * 0.56)),
                    (scx, scy),
                    (cx + r * 0.44, cy + r * 0.24),
                ],
                sw,
                color,
                false,
            );
        }

        IconId::Search => {
            let r = (0.24 * size).round();
            let ocx = snap(cx - 0.08 * size);
            let ocy = snap(cy - 0.08 * size);
            canvas.stroke_circle(ocx, ocy, r, sw, color);
            let d = r * 0.72;
            canvas.draw_line(
                ocx + d,
                ocy + d,
                cx + 0.32 * size,
                cy + 0.32 * size,
                sw,
                color,
            );
        }

        IconId::ChevronLeft => {
            canvas.stroke_polyline(
                &[p(0.14, -0.26), p(-0.14, 0.0), p(0.14, 0.26)],
                sw,
                color,
                false,
            );
        }

        IconId::ChevronRight => {
            canvas.stroke_polyline(
                &[p(-0.14, -0.26), p(0.14, 0.0), p(-0.14, 0.26)],
                sw,
                color,
                false,
            );
        }

        IconId::ArrowRightToLine => {
            // Crisp vector arrow-to-bar (replaces blurry Unicode `↦` on the Window Snap Next button!)
            let x_l = snap(cx - 0.30 * size);
            let x_mid = snap(cx + 0.12 * size);
            let x_bar = snap(cx + 0.30 * size);
            canvas.draw_line(x_l, scy, x_mid, scy, sw, color);
            canvas.stroke_polyline(
                &[
                    (cx - 0.06 * size, cy - 0.20 * size),
                    (x_mid, scy),
                    (cx - 0.06 * size, cy + 0.20 * size),
                ],
                sw,
                color,
                false,
            );
            canvas.draw_line(
                x_bar,
                snap(cy - 0.24 * size),
                x_bar,
                snap(cy + 0.24 * size),
                sw,
                color,
            );
        }

        IconId::Close => {
            let d = 0.24 * size;
            canvas.draw_line(cx - d, cy - d, cx + d, cy + d, sw, color);
            canvas.draw_line(cx + d, cy - d, cx - d, cy + d, sw, color);
        }

        IconId::Plus => {
            let d = (0.28 * size).round();
            canvas.draw_line(scx - d, scy, scx + d, scy, sw, color);
            canvas.draw_line(scx, scy - d, scx, scy + d, sw, color);
        }

        IconId::Star => {
            let pts = star_points(cx, cy, 0.36 * size, 0.15 * size);
            canvas.stroke_polyline(&pts, sw, color, true);
        }

        IconId::StarFilled => {
            let pts = star_points(cx, cy, 0.36 * size, 0.15 * size);
            canvas.fill_polygon(&pts, color);
        }

        IconId::Timer => {
            let r = (0.30 * size).round();
            let t_cy = snap(cy + 0.04 * size);
            let top_y = snap(t_cy - r - 0.08 * size);
            canvas.draw_line(
                snap(scx - 0.12 * size),
                top_y,
                snap(scx + 0.12 * size),
                top_y,
                sw,
                color,
            );
            canvas.stroke_circle(scx, t_cy, r, sw, color);
            canvas.draw_line(scx, t_cy, scx + r * 0.44, t_cy - r * 0.44, sw, color);
        }

        IconId::Download => {
            let arrow_tip = snap(cy + 0.14 * size);
            let tray_y = snap(cy + 0.30 * size);
            let tl = snap(cx - 0.30 * size);
            let tr = snap(cx + 0.30 * size);
            canvas.draw_line(scx, snap(cy - 0.30 * size), scx, arrow_tip, sw, color);
            canvas.stroke_polyline(
                &[
                    (cx - 0.18 * size, cy - 0.02 * size),
                    (scx, arrow_tip),
                    (cx + 0.18 * size, cy - 0.02 * size),
                ],
                sw,
                color,
                false,
            );
            canvas.stroke_polyline(
                &[
                    (tl, snap(cy + 0.15 * size)),
                    (tl, tray_y),
                    (tr, tray_y),
                    (tr, snap(cy + 0.15 * size)),
                ],
                sw,
                color,
                false,
            );
        }

        IconId::Cpu => {
            // Pixel-aligned Lucide CPU chip with spacious pins
            let hw = (0.22 * size).round();
            let l = snap(scx - hw);
            let t = snap(scy - hw);
            let r = snap(scx + hw);
            let b = snap(scy + hw);
            canvas.stroke_rounded_rect(l, t, r - l, b - t, 0.05 * size, 0.05 * size, sw, color);
            let iw = (0.09 * size).round().max(1.5);
            canvas.stroke_rounded_rect(
                snap(scx - iw),
                snap(scy - iw),
                (iw * 2.0).max(2.0),
                (iw * 2.0).max(2.0),
                0.5,
                0.5,
                thin,
                color,
            );
            let pin = (0.11 * size).round().max(1.5);
            let off = (0.10 * size).round().max(1.5);
            for d in [-off, off] {
                let px = snap(scx + d);
                let py = snap(scy + d);
                canvas.draw_line(px, t - pin, px, t, thin, color);
                canvas.draw_line(px, b, px, b + pin, thin, color);
                canvas.draw_line(l - pin, py, l, py, thin, color);
                canvas.draw_line(r, py, r + pin, py, thin, color);
            }
        }

        IconId::Detach => {
            let l = snap(cx - 0.28 * size);
            let r = snap(cx + 0.28 * size);
            let t = snap(cy - 0.28 * size);
            let b = snap(cy + 0.28 * size);
            canvas.stroke_polyline(
                &[
                    (snap(cx + 0.04 * size), t),
                    (l, t),
                    (l, b),
                    (r, b),
                    (r, snap(cy - 0.04 * size)),
                ],
                sw,
                color,
                false,
            );
            canvas.draw_line(scx, scy, cx + 0.30 * size, cy - 0.30 * size, sw, color);
            canvas.stroke_polyline(
                &[p(0.11, -0.30), p(0.30, -0.30), p(0.30, -0.11)],
                sw,
                color,
                false,
            );
        }

        IconId::Dock => {
            let l = snap(cx - 0.34 * size);
            let r = snap(cx + 0.34 * size);
            let t = snap(cy - 0.26 * size);
            let b = snap(cy + 0.26 * size);
            canvas.stroke_rounded_rect(l, t, r - l, b - t, 0.07 * size, 0.07 * size, sw, color);
            let bar_y = snap(b - 0.11 * size);
            canvas.draw_line(
                snap(l + 0.11 * size),
                bar_y,
                snap(r - 0.11 * size),
                bar_y,
                sw,
                color,
            );
        }

        IconId::Monitor => {
            let l = snap(cx - 0.36 * size);
            let r = snap(cx + 0.36 * size);
            let t = snap(cy - 0.28 * size);
            let b = snap(cy + 0.18 * size);
            canvas.stroke_rounded_rect(l, t, r - l, b - t, 0.06 * size, 0.06 * size, sw, color);
            let foot_y = snap(cy + 0.32 * size);
            canvas.draw_line(scx, b, scx, foot_y, sw, color);
            canvas.draw_line(
                snap(scx - 0.18 * size),
                foot_y,
                snap(scx + 0.18 * size),
                foot_y,
                sw,
                color,
            );
        }

        IconId::Sparkles => {
            // Smooth curved Lucide 4-point sparkle + clean minimal secondary cross-star
            stroke_bezier_arc(
                canvas,
                pt(-0.08, -0.36),
                pt(-0.08, -0.06),
                pt(-0.06, -0.02),
                pt(0.26, -0.02),
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                pt(0.26, -0.02),
                pt(-0.06, -0.02),
                pt(-0.08, 0.02),
                pt(-0.08, 0.32),
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                pt(-0.08, 0.32),
                pt(-0.08, 0.02),
                pt(-0.10, -0.02),
                pt(-0.40, -0.02),
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                pt(-0.40, -0.02),
                pt(-0.10, -0.02),
                pt(-0.08, -0.06),
                pt(-0.08, -0.36),
                sw,
                color,
            );
            let sx = snap(cx + 0.25 * size);
            let sy = snap(cy - 0.24 * size);
            let sr = (0.09 * size).round().max(1.5);
            canvas.draw_line(sx, sy - sr, sx, sy + sr, thin, color);
            canvas.draw_line(sx - sr, sy, sx + sr, sy, thin, color);
        }

        IconId::Lyrics => {
            // Reference gold-standard crisp SVG-style speech bubble with pixel-aligned straight lyric lines
            let left = (cx - 0.39 * size).round() + 0.5;
            let top = (cy - 0.34 * size).round() + 0.5;
            let right = (cx + 0.39 * size).round() - 0.5;
            let bot = (cy + 0.22 * size).round() - 0.5;
            let tail_tip_x = (cx - 0.24 * size).round() + 0.5;
            let tail_tip_y = (cy + 0.38 * size).round() - 0.5;
            let tail_left = (cx - 0.22 * size).round() + 0.5;
            let tail_right = (cx - 0.04 * size).round() + 0.5;
            let rad = (0.11 * size).clamp(1.2, 2.6);

            canvas.stroke_polyline(
                &[
                    (tail_left, bot),
                    (left + rad, bot),
                    (left, bot - rad),
                    (left, top + rad),
                    (left + rad, top),
                    (right - rad, top),
                    (right, top + rad),
                    (right, bot - rad),
                    (right - rad, bot),
                    (tail_right, bot),
                    (tail_tip_x, tail_tip_y),
                    (tail_left, bot),
                ],
                sw,
                color,
                false,
            );

            let y1 = (top + (bot - top) * 0.36).round() + 0.5;
            let y2 = (top + (bot - top) * 0.68).round() + 0.5;
            let lx = (cx - 0.21 * size).round() + 0.5;
            let rx1 = (cx + 0.21 * size).round() - 0.5;
            let rx2 = (cx + 0.07 * size).round() - 0.5;
            canvas.draw_line(lx, y1, rx1, y1, sw, color);
            canvas.draw_line(lx, y2, rx2, y2, sw, color);
        }

        IconId::Brightness => {
            canvas.stroke_circle(scx, scy, (0.17 * size).max(2.0), sw, color);
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (cs, sn) = (ang.cos(), ang.sin());
                let r0 = 0.29 * size;
                let r1 = 0.40 * size;
                canvas.draw_line(
                    scx + cs * r0,
                    scy + sn * r0,
                    scx + cs * r1,
                    scy + sn * r1,
                    sw,
                    color,
                );
            }
        }

        IconId::Laptop => {
            let l = snap(cx - 0.30 * size);
            let r = snap(cx + 0.30 * size);
            let t = snap(cy - 0.27 * size);
            let b = snap(cy + 0.14 * size);
            canvas.stroke_rounded_rect(l, t, r - l, b - t, 0.05 * size, 0.05 * size, sw, color);
            let ky = snap(cy + 0.25 * size);
            canvas.draw_line(
                snap(cx - 0.40 * size),
                ky,
                snap(cx + 0.40 * size),
                ky,
                sw,
                color,
            );
        }

        IconId::Shield => {
            stroke_bezier_arc(
                canvas,
                pt(0.0, -0.35),
                pt(0.14, -0.27),
                pt(0.28, -0.24),
                pt(0.28, -0.22),
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                pt(0.28, -0.22),
                pt(0.28, 0.08),
                pt(0.18, 0.25),
                pt(0.0, 0.35),
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                pt(0.0, 0.35),
                pt(-0.18, 0.25),
                pt(-0.28, 0.08),
                pt(-0.28, -0.22),
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                pt(-0.28, -0.22),
                pt(-0.28, -0.24),
                pt(-0.14, -0.27),
                pt(0.0, -0.35),
                sw,
                color,
            );
            canvas.stroke_circle(scx, scy - 0.03 * size, (0.065 * size).max(1.0), thin, color);
            canvas.draw_line(scx, scy + 0.035 * size, scx, scy + 0.14 * size, thin, color);
        }

        IconId::Note => {
            let l = snap(cx - 0.32 * size);
            let t = snap(cy - 0.33 * size);
            let r = snap(cx + 0.28 * size);
            let b = snap(cy + 0.33 * size);
            canvas.stroke_polyline(
                &[
                    (snap(cx + 0.14 * size), t),
                    (l, t),
                    (l, b),
                    (r, b),
                    (r, snap(cy + 0.04 * size)),
                ],
                sw,
                color,
                false,
            );
            let lx = snap(cx - 0.18 * size);
            canvas.draw_line(
                lx,
                snap(cy - 0.13 * size),
                snap(cx + 0.02 * size),
                snap(cy - 0.13 * size),
                thin,
                color,
            );
            canvas.draw_line(
                lx,
                snap(cy + 0.03 * size),
                snap(cx - 0.02 * size),
                snap(cy + 0.03 * size),
                thin,
                color,
            );
            canvas.draw_line(
                lx,
                snap(cy + 0.18 * size),
                snap(cx + 0.12 * size),
                snap(cy + 0.18 * size),
                thin,
                color,
            );
            canvas.draw_line(
                cx + 0.05 * size,
                cy + 0.03 * size,
                cx + 0.35 * size,
                cy - 0.27 * size,
                sw,
                color,
            );
        }

        IconId::Copy => {
            let s = (0.46 * size).round();
            let rad = (0.07 * size).clamp(1.0, 2.0);
            let fx = snap(cx - 0.10 * size);
            let fy = snap(cy - 0.10 * size);
            canvas.stroke_rounded_rect(fx, fy, s, s, rad, rad, sw, color);
            let bl = snap(cx - 0.34 * size);
            let bt = snap(cy - 0.34 * size);
            canvas.stroke_polyline(
                &[
                    (fx - 1.5, snap(cy + 0.10 * size)),
                    (bl, snap(cy + 0.10 * size)),
                    (bl, bt),
                    (snap(cx + 0.10 * size), bt),
                    (snap(cx + 0.10 * size), fy - 1.5),
                ],
                sw,
                color,
                false,
            );
        }
    }
}

fn star_points(cx: f32, cy: f32, outer_r: f32, inner_r: f32) -> [(f32, f32); 10] {
    let mut pts = [(0.0, 0.0); 10];
    for (i, slot) in pts.iter_mut().enumerate() {
        let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 5.0;
        let r = if i % 2 == 0 { outer_r } else { inner_r };
        *slot = (cx + angle.cos() * r, cy + angle.sin() * r);
    }
    pts
}

fn stroke_bezier_arc(
    canvas: &Canvas<'_>,
    p0: D2D_POINT_2F,
    p1: D2D_POINT_2F,
    p2: D2D_POINT_2F,
    p3: D2D_POINT_2F,
    stroke_w: f32,
    color: Rgba,
) {
    // 20-step cubic Bezier subdivision for silky-smooth anti-aliased curves on 1080p–4K displays.
    const STEPS: usize = 20;
    let mut pts = [(0.0_f32, 0.0_f32); STEPS + 1];
    for (i, slot) in pts.iter_mut().enumerate() {
        let t = i as f32 / STEPS as f32;
        let u = 1.0 - t;
        let u2 = u * u;
        let t2 = t * t;
        let x = u2 * u * p0.x + 3.0 * u2 * t * p1.x + 3.0 * u * t2 * p2.x + t2 * t * p3.x;
        let y = u2 * u * p0.y + 3.0 * u2 * t * p1.y + 3.0 * u * t2 * p2.y + t2 * t * p3.y;
        *slot = (x, y);
    }
    canvas.stroke_polyline(&pts, stroke_w, color, false);
}
