use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Local;

use crate::config::AppConfig;
use crate::theme::Rgba;

pub type AppState = Arc<Mutex<SharedState>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IslandTab {
    Music,
    Controls,
    Notifications,
    Files,
    Clipboard,
    Timer,
    System,
    Scratchpad,
    Agents,
    Mixer,
    Downloads,
    Tools,
}

impl IslandTab {
    pub const ALL: &'static [IslandTab] = &[
        IslandTab::Music,
        IslandTab::Controls,
        IslandTab::Notifications,
        IslandTab::Files,
        IslandTab::Clipboard,
        IslandTab::Timer,
        IslandTab::System,
        IslandTab::Scratchpad,
        IslandTab::Agents,
        IslandTab::Mixer,
        IslandTab::Downloads,
        IslandTab::Tools,
    ];

    pub fn label(self) -> &'static str {
        match self {
            IslandTab::Music => "Music",
            IslandTab::Controls => "Controls",
            IslandTab::Notifications => "Alerts",
            IslandTab::Files => "Files",
            IslandTab::Clipboard => "Clip",
            IslandTab::Timer => "Timer",
            IslandTab::System => "System",
            IslandTab::Scratchpad => "Notes",
            IslandTab::Agents => "Agents",
            IslandTab::Mixer => "Mixer",
            IslandTab::Downloads => "Downloads",
            IslandTab::Tools => "Tools",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&t| t == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|&t| t == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MediaCommand {
    PlayPause,
    Next,
    Prev,
    Stop,
    Seek(f64),
}

#[derive(Debug, Clone, Default)]
pub struct LyricsState {
    pub current_track_key: String,
    pub lines: Vec<(f64, String)>,
    pub plain_text: Option<String>,
    pub current_line: String,
    pub loading: bool,
}

#[derive(Debug, Clone, Default)]
pub struct MediaState {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub position_sec: f64,
    pub duration_sec: f64,
    pub has_session: bool,
    pub source_app: String,
    pub thumbnail_rgba: Option<(u32, u32, Vec<u8>)>,
    pub visualizer_bars: [f32; 12],
    pub lyrics: LyricsState,
    pub pending_commands: VecDeque<MediaCommand>,
}

impl MediaState {
    pub fn push_command(&mut self, cmd: MediaCommand) {
        self.pending_commands.push_back(cmd);
    }

    pub fn progress_ratio(&self) -> f32 {
        if self.duration_sec > 0.1 {
            (self.position_sec / self.duration_sec).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppAudioSession {
    pub id: String,
    pub pid: u32,
    pub name: String,
    pub volume: f32,
    pub muted: bool,
    pub peak: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AudioCommand {
    SetMasterVolume(f32),
    ToggleMasterMute,
    SetMasterMute(bool),
    ToggleMicMute,
    SetSessionVolume(u32, f32),
    ToggleSessionMute(u32),
}

#[derive(Debug, Clone)]
pub struct AudioState {
    pub master_volume: f32,
    pub master_muted: bool,
    pub mic_muted: bool,
    pub master_peak: f32,
    pub sessions: Vec<AppAudioSession>,
    pub pending_commands: VecDeque<AudioCommand>,
}

impl Default for AudioState {
    fn default() -> Self {
        Self {
            master_volume: 0.5,
            master_muted: false,
            mic_muted: false,
            master_peak: 0.0,
            sessions: Vec::new(),
            pending_commands: VecDeque::new(),
        }
    }
}

impl AudioState {
    pub fn push_command(&mut self, cmd: AudioCommand) {
        self.pending_commands.push_back(cmd);
    }
}

#[derive(Debug, Clone)]
pub struct ProcessEntry {
    pub pid: u32,
    pub name: String,
    pub cpu_percent: f32,
    pub memory_mb: f32,
}

#[derive(Debug, Clone)]
pub struct PortEntry {
    pub protocol: String,
    pub local_addr: String,
    pub port: u16,
    pub pid: u32,
    pub process_name: String,
    pub state: String,
}

#[derive(Debug, Clone, Default)]
pub struct SystemStats {
    pub cpu_percent: f32,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub ram_percent: f32,
    pub gpu_percent: f32,
    pub net_down_kbps: f32,
    pub net_up_kbps: f32,
    pub disk_percent: f32,
    pub battery_percent: f32,
    pub battery_charging: bool,
    pub has_battery: bool,
    pub cpu_history: Vec<f32>,
    pub top_processes: Vec<ProcessEntry>,
    pub open_ports: Vec<PortEntry>,
    pub fps_estimate: f32,
    pub brightness_percent: Option<u32>,
    pub power_plan: Option<u8>,
}

#[derive(Debug, Clone)]
pub struct ClipboardItem {
    pub id: u64,
    pub text: String,
    pub preview: String,
    pub timestamp: String,
    pub updated_epoch_sec: i64,
    pub pinned: bool,
    pub color_hex: Option<String>,
    pub is_file_list: bool,
    pub image_thumb_rgba: Option<(u32, u32, Vec<u8>)>,
    pub image_png: Option<Vec<u8>>,
    pub image_dims: Option<(u32, u32)>,
}

#[derive(Debug, Clone)]
pub struct ShelfFile {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone)]
pub struct DownloadItem {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub modified_label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Success,
    Warning,
    Volume,
    Brightness,
    Media,
    Agent,
    Notification,
    Timer,
    Clipboard,
    Obs,
    Power,
}

#[derive(Debug, Clone, Default)]
pub struct NotificationActivation {
    pub aumid: Option<String>,
    pub launch_args: Option<String>,
    pub activation_type: Option<String>,
    pub activator_clsid: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NotificationItem {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub body: String,
    pub timestamp: String,
    pub kind: NoticeKind,
    pub accent_color: Option<Rgba>,
    pub activation: Option<NotificationActivation>,
}

#[derive(Debug, Clone)]
pub struct ActiveNotice {
    pub title: String,
    pub subtitle: String,
    pub value: Option<f32>,
    pub kind: NoticeKind,
    pub accent_color: Option<Rgba>,
    pub app_name: Option<String>,
    pub activation: Option<NotificationActivation>,
    pub expires_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerMode {
    Countdown,
    Pomodoro,
    Stopwatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PomodoroPhase {
    Focus,
    ShortBreak,
    LongBreak,
}

impl PomodoroPhase {
    pub fn label(self) -> &'static str {
        match self {
            PomodoroPhase::Focus => "Focus",
            PomodoroPhase::ShortBreak => "Short Break",
            PomodoroPhase::LongBreak => "Long Break",
        }
    }
}

#[derive(Debug, Clone)]
pub struct TimerState {
    pub mode: TimerMode,
    pub running: bool,
    pub remaining_sec: u32,
    pub total_sec: u32,
    pub elapsed_sec: u32,
    pub pomodoro_phase: PomodoroPhase,
    pub pomodoro_completed: u32,
}

impl Default for TimerState {
    fn default() -> Self {
        Self {
            mode: TimerMode::Pomodoro,
            running: false,
            remaining_sec: 25 * 60,
            total_sec: 25 * 60,
            elapsed_sec: 0,
            pomodoro_phase: PomodoroPhase::Focus,
            pomodoro_completed: 0,
        }
    }
}

impl TimerState {
    pub fn toggle_running(&mut self) {
        self.running = !self.running;
    }

    pub fn set_mode(&mut self, mode: TimerMode) {
        self.mode = mode;
        self.running = false;
        self.elapsed_sec = 0;
        match mode {
            TimerMode::Countdown => {
                self.total_sec = 5 * 60;
                self.remaining_sec = 5 * 60;
            }
            TimerMode::Pomodoro => {
                self.pomodoro_phase = PomodoroPhase::Focus;
                self.total_sec = 25 * 60;
                self.remaining_sec = 25 * 60;
            }
            TimerMode::Stopwatch => {
                self.total_sec = 0;
                self.remaining_sec = 0;
            }
        }
    }

    pub fn set_preset(&mut self, seconds: u32) {
        self.mode = TimerMode::Countdown;
        self.running = false;
        self.total_sec = seconds.max(1);
        self.remaining_sec = self.total_sec;
        self.elapsed_sec = 0;
    }

    pub fn reset(&mut self) {
        self.running = false;
        self.elapsed_sec = 0;
        match self.mode {
            TimerMode::Countdown => {
                self.remaining_sec = self.total_sec;
            }
            TimerMode::Pomodoro => {
                self.remaining_sec = match self.pomodoro_phase {
                    PomodoroPhase::Focus => 25 * 60,
                    PomodoroPhase::ShortBreak => 5 * 60,
                    PomodoroPhase::LongBreak => 15 * 60,
                };
                self.total_sec = self.remaining_sec;
            }
            TimerMode::Stopwatch => {
                self.remaining_sec = 0;
            }
        }
    }

    /// Advance timer by 1 second. Returns `Some(message)` when a phase/countdown completes.
    pub fn tick_one_sec(&mut self) -> Option<String> {
        if !self.running {
            return None;
        }
        match self.mode {
            TimerMode::Stopwatch => {
                self.elapsed_sec = self.elapsed_sec.saturating_add(1);
                None
            }
            TimerMode::Countdown => {
                if self.remaining_sec > 1 {
                    self.remaining_sec -= 1;
                    None
                } else {
                    self.remaining_sec = 0;
                    self.running = false;
                    Some("Countdown finished!".to_string())
                }
            }
            TimerMode::Pomodoro => {
                if self.remaining_sec > 1 {
                    self.remaining_sec -= 1;
                    None
                } else {
                    let msg = match self.pomodoro_phase {
                        PomodoroPhase::Focus => {
                            self.pomodoro_completed += 1;
                            if self.pomodoro_completed % 4 == 0 {
                                self.pomodoro_phase = PomodoroPhase::LongBreak;
                                self.total_sec = 15 * 60;
                            } else {
                                self.pomodoro_phase = PomodoroPhase::ShortBreak;
                                self.total_sec = 5 * 60;
                            }
                            "Focus session complete! Time for a break.".to_string()
                        }
                        PomodoroPhase::ShortBreak | PomodoroPhase::LongBreak => {
                            self.pomodoro_phase = PomodoroPhase::Focus;
                            self.total_sec = 25 * 60;
                            "Break complete! Back to focus.".to_string()
                        }
                    };
                    self.remaining_sec = self.total_sec;
                    self.running = false;
                    Some(msg)
                }
            }
        }
    }

    pub fn formatted_time(&self) -> String {
        let secs = match self.mode {
            TimerMode::Stopwatch => self.elapsed_sec,
            TimerMode::Countdown | TimerMode::Pomodoro => self.remaining_sec,
        };
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        let s = secs % 60;
        if h > 0 {
            format!("{h:02}:{m:02}:{s:02}")
        } else {
            format!("{m:02}:{s:02}")
        }
    }

    pub fn progress_ratio(&self) -> f32 {
        match self.mode {
            TimerMode::Stopwatch => ((self.elapsed_sec % 60) as f32) / 60.0,
            TimerMode::Countdown | TimerMode::Pomodoro => {
                if self.total_sec > 0 {
                    1.0 - (self.remaining_sec as f32 / self.total_sec as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScratchTab {
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct ScratchpadState {
    pub tabs: Vec<ScratchTab>,
    pub active_tab: usize,
}

impl Default for ScratchpadState {
    fn default() -> Self {
        Self {
            tabs: vec![
                ScratchTab {
                    title: "Quick Note".to_string(),
                    content: String::new(),
                },
                ScratchTab {
                    title: "Tasks".to_string(),
                    content: "- [ ] Try NotchMonard tabs\n".to_string(),
                },
            ],
            active_tab: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AgentSession {
    pub source: String,
    pub status: String,
    pub detail: String,
    pub last_event: String,
    pub updated_at: Instant,
    pub needs_attention: bool,
}

#[derive(Debug, Clone)]
pub struct RunningApp {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub exe_path: String,
    pub exe_name: String,
    pub is_active: bool,
    pub is_minimized: bool,
    /// Stable key of the display that currently hosts this window (per-monitor
    /// taskbar button filtering).
    pub monitor_key: i64,
    pub icon_rgba: Option<(u32, u32, Vec<u8>)>,
}

#[derive(Debug, Clone)]
pub struct BackgroundApp {
    pub pid: u32,
    pub name: String,
    pub exe_path: String,
    /// Best window of the process used to bring it back to the foreground.
    pub hwnd: isize,
    pub icon_rgba: Option<(u32, u32, Vec<u8>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PetAction {
    Walk,
    Sit,
    Blink,
    Nap,
}

#[derive(Debug, Clone)]
pub struct PetState {
    pub x_norm: f32,
    pub facing_right: bool,
    pub action: PetAction,
    pub frame: u32,
    pub action_timer: f32,
}

impl Default for PetState {
    fn default() -> Self {
        Self {
            x_norm: 0.5,
            facing_right: true,
            action: PetAction::Walk,
            frame: 0,
            action_timer: 4.0,
        }
    }
}

impl PetState {
    pub fn step(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.2);
        self.action_timer -= dt;
        self.frame = self.frame.wrapping_add(1);

        if self.action == PetAction::Walk {
            let speed = 0.085;
            if self.facing_right {
                self.x_norm += speed * dt;
                if self.x_norm >= 0.88 {
                    self.x_norm = 0.88;
                    self.facing_right = false;
                }
            } else {
                self.x_norm -= speed * dt;
                if self.x_norm <= 0.12 {
                    self.x_norm = 0.12;
                    self.facing_right = true;
                }
            }
        }

        if self.action_timer <= 0.0 {
            self.action = match self.action {
                PetAction::Walk => PetAction::Sit,
                PetAction::Sit => PetAction::Blink,
                PetAction::Blink => PetAction::Walk,
                PetAction::Nap => PetAction::Walk,
            };
            self.action_timer = match self.action {
                PetAction::Walk => 6.0,
                PetAction::Sit => 2.5,
                PetAction::Blink => 0.8,
                PetAction::Nap => 5.0,
            };
        }
    }
}

pub struct SharedState {
    pub config: AppConfig,
    pub active_tab: IslandTab,
    pub island_expanded: bool,
    pub island_hovered: bool,
    pub media: MediaState,
    pub audio: AudioState,
    pub stats: SystemStats,
    pub clipboard: Vec<ClipboardItem>,
    pub shelf_files: Vec<ShelfFile>,
    pub downloads: Vec<DownloadItem>,
    pub notifications: Vec<NotificationItem>,
    pub active_notice: Option<ActiveNotice>,
    pub seen_notification_apps: Vec<String>,
    pub timer: TimerState,
    pub scratchpad: ScratchpadState,
    pub agents: Vec<AgentSession>,
    pub running_apps: Vec<RunningApp>,
    /// Tray / background apps (apps that keep running without a taskbar button).
    pub background_apps: Vec<BackgroundApp>,
    pub pet: PetState,
    pub fullscreen_detected: bool,
    pub maximized_detected: bool,
    pub island_current_width: f32,
    /// Live Island body width per display key so each Taskbar uses its own monitor's notch.
    pub island_widths: Vec<(i64, f32)>,
    /// Per-display pending expand/collapse requests (monitor key, expand, optional tab).
    pub island_expand_requests: Vec<(i64, bool, Option<IslandTab>)>,
    /// Expanded state per display key; used to know whether any notch is open.
    pub island_expanded_by_monitor: Vec<(i64, bool)>,

    // Dirty flags for ultra-low-CPU event-driven redraws
    pub dirty_island: bool,
    pub dirty_taskbar: bool,
    pub dirty_settings: bool,
    pub dirty_overlay: bool,

    // Window & lifecycle signals
    pub request_open_settings: bool,
    pub request_color_picker: bool,
    pub request_quit: bool,

    // Service status / tool outputs
    pub obs_connected: bool,
    pub obs_streaming: bool,
    pub obs_recording: bool,
    pub send_to_phone_url: Option<String>,
    pub color_picker_result: Option<String>,
    pub keep_awake_active: bool,

    next_id: u64,
}

impl SharedState {
    pub fn new(config: AppConfig) -> Self {
        let keep_awake_active = config.keep_awake_enabled;
        Self {
            config,
            active_tab: IslandTab::Music,
            island_expanded: false,
            island_hovered: false,
            media: MediaState::default(),
            audio: AudioState::default(),
            stats: SystemStats::default(),
            clipboard: Vec::new(),
            shelf_files: Vec::new(),
            downloads: Vec::new(),
            notifications: Vec::new(),
            active_notice: None,
            seen_notification_apps: vec![
                "Telegram".to_string(),
                "Viber".to_string(),
                "Discord".to_string(),
                "WhatsApp".to_string(),
                "Brave".to_string(),
                "Chrome".to_string(),
                "Microsoft Edge".to_string(),
                "Slack".to_string(),
                "Microsoft Teams".to_string(),
                "Outlook".to_string(),
                "Steam".to_string(),
            ],
            timer: TimerState::default(),
            scratchpad: ScratchpadState::default(),
            agents: Vec::new(),
            running_apps: Vec::new(),
            background_apps: Vec::new(),
            pet: PetState::default(),
            fullscreen_detected: false,
            maximized_detected: false,
            island_current_width: 0.0,
            island_widths: Vec::new(),
            island_expand_requests: Vec::new(),
            island_expanded_by_monitor: Vec::new(),
            dirty_island: true,
            dirty_taskbar: true,
            dirty_settings: false,
            dirty_overlay: true,
            request_open_settings: false,
            request_color_picker: false,
            request_quit: false,
            obs_connected: false,
            obs_streaming: false,
            obs_recording: false,
            send_to_phone_url: None,
            color_picker_result: None,
            keep_awake_active,
            next_id: 1,
        }
    }

    pub fn new_shared(config: AppConfig) -> AppState {
        Arc::new(Mutex::new(Self::new(config)))
    }

    pub fn next_uid(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        id
    }

    pub fn mark_all_dirty(&mut self) {
        self.dirty_island = true;
        self.dirty_taskbar = true;
        self.dirty_settings = true;
        self.dirty_overlay = true;
    }

    /// Publish the live notch body width for a specific display.
    pub fn set_island_width(&mut self, monitor_key: i64, width: f32) {
        if let Some(entry) = self
            .island_widths
            .iter_mut()
            .find(|(key, _)| *key == monitor_key)
        {
            if (entry.1 - width).abs() > 0.05 {
                entry.1 = width;
                self.island_current_width = width;
                self.dirty_taskbar = true;
            }
        } else {
            self.island_widths.push((monitor_key, width));
            self.island_current_width = width;
            self.dirty_taskbar = true;
        }
    }

    /// Width of the notch on a specific display (falls back to the last live width).
    pub fn island_width_for(&self, monitor_key: i64) -> Option<f32> {
        self.island_widths
            .iter()
            .find(|(key, _)| *key == monitor_key)
            .map(|(_, width)| *width)
    }

    /// Queue an island expand request for one display (optionally switching its tab).
    pub fn request_island_expand(&mut self, monitor_key: i64, tab: Option<IslandTab>) {
        self.island_expand_requests.push((monitor_key, true, tab));
    }

    /// Record per-display expanded state and recompute the aggregate flag.
    pub fn set_island_expanded_for(&mut self, monitor_key: i64, expanded: bool) {
        if let Some(entry) = self
            .island_expanded_by_monitor
            .iter_mut()
            .find(|(key, _)| *key == monitor_key)
        {
            entry.1 = expanded;
        } else {
            self.island_expanded_by_monitor.push((monitor_key, expanded));
        }
        self.island_expanded = self
            .island_expanded_by_monitor
            .iter()
            .any(|(_, expanded)| *expanded);
    }

    /// Remove per-display island state when an Island instance is destroyed.
    pub fn clear_island_presence(&mut self, monitor_key: i64) {
        self.island_widths.retain(|(key, _)| *key != monitor_key);
        self.island_expanded_by_monitor
            .retain(|(key, _)| *key != monitor_key);
        self.island_expanded = self
            .island_expanded_by_monitor
            .iter()
            .any(|(_, expanded)| *expanded);
    }

    /// Show a temporary pill/toast notice inside the Dynamic Island.
    pub fn push_notice(
        &mut self,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        value: Option<f32>,
        kind: NoticeKind,
    ) {
        self.push_notice_with_color(title, subtitle, value, kind, None);
    }

    /// Show a temporary pill/toast notice with an optional app-derived border accent color.
    pub fn push_notice_with_color(
        &mut self,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        value: Option<f32>,
        kind: NoticeKind,
        accent_color: Option<Rgba>,
    ) {
        let base_secs = match kind {
            NoticeKind::Volume | NoticeKind::Brightness => 2,
            _ => self.config.notification_time_sec.max(2) as u64,
        };
        let duration_secs = if self.config.keep_notices_longer {
            base_secs.saturating_mul(2)
        } else {
            base_secs
        };
        self.active_notice = Some(ActiveNotice {
            title: normalize_notification_text(&title.into()),
            subtitle: normalize_notification_text(&subtitle.into()),
            value,
            kind,
            accent_color,
            app_name: None,
            activation: None,
            expires_at: Instant::now() + Duration::from_secs(duration_secs),
        });
        self.dirty_island = true;
    }

    /// Record a notification in the history list and optionally trigger an island notice.
    pub fn push_notification(
        &mut self,
        app: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
        kind: NoticeKind,
    ) {
        self.push_notification_with_color(app, title, body, kind, None);
    }

    /// Record a notification with optional app-icon accent color, honoring per-app exclusions.
    pub fn push_notification_with_color(
        &mut self,
        app: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
        kind: NoticeKind,
        accent_color: Option<Rgba>,
    ) {
        self.push_notification_with_activation(app, title, body, kind, accent_color, None);
    }

    /// Record a notification with optional accent color and Windows toast activation metadata.
    pub fn push_notification_with_activation(
        &mut self,
        app: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
        kind: NoticeKind,
        accent_color: Option<Rgba>,
        activation: Option<NotificationActivation>,
    ) {
        let app_str = app.into();
        let trimmed_app = app_str.trim();
        if !trimmed_app.is_empty()
            && !self
                .seen_notification_apps
                .iter()
                .any(|a| a.eq_ignore_ascii_case(trimmed_app))
        {
            self.seen_notification_apps.push(trimmed_app.to_string());
            self.dirty_settings = true;
        }
        if self.config.is_notification_app_excluded(&app_str) {
            return;
        }

        let id = self.next_uid();
        let title_str = normalize_notification_text(&title.into());
        let body_str = normalize_notification_text(&body.into());
        let timestamp = if self.config.notifications_clock_times {
            Local::now().format("%H:%M").to_string()
        } else {
            "now".to_string()
        };

        self.notifications.insert(
            0,
            NotificationItem {
                id,
                app: app_str.clone(),
                title: title_str.clone(),
                body: body_str.clone(),
                timestamp,
                kind,
                accent_color,
                activation: activation.clone(),
            },
        );
        if self.notifications.len() > 60 {
            self.notifications.truncate(60);
        }

        if self.config.mirror_notifications {
            let sub = if body_str.is_empty() {
                app_str.clone()
            } else {
                body_str
            };
            self.push_notice_with_color(title_str, sub, None, kind, accent_color);
            if let Some(ref mut notice) = self.active_notice {
                notice.app_name = Some(app_str);
                notice.activation = activation;
            }
        }
        self.dirty_island = true;
    }

    /// Expire active notice if its deadline passed. Returns `true` if cleared.
    pub fn expire_notice_if_needed(&mut self) -> bool {
        if let Some(ref notice) = self.active_notice {
            if Instant::now() >= notice.expires_at {
                self.active_notice = None;
                self.dirty_island = true;
                return true;
            }
        }
        false
    }

    /// Add a newly copied clipboard entry with deduplication and color detection.
    pub fn add_clipboard_item(&mut self, text: String, is_file_list: bool) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let now_epoch = chrono::Utc::now().timestamp();
        let now_label = Local::now().format("%H:%M").to_string();
        if let Some(existing_idx) = self
            .clipboard
            .iter()
            .position(|c| c.image_png.is_none() && c.text == text)
        {
            if let Some(existing) = self.clipboard.get_mut(existing_idx) {
                existing.updated_epoch_sec = now_epoch;
                existing.timestamp = now_label;
            }
            if existing_idx == 0 {
                self.dirty_island = true;
                return;
            }
            let item = self.clipboard.remove(existing_idx);
            self.clipboard.insert(0, item);
            self.dirty_island = true;
            return;
        }

        let preview: String = trimmed
            .lines()
            .next()
            .unwrap_or(trimmed)
            .chars()
            .take(80)
            .collect();

        let color_hex = detect_hex_color(trimmed);
        let id = self.next_uid();

        self.clipboard.insert(
            0,
            ClipboardItem {
                id,
                text,
                preview,
                timestamp: now_label,
                updated_epoch_sec: now_epoch,
                pinned: false,
                color_hex,
                is_file_list,
                image_thumb_rgba: None,
                image_png: None,
                image_dims: None,
            },
        );

        self.trim_clipboard();
        self.dirty_island = true;
    }

    /// Add a newly copied clipboard image entry with PNG deduplication.
    pub fn add_clipboard_image(
        &mut self,
        dims: (u32, u32),
        thumb_rgba: (u32, u32, Vec<u8>),
        png_bytes: Vec<u8>,
    ) {
        if dims.0 == 0 || dims.1 == 0 || png_bytes.is_empty() {
            return;
        }
        let now_epoch = chrono::Utc::now().timestamp();
        let now_label = Local::now().format("%H:%M").to_string();
        if let Some(existing_idx) = self
            .clipboard
            .iter()
            .position(|c| c.image_png.as_deref() == Some(png_bytes.as_slice()))
        {
            if let Some(existing) = self.clipboard.get_mut(existing_idx) {
                existing.updated_epoch_sec = now_epoch;
                existing.timestamp = now_label;
            }
            if existing_idx == 0 {
                self.dirty_island = true;
                return;
            }
            let item = self.clipboard.remove(existing_idx);
            self.clipboard.insert(0, item);
            self.dirty_island = true;
            return;
        }

        let id = self.next_uid();
        let preview = format!("Image · {}×{}", dims.0, dims.1);

        self.clipboard.insert(
            0,
            ClipboardItem {
                id,
                text: String::new(),
                preview,
                timestamp: now_label,
                updated_epoch_sec: now_epoch,
                pinned: false,
                color_hex: None,
                is_file_list: false,
                image_thumb_rgba: Some(thumb_rgba),
                image_png: Some(png_bytes),
                image_dims: Some(dims),
            },
        );

        self.trim_clipboard();
        self.dirty_island = true;
    }

    /// Promote the clipboard item at `idx` to index 0 (active / latest ready for paste)
    /// and refresh its timestamp. Returns the promoted clone if `idx` is valid.
    pub fn promote_clipboard_item(&mut self, idx: usize) -> Option<ClipboardItem> {
        if idx >= self.clipboard.len() {
            return None;
        }
        let mut item = if idx == 0 {
            self.clipboard[0].clone()
        } else {
            self.clipboard.remove(idx)
        };
        item.updated_epoch_sec = chrono::Utc::now().timestamp();
        item.timestamp = Local::now().format("%H:%M").to_string();
        if idx == 0 {
            self.clipboard[0] = item.clone();
        } else {
            self.clipboard.insert(0, item.clone());
        }
        self.dirty_island = true;
        Some(item)
    }

    fn trim_clipboard(&mut self) {
        let max_items = self.config.clipboard_max_items.max(10);
        while self.clipboard.len() > max_items {
            if let Some(pos) = self.clipboard.iter().rposition(|c| !c.pinned) {
                self.clipboard.remove(pos);
            } else {
                break;
            }
        }
    }

    /// Add a file or folder path to the Files shelf.
    pub fn add_shelf_file(&mut self, path: impl Into<String>) {
        let path_str = path.into();
        if self.shelf_files.iter().any(|f| f.path.eq_ignore_ascii_case(&path_str)) {
            return;
        }
        let p = Path::new(&path_str);
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path_str.clone());
        let (size_bytes, is_dir) = std::fs::metadata(p)
            .map(|m| (m.len(), m.is_dir()))
            .unwrap_or((0, false));

        self.shelf_files.insert(
            0,
            ShelfFile {
                path: path_str,
                name,
                size_bytes,
                is_dir,
            },
        );
        if self.shelf_files.len() > 32 {
            self.shelf_files.truncate(32);
        }
        self.dirty_island = true;
    }

    pub fn remove_shelf_file(&mut self, idx: usize) {
        if idx < self.shelf_files.len() {
            self.shelf_files.remove(idx);
            self.dirty_island = true;
        }
    }

    /// Insert or update an AI Agent live session by `source`, keeping the most recently
    /// active session at index `0`.
    pub fn upsert_agent_session(
        &mut self,
        source: String,
        status: String,
        detail: String,
        last_event: String,
        needs_attention: bool,
    ) {
        let now = Instant::now();
        if let Some(pos) = self
            .agents
            .iter()
            .position(|a| a.source.eq_ignore_ascii_case(&source))
        {
            let mut existing = self.agents.remove(pos);
            existing.status = status.clone();
            existing.detail = detail.clone();
            existing.last_event = last_event;
            existing.updated_at = now;
            existing.needs_attention = needs_attention;
            self.agents.insert(0, existing);
        } else {
            self.agents.insert(
                0,
                AgentSession {
                    source: source.clone(),
                    status: status.clone(),
                    detail: detail.clone(),
                    last_event,
                    updated_at: now,
                    needs_attention,
                },
            );
        }

        if self.config.ai_notify_on_finish
            && (needs_attention
                || status.eq_ignore_ascii_case("finished")
                || status.eq_ignore_ascii_case("done")
                || status.eq_ignore_ascii_case("waiting"))
        {
            let sub = if detail.is_empty() { status } else { detail };
            self.push_notice(format!("Agent: {source}"), sub, None, NoticeKind::Agent);
            if let Some(ref mut n) = self.active_notice {
                n.app_name = Some(source);
            }
        }
        self.dirty_island = true;
        self.dirty_taskbar = true;
    }
}

fn detect_hex_color(s: &str) -> Option<String> {
    if s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(s.to_uppercase());
    }
    if s.len() == 4 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        let mut chars = s[1..].chars();
        let r = chars.next()?;
        let g = chars.next()?;
        let b = chars.next()?;
        return Some(format!("#{r}{r}{g}{g}{b}{b}").to_uppercase());
    }
    None
}

/// Clean notification text for the compact Island banner:
/// keeps intentional line breaks, collapses runaway whitespace, turns interior
/// dot runs into a single ellipsis, and drops trailing filler dots so the banner
/// never renders as `joc-ul........`.
fn normalize_notification_text(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len().min(340));
    let mut chars = normalized.chars().peekable();
    let mut pending_space = false;
    let mut newlines = 0usize;
    while let Some(c) = chars.next() {
        match c {
            '\n' => {
                while out.ends_with(' ') {
                    out.pop();
                }
                newlines += 1;
                if newlines <= 2 {
                    out.push('\n');
                }
                pending_space = false;
            }
            '.' | '…' => {
                let was_ellipsis = c == '…';
                let mut count = 1usize;
                while matches!(chars.peek(), Some('.') | Some('…')) {
                    chars.next();
                    count += 1;
                }
                let trailing =
                    chars.peek().is_none() || chars.peek().is_some_and(|n| n.is_whitespace());
                if trailing {
                    // A normal sentence period stays; filler runs (".....") are dropped
                    // because the banner adds its own single ellipsis when clipped.
                    if !was_ellipsis && count == 1 {
                        out.push('.');
                    }
                } else if was_ellipsis || count >= 2 {
                    out.push('…');
                } else {
                    out.push('.');
                }
                newlines = 0;
                pending_space = false;
            }
            _ if c.is_whitespace() => {
                if !out.ends_with(' ') && !out.ends_with('\n') {
                    pending_space = true;
                }
            }
            _ => {
                if pending_space && !out.is_empty() && !out.ends_with('\n') {
                    out.push(' ');
                }
                pending_space = false;
                out.push(c);
                newlines = 0;
            }
        }
    }
    while out.ends_with(' ') || out.ends_with('\n') {
        out.pop();
    }
    if out.chars().count() > 320 {
        out = out.chars().take(320).collect();
        while out.ends_with(' ') {
            out.pop();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::normalize_notification_text;

    #[test]
    fn normalizes_chat_previews_and_dot_runs() {
        assert_eq!(normalize_notification_text("joc-ul....."), "joc-ul");
        assert_eq!(normalize_notification_text("a...b"), "a…b");
        assert_eq!(normalize_notification_text("line1\r\nline2"), "line1\nline2");
        assert_eq!(normalize_notification_text("too    many   spaces"), "too many spaces");
        assert_eq!(normalize_notification_text("end…"), "end");
    }
}