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
}

/// Draw a 100% monochrome anti-aliased vector icon centered at `(cx, cy)` within `size x size`.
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
    let sw = stroke_w.max(1.0);
    let p = |nx: f32, ny: f32| -> (f32, f32) { (cx + nx * size, cy + ny * size) };
    let pt = |nx: f32, ny: f32| -> D2D_POINT_2F {
        D2D_POINT_2F {
            x: cx + nx * size,
            y: cy + ny * size,
        }
    };

    match icon {
        IconId::Music => {
            // Double eighth note
            canvas.fill_circle(cx - 0.19 * size, cy + 0.22 * size, 0.105 * size, color);
            canvas.fill_circle(cx + 0.16 * size, cy + 0.16 * size, 0.105 * size, color);
            canvas.stroke_polyline(
                &[
                    p(-0.10, 0.22),
                    p(-0.10, -0.24),
                    p(0.25, -0.32),
                    p(0.25, 0.16),
                ],
                sw,
                color,
                false,
            );
            canvas.draw_line(
                cx - 0.10 * size,
                cy - 0.13 * size,
                cx + 0.25 * size,
                cy - 0.21 * size,
                sw,
                color,
            );
        }

        IconId::Globe => {
            let r = 0.36 * size;
            canvas.stroke_circle(cx, cy, r, sw, color);
            canvas.draw_line(cx - r, cy, cx + r, cy, sw * 0.85, color);
            canvas.draw_line(cx, cy - r, cx, cy + r, sw * 0.85, color);
            // Vertical meridian curves
            stroke_bezier_arc(
                canvas,
                pt(0.0, -0.36),
                pt(-0.22, -0.18),
                pt(-0.22, 0.18),
                pt(0.0, 0.36),
                sw * 0.85,
                color,
            );
            stroke_bezier_arc(
                canvas,
                pt(0.0, -0.36),
                pt(0.22, -0.18),
                pt(0.22, 0.18),
                pt(0.0, 0.36),
                sw * 0.85,
                color,
            );
        }

        IconId::Bell => {
            // Bell dome + flare + clapper
            let pts = [
                p(-0.26, 0.16),
                p(-0.20, -0.10),
                p(-0.12, -0.26),
                p(0.0, -0.30),
                p(0.12, -0.26),
                p(0.20, -0.10),
                p(0.26, 0.16),
            ];
            canvas.stroke_polyline(&pts, sw, color, false);
            canvas.draw_line(
                cx - 0.32 * size,
                cy + 0.16 * size,
                cx + 0.32 * size,
                cy + 0.16 * size,
                sw,
                color,
            );
            canvas.draw_line(
                cx,
                cy - 0.36 * size,
                cx,
                cy - 0.30 * size,
                sw,
                color,
            );
            canvas.stroke_polyline(
                &[p(-0.08, 0.24), p(0.0, 0.31), p(0.08, 0.24)],
                sw,
                color,
                false,
            );
        }

        IconId::Terminal => {
            canvas.stroke_rounded_rect(
                cx - 0.38 * size,
                cy - 0.28 * size,
                0.76 * size,
                0.56 * size,
                0.10 * size,
                0.10 * size,
                sw,
                color,
            );
            canvas.stroke_polyline(
                &[p(-0.20, -0.10), p(-0.06, 0.02), p(-0.20, 0.14)],
                sw,
                color,
                false,
            );
            canvas.draw_line(
                cx + 0.02 * size,
                cy + 0.14 * size,
                cx + 0.22 * size,
                cy + 0.14 * size,
                sw,
                color,
            );
        }

        IconId::Folder => {
            let pts = [
                p(-0.36, -0.24),
                p(-0.10, -0.24),
                p(-0.02, -0.14),
                p(0.36, -0.14),
                p(0.36, 0.26),
                p(-0.36, 0.26),
            ];
            canvas.stroke_polyline(&pts, sw, color, true);
        }

        IconId::Clipboard => {
            canvas.stroke_rounded_rect(
                cx - 0.28 * size,
                cy - 0.28 * size,
                0.56 * size,
                0.64 * size,
                0.08 * size,
                0.08 * size,
                sw,
                color,
            );
            canvas.stroke_rounded_rect(
                cx - 0.12 * size,
                cy - 0.36 * size,
                0.24 * size,
                0.12 * size,
                0.04 * size,
                0.04 * size,
                sw,
                color,
            );
            canvas.draw_line(
                cx - 0.14 * size,
                cy - 0.04 * size,
                cx + 0.14 * size,
                cy - 0.04 * size,
                sw * 0.85,
                color,
            );
            canvas.draw_line(
                cx - 0.14 * size,
                cy + 0.12 * size,
                cx + 0.10 * size,
                cy + 0.12 * size,
                sw * 0.85,
                color,
            );
        }

        IconId::Grid => {
            let s = 0.26 * size;
            let r = 0.06 * size;
            let o = 0.32 * size;
            canvas.stroke_rounded_rect(cx - o, cy - o, s, s, r, r, sw, color);
            canvas.stroke_rounded_rect(cx + o - s, cy - o, s, s, r, r, sw, color);
            canvas.stroke_rounded_rect(cx - o, cy + o - s, s, s, r, r, sw, color);
            canvas.stroke_rounded_rect(cx + o - s, cy + o - s, s, s, r, r, sw, color);
        }

        IconId::Sliders => {
            for (y_off, knob_x) in [(-0.22, -0.12), (0.0, 0.16), (0.22, -0.04)] {
                let y = cy + y_off * size;
                canvas.draw_line(cx - 0.34 * size, y, cx + 0.34 * size, y, sw, color);
                canvas.fill_circle(cx + knob_x * size, y, 0.07 * size, color);
            }
        }

        IconId::Apps => {
            // 3x3 rounded dots
            let r = 0.065 * size;
            for gy in [-0.24, 0.0, 0.24] {
                for gx in [-0.24, 0.0, 0.24] {
                    canvas.fill_circle(cx + gx * size, cy + gy * size, r, color);
                }
            }
        }

        IconId::Phone => {
            canvas.stroke_rounded_rect(
                cx - 0.22 * size,
                cy - 0.36 * size,
                0.44 * size,
                0.72 * size,
                0.09 * size,
                0.09 * size,
                sw,
                color,
            );
            canvas.draw_line(
                cx - 0.07 * size,
                cy + 0.25 * size,
                cx + 0.07 * size,
                cy + 0.25 * size,
                sw,
                color,
            );
        }

        IconId::Headphones => {
            stroke_bezier_arc(
                canvas,
                pt(-0.32, 0.06),
                pt(-0.32, -0.36),
                pt(0.32, -0.36),
                pt(0.32, 0.06),
                sw,
                color,
            );
            canvas.stroke_rounded_rect(
                cx - 0.36 * size,
                cy + 0.02 * size,
                0.15 * size,
                0.28 * size,
                0.06 * size,
                0.06 * size,
                sw,
                color,
            );
            canvas.stroke_rounded_rect(
                cx + 0.21 * size,
                cy + 0.02 * size,
                0.15 * size,
                0.28 * size,
                0.06 * size,
                0.06 * size,
                sw,
                color,
            );
        }

        IconId::Gear => {
            canvas.stroke_circle(cx, cy, 0.14 * size, sw, color);
            canvas.stroke_circle(cx, cy, 0.27 * size, sw, color);
            for i in 0..8 {
                let a = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (s, c) = a.sin_cos();
                canvas.draw_line(
                    cx + c * 0.27 * size,
                    cy + s * 0.27 * size,
                    cx + c * 0.38 * size,
                    cy + s * 0.38 * size,
                    sw * 1.1,
                    color,
                );
            }
        }

        IconId::Palette => {
            canvas.stroke_circle(cx, cy, 0.34 * size, sw, color);
            let dot_r = 0.055 * size;
            canvas.fill_circle(cx - 0.14 * size, cy - 0.10 * size, dot_r, color);
            canvas.fill_circle(cx + 0.02 * size, cy - 0.17 * size, dot_r, color);
            canvas.fill_circle(cx + 0.16 * size, cy - 0.04 * size, dot_r, color);
            canvas.stroke_circle(cx + 0.10 * size, cy + 0.14 * size, 0.07 * size, sw, color);
        }

        IconId::Play => {
            canvas.fill_polygon(&[p(-0.20, -0.28), p(0.28, 0.0), p(-0.20, 0.28)], color);
        }

        IconId::Pause => {
            let bw = 0.14 * size;
            let bh = 0.56 * size;
            canvas.draw_rounded_bar(cx - 0.22 * size, cy - bh * 0.5, bw, bh, color);
            canvas.draw_rounded_bar(cx + 0.08 * size, cy - bh * 0.5, bw, bh, color);
        }

        IconId::Prev => {
            canvas.draw_rounded_bar(
                cx - 0.28 * size,
                cy - 0.25 * size,
                0.09 * size,
                0.50 * size,
                color,
            );
            canvas.fill_polygon(&[p(0.26, -0.25), p(-0.14, 0.0), p(0.26, 0.25)], color);
        }

        IconId::Next => {
            canvas.fill_polygon(&[p(-0.26, -0.25), p(0.14, 0.0), p(-0.26, 0.25)], color);
            canvas.draw_rounded_bar(
                cx + 0.19 * size,
                cy - 0.25 * size,
                0.09 * size,
                0.50 * size,
                color,
            );
        }

        IconId::VolumeHigh => {
            canvas.fill_polygon(
                &[
                    p(-0.34, -0.10),
                    p(-0.18, -0.10),
                    p(0.04, -0.28),
                    p(0.04, 0.28),
                    p(-0.18, 0.10),
                    p(-0.34, 0.10),
                ],
                color,
            );
            stroke_bezier_arc(
                canvas,
                pt(0.14, -0.15),
                pt(0.24, -0.05),
                pt(0.24, 0.05),
                pt(0.14, 0.15),
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                pt(0.22, -0.27),
                pt(0.38, -0.10),
                pt(0.38, 0.10),
                pt(0.22, 0.27),
                sw,
                color,
            );
        }

        IconId::VolumeMute => {
            canvas.fill_polygon(
                &[
                    p(-0.34, -0.10),
                    p(-0.18, -0.10),
                    p(0.04, -0.28),
                    p(0.04, 0.28),
                    p(-0.18, 0.10),
                    p(-0.34, 0.10),
                ],
                color,
            );
            canvas.draw_line(
                cx + 0.16 * size,
                cy - 0.12 * size,
                cx + 0.36 * size,
                cy + 0.12 * size,
                sw,
                color,
            );
            canvas.draw_line(
                cx + 0.36 * size,
                cy - 0.12 * size,
                cx + 0.16 * size,
                cy + 0.12 * size,
                sw,
                color,
            );
        }

        IconId::Mic => {
            canvas.stroke_rounded_rect(
                cx - 0.12 * size,
                cy - 0.34 * size,
                0.24 * size,
                0.42 * size,
                0.12 * size,
                0.12 * size,
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                pt(-0.25, -0.02),
                pt(-0.25, 0.28),
                pt(0.25, 0.28),
                pt(0.25, -0.02),
                sw,
                color,
            );
            canvas.draw_line(cx, cy + 0.21 * size, cx, cy + 0.35 * size, sw, color);
            canvas.draw_line(
                cx - 0.14 * size,
                cy + 0.35 * size,
                cx + 0.14 * size,
                cy + 0.35 * size,
                sw,
                color,
            );
        }

        IconId::MicMute => {
            draw_icon(canvas, IconId::Mic, cx, cy, size, color.with_alpha(color.a * 0.55), sw);
            canvas.draw_line(
                cx - 0.32 * size,
                cy - 0.32 * size,
                cx + 0.32 * size,
                cy + 0.32 * size,
                sw * 1.15,
                color,
            );
        }

        IconId::Battery => {
            canvas.stroke_rounded_rect(
                cx - 0.36 * size,
                cy - 0.20 * size,
                0.64 * size,
                0.40 * size,
                0.08 * size,
                0.08 * size,
                sw,
                color,
            );
            canvas.fill_rounded_rect(
                cx - 0.28 * size,
                cy - 0.12 * size,
                0.38 * size,
                0.24 * size,
                0.03 * size,
                0.03 * size,
                color,
            );
            canvas.draw_rounded_bar(
                cx + 0.31 * size,
                cy - 0.09 * size,
                0.07 * size,
                0.18 * size,
                color,
            );
        }

        IconId::Coffee => {
            canvas.stroke_rounded_rect(
                cx - 0.28 * size,
                cy - 0.08 * size,
                0.44 * size,
                0.38 * size,
                0.08 * size,
                0.12 * size,
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                pt(0.16, -0.02),
                pt(0.36, -0.02),
                pt(0.36, 0.20),
                pt(0.16, 0.20),
                sw,
                color,
            );
            // Steam lines
            canvas.draw_line(cx - 0.14 * size, cy - 0.18 * size, cx - 0.10 * size, cy - 0.32 * size, sw * 0.85, color);
            canvas.draw_line(cx + 0.02 * size, cy - 0.18 * size, cx + 0.06 * size, cy - 0.32 * size, sw * 0.85, color);
        }

        IconId::Eyedropper => {
            canvas.stroke_polyline(
                &[
                    p(-0.28, 0.28),
                    p(-0.22, 0.10),
                    p(0.10, -0.22),
                    p(0.22, -0.10),
                    p(-0.10, 0.22),
                ],
                sw,
                color,
                true,
            );
            canvas.draw_line(
                cx + 0.04 * size,
                cy - 0.28 * size,
                cx + 0.28 * size,
                cy - 0.04 * size,
                sw,
                color,
            );
            canvas.fill_circle(cx + 0.24 * size, cy - 0.24 * size, 0.10 * size, color);
        }

        IconId::Scissors => {
            canvas.stroke_circle(cx - 0.20 * size, cy - 0.18 * size, 0.11 * size, sw, color);
            canvas.stroke_circle(cx - 0.20 * size, cy + 0.18 * size, 0.11 * size, sw, color);
            canvas.draw_line(
                cx - 0.10 * size,
                cy - 0.12 * size,
                cx + 0.30 * size,
                cy + 0.20 * size,
                sw,
                color,
            );
            canvas.draw_line(
                cx - 0.10 * size,
                cy + 0.12 * size,
                cx + 0.30 * size,
                cy - 0.20 * size,
                sw,
                color,
            );
        }

        IconId::Pin => {
            canvas.draw_line(
                cx - 0.18 * size,
                cy - 0.28 * size,
                cx + 0.18 * size,
                cy - 0.28 * size,
                sw,
                color,
            );
            canvas.stroke_polyline(
                &[
                    p(-0.12, -0.28),
                    p(-0.12, -0.04),
                    p(-0.24, 0.08),
                    p(0.24, 0.08),
                    p(0.12, -0.04),
                    p(0.12, -0.28),
                ],
                sw,
                color,
                false,
            );
            canvas.draw_line(cx, cy + 0.08 * size, cx, cy + 0.34 * size, sw, color);
        }

        IconId::Power => {
            // Open ring (gap at 12 o'clock) + vertical stem.
            let r = 0.34 * size;
            let pts: Vec<(f32, f32)> = (0..=24)
                .map(|k| {
                    let a = (125.0 + 290.0 * k as f32 / 24.0f32).to_radians();
                    (cx + r * a.cos(), cy + 0.04 * size - r * a.sin())
                })
                .collect();
            canvas.stroke_polyline(&pts, sw, color, false);
            canvas.draw_line(cx, cy - 0.40 * size, cx, cy - 0.02 * size, sw, color);
        }
        IconId::Restart => {
            // 300° clockwise arc with an arrow head at its end.
            let r = 0.32 * size;
            let pts: Vec<(f32, f32)> = (0..=24)
                .map(|k| {
                    let a = (60.0 - 300.0 * k as f32 / 24.0f32).to_radians();
                    (cx + r * a.cos(), cy - r * a.sin())
                })
                .collect();
            canvas.stroke_polyline(&pts, sw, color, false);
            let (ex, ey) = (cx + r * (60.0f32).to_radians().cos(), cy - r * (60.0f32).to_radians().sin());
            let h = 0.17 * size;
            canvas.stroke_polyline(
                &[(ex - h, ey - 0.02 * size), (ex + 0.01 * size, ey), (ex + 0.03 * size, ey - h)],
                sw,
                color,
                false,
            );
        }
        IconId::Lock => {
            canvas.stroke_rounded_rect(
                cx - 0.26 * size,
                cy - 0.04 * size,
                0.52 * size,
                0.38 * size,
                0.08 * size,
                0.08 * size,
                sw,
                color,
            );
            stroke_bezier_arc(
                canvas,
                pt(-0.16, -0.04),
                pt(-0.16, -0.34),
                pt(0.16, -0.34),
                pt(0.16, -0.04),
                sw,
                color,
            );
            canvas.fill_circle(cx, cy + 0.14 * size, 0.055 * size, color);
        }

        IconId::Trash => {
            canvas.draw_line(
                cx - 0.30 * size,
                cy - 0.20 * size,
                cx + 0.30 * size,
                cy - 0.20 * size,
                sw,
                color,
            );
            canvas.stroke_polyline(
                &[p(-0.12, -0.20), p(-0.08, -0.32), p(0.08, -0.32), p(0.12, -0.20)],
                sw,
                color,
                false,
            );
            canvas.stroke_polyline(
                &[p(-0.22, -0.20), p(-0.18, 0.30), p(0.18, 0.30), p(0.22, -0.20)],
                sw,
                color,
                false,
            );
            canvas.draw_line(
                cx - 0.07 * size,
                cy - 0.06 * size,
                cx - 0.05 * size,
                cy + 0.18 * size,
                sw * 0.85,
                color,
            );
            canvas.draw_line(
                cx + 0.07 * size,
                cy - 0.06 * size,
                cx + 0.05 * size,
                cy + 0.18 * size,
                sw * 0.85,
                color,
            );
        }

        IconId::Moon => {
            canvas.stroke_polyline(
                &[
                    p(0.12, -0.32),
                    p(-0.10, -0.28),
                    p(-0.26, -0.12),
                    p(-0.28, 0.10),
                    p(-0.14, 0.26),
                    p(0.12, 0.32),
                    p(-0.02, 0.16),
                    p(-0.04, 0.0),
                    p(-0.02, -0.16),
                ],
                sw,
                color,
                true,
            );
        }

        IconId::StartGrid => {
            // Classic 4-pane window mark
            let s = 0.28 * size;
            let o = 0.32 * size;
            let r = 0.04 * size;
            canvas.fill_rounded_rect(cx - o, cy - o, s, s, r, r, color);
            canvas.fill_rounded_rect(cx + o - s, cy - o, s, s, r, r, color);
            canvas.fill_rounded_rect(cx - o, cy + o - s, s, s, r, r, color);
            canvas.fill_rounded_rect(cx + o - s, cy + o - s, s, s, r, r, color);
        }

        IconId::DragGrip => {
            let r = 0.06 * size;
            for gy in [-0.22, 0.0, 0.22] {
                for gx in [-0.12, 0.12] {
                    canvas.fill_circle(cx + gx * size, cy + gy * size, r, color);
                }
            }
        }

        IconId::Clock => {
            canvas.stroke_circle(cx, cy, 0.34 * size, sw, color);
            canvas.stroke_polyline(&[p(0.0, -0.20), p(0.0, 0.02), p(0.16, 0.10)], sw, color, false);
        }

        IconId::Search => {
            canvas.stroke_circle(cx - 0.08 * size, cy - 0.08 * size, 0.23 * size, sw, color);
            canvas.draw_line(
                cx + 0.09 * size,
                cy + 0.09 * size,
                cx + 0.32 * size,
                cy + 0.32 * size,
                sw * 1.1,
                color,
            );
        }

        IconId::ChevronLeft => {
            canvas.stroke_polyline(&[p(0.14, -0.26), p(-0.14, 0.0), p(0.14, 0.26)], sw, color, false);
        }

        IconId::ChevronRight => {
            canvas.stroke_polyline(&[p(-0.14, -0.26), p(0.14, 0.0), p(-0.14, 0.26)], sw, color, false);
        }

        IconId::Close => {
            canvas.draw_line(
                cx - 0.24 * size,
                cy - 0.24 * size,
                cx + 0.24 * size,
                cy + 0.24 * size,
                sw,
                color,
            );
            canvas.draw_line(
                cx + 0.24 * size,
                cy - 0.24 * size,
                cx - 0.24 * size,
                cy + 0.24 * size,
                sw,
                color,
            );
        }

        IconId::Plus => {
            canvas.draw_line(cx - 0.28 * size, cy, cx + 0.28 * size, cy, sw, color);
            canvas.draw_line(cx, cy - 0.28 * size, cx, cy + 0.28 * size, sw, color);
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
            canvas.draw_line(
                cx - 0.12 * size,
                cy - 0.36 * size,
                cx + 0.12 * size,
                cy - 0.36 * size,
                sw,
                color,
            );
            canvas.stroke_circle(cx, cy + 0.04 * size, 0.30 * size, sw, color);
            canvas.draw_line(
                cx,
                cy + 0.04 * size,
                cx + 0.14 * size,
                cy - 0.10 * size,
                sw,
                color,
            );
        }

        IconId::Download => {
            canvas.draw_line(cx, cy - 0.30 * size, cx, cy + 0.14 * size, sw, color);
            canvas.stroke_polyline(&[p(-0.18, -0.02), p(0.0, 0.16), p(0.18, -0.02)], sw, color, false);
            canvas.stroke_polyline(
                &[p(-0.30, 0.16), p(-0.30, 0.30), p(0.30, 0.30), p(0.30, 0.16)],
                sw,
                color,
                false,
            );
        }

        IconId::Cpu => {
            canvas.stroke_rounded_rect(
                cx - 0.22 * size,
                cy - 0.22 * size,
                0.44 * size,
                0.44 * size,
                0.06 * size,
                0.06 * size,
                sw,
                color,
            );
            canvas.stroke_rounded_rect(
                cx - 0.09 * size,
                cy - 0.09 * size,
                0.18 * size,
                0.18 * size,
                0.02 * size,
                0.02 * size,
                sw * 0.85,
                color,
            );
            for off in [-0.10, 0.10] {
                canvas.draw_line(cx + off * size, cy - 0.34 * size, cx + off * size, cy - 0.22 * size, sw * 0.85, color);
                canvas.draw_line(cx + off * size, cy + 0.22 * size, cx + off * size, cy + 0.34 * size, sw * 0.85, color);
                canvas.draw_line(cx - 0.34 * size, cy + off * size, cx - 0.22 * size, cy + off * size, sw * 0.85, color);
                canvas.draw_line(cx + 0.22 * size, cy + off * size, cx + 0.34 * size, cy + off * size, sw * 0.85, color);
            }
        }

        IconId::Detach => {
            canvas.stroke_polyline(
                &[p(0.04, -0.28), p(-0.28, -0.28), p(-0.28, 0.28), p(0.28, 0.28), p(0.28, -0.04)],
                sw,
                color,
                false,
            );
            canvas.draw_line(cx, cy, cx + 0.30 * size, cy - 0.30 * size, sw, color);
            canvas.stroke_polyline(&[p(0.10, -0.30), p(0.30, -0.30), p(0.30, -0.10)], sw, color, false);
        }

        IconId::Dock => {
            canvas.stroke_rounded_rect(
                cx - 0.34 * size,
                cy - 0.26 * size,
                0.68 * size,
                0.52 * size,
                0.08 * size,
                0.08 * size,
                sw,
                color,
            );
            canvas.draw_rounded_bar(
                cx - 0.22 * size,
                cy + 0.12 * size,
                0.44 * size,
                0.08 * size,
                color,
            );
        }

        IconId::Monitor => {
            canvas.stroke_rounded_rect(
                cx - 0.36 * size,
                cy - 0.28 * size,
                0.72 * size,
                0.46 * size,
                0.07 * size,
                0.07 * size,
                sw,
                color,
            );
            canvas.draw_line(cx, cy + 0.18 * size, cx, cy + 0.32 * size, sw, color);
            canvas.draw_line(
                cx - 0.18 * size,
                cy + 0.32 * size,
                cx + 0.18 * size,
                cy + 0.32 * size,
                sw,
                color,
            );
        }

        IconId::Sparkles => {
            // 4-point primary star + small accent star
            let main_star = [
                p(-0.06, -0.36),
                p(0.02, -0.10),
                p(0.28, -0.02),
                p(0.02, 0.06),
                p(-0.06, 0.32),
                p(-0.14, 0.06),
                p(-0.40, -0.02),
                p(-0.14, -0.10),
            ];
            canvas.stroke_polyline(&main_star, sw, color, true);
            canvas.draw_line(
                cx + 0.24 * size,
                cy - 0.32 * size,
                cx + 0.24 * size,
                cy - 0.14 * size,
                sw * 0.85,
                color,
            );
            canvas.draw_line(
                cx + 0.15 * size,
                cy - 0.23 * size,
                cx + 0.33 * size,
                cy - 0.23 * size,
                sw * 0.85,
                color,
            );
        }

        IconId::Lyrics => {
            // Rounded speech-bubble frame with 2 lyric lines (NotchPixel style)
            canvas.stroke_rounded_rect(
                cx - 0.34 * size,
                cy - 0.30 * size,
                0.68 * size,
                0.52 * size,
                0.14 * size,
                0.14 * size,
                sw,
                color,
            );
            canvas.draw_line(
                cx - 0.18 * size,
                cy - 0.10 * size,
                cx + 0.18 * size,
                cy - 0.10 * size,
                sw,
                color,
            );
            canvas.draw_line(
                cx - 0.18 * size,
                cy + 0.06 * size,
                cx + 0.08 * size,
                cy + 0.06 * size,
                sw,
                color,
            );
            canvas.stroke_polyline(
                &[p(-0.14, 0.22), p(-0.18, 0.36), p(0.02, 0.22)],
                sw,
                color,
                false,
            );
        }
        IconId::Brightness => {
            canvas.stroke_circle(cx, cy, 0.17 * size, sw, color);
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (cs, sn) = (ang.cos(), ang.sin());
                let r0 = 0.29 * size;
                let r1 = 0.40 * size;
                canvas.draw_line(
                    cx + cs * r0,
                    cy + sn * r0,
                    cx + cs * r1,
                    cy + sn * r1,
                    sw,
                    color,
                );
            }
        }
        IconId::Laptop => {
            // Laptop lid/screen
            canvas.stroke_rounded_rect(
                cx - 0.30 * size,
                cy - 0.28 * size,
                0.60 * size,
                0.42 * size,
                0.06 * size,
                0.06 * size,
                sw,
                color,
            );
            // Wide keyboard base
            canvas.draw_line(
                cx - 0.42 * size,
                cy + 0.24 * size,
                cx + 0.42 * size,
                cy + 0.24 * size,
                sw * 1.15,
                color,
            );
        }
        IconId::Shield => {
            // Clean monochrome Windows VPN shield outline + small keyhole dot inside
            let pts = [
                p(0.0, -0.36),
                p(0.30, -0.24),
                p(0.28, 0.04),
                p(0.16, 0.24),
                p(0.0, 0.36),
                p(-0.16, 0.24),
                p(-0.28, 0.04),
                p(-0.30, -0.24),
            ];
            canvas.stroke_polyline(&pts, sw, color, true);
            canvas.fill_circle(cx, cy - 0.03 * size, 0.075 * size, color);
            canvas.draw_line(
                cx,
                cy + 0.02 * size,
                cx,
                cy + 0.14 * size,
                sw * 0.95,
                color,
            );
        }
        IconId::Note => {
            // Notepad page with horizontal text lines + diagonal edit pencil stroke
            canvas.stroke_polyline(
                &[
                    p(0.18, -0.34),
                    p(-0.32, -0.34),
                    p(-0.32, 0.34),
                    p(0.28, 0.34),
                    p(0.28, 0.04),
                ],
                sw,
                color,
                false,
            );
            // Text lines on page
            canvas.draw_line(
                cx - 0.18 * size,
                cy - 0.14 * size,
                cx + 0.06 * size,
                cy - 0.14 * size,
                sw * 0.85,
                color,
            );
            canvas.draw_line(
                cx - 0.18 * size,
                cy + 0.02 * size,
                cx + 0.00 * size,
                cy + 0.02 * size,
                sw * 0.85,
                color,
            );
            canvas.draw_line(
                cx - 0.18 * size,
                cy + 0.18 * size,
                cx + 0.12 * size,
                cy + 0.18 * size,
                sw * 0.85,
                color,
            );
            // Diagonal pencil in top-right
            canvas.draw_line(
                cx + 0.06 * size,
                cy + 0.02 * size,
                cx + 0.36 * size,
                cy - 0.28 * size,
                sw * 1.1,
                color,
            );
        }
        IconId::Copy => {
            // Two overlapping rounded squares
            let s = 0.46 * size;
            let r = 0.08 * size;
            // Front square (bottom-right)
            canvas.stroke_rounded_rect(
                cx - 0.10 * size,
                cy - 0.10 * size,
                s,
                s,
                r,
                r,
                sw,
                color,
            );
            // Back square upper-left L-frame
            canvas.stroke_polyline(
                &[
                    p(-0.18, 0.10),
                    p(-0.34, 0.10),
                    p(-0.34, -0.34),
                    p(0.10, -0.34),
                    p(0.10, -0.18),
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
    // Subdivide cubic Bezier into crisp polyline segments using canvas.stroke_polyline
    // so it inherits the cached solid brush and round stroke style cleanly.
    const STEPS: usize = 10;
    let mut pts = [(0.0f32, 0.0f32); STEPS + 1];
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
