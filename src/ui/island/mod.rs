use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::Write;
use std::mem::size_of;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Once;
use std::time::{Duration, Instant};

use chrono::Local;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SendInput, SetCapture, SetFocus, TrackMouseEvent, INPUT, INPUT_0,
    INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, TME_LEAVE, TRACKMOUSEEVENT,
    VIRTUAL_KEY, VK_CONTROL,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BringWindowToTop, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, FindWindowW, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, LoadCursorW,
    PostMessageW, RegisterClassExW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TrackPopupMenu, EVENT_OBJECT_REORDER, EVENT_SYSTEM_FOREGROUND, GWLP_USERDATA,
    GWL_EXSTYLE, GW_HWNDPREV, HTCLIENT, HTTRANSPARENT, HWND_TOPMOST, IDC_ARROW, MA_ACTIVATE,
    MA_NOACTIVATE, MF_SEPARATOR, MF_STRING, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WINDOWPOS, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WM_APP, WM_CAPTURECHANGED, WM_CHAR, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_DROPFILES,
    WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCHITTEST, WM_NULL, WM_RBUTTONDOWN, WM_WINDOWPOSCHANGED,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::config::{
    canonical_app_key, AnimationSpeed, AppConfig, IslandAlignment, IslandShape,
    MusicBackgroundStyle, MusicProgressStyle, RestingMode, SurfaceStyle, TaskbarLayout,
    TaskbarPosition,
};
use crate::services::{
    ai_agents, brightness, clipboard, clipboard_smart, downloads, files_shelf, git_context,
    notifications, pet, quick_tools, scratchpad, snippets, system_monitor, vpn,
    window_snap::{self, SnapLayout},
    wpn_activate,
};
use crate::state::{
    ActiveNotice, AgentSession, AppState, AudioCommand, AudioState, ClipboardItem, DownloadItem,
    IslandTab, MediaCommand, MediaState, NoticeKind, NotificationActivation, NotificationItem,
    PetState, ScratchpadState, SharedState, ShelfFile, SystemStats, TimerMode, TimerState,
    VpnEntry,
};
use crate::theme::{Rgba, SpringVal, SurfacePalette};
use crate::ui::icons::IconId;
use crate::win32::d2d::{extract_album_palette, extract_dominant_color, D2dEngine, LayeredSurface};
use crate::win32::dpi::{cursor_pos, MonitorRect, MonitorTarget};
use crate::win32::hotkeys::cycle_taskbar_position;
use crate::win32::set_capture_exclusion;

pub mod surface;
pub mod tabs_primary;
pub mod tabs_secondary;
use surface::{draw_stealth_trigger, render_island_surface};

static REGISTER_ISLAND_CLASS: Once = Once::new();
static ISLAND_HWND_GLOBAL: AtomicIsize = AtomicIsize::new(0);
static SHELL_TRAY_HWND_GLOBAL: AtomicIsize = AtomicIsize::new(0);
const WM_APP_FG_SWITCH: u32 = WM_APP + 201;
const WM_MOUSEHWHEEL_MSG: u32 = 0x020E;

fn diag_log(event: &str) {
    let flag = std::env::temp_dir().join("win11notch_diag.flag");
    if !flag.exists() {
        return;
    }
    let log_path = std::env::temp_dir().join("win11notch_events.log");
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path) {
        let _ = writeln!(f, "[{}] {}", Local::now().format("%H:%M:%S%.3f"), event);
    }
}

unsafe extern "system" fn fg_win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    fg_hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    let raw = ISLAND_HWND_GLOBAL.load(Ordering::Relaxed);
    if raw == 0 {
        return;
    }
    let island_hwnd = HWND(raw as *mut std::ffi::c_void);
    if IsWindowVisible(island_hwnd).as_bool() {
        let _ = SetWindowPos(
            island_hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
    }
    let _ = PostMessageW(
        island_hwnd,
        WM_APP_FG_SWITCH,
        WPARAM(fg_hwnd.0 as usize),
        LPARAM(0),
    );
}

unsafe extern "system" fn tray_win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _id_event_thread: u32,
    _dwms_event_time: u32,
) {
    let raw_isl = ISLAND_HWND_GLOBAL.load(Ordering::Relaxed);
    let raw_tray = SHELL_TRAY_HWND_GLOBAL.load(Ordering::Relaxed);
    if raw_isl == 0 || raw_tray == 0 {
        return;
    }
    let island_hwnd = HWND(raw_isl as *mut std::ffi::c_void);
    let tray_hwnd = HWND(raw_tray as *mut std::ffi::c_void);
    if !IsWindowVisible(island_hwnd).as_bool() {
        return;
    }
    // Only re-assert if native Shell_TrayWnd actually sits above IslandWindow in Z-order
    let mut cur = GetWindow(island_hwnd, GW_HWNDPREV).unwrap_or_default();
    let mut guard = 0;
    while !cur.0.is_null() && guard < 24 {
        guard += 1;
        if cur == tray_hwnd {
            let _ = SetWindowPos(
                island_hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
            diag_log("tray_reorder_hook -> reassert_topmost");
            break;
        }
        cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
    }
}

fn ensure_window_class(hinstance: HINSTANCE) {
    REGISTER_ISLAND_CLASS.call_once(|| unsafe {
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(island_wnd_proc),
            hInstance: hinstance,
            hCursor: cursor,
            lpszClassName: w!("NotchMonard_IslandWindow"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SysSubTab {
    Overview,
    Processes,
    Ports,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ClipboardFilter {
    All,
    Text,
    Images,
    Files,
}

impl ClipboardFilter {
    pub(super) const ALL: &'static [ClipboardFilter] = &[
        ClipboardFilter::All,
        ClipboardFilter::Text,
        ClipboardFilter::Images,
        ClipboardFilter::Files,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            ClipboardFilter::All => "All",
            ClipboardFilter::Text => "Text",
            ClipboardFilter::Images => "Images",
            ClipboardFilter::Files => "Files",
        }
    }

    pub(super) fn matches(self, item: &ClipboardItem) -> bool {
        match self {
            ClipboardFilter::All => true,
            ClipboardFilter::Text => item.image_png.is_none() && !item.is_file_list,
            ClipboardFilter::Images => item.image_png.is_some(),
            ClipboardFilter::Files => item.is_file_list,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum DragTarget {
    MediaSeek { x: f32, w: f32 },
    MasterVolume { x: f32, w: f32 },
    VerticalMasterVolume { y: f32, h: f32 },
    VerticalBrightness { monitor_idx: usize, y: f32, h: f32 },
    SessionVolume { pid: u32, x: f32, w: f32 },
}

#[derive(Debug, Clone)]
pub(super) enum HitAction {
    ExpandIsland,
    InteractPet,
    DismissNotice,
    SelectTab(IslandTab),
    /// Collapsed Live Activity tapped: open the Island on that tab.
    ExpandToTab(IslandTab),
    OpenSettings,
    CycleSurface,
    // Music
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    MediaSeekBar,
    MasterVolumeBar,
    VerticalMasterVolumeBar,
    VerticalBrightnessBar(usize),
    ToggleMasterMute,
    ToggleLyrics,
    ToggleMusicBackground,
    SetPowerPlan(u8),
    // Controls / Tools
    ToggleKeepAwake,
    TriggerSnip,
    PickColor,
    ToggleDarkMode,
    ToggleMicMute,
    ToggleVpn(String),
    OpenVpnSettings,
    EmptyRecycleBin,
    LockScreen,
    ToggleDnd,
    TriggerScreenRecord,
    ToggleHotspot,
    SnapWindow(SnapLayout),
    // Notifications
    OpenNotification {
        app: String,
        title: String,
        activation: Option<NotificationActivation>,
    },
    DismissNotification(u64),
    ClearAllNotifications,
    SetNotifAppFilter(Option<String>),
    ToggleNotifViewMode,
    // Files
    OpenShelfFile(usize),
    RevealShelfFile(usize),
    RemoveShelfFile(usize),
    CopyShelfFilePath(usize),
    ZipShelfFile(usize),
    SendShelfFileToPhone(usize),
    ToggleSendToPhoneQr,
    CopySendToPhoneUrl,
    ClearShelfFiles,
    // Clipboard
    CopyClipboardItem(usize),
    TogglePinClipboard(usize),
    ClearClipboard,
    SetClipboardFilter(ClipboardFilter),
    ToggleClipboardViewMode,
    FocusClipboardSearch,
    ClearClipboardSearch,
    // Timer
    TimerSetMode(TimerMode),
    TimerToggle,
    TimerReset,
    TimerPreset(u32),
    ToggleEyeCare,
    // System
    SysSelectSubTab(SysSubTab),
    KillProcess(u32),
    OpenLocalPort(u16),
    // Scratchpad & Snippets Vault
    SetNotesMode(bool),
    SelectScratchTab(usize),
    AddScratchTab,
    ScratchPasteClip,
    ScratchCopy,
    ScratchClear,
    ScratchSave,
    CopySnippet(u64),
    AddSnippetFromClip,
    DeleteSnippet(u64),
    /// Bring the live call's window (or its app) forward.
    FocusCall {
        window: isize,
        pid: u32,
        exe_path: String,
    },
    // Agents
    FocusAgent {
        source: String,
        detail: String,
    },
    ClearAgents,
    ClearFinishedAgents,
    AgentCopyContext {
        source: String,
        status: String,
        last_event: String,
        detail: String,
    },
    AgentOpenTerminal(String),
    AgentOpenEditor(String),
    OpenAgentSettings,
    // Mixer
    SessionVolumeBar(u32),
    ToggleSessionMute(u32),
    MixerPage(i32),
    // Downloads
    OpenDownload(usize),
    RevealDownload(usize),
    OpenDownloadsFolder,
    // Tools
    ToggleTaskbarPosition,
    ToggleGamerOverlay,
    ToggleShape,
}

#[derive(Debug, Clone)]
pub(super) struct HitRegion {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) action: HitAction,
}

impl HitRegion {
    fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Clone, Copy)]
pub(super) struct Spring1 {
    pos: f32,
    vel: f32,
}

impl Spring1 {
    const fn new(pos: f32) -> Self {
        Self { pos, vel: 0.0 }
    }

    fn step(&mut self, target: f32, dt: f32) -> bool {
        self.step_with(target, dt, 600.0, 36.0)
    }

    fn step_with(&mut self, target: f32, dt: f32, k: f32, c: f32) -> bool {
        let dt = dt.clamp(0.001, 0.033);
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

pub(super) struct LocalUiView<'a> {
    pub(super) sys_sub_tab: SysSubTab,
    pub(super) show_qr: bool,
    pub(super) qr_matrix: Option<&'a [Vec<bool>]>,
    pub(super) notif_scroll_y: f32,
    pub(super) notif_max_scroll_y: &'a Cell<f32>,
    pub(super) notif_app_filter: Option<&'a str>,
    pub(super) files_offset: usize,
    pub(super) clip_scroll_y: f32,
    pub(super) clip_max_scroll_y: &'a Cell<f32>,
    pub(super) clip_filter: ClipboardFilter,
    pub(super) clip_search_focused: bool,
    pub(super) notes_view_snippets: bool,
    pub(super) snippets: &'a [snippets::Snippet],
    pub(super) snippets_offset: usize,
    pub(super) sys_offset: usize,
    pub(super) agents_offset: usize,
    pub(super) mixer_offset: usize,
    pub(super) downloads_offset: usize,
    pub(super) vpn_offset: usize,
    pub(super) pulse_phase: f32,
    pub(super) dominant_glow: Option<Rgba>,
    pub(super) album_palette: Option<[Rgba; 4]>,
    pub(super) show_lyrics: bool,
    pub(super) lyric_scroll_pos: f32,
    pub(super) tab_t: f32,
    pub(super) tab_pill_x: f32,
    pub(super) openness: f32,
    pub(super) stealth_mode: bool,
    pub(super) notif_banner_hovered: bool,
}

pub(super) struct RenderSnapshot {
    pub(super) config: AppConfig,
    pub(super) active_tab: IslandTab,
    pub(super) media: MediaState,
    pub(super) audio: AudioState,
    pub(super) stats: SystemStats,
    pub(super) clipboard: Vec<ClipboardItem>,
    pub(super) shelf_files: Vec<ShelfFile>,
    pub(super) downloads: Vec<DownloadItem>,
    pub(super) notifications: Vec<NotificationItem>,
    pub(super) active_notice: Option<ActiveNotice>,
    pub(super) timer: TimerState,
    pub(super) scratchpad: ScratchpadState,
    pub(super) agents: Vec<AgentSession>,
    pub(super) pet: PetState,
    pub(super) send_to_phone_url: Option<String>,
    pub(super) color_picker_result: Option<String>,
    pub(super) keep_awake_active: bool,
    pub(super) dnd_active: bool,
    pub(super) upcoming_meeting: Option<(String, i64)>,
    pub(super) focus_sessions_today: u32,
    pub(super) focus_minutes_today: u32,
    pub(super) eye_care_elapsed_sec: u32,
    pub(super) eye_care_break_remaining_sec: u32,
    pub(super) clipboard_search: String,
    pub(super) vpn_entries: Vec<VpnEntry>,
    pub(super) privacy: crate::state::PrivacyState,
    pub(super) fullscreen_detected: bool,
    pub(super) maximized_detected: bool,
}

impl RenderSnapshot {
    pub(super) fn from_shared(s: &SharedState, monitor_key: i64) -> Self {
        let mon_st = s.monitor_state(monitor_key);
        Self {
            config: s.config.clone(),
            active_tab: s.active_tab,
            media: s.media.clone(),
            audio: s.audio.clone(),
            stats: s.stats.clone(),
            clipboard: s.clipboard.clone(),
            shelf_files: s.shelf_files.clone(),
            downloads: s.downloads.clone(),
            notifications: s.notifications.clone(),
            active_notice: s.active_notice.clone(),
            timer: s.timer.clone(),
            scratchpad: s.scratchpad.clone(),
            agents: s.agents.clone(),
            pet: s.pet.clone(),
            send_to_phone_url: s.send_to_phone_url.clone(),
            color_picker_result: s.color_picker_result.clone(),
            keep_awake_active: s.keep_awake_active,
            dnd_active: s.dnd_active,
            upcoming_meeting: s.upcoming_meeting.clone(),
            focus_sessions_today: s.focus_sessions_today,
            focus_minutes_today: s.focus_minutes_today,
            eye_care_elapsed_sec: s.eye_care_elapsed_sec,
            eye_care_break_remaining_sec: s.eye_care_break_remaining_sec,
            clipboard_search: s.clipboard_search.clone(),
            vpn_entries: s.vpn_entries.clone(),
            privacy: s.privacy.clone(),
            fullscreen_detected: mon_st.fullscreen,
            maximized_detected: mon_st.maximized,
        }
    }
}

const STEALTH_SWITCH_OPENNESS: f32 = 0.08;

#[inline]
pub(super) fn is_force_stealth(cfg: &AppConfig, fullscreen: bool, maximized: bool) -> bool {
    let top_attached = cfg.taskbar_enabled && cfg.taskbar_position == TaskbarPosition::Top;
    let hide_policy = if top_attached {
        cfg.hide_in_fullscreen_attached
    } else {
        cfg.hide_in_fullscreen
    };
    hide_policy && (fullscreen || maximized)
}

/// `Hidden until hover` is a desktop-only policy: it applies only while the
/// Win11Notch Taskbar module is disabled. In fullscreen/maximized apps it
/// collapses the notch into the same mini stealth pill as the explicit
/// fullscreen hiding switches, so it can never pop a full island over a game.
#[inline]
pub(super) fn hover_hide_active(cfg: &AppConfig) -> bool {
    cfg.hidden_until_hover && !cfg.taskbar_enabled
}

#[inline]
fn should_stealth_collapse(
    cfg: &AppConfig,
    fullscreen: bool,
    maximized: bool,
    expanded: bool,
    has_live_pill: bool,
) -> bool {
    if expanded {
        return false;
    }
    if is_force_stealth(cfg, fullscreen, maximized) {
        return true;
    }
    if hover_hide_active(cfg) {
        if fullscreen || maximized {
            // Same mini-pill representation as the fullscreen switches: the two
            // options cooperate instead of fighting over the notch state.
            return true;
        }
        return !has_live_pill;
    }
    false
}

struct IslandInner {
    hwnd: HWND,
    state: AppState,
    engine: Rc<D2dEngine>,
    surface: LayeredSurface,

    // Spring animation values (in physical pixels for w/h, normalized 0..1 for openness)
    openness: SpringVal,
    cur_w: SpringVal,
    cur_h: SpringVal,
    springs_initialized: bool,

    // Window screen geometry (physical pixels)
    win_x: i32,
    win_y: i32,
    win_w: u32,
    win_h: u32,
    body_local_x: f32,
    body_local_y: f32,
    body_local_w: f32,
    body_local_h: f32,

    // Cached monitor geometry (refreshed on WM_DISPLAYCHANGE / WM_DPICHANGED or every ~2s)
    monitor_target: MonitorTarget,
    cached_mon: MonitorRect,
    mon_cached_at: Instant,

    // Cached dominant album-art color & 4-quadrant palette per track/thumbnail
    cached_art_key: Option<(String, String, usize, u64)>,
    cached_art_color: Option<Rgba>,
    cached_art_palette: Option<[Rgba; 4]>,

    // Visibility & interaction timers
    visible: bool,
    expanded: bool,
    pinned_open: bool,
    /// Tab shown by this particular display's notch (independent per monitor).
    local_tab: IslandTab,
    hover_open_timer: f32,
    hover_close_timer: f32,
    notif_banner_hovered: bool,
    /// A call app holds the microphone (live call pill).
    call_active: bool,
    tracking_mouse: bool,
    hover_pos: Option<(f32, f32)>,
    dragging: Option<DragTarget>,

    // Hit regions rebuilt on every render
    hit_regions: Vec<HitRegion>,
    /// Island body on screen `[x, y, w, h]` from the last frame.
    last_body_screen: [f32; 4],
    /// While set, the body rect is published as `settings_drop_origin` so the
    /// Settings water-drop stays attached to the notch as the Island collapses.
    drop_feed_until: Option<Instant>,

    // Local UI state for tabs
    sys_sub_tab: SysSubTab,
    show_qr: bool,
    show_lyrics: bool,
    qr_cache: Option<(String, Vec<Vec<bool>>)>,
    notif_scroll_y: f32,
    notif_max_scroll_y: Cell<f32>,
    notif_app_filter: Option<String>,
    files_offset: usize,
    /// Vertical pixel scroll of the Clipboard grid, its glide target (wheel input
    /// only moves the target; `step_tick` eases toward it) and the renderer's max.
    clip_scroll_y: f32,
    clip_scroll_target: Option<f32>,
    /// Wheel target the notifications list glides toward.
    notif_scroll_target: Option<f32>,
    /// Wheel accumulator for index-based lists (Files, Mixer, Downloads, ...):
    /// touchpad micro-deltas add up to one row per full notch instead of
    /// one row per message.
    list_wheel_accum: f32,
    list_wheel_at: Option<Instant>,
    clip_max_scroll_y: Cell<f32>,
    clip_filter: ClipboardFilter,
    clip_search_focused: bool,
    notes_view_snippets: bool,
    snippets_cache: Vec<snippets::Snippet>,
    snippets_loaded: bool,
    snippets_offset: usize,
    sys_offset: usize,
    agents_offset: usize,
    mixer_offset: usize,
    downloads_offset: usize,
    vpn_offset: usize,
    scroll_accum: i32,
    hscroll_accum: i32,
    hscroll_at: Option<Instant>,
    last_tab_scroll_at: Option<Instant>,

    // Idle-CPU throttling & change tracking
    local_dirty: bool,
    needs_topmost_reassert: bool,
    in_topmost_reassert: bool,
    last_topmost_at: Instant,
    fg_watch_until: Option<Instant>,
    last_unmovable_upper: (isize, Instant),
    last_capture_excluded: bool,
    last_clock_label: String,
    pet_accum: f32,
    pulse_phase: f32,
    pulse_accum: f32,

    // Snapshot cache & smooth tab / lyrics transition state
    snap_cache: Option<Rc<RenderSnapshot>>,
    tab_t: f32,
    last_tab: Option<IslandTab>,
    tab_pill_x: Spring1,
    lyric_scroll: Spring1,
    lyric_track_key: String,

    // Animation frame timing (throttled to 1s via OutputDebugStringW)
    last_frame_at: Option<Instant>,
    perf_last_log: Instant,
    perf_frames: u32,
    perf_draw_sum_ms: f32,
    perf_present_sum_ms: f32,
    perf_dt_sum_ms: f32,
}

/// Native Direct2D Dynamic Island / MacBook Notch floating overlay window.
pub struct IslandWindow {
    hwnd: HWND,
    inner: Rc<RefCell<IslandInner>>,
    raw_userdata: *const RefCell<IslandInner>,
    fg_hook: HWINEVENTHOOK,
    tray_hook: HWINEVENTHOOK,
}

impl IslandWindow {
    pub fn create(state: AppState, engine: Rc<D2dEngine>) -> windows::core::Result<Self> {
        Self::create_on(state, engine, MonitorTarget::Primary)
    }

    /// Create an Island bound to a specific display (primary, secondary, or the
    /// display under the cursor for single-instance "Focused" mode).
    pub fn create_on(
        state: AppState,
        engine: Rc<D2dEngine>,
        target: MonitorTarget,
    ) -> windows::core::Result<Self> {
        let hmod = unsafe { GetModuleHandleW(None)? };
        let hinst = HINSTANCE(hmod.0);
        ensure_window_class(hinst);
        let initial_mon = target.resolve();

        let ex_style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                w!("NotchMonard_IslandWindow"),
                w!("NotchMonard Dynamic Island"),
                WS_POPUP,
                0,
                0,
                220,
                54,
                None,
                None,
                hinst,
                None,
            )?
        };

        unsafe {
            DragAcceptFiles(hwnd, BOOL(1));
        }

        let initial_exclude = state
            .lock()
            .map(|s| s.config.hide_from_capture)
            .unwrap_or(false);
        let initial_tab = state
            .lock()
            .map(|s| s.active_tab)
            .unwrap_or(IslandTab::Music);
        set_capture_exclusion(hwnd, initial_exclude);

        let mut surface = LayeredSurface::new(&engine, 220, 54)?;
        let sc = initial_mon.scale();
        let _ = surface.reserve((900.0 * sc).ceil() as u32, (440.0 * sc).ceil() as u32);

        let inner = Rc::new(RefCell::new(IslandInner {
            hwnd,
            state,
            engine,
            surface,
            openness: SpringVal::new(0.0),
            cur_w: SpringVal::new(190.0),
            cur_h: SpringVal::new(34.0),
            springs_initialized: false,
            win_x: 0,
            win_y: 0,
            win_w: 220,
            win_h: 54,
            body_local_x: 14.0,
            body_local_y: 8.0,
            body_local_w: 190.0,
            body_local_h: 34.0,
            monitor_target: target,
            cached_mon: initial_mon,
            mon_cached_at: Instant::now(),
            cached_art_key: None,
            cached_art_color: None,
            cached_art_palette: None,
            visible: false,
            expanded: false,
            pinned_open: false,
            local_tab: initial_tab,
            hover_open_timer: 0.0,
            hover_close_timer: 0.0,
            notif_banner_hovered: false,
            call_active: false,
            tracking_mouse: false,
            hover_pos: None,
            dragging: None,
            hit_regions: Vec::with_capacity(64),
            last_body_screen: [0.0; 4],
            drop_feed_until: None,
            sys_sub_tab: SysSubTab::Overview,
            show_qr: false,
            show_lyrics: false,
            qr_cache: None,
            notif_scroll_y: 0.0,
            notif_max_scroll_y: Cell::new(0.0),
            notif_app_filter: None,
            files_offset: 0,
            clip_scroll_y: 0.0,
            clip_scroll_target: None,
            notif_scroll_target: None,
            list_wheel_accum: 0.0,
            list_wheel_at: None,
            clip_max_scroll_y: Cell::new(0.0),
            clip_filter: ClipboardFilter::All,
            clip_search_focused: false,
            notes_view_snippets: false,
            snippets_cache: Vec::new(),
            snippets_loaded: false,
            snippets_offset: 0,
            sys_offset: 0,
            agents_offset: 0,
            mixer_offset: 0,
            downloads_offset: 0,
            vpn_offset: 0,
            scroll_accum: 0,
            hscroll_accum: 0,
            hscroll_at: None,
            last_tab_scroll_at: None,
            local_dirty: true,
            needs_topmost_reassert: true,
            in_topmost_reassert: false,
            last_topmost_at: Instant::now(),
            fg_watch_until: None,
            last_unmovable_upper: (0, Instant::now()),
            last_capture_excluded: initial_exclude,
            last_clock_label: String::new(),
            pet_accum: 0.0,
            pulse_phase: 0.0,
            pulse_accum: 0.0,
            snap_cache: None,
            tab_t: 1.0,
            last_tab: None,
            tab_pill_x: Spring1::new(0.0),
            lyric_scroll: Spring1::new(0.0),
            lyric_track_key: String::new(),
            last_frame_at: None,
            perf_last_log: Instant::now(),
            perf_frames: 0,
            perf_draw_sum_ms: 0.0,
            perf_present_sum_ms: 0.0,
            perf_dt_sum_ms: 0.0,
        }));

        let raw_userdata = Rc::into_raw(Rc::clone(&inner));
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_userdata as isize);
        }
        ISLAND_HWND_GLOBAL
            .compare_exchange(0, hwnd.0 as isize, Ordering::Relaxed, Ordering::Relaxed)
            .ok();
        let fg_hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(fg_win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        let mut tray_hook = HWINEVENTHOOK::default();
        unsafe {
            if let Ok(tray_hwnd) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
                if !tray_hwnd.0.is_null() {
                    SHELL_TRAY_HWND_GLOBAL
                        .compare_exchange(
                            0,
                            tray_hwnd.0 as isize,
                            Ordering::Relaxed,
                            Ordering::Relaxed,
                        )
                        .ok();
                    let mut tray_pid = 0u32;
                    let tray_tid = GetWindowThreadProcessId(tray_hwnd, Some(&mut tray_pid));
                    if tray_pid != 0 && tray_tid != 0 {
                        tray_hook = SetWinEventHook(
                            EVENT_OBJECT_REORDER,
                            EVENT_OBJECT_REORDER,
                            None,
                            Some(tray_win_event_proc),
                            tray_pid,
                            tray_tid,
                            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                        );
                    }
                }
            }
        }

        let mut win = Self {
            hwnd,
            inner,
            raw_userdata,
            fg_hook,
            tray_hook,
        };
        win.render_if_needed();
        Ok(win)
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn apply_capture_exclusion(&self, exclude: bool) {
        set_capture_exclusion(self.hwnd, exclude);
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.last_capture_excluded = exclude;
        }
    }

    pub fn toggle_expanded(&mut self) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            let next = !inner.expanded;
            inner.set_expanded(next, next);
        }
    }

    /// Retarget this Island to another display without recreating the window.
    pub fn set_monitor_target(&mut self, target: MonitorTarget) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            if inner.monitor_target != target {
                inner.monitor_target = target;
                inner.mon_cached_at = Instant::now() - Duration::from_secs(30);
                inner.local_dirty = true;
                inner.needs_topmost_reassert = true;
            }
        }
    }

    pub fn monitor_target(&self) -> MonitorTarget {
        self.inner
            .try_borrow()
            .map(|inner| inner.monitor_target)
            .unwrap_or(MonitorTarget::Primary)
    }

    /// Stable key of the display this Island instance currently lives on.
    pub fn monitor_key(&self) -> i64 {
        self.inner
            .try_borrow()
            .map(|inner| inner.monitor_key())
            .unwrap_or(0)
    }

    /// Return `true` if this display's Island window is currently visible.
    pub fn is_visible(&self) -> bool {
        self.inner.try_borrow().map(|i| i.visible).unwrap_or(false)
    }

    /// Return `true` while any Island spring, tab transition, or tooltip animation is actively running.
    pub fn is_animating(&self) -> bool {
        if let Ok(inner) = self.inner.try_borrow() {
            if !inner.visible {
                return false;
            }
            return !inner.openness.is_settled()
                || !inner.cur_w.is_settled_eps(0.25, 1.5)
                || !inner.cur_h.is_settled_eps(0.25, 1.5)
                || inner.tab_t < 1.0
                || inner.tab_pill_x.vel.abs() > 0.02
                || inner.lyric_scroll.vel.abs() > 0.01
                || inner.clip_scroll_target.is_some()
                || inner.notif_scroll_target.is_some();
        }
        false
    }

    /// Advance hover timers, spring physics, pet animation, and render only when needed.
    pub fn tick(&mut self, dt: f32) {
        let dt = dt.clamp(0.001, 0.1);
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.step_tick(dt);
        }
    }

    /// Render and present only when animating, visualizer/pet active, or dirty flag is set.
    pub fn render_if_needed(&mut self) {
        if let Ok(mut inner) = self.inner.try_borrow_mut() {
            inner.render_if_needed();
        }
    }
}

