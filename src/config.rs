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
            MotionMode::Fluid => 15,        // ~60+ fps with 1ms timer resolution
            MotionMode::Balanced => 24,     // ~42 fps
            MotionMode::BatterySaver => 45, // ~22 fps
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default)]
    pub config_version: u32,

    // --- General ---
    pub run_at_startup: bool,
    pub settings_theme: SettingsTheme,
    pub lyrics_enabled: bool,

    // --- Appearance ---
    pub shape: IslandShape,
    pub distance_from_top: i32,
    pub resting_mode: RestingMode,
    pub pet: PetKind,
    pub size_percent: u32,
    pub open_size_percent: u32,
    pub motion_mode: MotionMode,
    pub visualizer_style: VisualizerStyle,
    pub font_family: FontChoice,
    pub corner_percent: u32,
    pub surface: SurfaceStyle,

    // --- Island Behavior ---
    pub island_enabled: bool,
    pub island_alignment: IslandAlignment,
    pub hidden_until_hover: bool,
    pub orbit_buttons: bool,
    pub open_delay_ms: u32,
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
    pub taskbar_pinned_apps: Vec<PinnedApp>,

    // --- Panels & Utilities ---
    pub mirror_notifications: bool,
    pub notification_time_sec: u32,
    pub notifications_clock_times: bool,
    pub excluded_notification_apps: Vec<String>,
    pub files_tab_enabled: bool,
    pub send_to_phone_enabled: bool,
    pub send_to_phone_port: u16,
    pub clipboard_history_enabled: bool,
    pub clipboard_max_items: usize,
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
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            config_version: 3,

            // General
            run_at_startup: true,
            settings_theme: SettingsTheme::System,
            lyrics_enabled: false,

            // Appearance
            shape: IslandShape::Island,
            distance_from_top: 10,
            resting_mode: RestingMode::Clock,
            pet: PetKind::Cat,
            size_percent: 100,
            open_size_percent: 100,
            motion_mode: MotionMode::Fluid,
            visualizer_style: VisualizerStyle::Bars,
            font_family: FontChoice::SegoeUI,
            corner_percent: 100,
            surface: SurfaceStyle::Glass,

            // Island Behavior
            island_enabled: true,
            island_alignment: IslandAlignment::Center,
            hidden_until_hover: true,
            orbit_buttons: true,
            open_delay_ms: 180,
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
            taskbar_pinned_apps: default_pinned_apps(),

            // Panels & Utilities
            mirror_notifications: true,
            notification_time_sec: 5,
            notifications_clock_times: false,
            excluded_notification_apps: Vec::new(),
            files_tab_enabled: true,
            send_to_phone_enabled: true,
            send_to_phone_port: 47829,
            clipboard_history_enabled: true,
            clipboard_max_items: 100,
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
        self.tab_scroll_delay_ms = self.tab_scroll_delay_ms.clamp(50, 180);
        self.taskbar_horizontal_height = self.taskbar_horizontal_height.clamp(35, 100);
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
    }

    /// Return `true` if notifications from `app` are excluded by the user.
    pub fn is_notification_app_excluded(&self, app: &str) -> bool {
        let needle = app.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return false;
        }
        self.excluded_notification_apps.iter().any(|entry| {
            let e = entry.trim().to_ascii_lowercase();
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
