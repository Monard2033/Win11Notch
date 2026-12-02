use std::cell::RefCell;
use std::ffi::OsString;
use std::mem::size_of;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Once;
use std::time::Instant;

use chrono::Local;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Diagnostics::Debug::OutputDebugStringW;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW,
    RegisterClassExW, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWLP_USERDATA, HWND_TOPMOST,
    IDC_ARROW, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE,
    WM_CAPTURECHANGED, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::config::{
    AnimationSpeed, AppConfig, IslandAlignment, IslandShape, RestingMode, SurfaceStyle,
    TaskbarPosition,
};
use crate::services::{
    ai_agents, clipboard, downloads, files_shelf, notifications, pet, quick_tools, scratchpad,
    system_monitor,
};
use crate::state::{
    ActiveNotice, AgentSession, AppState, AudioCommand, AudioState, ClipboardItem, DownloadItem,
    IslandTab, MediaCommand, MediaState, NoticeKind, NotificationItem, PetState,
    ScratchpadState, SharedState, ShelfFile, SystemStats, TimerMode, TimerState,
};
use crate::theme::{Rgba, SpringVal, SurfacePalette};
use crate::ui::icons::IconId;
use crate::win32::d2d::{extract_dominant_color, D2dEngine, LayeredSurface};
use crate::win32::dpi::{cursor_pos, primary_monitor, MonitorRect};
use crate::win32::hotkeys::cycle_taskbar_position;
use crate::win32::set_capture_exclusion;

pub mod surface;
pub mod tabs_primary;
pub mod tabs_secondary;
use surface::{draw_stealth_trigger, render_island_surface};

static REGISTER_ISLAND_CLASS: Once = Once::new();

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

#[derive(Debug, Clone, Copy)]
pub(super) enum DragTarget {
    MediaSeek { x: f32, w: f32 },
    MasterVolume { x: f32, w: f32 },
    VerticalMasterVolume { y: f32, h: f32 },
    SessionVolume { pid: u32, x: f32, w: f32 },
}

#[derive(Debug, Clone)]
pub(super) enum HitAction {
    ExpandIsland,
    InteractPet,
    DismissNotice,
    SelectTab(IslandTab),
    OpenSettings,
    CycleSurface,
    // Music
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    MediaSeekBar,
    MasterVolumeBar,
    VerticalMasterVolumeBar,
    ToggleMasterMute,
    SetPowerPlan(u8),
    // Controls
    ToggleKeepAwake,
    TriggerSnip,
    PickColor,
    ToggleDarkMode,
    ToggleMicMute,
    EmptyRecycleBin,
    LockScreen,
    // Notifications
    DismissNotification(u64),
    ClearAllNotifications,
    NotifPage(i32),
    // Files
    OpenShelfFile(usize),
    RevealShelfFile(usize),
    RemoveShelfFile(usize),
    ToggleSendToPhoneQr,
    CopySendToPhoneUrl,
    ClearShelfFiles,
    // Clipboard
    CopyClipboardItem(usize),
    TogglePinClipboard(usize),
    ClearClipboard,
    ClipPage(i32),
    // Timer
    TimerSetMode(TimerMode),
    TimerToggle,
    TimerReset,
    TimerPreset(u32),
    // System
    SysSelectSubTab(SysSubTab),
    KillProcess(u32),
    // Scratchpad
    SelectScratchTab(usize),
    AddScratchTab,
    ScratchPasteClip,
    ScratchCopy,
    ScratchClear,
    ScratchSave,
    // Agents
    ClearAgents,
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

pub(super) struct LocalUiView<'a> {
    pub(super) sys_sub_tab: SysSubTab,
    pub(super) show_qr: bool,
    pub(super) qr_matrix: Option<&'a [Vec<bool>]>,
    pub(super) notif_offset: usize,
    pub(super) clip_offset: usize,
    pub(super) mixer_offset: usize,
    pub(super) pulse_phase: f32,
    pub(super) dominant_glow: Option<Rgba>,
    pub(super) tab_t: f32,
    pub(super) tab_pill_x: f32,
    pub(super) openness: f32,
    pub(super) orbit_tooltip_t: f32,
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
}

