pub mod controls;
mod drop;
pub mod sections;

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::size_of;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Instant;

use std::ffi::c_void;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, FindWindowW, GetClientRect,
    GetWindowLongPtrW, KillTimer, LoadCursorW, RegisterClassExW, SetCursor, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA,
    IDC_ARROW, IDC_HAND, MINMAXINFO, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_RESTORE, SW_SHOW,
    SW_SHOWNA, WINDOW_EX_STYLE, WM_CAPTURECHANGED, WM_CLOSE, WM_DPICHANGED, WM_ERASEBKGND,
    WM_GETMINMAXINFO, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT,
    WM_SETCURSOR, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};

use crate::config::{
    AnimationSpeed, AppConfig, ClipboardViewMode, FontChoice, IslandAlignment, IslandShape,
    MonitorMode, MotionMode, MusicBackgroundStyle, MusicProgressStyle, PetKind, RestingMode,
    SettingsTheme, SurfaceStyle, TaskbarAppsMode, TaskbarLayout, TaskbarPosition, VisualizerStyle,
};
use crate::services::{ai_agents, quick_tools};
use crate::state::{AppState, AudioCommand, NoticeKind};
use crate::theme::{resolve_font_family, Rgba};
use crate::ui::icons::IconId;
use crate::win32::d2d::{D2dEngine, HwndD2dSurface};
use crate::win32::dpi;
use crate::win32::taskbar_ctrl::launch_exe;
use crate::win32::{enable_dark_titlebar, set_capture_exclusion};

use controls::{draw_live_preview_banner, draw_section_banner, draw_sidebar, UiBuilder};
use sections::*;

const INITIAL_W: i32 = 1020;
const INITIAL_H: i32 = 720;
const MIN_W: i32 = 760;
const MIN_H: i32 = 520;
const SETTINGS_ANIM_TIMER_ID: usize = 77;
pub(super) const SIDEBAR_W: f32 = 250.0;

fn active_section_for_scroll(
    offsets: &[(SettingsSection, f32); 11],
    scroll_y: f32,
    max_scroll: f32,
    view_h: f32,
) -> SettingsSection {
    if max_scroll > 0.0 && scroll_y >= max_scroll - 6.0 {
        return offsets
            .last()
            .map(|&(sec, _)| sec)
            .unwrap_or(SettingsSection::About);
    }
    let threshold = scroll_y + view_h * 0.28;
    let mut current = offsets[0].0;
    for &(sec, off) in offsets {
        if off <= threshold {
            current = sec;
        } else {
            break;
        }
    }
    current
}

/// UI scale at 100% (96 DPI): the size that reads right on a 1080p display.
const BASE_UI_SCALE: f32 = 0.924;

