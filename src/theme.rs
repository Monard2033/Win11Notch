use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use windows::core::HSTRING;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
};

use crate::config::{AnimationSpeed, FontChoice, SurfaceStyle};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };
    pub const WHITE: Self = Self {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };
    pub const BLACK: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };

    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub fn from_rgb_u8(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }

    pub fn from_rgba_u8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }

    /// Construct from 24-bit `0xRRGGBB` hex literal with alpha = 1.0.
    pub fn from_hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as f32 / 255.0,
            g: ((hex >> 8) & 0xFF) as f32 / 255.0,
            b: (hex & 0xFF) as f32 / 255.0,
            a: 1.0,
        }
    }

    /// Construct from 24-bit `0xRRGGBB` hex literal and explicit alpha in `0.0..=1.0`.
    pub fn from_hex_alpha(hex: u32, a: f32) -> Self {
        Self::from_hex(hex).with_alpha(a)
    }

    pub fn with_alpha(mut self, a: f32) -> Self {
        self.a = a.clamp(0.0, 1.0);
        self
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    pub fn to_d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.r,
            g: self.g,
            b: self.b,
            a: self.a,
        }
    }
}

impl From<Rgba> for D2D1_COLOR_F {
    fn from(c: Rgba) -> Self {
        c.to_d2d()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SurfacePalette {
    pub bg: Rgba,
    pub card: Rgba,
    pub card_hover: Rgba,
    pub border: Rgba,
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub glow: Rgba,
    pub pill_bg: Rgba,
    pub pill_fg: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub danger: Rgba,
    pub is_light: bool,
}

impl SurfacePalette {
    /// Palette of the desktop surfaces for the current config, honouring the
    /// Taskbar & Notch theme (System / Dark / Light).
    pub fn for_config(cfg: &crate::config::AppConfig) -> Self {
        Self::from_style_theme(cfg.surface, theme_is_light(cfg), cfg.higher_contrast_text)
    }

    /// Surface = colour family, `light` = day/night base. Every surface has a
    /// dark variant (the original design) and a light variant with the same hue.
    pub fn from_style_theme(style: SurfaceStyle, light: bool, higher_contrast: bool) -> Self {
        let style = normalized_surface(style);
        if !light {
            return Self::from_style(style, higher_contrast);
        }
        let mut p = Self::light_variant(style);
        if higher_contrast {
            p.bg = p.bg.with_alpha((p.bg.a + 0.08).min(0.99));
            p.text_primary = Rgba::from_hex(0x000000);
            p.text_secondary = p.text_secondary.with_alpha(0.95);
            p.text_muted = p.text_muted.with_alpha(0.88);
            p.border = p.border.with_alpha((p.border.a + 0.10).min(0.40));
        }
        p
    }

    /// Light (day) variant of a colour family: a pale tinted base with dark,
    /// hue-matched text and a deeper accent that keeps contrast on white.
    fn light_variant(style: SurfaceStyle) -> Self {
        #[allow(clippy::too_many_arguments)]
        fn tinted(
            bg: u32,
            bg_a: f32,
            card: u32,
            card_a: f32,
            hover: u32,
            accent: u32,
            text: u32,
            text2: u32,
            muted: u32,
            border: u32,
            glow: u32,
        ) -> SurfacePalette {
            SurfacePalette {
                bg: Rgba::from_hex_alpha(bg, bg_a),
                card: Rgba::from_hex_alpha(card, card_a),
                card_hover: Rgba::from_hex_alpha(hover, (card_a + 0.10).min(1.0)),
                border: Rgba::from_hex_alpha(border, 0.16),
                accent: Rgba::from_hex(accent),
                accent_soft: Rgba::from_hex_alpha(accent, 0.14),
                text_primary: Rgba::from_hex_alpha(text, 0.95),
                text_secondary: Rgba::from_hex_alpha(text2, 0.86),
                text_muted: Rgba::from_hex_alpha(muted, 0.78),
                glow: Rgba::from_hex_alpha(glow, 0.18),
                pill_bg: Rgba::from_hex_alpha(accent, 0.16),
                pill_fg: Rgba::from_hex(text),
                success: Rgba::from_hex(0x16A34A),
                warning: Rgba::from_hex(0xD97706),
                danger: Rgba::from_hex(0xDC2626),
                is_light: true,
            }
        }
        match style {
            SurfaceStyle::Glass => tinted(
                0xF4F7FC, 0.88, 0xFFFFFF, 0.72, 0xE8EEF8, 0x2563EB, 0x0F172A, 0x334155,
                0x64748B, 0x1E3A8A, 0x60A5FA,
            ),
            SurfaceStyle::Graphite => tinted(
                0xF4F4F5, 0.96, 0xFFFFFF, 0.92, 0xE4E4E7, 0x7C3AED, 0x18181B, 0x3F3F46,
                0x71717A, 0x18181B, 0xA78BFA,
            ),
            SurfaceStyle::Acrylic | SurfaceStyle::Frost => Self::from_style(SurfaceStyle::Frost, false),
            SurfaceStyle::PureBlack | SurfaceStyle::PureWhite => {
                Self::from_style(SurfaceStyle::PureWhite, false)
            }
            SurfaceStyle::Rose => tinted(
                0xFFF1F2, 0.95, 0xFFFFFF, 0.84, 0xFFE4E6, 0xE11D48, 0x4C0519, 0x881337,
                0x9F1239, 0xE11D48, 0xFB7185,
            ),
            SurfaceStyle::Lavender => tinted(
                0xF5F3FF, 0.95, 0xFFFFFF, 0.84, 0xEDE9FE, 0x9333EA, 0x2E1065, 0x5B21B6,
                0x7C3AED, 0x7C3AED, 0xC084FC,
            ),
            SurfaceStyle::Peach => tinted(
                0xFFF7ED, 0.95, 0xFFFFFF, 0.84, 0xFFEDD5, 0xEA580C, 0x431407, 0x7C2D12,
                0x9A3412, 0xEA580C, 0xFB923C,
            ),
            SurfaceStyle::Sakura => tinted(
                0xFDF2F8, 0.95, 0xFFFFFF, 0.84, 0xFCE7F3, 0xDB2777, 0x500724, 0x831843,
                0x9D174D, 0xDB2777, 0xF472B6,
            ),
            SurfaceStyle::Candy => tinted(
                0xFAF5FF, 0.93, 0xFFFFFF, 0.82, 0xF3E8FF, 0xC026D3, 0x2E1065, 0x4C1D95,
                0x6D28D9, 0x0EA5E9, 0x38BDF8,
            ),
        }
    }

    /// Neutral overlay "ink": white on dark surfaces, near-black on light ones.
    /// Use for translucent fills/strokes instead of a hard-coded white.
    pub fn ink(&self, alpha: f32) -> Rgba {
        if self.is_light {
            Rgba::new(0.04, 0.06, 0.10, (alpha * 1.15).min(1.0))
        } else {
            Rgba::WHITE.with_alpha(alpha)
        }
    }

    pub fn from_style(style: SurfaceStyle, higher_contrast: bool) -> Self {
        let mut p = match style {
            SurfaceStyle::Glass => Self {
                bg: Rgba::from_hex_alpha(0x0E1016, 0.86),
                card: Rgba::from_hex_alpha(0x1B1F2A, 0.78),
                card_hover: Rgba::from_hex_alpha(0x262C3B, 0.88),
                border: Rgba::from_hex_alpha(0xFFFFFF, 0.14),
                accent: Rgba::from_hex(0x60A5FA),
                accent_soft: Rgba::from_hex_alpha(0x60A5FA, 0.20),
                text_primary: Rgba::from_hex_alpha(0xF8FAFC, 0.96),
                text_secondary: Rgba::from_hex_alpha(0xCBD5E1, 0.80),
                text_muted: Rgba::from_hex_alpha(0x94A3B8, 0.64),
                glow: Rgba::from_hex_alpha(0x60A5FA, 0.24),
                pill_bg: Rgba::from_hex_alpha(0x60A5FA, 0.24),
                pill_fg: Rgba::from_hex(0xFFFFFF),
                success: Rgba::from_hex(0x34D399),
                warning: Rgba::from_hex(0xFBBF24),
                danger: Rgba::from_hex(0xF87171),
                is_light: false,
            },
            SurfaceStyle::Graphite => Self {
                bg: Rgba::from_hex_alpha(0x16171B, 0.94),
                card: Rgba::from_hex_alpha(0x22242A, 0.92),
                card_hover: Rgba::from_hex_alpha(0x2D3038, 0.96),
                border: Rgba::from_hex_alpha(0xFFFFFF, 0.11),
                accent: Rgba::from_hex(0xA78BFA),
                accent_soft: Rgba::from_hex_alpha(0xA78BFA, 0.20),
                text_primary: Rgba::from_hex_alpha(0xF4F4F5, 0.96),
                text_secondary: Rgba::from_hex_alpha(0xA1A1AA, 0.86),
                text_muted: Rgba::from_hex_alpha(0x71717A, 0.72),
                glow: Rgba::from_hex_alpha(0xA78BFA, 0.22),
                pill_bg: Rgba::from_hex_alpha(0xA78BFA, 0.26),
                pill_fg: Rgba::from_hex(0xFFFFFF),
                success: Rgba::from_hex(0x4ADE80),
                warning: Rgba::from_hex(0xFACC15),
                danger: Rgba::from_hex(0xFB7185),
                is_light: false,
            },
            SurfaceStyle::Acrylic => Self {
                bg: Rgba::from_hex_alpha(0x141923, 0.76),
                card: Rgba::from_hex_alpha(0x202838, 0.70),
                card_hover: Rgba::from_hex_alpha(0x2B364B, 0.80),
                border: Rgba::from_hex_alpha(0xE2E8F0, 0.18),
                accent: Rgba::from_hex(0x38BDF8),
                accent_soft: Rgba::from_hex_alpha(0x38BDF8, 0.22),
                text_primary: Rgba::from_hex_alpha(0xF8FAFC, 0.97),
                text_secondary: Rgba::from_hex_alpha(0xCBD5E1, 0.84),
                text_muted: Rgba::from_hex_alpha(0x94A3B8, 0.68),
                glow: Rgba::from_hex_alpha(0x38BDF8, 0.26),
                pill_bg: Rgba::from_hex_alpha(0x38BDF8, 0.25),
                pill_fg: Rgba::from_hex(0xFFFFFF),
                success: Rgba::from_hex(0x2DD4BF),
                warning: Rgba::from_hex(0xFBBF24),
                danger: Rgba::from_hex(0xF87171),
                is_light: false,
            },
            SurfaceStyle::PureBlack => Self {
                bg: Rgba::from_hex_alpha(0x000000, 0.98),
                card: Rgba::from_hex_alpha(0x111114, 0.96),
                card_hover: Rgba::from_hex_alpha(0x1D1D22, 0.98),
                border: Rgba::from_hex_alpha(0xFFFFFF, 0.12),
                accent: Rgba::from_hex(0xFFFFFF),
                accent_soft: Rgba::from_hex_alpha(0xFFFFFF, 0.14),
                text_primary: Rgba::from_hex(0xFFFFFF),
                text_secondary: Rgba::from_hex_alpha(0xD4D4D8, 0.82),
                text_muted: Rgba::from_hex_alpha(0x8A8A94, 0.72),
                glow: Rgba::from_hex_alpha(0xFFFFFF, 0.14),
                pill_bg: Rgba::from_hex(0xFFFFFF),
                pill_fg: Rgba::from_hex(0x000000),
                success: Rgba::from_hex(0x22C55E),
                warning: Rgba::from_hex(0xF59E0B),
                danger: Rgba::from_hex(0xEF4444),
                is_light: false,
            },
            SurfaceStyle::Rose => Self {
                bg: Rgba::from_hex_alpha(0x1F1016, 0.92),
                card: Rgba::from_hex_alpha(0x311923, 0.88),
                card_hover: Rgba::from_hex_alpha(0x41212F, 0.94),
                border: Rgba::from_hex_alpha(0xFDA4AF, 0.22),
                accent: Rgba::from_hex(0xFB7185),
                accent_soft: Rgba::from_hex_alpha(0xFB7185, 0.24),
                text_primary: Rgba::from_hex(0xFFF1F2),
                text_secondary: Rgba::from_hex_alpha(0xFECDD3, 0.82),
                text_muted: Rgba::from_hex_alpha(0xFDA4AF, 0.64),
                glow: Rgba::from_hex_alpha(0xFB7185, 0.28),
                pill_bg: Rgba::from_hex_alpha(0xFB7185, 0.30),
                pill_fg: Rgba::from_hex(0xFFF1F2),
                success: Rgba::from_hex(0x4ADE80),
                warning: Rgba::from_hex(0xFBBF24),
                danger: Rgba::from_hex(0xF43F5E),
                is_light: false,
            },
            SurfaceStyle::Lavender => Self {
                bg: Rgba::from_hex_alpha(0x171326, 0.92),
                card: Rgba::from_hex_alpha(0x251F3D, 0.88),
                card_hover: Rgba::from_hex_alpha(0x322A52, 0.94),
                border: Rgba::from_hex_alpha(0xC4B5FD, 0.22),
                accent: Rgba::from_hex(0xC084FC),
                accent_soft: Rgba::from_hex_alpha(0xC084FC, 0.24),
                text_primary: Rgba::from_hex(0xF5F3FF),
                text_secondary: Rgba::from_hex_alpha(0xDDD6FE, 0.84),
                text_muted: Rgba::from_hex_alpha(0xC4B5FD, 0.65),
                glow: Rgba::from_hex_alpha(0xC084FC, 0.28),
                pill_bg: Rgba::from_hex_alpha(0xC084FC, 0.30),
                pill_fg: Rgba::from_hex(0xFFFFFF),
                success: Rgba::from_hex(0x34D399),
                warning: Rgba::from_hex(0xFBBF24),
                danger: Rgba::from_hex(0xFB7185),
                is_light: false,
            },
            SurfaceStyle::Peach => Self {
                bg: Rgba::from_hex_alpha(0x211510, 0.92),
                card: Rgba::from_hex_alpha(0x332119, 0.88),
                card_hover: Rgba::from_hex_alpha(0x442C22, 0.94),
                border: Rgba::from_hex_alpha(0xFDBA74, 0.22),
                accent: Rgba::from_hex(0xFB923C),
                accent_soft: Rgba::from_hex_alpha(0xFB923C, 0.24),
                text_primary: Rgba::from_hex(0xFFF7ED),
                text_secondary: Rgba::from_hex_alpha(0xFED7AA, 0.84),
                text_muted: Rgba::from_hex_alpha(0xFDBA74, 0.65),
                glow: Rgba::from_hex_alpha(0xFB923C, 0.28),
                pill_bg: Rgba::from_hex_alpha(0xFB923C, 0.30),
                pill_fg: Rgba::from_hex(0xFFFFFF),
                success: Rgba::from_hex(0x4ADE80),
                warning: Rgba::from_hex(0xFACC15),
                danger: Rgba::from_hex(0xF87171),
                is_light: false,
            },
            SurfaceStyle::Sakura => Self {
                bg: Rgba::from_hex_alpha(0x261520, 0.90),
                card: Rgba::from_hex_alpha(0x3A2031, 0.86),
                card_hover: Rgba::from_hex_alpha(0x4D2B41, 0.92),
                border: Rgba::from_hex_alpha(0xF9A8D4, 0.26),
                accent: Rgba::from_hex(0xF472B6),
                accent_soft: Rgba::from_hex_alpha(0xF472B6, 0.24),
                text_primary: Rgba::from_hex(0xFDF2F8),
                text_secondary: Rgba::from_hex_alpha(0xFBCFE8, 0.86),
                text_muted: Rgba::from_hex_alpha(0xF9A8D4, 0.68),
                glow: Rgba::from_hex_alpha(0xF472B6, 0.30),
                pill_bg: Rgba::from_hex_alpha(0xF472B6, 0.32),
                pill_fg: Rgba::from_hex(0xFFFFFF),
                success: Rgba::from_hex(0x34D399),
                warning: Rgba::from_hex(0xFBBF24),
                danger: Rgba::from_hex(0xFB7185),
                is_light: false,
            },
            SurfaceStyle::Candy => Self {
                bg: Rgba::from_hex_alpha(0x16122B, 0.90),
                card: Rgba::from_hex_alpha(0x241D46, 0.86),
                card_hover: Rgba::from_hex_alpha(0x31285E, 0.92),
                border: Rgba::from_hex_alpha(0x38BDF8, 0.28),
                accent: Rgba::from_hex(0xE879F9),
                accent_soft: Rgba::from_hex_alpha(0xE879F9, 0.24),
                text_primary: Rgba::from_hex(0xFAF5FF),
                text_secondary: Rgba::from_hex_alpha(0xE0E7FF, 0.86),
                text_muted: Rgba::from_hex_alpha(0xA5B4FC, 0.68),
                glow: Rgba::from_hex_alpha(0x38BDF8, 0.30),
                pill_bg: Rgba::from_hex_alpha(0xE879F9, 0.32),
                pill_fg: Rgba::from_hex(0xFFFFFF),
                success: Rgba::from_hex(0x2DD4BF),
                warning: Rgba::from_hex(0xFDE047),
                danger: Rgba::from_hex(0xFB7185),
                is_light: false,
            },
            SurfaceStyle::PureWhite => Self {
                bg: Rgba::from_hex_alpha(0xFFFFFF, 0.98),
                card: Rgba::from_hex_alpha(0xF1F2F5, 0.96),
                card_hover: Rgba::from_hex_alpha(0xE5E7EB, 0.98),
                border: Rgba::from_hex_alpha(0x000000, 0.10),
                accent: Rgba::from_hex(0x2563EB),
                accent_soft: Rgba::from_hex_alpha(0x2563EB, 0.14),
                text_primary: Rgba::from_hex_alpha(0x0B0F19, 0.94),
                text_secondary: Rgba::from_hex_alpha(0x374151, 0.86),
                text_muted: Rgba::from_hex_alpha(0x6B7280, 0.80),
                glow: Rgba::from_hex_alpha(0x2563EB, 0.16),
                pill_bg: Rgba::from_hex(0x111827),
                pill_fg: Rgba::from_hex(0xFFFFFF),
                success: Rgba::from_hex(0x16A34A),
                warning: Rgba::from_hex(0xD97706),
                danger: Rgba::from_hex(0xDC2626),
                is_light: true,
            },
            SurfaceStyle::Frost => Self {
                bg: Rgba::from_hex_alpha(0xF8FAFC, 0.80),
                card: Rgba::from_hex_alpha(0xFFFFFF, 0.62),
                card_hover: Rgba::from_hex_alpha(0xFFFFFF, 0.82),
                border: Rgba::from_hex_alpha(0x0F172A, 0.12),
                accent: Rgba::from_hex(0x0EA5E9),
                accent_soft: Rgba::from_hex_alpha(0x0EA5E9, 0.16),
                text_primary: Rgba::from_hex_alpha(0x0F172A, 0.94),
                text_secondary: Rgba::from_hex_alpha(0x334155, 0.86),
                text_muted: Rgba::from_hex_alpha(0x64748B, 0.80),
                glow: Rgba::from_hex_alpha(0x0EA5E9, 0.18),
                pill_bg: Rgba::from_hex_alpha(0x0EA5E9, 0.22),
                pill_fg: Rgba::from_hex(0x0F172A),
                success: Rgba::from_hex(0x059669),
                warning: Rgba::from_hex(0xD97706),
                danger: Rgba::from_hex(0xE11D48),
                is_light: true,
            },
        };

        if higher_contrast && p.is_light {
            p.bg = p.bg.with_alpha((p.bg.a + 0.08).min(0.99));
            p.text_primary = Rgba::from_hex(0x000000);
            p.text_secondary = p.text_secondary.with_alpha(0.95);
            p.text_muted = p.text_muted.with_alpha(0.88);
            p.border = p.border.with_alpha((p.border.a + 0.10).min(0.40));
            return p;
        }
        if higher_contrast {
            p.bg = p.bg.with_alpha((p.bg.a + 0.08).min(0.99));
            p.text_primary = Rgba::WHITE;
            p.text_secondary = p.text_secondary.with_alpha(0.95);
            p.text_muted = p.text_muted.with_alpha(0.84);
            p.border = p.border.with_alpha((p.border.a + 0.12).min(0.45));
        }

        p
    }
}

/// Day/night base of the desktop surfaces (Taskbar, Notch/Island, Start):
/// Light/Dark as chosen, or Windows' app theme for System.
pub fn theme_is_light(cfg: &crate::config::AppConfig) -> bool {
    use crate::config::SettingsTheme;
    match cfg.bar_theme {
        SettingsTheme::Dark => false,
        SettingsTheme::Light => true,
        SettingsTheme::System => windows_light_theme_cached(),
    }
}

/// `Pure White` / `Frost` were short-lived separate surfaces; they are now the
/// light variants of `Pure Black` / `Acrylic` (configs saved with them keep working).
pub fn normalized_surface(style: SurfaceStyle) -> SurfaceStyle {
    match style {
        SurfaceStyle::PureWhite => SurfaceStyle::PureBlack,
        SurfaceStyle::Frost => SurfaceStyle::Acrylic,
        other => other,
    }
}

/// `AppsUseLightTheme`, re-read at most once per second (called every frame).
fn windows_light_theme_cached() -> bool {
    use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
    static VALUE: AtomicU8 = AtomicU8::new(2);
    static READ_AT_MS: AtomicU64 = AtomicU64::new(0);
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let cached = VALUE.load(Ordering::Relaxed);
    if cached != 2 && now_ms.saturating_sub(READ_AT_MS.load(Ordering::Relaxed)) < 1000 {
        return cached == 1;
    }
    let light = crate::services::quick_tools::is_windows_light_theme();
    VALUE.store(light as u8, Ordering::Relaxed);
    READ_AT_MS.store(now_ms, Ordering::Relaxed);
    light
}

/// Critically/slightly under-damped spring animator for smooth Dynamic Island geometry & opacity.
#[derive(Debug, Clone, Copy)]
pub struct SpringVal {
    pub value: f32,
    pub target: f32,
    pub velocity: f32,
}

impl SpringVal {
    pub const fn new(initial: f32) -> Self {
        Self {
            value: initial,
            target: initial,
            velocity: 0.0,
        }
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn is_settled(&self) -> bool {
        self.is_settled_eps(0.002, 0.005)
    }

    pub fn is_settled_eps(&self, pos_eps: f32, vel_eps: f32) -> bool {
        (self.value - self.target).abs() < pos_eps && self.velocity.abs() < vel_eps
    }

    /// Advance spring by `dt` seconds. Returns `true` if value changed / still animating.
    pub fn step(&mut self, dt: f32, speed: AnimationSpeed, reduce_motion: bool) -> bool {
        self.step_eps(dt, speed, reduce_motion, 0.002, 0.005)
    }

    /// Advance spring by `dt` seconds with custom position/velocity settling thresholds.
    pub fn step_eps(
        &mut self,
        dt: f32,
        speed: AnimationSpeed,
        reduce_motion: bool,
        pos_eps: f32,
        vel_eps: f32,
    ) -> bool {
        if self.is_settled_eps(pos_eps, vel_eps) {
            if self.value != self.target {
                self.value = self.target;
                self.velocity = 0.0;
                return true;
            }
            return false;
        }

        if reduce_motion {
            self.value = self.target;
            self.velocity = 0.0;
            return true;
        }

        let dt = dt.clamp(0.001, 0.05);
        let (stiffness, damping) = match speed {
            AnimationSpeed::Relaxed => (160.0_f32, 22.0_f32),
            AnimationSpeed::Normal => (260.0_f32, 28.0_f32),
            AnimationSpeed::Quick => (420.0_f32, 36.0_f32),
        };

        // Two sub-steps for stability at lower frame rates
        let sub_dt = dt * 0.5;
        for _ in 0..2 {
            let force = (self.target - self.value) * stiffness;
            let damp = self.velocity * damping;
            self.velocity += (force - damp) * sub_dt;
            self.value += self.velocity * sub_dt;
        }

        if self.is_settled_eps(pos_eps, vel_eps) {
            self.value = self.target;
            self.velocity = 0.0;
        }
        true
    }
}

#[inline]
pub fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

#[inline]
pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// Resolve a `FontChoice` to the best installed Windows font family name,
/// gracefully falling back to `"Segoe UI Variable Display"` or `"Segoe UI"`.
pub fn resolve_font_family(choice: FontChoice) -> &'static str {
    static CACHE: OnceLock<Mutex<HashMap<FontChoice, &'static str>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));

    if let Ok(guard) = cache.lock() {
        if let Some(&cached) = guard.get(&choice) {
            return cached;
        }
    }

    let candidates: &[&'static str] = match choice {
        FontChoice::SegoeUI => &["Segoe UI Variable Display", "Segoe UI"],
        FontChoice::Geist => &["Geist", "Segoe UI Variable Display", "Segoe UI"],
        FontChoice::Inter => &["Inter", "Segoe UI Variable Display", "Segoe UI"],
        FontChoice::Roboto => &["Roboto", "Segoe UI Variable Display", "Segoe UI"],
        FontChoice::NotoSans => &["Noto Sans", "Segoe UI Variable Display", "Segoe UI"],
        FontChoice::Manrope => &["Manrope", "Segoe UI Variable Display", "Segoe UI"],
        FontChoice::Nunito => &["Nunito", "Segoe UI Variable Display", "Segoe UI"],
    };

    let resolved = probe_installed_font(candidates).unwrap_or("Segoe UI");

    if let Ok(mut guard) = cache.lock() {
        guard.insert(choice, resolved);
    }
    resolved
}

fn probe_installed_font(candidates: &[&'static str]) -> Option<&'static str> {
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
        if let Some(custom_coll) = crate::win32::d2d::load_custom_font_collection(&factory) {
            for &name in candidates {
                let wide = HSTRING::from(name);
                let mut idx = 0u32;
                let mut exists = windows::Win32::Foundation::BOOL(0);
                if custom_coll
                    .FindFamilyName(&wide, &mut idx, &mut exists)
                    .is_ok()
                    && exists.as_bool()
                {
                    return Some(name);
                }
            }
        }
        let mut collection = None;
        factory.GetSystemFontCollection(&mut collection, false).ok()?;
        let collection = collection?;

        for &name in candidates {
            let wide = HSTRING::from(name);
            let mut idx = 0u32;
            let mut exists = windows::Win32::Foundation::BOOL(0);
            if collection
                .FindFamilyName(&wide, &mut idx, &mut exists)
                .is_ok()
                && exists.as_bool()
            {
                return Some(name);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::d2d::{D2dEngine, LayeredSurface};

    #[test]
    fn test_custom_fonts_resolve() {
        assert_eq!(resolve_font_family(FontChoice::Geist), "Geist");
        assert_eq!(resolve_font_family(FontChoice::Inter), "Inter");
        assert_eq!(resolve_font_family(FontChoice::Roboto), "Roboto");
        assert_eq!(resolve_font_family(FontChoice::NotoSans), "Noto Sans");
        assert_eq!(resolve_font_family(FontChoice::Manrope), "Manrope");
        assert_eq!(resolve_font_family(FontChoice::Nunito), "Nunito");

        let engine = D2dEngine::new().expect("D2dEngine::new");
        let surface = LayeredSurface::new(&engine, 200, 50).expect("LayeredSurface::new");
        let canvas = surface.canvas(&engine);
        for choice in [
            FontChoice::SegoeUI,
            FontChoice::Geist,
            FontChoice::Inter,
            FontChoice::Roboto,
            FontChoice::NotoSans,
            FontChoice::Manrope,
            FontChoice::Nunito,
        ] {
            let family = resolve_font_family(choice);
            let (w, h) = canvas.measure_text("NotchMonard 123", family, 14.0, false, 400.0, 40.0);
            assert!(w > 20.0 && h > 5.0, "failed to measure font {family}");
        }
    }
}
