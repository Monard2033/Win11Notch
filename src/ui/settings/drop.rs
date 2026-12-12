//! "Water drop" opening transition for the Settings window: a drop bulges out
//! of the bottom of the Notch, pinches off, falls toward the window and spreads
//! into its rectangle while the real window fades in underneath.
//!
//! Drawn in a click-through, no-activate layered overlay that spans the notch
//! and the window; driven by `SettingsWindow::tick` (main loop runs at full
//! frame rate while `is_active`).

use std::mem::size_of;
use std::sync::Once;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, SetWindowPos, ShowWindow,
    HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE, WM_ERASEBKGND,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::theme::Rgba;
use crate::win32::d2d::{Canvas, D2dEngine, LayeredSurface};

const DURATION: Duration = Duration::from_millis(620);
/// Progress at which the real Settings window is shown under the overlay.
pub const REVEAL_AT: f32 = 0.74;

static REGISTER: Once = Once::new();

unsafe extern "system" fn drop_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn ensure_class(hinst: HINSTANCE) {
    REGISTER.call_once(|| unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(drop_wnd_proc),
            hInstance: hinst,
            lpszClassName: w!("NotchMonard_SettingsDrop"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    });
}

/// Screen-space rectangle in physical pixels.
#[derive(Debug, Clone, Copy)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub fn from_rect(r: &RECT) -> Self {
        Self {
            x: r.left as f32,
            y: r.top as f32,
            w: (r.right - r.left) as f32,
            h: (r.bottom - r.top) as f32,
        }
    }
}

pub struct DropTransition {
    hwnd: HWND,
    surface: LayeredSurface,
    /// Overlay origin on screen.
    ox: i32,
    oy: i32,
    /// Notch body and target window, relative to the overlay.
    notch: RectF,
    target: RectF,
    from_color: Rgba,
    to_color: Rgba,
    /// Window corner radius at the end (Windows 11 uses 8 px at 100 %).
    end_radius: f32,
    scale: f32,
    started: Instant,
    revealed: bool,
}

/// `NOTCHMONARD_DROP_SLOWMO=8` stretches the transition for visual checks.
fn slowmo() -> f32 {
    static F: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *F.get_or_init(|| {
        std::env::var("NOTCHMONARD_DROP_SLOWMO")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(1.0, 30.0))
            .unwrap_or(1.0)
    })
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_color(a: Rgba, b: Rgba, t: f32) -> Rgba {
    Rgba::new(lerp(a.r, b.r, t), lerp(a.g, b.g, t), lerp(a.b, b.b, t), lerp(a.a, b.a, t))
}

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) * 0.5
    }
}

/// Damped spring wobble in `[0, 1]`: starts at 1 and settles to 0.
fn wobble(t: f32) -> f32 {
    (-5.0 * t).exp() * (t * 18.0).cos()
}

fn phase(p: f32, a: f32, b: f32) -> f32 {
    ((p - a) / (b - a)).clamp(0.0, 1.0)
}