impl RenderSnapshot {
    pub(super) fn from_shared(s: &SharedState) -> Self {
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
        }
    }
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
    cached_mon: MonitorRect,
    mon_cached_at: Instant,

    // Cached dominant album-art color per track/thumbnail
    cached_art_key: Option<(String, String, usize, u64)>,
    cached_art_color: Option<Rgba>,

    // Visibility & interaction timers
    visible: bool,
    expanded: bool,
    pinned_open: bool,
    hover_open_timer: f32,
    hover_close_timer: f32,
    tracking_mouse: bool,
    hover_pos: Option<(f32, f32)>,
    orbit_hover_key: Option<String>,
    orbit_hover_started: Option<Instant>,
    orbit_tooltip_t: f32,
    dragging: Option<DragTarget>,

    // Hit regions rebuilt on every render
    hit_regions: Vec<HitRegion>,

    // Local UI state for tabs
    sys_sub_tab: SysSubTab,
    show_qr: bool,
    qr_cache: Option<(String, Vec<Vec<bool>>)>,
    notif_offset: usize,
    clip_offset: usize,
    mixer_offset: usize,

    // Idle-CPU throttling & change tracking
    local_dirty: bool,
    needs_topmost_reassert: bool,
    last_capture_excluded: bool,
    last_clock_label: String,
    pet_accum: f32,
    pulse_phase: f32,
    pulse_accum: f32,

    // Snapshot cache & smooth tab transition state
    snap_cache: Option<Rc<RenderSnapshot>>,
    tab_t: f32,
    last_tab: Option<IslandTab>,
    tab_pill_x: Spring1,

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
}