impl Drop for IslandWindow {
    fn drop(&mut self) {
        let owns_primary_global =
            ISLAND_HWND_GLOBAL.load(Ordering::Relaxed) == self.hwnd.0 as isize;
        if let Ok(inner) = self.inner.try_borrow() {
            let key = inner.monitor_key();
            if let Ok(mut s) = inner.state.lock() {
                s.clear_island_presence(key);
            }
        }
        if !self.tray_hook.0.is_null() {
            unsafe {
                let _ = UnhookWinEvent(self.tray_hook);
            }
            self.tray_hook = HWINEVENTHOOK::default();
        }
        if owns_primary_global {
            SHELL_TRAY_HWND_GLOBAL.store(0, Ordering::Relaxed);
        }
        if !self.fg_hook.0.is_null() {
            unsafe {
                let _ = UnhookWinEvent(self.fg_hook);
            }
            self.fg_hook = HWINEVENTHOOK::default();
        }
        if owns_primary_global {
            ISLAND_HWND_GLOBAL.store(0, Ordering::Relaxed);
        }
        if !self.hwnd.0.is_null() {
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
        if !self.raw_userdata.is_null() {
            unsafe {
                drop(Rc::from_raw(self.raw_userdata));
            }
            self.raw_userdata = std::ptr::null();
        }
    }
}

impl IslandInner {
    fn monitor_ttl(&self) -> f32 {
        match self.monitor_target {
            // Follow the cursor quickly in single-instance "Focused" mode.
            MonitorTarget::FollowCursor => 0.25,
            _ => 2.0,
        }
    }

    fn monitor(&mut self) -> MonitorRect {
        if self.mon_cached_at.elapsed().as_secs_f32() >= self.monitor_ttl() {
            // A temporarily missing display (driver reset) must not relocate the
            // island onto the primary display where it would overlap its twin.
            if let Some(mon) = self.monitor_target.resolve_existing() {
                self.cached_mon = mon;
            }
            self.mon_cached_at = Instant::now();
        }
        self.cached_mon
    }

    fn refresh_monitor(&mut self, force: bool) {
        if force || self.mon_cached_at.elapsed().as_secs_f32() >= self.monitor_ttl() {
            if let Some(mon) = self.monitor_target.resolve_existing() {
                self.cached_mon = mon;
            }
            self.mon_cached_at = Instant::now();
        }
    }

    fn album_colors_for(&mut self, media: &MediaState) -> Option<(Rgba, [Rgba; 4])> {
        if !media.has_session {
            return None;
        }
        let (w, h, rgba) = media.thumbnail_rgba.as_ref()?;
        if rgba.is_empty() {
            return None;
        }
        // Fast sample fingerprint so we never recompute dominant color every frame
        let len = rgba.len();
        let mut sig = len as u64;
        for &idx in &[
            0usize,
            len / 4,
            len / 2,
            (len * 3) / 4,
            len.saturating_sub(4),
        ] {
            if idx + 3 < len {
                let word =
                    u32::from_le_bytes([rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]);
                sig = sig.rotate_left(13) ^ (word as u64);
            }
        }
        let key = (media.title.clone(), media.artist.clone(), len, sig);
        if self.cached_art_key.as_ref() == Some(&key) {
            if let (Some(col), Some(pal)) = (self.cached_art_color, self.cached_art_palette) {
                return Some((col, pal));
            }
        }
        let col = extract_dominant_color(rgba);
        let pal = extract_album_palette(*w, *h, rgba);
        self.cached_art_key = Some(key);
        self.cached_art_color = Some(col);
        self.cached_art_palette = Some(pal);
        Some((col, pal))
    }

    fn reassert_topmost(&mut self, reason: &str) {
        if self.in_topmost_reassert || !self.visible {
            return;
        }
        self.in_topmost_reassert = true;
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
        self.in_topmost_reassert = false;
        self.needs_topmost_reassert = false;
        self.last_topmost_at = Instant::now();
        diag_log(&format!("reassert_topmost reason={reason}"));
    }

    /// Return the first visible window above `self.hwnd` in Z-order whose screen rectangle
    /// overlaps our Island/Notch bounds (ignoring our own Start Menu / Settings / Color Picker popups).
    fn first_occluding_upper_window(&self) -> Option<(HWND, String)> {
        let il = self.win_x;
        let it = self.win_y;
        let ir = self.win_x + self.win_w as i32;
        let ib = self.win_y + self.win_h as i32;
        if ir <= il || ib <= it {
            return None;
        }
        let mut cur = unsafe { GetWindow(self.hwnd, GW_HWNDPREV).unwrap_or_default() };
        let mut guard = 0;
        let mut cls_buf = [0u16; 96];
        while !cur.0.is_null() && guard < 48 {
            guard += 1;
            if unsafe { IsWindowVisible(cur).as_bool() } {
                let mut r = RECT::default();
                if unsafe { GetWindowRect(cur, &mut r).is_ok() }
                    && r.right > il
                    && r.left < ir
                    && r.bottom > it
                    && r.top < ib
                {
                    let len = unsafe { GetClassNameW(cur, &mut cls_buf) };
                    let cls = if len > 0 {
                        String::from_utf16_lossy(&cls_buf[..len as usize])
                    } else {
                        String::new()
                    };
                    if !matches!(
                        cls.as_str(),
                        "NotchMonardStartMenuClass"
                            | "NotchMonardSettingsClass"
                            | "NotchMonard_ColorPickerOverlay"
                            | "NotchMonard_GamerOverlay"
                    ) {
                        return Some((cur, cls));
                    }
                }
            }
            cur = unsafe { GetWindow(cur, GW_HWNDPREV).unwrap_or_default() };
        }
        None
    }

    fn monitor_key(&self) -> i64 {
        crate::win32::dpi::monitor_key(&self.cached_mon)
    }

    fn set_expanded(&mut self, expand: bool, pin: bool) {
        if !expand && self.clip_search_focused {
            self.set_clip_search_focus(false);
        }
        if self.expanded != expand || self.pinned_open != pin {
            self.expanded = expand;
            self.pinned_open = expand && pin;
            self.openness.set_target(if expand { 1.0 } else { 0.0 });
            self.hover_open_timer = 0.0;
            self.hover_close_timer = 0.0;
            self.local_dirty = true;
            self.needs_topmost_reassert = true;
            if expand {
                crate::services::brightness::request_ddc_refresh();
            }
            let next_states = if !expand {
                Some(crate::win32::dpi::detect_all_monitor_states())
            } else {
                None
            };
            let key = self.monitor_key();
            if let Ok(mut s) = self.state.lock() {
                s.set_island_expanded_for(key, expand);
                if let Some(states) = next_states {
                    s.update_monitor_states(states);
                }
                s.dirty_island = true;
            }
        }
    }

    /// Turns a raw wheel delta into whole list notches (+-120 or 0).
    /// A mouse notch (|delta| >= 120) still moves one row immediately; precision
    /// touchpad deltas (< 120) count half, so a 1cm swipe moves ~1-2 rows
    /// instead of 3-5. The remainder decays after a pause or a direction change.
    fn list_wheel_step(&mut self, delta: i16) -> i16 {
        let now = Instant::now();
        let stale = self
            .list_wheel_at
            .is_none_or(|t| now.duration_since(t) > std::time::Duration::from_millis(350));
        let d = delta as f32;
        if stale || (self.list_wheel_accum != 0.0 && self.list_wheel_accum.signum() != d.signum()) {
            self.list_wheel_accum = 0.0;
        }
        self.list_wheel_at = Some(now);
        let weight = if d.abs() >= 120.0 { 1.0 } else { 0.5 };
        self.list_wheel_accum += (d * weight).clamp(-120.0, 120.0);
        if self.list_wheel_accum.abs() >= 120.0 {
            let sign = self.list_wheel_accum.signum();
            self.list_wheel_accum -= sign * 120.0;
            (sign * 120.0) as i16
        } else {
            0
        }
    }

    fn ensure_snippets_loaded(&mut self) {
        if !self.snippets_loaded {
            self.snippets_cache = snippets::load_snippets();
            self.snippets_loaded = true;
        }
    }

