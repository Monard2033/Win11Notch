use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IslandShape {
    Island,
    Notch,
}

impl IslandShape {
    pub const ALL: &'static [IslandShape] = &[IslandShape::Island, IslandShape::Notch];

    pub fn label(self) -> &'static str {
        match self {
            IslandShape::Island => "Island",
            IslandShape::Notch => "Notch",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IslandAlignment {
    Left,
    Center,
    Right,
}

impl IslandAlignment {
    pub const ALL: &'static [IslandAlignment] = &[
        IslandAlignment::Left,
        IslandAlignment::Center,
        IslandAlignment::Right,
    ];

    pub fn label(self) -> &'static str {
        match self {
            IslandAlignment::Left => "Left",
            IslandAlignment::Center => "Center",
            IslandAlignment::Right => "Right",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RestingMode {
    Nothing,
    Pet,
    Clock,
    Metrics,
    MusicMini,
}

impl RestingMode {
    pub const ALL: &'static [RestingMode] = &[
        RestingMode::Nothing,
        RestingMode::Pet,
        RestingMode::Clock,
        RestingMode::Metrics,
        RestingMode::MusicMini,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RestingMode::Nothing => "Nothing",
            RestingMode::Pet => "Pet",
            RestingMode::Clock => "Clock",
            RestingMode::Metrics => "Metrics",
            RestingMode::MusicMini => "Music Mini",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PetKind {
    Cat,
    Dog,
    Bunny,
}

impl PetKind {
    pub const ALL: &'static [PetKind] = &[PetKind::Cat, PetKind::Dog, PetKind::Bunny];

    pub fn label(self) -> &'static str {
        match self {
            PetKind::Cat => "Cat",
            PetKind::Dog => "Dog",
            PetKind::Bunny => "Bunny",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MotionMode {
    Fluid,
    Balanced,
    BatterySaver,
}

impl MotionMode {
    pub const ALL: &'static [MotionMode] = &[
        MotionMode::Fluid,
        MotionMode::Balanced,
        MotionMode::BatterySaver,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MotionMode::Fluid => "Fluid",
            MotionMode::Balanced => "Balanced",
            MotionMode::BatterySaver => "Battery Saver",
        }
    }

    /// Target animation tick interval in milliseconds when active.
    pub fn frame_interval_ms(self) -> u32 {
        match self {
            MotionMode::Fluid => 4,         // up to 240 fps
            MotionMode::Balanced => 8,      // up to 120 fps
            MotionMode::BatterySaver => 33, // 30 fps
        }
    }

    /// Target FPS for active animations given the current monitor refresh rate (Hz).
    /// - BatterySaver: 30 fps
    /// - Balanced: 60 fps (<120Hz) or 120 fps (>=120Hz)
    /// - Fluid: 60 fps (<100Hz), 120 fps (100..179Hz), or 240 fps (>=180Hz)
    pub fn target_fps(self, monitor_hz: u32) -> u32 {
        match self {
            MotionMode::BatterySaver => 30,
            MotionMode::Balanced => {
                if monitor_hz >= 120 {
                    120
                } else {
                    60
                }
            }
            MotionMode::Fluid => {
                if monitor_hz >= 180 {
                    240
                } else if monitor_hz >= 100 {
                    120
                } else {
                    60
                }
            }
        }
    }

    /// High-resolution wait interval in microseconds while animating.
    pub fn active_interval_us(self, monitor_hz: u32) -> u32 {
        let fps = self.target_fps(monitor_hz).max(30);
        (1_000_000 / fps).max(3_500)
    }

    /// Low-overhead polling interval in microseconds when settled/idle (hover detection).
    pub fn idle_interval_us(self) -> u32 {
        match self {
            MotionMode::BatterySaver => 33_333, // 30 Hz
            MotionMode::Balanced => 16_667,     // 60 Hz
            MotionMode::Fluid => 12_500,        // 80 Hz hover responsiveness at idle
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VisualizerStyle {
    Pixels,
    Bars,
}

impl VisualizerStyle {
    pub const ALL: &'static [VisualizerStyle] = &[VisualizerStyle::Pixels, VisualizerStyle::Bars];

    pub fn label(self) -> &'static str {
        match self {
            VisualizerStyle::Pixels => "Pixels",
            VisualizerStyle::Bars => "Bars",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MusicBackgroundStyle {
    AlbumColours,
    Plain,
}

impl MusicBackgroundStyle {
    pub const ALL: &'static [MusicBackgroundStyle] = &[
        MusicBackgroundStyle::AlbumColours,
        MusicBackgroundStyle::Plain,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MusicBackgroundStyle::AlbumColours => "Album colours",
            MusicBackgroundStyle::Plain => "Plain",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MusicProgressStyle {
    YouTube,
    Wave,
    Pixels,
    Comet,
    SongShape,
    Simple,
    Hearts,
}

impl MusicProgressStyle {
    pub const ALL: &'static [MusicProgressStyle] = &[
        MusicProgressStyle::YouTube,
        MusicProgressStyle::Wave,
        MusicProgressStyle::Pixels,
        MusicProgressStyle::Comet,
        MusicProgressStyle::SongShape,
        MusicProgressStyle::Simple,
        MusicProgressStyle::Hearts,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MusicProgressStyle::YouTube => "YouTube",
            MusicProgressStyle::Wave => "Wave",
            MusicProgressStyle::Pixels => "Pixels",
            MusicProgressStyle::Comet => "Comet",
            MusicProgressStyle::SongShape => "Song shape",
            MusicProgressStyle::Simple => "Simple",
            MusicProgressStyle::Hearts => "Hearts",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ClipboardViewMode {
    #[default]
    Cards,
    Compact,
}

impl ClipboardViewMode {
    pub const ALL: &'static [ClipboardViewMode] =
        &[ClipboardViewMode::Cards, ClipboardViewMode::Compact];

    pub fn label(self) -> &'static str {
        match self {
            ClipboardViewMode::Cards => "Cards",
            ClipboardViewMode::Compact => "Compact list",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            ClipboardViewMode::Cards => ClipboardViewMode::Compact,
            ClipboardViewMode::Compact => ClipboardViewMode::Cards,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FontChoice {
    SegoeUI,
    Geist,
    Inter,
    Roboto,
    NotoSans,
    Manrope,
    Nunito,
}

impl FontChoice {
    pub const ALL: &'static [FontChoice] = &[
        FontChoice::SegoeUI,
        FontChoice::Geist,
        FontChoice::Inter,
        FontChoice::Roboto,
        FontChoice::NotoSans,
        FontChoice::Manrope,
        FontChoice::Nunito,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FontChoice::SegoeUI => "Segoe UI",
            FontChoice::Geist => "Geist",
            FontChoice::Inter => "Inter",
            FontChoice::Roboto => "Roboto",
            FontChoice::NotoSans => "Noto Sans",
            FontChoice::Manrope => "Manrope",
            FontChoice::Nunito => "Nunito",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SurfaceStyle {
    Glass,
    Graphite,
    Acrylic,
    PureBlack,
    Rose,
    Lavender,
    Peach,
    Sakura,
    Candy,
    PureWhite,
    Frost,
}

impl SurfaceStyle {
    pub const ALL: &'static [SurfaceStyle] = &[
        SurfaceStyle::Glass,
        SurfaceStyle::Graphite,
        SurfaceStyle::Acrylic,
        SurfaceStyle::PureBlack,
        SurfaceStyle::Rose,
        SurfaceStyle::Lavender,
        SurfaceStyle::Peach,
        SurfaceStyle::Sakura,
        SurfaceStyle::Candy,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SurfaceStyle::Glass => "Glass",
            SurfaceStyle::Graphite => "Graphite",
            SurfaceStyle::Acrylic => "Acrylic",
            SurfaceStyle::PureBlack => "Pure Black",
            SurfaceStyle::Rose => "Rose",
            SurfaceStyle::Lavender => "Lavender",
            SurfaceStyle::Peach => "Peach",
            SurfaceStyle::Sakura => "Sakura",
            SurfaceStyle::Candy => "Candy",
            SurfaceStyle::PureWhite => "Pure White",
            SurfaceStyle::Frost => "Frost",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnimationSpeed {
    Relaxed,
    Normal,
    Quick,
}

impl AnimationSpeed {
    pub const ALL: &'static [AnimationSpeed] = &[
        AnimationSpeed::Relaxed,
        AnimationSpeed::Normal,
        AnimationSpeed::Quick,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AnimationSpeed::Relaxed => "Relaxed",
            AnimationSpeed::Normal => "Normal",
            AnimationSpeed::Quick => "Quick",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskbarPosition {
    Top,
    Bottom,
    Left,
    Right,
    Detached,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskbarLayout {
    Full,
    Split,
}

impl TaskbarLayout {
    pub const ALL: &'static [TaskbarLayout] = &[TaskbarLayout::Full, TaskbarLayout::Split];

    pub fn label(self) -> &'static str {
        match self {
            TaskbarLayout::Full => "Full",
            TaskbarLayout::Split => "Split",
        }
    }
}

impl TaskbarPosition {
    pub const ALL: &'static [TaskbarPosition] = &[
        TaskbarPosition::Top,
        TaskbarPosition::Bottom,
        TaskbarPosition::Left,
        TaskbarPosition::Right,
        TaskbarPosition::Detached,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TaskbarPosition::Top => "Top",
            TaskbarPosition::Bottom => "Bottom",
            TaskbarPosition::Left => "Left",
            TaskbarPosition::Right => "Right",
            TaskbarPosition::Detached => "Detached",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedApp {
    pub name: String,
    pub exe_path: String,
}

fn default_pinned_apps() -> Vec<PinnedApp> {
    vec![
        PinnedApp {
            name: "Explorer".to_string(),
            exe_path: r"C:\Windows\explorer.exe".to_string(),
        },
        PinnedApp {
            name: "Terminal".to_string(),
            exe_path: "wt.exe".to_string(),
        },
        PinnedApp {
            name: "Notepad".to_string(),
            exe_path: r"C:\Windows\System32\notepad.exe".to_string(),
        },
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SettingsTheme {
    #[default]
    System,
    Dark,
    Light,
}

impl SurfaceStyle {
    /// Name of the colour family as shown for the active day/night base.
    pub fn themed_label(self, light: bool) -> &'static str {
        match (self, light) {
            (SurfaceStyle::PureBlack | SurfaceStyle::PureWhite, true) => "Pure White",
            (SurfaceStyle::PureBlack | SurfaceStyle::PureWhite, false) => "Pure Black",
            (SurfaceStyle::Acrylic | SurfaceStyle::Frost, true) => "Frost",
            (SurfaceStyle::Acrylic | SurfaceStyle::Frost, false) => "Acrylic",
            (other, _) => other.label(),
        }
    }
}

impl SettingsTheme {
    pub const ALL: [Self; 3] = [Self::System, Self::Dark, Self::Light];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MonitorMode {
    /// One Island + Taskbar on the primary display (default, current behavior).
    #[default]
    PrimaryOnly,
    /// One Island + Taskbar on the first secondary display.
    SecondaryOnly,
    /// Island + Taskbar mirrored on every connected display.
    Both,
    /// One Island + Taskbar that follows the display under the mouse cursor.
    FollowCursor,
}

impl MonitorMode {
    pub const ALL: [Self; 4] = [
        Self::Both,
        Self::PrimaryOnly,
        Self::SecondaryOnly,
        Self::FollowCursor,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PrimaryOnly => "Primary",
            Self::SecondaryOnly => "Secondary",
            Self::Both => "Both",
            Self::FollowCursor => "Focused",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::PrimaryOnly => "Island + Taskbar only on the primary display",
            Self::SecondaryOnly => "Island + Taskbar only on the first secondary display",
            Self::Both => "Mirror the Island + Taskbar on every connected display",
            Self::FollowCursor => "A single Island + Taskbar follows the active display",
        }
    }

    /// Displays that should receive an Island + Taskbar instance, paired with
    /// whether that instance is the primary one (owner of native taskbar duties).
    pub fn targets(self) -> Vec<(crate::win32::dpi::MonitorTarget, bool)> {
        use crate::win32::dpi::MonitorTarget;
        match self {
            Self::PrimaryOnly => vec![(MonitorTarget::Primary, true)],
            Self::SecondaryOnly => {
                if crate::win32::dpi::secondary_monitor().is_some() {
                    vec![(MonitorTarget::Secondary, false)]
                } else {
                    vec![(MonitorTarget::Primary, true)]
                }
            }
            Self::Both => crate::win32::dpi::all_monitors()
                .into_iter()
                .enumerate()
                .map(|(idx, mon)| (MonitorTarget::Index(idx as u8), mon.is_primary))
                .collect(),
            Self::FollowCursor => vec![(MonitorTarget::FollowCursor, true)],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TaskbarAppsMode {
    /// Every running app is mirrored on every taskbar (legacy behavior).
    #[default]
    AllTaskbars,
    /// App buttons live only on the taskbar of the display that hosts the window.
    WindowTaskbar,
    /// Main taskbar shows everything; other taskbars only their own windows.
    MainAndWindowTaskbar,
}

impl TaskbarAppsMode {
    pub const ALL: [Self; 3] = [
        Self::AllTaskbars,
        Self::WindowTaskbar,
        Self::MainAndWindowTaskbar,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::AllTaskbars => "All taskbars",
            Self::WindowTaskbar => "Window's taskbar",
            Self::MainAndWindowTaskbar => "Main + window",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::AllTaskbars => "Mirror every running app on all taskbars",
            Self::WindowTaskbar => "Show an app only on the taskbar of the display it runs on",
            Self::MainAndWindowTaskbar => {
                "Main taskbar shows every app; other taskbars only their own windows"
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default)]
    pub config_version: u32,

    // --- General ---
    pub run_at_startup: bool,
    pub monitor_mode: MonitorMode,
    /// Legacy separate Settings-window theme; the App theme (`bar_theme`) now
    /// drives the Settings window too. Kept so older configs still load.
    pub settings_theme: SettingsTheme,
    /// App theme: day/night base of everything NotchMonard draws (Taskbar,
    /// Notch/Island, Start, HUDs and the Settings window). System = follow Windows.
    #[serde(default = "default_bar_theme")]
    pub bar_theme: SettingsTheme,
    pub lyrics_enabled: bool,
    pub show_song_title_closed: bool,

    // --- Appearance ---
    pub shape: IslandShape,
    pub distance_from_top: i32,
    pub resting_mode: RestingMode,
    pub pet: PetKind,
    pub size_percent: u32,
    pub open_size_percent: u32,
    pub motion_mode: MotionMode,
    pub visualizer_style: VisualizerStyle,
    pub music_background: MusicBackgroundStyle,
    pub music_progress_style: MusicProgressStyle,
    pub font_family: FontChoice,
    pub corner_percent: u32,
    pub surface: SurfaceStyle,

    // --- Island Behavior ---
    pub island_enabled: bool,
    pub island_alignment: IslandAlignment,
    pub hidden_until_hover: bool,
    pub orbit_buttons: bool,
    pub open_delay_ms: u32,
    pub hover_close_delay_ms: u32,
    pub tab_scroll_delay_ms: u32,
    pub reverse_scroll: bool,
    pub animation_speed: AnimationSpeed,
    pub reduce_motion: bool,
    pub higher_contrast_text: bool,
    pub keep_notices_longer: bool,

    // --- HUDs ---
    pub volume_hud: bool,
    pub brightness_hud: bool,

    // --- Taskbar (Detachable & Top-Bar Dockable) ---
    pub taskbar_enabled: bool,
    pub taskbar_replace_windows: bool,
    pub taskbar_style: IslandShape,
    pub taskbar_layout: TaskbarLayout,
    pub taskbar_position: TaskbarPosition,
    pub taskbar_detached_x: i32,
    pub taskbar_detached_y: i32,
    pub taskbar_detached_vertical: bool,
    pub taskbar_horizontal_height: u32,
    pub taskbar_vertical_width: u32,
    pub taskbar_reserve_space: bool,
    pub taskbar_hide_over_maximized: bool,
    pub taskbar_show_metrics: bool,
    pub taskbar_show_media: bool,
    pub taskbar_show_desktop_btn: bool,
    /// Combine windows of the same app into one button with a count badge.
    pub taskbar_group_windows: bool,
    pub taskbar_apps_mode: TaskbarAppsMode,
    pub taskbar_pinned_apps: Vec<PinnedApp>,

    // --- Panels & Utilities ---
    pub mirror_notifications: bool,
    pub notification_time_sec: u32,
    pub notifications_clock_times: bool,
    pub excluded_notification_apps: Vec<String>,
    #[serde(default)]
    pub notification_view_mode: ClipboardViewMode,
    pub files_tab_enabled: bool,
    pub send_to_phone_enabled: bool,
    pub send_to_phone_port: u16,
    pub clipboard_history_enabled: bool,
    pub clipboard_max_items: usize,
    pub clipboard_view_mode: ClipboardViewMode,
    pub downloads_watch_enabled: bool,
    pub keep_awake_enabled: bool,

    // --- Streaming ---
    pub hide_from_capture: bool,
    pub obs_enabled: bool,
    pub obs_port: u16,
    pub obs_password: String,

    // --- Gaming / Telemetry Strip ---
    pub hide_in_fullscreen: bool,
    pub hide_in_fullscreen_attached: bool,
    /// Completely disable (hide) the Island while a fullscreen game is running.
    pub disable_island_while_gaming: bool,
    pub gamer_overlay_enabled: bool,
    pub gamer_show_everywhere: bool,
    pub gamer_show_fps: bool,
    pub gamer_show_cpu: bool,
    pub gamer_show_gpu: bool,
    pub gamer_show_ram: bool,
    pub gamer_show_net: bool,

    // --- AI Agents ---
    pub ai_agents_enabled: bool,
    pub ai_notify_on_finish: bool,
    pub ai_hook_port: u16,

    // --- Focus / Wellness ---
    pub dnd_active: bool,
    pub eye_care_enabled: bool,
    pub eye_care_interval_min: u32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            config_version: 3,

            // General
            run_at_startup: true,
            monitor_mode: MonitorMode::PrimaryOnly,
            settings_theme: SettingsTheme::System,
            bar_theme: SettingsTheme::Dark,
            lyrics_enabled: false,
            show_song_title_closed: true,

            // Appearance
            shape: IslandShape::Island,
            distance_from_top: 10,
            resting_mode: RestingMode::Clock,
            pet: PetKind::Cat,
            size_percent: 100,
            open_size_percent: 100,
            motion_mode: MotionMode::Fluid,
            visualizer_style: VisualizerStyle::Bars,
            music_background: MusicBackgroundStyle::AlbumColours,
            music_progress_style: MusicProgressStyle::YouTube,
            font_family: FontChoice::SegoeUI,
            corner_percent: 100,
            surface: SurfaceStyle::Glass,

            // Island Behavior
            island_enabled: true,
            island_alignment: IslandAlignment::Center,
            hidden_until_hover: true,
            orbit_buttons: true,
            open_delay_ms: 180,
            hover_close_delay_ms: 180,
            tab_scroll_delay_ms: 80,
            reverse_scroll: false,
            animation_speed: AnimationSpeed::Quick,
            reduce_motion: false,
            higher_contrast_text: false,
            keep_notices_longer: false,

            // HUDs
            volume_hud: true,
            brightness_hud: true,

            // Taskbar
            taskbar_enabled: true,
            taskbar_replace_windows: false,
            taskbar_style: IslandShape::Island,
            taskbar_layout: TaskbarLayout::Split,
            taskbar_position: TaskbarPosition::Top,
            taskbar_detached_x: 120,
            taskbar_detached_y: 60,
            taskbar_detached_vertical: false,
            taskbar_horizontal_height: 50,
            taskbar_vertical_width: 60,
            taskbar_reserve_space: true,
            taskbar_hide_over_maximized: false,
            taskbar_show_metrics: false,
            taskbar_show_media: false,
            taskbar_show_desktop_btn: true,
            taskbar_group_windows: true,
            taskbar_apps_mode: TaskbarAppsMode::default(),
            taskbar_pinned_apps: default_pinned_apps(),

            // Panels & Utilities
            mirror_notifications: true,
            notification_time_sec: 5,
            notifications_clock_times: false,
            excluded_notification_apps: Vec::new(),
            notification_view_mode: ClipboardViewMode::Cards,
            files_tab_enabled: true,
            send_to_phone_enabled: true,
            send_to_phone_port: 47829,
            clipboard_history_enabled: true,
            clipboard_max_items: 100,
            clipboard_view_mode: ClipboardViewMode::Cards,
            downloads_watch_enabled: true,
            keep_awake_enabled: false,

            // Streaming
            hide_from_capture: false,
            obs_enabled: false,
            obs_port: 4455,
            obs_password: String::new(),

            // Gaming / Telemetry Strip
            hide_in_fullscreen: false,
            hide_in_fullscreen_attached: false,
            disable_island_while_gaming: true,
            gamer_overlay_enabled: false,
            gamer_show_everywhere: false,
            gamer_show_fps: true,
            gamer_show_cpu: true,
            gamer_show_gpu: true,
            gamer_show_ram: true,
            gamer_show_net: true,

            // AI Agents
            ai_agents_enabled: true,
            ai_notify_on_finish: true,
            ai_hook_port: 47824,

            // Focus / Wellness
            dnd_active: false,
            eye_care_enabled: false,
            eye_care_interval_min: 20,
        }
    }
}

impl AppConfig {
    /// Enforce all valid numeric bounds on configuration fields.
    pub fn clamp(&mut self) {
        self.distance_from_top = self.distance_from_top.clamp(0, 40);
        self.size_percent = self.size_percent.clamp(75, 140);
        self.open_size_percent = self.open_size_percent.clamp(80, 200);
        self.corner_percent = self.corner_percent.clamp(0, 100);
        self.open_delay_ms = self.open_delay_ms.clamp(0, 600);
        self.hover_close_delay_ms = self.hover_close_delay_ms.clamp(80, 1000);
        self.tab_scroll_delay_ms = self.tab_scroll_delay_ms.clamp(50, 180);
        self.taskbar_horizontal_height = self.taskbar_horizontal_height.clamp(35, 60);
        self.taskbar_vertical_width = self.taskbar_vertical_width.clamp(36, 100);
        self.notification_time_sec = self.notification_time_sec.clamp(2, 30);
        self.clipboard_max_items = self.clipboard_max_items.clamp(10, 200);
        if self.send_to_phone_port == 0 {
            self.send_to_phone_port = 47829;
        }
        if self.obs_port == 0 {
            self.obs_port = 4455;
        }
        if self.ai_hook_port == 0 {
            self.ai_hook_port = 47824;
        }
        self.eye_care_interval_min = self.eye_care_interval_min.clamp(5, 120);
    }

    /// Return `true` if notifications from `app` are excluded by the user.
    pub fn is_notification_app_excluded(&self, app: &str) -> bool {
        let needle = canonical_app_key(app);
        if needle.is_empty() {
            return false;
        }
        self.excluded_notification_apps.iter().any(|entry| {
            let e = canonical_app_key(entry);
            !e.is_empty() && (needle == e || needle.contains(&e) || e.contains(&needle))
        })
    }

    /// Toggle exclusion status for an application name in `excluded_notification_apps`.
    pub fn toggle_notification_app_exclusion(&mut self, app: &str) {
        let trimmed = app.trim();
        if trimmed.is_empty() {
            return;
        }
        let lower = trimmed.to_ascii_lowercase();
        if let Some(pos) = self
            .excluded_notification_apps
            .iter()
            .position(|e| e.trim().to_ascii_lowercase() == lower)
        {
            self.excluded_notification_apps.remove(pos);
        } else {
            self.excluded_notification_apps.push(trimmed.to_string());
        }
    }

    pub fn config_dir() -> PathBuf {
        if let Ok(appdata) = std::env::var("APPDATA") {
            PathBuf::from(appdata).join("NotchMonard")
        } else {
            PathBuf::from(".").join("NotchMonard")
        }
    }

    pub fn config_path() -> PathBuf {
        Self::config_dir().join("config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<Self>(&raw) {
                let mut migrated = false;
                if cfg.config_version < 2 {
                    cfg.taskbar_reserve_space = true;
                    cfg.config_version = 2;
                    migrated = true;
                }
                if cfg.config_version < 3 {
                    if cfg.clipboard_max_items <= 50 {
                        cfg.clipboard_max_items = 100;
                    }
                    cfg.config_version = 3;
                    migrated = true;
                }
                cfg.clamp();
                if migrated {
                    let _ = cfg.save();
                }
                return cfg;
            }
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    /// Persist configuration atomically to `%APPDATA%\NotchMonard\config.json`.
    pub fn save(&self) -> Result<(), String> {
        let dir = Self::config_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("Failed to create config dir: {e}"))?;
        let path = Self::config_path();
        let tmp_path = dir.join("config.json.tmp");
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize config: {e}"))?;
        fs::write(&tmp_path, json).map_err(|e| format!("Failed to write temp config: {e}"))?;
        if let Err(_) = fs::rename(&tmp_path, &path) {
            // Fallback on Windows if target exists and rename fails
            let _ = fs::remove_file(&path);
            fs::rename(&tmp_path, &path)
                .map_err(|e| format!("Failed to replace config file: {e}"))?;
        }
        Ok(())
    }
}

/// Normalize well-known app names, exe stems, and AUMID fragments to a canonical lowercase key
/// so exclusions, icon lookups, and window activation match across variants (e.g. `ms-teams` <-> `microsoft teams`).
pub(crate) fn canonical_app_key(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return lower;
    }
    if lower.contains("ms-teams")
        || lower.contains("msteams")
        || lower == "teams"
        || lower.contains("microsoft teams")
    {
        return "microsoft teams".to_string();
    }
    if lower.contains("telegram") {
        return "telegram".to_string();
    }
    if lower.contains("outlook")
        || lower == "olk"
        || lower.starts_with("olk.")
        || lower.contains("microsoft.outlookforwindows")
        || lower.contains("office.outlook")
    {
        return "outlook".to_string();
    }
    if lower.contains("viber") {
        return "viber".to_string();
    }
    if lower.contains("steam") {
        return "steam".to_string();
    }
    if lower.contains("whatsapp") {
        return "whatsapp".to_string();
    }
    if lower.contains("discord") {
        return "discord".to_string();
    }
    if lower.contains("slack") {
        return "slack".to_string();
    }
    lower
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_mode_cadence_tiers() {
        assert_eq!(MotionMode::BatterySaver.target_fps(280), 30);
        assert_eq!(MotionMode::Balanced.target_fps(60), 60);
        assert_eq!(MotionMode::Balanced.target_fps(280), 120);
        assert_eq!(MotionMode::Fluid.target_fps(60), 60);
        assert_eq!(MotionMode::Fluid.target_fps(120), 120);
        assert_eq!(MotionMode::Fluid.target_fps(280), 240);
        assert!(MotionMode::Fluid.active_interval_us(280) <= 4_200);
        assert!(MotionMode::Balanced.active_interval_us(280) <= 8_400);
        assert!(MotionMode::BatterySaver.active_interval_us(280) >= 33_000);
    }

    #[test]
    fn monitor_mode_resolves_a_sane_instance_set() {
        let primary_only = MonitorMode::PrimaryOnly.targets();
        assert_eq!(primary_only.len(), 1);
        assert!(primary_only[0].1);
        assert_eq!(MonitorMode::FollowCursor.targets().len(), 1);
        let both = MonitorMode::Both.targets();
        assert!(both.len() >= 1);
        assert_eq!(both.iter().filter(|(_, primary)| *primary).count(), 1);
    }

    #[test]
    fn taskbar_apps_mode_defaults_to_mirrored_taskbars() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.taskbar_apps_mode, TaskbarAppsMode::AllTaskbars);
        assert_eq!(TaskbarAppsMode::ALL.len(), 3);
        assert_eq!(TaskbarAppsMode::default(), TaskbarAppsMode::AllTaskbars);
    }

    #[test]
    fn canonical_app_exclusion_aliases() {
        let mut cfg = AppConfig::default();
        cfg.excluded_notification_apps
            .push("Microsoft Teams".to_string());
        assert!(cfg.is_notification_app_excluded("ms-teams"));
        assert!(cfg.is_notification_app_excluded("MSTeams_8wekyb3d8bbwe!MSTeams"));
        assert!(!cfg.is_notification_app_excluded("Viber"));
        cfg.excluded_notification_apps.push("Viber".to_string());
        assert!(cfg.is_notification_app_excluded("Viber"));
        assert_eq!(canonical_app_key("Outlook (new)"), "outlook");
        assert_eq!(canonical_app_key("olk.exe"), "outlook");
        assert_eq!(
            canonical_app_key(
                "Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows"
            ),
            "outlook"
        );
        assert_eq!(
            canonical_app_key("Microsoft.Office.OUTLOOK.EXE.15"),
            "outlook"
        );
    }
}

fn default_bar_theme() -> SettingsTheme {
    SettingsTheme::Dark
}