impl DropTransition {
    /// `notch`: Island body on screen; `target`: Settings window rect on screen.
    pub fn start(
        engine: &D2dEngine,
        notch: RectF,
        target: RectF,
        from_color: Rgba,
        to_color: Rgba,
        scale: f32,
    ) -> Option<Self> {
        let pad = 24.0 * scale;
        let left = notch.x.min(target.x) - pad;
        let top = notch.y.min(target.y) - pad;
        let right = (notch.x + notch.w).max(target.x + target.w) + pad;
        let bottom = (notch.y + notch.h).max(target.y + target.h) + pad;
        let (ox, oy) = (left.floor() as i32, top.floor() as i32);
        let (w, h) = ((right - left).ceil() as u32, (bottom - top).ceil() as u32);
        if w < 8 || h < 8 || w > 16384 || h > 16384 {
            return None;
        }
        unsafe {
            let hinst = HINSTANCE(GetModuleHandleW(None).ok()?.0);
            ensure_class(hinst);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("NotchMonard_SettingsDrop"),
                w!("NotchMonard Settings Transition"),
                WS_POPUP,
                ox,
                oy,
                w as i32,
                h as i32,
                None,
                None,
                hinst,
                None,
            )
            .ok()?;
            let surface = match LayeredSurface::new(engine, w, h) {
                Ok(s) => s,
                Err(_) => {
                    let _ = DestroyWindow(hwnd);
                    return None;
                }
            };
            let rel = |r: RectF| RectF {
                x: r.x - ox as f32,
                y: r.y - oy as f32,
                w: r.w,
                h: r.h,
            };
            let mut t = Self {
                hwnd,
                surface,
                ox,
                oy,
                notch: rel(notch),
                target: rel(target),
                from_color,
                to_color,
                end_radius: 8.0 * scale,
                scale,
                started: Instant::now(),
                revealed: false,
            };
            t.render(engine, 0.0);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
            Some(t)
        }
    }

    /// Follow the notch while the Island collapses (screen rect).
    pub fn set_notch(&mut self, r: RectF) {
        self.notch = RectF {
            x: r.x - self.ox as f32,
            y: r.y - self.oy as f32,
            w: r.w,
            h: r.h,
        };
    }

    pub fn progress(&self) -> f32 {
        (self.started.elapsed().as_secs_f32() / (DURATION.as_secs_f32() * slowmo())).clamp(0.0, 1.0)
    }

    /// True once, when the real window should be shown under the overlay.
    pub fn take_reveal(&mut self) -> bool {
        if !self.revealed && self.progress() >= REVEAL_AT {
            self.revealed = true;
            return true;
        }
        false
    }

    /// Draw the next frame; returns false when the transition has finished.
    pub fn step(&mut self, engine: &D2dEngine) -> bool {
        let p = self.progress();
        if p >= 1.0 {
            return false;
        }
        self.render(engine, p);
        // Keep the overlay above the window that was just shown.
        if self.revealed {
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
        }
        true
    }

    fn render(&mut self, engine: &D2dEngine, p: f32) {
        let n = self.notch;
        let t = self.target;
        let s = self.scale;
        let cx0 = n.x + n.w * 0.5;
        let by0 = n.y + n.h; // bottom edge of the notch
        let r_max = (n.w * 0.09).clamp(16.0 * s, 30.0 * s);

        // Phases: bulge (0–0.30), stretch & pinch (0.30–0.42), fall & spread (0.42–1).
        let pa = ease_out_cubic(phase(p, 0.0, 0.30));
        let pb = phase(p, 0.30, 0.42);
        let pc = ease_in_out(phase(p, 0.42, 1.0));
        let fade = 1.0 - phase(p, 0.86, 1.0);
        let alpha = (fade * 255.0).round().clamp(0.0, 255.0) as u8;

        let from = self.from_color;
        let to = self.to_color;
        let end_r = self.end_radius;
        let tgt_cx = t.x + t.w * 0.5;
        let tgt_cy = t.y + t.h * 0.5;

        let _ = self.surface.draw(engine, |c: &Canvas<'_>| {
            c.clear(Rgba::TRANSPARENT);
            if pc <= 0.0 {
                // Attached drop: a bulb hanging from the notch on a neck that thins.
                let r = r_max * (0.35 + 0.65 * pa) * (1.0 - 0.12 * pb);
                let stretch = r_max * (0.4 * pa + 1.1 * pb);
                let cy = by0 + r * 0.55 + stretch;
                let neck_top = (n.w * 0.16).max(r * 1.6) * (1.0 - 0.55 * pb);
                let neck_bot = (r * 0.78) * (1.0 - pb).max(0.08);
                draw_neck(c, cx0, by0 - 1.0, neck_top, cx0, cy - r * 0.35, neck_bot, from);
                c.fill_circle(cx0, cy, r, from);
            } else {
                // Detached drop: falls toward the window centre and spreads into
                // its rounded rectangle; a small wobble right after the snap.
                let r0 = r_max * 0.88;
                let start_cy = by0 + r0 * 0.55 + r_max * 1.5;
                let w0 = r0 * 2.0 * (1.0 + 0.10 * wobble(phase(p, 0.42, 0.62)));
                let h0 = r0 * 2.0 * (1.0 - 0.10 * wobble(phase(p, 0.42, 0.62)));
                let travel = ease_in_out(phase(pc, 0.0, 0.55));
                let spread = ease_out_cubic(phase(pc, 0.30, 1.0));
                let ccx = lerp(cx0, tgt_cx, travel);
                let ccy = lerp(start_cy, tgt_cy, travel);
                let w = lerp(w0, t.w, spread);
                let h = lerp(h0, t.h, spread);
                let radius = lerp(w0.min(h0) * 0.5, end_r, spread);
                let col = lerp_color(from, to, spread);
                c.fill_rounded_rect(ccx - w * 0.5, ccy - h * 0.5, w, h, radius, radius, col);

                // What stays on the notch retracts back into it.
                let back = 1.0 - ease_out_cubic(phase(pc, 0.0, 0.35));
                if back > 0.01 {
                    let rr = r_max * 0.45 * back;
                    draw_neck(c, cx0, by0 - 1.0, n.w * 0.12 * back.max(0.3), cx0, by0 + rr * 0.4, rr, from);
                    c.fill_circle(cx0, by0 + rr * 0.4, rr, from);
                }
            }
        });
        let _ = self.surface.present_with_alpha(self.hwnd, self.ox, self.oy, alpha);
    }
}

/// Concave "neck" joining the notch edge (half-width `top_hw` at `top_y`) to
/// the bulb (half-width `bot_hw` at `bot_y`), like surface tension.
#[allow(clippy::too_many_arguments)]
fn draw_neck(
    c: &Canvas<'_>,
    top_cx: f32,
    top_y: f32,
    top_hw: f32,
    bot_cx: f32,
    bot_y: f32,
    bot_hw: f32,
    color: Rgba,
) {
    if bot_y <= top_y + 0.5 {
        return;
    }
    const STEPS: usize = 14;
    let mut left = Vec::with_capacity(STEPS + 1);
    let mut right = Vec::with_capacity(STEPS + 1);
    for i in 0..=STEPS {
        let u = i as f32 / STEPS as f32;
        // Width narrows quickly below the notch, then flares into the bulb.
        let pinch = (u * std::f32::consts::PI).sin() * 0.55;
        let hw = lerp(top_hw, bot_hw, u.powf(0.6)) * (1.0 - pinch * 0.6);
        let cx = lerp(top_cx, bot_cx, u);
        let y = lerp(top_y, bot_y, u);
        left.push((cx - hw, y));
        right.push((cx + hw, y));
    }
    right.reverse();
    left.extend(right);
    c.fill_polygon(&left, color);
}

impl Drop for DropTransition {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