    /// Temporarily allow keyboard focus on the Island window while typing in the Clipboard search bar,
    /// then restore `WS_EX_NOACTIVATE` immediately when unfocused so normal Island clicks never steal focus.
    fn set_clip_search_focus(&mut self, focused: bool) {
        if self.clip_search_focused == focused {
            if focused {
                unsafe {
                    let _ = SetFocus(self.hwnd);
                }
            }
            return;
        }
        self.clip_search_focused = focused;
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let noact = WS_EX_NOACTIVATE.0 as isize;
            if focused {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex & !noact);
                let _ = BringWindowToTop(self.hwnd);
                if !SetForegroundWindow(self.hwnd).as_bool() {
                    let fg = GetForegroundWindow();
                    if !fg.0.is_null() && fg != self.hwnd {
                        let fg_tid = GetWindowThreadProcessId(fg, None);
                        let cur_tid = GetCurrentThreadId();
                        if fg_tid != 0 && fg_tid != cur_tid {
                            let attached = AttachThreadInput(fg_tid, cur_tid, true).as_bool();
                            let _ = BringWindowToTop(self.hwnd);
                            let _ = SetForegroundWindow(self.hwnd);
                            if attached {
                                let _ = AttachThreadInput(fg_tid, cur_tid, false);
                            }
                        }
                    }
                }
                let _ = SetFocus(self.hwnd);
            } else {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex | noact);
            }
        }
        self.local_dirty = true;
    }

    fn handle_key_down(&mut self, vk: u16) -> bool {
        if !self.clip_search_focused {
            return false;
        }
        const VK_BACK: u16 = 0x08;
        const VK_RETURN: u16 = 0x0D;
        const VK_ESCAPE: u16 = 0x1B;
        const VK_A: u16 = 0x41;

        match vk {
            VK_ESCAPE => {
                let had_text = self
                    .state
                    .lock()
                    .ok()
                    .map(|mut s| {
                        let had = !s.clipboard_search.is_empty();
                        if had {
                            s.clipboard_search.clear();
                            s.dirty_island = true;
                        }
                        had
                    })
                    .unwrap_or(false);
                if had_text {
                    self.reset_clip_scroll();
                } else {
                    self.set_clip_search_focus(false);
                }
                self.snap_cache = None;
                self.local_dirty = true;
                true
            }
            VK_RETURN => {
                self.set_clip_search_focus(false);
                true
            }
            VK_BACK => {
                let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
                if let Ok(mut s) = self.state.lock() {
                    if !s.clipboard_search.is_empty() {
                        if ctrl {
                            while s.clipboard_search.ends_with(' ') {
                                s.clipboard_search.pop();
                            }
                            while let Some(c) = s.clipboard_search.chars().next_back() {
                                if c == ' ' {
                                    break;
                                }
                                s.clipboard_search.pop();
                            }
                        } else {
                            s.clipboard_search.pop();
                        }
                        s.dirty_island = true;
                    }
                }
                self.reset_clip_scroll();
                self.snap_cache = None;
                self.local_dirty = true;
                true
            }
            VK_A => {
                let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
                if ctrl {
                    // Quick Ctrl+A + next key or Backspace convenience: clear on Ctrl+A? Better leave text intact; ignore.
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn handle_char(&mut self, code: u32) -> bool {
        if !self.clip_search_focused {
            return false;
        }
        // Ignore control chars (Backspace/Enter/Escape handled in WM_KEYDOWN)
        if code < 0x20 || code == 0x7F {
            return true;
        }
        let Some(ch) = char::from_u32(code) else {
            return false;
        };
        if let Ok(mut s) = self.state.lock() {
            if s.clipboard_search.chars().count() < 64 {
                s.clipboard_search.push(ch);
                s.dirty_island = true;
            }
        }
        self.reset_clip_scroll();
        self.snap_cache = None;
        self.local_dirty = true;
        true
    }

    /// Clipboard card context menu: Copy, Paste as plain text, Pin, OCR (images), reveal (files),
    /// dynamic Smart Actions (`clipboard_smart::actions_for`), and Delete.
    fn show_clipboard_item_menu(&mut self, idx: usize) {
        let Some(item) = self
            .state
            .lock()
            .ok()
            .and_then(|s| s.clipboard.get(idx).cloned())
        else {
            return;
        };
        let is_image = item.image_png.is_some();
        let is_file = item.is_file_list;
        let smart_actions = if !is_image {
            clipboard_smart::actions_for(&item.text)
        } else {
            Vec::new()
        };

        const CMD_COPY: u32 = 3001;
        const CMD_PASTE_PLAIN: u32 = 3002;
        const CMD_PIN: u32 = 3003;
        const CMD_OCR: u32 = 3004;
        const CMD_FOLDER: u32 = 3005;
        const CMD_DELETE: u32 = 3006;
        const CMD_SMART_BASE: u32 = 3100;

        let to_wide =
            |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };

        let cmd = unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let _ = AppendMenuW(menu, MF_STRING, CMD_COPY as usize, w!("Copy"));
            if !is_image {
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_PASTE_PLAIN as usize,
                    w!("Paste as plain text"),
                );
            }
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_PIN as usize,
                if item.pinned {
                    w!("Unpin")
                } else {
                    w!("Pin (keep on Clear)")
                },
            );
            if is_image {
                let _ = AppendMenuW(menu, MF_STRING, CMD_OCR as usize, w!("Extract text (OCR)"));
            }
            if is_file {
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    CMD_FOLDER as usize,
                    w!("Open file location"),
                );
            }
            if !smart_actions.is_empty() {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                for (i, sa) in smart_actions.iter().enumerate() {
                    let preview_short: String = if sa.result_preview.chars().count() > 28 {
                        let mut p: String = sa.result_preview.chars().take(27).collect();
                        p.push('…');
                        p
                    } else {
                        sa.result_preview.clone()
                    };
                    let label = format!("{}  —  {}", sa.label, preview_short);
                    let wide = to_wide(&label);
                    let _ = AppendMenuW(
                        menu,
                        MF_STRING,
                        (CMD_SMART_BASE + i as u32) as usize,
                        PCWSTR(wide.as_ptr()),
                    );
                }
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_DELETE as usize,
                w!("Delete from history"),
            );

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let picked = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = PostMessageW(self.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            picked.0 as u32
        };

        if cmd == 0 {
            return;
        }

        // Indices can shift while the modal menu was open (new copies arrive at the
        // front), so re-resolve the item by its stable id before mutating.
        let find = |s: &crate::state::SharedState| s.clipboard.iter().position(|c| c.id == item.id);
        match cmd {
            CMD_COPY => {
                if let Some(i) = self.state.lock().ok().and_then(|s| find(&s)) {
                    self.execute_action(HitAction::CopyClipboardItem(i));
                }
            }
            CMD_PASTE_PLAIN => {
                let plain = normalize_plain_text(&item.text);
                if clipboard::set_clipboard_text(&plain).is_ok() {
                    if let Ok(mut s) = self.state.lock() {
                        if let Some(i) = find(&s) {
                            let _ = s.promote_clipboard_item(i);
                        }
                        s.push_notice(
                            "Plain Text",
                            "Pasting without formatting",
                            None,
                            NoticeKind::Clipboard,
                        );
                    }
                    self.set_expanded(false, false);
                    std::thread::spawn(|| {
                        std::thread::sleep(Duration::from_millis(75));
                        send_ctrl_v();
                    });
                }
            }
            CMD_PIN => {
                if let Some(i) = self.state.lock().ok().and_then(|s| find(&s)) {
                    self.execute_action(HitAction::TogglePinClipboard(i));
                }
            }
            CMD_DELETE => {
                if let Ok(mut s) = self.state.lock() {
                    if let Some(i) = find(&s) {
                        s.clipboard.remove(i);
                        s.dirty_island = true;
                    }
                }
                self.local_dirty = true;
            }
            CMD_FOLDER => {
                if let Some(first) = item.text.lines().map(str::trim).find(|l| !l.is_empty()) {
                    crate::win32::taskbar_ctrl::open_file_location(first);
                }
            }
            CMD_OCR => {
                let Some(png) = item.image_png.clone() else {
                    return;
                };
                let st = self.state.clone();
                let _ = std::thread::Builder::new()
                    .name("nm-ocr".into())
                    .spawn(move || match crate::services::ocr::ocr_png(&png) {
                        Ok(text) => {
                            let chars = text.chars().count();
                            let ok = crate::services::clipboard::set_clipboard_text(&text).is_ok();
                            notifications::push_toast(
                                &st,
                                "Text extracted",
                                if ok {
                                    format!("{chars} characters copied to clipboard")
                                } else {
                                    format!("{chars} characters recognized (copy failed)")
                                },
                                None,
                                NoticeKind::Clipboard,
                            );
                        }
                        Err(e) => {
                            notifications::push_toast(&st, "OCR", e, None, NoticeKind::Warning);
                        }
                    });
            }
            smart_id if smart_id >= CMD_SMART_BASE => {
                let sa_idx = (smart_id - CMD_SMART_BASE) as usize;
                if let Some(sa) = smart_actions.get(sa_idx) {
                    if let Some(result) = clipboard_smart::apply_action(&item.text, sa.id) {
                        if matches!(sa.id, "open_url" | "mailto") {
                            quick_tools::open_shell_uri(&result);
                            notifications::push_toast(
                                &self.state,
                                sa.label,
                                sa.result_preview.clone(),
                                None,
                                NoticeKind::Info,
                            );
                        } else {
                            let _ = clipboard::set_clipboard_text(&result);
                            if let Ok(mut s) = self.state.lock() {
                                s.add_clipboard_item(result, false);
                                s.push_notice(
                                    sa.label,
                                    sa.result_preview.clone(),
                                    None,
                                    NoticeKind::Clipboard,
                                );
                            }
                            self.reset_clip_scroll();
                            self.snap_cache = None;
                            self.local_dirty = true;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn reset_clip_scroll(&mut self) {
        self.clip_scroll_y = 0.0;
        self.clip_scroll_target = None;
    }

    fn step_tick(&mut self, dt: f32) {
        let my_key = self.monitor_key();
        // Snapshot minimal decision flags from SharedState without holding lock during Win32 calls
        let (
            cfg,
            mon_st,
            has_notice,
            has_app_notif,
            app_notif_text,
            timer_running,
            eye_break_active,
            upcoming_meeting_active,
            active_agent_recent,
            active_agent_urgent,
            media_playing,
            media_has_session,
            active_tab,
            send_to_phone_url,
            dirty_island,
            lyric_sync,
            pending_expand,
        ) = match self.state.lock() {
            Ok(mut s) => {
                // Keep notice expiry & stale agent decay tight on the UI thread as well
                s.expire_notice_if_needed();
                s.expire_stale_agents();
                let mut agent_recent = false;
                let mut agent_urgent = false;
                if s.config.ai_agents_enabled {
                    for a in &s.agents {
                        if a.updated_at.elapsed().as_secs() < 30 {
                            agent_recent = true;
                            if a.needs_attention || a.status.eq_ignore_ascii_case("error") {
                                agent_urgent = true;
                            }
                        }
                    }
                }
                let app_notif_text = s
                    .active_notice
                    .as_ref()
                    .filter(|n| n.kind == NoticeKind::Notification)
                    .map(|n| (n.title.clone(), n.subtitle.clone()));
                let is_app_notif = app_notif_text.is_some();
                let lyr_sync = if s.config.lyrics_enabled && !s.media.lyrics.lines.is_empty() {
                    let target_t = s.media.position_sec + crate::services::lyrics::LYRIC_LEAD_SEC;
                    let mut non_empty_idx = 0usize;
                    let mut active = 0usize;
                    for (ts, txt) in &s.media.lyrics.lines {
                        if !txt.trim().is_empty() {
                            if *ts <= target_t {
                                active = non_empty_idx;
                            }
                            non_empty_idx += 1;
                        }
                    }
                    Some((s.media.lyrics.current_track_key.clone(), active))
                } else {
                    None
                };
                // Consume this display's own expand request (taskbar buttons, etc.)
                let mut pending_expand: Option<(bool, Option<IslandTab>)> = None;
                if let Some(pos) = s
                    .island_expand_requests
                    .iter()
                    .position(|(key, _, _)| *key == my_key)
                {
                    let (_, expand, tab) = s.island_expand_requests.remove(pos);
                    pending_expand = Some((expand, tab));
                }
                (
                    s.config.clone(),
                    s.monitor_state(my_key),
                    s.active_notice.is_some(),
                    is_app_notif,
                    app_notif_text,
                    s.timer.running,
                    s.eye_care_break_remaining_sec > 0,
                    s.upcoming_meeting.is_some(),
                    agent_recent,
                    agent_urgent,
                    s.media.is_playing,
                    s.media.has_session,
                    self.local_tab,
                    s.send_to_phone_url.clone(),
                    s.dirty_island,
                    lyr_sync,
                    pending_expand,
                )
            }
            Err(_) => return,
        };

        // Apply a per-display expand request without touching other monitors.
        if let Some((expand, tab)) = pending_expand {
            if let Some(tab) = tab {
                if self.local_tab != tab {
                    self.local_tab = tab;
                    self.snap_cache = None;
                    self.local_dirty = true;
                }
            }
            self.set_expanded(expand, true);
        }

        // Sync capture exclusion if toggled in Settings
        if cfg.hide_from_capture != self.last_capture_excluded {
            self.last_capture_excluded = cfg.hide_from_capture;
            set_capture_exclusion(self.hwnd, cfg.hide_from_capture);
        }

        // Visibility gate: hide window completely only when the Island module is disabled.
        // Fullscreen/maximized hiding instead overrides into the tiny black stealth capsule.
        if !cfg.island_enabled {
            if self.visible {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.visible = false;
                diag_log("SW_HIDE island_enabled=false");
            }
            return;
        }

        // Strictly per-monitor blackout: hide ONLY THIS monitor's Island when THIS monitor
        // runs a fullscreen 3D game (with "Disable Notch while gaming" ON) or a true fullscreen
        // video/app. Other monitors' Islands remain completely untouched and visible.
        if (cfg.disable_island_while_gaming && mon_st.gaming_fullscreen) || mon_st.fullscreen {
            if self.expanded {
                self.expanded = false;
                self.openness.snap(0.0);
                self.local_dirty = true;
                if let Ok(mut s) = self.state.lock() {
                    s.set_island_expanded_for(my_key, false);
                    s.set_island_hovered_for(my_key, false);
                }
            }
            if self.visible {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.visible = false;
                diag_log(if mon_st.gaming_fullscreen {
                    "SW_HIDE disable_island_while_gaming (per-monitor)"
                } else {
                    "SW_HIDE fullscreen_video_on_monitor"
                });
            }
            self.snap_cache = None;
            return;
        }

        // Pure event-driven Z-order guard (Scenario A):
        // Zero idle Z-order polling. `first_occluding_upper_window()` only runs during the brief
        // post-switch window (`fg_watch_until`) triggered by `EVENT_SYSTEM_FOREGROUND` or
        // `WM_WINDOWPOSCHANGED`, plus `tray_win_event_proc` handles `Shell_TrayWnd` reorders at 0ms.
        if let Some(until) = self.fg_watch_until {
            if Instant::now() >= until {
                self.fg_watch_until = None;
            }
        }

        if self.visible {
            if self.needs_topmost_reassert {
                self.reassert_topmost("needs_reassert");
            } else if self.fg_watch_until.is_some() {
                if let Some((upper, cls)) = self.first_occluding_upper_window() {
                    let uid = upper.0 as isize;
                    let cooling = uid == self.last_unmovable_upper.0
                        && self.last_unmovable_upper.1.elapsed() < Duration::from_millis(250);
                    if !cooling {
                        diag_log(&format!("occluded_by 0x{:x} cls='{}'", uid, cls));
                        self.reassert_topmost("occluded");
                        if self
                            .first_occluding_upper_window()
                            .is_some_and(|(u, _)| u.0 as isize == uid)
                        {
                            self.last_unmovable_upper = (uid, Instant::now());
                        }
                    }
                }
            }
        }

        // Keep QR code cache synced when viewing Send to Phone
        if self.show_qr && active_tab == IslandTab::Files {
            if let Some(ref url) = send_to_phone_url {
                let needs_regen = match self.qr_cache {
                    Some((ref cached_url, _)) => cached_url != url,
                    None => true,
                };
                if needs_regen {
                    if let Some(matrix) = files_shelf::qr_matrix_for_url(url) {
                        self.qr_cache = Some((url.clone(), matrix));
                        self.local_dirty = true;
                    }
                }
            }
        }

        let mon = self.monitor();
        let dpi_scale = mon.scale();
        let force_stealth = is_force_stealth(&cfg, mon_st.fullscreen, mon_st.maximized);
        let eff_has_notice = if force_stealth && !self.expanded {
            false
        } else {
            has_notice
        };
        let eff_has_app_notif = if force_stealth && !self.expanded {
            false
        } else {
            has_app_notif
        };
        let eff_timer_running = if force_stealth && !self.expanded {
            false
        } else {
            timer_running
        };
        let eff_eye_break = if force_stealth && !self.expanded {
            false
        } else {
            eye_break_active
        };
        let eff_upcoming_meeting = if force_stealth && !self.expanded {
            false
        } else {
            upcoming_meeting_active
        };
        let eff_agent_recent = if force_stealth && !self.expanded {
            false
        } else {
            active_agent_recent
        };
        let eff_agent_urgent = if force_stealth && !self.expanded {
            false
        } else {
            active_agent_urgent
        };
        let eff_media_playing = if force_stealth && !self.expanded {
            false
        } else {
            media_has_session && media_playing
        };
        // A live call is never hidden by the stealth (fullscreen) collapse.
        self.call_active = self
            .state
            .lock()
            .map(|s| s.privacy.call.is_some())
            .unwrap_or(false);
        let has_live_pill = self.call_active
            || eff_has_notice
            || eff_timer_running
            || eff_eye_break
            || eff_agent_recent
            || eff_media_playing
            || eff_upcoming_meeting;
        let stealth_mode = should_stealth_collapse(
            &cfg,
            mon_st.fullscreen,
            mon_st.maximized,
            self.expanded,
            has_live_pill,
        );
        let stealth_hidden = stealth_mode && self.openness.value < STEALTH_SWITCH_OPENNESS;

        // Cursor hover detection in screen coordinates (reliable even with transparent shadow margins)
        let (cx, cy) = cursor_pos();
        let in_trigger = if stealth_hidden {
            let trig_w = (96.0 * dpi_scale).round() as i32;
            let trig_h = (12.0 * dpi_scale).round() as i32;
            let trig_left = aligned_win_x(mon, cfg.island_alignment, trig_w, 0.0, dpi_scale);
            cx >= trig_left && cx <= trig_left + trig_w && cy >= mon.top && cy <= mon.top + trig_h
        } else {
            let (mx, my_top, my_bot) = if self.expanded && cfg.orbit_buttons {
                (
                    (164.0 * dpi_scale).round() as i32,
                    (12.0 * dpi_scale).round() as i32,
                    (98.0 * dpi_scale).round() as i32,
                )
            } else if self.expanded {
                let m = (12.0 * dpi_scale).round() as i32;
                (m, m, m)
            } else {
                // Keep collapsed hover strictly inside the visible Notch/Island body
                (0, (2.0 * dpi_scale).round() as i32, 0)
            };
            let left = self.win_x + self.body_local_x.round() as i32 - mx;
            let top = self.win_y + self.body_local_y.round() as i32 - my_top;
            let right = left + self.body_local_w.round() as i32 + mx * 2;
            let bottom = top + self.body_local_h.round() as i32 + my_top + my_bot;
            cx >= left && cx <= right && cy >= top && cy <= bottom
        };

        if let Ok(mut s) = self.state.lock() {
            s.set_island_hovered_for(my_key, in_trigger);
        }

        let notif_banner_hovered = eff_has_app_notif && !self.expanded && in_trigger;
        if self.notif_banner_hovered && !notif_banner_hovered {
            // Cursor just left the notification banner: grant >=2s grace before auto-dismiss
            if let Ok(mut s) = self.state.lock() {
                if let Some(ref mut n) = s.active_notice {
                    if n.kind == NoticeKind::Notification {
                        let min_exp = Instant::now() + Duration::from_secs(2);
                        if n.expires_at < min_exp {
                            n.expires_at = min_exp;
                        }
                    }
                }
            }
        }
        if self.notif_banner_hovered != notif_banner_hovered {
            self.notif_banner_hovered = notif_banner_hovered;
            self.local_dirty = true;
        }

        if !self.expanded {
            if eff_has_app_notif {
                // Hovering an active notification banner keeps it open & expands to full text
                // instead of auto-expanding into the Notifications tab.
                self.hover_open_timer = 0.0;
            } else if in_trigger {
                self.hover_open_timer += dt;
                if self.hover_open_timer * 1000.0 >= cfg.open_delay_ms as f32 {
                    self.select_tab_for_collapsed_event(force_stealth);
                    self.set_expanded(true, false);
                }
            } else {
                self.hover_open_timer = 0.0;
            }
        } else if in_trigger || self.dragging.is_some() {
            self.hover_close_timer = 0.0;
            // Once user hovers inside a pinned-open island, allow smooth auto-collapse on exit
            if self.pinned_open && in_trigger {
                self.pinned_open = false;
            }
        } else if !self.pinned_open && !self.clip_search_focused {
            self.hover_close_timer += dt;
            let close_delay_s = (cfg.hover_close_delay_ms as f32 / 1000.0).clamp(0.08, 1.0);
            if self.hover_close_timer >= close_delay_s {
                self.set_expanded(false, false);
            }
        }

        // Compute target logical dimensions
        let (target_w_log, target_h_log) = self.compute_target_logical_size(
            &cfg,
            dpi_scale,
            eff_has_notice,
            eff_has_app_notif,
            app_notif_text
                .as_ref()
                .map(|(t, s)| (t.as_str(), s.as_str())),
            eff_timer_running,
            eff_eye_break,
            eff_upcoming_meeting,
            eff_agent_recent,
            eff_agent_urgent,
            eff_media_playing,
            active_tab,
            stealth_mode,
        );
        let orbit_margin = if cfg.orbit_buttons {
            348.0 * dpi_scale
        } else {
            80.0 * dpi_scale
        };
        let max_w_px = (mon.width() as f32 - orbit_margin).max(480.0 * dpi_scale);
        let max_h_px = (mon.height() as f32 - 140.0 * dpi_scale).max(240.0 * dpi_scale);
        let target_w = (target_w_log * dpi_scale).min(max_w_px);
        let mut target_h = (target_h_log * dpi_scale).min(max_h_px);
        if !self.expanded
            && !stealth_mode
            && !eff_has_app_notif
            && cfg.taskbar_enabled
            && cfg.taskbar_position == TaskbarPosition::Top
        {
            // Keep collapsed/utility Notch extending cleanly below the Top Bar
            // inside the (bar_h + open zone) AppBar strip. Both terms are in
            // physical pixels, so the overhang stays identical on every DPI.
            let max_top_h = (cfg.taskbar_horizontal_height.clamp(35, 60) as f32 + 8.0) * dpi_scale;
            target_h = target_h.min(max_top_h);
        }

        if eff_has_notice && !stealth_mode {
            // Keep pulsing notification glow animating smoothly
            self.local_dirty = true;
        }
        if !self.springs_initialized {
            self.cur_w.snap(target_w);
            self.cur_h.snap(target_h);
            self.openness.snap(if self.expanded { 1.0 } else { 0.0 });
            self.springs_initialized = true;
            self.local_dirty = true;
        } else {
            self.cur_w.set_target(target_w);
            self.cur_h.set_target(target_h);
            self.openness
                .set_target(if self.expanded { 1.0 } else { 0.0 });
        }

        let moved_o = step_liquid_drop_spring(
            &mut self.openness,
            dt,
            cfg.animation_speed,
            cfg.reduce_motion,
        );
        let moved_w = self
            .cur_w
            .step_eps(dt, cfg.animation_speed, cfg.reduce_motion, 0.25, 1.5);
        let moved_h = self
            .cur_h
            .step_eps(dt, cfg.animation_speed, cfg.reduce_motion, 0.25, 1.5);
        let springs_moving = moved_o || moved_w || moved_h;

        // Publish the live Notch width every animation frame so the Split Top
        // Taskbar gap follows the spring smoothly instead of jumping in 18px steps.
        let uses_split_gap = cfg.taskbar_enabled
            && cfg.taskbar_position == TaskbarPosition::Top
            && cfg.taskbar_layout == TaskbarLayout::Split;
        if uses_split_gap {
            let live_gap_w = if !cfg.island_enabled {
                0.0
            } else {
                self.cur_w.value
            };
            if let Ok(mut s) = self.state.lock() {
                s.set_island_width(my_key, live_gap_w);
            }
        }

        // Smooth tab transition (fade + slide) & sliding active-tab indicator
        let active_tab_idx = IslandTab::ALL
            .iter()
            .position(|&t| t == active_tab)
            .unwrap_or(0) as f32;
        if self.last_tab != Some(active_tab) {
            if self.last_tab.is_some() && !cfg.reduce_motion {
                self.tab_t = 0.0;
                self.local_dirty = true;
            } else {
                self.tab_t = 1.0;
                self.tab_pill_x.pos = active_tab_idx;
                self.tab_pill_x.vel = 0.0;
            }
            self.last_tab = Some(active_tab);
        }
        if self.tab_t < 1.0 {
            self.tab_t = if cfg.reduce_motion {
                1.0
            } else {
                (self.tab_t + dt / 0.18).min(1.0)
            };
            self.local_dirty = true;
        }
        if cfg.reduce_motion {
            self.tab_pill_x.pos = active_tab_idx;
            self.tab_pill_x.vel = 0.0;
        } else if self.tab_pill_x.step(active_tab_idx, dt) {
            self.local_dirty = true;
        }

        // Smooth Spotify/NotchPixel rolling lyrics scroll spring
        if let Some((track_key, active_idx)) = lyric_sync {
            let target = active_idx as f32;
            if track_key != self.lyric_track_key
                || (target - self.lyric_scroll.pos).abs() > 3.5
                || cfg.reduce_motion
                || !self.expanded
                || active_tab != IslandTab::Music
            {
                self.lyric_track_key = track_key;
                self.lyric_scroll.pos = target;
                self.lyric_scroll.vel = 0.0;
            } else if self.lyric_scroll.step_with(target, dt, 240.0, 31.0) {
                self.local_dirty = true;
            }
        } else if !self.lyric_track_key.is_empty() {
            self.lyric_track_key.clear();
            self.lyric_scroll = Spring1::new(0.0);
        }

        // Notifications list: same glide as Clipboard.
        if let Some(target_raw) = self.notif_scroll_target {
            let target = target_raw.clamp(0.0, self.notif_max_scroll_y.get().max(0.0));
            if cfg.reduce_motion || (target - self.notif_scroll_y).abs() < 0.5 {
                self.notif_scroll_y = target;
                self.notif_scroll_target = None;
            } else {
                let alpha = 1.0 - (-dt.clamp(0.001, 0.05) * 16.0).exp();
                self.notif_scroll_y += (target - self.notif_scroll_y) * alpha;
            }
            self.local_dirty = true;
        }

        // Clipboard vertical scroll: exponential glide toward the wheel target.
        if let Some(target_raw) = self.clip_scroll_target {
            let target = target_raw.clamp(0.0, self.clip_max_scroll_y.get().max(0.0));
            if cfg.reduce_motion || (target - self.clip_scroll_y).abs() < 0.5 {
                self.clip_scroll_y = target;
                self.clip_scroll_target = None;
            } else {
                let alpha = 1.0 - (-dt.clamp(0.001, 0.05) * 16.0).exp();
                self.clip_scroll_y += (target - self.clip_scroll_y) * alpha;
            }
            self.local_dirty = true;
        }

        // Resting Pet low-CPU animation (~16 Hz only when pet is actually visible)
        let pet_visible = self.openness.value < 0.08
            && !has_live_pill
            && !stealth_mode
            && cfg.resting_mode == RestingMode::Pet;
        if pet_visible {
            self.pet_accum += dt;
            if self.pet_accum >= 0.06 {
                let step_dt = self.pet_accum;
                self.pet_accum = 0.0;
                if let Ok(mut s) = self.state.lock() {
                    pet::step_pet(&mut s.pet, step_dt);
                }
                self.local_dirty = true;
            }
        }

        // Subtle pulse for live AI Agent beacon, running Timer dot, or animated Music scrubber
        let music_anim_scrubber = self.expanded
            && active_tab == IslandTab::Music
            && media_playing
            && !cfg.reduce_motion
            && matches!(
                cfg.music_progress_style,
                MusicProgressStyle::YouTube
                    | MusicProgressStyle::Wave
                    | MusicProgressStyle::Pixels
                    | MusicProgressStyle::Comet
            );
        if (!stealth_mode && (eff_agent_recent || eff_timer_running || eff_eye_break))
            || music_anim_scrubber
        {
            self.pulse_phase = (self.pulse_phase + dt * 4.2) % (std::f32::consts::TAU * 8.0);
            self.pulse_accum += dt;
            let step_thresh = if music_anim_scrubber { 0.033 } else { 0.10 };
            if self.pulse_accum >= step_thresh {
                self.pulse_accum = 0.0;
                self.local_dirty = true;
            }
        }

        // Minute-change check when resting clock is visible (0% idle CPU between minutes)
        if self.openness.value < 0.08
            && !has_live_pill
            && !stealth_mode
            && cfg.resting_mode == RestingMode::Clock
        {
            let now_label = Local::now().format("%H:%M").to_string();
            if now_label != self.last_clock_label {
                self.last_clock_label = now_label;
                self.local_dirty = true;
            }
        }

        if springs_moving || dirty_island || self.local_dirty || !self.visible {
            self.render_now();
        }
    }

    fn render_if_needed(&mut self) {
        let dirty = self.state.lock().map(|s| s.dirty_island).unwrap_or(false);
        let animating =
            !self.openness.is_settled() || !self.cur_w.is_settled() || !self.cur_h.is_settled();
        if dirty || animating || self.local_dirty || !self.visible {
            self.render_now();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn compute_target_logical_size(
        &self,
        cfg: &AppConfig,
        dpi_scale: f32,
        has_notice: bool,
        has_app_notif: bool,
        app_notif_text: Option<(&str, &str)>,
        timer_running: bool,
        eye_break_active: bool,
        upcoming_meeting_active: bool,
        active_agent_recent: bool,
        active_agent_urgent: bool,
        media_playing: bool,
        active_tab: IslandTab,
        stealth_hidden: bool,
    ) -> (f32, f32) {
        let notch_extra_w = if cfg.shape == IslandShape::Notch {
            24.0
        } else {
            0.0
        };

        if self.expanded {
            let open_scale = (cfg.open_size_percent as f32 / 100.0).clamp(0.80, 2.00);
            let base_w = 486.0 + notch_extra_w;
            let base_h = match active_tab {
                IslandTab::Files if self.show_qr => 252.0,
                IslandTab::Mixer => 244.0,
                IslandTab::Controls => 236.0,
                _ => 228.0,
            };
            let call_h = if self.call_active && active_tab == IslandTab::Notifications {
                surface::CALL_STRIP_H + 6.0
            } else {
                0.0
            };
            (base_w * open_scale, (base_h + call_h) * open_scale)
        } else if stealth_hidden {
            (120.0, 22.0)
        } else {
            let top_docked = cfg.taskbar_enabled && cfg.taskbar_position == TaskbarPosition::Top;
            let size_scale = (cfg.size_percent as f32 / 100.0).clamp(0.75, 1.40);
            let (bw, bh) = if has_app_notif {
                if self.notif_banner_hovered {
                    let hovered_w = 424.0;
                    let target_w_px = (hovered_w + notch_extra_w) * size_scale * dpi_scale;
                    let side_inset_px = match cfg.shape {
                        IslandShape::Notch => (13.0 + 8.0) * dpi_scale,
                        IslandShape::Island => 10.0 * dpi_scale,
                    };
                    let inner_w_px =
                        (target_w_px - side_inset_px * 2.0 - 8.0 * dpi_scale).max(120.0);
                    let font = crate::theme::resolve_font_family(cfg.font_family);
                    let (title, subtitle) = app_notif_text.unwrap_or(("", ""));
                    let bh = measure_hovered_notif_banner_height(
                        &self.engine,
                        font,
                        title,
                        subtitle,
                        inner_w_px,
                        dpi_scale,
                        size_scale,
                    );
                    (hovered_w, bh)
                } else {
                    (368.0, 80.0)
                }
            } else if has_notice {
                if top_docked {
                    (336.0, 40.0)
                } else {
                    (292.0, 42.0)
                }
            } else if self.call_active {
                (264.0, if top_docked { 40.0 } else { 34.0 })
            } else if timer_running {
                if media_playing {
                    (256.0, if top_docked { 40.0 } else { 34.0 })
                } else {
                    (192.0, if top_docked { 39.0 } else { 34.0 })
                }
            } else if eye_break_active {
                (218.0, if top_docked { 39.0 } else { 34.0 })
            } else if active_agent_urgent {
                (248.0, if top_docked { 40.0 } else { 34.0 })
            } else if media_playing {
                let mw = if cfg.show_song_title_closed {
                    304.0
                } else {
                    142.0
                };
                (mw, if top_docked { 40.0 } else { 36.0 })
            } else if active_agent_recent {
                (248.0, if top_docked { 40.0 } else { 34.0 })
            } else if upcoming_meeting_active {
                (236.0, if top_docked { 39.0 } else { 34.0 })
            } else {
                match cfg.resting_mode {
                    RestingMode::Nothing => (154.0, 32.0),
                    RestingMode::Pet => (196.0, if top_docked { 39.0 } else { 34.0 }),
                    RestingMode::Clock => (194.0, if top_docked { 38.0 } else { 32.0 }),
                    RestingMode::Metrics => (212.0, if top_docked { 38.0 } else { 32.0 }),
                    RestingMode::MusicMini => (208.0, if top_docked { 38.0 } else { 32.0 }),
                }
            };
            let final_w = (bw + notch_extra_w) * size_scale;
            let final_h = if top_docked && !has_app_notif {
                // The resting notch must always read as slightly taller than the
                // top bar. Keep a DPI-independent 6-7px overhang below it.
                let hh = cfg.taskbar_horizontal_height.clamp(35, 60) as f32;
                (bh * size_scale).clamp(hh + 6.0, hh + 7.0)
            } else {
                bh * size_scale
            };
            (final_w, final_h)
        }
    }

    fn render_now(&mut self) {
        let animating = !self.openness.is_settled()
            || !self.cur_w.is_settled_eps(0.25, 1.5)
            || !self.cur_h.is_settled_eps(0.25, 1.5);
        let is_animating_perf = animating || self.tab_t < 1.0;

        let my_key = self.monitor_key();
        let snap: Rc<RenderSnapshot> = {
            let Ok(state_guard) = self.state.lock() else {
                return;
            };

            if !state_guard.config.island_enabled {
                drop(state_guard);
                if self.visible {
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_HIDE);
                    }
                    self.visible = false;
                }
                return;
            }

            let was_dirty = state_guard.dirty_island;
            // NOTE: the shared dirty flag is cleared by the main loop after *all*
            // Island instances ticked, so every display sees the same update.
            match (&self.snap_cache, was_dirty, animating) {
                (Some(c), false, true) => Rc::clone(c),
                _ => {
                    let mut fresh = RenderSnapshot::from_shared(&state_guard, my_key);
                    // This display's notch keeps its own active tab.
                    fresh.active_tab = self.local_tab;
                    let fresh = Rc::new(fresh);
                    self.snap_cache = Some(Rc::clone(&fresh));
                    fresh
                }
            }
        };

        // Mutex guard is released BEFORE surface resize, Direct2D draw, and UpdateLayeredWindow!
        self.local_dirty = false;

        let mon = self.monitor();
        let dpi_scale = mon.scale();
        let cfg = &snap.config;
        let art_colors = self.album_colors_for(&snap.media);
        let dominant_glow = if self.openness.value >= 0.20 {
            art_colors.map(|(c, _)| c)
        } else {
            None
        };
        let album_palette = if cfg.music_background == MusicBackgroundStyle::AlbumColours {
            art_colors.map(|(_, p)| p)
        } else {
            None
        };

        let force_stealth =
            is_force_stealth(cfg, snap.fullscreen_detected, snap.maximized_detected);
        let has_live_pill = !(force_stealth && !self.expanded)
            && (snap.active_notice.is_some()
                || snap.timer.running
                || snap.eye_care_break_remaining_sec > 0
                || snap.upcoming_meeting.is_some()
                || (cfg.ai_agents_enabled
                    && snap
                        .agents
                        .iter()
                        .any(|a| a.updated_at.elapsed().as_secs() < 30))
                || (snap.media.has_session && snap.media.is_playing));
        let stealth_mode = should_stealth_collapse(
            cfg,
            snap.fullscreen_detected,
            snap.maximized_detected,
            self.expanded,
            has_live_pill,
        );
        let stealth_hidden = stealth_mode && self.openness.value < STEALTH_SWITCH_OPENNESS;

        let orbit_t = if cfg.orbit_buttons {
            ((self.openness.value - 0.30) / 0.70).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let pad_x = (14.0 + 56.0 * orbit_t + 104.0 * orbit_t) * dpi_scale;
        let pad_top = if stealth_hidden {
            0.0
        } else {
            match cfg.shape {
                IslandShape::Notch => 0.0,
                IslandShape::Island => 8.0 * dpi_scale,
            }
        };
        let pad_bottom = (16.0 + 52.0 * orbit_t + 36.0 * orbit_t) * dpi_scale;

        let body_w = self.cur_w.value.max(40.0);
        let body_h = self.cur_h.value.max(6.0);
        let win_w = (body_w + pad_x * 2.0).ceil().max(1.0) as u32;
        let win_h = (body_h + pad_top + pad_bottom).ceil().max(1.0) as u32;

        let win_x = aligned_win_x(mon, cfg.island_alignment, win_w as i32, pad_x, dpi_scale)
            .clamp(mon.left, (mon.right - win_w as i32).max(mon.left));
        let win_y = if stealth_hidden {
            mon.top
        } else {
            match cfg.shape {
                IslandShape::Notch => mon.top,
                IslandShape::Island => {
                    mon.top + ((cfg.distance_from_top as f32 * dpi_scale).round() as i32)
                        - (pad_top.round() as i32)
                }
            }
        };

        self.last_body_screen = [win_x as f32 + pad_x, win_y as f32 + pad_top, body_w, body_h];
        if let Some(until) = self.drop_feed_until {
            let live = Instant::now() < until;
            if let Ok(mut s) = self.state.try_lock() {
                s.settings_drop_origin = live.then_some(self.last_body_screen);
            }
            if !live {
                self.drop_feed_until = None;
            }
        }

        let geom_changed = self.win_x != win_x
            || self.win_y != win_y
            || self.win_w != win_w
            || self.win_h != win_h;

        self.win_x = win_x;
        self.win_y = win_y;
        self.win_w = win_w;
        self.win_h = win_h;
        self.body_local_x = pad_x;
        self.body_local_y = pad_top;
        self.body_local_w = body_w;
        self.body_local_h = body_h;

        if self.surface.resize(win_w, win_h).is_err() {
            return;
        }

        self.hit_regions.clear();
        let mut hits = std::mem::take(&mut self.hit_regions);
        let hover_pos = self.hover_pos;
        let openness = self.openness.value;
        let local_view = LocalUiView {
            sys_sub_tab: self.sys_sub_tab,
            show_qr: self.show_qr,
            qr_matrix: self.qr_cache.as_ref().map(|(_, m)| m.as_slice()),
            notif_scroll_y: self.notif_scroll_y,
            notif_max_scroll_y: &self.notif_max_scroll_y,
            notif_app_filter: self.notif_app_filter.as_deref(),
            files_offset: self.files_offset,
            clip_scroll_y: self.clip_scroll_y,
            clip_max_scroll_y: &self.clip_max_scroll_y,
            clip_filter: self.clip_filter,
            clip_search_focused: self.clip_search_focused,
            notes_view_snippets: self.notes_view_snippets,
            snippets: self.snippets_cache.as_slice(),
            snippets_offset: self.snippets_offset,
            sys_offset: self.sys_offset,
            agents_offset: self.agents_offset,
            mixer_offset: self.mixer_offset,
            downloads_offset: self.downloads_offset,
            vpn_offset: self.vpn_offset,
            pulse_phase: self.pulse_phase,
            dominant_glow,
            album_palette,
            show_lyrics: self.show_lyrics,
            lyric_scroll_pos: self.lyric_scroll.pos,
            tab_t: self.tab_t,
            tab_pill_x: self.tab_pill_x.pos,
            openness,
            stealth_mode,
            notif_banner_hovered: self.notif_banner_hovered,
        };

        let frame_now = if is_animating_perf {
            Some(Instant::now())
        } else {
            self.last_frame_at = None;
            None
        };
        let t_draw = frame_now;

        let draw_res = self.surface.draw(&self.engine, |canvas| {
            canvas.clear(Rgba::TRANSPARENT);
            if stealth_hidden {
                draw_stealth_trigger(
                    canvas, pad_x, pad_top, body_w, body_h, dpi_scale, cfg, &mut hits,
                );
            } else {
                render_island_surface(
                    canvas,
                    pad_x,
                    pad_top,
                    body_w,
                    body_h,
                    dpi_scale,
                    openness,
                    cfg,
                    &snap,
                    &local_view,
                    hover_pos,
                    Some(&mut hits),
                );
            }
        });

        let draw_ms = t_draw
            .map(|t| t.elapsed().as_secs_f32() * 1000.0)
            .unwrap_or(0.0);
        self.hit_regions = hits;
        let max_notif_scroll = self.notif_max_scroll_y.get().max(0.0);
        self.notif_scroll_y = if self.notif_scroll_y.is_finite() {
            self.notif_scroll_y.clamp(0.0, max_notif_scroll)
        } else {
            0.0
        };

        let t_pres = if is_animating_perf {
            Some(Instant::now())
        } else {
            None
        };
        let pres_ok = draw_res.is_ok()
            && self
                .surface
                .present_subrect(self.hwnd, win_x, win_y, win_w, win_h, 255)
                .is_ok();

        if let Some(now) = frame_now {
            let present_ms = t_pres
                .map(|t| t.elapsed().as_secs_f32() * 1000.0)
                .unwrap_or(0.0);
            let interval_ms = self
                .last_frame_at
                .map(|prev| now.duration_since(prev).as_secs_f32() * 1000.0)
                .unwrap_or(0.0);
            self.last_frame_at = Some(now);
            self.perf_frames += 1;
            self.perf_draw_sum_ms += draw_ms;
            self.perf_present_sum_ms += present_ms;
            self.perf_dt_sum_ms += interval_ms;

            if self.perf_last_log.elapsed().as_secs_f32() >= 1.0 && self.perf_frames > 0 {
                let n = self.perf_frames as f32;
                let msg = format!(
                    "NotchMonard Island perf: {} frames/s | draw={:.2}ms | present={:.2}ms | interval={:.2}ms\n\0",
                    self.perf_frames,
                    self.perf_draw_sum_ms / n,
                    self.perf_present_sum_ms / n,
                    self.perf_dt_sum_ms / n,
                );
                let wide: Vec<u16> = msg.encode_utf16().collect();
                unsafe {
                    OutputDebugStringW(PCWSTR(wide.as_ptr()));
                }
                self.perf_frames = 0;
                self.perf_draw_sum_ms = 0.0;
                self.perf_present_sum_ms = 0.0;
                self.perf_dt_sum_ms = 0.0;
                self.perf_last_log = now;
            }
        }

        if pres_ok {
            if !self.visible {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                }
                self.visible = true;
                self.needs_topmost_reassert = true;
                diag_log("SW_SHOWNOACTIVATE island");
            }
            if self.needs_topmost_reassert
                || self.last_topmost_at.elapsed() >= Duration::from_millis(2000)
            {
                self.reassert_topmost(if geom_changed {
                    "geom_changed"
                } else {
                    "render"
                });
            }
        }
    }

    fn handle_mouse_move(&mut self, x: f32, y: f32) {
        if !self.tracking_mouse {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking_mouse = true;
        }

        if let Some(drag) = self.dragging {
            self.apply_drag(drag, x, y);
            self.local_dirty = true;
            return;
        }

        let prev_hover_idx = self
            .hover_pos
            .and_then(|(px, py)| self.hit_regions.iter().rposition(|r| r.contains(px, py)));
        let next_hover_idx = self.hit_regions.iter().rposition(|r| r.contains(x, y));
        self.hover_pos = Some((x, y));

        if prev_hover_idx != next_hover_idx {
            self.local_dirty = true;
        }
    }

    fn handle_mouse_leave(&mut self) {
        self.tracking_mouse = false;
        if self.hover_pos.is_some() {
            self.hover_pos = None;
            self.local_dirty = true;
        }
    }

    fn handle_lbutton_down(&mut self, x: f32, y: f32) {
        // Search hit regions top-to-bottom (reverse insertion order so foreground buttons win)
        let hit = self
            .hit_regions
            .iter()
            .rev()
            .find(|r| r.contains(x, y))
            .cloned();

        let Some(region) = hit else {
            if self.clip_search_focused {
                self.set_clip_search_focus(false);
            }
            if !self.expanded {
                self.set_expanded(true, false);
            }
            return;
        };

        if self.clip_search_focused
            && !matches!(
                region.action,
                HitAction::FocusClipboardSearch | HitAction::ClearClipboardSearch
            )
        {
            self.set_clip_search_focus(false);
        }

        match region.action {
            HitAction::MediaSeekBar => {
                let drag = DragTarget::MediaSeek {
                    x: region.x,
                    w: region.w,
                };
                self.dragging = Some(drag);
                unsafe {
                    let _ = SetCapture(self.hwnd);
                }
                self.apply_drag(drag, x, y);
                self.local_dirty = true;
            }
            HitAction::MasterVolumeBar => {
                let drag = DragTarget::MasterVolume {
                    x: region.x,
                    w: region.w,
                };
                self.dragging = Some(drag);
                unsafe {
                    let _ = SetCapture(self.hwnd);
                }
                self.apply_drag(drag, x, y);
                self.local_dirty = true;
            }
            HitAction::VerticalMasterVolumeBar => {
                let drag = DragTarget::VerticalMasterVolume {
                    y: region.y,
                    h: region.h,
                };
                self.dragging = Some(drag);
                unsafe {
                    let _ = SetCapture(self.hwnd);
                }
                self.apply_drag(drag, x, y);
                self.local_dirty = true;
            }
            HitAction::VerticalBrightnessBar(monitor_idx) => {
                let drag = DragTarget::VerticalBrightness {
                    monitor_idx,
                    y: region.y,
                    h: region.h,
                };
                self.dragging = Some(drag);
                unsafe {
                    let _ = SetCapture(self.hwnd);
                }
                self.apply_drag(drag, x, y);
                self.local_dirty = true;
            }
            HitAction::SessionVolumeBar(pid) => {
                let drag = DragTarget::SessionVolume {
                    pid,
                    x: region.x,
                    w: region.w,
                };
                self.dragging = Some(drag);
                unsafe {
                    let _ = SetCapture(self.hwnd);
                }
                self.apply_drag(drag, x, y);
                self.local_dirty = true;
            }
            other => {
                self.execute_action(other);
                self.local_dirty = true;
            }
        }
    }

    fn handle_lbutton_up(&mut self) {
        if self.dragging.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
            self.local_dirty = true;
        }
    }

    fn handle_rbutton_down(&mut self, x: f32, y: f32) {
        // Right-clicking a download or shelf file reveals it in Explorer; otherwise open Settings
        let hit = self
            .hit_regions
            .iter()
            .rev()
            .find(|r| r.contains(x, y))
            .cloned();

        if let Some(region) = hit {
            match region.action {
                HitAction::OpenDownload(idx) => {
                    self.execute_action(HitAction::RevealDownload(idx));
                    return;
                }
                HitAction::OpenShelfFile(idx) => {
                    self.execute_action(HitAction::RevealShelfFile(idx));
                    return;
                }
                HitAction::CopyClipboardItem(idx) | HitAction::TogglePinClipboard(idx) => {
                    self.show_clipboard_item_menu(idx);
                    return;
                }
                _ => {}
            }
        }

        self.open_settings_with_drop();
    }

    /// Open Settings with the water-drop transition: collapse the Island and
    /// publish its body rect so the drop drips from the notch.
    fn open_settings_with_drop(&mut self) {
        if let Ok(mut s) = self.state.lock() {
            s.request_open_settings = true;
            s.settings_drop_origin = Some(self.last_body_screen);
            s.dirty_island = true;
        }
        self.drop_feed_until = Some(Instant::now() + std::time::Duration::from_millis(900));
        self.set_expanded(false, false);
    }

    fn handle_mouse_wheel(&mut self, delta: i16) {
        if delta == 0 {
            return;
        }

        if !self.expanded {
            self.set_expanded(true, false);
            self.local_dirty = true;
            return;
        }

        let (
            reverse_scroll,
            tab_scroll_delay_ms,
            open_size_percent,
            active_tab,
            files_len,
            proc_len,
            port_len,
            agents_len,
            sessions_len,
            downloads_len,
            vpn_len,
        ) = match self.state.lock() {
            Ok(s) => (
                s.config.reverse_scroll,
                s.config.tab_scroll_delay_ms,
                s.config.open_size_percent,
                s.active_tab,
                s.shelf_files.len(),
                s.stats.top_processes.len(),
                s.stats.open_ports.len(),
                s.agents.len(),
                s.audio.sessions.len(),
                s.downloads.len(),
                s.vpn_entries.len(),
            ),
            Err(_) => return,
        };

        let dpi_scale = self.cached_mon.scale();
        let div_y = tab_strip_divider_y(self.body_local_y, dpi_scale, open_size_percent);
        let zone = classify_wheel_zone(self.hover_pos, self.body_local_x, self.body_local_w, div_y);

        let vol_dir: i32 = if delta > 0 { 1 } else { -1 };
        let hovered_hit = self.hover_pos.and_then(|(hx, hy)| {
            self.hit_regions
                .iter()
                .rev()
                .find(|r| r.contains(hx, hy))
                .map(|r| r.action.clone())
        });

        match zone {
            WheelZone::OrbitControls => {
                if let Some(HitAction::VerticalMasterVolumeBar) = hovered_hit {
                    self.adjust_master_volume(vol_dir as f32 * 0.05);
                }
                return;
            }
            WheelZone::SectionBody => {
                // Keep focus strictly locked on active_tab when scrolling inside a section body.
                if let Some(HitAction::MasterVolumeBar) = hovered_hit {
                    self.adjust_master_volume(vol_dir as f32 * 0.05);
                    return;
                }
                if let Some(HitAction::VerticalBrightnessBar(monitor_idx)) = hovered_hit {
                    self.adjust_brightness(monitor_idx, vol_dir * 5);
                    return;
                }
                if let Some(HitAction::SessionVolumeBar(pid)) = hovered_hit {
                    if sessions_len <= 4 {
                        self.adjust_session_volume(pid, vol_dir as f32 * 0.05);
                        return;
                    }
                    // When App Sessions exceeds 4 rows, vertical scrolling scrolls the list smoothly.
                }

                let list_delta = self.list_wheel_step(delta);
                match active_tab {
                    IslandTab::Controls => {
                        if vpn_len > 2 {
                            if let Some(next) = scroll_list_offset(
                                self.vpn_offset,
                                vpn_len,
                                2,
                                list_delta,
                                reverse_scroll,
                                1,
                            ) {
                                self.vpn_offset = next;
                                self.local_dirty = true;
                            }
                        }
                    }
                    IslandTab::Notifications => {
                        // Proportional, capped, gliding scroll (see Clipboard below).
                        let max_s = self.notif_max_scroll_y.get();
                        if max_s > 0.5 && delta != 0 {
                            let notches = (delta as f32 / 120.0).clamp(-1.0, 1.0);
                            let step = NOTIF_WHEEL_STEP_PX * dpi_scale;
                            let lead_cap = NOTIF_WHEEL_MAX_LEAD_PX * dpi_scale;
                            let dir = if reverse_scroll { 1.0 } else { -1.0 };
                            let base = self.notif_scroll_target.unwrap_or(self.notif_scroll_y);
                            let next = (base + notches * dir * step)
                                .clamp(
                                    self.notif_scroll_y - lead_cap,
                                    self.notif_scroll_y + lead_cap,
                                )
                                .clamp(0.0, max_s);
                            if (next - base).abs() > 0.05 {
                                self.notif_scroll_target = Some(next);
                                self.local_dirty = true;
                            }
                        }
                    }
                    IslandTab::Files if !self.show_qr => {
                        if let Some(next) = scroll_list_offset(
                            self.files_offset,
                            files_len,
                            4,
                            list_delta,
                            reverse_scroll,
                            1,
                        ) {
                            self.files_offset = next;
                            self.local_dirty = true;
                        }
                    }
                    IslandTab::Clipboard => {
                        // Vertical pixel scroll. Precision touchpads emit dozens of small
                        // deltas per swipe, so the step is proportional to the delta (not
                        // one fixed page per message), each message is capped at one notch,
                        // and the glide target may only lead the visible position by a
                        // bounded distance: a short 1cm swipe moves about one row.
                        let max_s = self.clip_max_scroll_y.get();
                        if max_s > 0.5 && delta != 0 {
                            let notches = (delta as f32 / 120.0).clamp(-1.0, 1.0);
                            let step = CLIP_WHEEL_STEP_PX * dpi_scale;
                            let lead_cap = CLIP_WHEEL_MAX_LEAD_PX * dpi_scale;
                            let dir = if reverse_scroll { 1.0 } else { -1.0 };
                            let base = self.clip_scroll_target.unwrap_or(self.clip_scroll_y);
                            let next = (base + notches * dir * step)
                                .clamp(self.clip_scroll_y - lead_cap, self.clip_scroll_y + lead_cap)
                                .clamp(0.0, max_s);
                            if (next - base).abs() > 0.05 {
                                self.clip_scroll_target = Some(next);
                                self.local_dirty = true;
                            }
                        }
                    }
                    IslandTab::System => {
                        let total = match self.sys_sub_tab {
                            SysSubTab::Overview => 0,
                            SysSubTab::Processes => proc_len,
                            SysSubTab::Ports => port_len,
                        };
                        if let Some(next) = scroll_list_offset(
                            self.sys_offset,
                            total,
                            5,
                            list_delta,
                            reverse_scroll,
                            1,
                        ) {
                            self.sys_offset = next;
                            self.local_dirty = true;
                        }
                    }
                    IslandTab::Agents => {
                        if let Some(next) = scroll_list_offset(
                            self.agents_offset,
                            agents_len.saturating_sub(1),
                            2,
                            list_delta,
                            reverse_scroll,
                            1,
                        ) {
                            self.agents_offset = next;
                            self.local_dirty = true;
                        }
                    }
                    IslandTab::Mixer => {
                        if let Some(next) = scroll_list_offset(
                            self.mixer_offset,
                            sessions_len,
                            4,
                            list_delta,
                            reverse_scroll,
                            1,
                        ) {
                            self.mixer_offset = next;
                            self.local_dirty = true;
                        }
                    }
                    IslandTab::Downloads => {
                        if let Some(next) = scroll_list_offset(
                            self.downloads_offset,
                            downloads_len,
                            4,
                            list_delta,
                            reverse_scroll,
                            1,
                        ) {
                            self.downloads_offset = next;
                            self.local_dirty = true;
                        }
                    }
                    IslandTab::Scratchpad if self.notes_view_snippets => {
                        let snip_len = self.snippets_cache.len();
                        if let Some(next) = scroll_list_offset(
                            self.snippets_offset,
                            snip_len,
                            4,
                            list_delta,
                            reverse_scroll,
                            1,
                        ) {
                            self.snippets_offset = next;
                            self.local_dirty = true;
                        }
                    }
                    _ => {}
                }
                return;
            }
            WheelZone::TabStrip => {
                // Cycle top-level sections when scrolling directly over the top tab strip
                let hold_ms = tab_scroll_delay_ms.clamp(50, 180) as u64;
                if self
                    .last_tab_scroll_at
                    .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(hold_ms))
                {
                    return;
                }
                self.scroll_accum += delta as i32;
                if self.scroll_accum.abs() < 120 {
                    return;
                }
                let step = if self.scroll_accum > 0 { 1 } else { -1 };
                let eff_dir = if reverse_scroll { -step } else { step };
                self.scroll_accum = 0;
                self.last_tab_scroll_at = Some(Instant::now());

                let next_tab = if eff_dir > 0 {
                    active_tab.prev()
                } else {
                    active_tab.next()
                };
                if let Ok(mut s) = self.state.lock() {
                    s.active_tab = next_tab;
                    s.dirty_island = true;
                }
                self.local_tab = next_tab;
                self.snap_cache = None;
                self.local_dirty = true;
            }
        }
    }

    fn handle_mouse_hwheel(&mut self, delta: i16) {
        if delta == 0 {
            return;
        }
        if !self.expanded {
            self.set_expanded(true, false);
            self.local_dirty = true;
            return;
        }
        let (reverse_scroll, tab_scroll_delay_ms) = match self.state.lock() {
            Ok(s) => (s.config.reverse_scroll, s.config.tab_scroll_delay_ms),
            Err(_) => return,
        };
        let hold_ms = tab_scroll_delay_ms.clamp(50, 180) as u64;
        if self
            .last_tab_scroll_at
            .is_some_and(|t| t.elapsed() < Duration::from_millis(hold_ms))
        {
            return;
        }
        let now = Instant::now();
        let stale = self
            .hscroll_at
            .is_none_or(|t| now.duration_since(t) > Duration::from_millis(350));
        if stale {
            self.hscroll_accum = 0;
        }
        self.hscroll_at = Some(now);

        let Some(dir) = compute_hwheel_tab_step(&mut self.hscroll_accum, delta, reverse_scroll)
        else {
            return;
        };
        self.last_tab_scroll_at = Some(now);
        let next_tab = if dir > 0 {
            self.local_tab.next()
        } else {
            self.local_tab.prev()
        };
        if self.clip_search_focused && next_tab != IslandTab::Clipboard {
            self.set_clip_search_focus(false);
        }
        if next_tab == IslandTab::Scratchpad && self.notes_view_snippets {
            self.ensure_snippets_loaded();
        }
        if let Ok(mut s) = self.state.lock() {
            s.active_tab = next_tab;
            s.dirty_island = true;
        }
        self.local_tab = next_tab;
        self.snap_cache = None;
        self.local_dirty = true;
    }

    fn adjust_master_volume(&mut self, delta_vol: f32) {
        if let Ok(mut s) = self.state.lock() {
            let next = (s.audio.master_volume + delta_vol).clamp(0.0, 1.0);
            s.audio.master_volume = next;
            s.audio.push_command(AudioCommand::SetMasterVolume(next));
            s.dirty_island = true;
        }
        self.local_dirty = true;
    }

    fn adjust_session_volume(&mut self, pid: u32, delta_vol: f32) {
        if let Ok(mut s) = self.state.lock() {
            if let Some(sess) = s.audio.sessions.iter_mut().find(|a| a.pid == pid) {
                let next = (sess.volume + delta_vol).clamp(0.0, 1.0);
                sess.volume = next;
                s.audio
                    .push_command(AudioCommand::SetSessionVolume(pid, next));
                s.dirty_island = true;
            }
        }
        self.local_dirty = true;
    }

    fn adjust_brightness(&mut self, monitor_idx: usize, delta_pct: i32) {
        let req = if let Ok(mut s) = self.state.lock() {
            if let Some(mon) = s.stats.monitor_brightness.get_mut(monitor_idx) {
                let next = (mon.percent as i32 + delta_pct).clamp(0, 100) as u32;
                mon.percent = next;
                let dev = mon.device_name.clone();
                if mon.is_primary || monitor_idx == 0 {
                    s.stats.brightness_percent = Some(next);
                }
                s.dirty_island = true;
                Some((Some(dev), next))
            } else {
                let cur = s.stats.brightness_percent.unwrap_or(100) as i32;
                let next = (cur + delta_pct).clamp(0, 100) as u32;
                s.stats.brightness_percent = Some(next);
                s.dirty_island = true;
                Some((None, next))
            }
        } else {
            None
        };
        if let Some((dev_opt, pct)) = req {
            if let Some(dev) = dev_opt {
                brightness::request_set_for(&dev, pct);
            } else {
                brightness::request_set(pct);
            }
            self.local_dirty = true;
        }
    }

    fn handle_drop_files(&mut self, hdrop: HDROP) {
        let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
        let mut paths = Vec::with_capacity(count.min(32) as usize);

        for i in 0..count.min(32) {
            let len = unsafe { DragQueryFileW(hdrop, i, None) };
            if len == 0 || len > 4096 {
                continue;
            }
            let mut buf = vec![0u16; (len + 1) as usize];
            let written = unsafe { DragQueryFileW(hdrop, i, Some(&mut buf)) };
            if written > 0 {
                let os = OsString::from_wide(&buf[..written as usize]);
                paths.push(PathBuf::from(os));
            }
        }

        unsafe {
            DragFinish(hdrop);
        }

        if !paths.is_empty() {
            files_shelf::add_paths_to_shelf(&self.state, paths);
            if let Ok(mut s) = self.state.lock() {
                s.active_tab = IslandTab::Files;
                s.dirty_island = true;
            }
            self.local_tab = IslandTab::Files;
            self.snap_cache = None;
            self.show_qr = false;
            self.set_expanded(true, false);
            self.render_now();
        }
    }

    fn apply_drag(&mut self, target: DragTarget, mouse_x: f32, mouse_y: f32) {
        let ratio = match target {
            DragTarget::MediaSeek { x, w }
            | DragTarget::MasterVolume { x, w }
            | DragTarget::SessionVolume { x, w, .. } => {
                ((mouse_x - x) / w.max(1.0)).clamp(0.0, 1.0)
            }
            DragTarget::VerticalMasterVolume { y, h }
            | DragTarget::VerticalBrightness { y, h, .. } => {
                (1.0 - (mouse_y - y) / h.max(1.0)).clamp(0.0, 1.0)
            }
        };

        if let Ok(mut s) = self.state.lock() {
            match target {
                DragTarget::MediaSeek { .. } => {
                    if s.media.duration_sec > 0.1 {
                        let sec = ratio as f64 * s.media.duration_sec;
                        s.media.position_sec = sec;
                        s.media.push_command(MediaCommand::Seek(sec));
                        s.dirty_island = true;
                    }
                }
                DragTarget::MasterVolume { .. } | DragTarget::VerticalMasterVolume { .. } => {
                    s.audio.master_volume = ratio;
                    s.audio.push_command(AudioCommand::SetMasterVolume(ratio));
                    s.dirty_island = true;
                    s.dirty_taskbar = true;
                }
                DragTarget::VerticalBrightness { monitor_idx, .. } => {
                    let pct = (ratio * 100.0).round().clamp(0.0, 100.0) as u32;
                    if let Some(mon) = s.stats.monitor_brightness.get_mut(monitor_idx) {
                        mon.percent = pct;
                        let dev = mon.device_name.clone();
                        if mon.is_primary || monitor_idx == 0 {
                            s.stats.brightness_percent = Some(pct);
                        }
                        s.dirty_island = true;
                        brightness::request_set_for(&dev, pct);
                    } else {
                        s.stats.brightness_percent = Some(pct);
                        s.dirty_island = true;
                        brightness::request_set(pct);
                    }
                }
                DragTarget::SessionVolume { pid, .. } => {
                    if let Some(sess) = s.audio.sessions.iter_mut().find(|a| a.pid == pid) {
                        sess.volume = ratio;
                    }
                    s.audio
                        .push_command(AudioCommand::SetSessionVolume(pid, ratio));
                    s.dirty_island = true;
                }
            }
        }
        self.local_dirty = true;
        self.render_now();
    }

    fn execute_action(&mut self, action: HitAction) {
        match action {
            HitAction::ExpandIsland => {
                let my_key = self.monitor_key();
                let force_stealth = self.state.lock().ok().is_some_and(|s| {
                    let st = s.monitor_state(my_key);
                    is_force_stealth(&s.config, st.fullscreen, st.maximized)
                });
                self.select_tab_for_collapsed_event(force_stealth);
                self.set_expanded(true, false);
            }
            HitAction::InteractPet => {
                pet::interact_pet(&self.state);
            }
            HitAction::DismissNotice => {
                notifications::dismiss_active_notice(&self.state);
            }
            HitAction::ExpandToTab(tab) => {
                if let Ok(mut s) = self.state.lock() {
                    s.active_tab = tab;
                    s.dirty_island = true;
                }
                self.local_tab = tab;
                self.snap_cache = None;
                self.set_expanded(true, true);
            }
            HitAction::SelectTab(tab) => {
                if self.clip_search_focused && tab != IslandTab::Clipboard {
                    self.set_clip_search_focus(false);
                }
                if tab == IslandTab::Scratchpad && self.notes_view_snippets {
                    self.ensure_snippets_loaded();
                }
                if let Ok(mut s) = self.state.lock() {
                    s.active_tab = tab;
                    s.dirty_island = true;
                }
                self.local_tab = tab;
                self.snap_cache = None;
            }
            HitAction::OpenSettings | HitAction::OpenAgentSettings => {
                self.open_settings_with_drop();
            }
            HitAction::CycleSurface => {
                if let Ok(mut s) = self.state.lock() {
                    let cur = s.config.surface;
                    let idx = SurfaceStyle::ALL
                        .iter()
                        .position(|&st| st == cur)
                        .unwrap_or(0);
                    let next = SurfaceStyle::ALL[(idx + 1) % SurfaceStyle::ALL.len()];
                    s.config.surface = next;
                    let _ = s.config.save();
                    s.push_notice(
                        "Surface Style",
                        format!("Switched to {}", next.label()),
                        None,
                        NoticeKind::Info,
                    );
                    s.mark_all_dirty();
                }
            }
            HitAction::MediaPrev => {
                if let Ok(mut s) = self.state.lock() {
                    s.media.push_command(MediaCommand::Prev);
                }
            }
            HitAction::MediaPlayPause => {
                if let Ok(mut s) = self.state.lock() {
                    s.media.push_command(MediaCommand::PlayPause);
                }
            }
            HitAction::MediaNext => {
                if let Ok(mut s) = self.state.lock() {
                    s.media.push_command(MediaCommand::Next);
                }
            }
            HitAction::ToggleMasterMute => {
                if let Ok(mut s) = self.state.lock() {
                    s.audio.push_command(AudioCommand::ToggleMasterMute);
                }
            }
            HitAction::ToggleLyrics => {
                let mut turned_on = false;
                if let Ok(mut s) = self.state.lock() {
                    if !s.config.lyrics_enabled {
                        s.config.lyrics_enabled = true;
                        let _ = s.config.save();
                        turned_on = true;
                    }
                    s.mark_all_dirty();
                }
                self.show_lyrics = if turned_on { true } else { !self.show_lyrics };
                self.local_dirty = true;
            }
            HitAction::ToggleMusicBackground => {
                if let Ok(mut s) = self.state.lock() {
                    s.config.music_background = match s.config.music_background {
                        MusicBackgroundStyle::AlbumColours => MusicBackgroundStyle::Plain,
                        MusicBackgroundStyle::Plain => MusicBackgroundStyle::AlbumColours,
                    };
                    let _ = s.config.save();
                    s.mark_all_dirty();
                }
                self.local_dirty = true;
            }
            HitAction::ToggleKeepAwake => {
                let new_val = if let Ok(mut s) = self.state.lock() {
                    let v = !s.keep_awake_active;
                    s.keep_awake_active = v;
                    s.config.keep_awake_enabled = v;
                    let _ = s.config.save();
                    s.push_notice(
                        "Keep Awake",
                        if v {
                            "Display sleep prevented"
                        } else {
                            "Normal sleep restored"
                        },
                        None,
                        NoticeKind::Power,
                    );
                    s.mark_all_dirty();
                    v
                } else {
                    return;
                };
                quick_tools::apply_keep_awake(new_val);
            }
            HitAction::TriggerSnip => {
                self.set_expanded(false, false);
                quick_tools::trigger_screenshot_snip();
            }
            HitAction::PickColor => {
                let my_key = self.monitor_key();
                self.set_expanded(false, false);
                if let Ok(mut s) = self.state.lock() {
                    s.request_color_picker = true;
                    s.set_island_expanded_for(my_key, false);
                    s.dirty_island = true;
                }
            }
            HitAction::ToggleDarkMode => {
                let res = quick_tools::toggle_windows_dark_mode();
                if let Ok(mut s) = self.state.lock() {
                    match res {
                        Ok(is_dark) => {
                            s.push_notice(
                                "Windows Theme",
                                if is_dark {
                                    "Dark Mode enabled"
                                } else {
                                    "Light Mode enabled"
                                },
                                None,
                                NoticeKind::Info,
                            );
                        }
                        Err(e) => {
                            s.push_notice("Theme Toggle", e, None, NoticeKind::Warning);
                        }
                    }
                    s.mark_all_dirty();
                }
            }
            HitAction::ToggleVpn(name) => {
                vpn::toggle_vpn_async(self.state.clone(), name);
            }
            HitAction::OpenVpnSettings => {
                vpn::open_vpn_settings();
            }
            HitAction::ToggleMicMute => {
                if let Ok(mut s) = self.state.lock() {
                    let next_muted = !s.audio.mic_muted;
                    s.audio.mic_muted = next_muted;
                    s.audio.push_command(AudioCommand::ToggleMicMute);
                    s.push_notice(
                        "Microphone",
                        if next_muted {
                            "Mic muted"
                        } else {
                            "Mic unmuted"
                        },
                        None,
                        NoticeKind::Info,
                    );
                    s.mark_all_dirty();
                }
            }
            HitAction::EmptyRecycleBin => {
                let st = self.state.clone();
                let _ = std::thread::spawn(move || {
                    quick_tools::empty_recycle_bin();
                    notifications::push_toast(
                        &st,
                        "Recycle Bin",
                        "Emptied",
                        None,
                        NoticeKind::Success,
                    );
                });
            }
            HitAction::LockScreen => {
                quick_tools::lock_workstation();
            }
            HitAction::ToggleDnd => {
                if let Ok(mut s) = self.state.lock() {
                    let next = !s.dnd_active;
                    s.dnd_active = next;
                    s.config.dnd_active = next;
                    let _ = s.config.save();
                    s.push_notice(
                        "Focus / DND",
                        if next {
                            "Notifications silenced"
                        } else {
                            "Notifications restored"
                        },
                        None,
                        NoticeKind::Info,
                    );
                    s.mark_all_dirty();
                }
                self.snap_cache = None;
                self.local_dirty = true;
            }
            HitAction::TriggerScreenRecord => {
                self.set_expanded(false, false);
                quick_tools::trigger_screen_recorder();
            }
            HitAction::ToggleHotspot => {
                quick_tools::toggle_mobile_hotspot();
                notifications::push_toast(
                    &self.state,
                    "Mobile Hotspot",
                    "Toggling hotspot...",
                    None,
                    NoticeKind::Info,
                );
            }
            HitAction::SnapWindow(layout) => {
                let my_key = self.monitor_key();
                let ok = window_snap::snap_target_window(layout, my_key);
                if !ok {
                    notifications::push_toast(
                        &self.state,
                        "Window Snap",
                        "No eligible window to snap",
                        None,
                        NoticeKind::Info,
                    );
                }
            }
            HitAction::OpenNotification {
                app,
                title,
                activation,
            } => {
                let running_apps = self
                    .state
                    .lock()
                    .ok()
                    .map(|mut s| {
                        s.active_notice = None;
                        s.dirty_island = true;
                        s.running_apps.clone()
                    })
                    .unwrap_or_default();
                wpn_activate::activate_notification(app, title, activation, running_apps);
                self.set_expanded(false, false);
            }
            HitAction::DismissNotification(id) => {
                notifications::dismiss_by_id(&self.state, id);
            }
            HitAction::ClearAllNotifications => {
                self.notif_scroll_y = 0.0;
                self.notif_scroll_target = None;
                self.notif_app_filter = None;
                notifications::clear_all(&self.state);
            }
            HitAction::SetNotifAppFilter(app) => {
                if self.notif_app_filter != app {
                    self.notif_app_filter = app;
                    self.notif_scroll_y = 0.0;
                    self.notif_scroll_target = None;
                    self.local_dirty = true;
                }
            }
            HitAction::ToggleNotifViewMode => {
                self.notif_scroll_y = 0.0;
                self.notif_scroll_target = None;
                if let Ok(mut s) = self.state.lock() {
                    s.config.notification_view_mode = s.config.notification_view_mode.toggle();
                    let _ = s.config.save();
                    s.dirty_island = true;
                }
                self.local_dirty = true;
            }
            HitAction::OpenShelfFile(idx) => {
                let path = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|s| s.shelf_files.get(idx).map(|f| f.path.clone()));
                if let Some(p) = path {
                    files_shelf::open_file_default(Path::new(&p));
                }
            }
            HitAction::RevealShelfFile(idx) => {
                let path = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|s| s.shelf_files.get(idx).map(|f| f.path.clone()));
                if let Some(p) = path {
                    files_shelf::open_path_in_explorer(Path::new(&p));
                }
            }
            HitAction::RemoveShelfFile(idx) => {
                if let Ok(mut s) = self.state.lock() {
                    s.remove_shelf_file(idx);
                }
            }
            HitAction::CopyShelfFilePath(idx) => {
                let path = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|s| s.shelf_files.get(idx).map(|f| f.path.clone()));
                if let Some(p) = path {
                    let _ = clipboard::set_clipboard_text(&p);
                    notifications::push_toast(
                        &self.state,
                        "Path Copied",
                        p,
                        None,
                        NoticeKind::Clipboard,
                    );
                }
            }
            HitAction::ZipShelfFile(idx) => {
                let path = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|s| s.shelf_files.get(idx).map(|f| f.path.clone()));
                if let Some(p) = path {
                    let st = self.state.clone();
                    let _ = std::thread::Builder::new()
                        .name("nm-zip".into())
                        .spawn(move || match quick_tools::archive_path_to_zip(&p) {
                            Ok(zip_path) => {
                                let name = Path::new(&zip_path)
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| zip_path.clone());
                                if let Ok(mut s) = st.lock() {
                                    s.add_shelf_file(zip_path);
                                    s.push_notice("Archived", name, None, NoticeKind::Success);
                                }
                            }
                            Err(err) => {
                                notifications::push_toast(
                                    &st,
                                    "Zip Failed",
                                    err,
                                    None,
                                    NoticeKind::Warning,
                                );
                            }
                        });
                }
            }
            HitAction::SendShelfFileToPhone(_idx) => {
                self.show_qr = true;
                let url = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|s| s.send_to_phone_url.clone());
                if let Some(u) = url {
                    if let Some(matrix) = files_shelf::qr_matrix_for_url(&u) {
                        self.qr_cache = Some((u, matrix));
                    }
                }
                self.local_dirty = true;
            }
            HitAction::ToggleSendToPhoneQr => {
                self.show_qr = !self.show_qr;
                if self.show_qr {
                    let url = self
                        .state
                        .lock()
                        .ok()
                        .and_then(|s| s.send_to_phone_url.clone());
                    if let Some(u) = url {
                        if let Some(matrix) = files_shelf::qr_matrix_for_url(&u) {
                            self.qr_cache = Some((u, matrix));
                        }
                    }
                }
            }
            HitAction::CopySendToPhoneUrl => {
                let url = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|s| s.send_to_phone_url.clone());
                if let Some(u) = url {
                    let _ = clipboard::set_clipboard_text(&u);
                    notifications::push_toast(
                        &self.state,
                        "Send to Phone",
                        format!("Copied {u}"),
                        None,
                        NoticeKind::Clipboard,
                    );
                }
            }
            HitAction::ClearShelfFiles => {
                self.files_offset = 0;
                if let Ok(mut s) = self.state.lock() {
                    s.clear_shelf_files();
                }
            }
            HitAction::CopyClipboardItem(idx) => {
                let item = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|mut s| s.promote_clipboard_item(idx));
                if let Some(it) = item {
                    let _ = crate::services::clipboard::copy_clipboard_item(&it);
                    self.reset_clip_scroll();
                    self.local_dirty = true;
                    notifications::push_toast(
                        &self.state,
                        "Copied",
                        it.preview,
                        None,
                        NoticeKind::Clipboard,
                    );
                }
            }
            HitAction::TogglePinClipboard(idx) => {
                if let Ok(mut s) = self.state.lock() {
                    if let Some(it) = s.clipboard.get_mut(idx) {
                        it.pinned = !it.pinned;
                        s.dirty_island = true;
                    }
                }
            }
            HitAction::ClearClipboard => {
                self.reset_clip_scroll();
                if let Ok(mut s) = self.state.lock() {
                    let filter = self.clip_filter;
                    match filter {
                        ClipboardFilter::All => s.clipboard.retain(|c| c.pinned),
                        _ => s.clipboard.retain(|c| c.pinned || !filter.matches(c)),
                    }
                    s.dirty_island = true;
                }
                self.local_dirty = true;
            }
            HitAction::SetClipboardFilter(f) => {
                if self.clip_filter != f {
                    self.clip_filter = f;
                    self.reset_clip_scroll();
                    self.local_dirty = true;
                }
            }
            HitAction::ToggleClipboardViewMode => {
                self.reset_clip_scroll();
                if let Ok(mut s) = self.state.lock() {
                    s.config.clipboard_view_mode = s.config.clipboard_view_mode.toggle();
                    let _ = s.config.save();
                    s.dirty_island = true;
                }
                self.local_dirty = true;
            }
            HitAction::FocusClipboardSearch => {
                self.set_clip_search_focus(true);
            }
            HitAction::ClearClipboardSearch => {
                if let Ok(mut s) = self.state.lock() {
                    s.clipboard_search.clear();
                    s.dirty_island = true;
                }
                self.reset_clip_scroll();
                self.snap_cache = None;
                self.local_dirty = true;
            }
            HitAction::TimerSetMode(mode) => {
                if let Ok(mut s) = self.state.lock() {
                    s.timer.set_mode(mode);
                    s.dirty_island = true;
                    s.dirty_taskbar = true;
                }
            }
            HitAction::TimerToggle => {
                if let Ok(mut s) = self.state.lock() {
                    s.timer.toggle_running();
                    s.dirty_island = true;
                    s.dirty_taskbar = true;
                }
            }
            HitAction::TimerReset => {
                if let Ok(mut s) = self.state.lock() {
                    s.timer.reset();
                    s.dirty_island = true;
                    s.dirty_taskbar = true;
                }
            }
            HitAction::TimerPreset(secs) => {
                if let Ok(mut s) = self.state.lock() {
                    s.timer.set_preset(secs);
                    s.dirty_island = true;
                    s.dirty_taskbar = true;
                }
            }
            HitAction::ToggleEyeCare => {
                if let Ok(mut s) = self.state.lock() {
                    let next = !s.config.eye_care_enabled;
                    s.config.eye_care_enabled = next;
                    if !next {
                        s.eye_care_elapsed_sec = 0;
                        s.eye_care_break_remaining_sec = 0;
                    }
                    let interval_min = s.config.eye_care_interval_min.max(5);
                    let _ = s.config.save();
                    s.push_notice(
                        "20-20-20 Eye Care",
                        if next {
                            format!("Enabled · every {interval_min}m")
                        } else {
                            "Disabled".to_string()
                        },
                        None,
                        NoticeKind::Timer,
                    );
                    s.mark_all_dirty();
                }
                self.snap_cache = None;
                self.local_dirty = true;
            }
            HitAction::SysSelectSubTab(sub) => {
                self.sys_sub_tab = sub;
                self.sys_offset = 0;
            }
            HitAction::KillProcess(pid) => {
                let res = system_monitor::kill_process_by_pid(pid);
                match res {
                    Ok(()) => {
                        notifications::push_toast(
                            &self.state,
                            "Process Terminated",
                            format!("PID {pid} closed"),
                            None,
                            NoticeKind::Success,
                        );
                    }
                    Err(err) => {
                        notifications::push_toast(
                            &self.state,
                            "Protected / Failed",
                            err,
                            None,
                            NoticeKind::Warning,
                        );
                    }
                }
            }
            HitAction::OpenLocalPort(port) => {
                system_monitor::open_localhost_port(port);
                notifications::push_toast(
                    &self.state,
                    "Localhost",
                    format!("Opening http://localhost:{port}"),
                    None,
                    NoticeKind::Info,
                );
            }
            HitAction::SetNotesMode(show_snippets) => {
                self.notes_view_snippets = show_snippets;
                if show_snippets {
                    self.ensure_snippets_loaded();
                }
                self.local_dirty = true;
            }
            HitAction::CopySnippet(id) => {
                self.ensure_snippets_loaded();
                if let Some(snip) = self.snippets_cache.iter().find(|s| s.id == id).cloned() {
                    let _ = clipboard::set_clipboard_text(&snip.content);
                    notifications::push_toast(
                        &self.state,
                        "Snippet copied",
                        format!("{} · {}", snip.trigger, snip.title),
                        None,
                        NoticeKind::Clipboard,
                    );
                }
            }
            HitAction::AddSnippetFromClip => {
                self.ensure_snippets_loaded();
                let clip_txt = self.state.lock().ok().and_then(|s| {
                    s.clipboard
                        .iter()
                        .find(|c| c.image_png.is_none() && !c.text.trim().is_empty())
                        .map(|c| c.text.clone())
                });
                if let Some(content) = clip_txt {
                    let first_line = content
                        .trim()
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("Snippet")
                        .trim();
                    let title: String = first_line.chars().take(28).collect();
                    let slug: String = first_line
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric())
                        .take(8)
                        .collect::<String>()
                        .to_ascii_lowercase();
                    let trigger = if slug.is_empty() {
                        format!("/clip{}", self.snippets_cache.len() + 1)
                    } else {
                        format!("/{slug}")
                    };
                    self.snippets_cache = snippets::add_snippet(
                        trigger.clone(),
                        title.clone(),
                        content,
                        "Saved".into(),
                    );
                    self.snippets_offset = self.snippets_cache.len().saturating_sub(4);
                    self.local_dirty = true;
                    notifications::push_toast(
                        &self.state,
                        "Snippet saved",
                        format!("{trigger} · {title}"),
                        None,
                        NoticeKind::Success,
                    );
                } else {
                    notifications::push_toast(
                        &self.state,
                        "Snippets",
                        "Copy some text first to save a snippet",
                        None,
                        NoticeKind::Info,
                    );
                }
            }
            HitAction::DeleteSnippet(id) => {
                self.snippets_cache = snippets::delete_snippet(id);
                let max_off = self.snippets_cache.len().saturating_sub(4);
                self.snippets_offset = self.snippets_offset.min(max_off);
                self.local_dirty = true;
            }
            HitAction::SelectScratchTab(idx) => {
                if let Ok(mut s) = self.state.lock() {
                    if idx < s.scratchpad.tabs.len() {
                        s.scratchpad.active_tab = idx;
                        s.dirty_island = true;
                    }
                }
            }
            HitAction::AddScratchTab => {
                if let Ok(mut s) = self.state.lock() {
                    if s.scratchpad.tabs.len() < 6 {
                        let num = s.scratchpad.tabs.len() + 1;
                        s.scratchpad.tabs.push(crate::state::ScratchTab {
                            title: format!("Note {num}"),
                            content: String::new(),
                        });
                        s.scratchpad.active_tab = s.scratchpad.tabs.len() - 1;
                        let _ = scratchpad::save_scratchpad(&s.scratchpad);
                        s.dirty_island = true;
                    }
                }
            }
            HitAction::ScratchPasteClip => {
                if let Ok(mut s) = self.state.lock() {
                    let clip_txt = s.clipboard.first().map(|c| c.text.clone());
                    if let Some(txt) = clip_txt {
                        let idx = s.scratchpad.active_tab;
                        if let Some(tab) = s.scratchpad.tabs.get_mut(idx) {
                            if !tab.content.is_empty() && !tab.content.ends_with('\n') {
                                tab.content.push('\n');
                            }
                            tab.content.push_str(txt.trim());
                            let _ = scratchpad::save_scratchpad(&s.scratchpad);
                            s.dirty_island = true;
                        }
                    } else {
                        s.push_notice(
                            "Scratchpad",
                            "Clipboard history is empty",
                            None,
                            NoticeKind::Info,
                        );
                    }
                }
            }
            HitAction::ScratchCopy => {
                let text = self.state.lock().ok().and_then(|s| {
                    s.scratchpad
                        .tabs
                        .get(s.scratchpad.active_tab)
                        .map(|t| t.content.clone())
                });
                if let Some(t) = text {
                    if !t.is_empty() {
                        let _ = clipboard::set_clipboard_text(&t);
                        notifications::push_toast(
                            &self.state,
                            "Scratchpad",
                            "Note copied to clipboard",
                            None,
                            NoticeKind::Clipboard,
                        );
                    }
                }
            }
            HitAction::ScratchClear => {
                if let Ok(mut s) = self.state.lock() {
                    let idx = s.scratchpad.active_tab;
                    if let Some(tab) = s.scratchpad.tabs.get_mut(idx) {
                        tab.content.clear();
                        let _ = scratchpad::save_scratchpad(&s.scratchpad);
                        s.dirty_island = true;
                    }
                }
            }
            HitAction::ScratchSave => {
                let res = self
                    .state
                    .lock()
                    .ok()
                    .map(|s| scratchpad::save_scratchpad(&s.scratchpad));
                match res {
                    Some(Ok(())) => {
                        notifications::push_toast(
                            &self.state,
                            "Scratchpad",
                            "Notes saved",
                            None,
                            NoticeKind::Success,
                        );
                    }
                    Some(Err(e)) => {
                        notifications::push_toast(
                            &self.state,
                            "Save Failed",
                            e,
                            None,
                            NoticeKind::Warning,
                        );
                    }
                    None => {}
                }
            }
            HitAction::FocusCall {
                window,
                pid,
                exe_path,
            } => {
                use windows::Win32::UI::WindowsAndMessaging::IsWindow;
                let hwnd = windows::Win32::Foundation::HWND(window as *mut core::ffi::c_void);
                if window != 0 && unsafe { IsWindow(hwnd).as_bool() } {
                    crate::win32::taskbar_ctrl::focus_hwnd_force(hwnd);
                } else if pid != 0 {
                    crate::win32::taskbar_ctrl::activate_background_app(pid, &exe_path);
                } else if !exe_path.trim().is_empty() {
                    // Single-instance call apps hand a second launch to the
                    // running instance, which shows its window.
                    crate::win32::taskbar_ctrl::launch_exe(&exe_path);
                }
                self.set_expanded(false, false);
            }
            HitAction::FocusAgent { source, detail } => {
                let running_apps = self
                    .state
                    .lock()
                    .ok()
                    .map(|s| s.running_apps.clone())
                    .unwrap_or_default();
                if !wpn_activate::focus_agent_app(&source, &detail, &running_apps) {
                    launch_app_by_name(&source);
                }
                self.set_expanded(false, false);
            }
            HitAction::ClearAgents => {
                self.agents_offset = 0;
                ai_agents::clear_sessions(&self.state);
            }
            HitAction::ClearFinishedAgents => {
                self.agents_offset = 0;
                if let Ok(mut s) = self.state.lock() {
                    s.clear_finished_agents();
                }
                self.snap_cache = None;
                self.local_dirty = true;
            }
            HitAction::AgentCopyContext {
                source,
                status,
                last_event,
                detail,
            } => {
                let git = git_context::extract_workspace_dir(&detail)
                    .and_then(|dir| git_context::get_git_context_cached(&dir));
                let prompt = git_context::build_agent_context_prompt(
                    &source,
                    &status,
                    &last_event,
                    &detail,
                    git.as_ref(),
                );
                let _ = clipboard::set_clipboard_text(&prompt);
                if let Ok(mut s) = self.state.lock() {
                    s.add_clipboard_item(prompt, false);
                    s.push_notice(
                        "Context Copied",
                        format!("{source} · {status}"),
                        None,
                        NoticeKind::Clipboard,
                    );
                }
            }
            HitAction::AgentOpenTerminal(dir) => {
                git_context::open_terminal_at(&dir);
                self.set_expanded(false, false);
            }
            HitAction::AgentOpenEditor(dir) => {
                git_context::open_editor_at(&dir);
                self.set_expanded(false, false);
            }
            HitAction::ToggleSessionMute(pid) => {
                if let Ok(mut s) = self.state.lock() {
                    s.audio.push_command(AudioCommand::ToggleSessionMute(pid));
                }
            }
            HitAction::MixerPage(delta) => {
                let total = self
                    .state
                    .lock()
                    .map(|s| s.audio.sessions.len())
                    .unwrap_or(0);
                let max_off = total.saturating_sub(4);
                self.mixer_offset =
                    (self.mixer_offset as i32 + delta).clamp(0, max_off as i32) as usize;
            }
            HitAction::OpenDownload(idx) => {
                let path = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|s| s.downloads.get(idx).map(|d| d.path.clone()));
                if let Some(p) = path {
                    files_shelf::open_file_default(Path::new(&p));
                }
            }
            HitAction::RevealDownload(idx) => {
                let path = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|s| s.downloads.get(idx).map(|d| d.path.clone()));
                if let Some(p) = path {
                    files_shelf::open_path_in_explorer(Path::new(&p));
                }
            }
            HitAction::OpenDownloadsFolder => {
                if let Some(dir) = downloads::downloads_dir() {
                    files_shelf::open_path_in_explorer(&dir);
                }
            }
            HitAction::ToggleTaskbarPosition => {
                if let Ok(mut s) = self.state.lock() {
                    let next = cycle_taskbar_position(s.config.taskbar_position);
                    s.config.taskbar_position = next;
                    let _ = s.config.save();
                    s.push_notice(
                        "Taskbar",
                        format!("Moved to {}", next.label()),
                        None,
                        NoticeKind::Info,
                    );
                    s.mark_all_dirty();
                }
            }
            HitAction::ToggleGamerOverlay => {
                if let Ok(mut s) = self.state.lock() {
                    let next = !s.config.gamer_overlay_enabled;
                    s.config.gamer_overlay_enabled = next;
                    if next {
                        s.config.gamer_show_everywhere = true;
                    }
                    let _ = s.config.save();
                    s.push_notice(
                        "Telemetry HUD",
                        if next {
                            "Overlay enabled"
                        } else {
                            "Overlay hidden"
                        },
                        None,
                        NoticeKind::Info,
                    );
                    s.mark_all_dirty();
                }
            }
            HitAction::ToggleShape => {
                if let Ok(mut s) = self.state.lock() {
                    s.config.shape = match s.config.shape {
                        IslandShape::Island => IslandShape::Notch,
                        IslandShape::Notch => IslandShape::Island,
                    };
                    let lbl = s.config.shape.label();
                    let _ = s.config.save();
                    s.push_notice(
                        "Island Shape",
                        format!("Switched to {lbl}"),
                        None,
                        NoticeKind::Info,
                    );
                    s.mark_all_dirty();
                }
            }
            HitAction::SetPowerPlan(plan) => {
                let clamped = plan.min(2);
                let label = system_monitor::apply_power_plan_async(clamped, self.state.clone());
                if let Ok(mut s) = self.state.lock() {
                    s.stats.power_plan = Some(clamped);
                    s.push_notice("Power Plan", label, None, NoticeKind::Power);
                    s.dirty_island = true;
                }
            }
            HitAction::MediaSeekBar
            | HitAction::MasterVolumeBar
            | HitAction::VerticalMasterVolumeBar
            | HitAction::VerticalBrightnessBar(_)
            | HitAction::SessionVolumeBar(_) => {}
        }
    }
}