impl IslandWindow {
    pub fn create(state: AppState, engine: Rc<D2dEngine>) -> windows::core::Result<Self> {
        let hmod = unsafe { GetModuleHandleW(None)? };
        let hinst = HINSTANCE(hmod.0);
        ensure_window_class(hinst);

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
        set_capture_exclusion(hwnd, initial_exclude);

        let mut surface = LayeredSurface::new(&engine, 220, 54)?;
        let sc = primary_monitor().scale();
        let _ = surface.reserve((830.0 * sc).ceil() as u32, (420.0 * sc).ceil() as u32);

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
            cached_mon: primary_monitor(),
            mon_cached_at: Instant::now(),
            cached_art_key: None,
            cached_art_color: None,
            visible: false,
            expanded: false,
            pinned_open: false,
            hover_open_timer: 0.0,
            hover_close_timer: 0.0,
            tracking_mouse: false,
            hover_pos: None,
            orbit_hover_key: None,
            orbit_hover_started: None,
            orbit_tooltip_t: 0.0,
            dragging: None,
            hit_regions: Vec::with_capacity(64),
            sys_sub_tab: SysSubTab::Overview,
            show_qr: false,
            qr_cache: None,
            notif_offset: 0,
            clip_offset: 0,
            mixer_offset: 0,
            local_dirty: true,
            needs_topmost_reassert: true,
            last_capture_excluded: initial_exclude,
            last_clock_label: String::new(),
            pet_accum: 0.0,
            pulse_phase: 0.0,
            pulse_accum: 0.0,
            snap_cache: None,
            tab_t: 1.0,
            last_tab: None,
            tab_pill_x: Spring1::new(0.0),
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

        let mut win = Self {
            hwnd,
            inner,
            raw_userdata,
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
    fn monitor(&mut self) -> MonitorRect {
        if self.mon_cached_at.elapsed().as_secs_f32() >= 2.0 {
            self.cached_mon = primary_monitor();
            self.mon_cached_at = Instant::now();
        }
        self.cached_mon
    }

    fn refresh_monitor(&mut self, force: bool) {
        if force || self.mon_cached_at.elapsed().as_secs_f32() >= 2.0 {
            self.cached_mon = primary_monitor();
            self.mon_cached_at = Instant::now();
        }
    }

    fn dominant_color_for(&mut self, media: &MediaState) -> Option<Rgba> {
        if !media.has_session {
            return None;
        }
        let (_, _, rgba) = media.thumbnail_rgba.as_ref()?;
        if rgba.is_empty() {
            return None;
        }
        // Fast sample fingerprint so we never recompute dominant color every frame
        let len = rgba.len();
        let mut sig = len as u64;
        for &idx in &[0usize, len / 4, len / 2, (len * 3) / 4, len.saturating_sub(4)] {
            if idx + 3 < len {
                let w = u32::from_le_bytes([rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]);
                sig = sig.rotate_left(13) ^ (w as u64);
            }
        }
        let key = (media.title.clone(), media.artist.clone(), len, sig);
        if self.cached_art_key.as_ref() == Some(&key) {
            return self.cached_art_color;
        }
        let col = extract_dominant_color(rgba);
        self.cached_art_key = Some(key);
        self.cached_art_color = Some(col);
        Some(col)
    }

    fn set_expanded(&mut self, expand: bool, pin: bool) {
        if self.expanded != expand || self.pinned_open != pin {
            self.expanded = expand;
            self.pinned_open = expand && pin;
            self.openness.set_target(if expand { 1.0 } else { 0.0 });
            self.hover_open_timer = 0.0;
            self.hover_close_timer = 0.0;
            self.local_dirty = true;
            self.needs_topmost_reassert = true;
            if let Ok(mut s) = self.state.lock() {
                s.island_expanded = expand;
                s.dirty_island = true;
            }
        }
    }

    fn step_tick(&mut self, dt: f32) {
        // Snapshot minimal decision flags from SharedState without holding lock during Win32 calls
        let (
            cfg,
            fullscreen,
            state_expanded,
            has_notice,
            timer_running,
            active_agent_recent,
            media_playing,
            media_has_session,
            active_tab,
            send_to_phone_url,
            dirty_island,
        ) = match self.state.lock() {
            Ok(mut s) => {
                // Keep notice expiry tight on the UI thread as well
                s.expire_notice_if_needed();
                let agent_recent = s
                    .agents
                    .iter()
                    .any(|a| a.updated_at.elapsed().as_secs() < 30);
                (
                    s.config.clone(),
                    s.fullscreen_detected,
                    s.island_expanded,
                    s.active_notice.is_some(),
                    s.timer.running,
                    agent_recent,
                    s.media.is_playing,
                    s.media.has_session,
                    s.active_tab,
                    s.send_to_phone_url.clone(),
                    s.dirty_island,
                )
            }
            Err(_) => return,
        };

        // Sync capture exclusion if toggled in Settings
        if cfg.hide_from_capture != self.last_capture_excluded {
            self.last_capture_excluded = cfg.hide_from_capture;
            set_capture_exclusion(self.hwnd, cfg.hide_from_capture);
        }

        // Respect external expand toggles (e.g., global hotkey or taskbar button)
        if state_expanded != self.expanded {
            self.expanded = state_expanded;
            self.pinned_open = state_expanded;
            self.openness.set_target(if state_expanded { 1.0 } else { 0.0 });
            self.hover_open_timer = 0.0;
            self.hover_close_timer = 0.0;
            self.local_dirty = true;
        }

        // Visibility gate: disabled or hidden in fullscreen
        if !cfg.island_enabled || (cfg.hide_in_fullscreen && fullscreen) {
            if self.visible {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.visible = false;
            }
            return;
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
        let has_live_pill =
            has_notice || timer_running || active_agent_recent || (media_has_session && media_playing);
        let stealth_hidden =
            cfg.hidden_until_hover && !self.expanded && self.openness.value < 0.06 && !has_live_pill;

        // Cursor hover detection in screen coordinates (reliable even with transparent shadow margins)
        let (cx, cy) = cursor_pos();
        let in_trigger = if stealth_hidden {
            let trig_w = (120.0 * dpi_scale).round() as i32;
            let trig_h = (22.0 * dpi_scale).round() as i32;
            let trig_left = aligned_win_x(mon, cfg.island_alignment, trig_w, 0.0, dpi_scale);
            cx >= trig_left && cx <= trig_left + trig_w && cy >= mon.top && cy <= mon.top + trig_h
        } else {
            let (mx, my_top, my_bot) = if self.expanded && cfg.orbit_buttons {
                (
                    (72.0 * dpi_scale).round() as i32,
                    (12.0 * dpi_scale).round() as i32,
                    (68.0 * dpi_scale).round() as i32,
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
            s.island_hovered = in_trigger;
        }

        if !self.expanded {
            if in_trigger {
                self.hover_open_timer += dt;
                if self.hover_open_timer * 1000.0 >= cfg.open_delay_ms as f32 {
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
        } else if !self.pinned_open {
            self.hover_close_timer += dt;
            if self.hover_close_timer >= 0.26 {
                self.set_expanded(false, false);
            }
        }

        // Compute target logical dimensions
        let (target_w_log, target_h_log) = self.compute_target_logical_size(
            &cfg,
            has_notice,
            timer_running,
            active_agent_recent,
            media_has_session && media_playing,
            active_tab,
            stealth_hidden,
        );
        let max_w_px = (mon.width() as f32 - 80.0 * dpi_scale).max(480.0 * dpi_scale);
        let max_h_px = (mon.height() as f32 - 140.0 * dpi_scale).max(240.0 * dpi_scale);
        let target_w = (target_w_log * dpi_scale).min(max_w_px);
        let target_h = (target_h_log * dpi_scale).min(max_h_px);

        if !self.springs_initialized {
            self.cur_w.snap(target_w);
            self.cur_h.snap(target_h);
            self.openness.snap(if self.expanded { 1.0 } else { 0.0 });
            self.springs_initialized = true;
            self.local_dirty = true;
        } else {
            self.cur_w.set_target(target_w);
            self.cur_h.set_target(target_h);
            self.openness.set_target(if self.expanded { 1.0 } else { 0.0 });
        }

        let moved_o = step_liquid_drop_spring(
            &mut self.openness,
            dt,
            cfg.animation_speed,
            cfg.reduce_motion,
        );
        let moved_w = self.cur_w.step(dt, cfg.animation_speed, cfg.reduce_motion);
        let moved_h = self.cur_h.step(dt, cfg.animation_speed, cfg.reduce_motion);
        let springs_moving = moved_o || moved_w || moved_h;

        // Publish live Notch width so Split/Full Top Taskbar dynamically adapts its gap without overlapping
        let live_gap_w = if !cfg.island_enabled {
            0.0
        } else {
            self.cur_w.value
        };
        if let Ok(mut s) = self.state.lock() {
            if (s.island_current_width - live_gap_w).abs() > 1.5 {
                s.island_current_width = live_gap_w;
                s.dirty_taskbar = true;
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

        // Resting Pet low-CPU animation (~16 Hz only when pet is actually visible)
        let pet_visible =
            self.openness.value < 0.08 && !has_live_pill && !stealth_hidden && cfg.resting_mode == RestingMode::Pet;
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

        // Subtle pulse for live AI Agent beacon or running Timer dot (~10 Hz)
        if active_agent_recent || timer_running {
            self.pulse_phase = (self.pulse_phase + dt * 3.8) % std::f32::consts::TAU;
            self.pulse_accum += dt;
            if self.pulse_accum >= 0.10 {
                self.pulse_accum = 0.0;
                self.local_dirty = true;
            }
        }

        // Minute-change check when resting clock is visible (0% idle CPU between minutes)
        if self.openness.value < 0.08
            && !has_live_pill
            && !stealth_hidden
            && cfg.resting_mode == RestingMode::Clock
        {
            let now_label = Local::now().format("%H:%M").to_string();
            if now_label != self.last_clock_label {
                self.last_clock_label = now_label;
                self.local_dirty = true;
            }
        }

        // 40ms-debounced soft hover tooltip for orbiting Quick Access buttons
        let hovered_orbit_key = if self.openness.value > 0.35 && cfg.orbit_buttons {
            self.hover_pos.and_then(|(px, py)| {
                self.hit_regions
                    .iter()
                    .rev()
                    .find(|r| {
                        r.contains(px, py)
                            && (r.x + r.w <= self.body_local_x
                                || r.x >= self.body_local_x + self.body_local_w
                                || r.y >= self.body_local_y + self.body_local_h)
                    })
                    .map(|r| format!("{:?}", r.action))
            })
        } else {
            None
        };

        if let Some(key) = hovered_orbit_key {
            if self.orbit_hover_key.as_deref() != Some(key.as_str()) {
                self.orbit_hover_key = Some(key);
                self.orbit_hover_started = Some(Instant::now());
                self.orbit_tooltip_t = 0.0;
                self.local_dirty = true;
            } else if let Some(started) = self.orbit_hover_started {
                if started.elapsed() >= std::time::Duration::from_millis(40)
                    && self.orbit_tooltip_t < 1.0
                {
                    self.orbit_tooltip_t = if cfg.reduce_motion {
                        1.0
                    } else {
                        (self.orbit_tooltip_t + dt / 0.09).min(1.0)
                    };
                    self.local_dirty = true;
                }
            }
        } else if self.orbit_hover_key.is_some()
            || self.orbit_hover_started.is_some()
            || self.orbit_tooltip_t > 0.0
        {
            self.orbit_hover_key = None;
            self.orbit_hover_started = None;
            self.orbit_tooltip_t = 0.0;
            self.local_dirty = true;
        }

        if springs_moving || dirty_island || self.local_dirty || !self.visible {
            self.render_now();
        }
    }

    fn render_if_needed(&mut self) {
        let dirty = self
            .state
            .lock()
            .map(|s| s.dirty_island)
            .unwrap_or(false);
        let animating = !self.openness.is_settled()
            || !self.cur_w.is_settled()
            || !self.cur_h.is_settled();
        if dirty || animating || self.local_dirty || !self.visible {
            self.render_now();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn compute_target_logical_size(
        &self,
        cfg: &AppConfig,
        has_notice: bool,
        timer_running: bool,
        active_agent_recent: bool,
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
            (base_w * open_scale, base_h * open_scale)
        } else if stealth_hidden {
            (120.0, 22.0)
        } else {
            let top_docked = cfg.taskbar_enabled && cfg.taskbar_position == TaskbarPosition::Top;
            let size_scale = (cfg.size_percent as f32 / 100.0).clamp(0.75, 1.40);
            let (bw, bh) = if has_notice {
                if top_docked {
                    (336.0, 34.0)
                } else {
                    (292.0, 42.0)
                }
            } else if timer_running {
                if media_playing {
                    (256.0, 34.0)
                } else {
                    (192.0, 34.0)
                }
            } else if active_agent_recent {
                (248.0, 34.0)
            } else if media_playing {
                (274.0, 36.0)
            } else {
                match cfg.resting_mode {
                    RestingMode::Nothing => (154.0, 30.0),
                    RestingMode::Pet => (196.0, 34.0),
                    RestingMode::Clock => (194.0, 32.0),
                    RestingMode::Metrics => (212.0, 32.0),
                    RestingMode::MusicMini => (208.0, 32.0),
                }
            };
            let final_w = (bw + notch_extra_w) * size_scale;
            let final_h = if top_docked {
                // Keep collapsed pill inside the Top Bar safe-zone (<= 34 logical px)
                (bh * size_scale).min(34.0)
            } else {
                bh * size_scale
            };
            (final_w, final_h)
        }
    }

    fn render_now(&mut self) {
        let animating = !self.openness.is_settled()
            || !self.cur_w.is_settled()
            || !self.cur_h.is_settled();
        let is_animating_perf =
            animating || self.tab_t < 1.0 || (self.orbit_tooltip_t > 0.0 && self.orbit_tooltip_t < 1.0);

        let snap: Rc<RenderSnapshot> = {
            let Ok(mut state_guard) = self.state.lock() else {
                return;
            };

            if !state_guard.config.island_enabled
                || (state_guard.config.hide_in_fullscreen && state_guard.fullscreen_detected)
            {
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
            state_guard.dirty_island = false;
            match (&self.snap_cache, was_dirty, animating) {
                (Some(c), false, true) => Rc::clone(c),
                _ => {
                    let fresh = Rc::new(RenderSnapshot::from_shared(&state_guard));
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
        let dominant_glow = if self.openness.value >= 0.20 {
            self.dominant_color_for(&snap.media)
        } else {
            None
        };

        let has_live_pill = snap.active_notice.is_some()
            || snap.timer.running
            || snap
                .agents
                .iter()
                .any(|a| a.updated_at.elapsed().as_secs() < 30)
            || (snap.media.has_session && snap.media.is_playing);
        let stealth_hidden = cfg.hidden_until_hover
            && !self.expanded
            && self.openness.value < 0.06
            && !has_live_pill;

        let orbit_t = if cfg.orbit_buttons {
            ((self.openness.value - 0.30) / 0.70).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let pad_x = (14.0 + 56.0 * orbit_t + 44.0 * orbit_t) * dpi_scale;
        let pad_top = if stealth_hidden {
            0.0
        } else {
            match cfg.shape {
                IslandShape::Notch => 0.0,
                IslandShape::Island => 8.0 * dpi_scale,
            }
        };
        let pad_bottom = (16.0 + 52.0 * orbit_t + 28.0 * orbit_t) * dpi_scale;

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
            notif_offset: self.notif_offset,
            clip_offset: self.clip_offset,
            mixer_offset: self.mixer_offset,
            pulse_phase: self.pulse_phase,
            dominant_glow,
            tab_t: self.tab_t,
            tab_pill_x: self.tab_pill_x.pos,
            openness,
            orbit_tooltip_t: self.orbit_tooltip_t,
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
                    canvas,
                    pad_x,
                    pad_top,
                    body_w,
                    body_h,
                    dpi_scale,
                    cfg,
                    &mut hits,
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

        let draw_ms = t_draw.map(|t| t.elapsed().as_secs_f32() * 1000.0).unwrap_or(0.0);
        self.hit_regions = hits;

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
            let present_ms = t_pres.map(|t| t.elapsed().as_secs_f32() * 1000.0).unwrap_or(0.0);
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
            }
            if self.needs_topmost_reassert || geom_changed {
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
                self.needs_topmost_reassert = false;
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

        let prev_hover_idx = self.hover_pos.and_then(|(px, py)| {
            self.hit_regions.iter().rposition(|r| r.contains(px, py))
        });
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
            if !self.expanded {
                self.set_expanded(true, false);
            }
            return;
        };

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
                _ => {}
            }
        }

        if let Ok(mut s) = self.state.lock() {
            s.request_open_settings = true;
        }
    }

    fn handle_mouse_wheel(&mut self, delta: i16) {
        if delta == 0 {
            return;
        }

        let (reverse_scroll, active_tab) = match self.state.lock() {
            Ok(s) => (s.config.reverse_scroll, s.active_tab),
            Err(_) => return,
        };

        let dir: i32 = if delta > 0 { 1 } else { -1 };
        let step_dir = if reverse_scroll { -dir } else { dir };

        // If hovering over Master Volume or Mixer slider, adjust volume cleanly
        if let Some((hx, hy)) = self.hover_pos {
            if let Some(region) = self.hit_regions.iter().rev().find(|r| r.contains(hx, hy)) {
                match region.action {
                    HitAction::MasterVolumeBar | HitAction::VerticalMasterVolumeBar => {
                        if let Ok(mut s) = self.state.lock() {
                            let next = (s.audio.master_volume + dir as f32 * 0.05).clamp(0.0, 1.0);
                            s.audio.master_volume = next;
                            s.audio.push_command(AudioCommand::SetMasterVolume(next));
                            s.dirty_island = true;
                        }
                        self.local_dirty = true;
                        return;
                    }
                    HitAction::SessionVolumeBar(pid) => {
                        if let Ok(mut s) = self.state.lock() {
                            if let Some(sess) = s.audio.sessions.iter_mut().find(|a| a.pid == pid) {
                                let next = (sess.volume + dir as f32 * 0.05).clamp(0.0, 1.0);
                                sess.volume = next;
                                s.audio
                                    .push_command(AudioCommand::SetSessionVolume(pid, next));
                                s.dirty_island = true;
                            }
                        }
                        self.local_dirty = true;
                        return;
                    }
                    _ => {}
                }
            }
        }

        // Cycle tabs on mouse wheel when expanded (or expand + cycle)
        if !self.expanded {
            self.set_expanded(true, false);
        } else {
            let next_tab = if step_dir > 0 {
                active_tab.prev()
            } else {
                active_tab.next()
            };
            if let Ok(mut s) = self.state.lock() {
                s.active_tab = next_tab;
                s.dirty_island = true;
            }
        }
        self.local_dirty = true;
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
            DragTarget::VerticalMasterVolume { y, h } => {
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
                self.set_expanded(true, false);
            }
            HitAction::InteractPet => {
                pet::interact_pet(&self.state);
            }
            HitAction::DismissNotice => {
                notifications::dismiss_active_notice(&self.state);
            }
            HitAction::SelectTab(tab) => {
                if let Ok(mut s) = self.state.lock() {
                    s.active_tab = tab;
                    s.dirty_island = true;
                }
            }
            HitAction::OpenSettings | HitAction::OpenAgentSettings => {
                if let Ok(mut s) = self.state.lock() {
                    s.request_open_settings = true;
                    s.dirty_island = true;
                }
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
            HitAction::ToggleKeepAwake => {
                let new_val = if let Ok(mut s) = self.state.lock() {
                    let v = !s.keep_awake_active;
                    s.keep_awake_active = v;
                    s.config.keep_awake_enabled = v;
                    let _ = s.config.save();
                    s.push_notice(
                        "Keep Awake",
                        if v { "Display sleep prevented" } else { "Normal sleep restored" },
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
                self.set_expanded(false, false);
                if let Ok(mut s) = self.state.lock() {
                    s.request_color_picker = true;
                    s.island_expanded = false;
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
                                if is_dark { "Dark Mode enabled" } else { "Light Mode enabled" },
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
            HitAction::ToggleMicMute => {
                if let Ok(mut s) = self.state.lock() {
                    let next_muted = !s.audio.mic_muted;
                    s.audio.mic_muted = next_muted;
                    s.audio.push_command(AudioCommand::ToggleMicMute);
                    s.push_notice(
                        "Microphone",
                        if next_muted { "Mic muted" } else { "Mic unmuted" },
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
                    notifications::push_toast(&st, "Recycle Bin", "Emptied", None, NoticeKind::Success);
                });
            }
            HitAction::LockScreen => {
                quick_tools::lock_workstation();
            }
            HitAction::DismissNotification(id) => {
                notifications::dismiss_by_id(&self.state, id);
            }
            HitAction::ClearAllNotifications => {
                self.notif_offset = 0;
                notifications::clear_all(&self.state);
            }
            HitAction::NotifPage(delta) => {
                let total = self.state.lock().map(|s| s.notifications.len()).unwrap_or(0);
                let max_off = total.saturating_sub(4);
                self.notif_offset = (self.notif_offset as i32 + delta).clamp(0, max_off as i32) as usize;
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
                if let Ok(mut s) = self.state.lock() {
                    s.shelf_files.clear();
                    s.dirty_island = true;
                }
            }
            HitAction::CopyClipboardItem(idx) => {
                let item = self
                    .state
                    .lock()
                    .ok()
                    .and_then(|s| s.clipboard.get(idx).cloned());
                if let Some(it) = item {
                    let _ = crate::services::clipboard::copy_clipboard_item(&it);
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
                self.clip_offset = 0;
                if let Ok(mut s) = self.state.lock() {
                    s.clipboard.retain(|c| c.pinned);
                    s.dirty_island = true;
                }
            }
            HitAction::ClipPage(delta) => {
                let total = self.state.lock().map(|s| s.clipboard.len()).unwrap_or(0);
                let max_off = total.saturating_sub(4);
                self.clip_offset = (self.clip_offset as i32 + delta).clamp(0, max_off as i32) as usize;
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
            HitAction::SysSelectSubTab(sub) => {
                self.sys_sub_tab = sub;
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
                        s.push_notice("Scratchpad", "Clipboard history is empty", None, NoticeKind::Info);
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
                        notifications::push_toast(&self.state, "Save Failed", e, None, NoticeKind::Warning);
                    }
                    None => {}
                }
            }
            HitAction::ClearAgents => {
                ai_agents::clear_sessions(&self.state);
            }
            HitAction::ToggleSessionMute(pid) => {
                if let Ok(mut s) = self.state.lock() {
                    s.audio.push_command(AudioCommand::ToggleSessionMute(pid));
                }
            }
            HitAction::MixerPage(delta) => {
                let total = self.state.lock().map(|s| s.audio.sessions.len()).unwrap_or(0);
                let max_off = total.saturating_sub(4);
                self.mixer_offset = (self.mixer_offset as i32 + delta).clamp(0, max_off as i32) as usize;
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
                    s.push_notice("Taskbar", format!("Moved to {}", next.label()), None, NoticeKind::Info);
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
                        if next { "Overlay enabled" } else { "Overlay hidden" },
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
                    s.push_notice("Island Shape", format!("Switched to {lbl}"), None, NoticeKind::Info);
                    s.mark_all_dirty();
                }
            }
            HitAction::SetPowerPlan(plan) => {
                let (guid, label) = match plan {
                    0 => ("a1841308-3541-4fab-bc81-f71556f20b4a", "Power Saver"),
                    2 => ("8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c", "High Performance"),
                    _ => ("381b4222-f694-41f0-9685-ff5bb260df2e", "Balanced"),
                };
                std::thread::spawn(move || {
                    use std::os::windows::process::CommandExt;
                    let _ = std::process::Command::new("powercfg")
                        .args(["/setactive", guid])
                        .creation_flags(0x0800_0000)
                        .status();
                });
                if let Ok(mut s) = self.state.lock() {
                    s.push_notice("Power Plan", label, None, NoticeKind::Power);
                }
            }
            HitAction::MediaSeekBar
            | HitAction::MasterVolumeBar
            | HitAction::VerticalMasterVolumeBar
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
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        _ => {}
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<IslandInner>;
    if !ptr.is_null() {
        let cell = &*ptr;
        if let Ok(mut inner) = cell.try_borrow_mut() {
            match msg {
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
pub(super) fn aligned_win_x(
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
        NoticeKind::Brightness => IconId::Sparkles,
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
