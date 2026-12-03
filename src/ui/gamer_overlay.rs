use std::mem::size_of;
use std::rc::Rc;
use std::sync::Once;

use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, SetWindowPos, ShowWindow,
    CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, WM_ERASEBKGND, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::config::{AppConfig, SurfaceStyle, TaskbarPosition};
use crate::state::{AppState, SystemStats};
use crate::theme::{resolve_font_family, Rgba, SurfacePalette};
use crate::win32::d2d::{Canvas, D2dEngine, LayeredSurface, TextAlign};
use crate::win32::dpi::primary_monitor;
use crate::win32::set_capture_exclusion;

static REGISTER_OVERLAY_CLASS: Once = Once::new();

fn ensure_window_class(hinstance: HINSTANCE) {
    REGISTER_OVERLAY_CLASS.call_once(|| unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinstance,
            lpszClassName: w!("NotchMonard_GamerOverlay"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    });
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

struct MetricChip {
    label: &'static str,
    value: String,
    value_color: Rgba,
    logical_width: f32,
}

/// Slim, click-through top-left telemetry overlay strip for gaming and full-screen monitoring.
pub struct GamerOverlayWindow {
    hwnd: HWND,
    state: AppState,
    engine: Rc<D2dEngine>,
    surface: LayeredSurface,
    visible: bool,
    last_capture_excluded: bool,
    last_surface_style: Option<SurfaceStyle>,
    last_top_offset: i32,
}

impl GamerOverlayWindow {
    pub fn create(state: AppState, engine: Rc<D2dEngine>) -> windows::core::Result<Self> {
        let hmod = unsafe { GetModuleHandleW(None)? };
        let hinst = HINSTANCE(hmod.0);
        ensure_window_class(hinst);

        let ex_style = WS_EX_LAYERED
            | WS_EX_TRANSPARENT
            | WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE;

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                w!("NotchMonard_GamerOverlay"),
                w!("NotchMonard Telemetry"),
                WS_POPUP,
                0,
                0,
                240,
                34,
                None,
                None,
                hinst,
                None,
            )?
        };

        let surface = LayeredSurface::new(&engine, 240, 34)?;

        let initial_exclude = state
            .lock()
            .map(|s| s.config.hide_from_capture)
            .unwrap_or(false);
        set_capture_exclusion(hwnd, initial_exclude);

        Ok(Self {
            hwnd,
            state,
            engine,
            surface,
            visible: false,
            last_capture_excluded: initial_exclude,
            last_surface_style: None,
            last_top_offset: -1,
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn apply_capture_exclusion(&self, exclude: bool) {
        set_capture_exclusion(self.hwnd, exclude);
    }

    /// Update visibility and redraw telemetry only when stats or configuration actually changed.
    pub fn tick(&mut self) {
        let (cfg, stats, fullscreen, dirty) = match self.state.lock() {
            Ok(mut s) => {
                let d = s.dirty_overlay;
                s.dirty_overlay = false;
                (s.config.clone(), s.stats.clone(), s.fullscreen_detected, d)
            }
            Err(_) => return,
        };

        if cfg.hide_from_capture != self.last_capture_excluded {
            self.last_capture_excluded = cfg.hide_from_capture;
            self.apply_capture_exclusion(cfg.hide_from_capture);
        }

        let should_show = cfg.gamer_overlay_enabled && (cfg.gamer_show_everywhere || fullscreen);
        if !should_show {
            if self.visible {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.visible = false;
            }
            return;
        }

        let mon = primary_monitor();
        let scale = mon.scale();

        let top_offset_logical = if cfg.taskbar_enabled
            && cfg.taskbar_position == TaskbarPosition::Top
            && !fullscreen
        {
            cfg.taskbar_horizontal_height.clamp(35, 100) as i32 + 17
        } else {
            10
        };

        let style_changed = self.last_surface_style != Some(cfg.surface);
        let pos_changed = self.last_top_offset != top_offset_logical;

        if !dirty && self.visible && !style_changed && !pos_changed {
            return;
        }

        self.last_surface_style = Some(cfg.surface);
        self.last_top_offset = top_offset_logical;

        let palette = SurfacePalette::from_style(cfg.surface, cfg.higher_contrast_text);
        let font = resolve_font_family(cfg.font_family);
        let chips = build_metric_chips(&cfg, &stats, &palette);

        let pad_x = 6.0_f32;
        let pad_y = 5.0_f32;
        let pill_h = 26.0_f32;
        let left_dot_w = 14.0_f32;
        let inner_pad = 10.0_f32;
        let divider_gap = 10.0_f32;

        let chips_total_w: f32 = chips.iter().map(|c| c.logical_width).sum();
        let dividers_w = if chips.len() > 1 {
            (chips.len() - 1) as f32 * divider_gap
        } else {
            0.0
        };
        let pill_w = (inner_pad * 2.0 + left_dot_w + chips_total_w + dividers_w).max(88.0);

        let win_w = ((pill_w + pad_x * 2.0) * scale).ceil().max(1.0) as u32;
        let win_h = ((pill_h + pad_y * 2.0) * scale).ceil().max(1.0) as u32;

        if self.surface.resize(win_w, win_h).is_err() {
            return;
        }

        let draw_res = self.surface.draw(&self.engine, |canvas| {
            render_overlay(
                canvas,
                &palette,
                font,
                &chips,
                pad_x * scale,
                pad_y * scale,
                pill_w * scale,
                pill_h * scale,
                scale,
                cfg.corner_percent,
            );
        });
        if draw_res.is_err() {
            return;
        }

        let screen_x = mon.left + ((14.0 - pad_x) * scale).round() as i32;
        let screen_y = mon.top + ((top_offset_logical as f32 - pad_y) * scale).round() as i32;

        if self.surface.present(self.hwnd, screen_x, screen_y).is_ok() {
            if !self.visible {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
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
                self.visible = true;
            }
        }
    }
}

impl Drop for GamerOverlayWindow {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
    }
}

fn load_color(pct: f32, palette: &SurfacePalette) -> Rgba {
    if pct >= 85.0 {
        palette.danger
    } else if pct >= 60.0 {
        palette.warning
    } else {
        palette.success
    }
}

fn format_net_short(kbps: f32) -> String {
    if kbps >= 1024.0 {
        format!("{:.1}M", kbps / 1024.0)
    } else if kbps >= 10.0 {
        format!("{:.0}K", kbps)
    } else {
        format!("{:.1}K", kbps.max(0.0))
    }
}

fn build_metric_chips(
    cfg: &AppConfig,
    stats: &SystemStats,
    palette: &SurfacePalette,
) -> Vec<MetricChip> {
    let mut chips = Vec::with_capacity(5);

    if cfg.gamer_show_fps {
        let fps_txt = if stats.fps_estimate >= 1.0 {
            format!("{:.0}", stats.fps_estimate)
        } else {
            "--".to_string()
        };
        let fps_col = if stats.fps_estimate >= 55.0 || stats.fps_estimate < 1.0 {
            palette.success
        } else if stats.fps_estimate >= 30.0 {
            palette.warning
        } else {
            palette.danger
        };
        chips.push(MetricChip {
            label: "FPS",
            value: fps_txt,
            value_color: fps_col,
            logical_width: 52.0,
        });
    }

    if cfg.gamer_show_cpu {
        chips.push(MetricChip {
            label: "CPU",
            value: format!("{:.0}%", stats.cpu_percent.clamp(0.0, 100.0)),
            value_color: load_color(stats.cpu_percent, palette),
            logical_width: 58.0,
        });
    }

    if cfg.gamer_show_gpu {
        chips.push(MetricChip {
            label: "GPU",
            value: format!("{:.0}%", stats.gpu_percent.clamp(0.0, 100.0)),
            value_color: load_color(stats.gpu_percent, palette),
            logical_width: 58.0,
        });
    }

    if cfg.gamer_show_ram {
        chips.push(MetricChip {
            label: "RAM",
            value: format!("{:.1}G", stats.ram_used_gb.max(0.0)),
            value_color: load_color(stats.ram_percent, palette),
            logical_width: 64.0,
        });
    }

    if cfg.gamer_show_net {
        let down = format_net_short(stats.net_down_kbps);
        let up = format_net_short(stats.net_up_kbps);
        chips.push(MetricChip {
            label: "NET",
            value: format!("↓{down} ↑{up}"),
            value_color: palette.accent,
            logical_width: 108.0,
        });
    }

    if chips.is_empty() {
        chips.push(MetricChip {
            label: "HUD",
            value: "ON".to_string(),
            value_color: palette.accent,
            logical_width: 52.0,
        });
    }

    chips
}

#[allow(clippy::too_many_arguments)]
fn render_overlay(
    canvas: &Canvas<'_>,
    palette: &SurfacePalette,
    font: &str,
    chips: &[MetricChip],
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    scale: f32,
    corner_percent: u32,
) {
    canvas.clear(Rgba::TRANSPARENT);

    let min_r = 5.0 * scale;
    let max_r = h * 0.5;
    let r = min_r + (max_r - min_r) * (corner_percent as f32 / 100.0).clamp(0.0, 1.0);

    // Subtle soft drop shadow / glow halo
    canvas.fill_rounded_rect(
        x - 1.5 * scale,
        y + 1.5 * scale,
        w + 3.0 * scale,
        h + 2.0 * scale,
        r + 1.5 * scale,
        r + 1.5 * scale,
        Rgba::new(0.0, 0.0, 0.0, 0.24),
    );

    // Main translucent capsule
    let bg = palette.bg.with_alpha((palette.bg.a * 0.94).clamp(0.68, 0.96));
    canvas.fill_rounded_rect(x, y, w, h, r, r, bg);
    canvas.stroke_rounded_rect(x, y, w, h, r, r, 1.0 * scale, palette.border);

    // Subtle left telemetry status dot
    let mut cursor_x = x + 10.0 * scale;
    let cy = y + h * 0.5;
    canvas.fill_circle(cursor_x + 3.0 * scale, cy, 4.5 * scale, palette.accent.with_alpha(0.25));
    canvas.fill_circle(cursor_x + 3.0 * scale, cy, 2.5 * scale, palette.accent);
    cursor_x += 14.0 * scale;

    let label_size = 9.5 * scale;
    let val_size = 11.0 * scale;

    for (idx, chip) in chips.iter().enumerate() {
        let cw = chip.logical_width * scale;
        let label_w = 24.0 * scale;
        canvas.draw_text(
            chip.label,
            cursor_x,
            y,
            label_w,
            h,
            font,
            label_size,
            true,
            palette.text_muted,
            TextAlign::Left,
        );
        canvas.draw_text(
            &chip.value,
            cursor_x + label_w + 1.0 * scale,
            y,
            (cw - label_w - 1.0 * scale).max(16.0 * scale),
            h,
            font,
            val_size,
            true,
            chip.value_color,
            TextAlign::Left,
        );
        cursor_x += cw;

        if idx + 1 < chips.len() {
            let div_x = cursor_x + 4.5 * scale;
            canvas.draw_line(
                div_x,
                y + 6.5 * scale,
                div_x,
                y + h - 6.5 * scale,
                1.0 * scale,
                palette.border,
            );
            cursor_x += 10.0 * scale;
        }
    }
}