unsafe extern "system" fn island_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEACTIVATE => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<IslandInner>;
            if !ptr.is_null() {
                if let Ok(inner) = (&*ptr).try_borrow() {
                    if inner.clip_search_focused {
                        return LRESULT(MA_ACTIVATE as isize);
                    }
                }
            }
            return LRESULT(MA_NOACTIVATE as isize);
        }
        _ => {}
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<IslandInner>;
    if !ptr.is_null() {
        let cell = &*ptr;
        if let Ok(mut inner) = cell.try_borrow_mut() {
            match msg {
                WM_NCHITTEST => {
                    if !inner.expanded && inner.openness.value < STEALTH_SWITCH_OPENNESS {
                        let my_key = inner.monitor_key();
                        let force_stealth = inner.state.lock().ok().is_some_and(|s| {
                            let st = s.monitor_state(my_key);
                            is_force_stealth(&s.config, st.fullscreen, st.maximized)
                        });
                        if force_stealth {
                            return LRESULT(HTTRANSPARENT as isize);
                        }
                    }
                    let sx = (lparam.0 & 0xFFFF) as i16 as i32;
                    let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    let lx = sx as f32 - inner.win_x as f32;
                    let ly = sy as f32 - inner.win_y as f32;
                    let in_body = lx >= inner.body_local_x - 2.0
                        && lx <= inner.body_local_x + inner.body_local_w + 2.0
                        && ly >= inner.body_local_y - 2.0
                        && ly <= inner.body_local_y + inner.body_local_h + 2.0;
                    let in_orbit = inner.openness.value > 0.15
                        && inner.hit_regions.iter().any(|r| r.contains(lx, ly));
                    if in_body || in_orbit {
                        return LRESULT(HTCLIENT as isize);
                    }
                    return LRESULT(HTTRANSPARENT as isize);
                }
                WM_MOUSEMOVE => {
                    let x = (lparam.0 & 0xFFFF) as i16 as f32;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    inner.handle_mouse_move(x, y);
                    return LRESULT(0);
                }
                WM_MOUSELEAVE => {
                    inner.handle_mouse_leave();
                    return LRESULT(0);
                }
                WM_LBUTTONDOWN => {
                    let x = (lparam.0 & 0xFFFF) as i16 as f32;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    inner.handle_lbutton_down(x, y);
                    return LRESULT(0);
                }
                WM_LBUTTONUP => {
                    inner.handle_lbutton_up();
                    return LRESULT(0);
                }
                WM_CAPTURECHANGED => {
                    inner.dragging = None;
                    return LRESULT(0);
                }
                WM_RBUTTONDOWN => {
                    let x = (lparam.0 & 0xFFFF) as i16 as f32;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                    inner.handle_rbutton_down(x, y);
                    return LRESULT(0);
                }
                WM_MOUSEWHEEL => {
                    let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                    inner.handle_mouse_wheel(delta);
                    return LRESULT(0);
                }
                WM_MOUSEHWHEEL_MSG => {
                    let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                    inner.handle_mouse_hwheel(delta);
                    return LRESULT(0);
                }
                WM_KEYDOWN => {
                    if inner.handle_key_down((wparam.0 & 0xFFFF) as u16) {
                        return LRESULT(0);
                    }
                }
                WM_CHAR => {
                    if inner.handle_char(wparam.0 as u32) {
                        return LRESULT(0);
                    }
                }
                WM_KILLFOCUS => {
                    if inner.clip_search_focused {
                        inner.set_clip_search_focus(false);
                    }
                    return LRESULT(0);
                }
                WM_DROPFILES => {
                    let hdrop = HDROP(wparam.0 as *mut std::ffi::c_void);
                    inner.handle_drop_files(hdrop);
                    return LRESULT(0);
                }
                WM_DISPLAYCHANGE | WM_DPICHANGED => {
                    inner.refresh_monitor(true);
                    inner.local_dirty = true;
                    return LRESULT(0);
                }
                WM_APP_FG_SWITCH => {
                    let states = crate::win32::dpi::detect_all_monitor_states();
                    let fg_changed = inner
                        .state
                        .lock()
                        .map(|mut s| s.update_monitor_states(states))
                        .unwrap_or(false);
                    if fg_changed {
                        inner.local_dirty = true;
                    }
                    inner.fg_watch_until = Some(Instant::now() + Duration::from_millis(600));
                    inner.needs_topmost_reassert = true;
                    inner.reassert_topmost("fg_hook");
                    return LRESULT(0);
                }
                WM_WINDOWPOSCHANGED => {
                    if !inner.in_topmost_reassert && inner.visible && lparam.0 != 0 {
                        let wp = &*(lparam.0 as *const WINDOWPOS);
                        if (wp.flags.0 & SWP_NOZORDER.0) == 0
                            && (wp.flags.0 & SWP_HIDEWINDOW.0) == 0
                            && wp.hwndInsertAfter != HWND_TOPMOST
                        {
                            diag_log(&format!(
                                "WM_WINDOWPOSCHANGED insertAfter=0x{:x} flags=0x{:x}",
                                wp.hwndInsertAfter.0 as isize, wp.flags.0
                            ));
                            inner.fg_watch_until =
                                Some(Instant::now() + Duration::from_millis(400));
                            inner.needs_topmost_reassert = true;
                            inner.reassert_topmost("wpos_changed");
                        }
                    }
                }
                _ => {}
            }
        }
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// ============================================================================
// Core Direct2D Rendering Pipeline
// ============================================================================

#[inline]
pub(crate) fn launch_app_by_name(app_name: &str) {
    let needle = app_name.trim().to_ascii_lowercase();
    let app_key = canonical_app_key(app_name);
    if needle.is_empty() {
        return;
    }

    // 1. Search Start Menu shortcuts (.lnk / .exe) recursively
    let mut roots = Vec::new();
    if let Ok(p) = std::env::var("APPDATA") {
        roots.push(
            std::path::PathBuf::from(p)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    if let Ok(p) = std::env::var("ProgramData") {
        roots.push(
            std::path::PathBuf::from(p)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }

    fn find_shortcut(
        dir: &std::path::Path,
        needle: &str,
        app_key: &str,
        depth: usize,
    ) -> Option<String> {
        if depth > 4 {
            return None;
        }
        let entries = std::fs::read_dir(dir).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(hit) = find_shortcut(&path, needle, app_key, depth + 1) {
                    return Some(hit);
                }
            } else {
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if !stem.is_empty()
                    && (stem.contains(needle)
                        || needle.contains(&stem)
                        || (!app_key.is_empty() && canonical_app_key(&stem) == app_key))
                {
                    return Some(path.to_string_lossy().into_owned());
                }
            }
        }
        None
    }

    for root in roots {
        if let Some(path) = find_shortcut(&root, &needle, &app_key, 0) {
            crate::win32::taskbar_ctrl::launch_exe(&path);
            return;
        }
    }

    // 2. UWP / Microsoft Store fallback (e.g. Armoury Crate, Settings, Mail, etc.)
    use std::os::windows::process::CommandExt;
    let escaped = needle.replace('\'', "''");
    let ps_cmd = format!(
        "(Get-StartApps | Where-Object {{ $_.Name.ToLower().Contains('{escaped}') }} | Select-Object -First 1 -ExpandProperty AppID)"
    );
    if let Ok(out) = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps_cmd])
        .creation_flags(0x0800_0000)
        .output()
    {
        let app_id = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !app_id.is_empty() {
            let _ = std::process::Command::new("explorer.exe")
                .arg(format!("shell:AppsFolder\\{app_id}"))
                .creation_flags(0x0800_0000)
                .spawn();
        }
    }
}