fn compute_res_scale(mon: &dpi::MonitorRect) -> f32 {
    // Follow the display's Windows scaling only, like native apps: the
    // resolution itself must not enlarge the UI (a 1600p panel at 125% used to
    // get 1.66x the 1080p size instead of 1.25x).
    let dpi_factor = (mon.dpi as f32 / 96.0).clamp(0.75, 3.0);
    (BASE_UI_SCALE * dpi_factor).clamp(0.70, 2.80)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct SettingsPalette {
    pub(super) is_light: bool,
    pub(super) bg_app: Rgba,
    pub(super) bg_backdrop: Rgba,
    pub(super) bg_sidebar: Rgba,
    pub(super) bg_card: Rgba,
    pub(super) bg_control: Rgba,
    pub(super) bg_control_hover: Rgba,
    pub(super) text_primary: Rgba,
    pub(super) text_secondary: Rgba,
    pub(super) text_body: Rgba,
    pub(super) text_muted: Rgba,
    pub(super) border_hairline: Rgba,
    pub(super) border_card: Rgba,
    pub(super) border_control: Rgba,
    pub(super) border_control_hover: Rgba,
    pub(super) sidebar_badge_bg: Rgba,
    pub(super) sidebar_badge_border: Rgba,
    pub(super) sidebar_badge_fg: Rgba,
    pub(super) sidebar_active_bg: Rgba,
    pub(super) sidebar_active_fg: Rgba,
    pub(super) sidebar_hover_bg: Rgba,
    pub(super) sidebar_hover_fg: Rgba,
    pub(super) sidebar_fg: Rgba,
    pub(super) pill_track_bg: Rgba,
    pub(super) pill_track_border: Rgba,
    pub(super) pill_active_bg: Rgba,
    pub(super) pill_active_fg: Rgba,
    pub(super) pill_inactive_bg: Rgba,
    pub(super) pill_inactive_hover: Rgba,
    pub(super) pill_inactive_fg: Rgba,
    pub(super) switch_off_bg: Rgba,
    pub(super) switch_off_hover: Rgba,
    pub(super) switch_off_border: Rgba,
    pub(super) slider_track_bg: Rgba,
    pub(super) slider_fill: Rgba,
    pub(super) slider_thumb: Rgba,
    pub(super) slider_thumb_ring: Rgba,
    pub(super) scrollbar_thumb: Rgba,
    pub(super) banner_border: Rgba,
    pub(super) kbd_bg: Rgba,
    pub(super) kbd_border: Rgba,
    pub(super) kbd_fg: Rgba,
}

impl SettingsPalette {
    pub(super) fn new(light: bool) -> Self {
        if light {
            Self {
                is_light: true,
                bg_app: Rgba::from_hex(0xFFFFFF),
                bg_backdrop: Rgba::from_hex(0xF1F2F5),
                bg_sidebar: Rgba::from_hex(0xE9EBEF),
                bg_card: Rgba::from_hex(0xFFFFFF),
                bg_control: Rgba::from_hex(0xEDEFF3),
                bg_control_hover: Rgba::from_hex(0xE2E5EA),
                text_primary: Rgba::from_hex(0x111827),
                text_secondary: Rgba::from_hex(0x5B6472),
                text_body: Rgba::from_hex(0x374151),
                text_muted: Rgba::from_hex(0x6B7280),
                border_hairline: Rgba::from_hex(0xE3E6EB),
                border_card: Rgba::from_hex(0xD8DCE3),
                border_control: Rgba::from_hex(0xD1D5DB),
                border_control_hover: Rgba::from_hex(0x9CA3AF),
                sidebar_badge_bg: Rgba::from_hex(0x111827),
                sidebar_badge_border: Rgba::from_hex(0x111827),
                sidebar_badge_fg: Rgba::WHITE,
                sidebar_active_bg: Rgba::from_hex(0x111827),
                sidebar_active_fg: Rgba::WHITE,
                sidebar_hover_bg: Rgba::from_hex_alpha(0x111827, 0.06),
                sidebar_hover_fg: Rgba::from_hex(0x111827),
                sidebar_fg: Rgba::from_hex(0x4B5563),
                pill_track_bg: Rgba::from_hex(0xF3F4F6),
                pill_track_border: Rgba::from_hex(0xE5E7EB),
                pill_active_bg: Rgba::from_hex(0x111827),
                pill_active_fg: Rgba::WHITE,
                pill_inactive_bg: Rgba::from_hex(0xF9FAFB),
                pill_inactive_hover: Rgba::from_hex(0xE5E7EB),
                pill_inactive_fg: Rgba::from_hex(0x374151),
                switch_off_bg: Rgba::from_hex(0xD1D5DB),
                switch_off_hover: Rgba::from_hex(0x9CA3AF),
                switch_off_border: Rgba::from_hex(0xCBD5E1),
                slider_track_bg: Rgba::from_hex(0xE5E7EB),
                slider_fill: Rgba::from_hex(0x111827),
                slider_thumb: Rgba::from_hex(0x111827),
                slider_thumb_ring: Rgba::WHITE,
                scrollbar_thumb: Rgba::from_hex_alpha(0x111827, 0.22),
                banner_border: Rgba::from_hex(0xE5E7EB),
                kbd_bg: Rgba::from_hex(0xF3F4F6),
                kbd_border: Rgba::from_hex(0xE5E7EB),
                kbd_fg: Rgba::from_hex(0x111827),
            }
        } else {
            Self {
                is_light: false,
                bg_app: Rgba::from_hex(0x050507),
                bg_backdrop: Rgba::from_hex(0x0B0B10),
                bg_sidebar: Rgba::from_hex(0x07070A),
                bg_card: Rgba::from_hex(0x15151D),
                bg_control: Rgba::from_hex(0x1D1D27),
                bg_control_hover: Rgba::from_hex(0x272733),
                text_primary: Rgba::from_hex(0xF8FAFC),
                text_secondary: Rgba::from_hex(0x9AA7BA),
                text_body: Rgba::from_hex(0xCBD5E1),
                text_muted: Rgba::from_hex_alpha(0xFFFFFF, 0.52),
                border_hairline: Rgba::from_hex_alpha(0xFFFFFF, 0.07),
                border_card: Rgba::from_hex_alpha(0xFFFFFF, 0.12),
                border_control: Rgba::from_hex_alpha(0xFFFFFF, 0.14),
                border_control_hover: Rgba::from_hex_alpha(0xFFFFFF, 0.22),
                sidebar_badge_bg: Rgba::from_hex_alpha(0xFFFFFF, 0.09),
                sidebar_badge_border: Rgba::from_hex_alpha(0xFFFFFF, 0.14),
                sidebar_badge_fg: Rgba::WHITE,
                sidebar_active_bg: Rgba::from_hex_alpha(0xFFFFFF, 0.08),
                sidebar_active_fg: Rgba::WHITE,
                sidebar_hover_bg: Rgba::from_hex_alpha(0xFFFFFF, 0.04),
                sidebar_hover_fg: Rgba::from_hex_alpha(0xFFFFFF, 0.85),
                sidebar_fg: Rgba::from_hex_alpha(0xFFFFFF, 0.56),
                pill_track_bg: Rgba::from_hex_alpha(0xFFFFFF, 0.06),
                pill_track_border: Rgba::from_hex_alpha(0xFFFFFF, 0.08),
                pill_active_bg: Rgba::WHITE,
                pill_active_fg: Rgba::from_hex(0x060608),
                pill_inactive_bg: Rgba::from_hex_alpha(0xFFFFFF, 0.05),
                pill_inactive_hover: Rgba::from_hex_alpha(0xFFFFFF, 0.09),
                pill_inactive_fg: Rgba::from_hex(0xCBD5E1),
                switch_off_bg: Rgba::from_hex_alpha(0xFFFFFF, 0.10),
                switch_off_hover: Rgba::from_hex_alpha(0xFFFFFF, 0.16),
                switch_off_border: Rgba::from_hex_alpha(0xFFFFFF, 0.12),
                slider_track_bg: Rgba::from_hex_alpha(0xFFFFFF, 0.12),
                slider_fill: Rgba::WHITE,
                slider_thumb: Rgba::WHITE,
                slider_thumb_ring: Rgba::from_hex(0x060608),
                scrollbar_thumb: Rgba::from_hex_alpha(0xFFFFFF, 0.22),
                banner_border: Rgba::from_hex_alpha(0xFFFFFF, 0.10),
                kbd_bg: Rgba::from_hex_alpha(0xFFFFFF, 0.06),
                kbd_border: Rgba::from_hex_alpha(0xFFFFFF, 0.10),
                kbd_fg: Rgba::from_hex(0xF8FAFC),
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsSection {
    General,
    Appearance,
    Island,
    Taskbar,
    Panels,
    HudsAudio,
    Gaming,
    Streaming,
    AiAgents,
    Utilities,
    About,
}

impl SettingsSection {
    pub(super) const ALL: &'static [SettingsSection] = &[
        SettingsSection::General,
        SettingsSection::Appearance,
        SettingsSection::Island,
        SettingsSection::Taskbar,
        SettingsSection::Panels,
        SettingsSection::HudsAudio,
        SettingsSection::Gaming,
        SettingsSection::Streaming,
        SettingsSection::AiAgents,
        SettingsSection::Utilities,
        SettingsSection::About,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Island => "Island",
            Self::Taskbar => "Taskbar",
            Self::Panels => "Panels",
            Self::HudsAudio => "HUDs & Audio",
            Self::Gaming => "Gaming",
            Self::Streaming => "Streaming",
            Self::AiAgents => "AI Agents",
            Self::Utilities => "Utilities",
            Self::About => "About",
        }
    }

    pub(super) fn subtitle(self) -> &'static str {
        match self {
            Self::General => "App behavior, multi-display layout, accessibility, hotkeys, and configuration",
            Self::Appearance => "Global design shared by Notch and Island: corners, font, surface material, theme, and motion",
            Self::Island => "Notch shape, resting state, behavior, fullscreen hiding, and Now Playing",
            Self::Taskbar => "Detachable & top-bar dockable taskbar placement and desktop behavior",
            Self::Panels => "Notifications, Files Shelf, Send to Phone, Clipboard, and Downloads",
            Self::HudsAudio => "On-screen Volume & Brightness HUDs and live audio controls",
            Self::Gaming => "Gamer overlay strip and lightweight real-time telemetry readouts",
            Self::Streaming => "Capture exclusion privacy and OBS Studio WebSocket integration",
            Self::AiAgents => "Live AI coding agent hooks and completion alerts",
            Self::Utilities => "Vorssaint-style quick desktop utilities and live workspace stats",
            Self::About => "Win11Notch architecture, version, and acknowledgments",
        }
    }

    pub(super) fn icon(self) -> IconId {
        match self {
            Self::General => IconId::Sliders,
            Self::Appearance => IconId::Palette,
            Self::Island => IconId::Sparkles,
            Self::Taskbar => IconId::Dock,
            Self::Panels => IconId::Grid,
            Self::HudsAudio => IconId::VolumeHigh,
            Self::Gaming => IconId::Cpu,
            Self::Streaming => IconId::Monitor,
            Self::AiAgents => IconId::Terminal,
            Self::Utilities => IconId::Scissors,
            Self::About => IconId::Star,
        }
    }

    pub(super) fn has_preview(self) -> bool {
        matches!(
            self,
            Self::General | Self::Appearance | Self::Island | Self::Taskbar
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct RectF {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
}

impl RectF {
    pub(super) fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub(super) fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SliderId {
    DistanceFromTop,
    SizePercent,
    OpenSizePercent,
    CornerPercent,
    OpenDelayMs,
    HoverCloseDelayMs,
    TabScrollDelayMs,
    TaskbarHorizHeight,
    TaskbarVertWidth,
    NotificationTimeSec,
    MasterVolume,
}

#[derive(Debug, Clone)]
pub(super) enum Action {
    SelectSection(SettingsSection),
    SetPreviewOpen(bool),
    ToggleBool(BoolField),
    SetShape(IslandShape),
    SetIslandAlignment(IslandAlignment),
    SetRestingMode(RestingMode),
    SetPet(PetKind),
    SetMotion(MotionMode),
    SetVisualizer(VisualizerStyle),
    SetMusicBackground(MusicBackgroundStyle),
    SetMusicProgressStyle(MusicProgressStyle),
    SetClipboardViewMode(ClipboardViewMode),
    SetFont(FontChoice),
    SetSurface(SurfaceStyle),
    SetAnimSpeed(AnimationSpeed),
    SetBarTheme(SettingsTheme),
    SetMonitorMode(MonitorMode),
    SetTaskbarPosition(TaskbarPosition),
    SetTaskbarStyle(IslandShape),
    SetTaskbarLayout(TaskbarLayout),
    SetTaskbarAppsMode(TaskbarAppsMode),
    SetTaskbarDetachedVertical(bool),
    SetTaskbarMode(bool, bool),
    RestoreWindowsTaskbar,
    OpenConfigFolder,
    ResetDefaults,
    ToggleMasterMute,
    ToggleMicMute,
    ProbeObs,
    AdjustObsPort(i32),
    ToggleAgentHook(&'static str),
    ClearAgentSessions,
    ToolKeepAwake,
    ToolSnip,
    ToolColorPicker,
    ToolDarkMode,
    ToolEmptyRecycleBin,
    ToggleNotificationAppExclusion(String),
    SliderTrack {
        id: SliderId,
        track_x: f32,
        track_w: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum BoolField {
    IslandEnabled,
    TaskbarEnabled,
    RunAtStartup,
    LyricsEnabled,
    ShowSongTitleClosed,
    KeepAwake,
    HigherContrast,
    ReduceMotion,
    KeepNoticesLonger,
    HiddenUntilHover,
    OrbitButtons,
    ReverseScroll,
    HideInFullscreen,
    HideInFullscreenAttached,
    DisableIslandWhileGaming,
    TaskbarReplaceWindows,
    TaskbarReserveSpace,
    TaskbarHideOverMax,
    TaskbarShowMetrics,
    TaskbarShowMedia,
    TaskbarShowDesktopBtn,
    TaskbarGroupWindows,
    MirrorNotifications,
    NotificationsClockTimes,
    FilesTabEnabled,
    SendToPhoneEnabled,
    ClipboardHistoryEnabled,
    DownloadsWatchEnabled,
    VolumeHud,
    BrightnessHud,
    GamerOverlayEnabled,
    GamerShowEverywhere,
    GamerShowFps,
    GamerShowCpu,
    GamerShowGpu,
    GamerShowRam,
    GamerShowNet,
    HideFromCapture,
    ObsEnabled,
    AiAgentsEnabled,
    AiNotifyOnFinish,
}

#[derive(Debug, Clone)]
pub(super) struct ClickTarget {
    pub(super) rect: RectF,
    pub(super) action: Action,
    pub(super) in_content: bool,
}

#[derive(Debug, Clone, Copy)]
struct ActiveSlider {
    id: SliderId,
    track_x: f32,
    track_w: f32,
}

#[derive(Clone, Copy)]
pub(super) struct Spring1 {
    pub(super) pos: f32,
    pub(super) vel: f32,
}

impl Spring1 {
    pub(super) fn step(&mut self, target: f32, dt: f32) -> bool {
        let dt = dt.clamp(0.001, 0.033);
        let (k, c) = (600.0_f32, 36.0_f32);
        for _ in 0..2 {
            let a = (target - self.pos) * k - self.vel * c;
            self.vel += a * dt * 0.5;
            self.pos += self.vel * dt * 0.5;
        }
        let moving = (target - self.pos).abs() > 0.002 || self.vel.abs() > 0.02;
        if !moving {
            self.pos = target;
            self.vel = 0.0;
        }
        moving
    }
}

struct SettingsInner {
    hwnd: HWND,
    state: AppState,
    engine: Rc<D2dEngine>,
    surface: Option<HwndD2dSurface>,
    width: u32,
    height: u32,
    res_scale: f32,
    visible: bool,

    section: SettingsSection,
    preview_open: bool,
    scroll_y: f32,
    scroll_target: Option<f32>,
    max_scroll: f32,
    section_offsets: [(SettingsSection, f32); 11],
    scrollbar_thumb: Option<(RectF, f32, f32)>,
    dragging_scrollbar: Option<f32>,
    scroll_timer_active: bool,
    last_hover_target_idx: Option<usize>,
    last_hover_scrollbar: bool,

    mouse_inside: bool,
    hover_pos: Option<(f32, f32)>,
    targets: Vec<ClickTarget>,
    dragging_slider: Option<ActiveSlider>,

    agent_statuses: [(
        &'static str,
        &'static str,
        &'static str,
        ai_agents::AgentHookStatus,
    ); 4],
    toggles: HashMap<BoolField, Spring1>,
    last_frame: Instant,
    anim_active: bool,
    local_dirty: bool,
    last_light_theme: Option<bool>,
    last_monitor_key: Option<(i32, i32, i32, u32)>,
    /// Water-drop opening transition from the notch (while running).
    drop: Option<drop::DropTransition>,
}

/// Native dark Windows 11 Settings Window for NotchMonard.
pub struct SettingsWindow {
    inner: Rc<RefCell<SettingsInner>>,
}

impl SettingsWindow {
    pub fn create(state: AppState, engine: Rc<D2dEngine>) -> windows::core::Result<Self> {
        register_settings_class()?;

        let hinstance = unsafe { GetModuleHandleW(None)? };
        // Open Settings on the display the user is actually looking at (the same
        // one that usually hosts the Island) instead of always the primary screen.
        let (cur_x, cur_y) = dpi::cursor_pos();
        let mon = dpi::monitor_from_point(cur_x, cur_y);
        let res_scale = compute_res_scale(&mon);
        let win_w = ((INITIAL_W as f32 * res_scale).round() as i32)
            .min(mon.work_width() - 40)
            .max(MIN_W);
        let win_h = ((INITIAL_H as f32 * res_scale).round() as i32)
            .min(mon.work_height() - 40)
            .max(MIN_H);
        let x = mon.left + (mon.width() - win_w) / 2;
        let y = mon.top + (mon.height() - win_h) / 2;

        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("NotchMonardSettingsClass"),
                w!("Win11Notch Settings"),
                WS_OVERLAPPEDWINDOW,
                x,
                y,
                win_w,
                win_h,
                None,
                None,
                hinstance,
                None,
            )?
        };

        enable_dark_titlebar(hwnd);

        let mut cr = RECT::default();
        unsafe {
            let _ = GetClientRect(hwnd, &mut cr);
        }
        let cw = (cr.right - cr.left).max(1) as u32;
        let ch = (cr.bottom - cr.top).max(1) as u32;

        // Defer HwndD2dSurface creation until Settings is actually opened to keep idle RAM ultra-low.
        let inner = Rc::new(RefCell::new(SettingsInner {
            hwnd,
            state,
            engine,
            surface: None,
            width: cw,
            height: ch,
            res_scale,
            visible: false,
            section: SettingsSection::General,
            preview_open: false,
            scroll_y: 0.0,
            scroll_target: None,
            max_scroll: 0.0,
            section_offsets: std::array::from_fn(|i| (SettingsSection::ALL[i], 0.0)),
            scrollbar_thumb: None,
            dragging_scrollbar: None,
            scroll_timer_active: false,
            last_hover_target_idx: None,
            last_hover_scrollbar: false,
            mouse_inside: false,
            hover_pos: None,
            targets: Vec::with_capacity(96),
            dragging_slider: None,
            agent_statuses: fetch_agent_statuses(),
            toggles: HashMap::new(),
            last_frame: Instant::now(),
            anim_active: false,
            local_dirty: true,
            last_light_theme: None,
            last_monitor_key: None,
            drop: None,
        }));

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&inner) as isize);
        }

        Ok(Self { inner })
    }

    pub fn hwnd(&self) -> HWND {
        self.inner.borrow().hwnd
    }

    pub fn show(&mut self) {
        let hwnd = {
            let mut inner = self.inner.borrow_mut();
            inner.visible = true;
            inner.agent_statuses = fetch_agent_statuses();
            // Re-evaluate DPI in case the window was dragged to another display while hidden.
            inner.res_scale = compute_res_scale(&dpi::monitor_from_window(inner.hwnd));
            inner.local_dirty = true;
            inner.hwnd
        };
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        self.inner.borrow_mut().render();
    }

    pub fn hide(&mut self) {
        let hwnd = {
            let mut inner = self.inner.borrow_mut();
            inner.visible = false;
            inner.surface = None;
            inner.hwnd
        };
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }

    pub fn is_visible(&self) -> bool {
        self.inner.borrow().visible
    }

    /// True while the opening transition runs (the main loop keeps full frame rate).
    pub fn is_animating(&self) -> bool {
        self.inner.borrow().drop.is_some()
    }

    /// Start the water-drop transition from the Island body `origin`; false if
    /// it cannot run (the caller then shows the window directly).
    fn start_drop(&mut self, origin: [f32; 4]) -> bool {
        let mut inner = self.inner.borrow_mut();
        if inner.visible || inner.drop.is_some() {
            return false;
        }
        let Ok(cfg) = inner.state.lock().map(|s| s.config.clone()) else {
            return false;
        };
        if cfg.motion_mode == crate::config::MotionMode::BatterySaver || origin[2] < 8.0 {
            return false;
        }
        let mut wr = RECT::default();
        unsafe {
            if windows::Win32::UI::WindowsAndMessaging::GetWindowRect(inner.hwnd, &mut wr).is_err()
            {
                return false;
            }
        }
        let notch_pal = crate::theme::SurfacePalette::for_config(&cfg);
        let from = notch_pal.bg.with_alpha(notch_pal.bg.a.max(0.94));
        let to = SettingsPalette::new(crate::theme::theme_is_light(&cfg))
            .bg_app
            .with_alpha(1.0);
        let scale = dpi::monitor_from_window(inner.hwnd).dpi as f32 / 96.0;
        let notch = drop::RectF {
            x: origin[0],
            y: origin[1],
            w: origin[2],
            h: origin[3],
        };
        let target = drop::RectF::from_rect(&wr);
        let engine = inner.engine.clone();
        inner.drop = drop::DropTransition::start(&engine, notch, target, from, to, scale);
        inner.drop.is_some()
    }

    fn step_drop(&mut self) {
        let (reveal, done) = {
            let mut inner = self.inner.borrow_mut();
            let engine = inner.engine.clone();
            let live_origin = inner
                .state
                .try_lock()
                .ok()
                .and_then(|s| s.settings_drop_origin);
            let Some(d) = inner.drop.as_mut() else {
                return;
            };
            if let Some(o) = live_origin {
                d.set_notch(drop::RectF {
                    x: o[0],
                    y: o[1],
                    w: o[2],
                    h: o[3],
                });
            }
            let reveal = d.take_reveal();
            let running = d.step(&engine);
            (reveal, !running)
        };
        if reveal {
            self.show();
        }
        if done {
            let mut inner = self.inner.borrow_mut();
            if !inner.visible {
                drop(inner);
                self.show();
                inner = self.inner.borrow_mut();
            }
            inner.drop = None;
        }
    }

    pub fn apply_capture_exclusion(&self, exclude: bool) {
        let hwnd = self.inner.borrow().hwnd;
        set_capture_exclusion(hwnd, exclude);
    }

    pub fn tick(&mut self) {
        let (want_open, state_dirty) = {
            let inner = self.inner.borrow();
            let res = match inner.state.lock() {
                Ok(mut s) => {
                    let open = s.request_open_settings;
                    if open {
                        s.request_open_settings = false;
                    }
                    let dirty = s.dirty_settings;
                    (open, dirty)
                }
                Err(_) => (false, false),
            };
            res
        };

        if want_open {
            let origin = self
                .inner
                .borrow()
                .state
                .lock()
                .ok()
                .and_then(|s| s.settings_drop_origin);
            if !origin.is_some_and(|o| self.start_drop(o)) {
                self.show();
            }
        }
        self.step_drop();

        // Detect a move to another display even when the effective DPI is identical
        // (e.g. 1080p@100% -> 2K@100%): recompute the UI scale for the new screen.
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            if inner.visible {
                let mon = dpi::monitor_from_window(inner.hwnd);
                let key = (mon.left, mon.top, mon.right, mon.dpi);
                if inner.last_monitor_key != Some(key) {
                    inner.last_monitor_key = Some(key);
                    inner.res_scale = compute_res_scale(&mon);
                    inner.local_dirty = true;
                }
            }
        }

        let should_render = {
            let inner = self.inner.borrow();
            inner.visible
                && (state_dirty
                    || inner.local_dirty
                    || (!inner.scroll_timer_active && inner.anim_active))
        };

        if should_render {
            let mut inner = self.inner.borrow_mut();
            inner.render();
            inner.local_dirty = false;
            if let Ok(mut s) = inner.state.lock() {
                s.dirty_settings = false;
            };
        }
    }
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        let hwnd = self.inner.borrow().hwnd;
        if !hwnd.0.is_null() {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

fn fetch_agent_statuses() -> [(
    &'static str,
    &'static str,
    &'static str,
    ai_agents::AgentHookStatus,
); 4] {
    [
        (
            "claude",
            "Claude Code",
            "~/.claude/settings.json",
            ai_agents::check_agent_hook_status("claude"),
        ),
        (
            "codex",
            "Codex",
            "~/.codex/hooks.json",
            ai_agents::check_agent_hook_status("codex"),
        ),
        (
            "antigravity",
            "Antigravity",
            "~/.gemini/config/hooks.json",
            ai_agents::check_agent_hook_status("antigravity"),
        ),
        (
            "hermes",
            "Hermes",
            "%LOCALAPPDATA%\\hermes\\config.yaml",
            ai_agents::check_agent_hook_status("hermes"),
        ),
    ]
}

pub(super) struct SettingsSnapshot {
    pub(super) cfg: AppConfig,
    pub(super) audio_vol: f32,
    pub(super) audio_muted: bool,
    pub(super) mic_muted: bool,
    pub(super) obs_connected: bool,
    pub(super) obs_streaming: bool,
    pub(super) obs_recording: bool,
    pub(super) send_to_phone_url: Option<String>,
    pub(super) cpu_pct: f32,
    pub(super) ram_used_gb: f32,
    pub(super) ram_total_gb: f32,
    pub(super) clipboard_count: usize,
    pub(super) files_count: usize,
    pub(super) notif_count: usize,
    pub(super) seen_notification_apps: Vec<String>,
    pub(super) agents_count: usize,
    pub(super) last_color: Option<String>,
    pub(super) media_title: String,
    pub(super) media_artist: String,
    pub(super) media_playing: bool,
}

impl SettingsInner {
    fn snapshot(&self) -> Option<SettingsSnapshot> {
        let s = self.state.lock().ok()?;
        Some(SettingsSnapshot {
            cfg: s.config.clone(),
            audio_vol: s.audio.master_volume,
            audio_muted: s.audio.master_muted,
            mic_muted: s.audio.mic_muted,
            obs_connected: s.obs_connected,
            obs_streaming: s.obs_streaming,
            obs_recording: s.obs_recording,
            send_to_phone_url: s.send_to_phone_url.clone(),
            cpu_pct: s.stats.cpu_percent,
            ram_used_gb: s.stats.ram_used_gb,
            ram_total_gb: s.stats.ram_total_gb,
            clipboard_count: s.clipboard.len(),
            files_count: s.shelf_files.len(),
            notif_count: s.notifications.len(),
            seen_notification_apps: s.seen_notification_apps.clone(),
            agents_count: s.agents.len(),
            last_color: s.color_picker_result.clone(),
            media_title: s.media.title.clone(),
            media_artist: s.media.artist.clone(),
            media_playing: s.media.is_playing,
        })
    }

    fn render(&mut self) {
        let Some(snap) = self.snapshot() else {
            return;
        };
        let w = self.width as f32;
        let h = self.height as f32;
        if w < 10.0 || h < 10.0 {
            return;
        }

        let font = resolve_font_family(snap.cfg.font_family);
        let is_light = crate::theme::theme_is_light(&snap.cfg);
        let pal = SettingsPalette::new(is_light);
        if self.last_light_theme != Some(pal.is_light) {
            self.last_light_theme = Some(pal.is_light);
            set_titlebar_dark(self.hwnd, !pal.is_light);
        }
        let s = self.res_scale;
        let sidebar_w = SIDEBAR_W * s;
        let preview_open = self.preview_open;
        let hover = self.hover_pos;
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(0.001, 0.033);
        self.last_frame = now;
        let mut animating = false;

        // Smooth scroll glide when jumping to a sidebar section or wheel-scrolling
        if let Some(target_raw) = self.scroll_target {
            let target = target_raw.clamp(0.0, self.max_scroll.max(target_raw));
            if snap.cfg.reduce_motion || (target - self.scroll_y).abs() < 0.6 {
                self.scroll_y = target;
                self.scroll_target = None;
            } else {
                let alpha = 1.0 - (-dt * 24.0).exp();
                self.scroll_y += (target - self.scroll_y) * alpha;
                animating = true;
            }
        }

        // Sync active sidebar tab to visible scroll position unless actively gliding to a clicked tab
        if self.scroll_target.is_none() && self.max_scroll > 0.0 {
            self.section =
                active_section_for_scroll(&self.section_offsets, self.scroll_y, self.max_scroll, h);
        }

        let section = self.section;
        let scroll_y = self.scroll_y;
        let agent_statuses = self.agent_statuses;

        let mut targets: Vec<ClickTarget> = Vec::with_capacity(256);
        let mut content_total_h = 0.0f32;
        let mut next_offsets = self.section_offsets;
        let mut next_scrollbar_thumb: Option<(RectF, f32, f32)> = None;
        let toggles = &mut self.toggles;

        let engine = self.engine.clone();
        if self.surface.is_none() {
            match HwndD2dSurface::new(&engine, self.hwnd, self.width.max(1), self.height.max(1)) {
                Ok(s) => self.surface = Some(s),
                Err(_) => return,
            }
        }
        let Some(ref mut surface) = self.surface else {
            return;
        };
        let _ = surface.draw(&engine, |c| {
            targets.clear();
            c.clear(pal.bg_app);

            // --- LEFT SIDEBAR ---
            draw_sidebar(c, h, s, font, &pal, section, hover, &mut targets);

            // --- RIGHT CONTENT VIEWPORT (continuous multi-section scroll) ---
            let content_x = sidebar_w;
            let content_w = (w - sidebar_w).max(200.0);
            c.push_clip(content_x, 0.0, content_w, h);

            // Dedicated backdrop so the scrolling settings column is clearly
            // separated from the window chrome and the sidebar.
            c.fill_rect(content_x, 0.0, content_w, h, pal.bg_backdrop);

            let pad = 16.0 * s;
            let inner_x = content_x + pad;
            // Stretch with the window so a fullscreen/maximized Settings window
            // does not leave half of the content area empty.
            let inner_w = (content_w - pad * 2.0 - 10.0 * s).max(240.0);
            let mut y = 26.0 * s - scroll_y;

            let total_secs = SettingsSection::ALL.len();
            for (idx, &sec) in SettingsSection::ALL.iter().enumerate() {
                // Record scroll offset slightly above section divider/header for crisp landing
                let sec_scroll = if idx == 0 {
                    0.0
                } else {
                    (y + scroll_y + 18.0 * s).max(0.0)
                };
                next_offsets[idx] = (sec, sec_scroll);

                draw_section_banner(
                    c,
                    inner_x,
                    &mut y,
                    inner_w,
                    h,
                    s,
                    font,
                    &pal,
                    sec,
                    idx,
                    total_secs,
                    sec == section,
                );

                if sec.has_preview() {
                    let banner_h = 176.0 * s;
                    if y + banner_h >= -20.0 && y <= h + 20.0 {
                        draw_live_preview_banner(
                            c,
                            RectF::new(inner_x, y, inner_w, banner_h),
                            s,
                            &snap,
                            font,
                            &pal,
                            sec == SettingsSection::Taskbar,
                            preview_open,
                            hover,
                            &mut targets,
                        );
                    }
                    y += banner_h + 20.0 * s;
                }

                // Pass 1: measure each settings group card (no drawing) so the
                // draw pass can paint a high-contrast card behind the rows.
                let mut groups: Vec<RectF> = Vec::with_capacity(8);
                {
                    let mut mb = UiBuilder {
                        c,
                        font,
                        pal: &pal,
                        s,
                        x: inner_x,
                        w: inner_w,
                        y: 0.0,
                        view_h: h,
                        hover,
                        targets: &mut targets,
                        toggles: &mut *toggles,
                        dt,
                        animating: &mut animating,
                        draw: false,
                        origin_y: 0.0,
                        groups_out: Some(&mut groups),
                        group_rects: &[],
                        group_idx: 0,
                        group_open: false,
                        group_x0: 0.0,
                        group_w0: 0.0,
                        group_y0: 0.0,
                    };
                    build_section(sec, &mut mb, &snap, &agent_statuses);
                    mb.close_group();
                }

                // Pass 2: draw the section inside its measured cards.
                let mut b = UiBuilder {
                    c,
                    font,
                    pal: &pal,
                    s,
                    x: inner_x,
                    w: inner_w,
                    y,
                    view_h: h,
                    hover,
                    targets: &mut targets,
                    toggles: &mut *toggles,
                    dt,
                    animating: &mut animating,
                    draw: true,
                    origin_y: y,
                    groups_out: None,
                    group_rects: &groups,
                    group_idx: 0,
                    group_open: false,
                    group_x0: 0.0,
                    group_w0: 0.0,
                    group_y0: 0.0,
                };
                build_section(sec, &mut b, &snap, &agent_statuses);
                b.close_group();
                y = b.y;
            }

            content_total_h = (y + scroll_y) + 32.0;

            // Interactive draggable scrollbar thumb
            if content_total_h > h + 4.0 {
                let track_y = 10.0;
                let track_h = (h - 20.0).max(40.0);
                let ratio = (h / content_total_h).clamp(0.08, 1.0);
                let thumb_h = (track_h * ratio).max(30.0);
                let max_s = (content_total_h - h).max(1.0);
                let usable = (track_h - thumb_h).max(1.0);
                let frac = (scroll_y / max_s).clamp(0.0, 1.0);
                let thumb_y = track_y + frac * usable;
                let hit_rect = RectF::new(w - 16.0, thumb_y, 16.0, thumb_h);
                let thumb_hovered = self.dragging_scrollbar.is_some()
                    || hover.is_some_and(|(hx, hy)| hit_rect.contains(hx, hy));
                let thumb_w = if thumb_hovered { 6.0 } else { 4.0 };
                let thumb_x = w - if thumb_hovered { 10.0 } else { 9.0 };
                c.fill_rounded_rect(
                    thumb_x,
                    thumb_y,
                    thumb_w,
                    thumb_h,
                    thumb_w * 0.5,
                    thumb_w * 0.5,
                    if thumb_hovered {
                        pal.border_control_hover
                    } else {
                        pal.scrollbar_thumb
                    },
                );
                next_scrollbar_thumb = Some((hit_rect, track_y, usable));
            }

            c.pop_clip();
        });

        self.anim_active = animating;
        self.section_offsets = next_offsets;
        self.scrollbar_thumb = next_scrollbar_thumb;
        self.max_scroll = (content_total_h - h).max(0.0);
        if self.scroll_y > self.max_scroll {
            self.scroll_y = self.max_scroll;
        }
        if self.scroll_target.is_none() && self.max_scroll > 0.0 {
            self.section =
                active_section_for_scroll(&self.section_offsets, self.scroll_y, self.max_scroll, h);
        }
        self.targets = targets;
        self.sync_anim_timer();
    }
}

fn build_section(
    sec: SettingsSection,
    b: &mut UiBuilder<'_, '_>,
    snap: &SettingsSnapshot,
    agent_statuses: &[(
        &'static str,
        &'static str,
        &'static str,
        ai_agents::AgentHookStatus,
    ); 4],
) {
    match sec {
        SettingsSection::General => build_general(b, snap),
        SettingsSection::Appearance => build_appearance(b, snap),
        SettingsSection::Island => build_island(b, snap),
        SettingsSection::Taskbar => build_taskbar(b, snap),
        SettingsSection::Panels => build_panels(b, snap),
        SettingsSection::HudsAudio => build_huds_audio(b, snap),
        SettingsSection::Gaming => build_gaming(b, snap),
        SettingsSection::Streaming => build_streaming(b, snap),
        SettingsSection::AiAgents => build_ai_agents(b, snap, agent_statuses),
        SettingsSection::Utilities => build_utilities(b, snap),
        SettingsSection::About => build_about(b),
    }
}

impl SettingsInner {
    fn sync_anim_timer(&mut self) {
        let want = self.visible && (self.anim_active || self.scroll_target.is_some());
        if want != self.scroll_timer_active {
            self.scroll_timer_active = want;
            unsafe {
                if want {
                    // 4ms active-only timer drives up to ~240Hz smooth scrolling and auto-stops at rest.
                    let _ = SetTimer(self.hwnd, SETTINGS_ANIM_TIMER_ID, 4, None);
                } else {
                    let _ = KillTimer(self.hwnd, SETTINGS_ANIM_TIMER_ID);
                }
            }
        }
    }

    fn hit_target_idx(&self, x: f32, y: f32) -> Option<usize> {
        let in_content_area = x >= SIDEBAR_W * self.res_scale;
        self.targets
            .iter()
            .rposition(|t| t.in_content == in_content_area && t.rect.contains(x, y))
    }

    fn hit_target(&self, x: f32, y: f32) -> Option<Action> {
        self.hit_target_idx(x, y)
            .map(|idx| self.targets[idx].action.clone())
    }

    fn handle_resize(&mut self, w: u32, h: u32) {
        let w = w.max(1);
        let h = h.max(1);
        self.width = w;
        self.height = h;
        self.res_scale = compute_res_scale(&dpi::monitor_from_window(self.hwnd));
        if let Some(ref mut surf) = self.surface {
            let _ = surf.resize(w, h);
        }
        if self.visible {
            self.render();
        }
    }

    fn handle_wheel(&mut self, delta: i16) {
        if self.max_scroll <= 0.0 {
            return;
        }
        let reduce = self
            .state
            .lock()
            .map(|s| s.config.reduce_motion)
            .unwrap_or(false);
        let step = -(delta as f32 / 120.0) * 110.0 * self.res_scale;
        let base = self.scroll_target.unwrap_or(self.scroll_y);
        let next = (base + step).clamp(0.0, self.max_scroll);
        if reduce {
            self.scroll_target = None;
            if (next - self.scroll_y).abs() > 0.1 {
                self.scroll_y = next;
                self.render();
            }
        } else {
            if self.scroll_target.is_none() {
                self.last_frame = Instant::now();
            }
            self.scroll_target = Some(next);
            self.render();
        }
    }

    fn handle_mouse_move(&mut self, x: f32, y: f32) {
        if !self.mouse_inside {
            self.mouse_inside = true;
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
        }

        self.hover_pos = Some((x, y));

        if let Some(grab_off) = self.dragging_scrollbar {
            if let Some((_, track_y, usable)) = self.scrollbar_thumb {
                let frac = ((y - grab_off - track_y) / usable.max(1.0)).clamp(0.0, 1.0);
                self.scroll_y = frac * self.max_scroll;
                self.render();
            }
            return;
        }

        if let Some(slider) = self.dragging_slider {
            self.apply_slider_pos(slider, x, false);
            self.render();
            return;
        }

        let hover_idx = self.hit_target_idx(x, y);
        let hover_sb = self
            .scrollbar_thumb
            .is_some_and(|(r, _, _)| r.contains(x, y));
        if hover_idx != self.last_hover_target_idx || hover_sb != self.last_hover_scrollbar {
            self.last_hover_target_idx = hover_idx;
            self.last_hover_scrollbar = hover_sb;
            self.render();
        }
    }

    fn handle_lbutton_down(&mut self, x: f32, y: f32) {
        if let Some((thumb, track_y, usable)) = self.scrollbar_thumb {
            if thumb.contains(x, y) {
                self.scroll_target = None;
                self.dragging_scrollbar = Some(y - thumb.y);
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.render();
                return;
            } else if self.max_scroll > 0.0 && x >= self.width as f32 - 16.0 {
                self.scroll_target = None;
                let frac = ((y - thumb.h * 0.5 - track_y) / usable.max(1.0)).clamp(0.0, 1.0);
                self.scroll_y = frac * self.max_scroll;
                self.render();
                return;
            }
        }

        let Some(action) = self.hit_target(x, y) else {
            return;
        };

        if let Action::SliderTrack {
            id,
            track_x,
            track_w,
        } = action
        {
            let active = ActiveSlider {
                id,
                track_x,
                track_w,
            };
            self.dragging_slider = Some(active);
            unsafe {
                SetCapture(self.hwnd);
            }
            self.apply_slider_pos(active, x, false);
            self.render();
            return;
        }

        self.execute_action(action);
        self.render();
    }

    fn handle_lbutton_up(&mut self, x: f32) {
        if self.dragging_scrollbar.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
            self.render();
            return;
        }
        if let Some(slider) = self.dragging_slider.take() {
            unsafe {
                let _ = ReleaseCapture();
            }
            self.apply_slider_pos(slider, x, true);
            self.render();
        }
    }

    fn handle_mouse_leave(&mut self) {
        self.mouse_inside = false;
        self.hover_pos = None;
        if self.dragging_slider.is_none() && self.dragging_scrollbar.is_none() {
            self.render();
        }
    }

    fn handle_set_cursor(&self) -> bool {
        let over_interactive = self
            .hover_pos
            .and_then(|(x, y)| {
                self.hit_target(x, y).or_else(|| {
                    self.scrollbar_thumb
                        .filter(|(r, _, _)| r.contains(x, y))
                        .map(|_| Action::OpenConfigFolder)
                })
            })
            .is_some();
        let id = if over_interactive
            || self.dragging_slider.is_some()
            || self.dragging_scrollbar.is_some()
        {
            IDC_HAND
        } else {
            IDC_ARROW
        };
        unsafe {
            if let Ok(cur) = LoadCursorW(None, id) {
                SetCursor(cur);
                return true;
            }
        }
        false
    }

    fn apply_slider_pos(&mut self, slider: ActiveSlider, mouse_x: f32, persist: bool) {
        let ratio = ((mouse_x - slider.track_x) / slider.track_w.max(1.0)).clamp(0.0, 1.0);
        if let Ok(mut s) = self.state.lock() {
            match slider.id {
                SliderId::DistanceFromTop => {
                    s.config.distance_from_top = (ratio * 40.0).round() as i32;
                }
                SliderId::SizePercent => {
                    s.config.size_percent = (75.0 + ratio * 65.0).round() as u32;
                }
                SliderId::OpenSizePercent => {
                    s.config.open_size_percent =
                        (100 + ((ratio * 10.0).round() as u32) * 10).clamp(100, 200);
                }
                SliderId::CornerPercent => {
                    s.config.corner_percent = (ratio * 100.0).round() as u32;
                }
                SliderId::OpenDelayMs => {
                    s.config.open_delay_ms =
                        (50 + ((ratio * 250.0 / 10.0).round() * 10.0) as u32).clamp(50, 300);
                }
                SliderId::HoverCloseDelayMs => {
                    s.config.hover_close_delay_ms =
                        (80 + ((ratio * 520.0 / 10.0).round() * 10.0) as u32).clamp(80, 600);
                }
                SliderId::TabScrollDelayMs => {
                    s.config.tab_scroll_delay_ms =
                        (50 + ((ratio * 130.0 / 10.0).round() * 10.0) as u32).clamp(50, 180);
                }
                SliderId::TaskbarHorizHeight => {
                    s.config.taskbar_horizontal_height =
                        (35.0 + ratio * 25.0).round().clamp(35.0, 60.0) as u32;
                }
                SliderId::TaskbarVertWidth => {
                    s.config.taskbar_vertical_width =
                        (36.0 + ratio * 64.0).round().clamp(36.0, 100.0) as u32;
                }
                SliderId::NotificationTimeSec => {
                    s.config.notification_time_sec = (2.0 + ratio * 13.0).round() as u32;
                }
                SliderId::MasterVolume => {
                    s.audio.master_volume = ratio;
                    s.audio.push_command(AudioCommand::SetMasterVolume(ratio));
                }
            }
            s.config.clamp();
            if persist && slider.id != SliderId::MasterVolume {
                let _ = s.config.save();
            }
            s.mark_all_dirty();
        }
    }

    fn execute_action(&mut self, action: Action) {
        match action {
            Action::SelectSection(sec) => {
                self.section = sec;
                if let Some(&(_, target_y)) = self.section_offsets.iter().find(|&&(s, _)| s == sec)
                {
                    self.scroll_target = Some(target_y.clamp(0.0, self.max_scroll));
                } else {
                    self.scroll_target = Some(0.0);
                }
                if sec == SettingsSection::AiAgents {
                    self.agent_statuses = fetch_agent_statuses();
                }
            }
            Action::SetPreviewOpen(open) => {
                self.preview_open = open;
            }
            Action::ToggleBool(field) => {
                let mut keep_awake_changed: Option<bool> = None;
                let mut run_at_startup_changed: Option<bool> = None;
                let restore_win_tb = false;
                if let Ok(mut s) = self.state.lock() {
                    match field {
                        BoolField::IslandEnabled => {
                            s.config.island_enabled = !s.config.island_enabled
                        }
                        BoolField::TaskbarEnabled => {
                            s.config.taskbar_enabled = !s.config.taskbar_enabled
                        }
                        BoolField::RunAtStartup => {
                            s.config.run_at_startup = !s.config.run_at_startup;
                            run_at_startup_changed = Some(s.config.run_at_startup);
                        }
                        BoolField::LyricsEnabled => {
                            s.config.lyrics_enabled = !s.config.lyrics_enabled;
                        }
                        BoolField::ShowSongTitleClosed => {
                            s.config.show_song_title_closed = !s.config.show_song_title_closed;
                        }
                        BoolField::KeepAwake => {
                            s.config.keep_awake_enabled = !s.config.keep_awake_enabled;
                            s.keep_awake_active = s.config.keep_awake_enabled;
                            keep_awake_changed = Some(s.config.keep_awake_enabled);
                        }
                        BoolField::HigherContrast => {
                            s.config.higher_contrast_text = !s.config.higher_contrast_text;
                        }
                        BoolField::ReduceMotion => s.config.reduce_motion = !s.config.reduce_motion,
                        BoolField::KeepNoticesLonger => {
                            s.config.keep_notices_longer = !s.config.keep_notices_longer;
                        }
                        BoolField::HiddenUntilHover => {
                            s.config.hidden_until_hover = !s.config.hidden_until_hover;
                        }
                        BoolField::OrbitButtons => {
                            s.config.orbit_buttons = !s.config.orbit_buttons;
                        }
                        BoolField::ReverseScroll => {
                            s.config.reverse_scroll = !s.config.reverse_scroll
                        }
                        BoolField::HideInFullscreen => {
                            s.config.hide_in_fullscreen = !s.config.hide_in_fullscreen;
                        }
                        BoolField::HideInFullscreenAttached => {
                            s.config.hide_in_fullscreen_attached =
                                !s.config.hide_in_fullscreen_attached;
                        }
                        BoolField::DisableIslandWhileGaming => {
                            s.config.disable_island_while_gaming =
                                !s.config.disable_island_while_gaming;
                        }
                        BoolField::TaskbarReplaceWindows => {
                            if s.config.taskbar_enabled && s.config.taskbar_replace_windows {
                                // Locked ON while in Custom Only mode
                                s.push_notice(
                                    "Locked in Custom Only",
                                    "Switch Taskbar mode to Both or Windows Only to disable",
                                    None,
                                    NoticeKind::Info,
                                );
                            } else {
                                s.config.taskbar_enabled = true;
                                s.config.taskbar_replace_windows = true;
                            }
                        }
                        BoolField::TaskbarReserveSpace => {
                            s.config.taskbar_reserve_space = !s.config.taskbar_reserve_space;
                        }
                        BoolField::TaskbarHideOverMax => {
                            s.config.taskbar_hide_over_maximized =
                                !s.config.taskbar_hide_over_maximized;
                        }
                        BoolField::TaskbarShowMetrics => {
                            s.config.taskbar_show_metrics = !s.config.taskbar_show_metrics;
                        }
                        BoolField::TaskbarShowMedia => {
                            s.config.taskbar_show_media = !s.config.taskbar_show_media;
                        }
                        BoolField::TaskbarShowDesktopBtn => {
                            s.config.taskbar_show_desktop_btn = !s.config.taskbar_show_desktop_btn;
                        }
                        BoolField::TaskbarGroupWindows => {
                            s.config.taskbar_group_windows = !s.config.taskbar_group_windows;
                        }
                        BoolField::MirrorNotifications => {
                            s.config.mirror_notifications = !s.config.mirror_notifications;
                        }
                        BoolField::NotificationsClockTimes => {
                            s.config.notifications_clock_times =
                                !s.config.notifications_clock_times;
                        }
                        BoolField::FilesTabEnabled => {
                            s.config.files_tab_enabled = !s.config.files_tab_enabled;
                        }
                        BoolField::SendToPhoneEnabled => {
                            s.config.send_to_phone_enabled = !s.config.send_to_phone_enabled;
                        }
                        BoolField::ClipboardHistoryEnabled => {
                            s.config.clipboard_history_enabled =
                                !s.config.clipboard_history_enabled;
                        }
                        BoolField::DownloadsWatchEnabled => {
                            s.config.downloads_watch_enabled = !s.config.downloads_watch_enabled;
                        }
                        BoolField::VolumeHud => s.config.volume_hud = !s.config.volume_hud,
                        BoolField::BrightnessHud => {
                            s.config.brightness_hud = !s.config.brightness_hud;
                        }
                        BoolField::GamerOverlayEnabled => {
                            s.config.gamer_overlay_enabled = !s.config.gamer_overlay_enabled;
                        }
                        BoolField::GamerShowEverywhere => {
                            s.config.gamer_show_everywhere = !s.config.gamer_show_everywhere;
                        }
                        BoolField::GamerShowFps => {
                            s.config.gamer_show_fps = !s.config.gamer_show_fps
                        }
                        BoolField::GamerShowCpu => {
                            s.config.gamer_show_cpu = !s.config.gamer_show_cpu
                        }
                        BoolField::GamerShowGpu => {
                            s.config.gamer_show_gpu = !s.config.gamer_show_gpu
                        }
                        BoolField::GamerShowRam => {
                            s.config.gamer_show_ram = !s.config.gamer_show_ram
                        }
                        BoolField::GamerShowNet => {
                            s.config.gamer_show_net = !s.config.gamer_show_net
                        }
                        BoolField::HideFromCapture => {
                            s.config.hide_from_capture = !s.config.hide_from_capture;
                        }
                        BoolField::ObsEnabled => {
                            s.config.obs_enabled = !s.config.obs_enabled;
                            if !s.config.obs_enabled {
                                s.obs_connected = false;
                            }
                        }
                        BoolField::AiAgentsEnabled => {
                            s.config.ai_agents_enabled = !s.config.ai_agents_enabled;
                        }
                        BoolField::AiNotifyOnFinish => {
                            s.config.ai_notify_on_finish = !s.config.ai_notify_on_finish;
                        }
                    }
                    let _ = s.config.save();
                    s.mark_all_dirty();
                }
                if let Some(enabled) = keep_awake_changed {
                    quick_tools::apply_keep_awake(enabled);
                }
                if let Some(enabled) = run_at_startup_changed {
                    if let Err(err) = quick_tools::set_run_at_startup(enabled) {
                        if let Ok(mut s) = self.state.lock() {
                            s.push_notice("Startup Registry", err, None, NoticeKind::Warning);
                            s.mark_all_dirty();
                        }
                    }
                }
                if restore_win_tb {
                    force_restore_windows_taskbar();
                }
            }
            Action::SetShape(v) => self.mutate_cfg(|c| c.shape = v),
            Action::SetIslandAlignment(v) => self.mutate_cfg(|c| c.island_alignment = v),
            Action::SetRestingMode(v) => self.mutate_cfg(|c| c.resting_mode = v),
            Action::SetPet(v) => self.mutate_cfg(|c| c.pet = v),
            Action::SetMotion(v) => self.mutate_cfg(|c| c.motion_mode = v),
            Action::SetVisualizer(v) => self.mutate_cfg(|c| c.visualizer_style = v),
            Action::SetMusicBackground(v) => self.mutate_cfg(|c| c.music_background = v),
            Action::SetMusicProgressStyle(v) => self.mutate_cfg(|c| c.music_progress_style = v),
            Action::SetClipboardViewMode(v) => self.mutate_cfg(|c| c.clipboard_view_mode = v),
            Action::SetFont(v) => self.mutate_cfg(|c| c.font_family = v),
            Action::SetSurface(v) => self.mutate_cfg(|c| c.surface = v),
            Action::SetAnimSpeed(v) => self.mutate_cfg(|c| c.animation_speed = v),
            Action::SetBarTheme(t) => self.mutate_cfg(|c| c.bar_theme = t),
            Action::SetMonitorMode(m) => self.mutate_cfg(|c| c.monitor_mode = m),
            Action::SetTaskbarPosition(v) => self.mutate_cfg(|c| c.taskbar_position = v),
            Action::SetTaskbarStyle(v) => self.mutate_cfg(|c| c.taskbar_style = v),
            Action::SetTaskbarLayout(v) => self.mutate_cfg(|c| c.taskbar_layout = v),
            Action::SetTaskbarAppsMode(v) => self.mutate_cfg(|c| c.taskbar_apps_mode = v),
            Action::SetTaskbarDetachedVertical(v) => {
                self.mutate_cfg(|c| c.taskbar_detached_vertical = v);
            }
            Action::SetTaskbarMode(tb_enabled, replace_win) => {
                self.mutate_cfg(|c| {
                    c.taskbar_enabled = tb_enabled;
                    c.taskbar_replace_windows = replace_win;
                });
                if !replace_win {
                    force_restore_windows_taskbar();
                }
            }
            Action::RestoreWindowsTaskbar => {
                force_restore_windows_taskbar();
                if let Ok(mut s) = self.state.lock() {
                    s.config.taskbar_replace_windows = false;
                    let _ = s.config.save();
                    s.push_notice(
                        "Windows Taskbar",
                        "Native taskbar restored",
                        None,
                        NoticeKind::Success,
                    );
                    s.mark_all_dirty();
                }
            }
            Action::OpenConfigFolder => {
                let dir = AppConfig::config_dir();
                let _ = std::fs::create_dir_all(&dir);
                launch_exe(&dir.to_string_lossy());
            }
            Action::ResetDefaults => {
                force_restore_windows_taskbar();
                quick_tools::apply_keep_awake(false);
                if let Ok(mut s) = self.state.lock() {
                    s.config = AppConfig::default();
                    s.keep_awake_active = false;
                    let _ = s.config.save();
                    s.push_notice(
                        "Settings Reset",
                        "Restored NotchMonard defaults",
                        None,
                        NoticeKind::Info,
                    );
                    s.mark_all_dirty();
                }
            }
            Action::ToggleMasterMute => {
                if let Ok(mut s) = self.state.lock() {
                    s.audio.push_command(AudioCommand::ToggleMasterMute);
                    s.mark_all_dirty();
                }
            }
            Action::ToggleMicMute => {
                if let Ok(mut s) = self.state.lock() {
                    s.audio.push_command(AudioCommand::ToggleMicMute);
                    s.mark_all_dirty();
                }
            }
            Action::ProbeObs => {
                let port = self.state.lock().map(|s| s.config.obs_port).unwrap_or(4455);
                let ok = quick_tools::probe_obs_websocket(port);
                if let Ok(mut s) = self.state.lock() {
                    s.obs_connected = ok;
                    s.push_notice(
                        "OBS Studio",
                        if ok {
                            format!("WebSocket reachable on port {port}")
                        } else {
                            format!("Not found on 127.0.0.1:{port}")
                        },
                        None,
                        NoticeKind::Obs,
                    );
                    s.mark_all_dirty();
                }
            }
            Action::AdjustObsPort(delta) => {
                self.mutate_cfg(|c| {
                    let next = (c.obs_port as i32 + delta).clamp(1024, 65535) as u16;
                    c.obs_port = next;
                });
            }
            Action::ToggleAgentHook(agent_id) => {
                let port = self
                    .state
                    .lock()
                    .map(|s| s.config.ai_hook_port)
                    .unwrap_or(47824);
                let res = ai_agents::toggle_agent_hook(agent_id, port);
                self.agent_statuses = fetch_agent_statuses();
                if let Ok(mut s) = self.state.lock() {
                    match res {
                        Ok(connected) => {
                            let msg = if connected {
                                format!("{agent_id} hook connected")
                            } else {
                                format!("{agent_id} hook disconnected")
                            };
                            s.push_notice("AI Agents", msg, None, NoticeKind::Agent);
                        }
                        Err(err) => {
                            s.push_notice("AI Agents", err, None, NoticeKind::Warning);
                        }
                    }
                    s.mark_all_dirty();
                }
            }
            Action::ClearAgentSessions => {
                ai_agents::clear_sessions(&self.state);
            }
            Action::ToolKeepAwake => {
                self.execute_action(Action::ToggleBool(BoolField::KeepAwake));
            }
            Action::ToolSnip => {
                quick_tools::trigger_screenshot_snip();
            }
            Action::ToolColorPicker => {
                if let Ok(mut s) = self.state.lock() {
                    s.request_color_picker = true;
                }
            }
            Action::ToolDarkMode => match quick_tools::toggle_windows_dark_mode() {
                Ok(is_dark) => {
                    if let Ok(mut s) = self.state.lock() {
                        s.push_notice(
                            "Windows Theme",
                            if is_dark {
                                "Switched to Dark Mode"
                            } else {
                                "Switched to Light Mode"
                            },
                            None,
                            NoticeKind::Info,
                        );
                    }
                }
                Err(err) => {
                    if let Ok(mut s) = self.state.lock() {
                        s.push_notice("Theme Toggle Failed", err, None, NoticeKind::Warning);
                    }
                }
            },
            Action::ToolEmptyRecycleBin => {
                quick_tools::empty_recycle_bin();
                if let Ok(mut s) = self.state.lock() {
                    s.push_notice(
                        "Recycle Bin",
                        "Emptied successfully",
                        None,
                        NoticeKind::Success,
                    );
                }
            }
            Action::ToggleNotificationAppExclusion(app) => {
                self.mutate_cfg(|c| c.toggle_notification_app_exclusion(&app));
            }
            Action::SliderTrack { .. } => {}
        }
    }

    fn mutate_cfg<F: FnOnce(&mut AppConfig)>(&mut self, f: F) {
        if let Ok(mut s) = self.state.lock() {
            f(&mut s.config);
            s.config.clamp();
            let _ = s.config.save();
            s.mark_all_dirty();
        }
    }
}

fn set_titlebar_dark(hwnd: HWND, dark: bool) {
    if hwnd.0.is_null() {
        return;
    }
    let enabled = BOOL(if dark { 1 } else { 0 });
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &enabled as *const BOOL as *const c_void,
            size_of::<BOOL>() as u32,
        );
    }
}

fn force_restore_windows_taskbar() {
    unsafe {
        if let Ok(primary) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
            if !primary.0.is_null() {
                let _ = ShowWindow(primary, SW_SHOWNA);
            }
        }
        let mut prev = HWND::default();
        loop {
            match FindWindowExW(
                HWND::default(),
                prev,
                w!("Shell_SecondaryTrayWnd"),
                PCWSTR::null(),
            ) {
                Ok(sec) if !sec.0.is_null() => {
                    let _ = ShowWindow(sec, SW_SHOWNA);
                    prev = sec;
                }
                _ => break,
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Win32 Class & Window Procedure
// ---------------------------------------------------------------------------

fn register_settings_class() -> windows::core::Result<()> {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    if REGISTERED.get().is_some() {
        return Ok(());
    }
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(settings_wndproc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("NotchMonardSettingsClass"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    }
    let _ = REGISTERED.set(true);
    Ok(())
}

#[inline]
fn lparam_x(lp: LPARAM) -> f32 {
    (lp.0 & 0xFFFF) as i16 as i32 as f32
}

#[inline]
fn lparam_y(lp: LPARAM) -> f32 {
    ((lp.0 >> 16) & 0xFFFF) as i16 as i32 as f32
}

#[inline]
fn wheel_delta(wp: WPARAM) -> i16 {
    ((wp.0 >> 16) & 0xFFFF) as i16
}

unsafe extern "system" fn settings_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_GETMINMAXINFO {
        let mmi = lparam.0 as *mut MINMAXINFO;
        if !mmi.is_null() {
            let scale = compute_res_scale(&dpi::monitor_from_window(hwnd));
            (*mmi).ptMinTrackSize.x = (MIN_W as f32 * scale) as i32;
            (*mmi).ptMinTrackSize.y = (MIN_H as f32 * scale) as i32;
        }
        return LRESULT(0);
    }
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<SettingsInner>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let cell = &*ptr;

    match msg {
        WM_CLOSE => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.visible = false;
                inner.scroll_target = None;
                inner.sync_anim_timer();
                inner.surface = None;
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == SETTINGS_ANIM_TIMER_ID => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                if inner.visible && (inner.anim_active || inner.scroll_target.is_some()) {
                    inner.render();
                } else {
                    inner.sync_anim_timer();
                }
            }
            LRESULT(0)
        }
        WM_SIZE => {
            let w = (lparam.0 & 0xFFFF) as u32;
            let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
            if w > 0 && h > 0 {
                if let Ok(mut inner) = cell.try_borrow_mut() {
                    inner.handle_resize(w, h);
                }
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            // Per-monitor v2: apply the suggested physical frame, then re-scale the
            // whole Settings UI (fonts, paddings, controls) for the new display DPI.
            let rect_ptr = lparam.0 as *const RECT;
            if !rect_ptr.is_null() {
                let rc = *rect_ptr;
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND::default(),
                        rc.left,
                        rc.top,
                        (rc.right - rc.left).max(MIN_W),
                        (rc.bottom - rc.top).max(MIN_H),
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                if let Ok(mut inner) = cell.try_borrow_mut() {
                    let mut cr = RECT::default();
                    unsafe {
                        let _ = GetClientRect(hwnd, &mut cr);
                    }
                    inner.res_scale = compute_res_scale(&dpi::monitor_from_window(hwnd));
                    inner.handle_resize(
                        (cr.right - cr.left).max(1) as u32,
                        (cr.bottom - cr.top).max(1) as u32,
                    );
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let _ = ValidateRect(hwnd, None);
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.render();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_wheel(wheel_delta(wparam));
            }
            LRESULT(0)
        }
        0x020E /* WM_MOUSEHWHEEL */ => {
            // Horizontal touchpad scroll: shift vertical scroll subtly when no horizontal pane exists
            let dx = wheel_delta(wparam);
            if dx != 0 {
                if let Ok(mut inner) = cell.try_borrow_mut() {
                    inner.handle_wheel(-dx);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_mouse_move(lparam_x(lparam), lparam_y(lparam));
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_mouse_leave();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_lbutton_down(lparam_x(lparam), lparam_y(lparam));
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_lbutton_up(lparam_x(lparam));
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.dragging_slider = None;
                inner.dragging_scrollbar = None;
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if let Ok(inner) = cell.try_borrow() {
                if inner.handle_set_cursor() {
                    return LRESULT(1);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_position_syncs_active_sidebar_section() {
        let mut offsets = std::array::from_fn(|i| (SettingsSection::ALL[i], 0.0));
        for (i, slot) in offsets.iter_mut().enumerate() {
            slot.1 = (i as f32) * 500.0;
        }
        let max_scroll = 4600.0;
        let view_h = 680.0;

        assert_eq!(
            active_section_for_scroll(&offsets, 0.0, max_scroll, view_h),
            SettingsSection::General
        );
        assert_eq!(
            active_section_for_scroll(&offsets, 900.0, max_scroll, view_h),
            SettingsSection::Island
        );
        assert_eq!(
            active_section_for_scroll(&offsets, 1450.0, max_scroll, view_h),
            SettingsSection::Taskbar
        );
        assert_eq!(
            active_section_for_scroll(&offsets, max_scroll, max_scroll, view_h),
            SettingsSection::About
        );
    }
}