fn aligned_win_x(
    mon: MonitorRect,
    alignment: IslandAlignment,
    win_w: i32,
    pad_x: f32,
    dpi_scale: f32,
) -> i32 {
    let margin = (28.0 * dpi_scale).round() as i32;
    let pad = pad_x.round() as i32;
    match alignment {
        IslandAlignment::Left => mon.left + margin - pad,
        IslandAlignment::Center => mon.left + (mon.width() - win_w) / 2,
        IslandAlignment::Right => mon.right - win_w - margin + pad,
    }
}

/// Slightly underdamped spring (~1.035 organic overshoot) for iOS/macOS liquid-drop morphing.
pub(super) fn step_liquid_drop_spring(
    spring: &mut SpringVal,
    dt: f32,
    speed: AnimationSpeed,
    reduce_motion: bool,
) -> bool {
    if spring.is_settled() {
        if spring.value != spring.target {
            spring.value = spring.target;
            spring.velocity = 0.0;
            return true;
        }
        return false;
    }
    if reduce_motion {
        spring.value = spring.target;
        spring.velocity = 0.0;
        return true;
    }

    let dt = dt.clamp(0.001, 0.05);
    // Damping ratio ~0.72 yields ~3.5% organic Apple Dynamic Island overshoot then smooth settle
    let (stiffness, damping) = match speed {
        AnimationSpeed::Relaxed => (190.0_f32, 19.8_f32),
        AnimationSpeed::Normal => (320.0_f32, 25.8_f32),
        AnimationSpeed::Quick => (480.0_f32, 31.6_f32),
    };
    let sub_dt = dt * 0.5;
    for _ in 0..2 {
        let force = (spring.target - spring.value) * stiffness;
        let damp = spring.velocity * damping;
        spring.velocity += (force - damp) * sub_dt;
        spring.value += spring.velocity * sub_dt;
    }
    if spring.is_settled() {
        spring.value = spring.target;
        spring.velocity = 0.0;
    }
    true
}

// Small Formatting & Color Utilities
// ============================================================================

#[inline]
pub(super) fn is_hovered(hover_pos: Option<(f32, f32)>, x: f32, y: f32, w: f32, h: f32) -> bool {
    match hover_pos {
        Some((px, py)) => px >= x && px <= x + w && py >= y && py <= y + h,
        None => false,
    }
}

#[inline]
pub(super) fn push_hit(
    hits: &mut Option<&mut Vec<HitRegion>>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    action: HitAction,
) {
    if let Some(list) = hits.as_mut() {
        list.push(HitRegion { x, y, w, h, action });
    }
}

pub(super) fn notice_kind_color(kind: NoticeKind, palette: &SurfacePalette) -> Rgba {
    match kind {
        NoticeKind::Success | NoticeKind::Timer => palette.success,
        NoticeKind::Warning | NoticeKind::Power => palette.warning,
        NoticeKind::Obs => palette.danger,
        _ => palette.accent,
    }
}

pub(super) fn notice_kind_icon(kind: NoticeKind) -> IconId {
    match kind {
        NoticeKind::Volume => IconId::VolumeHigh,
        NoticeKind::Brightness => IconId::Brightness,
        NoticeKind::Media => IconId::Music,
        NoticeKind::Agent => IconId::Terminal,
        NoticeKind::Timer => IconId::Timer,
        NoticeKind::Clipboard => IconId::Clipboard,
        NoticeKind::Obs => IconId::Monitor,
        NoticeKind::Power => IconId::Battery,
        NoticeKind::Success => IconId::Sparkles,
        NoticeKind::Warning => IconId::Bell,
        NoticeKind::Notification | NoticeKind::Info => IconId::Bell,
    }
}

pub(super) fn metric_load_color(pct: f32, palette: &SurfacePalette) -> Rgba {
    if pct >= 85.0 {
        palette.danger
    } else if pct >= 60.0 {
        palette.warning
    } else {
        palette.success
    }
}

pub(super) fn format_mmss(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{m}:{s:02}")
}

pub(super) fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

pub(super) fn format_kbps(kbps: f32) -> String {
    if kbps >= 1024.0 {
        format!("{:.1}M", kbps / 1024.0)
    } else if kbps >= 10.0 {
        format!("{:.0}K", kbps)
    } else {
        format!("{:.1}K", kbps.max(0.0))
    }
}

pub(super) fn parse_hex_rgba(hex: &str) -> Option<Rgba> {
    let s = hex.strip_prefix('#').unwrap_or(hex);
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(Rgba::from_rgb_u8(r, g, b))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WheelZone {
    OrbitControls,
    TabStrip,
    SectionBody,
}

#[inline]
fn tab_strip_divider_y(body_local_y: f32, dpi_scale: f32, open_size_percent: u32) -> f32 {
    let open_scale = (open_size_percent as f32 / 100.0).clamp(0.80, 2.00);
    let content_scale = dpi_scale * (1.0 + (open_scale - 1.0) * 0.85);
    body_local_y + 4.0 * dpi_scale + 37.0 * content_scale
}

#[inline]
fn classify_wheel_zone(
    hover_pos: Option<(f32, f32)>,
    body_local_x: f32,
    body_local_w: f32,
    divider_y: f32,
) -> WheelZone {
    match hover_pos {
        Some((hx, hy)) => {
            if hx < body_local_x || hx > body_local_x + body_local_w {
                WheelZone::OrbitControls
            } else if hy < divider_y {
                WheelZone::TabStrip
            } else {
                WheelZone::SectionBody
            }
        }
        None => WheelZone::TabStrip,
    }
}

/// Clipboard wheel tuning (logical px): distance per full wheel notch and the
/// furthest the glide target may run ahead of the visible scroll position.
const CLIP_WHEEL_STEP_PX: f32 = 40.0;
const NOTIF_WHEEL_STEP_PX: f32 = 48.0;
const NOTIF_WHEEL_MAX_LEAD_PX: f32 = 140.0;
const CLIP_WHEEL_MAX_LEAD_PX: f32 = 96.0;

fn scroll_list_offset(
    current: usize,
    total: usize,
    visible: usize,
    wheel_delta: i16,
    reverse_scroll: bool,
    step: usize,
) -> Option<usize> {
    if total <= visible || wheel_delta == 0 {
        return None;
    }
    let dir: i32 = if wheel_delta < 0 { 1 } else { -1 };
    let eff = if reverse_scroll { -dir } else { dir };
    let max_off = total.saturating_sub(visible) as i32;
    let next = (current as i32 + eff * step.max(1) as i32).clamp(0, max_off) as usize;
    if next != current {
        Some(next)
    } else {
        None
    }
}

impl IslandInner {
    fn select_tab_for_collapsed_event(&mut self, force_stealth: bool) {
        if force_stealth {
            return;
        }
        let target = self.state.lock().ok().and_then(|mut s| {
            let tab = target_tab_for_collapsed_state(&s)?;
            if s.active_tab != tab {
                s.active_tab = tab;
                s.dirty_island = true;
            }
            Some(tab)
        });
        if let Some(tab) = target {
            if self.local_tab != tab {
                self.local_tab = tab;
                self.snap_cache = None;
            }
        }
    }
}

/// Determine which tab matches the event currently displayed in the collapsed Island,
/// mirroring `surface::render_collapsed_content` priority order.
fn target_tab_for_collapsed_state(s: &SharedState) -> Option<IslandTab> {
    let now = Instant::now();
    // Live call pill: open on Notifications, where its "Show" strip lives.
    if s.privacy.call.is_some()
        && !s
            .active_notice
            .as_ref()
            .is_some_and(|n| n.expires_at > now)
    {
        return Some(IslandTab::Notifications);
    }
    // Priority 1: Live notice / toast / HUD
    if let Some(ref notice) = s.active_notice {
        if notice.expires_at > now {
            match notice.kind {
                NoticeKind::Notification => return Some(IslandTab::Notifications),
                NoticeKind::Agent => return Some(IslandTab::Agents),
                NoticeKind::Timer => return Some(IslandTab::Timer),
                NoticeKind::Media => return Some(IslandTab::Music),
                NoticeKind::Clipboard => return Some(IslandTab::Clipboard),
                NoticeKind::Volume | NoticeKind::Brightness | NoticeKind::Power => {
                    return Some(IslandTab::Controls);
                }
                NoticeKind::Obs => return Some(IslandTab::Tools),
                NoticeKind::Info | NoticeKind::Success | NoticeKind::Warning => {
                    let t_low = notice.title.to_ascii_lowercase();
                    if t_low.contains("download") {
                        return Some(IslandTab::Downloads);
                    }
                    if t_low.contains("shelf") || t_low.contains("phone") || t_low.contains("file")
                    {
                        return Some(IslandTab::Files);
                    }
                    if t_low.contains("scratchpad") || t_low.contains("note") {
                        return Some(IslandTab::Scratchpad);
                    }
                    if t_low.contains("music") || t_low.contains("lyric") {
                        return Some(IslandTab::Music);
                    }
                    if t_low.contains("agent") {
                        return Some(IslandTab::Agents);
                    }
                    if t_low.contains("power") || t_low.contains("snip") || t_low.contains("awake")
                    {
                        return Some(IslandTab::Controls);
                    }
                }
            }
        }
    }

    // Priority 2: Running Timer or active 20-20-20 eye break
    if s.timer.running || s.eye_care_break_remaining_sec > 0 {
        return Some(IslandTab::Timer);
    }

    let recent_agent = if s.config.ai_agents_enabled {
        s.agents
            .iter()
            .find(|a| a.updated_at.elapsed().as_secs() < 30)
    } else {
        None
    };
    let urgent_agent = if s.config.ai_agents_enabled {
        s.agents.iter().find(|a| {
            a.updated_at.elapsed().as_secs() < 30
                && (a.needs_attention || a.status.eq_ignore_ascii_case("error"))
        })
    } else {
        None
    };

    // Priority 3: Urgent AI Agent alert
    if urgent_agent.is_some() {
        return Some(IslandTab::Agents);
    }

    // Priority 4: Playing Media
    if s.media.has_session && s.media.is_playing {
        return Some(IslandTab::Music);
    }

    // Priority 5: Routine Active AI Agent (< 30s)
    if recent_agent.is_some() {
        return Some(IslandTab::Agents);
    }

    // Priority 6: Contextual resting modes
    match s.config.resting_mode {
        RestingMode::MusicMini if s.media.has_session => Some(IslandTab::Music),
        RestingMode::Metrics => Some(IslandTab::System),
        _ => None,
    }
}

/// Measure the exact logical height needed for a hovered app notification banner using
/// DirectWrite text layout at the real rendered pixel width. Divides by `dpi_scale * size_scale`
/// so `final_h = bh * size_scale` never shrinks below the measured pixel height even when
/// `size_percent < 100`, and clamps to `108.0..=300.0` so hover always expands visibly.
pub(super) fn measure_hovered_notif_banner_height(
    engine: &D2dEngine,
    font: &str,
    title: &str,
    subtitle: &str,
    inner_w_px: f32,
    dpi_scale: f32,
    size_scale: f32,
) -> f32 {
    let dpi = dpi_scale.max(0.5);
    let sz_sc = size_scale.max(0.5);
    let has_group = !title.is_empty() && !subtitle.is_empty();
    let title_px = if has_group {
        engine
            .measure_text_wrapped(title, font, 10.5 * dpi, false, inner_w_px)
            .1
            .max(14.0 * dpi)
            + 4.0 * dpi
    } else {
        0.0
    };
    let body_text = if !subtitle.is_empty() {
        subtitle
    } else {
        title
    };
    let body_px = if !body_text.is_empty() {
        engine
            .measure_text_wrapped(body_text, font, 12.5 * dpi, false, inner_w_px)
            .1
            .max(18.0 * dpi)
    } else {
        18.0 * dpi
    };
    let header_px = 24.0 * dpi;
    let footer_hint_px = 16.0 * dpi;
    let padding_px = 14.0 * dpi;
    let req_h_px = header_px + title_px + body_px + footer_hint_px + padding_px;
    (req_h_px / (dpi * sz_sc)).clamp(108.0, 300.0)
}

/// Normalize rich/copied text into clean plain text (standard `\n` newlines, stripped stray control chars).
fn normalize_plain_text(text: &str) -> String {
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    unified
        .chars()
        .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
        .collect()
}

/// Synthesize `Ctrl+V` into the current foreground window after setting plain text on the clipboard.
fn send_ctrl_v() {
    const VK_V: u16 = 0x56;
    let key = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [
        key(VK_CONTROL.0, false),
        key(VK_V, false),
        key(VK_V, true),
        key(VK_CONTROL.0, true),
    ];
    unsafe {
        let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

/// Accumulate horizontal wheel / touchpad deltas into a discrete tab step (`+1` next, `-1` prev).
fn compute_hwheel_tab_step(accum: &mut i32, delta: i16, reverse_scroll: bool) -> Option<i32> {
    if delta == 0 {
        return None;
    }
    let d = delta as i32;
    if *accum != 0 && accum.signum() != d.signum() {
        *accum = 0;
    }
    *accum += d;
    const THRESHOLD: i32 = 90;
    if accum.abs() < THRESHOLD {
        return None;
    }
    let step = if *accum > 0 { 1 } else { -1 };
    *accum = 0;
    Some(if reverse_scroll { -step } else { step })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_zone_routing_and_list_scroll_clamp_cleanly() {
        let div_y = tab_strip_divider_y(0.0, 1.0, 100);
        assert!((div_y - 41.0).abs() < 0.01);

        assert_eq!(
            classify_wheel_zone(Some((200.0, 20.0)), 60.0, 486.0, div_y),
            WheelZone::TabStrip
        );
        assert_eq!(
            classify_wheel_zone(Some((200.0, 45.0)), 60.0, 486.0, div_y),
            WheelZone::SectionBody
        );
        assert_eq!(
            classify_wheel_zone(Some((20.0, 100.0)), 60.0, 486.0, div_y),
            WheelZone::OrbitControls
        );

        assert_eq!(scroll_list_offset(0, 8, 4, -120, false, 1), Some(1));
        assert_eq!(scroll_list_offset(4, 8, 4, -120, false, 1), None);
        assert_eq!(scroll_list_offset(2, 8, 4, 120, false, 1), Some(1));
        assert_eq!(scroll_list_offset(0, 3, 4, -120, false, 1), None);
    }

    #[test]
    fn strict_fullscreen_stealth_policy_blocks_collapsed_states_only() {
        let mut cfg = AppConfig::default();
        cfg.taskbar_position = TaskbarPosition::Top;
        cfg.taskbar_enabled = true;
        cfg.hide_in_fullscreen_attached = true;
        cfg.hidden_until_hover = false;

        // Maximized/fullscreen when collapsed forces stealth even if live pills exist
        assert!(is_force_stealth(&cfg, false, true));
        assert!(should_stealth_collapse(&cfg, false, true, false, true));
        // Once opened via hover, expanded card renders normally
        assert!(!should_stealth_collapse(&cfg, false, true, true, true));

        // Detached taskbar uses hide_in_fullscreen
        cfg.taskbar_position = TaskbarPosition::Bottom;
        cfg.hide_in_fullscreen = true;
        assert!(is_force_stealth(&cfg, true, false));
        assert!(should_stealth_collapse(&cfg, true, false, false, false));

        // "Hidden until hover" is a desktop-only policy and only while the Taskbar is off.
        let mut hover_cfg = AppConfig::default();
        hover_cfg.hidden_until_hover = true;
        hover_cfg.hide_in_fullscreen = false;
        hover_cfg.hide_in_fullscreen_attached = false;
        hover_cfg.taskbar_enabled = true;
        assert!(!should_stealth_collapse(
            &hover_cfg, false, false, false, false
        ));
        hover_cfg.taskbar_enabled = false;
        assert!(should_stealth_collapse(
            &hover_cfg, false, false, false, false
        ));
        // Fullscreen state cooperates with hover hiding: either policy collapses
        // the notch into the mini pill, so it never floats over a game.
        assert!(should_stealth_collapse(
            &hover_cfg, false, true, false, false
        ));
        hover_cfg.hide_in_fullscreen = true;
        assert!(should_stealth_collapse(
            &hover_cfg, false, true, false, false
        ));
    }

    #[test]
    fn hover_open_maps_active_collapsed_event_to_matching_tab() {
        let mut s = SharedState::new(AppConfig::default());
        s.config.ai_agents_enabled = true;
        s.config.resting_mode = RestingMode::Clock;
        assert_eq!(target_tab_for_collapsed_state(&s), None);

        // Resting Metrics -> System
        s.config.resting_mode = RestingMode::Metrics;
        assert_eq!(target_tab_for_collapsed_state(&s), Some(IslandTab::System));
        s.config.resting_mode = RestingMode::Clock;

        // Active AI Agent (<30s) -> Agents
        s.upsert_agent_session(
            "Antigravity".to_string(),
            "running".to_string(),
            "Working".to_string(),
            "PreInvocation".to_string(),
            false,
        );
        assert_eq!(target_tab_for_collapsed_state(&s), Some(IslandTab::Agents));

        // Playing Media overrides routine AI Agent -> Music
        s.media.has_session = true;
        s.media.is_playing = true;
        assert_eq!(target_tab_for_collapsed_state(&s), Some(IslandTab::Music));

        // Urgent AI Agent overrides Playing Media -> Agents
        s.upsert_agent_session(
            "Antigravity".to_string(),
            "waiting".to_string(),
            "Needs approval".to_string(),
            "Permission".to_string(),
            true,
        );
        // Clear toast notice first to test Priority 3 directly
        s.active_notice = None;
        assert_eq!(target_tab_for_collapsed_state(&s), Some(IslandTab::Agents));

        // Running Timer overrides Agents & Media -> Timer
        s.timer.running = true;
        assert_eq!(target_tab_for_collapsed_state(&s), Some(IslandTab::Timer));

        // Active Notice overrides everything -> matching notice tab
        s.push_notice("Clipped", "Text", None, NoticeKind::Clipboard);
        assert_eq!(
            target_tab_for_collapsed_state(&s),
            Some(IslandTab::Clipboard)
        );
        s.push_notice("Volume", "50%", Some(0.5), NoticeKind::Volume);
        assert_eq!(
            target_tab_for_collapsed_state(&s),
            Some(IslandTab::Controls)
        );
        s.push_notification("Telegram", "Chat", "Hello", NoticeKind::Notification);
        assert_eq!(
            target_tab_for_collapsed_state(&s),
            Some(IslandTab::Notifications)
        );
    }

    #[test]
    fn notification_banner_height_expands_for_long_multiline_text() {
        let engine = D2dEngine::new().expect("Direct2D/DirectWrite engine should initialize");
        let font = "Segoe UI";
        let unhovered_h = 80.0;

        let short_h =
            measure_hovered_notif_banner_height(&engine, font, "Telegram", "Hey!", 396.0, 1.0, 1.0);
        assert!(
            short_h >= 108.0 && short_h > unhovered_h + 25.0,
            "hovered short notification should expand visibly above {unhovered_h}, got {short_h}"
        );

        let long_msg = "This is a much longer notification message with multiple sentences that should wrap across several lines so the user can read the entire notification without clicking away or opening the tab.\nSecond paragraph with more details about the build and deployment status.";
        let long_h = measure_hovered_notif_banner_height(
            &engine,
            font,
            "DevOps Group",
            long_msg,
            396.0,
            1.0,
            1.0,
        );
        assert!(
            long_h > short_h && long_h <= 300.0,
            "long multiline notification should expand above short_h={short_h}, got {long_h}"
        );

        // Even when size_percent < 100 (e.g. 0.8), final_h = bh * size_scale stays >= measured px
        let scaled_h = measure_hovered_notif_banner_height(
            &engine,
            font,
            "DevOps Group",
            long_msg,
            310.0,
            1.0,
            0.8,
        );
        assert!(scaled_h * 0.8 >= 108.0 * 0.8);

        let huge_msg = "line\n".repeat(30);
        let huge_h =
            measure_hovered_notif_banner_height(&engine, font, "Group", &huge_msg, 396.0, 1.0, 1.0);
        assert!(
            (huge_h - 300.0).abs() < 0.01,
            "huge notification should clamp to 300.0, got {huge_h}"
        );
    }

    #[test]
    fn hwheel_accumulator_switches_tabs_cleanly_with_reverse_option() {
        let mut acc = 0i32;
        assert_eq!(compute_hwheel_tab_step(&mut acc, 40, false), None);
        assert_eq!(compute_hwheel_tab_step(&mut acc, 60, false), Some(1));
        assert_eq!(acc, 0);

        assert_eq!(compute_hwheel_tab_step(&mut acc, -120, false), Some(-1));
        assert_eq!(compute_hwheel_tab_step(&mut acc, 120, true), Some(-1));

        // Direction flip resets accumulator instead of fighting stale remainder
        assert_eq!(compute_hwheel_tab_step(&mut acc, 50, false), None);
        assert_eq!(compute_hwheel_tab_step(&mut acc, -50, false), None);
        assert_eq!(compute_hwheel_tab_step(&mut acc, -50, false), Some(-1));
    }

    #[test]
    fn eye_break_maps_collapsed_hover_to_timer_and_plain_text_strips_controls() {
        let mut s = SharedState::new(AppConfig::default());
        s.eye_care_break_remaining_sec = 18;
        assert_eq!(target_tab_for_collapsed_state(&s), Some(IslandTab::Timer));

        let raw = "Hello\r\nWorld\u{0007}\tOK\r!";
        assert_eq!(normalize_plain_text(raw), "Hello\nWorld\tOK\n!");
    }
}
