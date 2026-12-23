mod geometry;
mod render;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate, NaiveTime, TimeDelta};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SendInput, SetCapture, SetFocus, TrackMouseEvent, INPUT,
    INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, TME_LEAVE, TRACKMOUSEEVENT, VIRTUAL_KEY,
    VK_DOWN, VK_ESCAPE, VK_LEFT, VK_LWIN, VK_RIGHT, VK_UP,
};
use windows::Win32::UI::Shell::{ExtractIconExW, ABN_POSCHANGED};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, BringWindowToTop, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowThreadProcessId, LoadCursorW, PostMessageW, RegisterClassExW, SetCursor,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, TrackPopupMenu,
    GWLP_USERDATA, HICON, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_SIZEALL, MA_NOACTIVATE,
    MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, SWP_SHOWWINDOW, SW_HIDE, SW_SHOW,
    SW_SHOWNOACTIVATE, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WA_INACTIVE, WM_ACTIVATE,
    WM_APP, WM_CAPTURECHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NULL, WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::config::{AppConfig, PinnedApp, TaskbarLayout, TaskbarPosition};
use crate::services::calendar::{self, CalendarEvent};
use crate::services::clipboard;
use crate::services::virtual_desktop::{self, VirtualDesktopInfo};
use crate::services::vpn;
use crate::state::{
    AppState, AudioCommand, BackgroundApp, IslandTab, MediaCommand, NoticeKind, RunningApp,
};
use crate::theme::{resolve_font_family, Rgba, SurfacePalette};
use crate::win32::d2d::{D2dEngine, LayeredSurface};
use crate::win32::dpi;
use crate::win32::taskbar_ctrl::{
    activate_background_app, clamp_maximized_around_bar, clamp_maximized_to_current_work,
    close_window, enforce_windows_taskbar_hidden, enforce_work_area_and_clamp_maximized,
    enumerate_background_apps, enumerate_running_apps, focus_or_toggle_window, hicon_to_rgba32,
    is_occluded_by_native_tray, launch_exe, open_file_location, open_windows_action_center,
    open_windows_settings, open_windows_start_menu, quit_background_app,
    raise_taskbar_above_native_tray, reclaim_work_area_if_replaced, AppBarGuard,
};
use crate::win32::{set_capture_exclusion, to_wide};

use geometry::{
    apps_panel_height, apps_panel_supported, apps_panel_width, compute_calendar_popup_rect,
    compute_window_geometry, detect_edge_snap, horiz_bar_h, set_active_dpi_scale,
    set_active_render_scale, taskbar_res_scale_for, vert_bar_w, work_area_drifted,
    work_area_overlaps_bar,
};
use render::{
    calendar_popup_size, capture_window_thumbnail_rgba, draw_apps_panel, draw_calendar_popup,
    draw_floating_badge, draw_horizontal_dock, draw_pinned_drag_indicator, draw_tooltip_near,
    draw_top_bar, draw_vertical_dock, draw_window_preview_card,
};

pub(super) const WM_APPBAR_CALLBACK: u32 = WM_APP + 101;
pub(super) const SNAP_THRESHOLD_PX: i32 = 24;
pub(super) const DETACH_DRAG_PX: i32 = 20;
pub(super) const PINNED_DRAG_THRESHOLD_PX: f32 = 8.0;
pub(super) const VDESKTOP_POLL_INTERVAL_MS: u64 = 800;
pub(super) const HWHEEL_STEP_THRESHOLD: i32 = 120;
pub(super) const HWHEEL_COOLDOWN_MS: u64 = 180;
const CALENDAR_FOCUS_GRACE_MS: u128 = 120;
pub(super) const PREVIEW_DEBOUNCE_MS: u64 = 180;
pub(super) const SPLIT_GAP_W: f32 = 241.0; // gap between wings around the notch; was 264 (~50% less free space)
pub(super) const TOOLTIP_MARGIN_V: f32 = 152.0;
pub(super) const TOOLTIP_MARGIN_H: f32 = 230.0;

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

#[derive(Debug, Clone, PartialEq)]
pub(super) enum HitTarget {
    DragHandle,
    StartButton,
    /// Inline Virtual Desktop pill (`0`-based desktop index).
    VirtualDesktopPill(usize),
    AppItem {
        hwnd: Option<isize>,
        exe_path: String,
        name: String,
        is_pinned: bool,
        pinned_idx: Option<usize>,
        group: Vec<isize>,
    },
    MediaPill,
    MetricsPill,
    VolumeQuick,
    DockToggle,
    RotateDetached,
    /// Network indicator (Wi-Fi / Ethernet).
    Network,
    ToggleAppsPanel,
    /// Keyboard layout indicator (click: layout menu).
    InputLang,
    /// Battery indicator (laptops).
    Battery,
    CloseAppsPanel,
    OpenWindowsSettings,
    BackgroundApp {
        pid: u32,
        exe_path: String,
        name: String,
    },
    ClockDate,
    NotificationBell,
    ShowDesktop,
    PreviewClose(isize),
    Background,
}

#[derive(Debug, Clone)]
pub(super) struct HitRegion {
    pub(super) rect: RectF,
    pub(super) target: HitTarget,
    pub(super) tooltip: Option<String>,
}

#[derive(Debug, Clone)]
/// What the app jump list left for the caller to do.
enum JumpChoice {
    TogglePin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CalendarHitTarget {
    PrevMonth,
    NextMonth,
    JumpToday,
    DayCell(NaiveDate),
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CalendarHitRegion {
    pub(super) rect: RectF,
    pub(super) target: CalendarHitTarget,
}

pub(super) struct DisplayApp {
    pub(super) hwnd: Option<isize>,
    pub(super) name: String,
    pub(super) title: String,
    pub(super) exe_path: String,
    pub(super) is_pinned: bool,
    /// Index into `AppConfig::taskbar_pinned_apps` when this slot is a pinned app.
    pub(super) pinned_idx: Option<usize>,
    pub(super) is_running: bool,
    pub(super) is_active: bool,
    pub(super) is_minimized: bool,
    pub(super) icon_rgba: Option<(u32, u32, Vec<u8>)>,
    /// All windows behind this button in stable order (len > 1 when grouped).
    pub(super) group: Vec<isize>,
}

#[derive(Debug, Clone)]
struct DragSession {
    start_cursor: (i32, i32),
    grab_offset: (i32, i32),
    started_docked: bool,
    detached_active: bool,
    snap_preview: Option<TaskbarPosition>,
}

#[derive(Debug, Clone)]
struct PinnedDragSession {
    pinned_idx: usize,
    start_local: (f32, f32),
    active: bool,
    target_insert_idx: usize,
    indicator_pos: Option<RectF>,
    is_vertical: bool,
}

struct TaskbarInner {
    hwnd: HWND,
    state: AppState,
    engine: Rc<D2dEngine>,
    surface: LayeredSurface,
    appbar: AppBarGuard,
    last_appbar_spec: Option<(TaskbarPosition, TaskbarLayout, bool, i32, i32, i32)>,
    monitor_target: dpi::MonitorTarget,
    is_primary: bool,
    cached_mon: dpi::MonitorRect,
    mon_cached_at: Instant,
    apps_panel_open: bool,
    /// Local rect of the apps button captured when the flyout opened, so the
    /// panel can be anchored (centered) under the button that opened it.
    apps_panel_anchor: Option<RectF>,
    apps_panel_rect: Option<RectF>,

    win_x: i32,
    win_y: i32,
    win_w: u32,
    win_h: u32,
    bar_screen_x: i32,
    bar_screen_y: i32,
    bar_w_px: i32,
    bar_h_px: i32,
    visible: bool,

    mouse_inside: bool,
    hover_entered_at: Option<Instant>,
    preview_hwnd: Option<isize>,
    preview_thumb: Option<(u32, u32, Vec<u8>)>,
    preview_t: f32,
    last_anim_at: Instant,
    hover_pos: Option<(f32, f32)>,
    hovered_idx: Option<usize>,
    hit_regions: Vec<HitRegion>,
    drag: Option<DragSession>,
    pinned_drag: Option<PinnedDragSession>,
    vdesktop_info: VirtualDesktopInfo,
    last_vdesktop_poll: Instant,
    hwheel_accum: i32,
    last_hwheel_step: Instant,
    calendar_popup: Option<CalendarPopup>,

    polled_apps: Arc<Mutex<Vec<RunningApp>>>,
    apps_dirty_flag: Arc<AtomicBool>,
    poller_stop: Arc<AtomicBool>,
    poller_gate: Arc<AtomicBool>,
    poller_handle: Option<thread::JoinHandle<()>>,
    last_minute_label: String,
    pinned_icon_cache: HashMap<String, Option<(u32, u32, Vec<u8>)>>,
    pending_start_menu_anchor: Option<(i32, i32)>,
    last_appbar_reserve_at: Option<Instant>,
    last_enforce: Instant,
    last_workarea_check: Instant,
    last_zorder_check: Instant,
    /// Remember an unmovable upper tray window (higher Windows Z-order band) so we never
    /// spam `SetWindowPos(HWND_TOPMOST)` every 400ms (which dismisses Chromium/Brave popups).
    last_unmovable_tray: Option<isize>,
    /// Throttle for clamping maximized windows around the bar on secondary displays.
    last_bar_clamp: Instant,
    local_dirty: bool,
    /// Stable button order: first-seen sequence number per window handle.
    /// `EnumWindows` returns Z-order, so without this the focused window
    /// would jump to the front of the list on every focus change.
    app_first_seen: HashMap<isize, u64>,
    next_app_seq: u64,
    /// Windows shell flyout opened from one of our buttons, so the next click
    /// (same button = close, anywhere else on the bar = dismiss) can close it.
    shell_flyout: Option<ShellFlyout>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlyoutKind {
    Networks,
    NotificationCenter,
    WindowsStart,
}

#[derive(Debug, Clone, Copy)]
struct ShellFlyout {
    kind: FlyoutKind,
    /// Window that was active before the flyout opened (gets activation back).
    restore_to: isize,
}

/// Detachable & Top-Bar-Dockable NotchMonard Taskbar window.
pub struct TaskbarWindow {
    inner: Rc<RefCell<TaskbarInner>>,
}

impl TaskbarWindow {
    pub fn create(state: AppState, engine: Rc<D2dEngine>) -> windows::core::Result<Self> {
        Self::create_on(state, engine, dpi::MonitorTarget::Primary, true)
    }

    /// Create a Taskbar bound to a specific display. Only the primary instance
    /// replaces the native Windows taskbar / manages the primary work area.
    pub fn create_on(
        state: AppState,
        engine: Rc<D2dEngine>,
        monitor_target: dpi::MonitorTarget,
        is_primary: bool,
    ) -> windows::core::Result<Self> {
        register_taskbar_class()?;

        let hinstance = unsafe { GetModuleHandleW(None)? };
        let initial_w = 1280u32;
        let initial_h = 72u32;

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("NotchMonardTaskbarClass"),
                w!("NotchMonard Taskbar"),
                WS_POPUP,
                0,
                0,
                initial_w as i32,
                initial_h as i32,
                None,
                None,
                hinstance,
                None,
            )?
        };

        let surface = LayeredSurface::new(&engine, initial_w, initial_h)?;
        let appbar = AppBarGuard::new(hwnd, WM_APPBAR_CALLBACK);

        let exclude = state
            .lock()
            .map(|s| s.config.hide_from_capture)
            .unwrap_or(false);
        set_capture_exclusion(hwnd, exclude);

        let polled_apps = Arc::new(Mutex::new(Vec::new()));
        let apps_dirty_flag = Arc::new(AtomicBool::new(false));
        let poller_stop = Arc::new(AtomicBool::new(false));
        // The poller only enumerates windows while the bar is actually on screen.
        // During a fullscreen game (or when the taskbar is disabled) enumeration
        // would burn CPU/DPC time for nothing.
        let poller_gate = Arc::new(AtomicBool::new(true));
        let p_apps = Arc::clone(&polled_apps);
        let p_dirty = Arc::clone(&apps_dirty_flag);
        let p_stop = Arc::clone(&poller_stop);
        let p_gate = Arc::clone(&poller_gate);
        let p_state = state.clone();
        let poller_handle = thread::Builder::new()
            .name("taskbar-app-poller".to_string())
            .spawn(move || {
                while !p_stop.load(Ordering::Relaxed) {
                    if p_gate.load(Ordering::Relaxed) {
                        let apps = enumerate_running_apps();
                        if let Ok(mut guard) = p_apps.lock() {
                            if running_apps_changed(&guard, &apps) {
                                *guard = apps;
                                p_dirty.store(true, Ordering::Release);
                            }
                        }
                        // Tray / background apps for the "Background apps" flyout.
                        let bg = enumerate_background_apps();
                        if let Ok(mut s) = p_state.lock() {
                            if background_apps_changed(&s.background_apps, &bg) {
                                s.background_apps = bg;
                                s.dirty_taskbar = true;
                            }
                        }
                    }
                    for _ in 0..8 {
                        if p_stop.load(Ordering::Relaxed) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(50));
                    }
                }
            })
            .ok();

        let inner = Rc::new(RefCell::new(TaskbarInner {
            hwnd,
            state,
            engine,
            surface,
            appbar,
            last_appbar_spec: None,
            monitor_target,
            is_primary,
            cached_mon: monitor_target.resolve(),
            mon_cached_at: Instant::now(),
            apps_panel_open: false,
            apps_panel_anchor: None,
            apps_panel_rect: None,
            win_x: 0,
            win_y: 0,
            win_w: initial_w,
            win_h: initial_h,
            bar_screen_x: 0,
            bar_screen_y: 0,
            bar_w_px: initial_w as i32,
            bar_h_px: initial_h as i32,
            visible: false,
            mouse_inside: false,
            hover_entered_at: None,
            preview_hwnd: None,
            preview_thumb: None,
            preview_t: 0.0,
            last_anim_at: Instant::now(),
            hover_pos: None,
            hovered_idx: None,
            hit_regions: Vec::with_capacity(48),
            drag: None,
            pinned_drag: None,
            vdesktop_info: VirtualDesktopInfo {
                count: 1,
                current_index: 0,
            },
            last_vdesktop_poll: Instant::now() - Duration::from_secs(5),
            hwheel_accum: 0,
            last_hwheel_step: Instant::now() - Duration::from_secs(5),
            calendar_popup: None,
            polled_apps,
            apps_dirty_flag,
            poller_stop,
            poller_gate,
            poller_handle,
            last_minute_label: String::new(),
            pinned_icon_cache: HashMap::new(),
            pending_start_menu_anchor: None,
            last_appbar_reserve_at: None,
            last_enforce: Instant::now() - Duration::from_secs(5),
            last_workarea_check: Instant::now(),
            last_zorder_check: Instant::now() - Duration::from_secs(5),
            last_unmovable_tray: None,
            last_bar_clamp: Instant::now() - Duration::from_secs(5),
            local_dirty: true,
            app_first_seen: HashMap::new(),
            next_app_seq: 0,
            shell_flyout: None,
        }));

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&inner) as isize);
        }

        let mut win = Self { inner };
        win.tick();
        Ok(win)
    }

    pub fn hwnd(&self) -> HWND {
        self.inner.borrow().hwnd
    }

    pub fn apply_capture_exclusion(&self, exclude: bool) {
        let inner = self.inner.borrow();
        set_capture_exclusion(inner.hwnd, exclude);
        if let Some(ref cal) = inner.calendar_popup {
            cal.apply_capture_exclusion(exclude);
        }
    }

    /// Retarget this Taskbar to another display without recreating the window.
    pub fn set_monitor_target(&mut self, target: dpi::MonitorTarget) {
        let mut inner = self.inner.borrow_mut();
        if inner.monitor_target != target {
            inner.monitor_target = target;
            inner.mon_cached_at = Instant::now() - Duration::from_secs(30);
            inner.local_dirty = true;
        }
    }

    pub fn monitor_target(&self) -> dpi::MonitorTarget {
        self.inner.borrow().monitor_target
    }

    /// Returns `(screen_x, screen_y)` anchor near the Start button if the user left-clicked it.
    pub fn take_start_menu_request(&mut self) -> Option<(i32, i32)> {
        self.inner.borrow_mut().pending_start_menu_anchor.take()
    }

    /// Return `true` while taskbar dragging or preview fade animation is actively running.
    pub fn is_animating(&self) -> bool {
        if let Ok(inner) = self.inner.try_borrow() {
            return inner.drag.is_some()
                || inner.pinned_drag.as_ref().is_some_and(|d| d.active)
                || (inner.preview_hwnd.is_some() && inner.preview_t < 1.0);
        }
        false
    }

    pub fn tick(&mut self) {
        // 1. Consume background-polled running windows without blocking the UI thread
        let polled_update = {
            let inner = self.inner.borrow();
            if inner.apps_dirty_flag.swap(false, Ordering::AcqRel) {
                inner.polled_apps.lock().ok().map(|g| g.clone())
            } else {
                None
            }
        };
        if let Some(apps) = polled_update {
            let inner = self.inner.borrow();
            if let Ok(mut s) = inner.state.lock() {
                if running_apps_changed(&s.running_apps, &apps) {
                    s.running_apps = apps;
                    s.dirty_taskbar = true;
                }
            };
        }

        // 2. Minute clock boundary detection
        let minute_now = Local::now().format("%H:%M").to_string();
        {
            let mut inner = self.inner.borrow_mut();
            if inner.last_minute_label != minute_now {
                inner.last_minute_label = minute_now;
                inner.local_dirty = true;
            }
        }

        // 3. Snapshot config & visibility flags
        let (cfg, mon_st, state_dirty, is_dragging, mouse_inside, hwnd, currently_visible) = {
            let mut inner = self.inner.borrow_mut();
            let my_key = dpi::monitor_key(&inner.monitor());
            let (cfg, st, dirty) = match inner.state.lock() {
                Ok(s) => (s.config.clone(), s.monitor_state(my_key), s.dirty_taskbar),
                Err(_) => return,
            };
            (
                cfg,
                st,
                dirty,
                inner.drag.is_some(),
                inner.mouse_inside,
                inner.hwnd,
                inner.visible,
            )
        };

        // Strictly per-monitor fullscreen/maximized visibility:
        // Only hide the Taskbar on the specific monitor displaying a true fullscreen
        // video/app/game (or maximized app when `taskbar_hide_over_maximized` is ON);
        // Taskbars on all other monitors ALWAYS remain visible!
        let should_show = cfg.taskbar_enabled
            && !(cfg.taskbar_hide_over_maximized
                && mon_st.maximized
                && !is_dragging
                && !mouse_inside)
            && !(mon_st.fullscreen && !is_dragging);

        // Only enumerate windows while this bar is actually visible and THIS monitor
        // is not running a fullscreen game.
        {
            let inner = self.inner.borrow();
            inner
                .poller_gate
                .store(should_show && !mon_st.gaming_fullscreen, Ordering::Relaxed);
        }

        // 3b. Click-away dismissal for the background-apps popover: a mouse click
        // anywhere outside its panel/button closes it (the bar window is
        // non-activating and click-through, so the click reaches the target app).
        {
            let pressed = (unsafe { GetAsyncKeyState(0x01) } as u16 & 0x8000) != 0;
            if pressed {
                let mut inner = self.inner.borrow_mut();
                if inner.apps_panel_open {
                    let (cx, cy) = dpi::cursor_pos();
                    let lx = (cx - inner.win_x) as f32;
                    let ly = (cy - inner.win_y) as f32;
                    let in_panel = inner
                        .apps_panel_rect
                        .map(|r| r.contains(lx, ly))
                        .unwrap_or(false);
                    let in_button = inner.hit_regions.iter().any(|r| {
                        matches!(r.target, HitTarget::ToggleAppsPanel) && r.rect.contains(lx, ly)
                    });
                    if !in_panel && !in_button {
                        inner.apps_panel_open = false;
                        inner.apps_panel_anchor = None;
                        inner.local_dirty = true;
                    }
                }
            }
        }

        // The expandable apps panel only exists for horizontal docks.
        if !apps_panel_supported(&cfg) {
            let mut inner = self.inner.borrow_mut();
            if inner.apps_panel_open {
                inner.apps_panel_open = false;
                inner.apps_panel_anchor = None;
                inner.local_dirty = true;
            }
        }

        // 4. Hide window & release AppBar immediately if taskbar should not be shown
        if !should_show {
            {
                let mut inner = self.inner.borrow_mut();
                if inner.apps_panel_open {
                    inner.apps_panel_open = false;
                    inner.apps_panel_anchor = None;
                }
                inner.hide_calendar_popup();
                // Keep the AppBar registered while this monitor's bar is hidden under a
                // fullscreen video/game/capture overlay so windows do not jump on exit.
                let keep_reservation = cfg.taskbar_enabled && mon_st.fullscreen;
                if inner.appbar.is_registered() && !keep_reservation {
                    inner.appbar.remove();
                    inner.last_appbar_spec = None;
                }
            }
            if currently_visible {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                self.inner.borrow_mut().visible = false;
            }
            return;
        }

        // 4b. Lazy Virtual Desktop polling (~800ms while visible; zero registry churn while hidden)
        let need_vd_poll = self.inner.borrow().last_vdesktop_poll.elapsed()
            >= Duration::from_millis(VDESKTOP_POLL_INTERVAL_MS);
        if need_vd_poll {
            let info = virtual_desktop::current_info();
            let mut inner = self.inner.borrow_mut();
            inner.last_vdesktop_poll = Instant::now();
            if inner.vdesktop_info != info {
                inner.vdesktop_info = info;
                inner.local_dirty = true;
            }
        }

        // 4c. Tick this monitor's Calendar popup if open (auto-hide on focus loss / Esc / theme redraw)
        {
            let mut inner = self.inner.borrow_mut();
            if let Some(ref mut cal) = inner.calendar_popup {
                cal.tick(state_dirty);
            }
        }

        // 5. Quick window preview debounce (180ms hover over a running app icon)
        {
            let mut inner = self.inner.borrow_mut();
            let hovered_app_hwnd = if !is_dragging {
                inner.hover_pos.and_then(|(hx, hy)| {
                    inner.hit_regions.iter().rev().find_map(|r| {
                        if r.rect.contains(hx, hy) {
                            if let HitTarget::AppItem { hwnd: Some(h), .. } = r.target {
                                return Some(h);
                            }
                        }
                        None
                    })
                })
            } else {
                None
            };

            let ready = hovered_app_hwnd.filter(|_| {
                inner.mouse_inside
                    && inner
                        .hover_entered_at
                        .is_some_and(|t| t.elapsed().as_millis() >= PREVIEW_DEBOUNCE_MS as u128)
            });

            if let Some(h) = ready {
                if inner.preview_hwnd != Some(h) {
                    inner.preview_hwnd = Some(h);
                    inner.preview_thumb = capture_window_thumbnail_rgba(h, 168, 94);
                    inner.preview_t = if cfg.reduce_motion { 1.0 } else { 0.0 };
                    inner.last_anim_at = Instant::now();
                    inner.local_dirty = true;
                } else if inner.preview_t < 1.0 {
                    let now = Instant::now();
                    let dt = now
                        .duration_since(inner.last_anim_at)
                        .as_secs_f32()
                        .clamp(0.001, 0.05);
                    inner.last_anim_at = now;
                    inner.preview_t = (inner.preview_t + dt / 0.085).min(1.0);
                    inner.local_dirty = true;
                }
            } else if inner.preview_hwnd.is_some() {
                // Keep preview alive while cursor is over the preview card itself
                let over_preview_close = inner.hover_pos.is_some_and(|(hx, hy)| {
                    inner.hit_regions.iter().any(|r| {
                        matches!(r.target, HitTarget::PreviewClose(_)) && r.rect.contains(hx, hy)
                    })
                });
                if !over_preview_close {
                    inner.preview_hwnd = None;
                    inner.preview_thumb = None;
                    inner.preview_t = 0.0;
                    inner.local_dirty = true;
                }
            }
        }

        // 6. Render & show window BEFORE ABM_SETPOS (Windows ignores AppBar reservation on invisible windows)
        let need_redraw = {
            let inner = self.inner.borrow();
            state_dirty || inner.local_dirty || !inner.visible || inner.drag.is_some()
        };

        if need_redraw {
            let mut inner = self.inner.borrow_mut();
            inner.redraw();
            inner.local_dirty = false;
            // Shared dirty flag is cleared by the main loop after every Taskbar ticked.
        }

        if !currently_visible {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            raise_taskbar_above_native_tray(hwnd, cfg.taskbar_position == TaskbarPosition::Top);
            let mut inner = self.inner.borrow_mut();
            inner.visible = true;
            inner.last_unmovable_tray = None;
        } else if !mon_st.fullscreen {
            let need_zorder = {
                let mut inner = self.inner.borrow_mut();
                if inner.last_zorder_check.elapsed() >= Duration::from_millis(400) {
                    inner.last_zorder_check = Instant::now();
                    true
                } else {
                    false
                }
            };
            if need_zorder {
                if let Some(upper_tray) = is_occluded_by_native_tray(hwnd) {
                    let uid = upper_tray.0 as isize;
                    let already_unmovable = self.inner.borrow().last_unmovable_tray == Some(uid);
                    if !already_unmovable {
                        raise_taskbar_above_native_tray(
                            hwnd,
                            cfg.taskbar_position == TaskbarPosition::Top,
                        );
                        if is_occluded_by_native_tray(hwnd).is_some_and(|u| u.0 as isize == uid) {
                            self.inner.borrow_mut().last_unmovable_tray = Some(uid);
                        }
                    }
                } else if self.inner.borrow().last_unmovable_tray.is_some() {
                    self.inner.borrow_mut().last_unmovable_tray = None;
                }
            }
        }

        // 7. Manage AppBar reservation & clamp maximized windows when docked & enabled
        {
            let mut inner = self.inner.borrow_mut();
            let mon = inner.monitor();
            // Only the instance on the primary display may own the native
            // work-area / replaced-taskbar paths.
            let primary_like = inner.is_primary && mon.is_primary;
            // Replace mode sets every display's work area exactly (SPI is per
            // monitor). Explorer ignores a taller third-party AppBar on
            // secondary displays, which left maximized apps under the bar.
            let exact_work = primary_like || cfg.taskbar_replace_windows;
            let reserve_active = cfg.taskbar_reserve_space
                && cfg.taskbar_position != TaskbarPosition::Detached
                && !is_dragging;

            if reserve_active {
                // Reserved strip must follow the same DPI-aware size as the bar.
                let dpi_s = (mon.dpi as f32 / 96.0).clamp(0.85, 2.0);
                let hh = (horiz_bar_h(&cfg) * dpi_s).max(1.0);
                let vw = (vert_bar_w(&cfg) * dpi_s).max(1.0);
                let thickness = match cfg.taskbar_position {
                    TaskbarPosition::Top => top_reserved_thickness(&cfg, dpi_s),
                    TaskbarPosition::Bottom => hh.ceil() as i32,
                    TaskbarPosition::Left | TaskbarPosition::Right => vw.ceil() as i32,
                    TaskbarPosition::Detached => 0,
                };
                let spec = (
                    cfg.taskbar_position,
                    cfg.taskbar_layout,
                    cfg.taskbar_replace_windows,
                    thickness,
                    mon.left,
                    mon.top,
                );
                // Watchdog: if anything else reset the work area, reserve again.
                let mut drifted = false;
                if inner.last_workarea_check.elapsed() >= Duration::from_millis(1000) {
                    inner.last_workarea_check = Instant::now();
                    let cooling = inner
                        .last_appbar_reserve_at
                        .map(|t| t.elapsed() < Duration::from_millis(1500))
                        .unwrap_or(false);
                    // Primary owns the exact SPI work-area path. Secondary bars can
                    // only detect genuine overlap (Windows keeps its own native
                    // strip on those displays), which avoids reserve loops when
                    // Explorer refuses a taller reservation.
                    let bar_x = inner.bar_screen_x;
                    let bar_y = inner.bar_screen_y;
                    let bar_w = inner.bar_w_px;
                    let bar_h = inner.bar_h_px;
                    drifted = !cooling
                        && if exact_work {
                            work_area_drifted(
                                cfg.taskbar_position,
                                thickness,
                                &mon,
                                cfg.taskbar_replace_windows,
                            )
                        } else if cfg.taskbar_replace_windows {
                            work_area_overlaps_bar(
                                cfg.taskbar_position,
                                &mon,
                                bar_x,
                                bar_y,
                                bar_w,
                                bar_h,
                            )
                        } else {
                            false
                        };
                }
                let need_reserve = drifted
                    || inner.last_appbar_spec != Some(spec)
                    || !inner.appbar.is_registered();
                if need_reserve {
                    // Secondary displays still use a normal Explorer AppBar (so their
                    // work area is reduced), but never the primary SPI work-area path.
                    let appbar_replace = cfg.taskbar_replace_windows && exact_work;
                    let _ = inner.appbar.reserve(
                        cfg.taskbar_position,
                        thickness,
                        &mon,
                        appbar_replace,
                        cfg.taskbar_replace_windows,
                    );
                    inner.last_appbar_reserve_at = Some(Instant::now());
                    inner.last_appbar_spec = Some(spec);
                    // Re-clamp maximized windows as soon as the bar geometry changes.
                    inner.last_bar_clamp = Instant::now() - Duration::from_secs(5);
                    if exact_work {
                        enforce_work_area_and_clamp_maximized(
                            cfg.taskbar_position,
                            thickness,
                            &mon,
                            cfg.taskbar_replace_windows,
                        );
                    }
                    if cfg.taskbar_replace_windows {
                        enforce_windows_taskbar_hidden();
                        inner.last_enforce = Instant::now();
                    }
                    // Keep Taskbar above native Shell_TrayWnd / Shell_SecondaryTrayWnd and
                    // keep every Island window strictly above the Top Bar after AppBar reserve.
                    raise_taskbar_above_native_tray(
                        inner.hwnd,
                        cfg.taskbar_position == TaskbarPosition::Top,
                    );
                    inner.local_dirty = true;
                } else if cfg.taskbar_replace_windows
                    && inner.last_enforce.elapsed() >= Duration::from_millis(150)
                {
                    enforce_windows_taskbar_hidden();
                    inner.last_enforce = Instant::now();
                }

                // Primary display: windows maximized *after* the last reserve (or apps
                // that compute their own maximized rect) were never re-checked, so
                // they could sit under the bar/notch. Same throttled watchdog as the
                // secondary path; windows already in place cost one EnumWindows pass.
                if exact_work
                    && !need_reserve
                    && !mon_st.fullscreen
                    && inner.last_bar_clamp.elapsed() >= Duration::from_millis(500)
                {
                    inner.last_bar_clamp = Instant::now();
                    clamp_maximized_to_current_work(&mon, cfg.taskbar_replace_windows);
                }

                // Secondary displays: Windows ignores third-party AppBar
                // work-area reservations there, so keep already-maximized
                // windows clamped to the strip below the bar. Runs whenever the
                // bar height/position changes and as a throttled watchdog.
                if !exact_work
                    && cfg.taskbar_replace_windows
                    && inner.last_bar_clamp.elapsed() >= Duration::from_millis(400)
                {
                    inner.last_bar_clamp = Instant::now();
                    let bar = RECT {
                        left: inner.bar_screen_x,
                        top: inner.bar_screen_y,
                        right: inner.bar_screen_x + inner.bar_w_px,
                        bottom: (inner.bar_screen_y + inner.bar_h_px).max(mon.top + thickness),
                    };
                    clamp_maximized_around_bar(cfg.taskbar_position, &mon, bar);
                }
            } else {
                let was_reserved = inner.appbar.is_registered();
                if was_reserved {
                    inner.appbar.remove();
                    inner.last_appbar_spec = None;
                }
                if cfg.taskbar_replace_windows
                    && (was_reserved || inner.last_enforce.elapsed() >= Duration::from_millis(150))
                {
                    enforce_windows_taskbar_hidden();
                    if primary_like {
                        reclaim_work_area_if_replaced(&mon);
                    }
                    inner.last_enforce = Instant::now();
                }
            }
        }
    }
}

impl Drop for TaskbarWindow {
    fn drop(&mut self) {
        let (hwnd, handle) = {
            let mut inner = self.inner.borrow_mut();
            inner.calendar_popup = None;
            inner.poller_stop.store(true, Ordering::Relaxed);
            inner.appbar.remove();
            (inner.hwnd, inner.poller_handle.take())
        };
        if let Some(h) = handle {
            let _ = h.join();
        }
        if !hwnd.0.is_null() {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

impl TaskbarInner {
    fn monitor_ttl(&self) -> f32 {
        match self.monitor_target {
            dpi::MonitorTarget::FollowCursor => 0.25,
            _ => 2.0,
        }
    }

    /// This taskbar's display key, used to target only the matching Island instance.
    fn island_expand_key(&self) -> i64 {
        dpi::monitor_key(&self.cached_mon)
    }

    fn monitor(&mut self) -> dpi::MonitorRect {
        if self.mon_cached_at.elapsed().as_secs_f32() >= self.monitor_ttl() {
            // Keep the last known display if the assigned one is temporarily gone
            // (GPU driver reset / reconnect); never pile onto the primary display.
            if let Some(mon) = self.monitor_target.resolve_existing() {
                self.cached_mon = mon;
            }
            self.mon_cached_at = Instant::now();
        }
        self.cached_mon
    }

    /// Called at the start of every click on the bar. If a shell flyout we opened
    /// is still in front it gets dismissed; returns true when the click was on the
    /// button that opened it (pure toggle-close, so the caller must not reopen it).
    fn dismiss_flyout_for_click(&mut self, clicked: Option<FlyoutKind>) -> bool {
        let Some(fly) = self.shell_flyout.take() else {
            return false;
        };
        if !crate::win32::taskbar_ctrl::foreground_is_shell_flyout() {
            return false;
        }
        crate::win32::taskbar_ctrl::dismiss_shell_flyout(fly.restore_to);
        clicked == Some(fly.kind)
    }

    /// The app's Jump List (what the native taskbar shows on right-click):
    /// its published categories and tasks, then the app itself, pin/unpin and
    /// close. Returns what the caller still has to do.
    fn show_app_jump_list(
        &mut self,
        exe_path: &str,
        name: &str,
        is_pinned: bool,
        windows: &[isize],
    ) -> Option<JumpChoice> {
        use crate::win32::tray::MenuLine;
        enum Act {
            Item(crate::win32::jumplist::JumpItem),
            Launch,
            Pin,
            Close,
        }
        let cats = crate::win32::jumplist::jump_list_for_exe(exe_path);
        let mut lines = Vec::new();
        let mut acts: Vec<Option<Act>> = Vec::new();
        for cat in cats {
            if !lines.is_empty() {
                lines.push(MenuLine::Separator);
                acts.push(None);
            }
            lines.push(MenuLine::Header(cat.name));
            acts.push(None);
            for item in cat.items {
                lines.push(MenuLine::Item(item.title.clone()));
                acts.push(Some(Act::Item(item)));
            }
        }
        if !lines.is_empty() {
            lines.push(MenuLine::Separator);
            acts.push(None);
        }
        let app_label = if name.trim().is_empty() {
            std::path::Path::new(exe_path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Open".into())
        } else {
            name.to_string()
        };
        lines.push(MenuLine::Item(app_label));
        acts.push(Some(Act::Launch));
        lines.push(MenuLine::Item(
            if is_pinned {
                "Unpin from taskbar"
            } else {
                "Pin to taskbar"
            }
            .into(),
        ));
        acts.push(Some(Act::Pin));
        if !windows.is_empty() {
            lines.push(MenuLine::Item(
                if windows.len() > 1 {
                    "Close all windows"
                } else {
                    "Close window"
                }
                .into(),
            ));
            acts.push(Some(Act::Close));
        }

        let idx = crate::win32::tray::show_lines_menu(self.hwnd, &lines)?;
        match acts.into_iter().nth(idx).flatten()? {
            Act::Item(item) => {
                item.launch();
                None
            }
            Act::Launch => {
                crate::win32::taskbar_ctrl::launch_exe(exe_path);
                None
            }
            Act::Pin => Some(JumpChoice::TogglePin),
            Act::Close => {
                for &h in windows {
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                            windows::Win32::Foundation::HWND(h as *mut core::ffi::c_void),
                            windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                            windows::Win32::Foundation::WPARAM(0),
                            windows::Win32::Foundation::LPARAM(0),
                        );
                    }
                }
                None
            }
        }
    }

    /// Keyboard layout menu. The menu takes activation from the window the user
    /// was typing into, so remember it, switch *its* layout, and give it focus back.
    fn show_input_lang_menu(&mut self) {
        let target = crate::win32::taskbar_ctrl::foreground_hwnd();
        let layouts = crate::services::input_lang::installed_layouts();
        let current = crate::services::input_lang::current().map(|(hkl, _)| hkl);
        let items: Vec<(String, bool)> = layouts
            .iter()
            .map(|l| (format!("{}\t{}", l.code, l.name), Some(l.hkl) == current))
            .collect();
        let choice = crate::win32::tray::show_input_lang_menu(self.hwnd, &items);
        match choice {
            Some(usize::MAX) => {
                crate::win32::taskbar_ctrl::open_shell_uri("ms-settings:regionlanguage");
            }
            Some(i) => {
                if target != 0 {
                    crate::win32::taskbar_ctrl::focus_hwnd_force(windows::Win32::Foundation::HWND(
                        target as *mut core::ffi::c_void,
                    ));
                    // Let the activation land before the request (it is ignored
                    // for background windows).
                    std::thread::sleep(std::time::Duration::from_millis(60));
                }
                if let Some(layout) = layouts.get(i) {
                    crate::services::input_lang::switch_to(target, layout.hkl);
                }
            }
            None => {
                if target != 0 {
                    crate::win32::taskbar_ctrl::focus_hwnd_force(windows::Win32::Foundation::HWND(
                        target as *mut core::ffi::c_void,
                    ));
                }
            }
        }
    }

    /// Open a shell flyout from a bar button and remember it for toggling.
    fn open_shell_flyout(&mut self, kind: FlyoutKind, open: impl FnOnce()) {
        let restore_to = crate::win32::taskbar_ctrl::foreground_hwnd();
        open();
        self.shell_flyout = Some(ShellFlyout { kind, restore_to });
    }

    fn merge_apps(&mut self, cfg: &AppConfig, running: &[RunningApp]) -> Vec<DisplayApp> {
        // Per-monitor button placement: "All taskbars" mirrors every window on
        // every display (legacy), the window modes keep an app button only on
        // the taskbar of the display that hosts the window.
        let mon = self.monitor();
        let mon_key = dpi::monitor_key(&mon);
        let is_main = mon.is_primary;
        let mut local: Vec<&RunningApp> = running
            .iter()
            .filter(|r| match cfg.taskbar_apps_mode {
                crate::config::TaskbarAppsMode::AllTaskbars => true,
                crate::config::TaskbarAppsMode::WindowTaskbar => r.monitor_key == mon_key,
                crate::config::TaskbarAppsMode::MainAndWindowTaskbar => {
                    is_main || r.monitor_key == mon_key
                }
            })
            .collect();
        stable_order_apps(
            &mut local,
            &mut self.app_first_seen,
            &mut self.next_app_seq,
            running,
        );

        let mut consumed = vec![false; local.len()];
        let mut result = Vec::with_capacity(cfg.taskbar_pinned_apps.len() + local.len());

        for (p_idx, pinned) in cfg.taskbar_pinned_apps.iter().enumerate() {
            let matched_idx = local
                .iter()
                .enumerate()
                .position(|(i, r)| !consumed[i] && matches_pinned(pinned, r));

            if let Some(i) = matched_idx {
                consumed[i] = true;
                let r = local[i];
                result.push(DisplayApp {
                    hwnd: Some(r.hwnd),
                    name: pinned.name.clone(),
                    title: r.title.clone(),
                    exe_path: if r.exe_path.is_empty() {
                        pinned.exe_path.clone()
                    } else {
                        r.exe_path.clone()
                    },
                    is_pinned: true,
                    pinned_idx: Some(p_idx),
                    is_running: true,
                    is_active: r.is_active,
                    is_minimized: r.is_minimized,
                    icon_rgba: r.icon_rgba.clone(),
                    group: vec![r.hwnd],
                });
            } else {
                let icon = self.cached_pinned_icon(&pinned.exe_path);
                result.push(DisplayApp {
                    hwnd: None,
                    name: pinned.name.clone(),
                    title: pinned.name.clone(),
                    exe_path: pinned.exe_path.clone(),
                    is_pinned: true,
                    pinned_idx: Some(p_idx),
                    is_running: false,
                    is_active: false,
                    is_minimized: false,
                    icon_rgba: icon,
                    group: Vec::new(),
                });
            }
        }

        for (i, r) in local.iter().enumerate() {
            if !consumed[i] {
                result.push(DisplayApp {
                    hwnd: Some(r.hwnd),
                    name: r.exe_name.clone(),
                    title: r.title.clone(),
                    exe_path: r.exe_path.clone(),
                    is_pinned: false,
                    pinned_idx: None,
                    is_running: true,
                    is_active: r.is_active,
                    is_minimized: r.is_minimized,
                    icon_rgba: r.icon_rgba.clone(),
                    group: vec![r.hwnd],
                });
            }
        }

        if cfg.taskbar_group_windows {
            group_display_apps(&mut result, running);
        }
        result
    }

    fn cached_pinned_icon(&mut self, exe_path: &str) -> Option<(u32, u32, Vec<u8>)> {
        let key = exe_path.to_ascii_lowercase();
        if let Some(cached) = self.pinned_icon_cache.get(&key) {
            return cached.clone();
        }
        let icon = extract_exe_icon_rgba(exe_path);
        if self.pinned_icon_cache.len() > 64 {
            self.pinned_icon_cache.clear();
        }
        self.pinned_icon_cache.insert(key, icon.clone());
        icon
    }

    fn redraw(&mut self) {
        let mon = self.monitor();
        let mon_key = dpi::monitor_key(&mon);
        let snap = match self.state.lock() {
            Ok(s) => (
                s.config.clone(),
                s.running_apps.clone(),
                s.background_apps.clone(),
                s.media.has_session,
                s.media.is_playing,
                s.media.title.clone(),
                s.stats.cpu_percent,
                s.stats.ram_percent,
                s.audio.master_muted,
                s.notifications.len(),
                s.agents.iter().any(|a| a.needs_attention),
                s.network.clone(),
                render::TrayExtras {
                    lang: s.input_lang.clone(),
                    battery: s
                        .stats
                        .has_battery
                        .then_some((s.stats.battery_percent, s.stats.battery_charging)),
                },
                s.island_width_for(mon_key)
                    .unwrap_or(s.island_current_width),
            ),
            Err(_) => return,
        };

        let (
            cfg,
            running_apps,
            background_apps,
            media_has_session,
            media_playing,
            media_title,
            cpu_pct,
            ram_pct,
            audio_muted,
            notif_count,
            agent_attention,
            network,
            extras,
            island_w,
        ) = snap;

        let apps = self.merge_apps(&cfg, &running_apps);
        let palette = SurfacePalette::for_config(&cfg);
        let font = resolve_font_family(cfg.font_family);
        let snap_preview = self.drag.as_ref().and_then(|d| d.snap_preview);
        let is_dragging = self.drag.is_some();

        let render_scale = taskbar_res_scale_for(&mon);
        set_active_render_scale(render_scale);
        set_active_dpi_scale((mon.dpi as f32 / 96.0).clamp(0.85, 2.0));

        let panel_supported = apps_panel_supported(&cfg);
        let panel_open = self.apps_panel_open && panel_supported && !is_dragging;
        let panel_extra = if panel_open {
            apps_panel_height(background_apps.len(), render_scale)
        } else {
            0.0
        };

        let vdesktop = self.vdesktop_info;
        let pinned_drag_active = self.pinned_drag.as_ref().filter(|d| d.active);
        let pinned_drag_src = pinned_drag_active.map(|d| d.pinned_idx);
        let pinned_drag_indicator =
            pinned_drag_active.and_then(|d| d.indicator_pos.map(|ind| (ind, d.is_vertical)));

        let (win_x, win_y, win_w, win_h, bar_rect, is_vertical) = compute_window_geometry(
            &cfg,
            &apps,
            media_has_session,
            is_dragging,
            horiz_bar_h(&cfg),
            &mon,
            render_scale,
            panel_extra,
            vdesktop.count,
        );
        let apps_panel_rect = if panel_open {
            let panel_w = apps_panel_width(render_scale)
                .min((bar_rect.w - 24.0 * render_scale).max(240.0 * render_scale));
            let panel_h = apps_panel_height(background_apps.len(), render_scale);
            // Center under the button that opened the flyout (flush with the bar
            // so the cursor never crosses a transparent gap on the way down).
            let min_x = 6.0 * render_scale;
            let max_x = (bar_rect.w - panel_w - 6.0 * render_scale).max(min_x);
            let panel_x = match self.apps_panel_anchor {
                Some(anchor) => (anchor.x + anchor.w * 0.5 - panel_w * 0.5).clamp(min_x, max_x),
                None => {
                    (bar_rect.x + bar_rect.w - panel_w - 12.0 * render_scale).clamp(min_x, max_x)
                }
            };
            let panel_y = if cfg.taskbar_position == TaskbarPosition::Bottom {
                (bar_rect.y - panel_h).max(0.0)
            } else {
                bar_rect.y + bar_rect.h
            };
            Some(RectF::new(panel_x, panel_y, panel_w, panel_h))
        } else {
            self.apps_panel_anchor = None;
            None
        };
        self.apps_panel_rect = apps_panel_rect;

        if self.surface.resize(win_w, win_h).is_err() {
            return;
        }
        self.win_x = win_x;
        self.win_y = win_y;
        self.win_w = win_w;
        self.win_h = win_h;
        self.bar_screen_x = win_x + bar_rect.x.round() as i32;
        self.bar_screen_y = win_y + bar_rect.y.round() as i32;
        self.bar_w_px = bar_rect.w.round() as i32;
        self.bar_h_px = bar_rect.h.round() as i32;

        let now = Local::now();
        let time_str = now.format("%H:%M").to_string();
        let date_str = now.format("%d %b").to_string();

        let mut regions = Vec::with_capacity(48);
        let hover_pos = self.hover_pos;
        let preview_hwnd = self.preview_hwnd;
        let preview_thumb = self.preview_thumb.as_ref();
        let preview_t = self.preview_t;

        let engine = self.engine.clone();
        let draw_res = self.surface.draw(&engine, |c| {
            c.clear(Rgba::TRANSPARENT);

            if cfg.taskbar_position == TaskbarPosition::Top {
                draw_top_bar(
                    c,
                    &cfg,
                    &palette,
                    font,
                    bar_rect,
                    &apps,
                    media_has_session,
                    media_playing,
                    &media_title,
                    cpu_pct,
                    ram_pct,
                    audio_muted,
                    notif_count,
                    agent_attention,
                    &network,
                    &extras,
                    &time_str,
                    &date_str,
                    island_w,
                    vdesktop,
                    pinned_drag_src,
                    panel_open,
                    hover_pos,
                    snap_preview,
                    &mut regions,
                );
            } else if is_vertical {
                draw_vertical_dock(
                    c,
                    &cfg,
                    &palette,
                    font,
                    bar_rect,
                    &apps,
                    media_has_session,
                    media_playing,
                    cpu_pct,
                    ram_pct,
                    audio_muted,
                    notif_count,
                    agent_attention,
                    &network,
                    &time_str,
                    &date_str,
                    pinned_drag_src,
                    hover_pos,
                    snap_preview,
                    &mut regions,
                );
            } else {
                draw_horizontal_dock(
                    c,
                    &cfg,
                    &palette,
                    font,
                    bar_rect,
                    &apps,
                    media_has_session,
                    media_playing,
                    &media_title,
                    cpu_pct,
                    ram_pct,
                    audio_muted,
                    notif_count,
                    agent_attention,
                    &network,
                    &time_str,
                    &date_str,
                    vdesktop,
                    pinned_drag_src,
                    panel_open,
                    hover_pos,
                    snap_preview,
                    &mut regions,
                );
            }

            if let Some((ind, ind_vert)) = pinned_drag_indicator {
                draw_pinned_drag_indicator(c, &palette, ind, ind_vert);
            }

            // Draw floating preview card, tooltip, or magnetic snap preview badge inside transparent margin
            if let Some(snap_edge) = snap_preview {
                let badge = format!("Release to dock: {}", snap_edge.label());
                draw_floating_badge(
                    c,
                    &palette,
                    font,
                    bar_rect,
                    win_w as f32,
                    win_h as f32,
                    &cfg,
                    &badge,
                    true,
                );
            } else if let Some((hx, hy)) = hover_pos {
                if let Some(hit) = regions
                    .iter()
                    .rev()
                    .find(|r| r.target != HitTarget::Background && r.rect.contains(hx, hy))
                    .cloned()
                {
                    let mut drew_preview = false;
                    if let HitTarget::AppItem {
                        hwnd: Some(h),
                        ref name,
                        ..
                    } = hit.target
                    {
                        if preview_hwnd == Some(h) {
                            let title = apps
                                .iter()
                                .find(|a| a.hwnd == Some(h))
                                .map(|a| a.title.as_str())
                                .unwrap_or(name.as_str());
                            let close_rect = draw_window_preview_card(
                                c,
                                &palette,
                                font,
                                hit.rect,
                                bar_rect,
                                win_w as f32,
                                win_h as f32,
                                &cfg,
                                title,
                                preview_thumb,
                                preview_t,
                                hover_pos,
                            );
                            regions.push(HitRegion {
                                rect: close_rect,
                                target: HitTarget::PreviewClose(h),
                                tooltip: None,
                            });
                            drew_preview = true;
                        }
                    }
                    if !drew_preview {
                        if let Some(ref tip) = hit.tooltip {
                            draw_tooltip_near(
                                c,
                                &palette,
                                font,
                                hit.rect,
                                bar_rect,
                                win_w as f32,
                                win_h as f32,
                                &cfg,
                                tip,
                            );
                        }
                    }
                }
            }

            if let Some(panel_rect) = apps_panel_rect {
                draw_apps_panel(
                    c,
                    &palette,
                    font,
                    panel_rect,
                    &background_apps,
                    render_scale,
                    hover_pos,
                    &mut regions,
                );
            }
        });

        if draw_res.is_ok() {
            let _ = self.surface.present(self.hwnd, self.win_x, self.win_y);
        }

        self.hit_regions = regions;
        self.hovered_idx = hover_pos.and_then(|(hx, hy)| {
            self.hit_regions
                .iter()
                .rposition(|r| r.target != HitTarget::Background && r.rect.contains(hx, hy))
        });
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<&HitRegion> {
        self.hit_regions
            .iter()
            .rev()
            .find(|r| r.target != HitTarget::Background && r.rect.contains(x, y))
            .or_else(|| {
                self.hit_regions
                    .iter()
                    .rev()
                    .find(|r| r.rect.contains(x, y))
            })
    }

    fn handle_lbutton_down(&mut self, x: f32, y: f32) {
        let target = self.hit_test(x, y).map(|r| r.target.clone());
        if !matches!(target, Some(HitTarget::ClockDate)) {
            self.hide_calendar_popup();
        }
        if self.apps_panel_open {
            let inside_panel = self.apps_panel_rect.is_some_and(|r| r.contains(x, y));
            if !inside_panel && !matches!(target, Some(HitTarget::ToggleAppsPanel)) {
                self.apps_panel_open = false;
                self.local_dirty = true;
                self.redraw();
            }
        }
        match target {
            Some(HitTarget::DragHandle) => {
                let cur = dpi::cursor_pos();
                let pos = self
                    .state
                    .lock()
                    .map(|s| s.config.taskbar_position)
                    .unwrap_or(TaskbarPosition::Top);
                // Always anchor grab_offset to the actual rendered bar's top-left on screen
                // so clamping or right-half tooltip margins never cause a horizontal/vertical jump.
                let grab_offset = (cur.0 - self.bar_screen_x, cur.1 - self.bar_screen_y);
                self.drag = Some(DragSession {
                    start_cursor: cur,
                    grab_offset,
                    started_docked: pos != TaskbarPosition::Detached,
                    detached_active: pos == TaskbarPosition::Detached,
                    snap_preview: None,
                });
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.local_dirty = true;
            }
            Some(HitTarget::AppItem {
                is_pinned: true,
                pinned_idx: Some(p_idx),
                ..
            }) => {
                let is_vertical = self
                    .state
                    .lock()
                    .map(|s| match s.config.taskbar_position {
                        TaskbarPosition::Left | TaskbarPosition::Right => true,
                        TaskbarPosition::Detached => s.config.taskbar_detached_vertical,
                        _ => false,
                    })
                    .unwrap_or(false);
                self.pinned_drag = Some(PinnedDragSession {
                    pinned_idx: p_idx,
                    start_local: (x, y),
                    active: false,
                    target_insert_idx: p_idx,
                    indicator_pos: None,
                    is_vertical,
                });
                unsafe {
                    SetCapture(self.hwnd);
                }
            }
            _ => {}
        }
    }

    fn handle_mouse_move(&mut self, x: f32, y: f32) {
        if !self.mouse_inside {
            self.mouse_inside = true;
            self.hover_entered_at = Some(Instant::now());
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

        if let Some(mut drag) = self.drag.clone() {
            let (cx, cy) = dpi::cursor_pos();
            let dx = cx - drag.start_cursor.0;
            let dy = cy - drag.start_cursor.1;
            let dist = ((dx * dx + dy * dy) as f32).sqrt();

            // Detach immediately when dragging >20px off a docked edge
            if drag.started_docked && !drag.detached_active && dist >= DETACH_DRAG_PX as f32 {
                drag.detached_active = true;
                if self.appbar.is_registered() {
                    self.appbar.remove();
                    self.last_appbar_spec = None;
                }
                if let Ok(mut s) = self.state.lock() {
                    s.config.taskbar_position = TaskbarPosition::Detached;
                    // Keep the grabbed point (e.g. DragGrip) under the cursor, clamped within the detached pill
                    let approx_w = if s.config.taskbar_detached_vertical {
                        vert_bar_w(&s.config).round() as i32
                    } else {
                        self.bar_w_px.clamp(320, 960)
                    };
                    let approx_h = if s.config.taskbar_detached_vertical {
                        self.bar_h_px.clamp(240, 640)
                    } else {
                        horiz_bar_h(&s.config).round() as i32
                    };
                    let anchored_x = drag.grab_offset.0.clamp(14, (approx_w - 14).max(14));
                    let anchored_y = drag.grab_offset.1.clamp(12, (approx_h - 12).max(12));
                    drag.grab_offset = (anchored_x, anchored_y);
                    s.config.taskbar_detached_x = cx - anchored_x;
                    s.config.taskbar_detached_y = cy - anchored_y;
                    s.dirty_settings = true;
                    s.dirty_taskbar = true;
                }
            }

            if drag.detached_active {
                let new_x = cx - drag.grab_offset.0;
                let new_y = cy - drag.grab_offset.1;
                let mon = dpi::monitor_from_point(cx, cy);
                drag.snap_preview = detect_edge_snap(cx, cy, &mon);

                if let Ok(mut s) = self.state.lock() {
                    s.config.taskbar_detached_x = new_x;
                    s.config.taskbar_detached_y = new_y;
                }
                self.drag = Some(drag);
                self.redraw();
                return;
            }

            self.drag = Some(drag);
            return;
        }

        if let Some(mut pd) = self.pinned_drag.clone() {
            let dist = (x - pd.start_local.0).hypot(y - pd.start_local.1);
            if !pd.active && dist >= PINNED_DRAG_THRESHOLD_PX {
                let pinned_count = self
                    .hit_regions
                    .iter()
                    .filter(|r| {
                        matches!(
                            r.target,
                            HitTarget::AppItem {
                                pinned_idx: Some(_),
                                ..
                            }
                        )
                    })
                    .count();
                if pinned_count >= 2 {
                    pd.active = true;
                    self.preview_hwnd = None;
                    self.preview_thumb = None;
                    self.preview_t = 0.0;
                }
            }
            if pd.active {
                let mut slots: Vec<(usize, RectF)> = self
                    .hit_regions
                    .iter()
                    .filter_map(|r| match r.target {
                        HitTarget::AppItem {
                            pinned_idx: Some(idx),
                            ..
                        } => Some((idx, r.rect)),
                        _ => None,
                    })
                    .collect();
                slots.sort_by_key(|(idx, _)| *idx);
                if let Some(&(last_idx, last_rect)) = slots.last() {
                    let prev_target = pd.target_insert_idx;
                    let prev_had_ind = pd.indicator_pos.is_some();
                    let mut chosen: Option<(usize, RectF)> = None;
                    for &(slot_idx, rect) in &slots {
                        let mid = if pd.is_vertical {
                            rect.y + rect.h * 0.5
                        } else {
                            rect.x + rect.w * 0.5
                        };
                        let cur_axis = if pd.is_vertical { y } else { x };
                        if cur_axis < mid {
                            let ind = if pd.is_vertical {
                                RectF::new(rect.x + 3.0, rect.y - 2.2, (rect.w - 6.0).max(8.0), 2.5)
                            } else {
                                RectF::new(rect.x - 2.2, rect.y + 3.0, 2.5, (rect.h - 6.0).max(8.0))
                            };
                            chosen = Some((slot_idx, ind));
                            break;
                        }
                    }
                    let (ins_idx, ind_rect) = chosen.unwrap_or_else(|| {
                        let ind = if pd.is_vertical {
                            RectF::new(
                                last_rect.x + 3.0,
                                last_rect.y + last_rect.h + 0.5,
                                (last_rect.w - 6.0).max(8.0),
                                2.5,
                            )
                        } else {
                            RectF::new(
                                last_rect.x + last_rect.w + 0.5,
                                last_rect.y + 3.0,
                                2.5,
                                (last_rect.h - 6.0).max(8.0),
                            )
                        };
                        (last_idx + 1, ind)
                    });
                    pd.target_insert_idx = ins_idx;
                    pd.indicator_pos = Some(ind_rect);
                    self.pinned_drag = Some(pd);
                    if ins_idx != prev_target || !prev_had_ind {
                        self.redraw();
                    }
                    return;
                }
            }
            self.pinned_drag = Some(pd);
            return;
        }

        self.hover_pos = Some((x, y));
        let new_hover = self
            .hit_regions
            .iter()
            .rposition(|r| r.target != HitTarget::Background && r.rect.contains(x, y));
        if new_hover != self.hovered_idx {
            self.hovered_idx = new_hover;
            self.redraw();
        }
    }

    fn handle_lbutton_up(&mut self, x: f32, y: f32) {
        if let Some(drag) = self.drag.take() {
            unsafe {
                let _ = ReleaseCapture();
            }
            if drag.detached_active {
                let (cx, cy) = dpi::cursor_pos();
                let mon = dpi::monitor_from_point(cx, cy);
                let snapped = detect_edge_snap(cx, cy, &mon);
                if let Ok(mut s) = self.state.lock() {
                    if let Some(edge) = snapped {
                        s.config.taskbar_position = edge;
                        s.push_notice(
                            "Taskbar Docked",
                            format!("Snapped to {} edge", edge.label()),
                            None,
                            NoticeKind::Info,
                        );
                    } else {
                        s.config.taskbar_position = TaskbarPosition::Detached;
                        // Clamp saved detached coordinates within monitor work bounds
                        let bar_w = self.bar_w_px.max(48);
                        let bar_h = self.bar_h_px.max(36);
                        s.config.taskbar_detached_x = s
                            .config
                            .taskbar_detached_x
                            .clamp(mon.left + 4, (mon.right - bar_w - 4).max(mon.left + 4));
                        s.config.taskbar_detached_y = s
                            .config
                            .taskbar_detached_y
                            .clamp(mon.top + 4, (mon.bottom - bar_h - 4).max(mon.top + 4));
                        if drag.started_docked {
                            s.push_notice(
                                "Taskbar Detached",
                                "Floating freely — drag to any edge to dock",
                                None,
                                NoticeKind::Info,
                            );
                        }
                    }
                    let _ = s.config.save();
                    s.mark_all_dirty();
                }
            }
            self.redraw();
            return;
        }

        if let Some(pd) = self.pinned_drag.take() {
            unsafe {
                let _ = ReleaseCapture();
            }
            if pd.active {
                if let Ok(mut s) = self.state.lock() {
                    if reorder_pinned_apps(
                        &mut s.config.taskbar_pinned_apps,
                        pd.pinned_idx,
                        pd.target_insert_idx,
                    ) {
                        let _ = s.config.save();
                        s.dirty_taskbar = true;
                        s.dirty_settings = true;
                    }
                }
                self.local_dirty = true;
                self.redraw();
                return;
            }
        }

        let hit = self.hit_test(x, y).map(|r| (r.rect, r.target.clone()));
        let clicked_kind = match hit.as_ref().map(|(_, t)| t) {
            Some(HitTarget::Network) => Some(FlyoutKind::Networks),
            _ => None,
        };
        if self.dismiss_flyout_for_click(clicked_kind) {
            return;
        }
        let Some((hit_rect, target)) = hit else {
            // Click on the popover's own padding keeps it open; any other click
            // on the bar dismisses the flyout.
            if self.apps_panel_open {
                let inside_panel = self
                    .apps_panel_rect
                    .map(|r| r.contains(x, y))
                    .unwrap_or(false);
                if !inside_panel {
                    self.apps_panel_open = false;
                    self.apps_panel_anchor = None;
                    self.local_dirty = true;
                    self.redraw();
                }
            }
            return;
        };

        // The background-apps flyout is a click-driven popover: clicking anything
        // that is not the panel or its toggle button dismisses it (the clicked
        // widget still performs its action).
        if self.apps_panel_open {
            let inside_panel = self
                .apps_panel_rect
                .map(|r| r.contains(x, y))
                .unwrap_or(false);
            if !inside_panel && !matches!(target, HitTarget::ToggleAppsPanel) {
                self.apps_panel_open = false;
                self.apps_panel_anchor = None;
                self.local_dirty = true;
            }
        }

        match target {
            HitTarget::StartButton => {
                let anchor_x = self.win_x + hit_rect.x.round() as i32;
                let anchor_y = self.win_y + (hit_rect.y + hit_rect.h + 6.0).round() as i32;
                self.pending_start_menu_anchor = Some((anchor_x, anchor_y));
            }
            HitTarget::VirtualDesktopPill(idx) => {
                if idx != self.vdesktop_info.current_index {
                    virtual_desktop::switch_to_index(idx);
                    self.vdesktop_info.current_index =
                        idx.min(self.vdesktop_info.count.saturating_sub(1));
                    self.last_vdesktop_poll = Instant::now()
                        - Duration::from_millis(VDESKTOP_POLL_INTERVAL_MS.saturating_sub(250));
                    self.local_dirty = true;
                    self.redraw();
                }
            }
            HitTarget::AppItem {
                hwnd,
                exe_path,
                group,
                ..
            } => {
                if let Some(h) = hwnd {
                    let fg =
                        unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }.0
                            as isize;
                    if group.len() > 1 && group.contains(&fg) {
                        // Grouped app already in front: bring its next window forward.
                        let pos = group.iter().position(|w| *w == fg).unwrap_or(0);
                        focus_or_toggle_window(group[(pos + 1) % group.len()]);
                    } else {
                        focus_or_toggle_window(h);
                    }
                } else {
                    launch_exe(&exe_path);
                }
                if self.apps_panel_open {
                    self.apps_panel_open = false;
                    self.local_dirty = true;
                    self.redraw();
                }
            }
            HitTarget::BackgroundApp { pid, exe_path, .. } => {
                if pid == std::process::id() {
                    if let Ok(mut s) = self.state.lock() {
                        s.request_open_settings = true;
                    }
                } else {
                    activate_background_app(pid, &exe_path);
                }
                // The panel is a launcher: close it once an app was opened.
                self.apps_panel_open = false;
                self.apps_panel_anchor = None;
                self.local_dirty = true;
                self.redraw();
            }
            HitTarget::ToggleAppsPanel => {
                if self.apps_panel_open {
                    self.apps_panel_open = false;
                    self.apps_panel_anchor = None;
                } else {
                    self.apps_panel_anchor = self
                        .hit_regions
                        .iter()
                        .find(|r| matches!(r.target, HitTarget::ToggleAppsPanel))
                        .map(|r| r.rect);
                    self.apps_panel_open = true;
                }
                self.local_dirty = true;
                self.redraw();
            }
            HitTarget::CloseAppsPanel => {
                self.apps_panel_open = false;
                self.apps_panel_anchor = None;
                self.local_dirty = true;
                self.redraw();
            }
            HitTarget::OpenWindowsSettings => {
                open_windows_settings();
                self.apps_panel_open = false;
                self.apps_panel_anchor = None;
                self.local_dirty = true;
                self.redraw();
            }
            HitTarget::MediaPill => {
                if let Ok(mut s) = self.state.lock() {
                    s.media.push_command(MediaCommand::PlayPause);
                    s.dirty_taskbar = true;
                    s.dirty_island = true;
                }
            }
            HitTarget::MetricsPill => {
                let key = self.island_expand_key();
                if let Ok(mut s) = self.state.lock() {
                    s.toggle_island_tab(key, IslandTab::System);
                }
            }
            HitTarget::VolumeQuick => {
                let key = self.island_expand_key();
                if let Ok(mut s) = self.state.lock() {
                    s.toggle_island_tab(key, IslandTab::Controls);
                }
            }
            HitTarget::DockToggle => {
                if let Ok(mut s) = self.state.lock() {
                    let next = if s.config.taskbar_position == TaskbarPosition::Detached {
                        TaskbarPosition::Top
                    } else {
                        TaskbarPosition::Detached
                    };
                    s.config.taskbar_position = next;
                    let _ = s.config.save();
                    s.push_notice(
                        "Taskbar Mode",
                        if next == TaskbarPosition::Detached {
                            "Detached floating dock"
                        } else {
                            "Docked to Top Bar"
                        },
                        None,
                        NoticeKind::Info,
                    );
                    s.mark_all_dirty();
                }
                self.redraw();
            }
            HitTarget::RotateDetached => {
                if let Ok(mut s) = self.state.lock() {
                    s.config.taskbar_detached_vertical = !s.config.taskbar_detached_vertical;
                    let _ = s.config.save();
                    let label = if s.config.taskbar_detached_vertical {
                        "Vertical dock"
                    } else {
                        "Horizontal dock"
                    };
                    s.push_notice("Taskbar Orientation", label, None, NoticeKind::Info);
                    s.mark_all_dirty();
                }
                self.redraw();
            }
            HitTarget::InputLang => {
                self.show_input_lang_menu();
            }
            HitTarget::Battery => {
                crate::win32::taskbar_ctrl::open_shell_uri("ms-settings:batterysaver");
            }
            HitTarget::Network => {
                // Windows 11 "available networks" flyout (Wi-Fi list / connect).
                self.open_shell_flyout(FlyoutKind::Networks, || {
                    crate::win32::taskbar_ctrl::open_shell_uri("ms-availablenetworks:")
                });
            }
            HitTarget::ClockDate => {
                self.toggle_calendar_popup(hit_rect);
            }
            HitTarget::NotificationBell => {
                let key = self.island_expand_key();
                if let Ok(mut s) = self.state.lock() {
                    s.toggle_island_tab(key, IslandTab::Notifications);
                }
            }
            HitTarget::ShowDesktop => {
                toggle_show_desktop();
            }
            HitTarget::PreviewClose(h) => {
                close_window(h);
                self.preview_hwnd = None;
                self.preview_thumb = None;
                self.local_dirty = true;
            }
            HitTarget::DragHandle | HitTarget::Background => {}
        }
    }

    fn handle_rbutton_up(&mut self, x: f32, y: f32) {
        self.hide_calendar_popup();
        let target = self.hit_test(x, y).map(|r| r.target.clone());
        let clicked_kind = match target {
            Some(HitTarget::ClockDate) => Some(FlyoutKind::NotificationCenter),
            Some(HitTarget::StartButton) => Some(FlyoutKind::WindowsStart),
            _ => None,
        };
        if self.dismiss_flyout_for_click(clicked_kind) {
            return;
        }
        let Some(target) = target else {
            return;
        };

        match target {
            HitTarget::AppItem {
                exe_path,
                name,
                is_pinned,
                group,
                hwnd,
                ..
            } => {
                if exe_path.trim().is_empty() {
                    return;
                }
                let mut windows = group.clone();
                if let Some(h) = hwnd {
                    if !windows.contains(&h) {
                        windows.push(h);
                    }
                }
                match self.show_app_jump_list(&exe_path, &name, is_pinned, &windows) {
                    Some(JumpChoice::TogglePin) => {}
                    _ => return,
                }
                if let Ok(mut s) = self.state.lock() {
                    if is_pinned {
                        s.config
                            .taskbar_pinned_apps
                            .retain(|p| !p.exe_path.eq_ignore_ascii_case(&exe_path));
                        s.push_notice(
                            "Taskbar",
                            format!("Unpinned {name}"),
                            None,
                            NoticeKind::Info,
                        );
                    } else {
                        s.config.taskbar_pinned_apps.push(PinnedApp {
                            name: name.clone(),
                            exe_path: exe_path.clone(),
                        });
                        s.push_notice(
                            "Taskbar",
                            format!("Pinned {name}"),
                            None,
                            NoticeKind::Success,
                        );
                    }
                    let _ = s.config.save();
                    s.dirty_taskbar = true;
                    s.dirty_settings = true;
                }
                self.redraw();
            }
            HitTarget::Network => {
                self.show_network_context_menu();
            }
            HitTarget::DockToggle | HitTarget::DragHandle => {
                if let Ok(mut s) = self.state.lock() {
                    let next = match s.config.taskbar_position {
                        TaskbarPosition::Top => TaskbarPosition::Bottom,
                        TaskbarPosition::Bottom => TaskbarPosition::Left,
                        TaskbarPosition::Left => TaskbarPosition::Right,
                        TaskbarPosition::Right => TaskbarPosition::Detached,
                        TaskbarPosition::Detached => TaskbarPosition::Top,
                    };
                    s.config.taskbar_position = next;
                    let _ = s.config.save();
                    s.push_notice(
                        "Taskbar Position",
                        format!("Moved to {}", next.label()),
                        None,
                        NoticeKind::Info,
                    );
                    s.mark_all_dirty();
                }
                self.redraw();
            }
            HitTarget::BackgroundApp {
                pid,
                exe_path,
                name,
            } => {
                if pid == std::process::id() {
                    let cfg_opt = self.state.lock().ok().map(|s| s.config.clone());
                    if let Some(cfg) = cfg_opt {
                        if let Some(action) = crate::win32::tray::show_tray_menu(self.hwnd, &cfg) {
                            self.apps_panel_open = false;
                            self.apps_panel_anchor = None;
                            match action {
                                crate::win32::tray::TrayAction::OpenSettings => {
                                    if let Ok(mut s) = self.state.lock() {
                                        s.request_open_settings = true;
                                    }
                                }
                                crate::win32::tray::TrayAction::ToggleIsland => {
                                    if let Ok(mut s) = self.state.lock() {
                                        s.config.island_enabled = !s.config.island_enabled;
                                        s.dirty_island = true;
                                        s.dirty_settings = true;
                                        let _ = s.config.save();
                                    }
                                }
                                crate::win32::tray::TrayAction::ToggleTaskbar => {
                                    if let Ok(mut s) = self.state.lock() {
                                        s.config.taskbar_enabled = !s.config.taskbar_enabled;
                                        s.dirty_taskbar = true;
                                        s.dirty_settings = true;
                                        let _ = s.config.save();
                                    }
                                }
                                crate::win32::tray::TrayAction::SetTaskbarPosition(pos) => {
                                    if let Ok(mut s) = self.state.lock() {
                                        s.config.taskbar_position = pos;
                                        s.mark_all_dirty();
                                        let _ = s.config.save();
                                    }
                                }
                                crate::win32::tray::TrayAction::ToggleReplaceWinTaskbar => {
                                    if let Ok(mut s) = self.state.lock() {
                                        s.config.taskbar_replace_windows =
                                            !s.config.taskbar_replace_windows;
                                        s.dirty_taskbar = true;
                                        s.dirty_settings = true;
                                        let _ = s.config.save();
                                    }
                                }
                                crate::win32::tray::TrayAction::ToggleKeepAwake => {
                                    let enabled_opt = self.state.lock().ok().map(|mut s| {
                                        s.config.keep_awake_enabled = !s.config.keep_awake_enabled;
                                        let enabled = s.config.keep_awake_enabled;
                                        s.keep_awake_active = enabled;
                                        s.dirty_island = true;
                                        s.dirty_settings = true;
                                        s.push_notice(
                                            "Keep Awake",
                                            if enabled {
                                                "Display sleep prevented"
                                            } else {
                                                "Normal sleep restored"
                                            },
                                            None,
                                            NoticeKind::Power,
                                        );
                                        let _ = s.config.save();
                                        enabled
                                    });
                                    if let Some(enabled) = enabled_opt {
                                        crate::services::quick_tools::apply_keep_awake(enabled);
                                    }
                                }
                                crate::win32::tray::TrayAction::Quit => {
                                    if let Ok(mut s) = self.state.lock() {
                                        s.request_quit = true;
                                    }
                                    unsafe {
                                        windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0);
                                    }
                                }
                            }
                            self.local_dirty = true;
                            self.redraw();
                        }
                    }
                } else if let Some(action) = crate::win32::tray::show_background_app_menu(
                    self.hwnd,
                    &name,
                    !exe_path.trim().is_empty(),
                ) {
                    self.apps_panel_open = false;
                    self.apps_panel_anchor = None;
                    match action {
                        crate::win32::tray::BackgroundAppAction::Open => {
                            activate_background_app(pid, &exe_path);
                        }
                        crate::win32::tray::BackgroundAppAction::OpenFolder => {
                            open_file_location(&exe_path);
                        }
                        crate::win32::tray::BackgroundAppAction::Quit => {
                            if quit_background_app(pid) {
                                if let Ok(mut s) = self.state.lock() {
                                    s.background_apps.retain(|a| a.pid != pid);
                                    s.dirty_taskbar = true;
                                }
                                self.apps_dirty_flag.store(true, Ordering::Release);
                            }
                        }
                    }
                    self.local_dirty = true;
                    self.redraw();
                }
            }
            HitTarget::MediaPill => {
                let key = self.island_expand_key();
                if let Ok(mut s) = self.state.lock() {
                    s.toggle_island_tab(key, IslandTab::Music);
                }
            }
            HitTarget::VolumeQuick => {
                if let Ok(mut s) = self.state.lock() {
                    s.audio.push_command(AudioCommand::ToggleMasterMute);
                    s.dirty_taskbar = true;
                    s.dirty_island = true;
                }
            }
            HitTarget::ClockDate => {
                self.open_shell_flyout(FlyoutKind::NotificationCenter, open_windows_action_center);
            }
            HitTarget::StartButton => {
                self.open_shell_flyout(FlyoutKind::WindowsStart, open_windows_start_menu);
            }
            _ => {}
        }
    }

    fn handle_mbutton_up(&mut self, x: f32, y: f32) {
        let target = self.hit_test(x, y).map(|r| r.target.clone());
        if let Some(HitTarget::AppItem { hwnd: Some(h), .. }) = target {
            close_window(h);
        }
    }

    fn handle_mouse_leave(&mut self) {
        self.mouse_inside = false;
        self.hover_entered_at = None;
        self.preview_hwnd = None;
        self.preview_thumb = None;
        self.hover_pos = None;
        // The background-apps flyout deliberately stays open: it is a click-driven
        // popover (toggle button / outside click / close X), not a hover one.
        if self.hovered_idx.is_some() {
            self.hovered_idx = None;
        }
        self.local_dirty = true;
    }

    fn handle_mouse_hwheel(&mut self, delta: i16, screen_x: i32, screen_y: i32) {
        if delta == 0 {
            return;
        }
        let lx = (screen_x - self.win_x) as f32;
        let ly = (screen_y - self.win_y) as f32;
        if (self.hwheel_accum > 0 && delta < 0) || (self.hwheel_accum < 0 && delta > 0) {
            self.hwheel_accum = 0;
        }
        self.hwheel_accum = (self.hwheel_accum + delta as i32).clamp(-480, 480);

        let over_vdesktop = self
            .hit_test(lx, ly)
            .is_some_and(|r| matches!(r.target, HitTarget::VirtualDesktopPill(_)));
        if over_vdesktop
            && self.vdesktop_info.count > 1
            && self.hwheel_accum.abs() >= HWHEEL_STEP_THRESHOLD
            && self.last_hwheel_step.elapsed() >= Duration::from_millis(HWHEEL_COOLDOWN_MS)
        {
            let dir = if self.hwheel_accum > 0 { 1 } else { -1 };
            self.hwheel_accum = 0;
            self.last_hwheel_step = Instant::now();
            virtual_desktop::step_desktop(dir);
            let next = (self.vdesktop_info.current_index as isize + dir as isize)
                .clamp(0, self.vdesktop_info.count.saturating_sub(1) as isize)
                as usize;
            self.vdesktop_info.current_index = next;
            self.last_vdesktop_poll = Instant::now()
                - Duration::from_millis(VDESKTOP_POLL_INTERVAL_MS.saturating_sub(250));
            self.local_dirty = true;
            self.redraw();
        }
    }

    fn show_network_context_menu(&mut self) {
        const CMD_COPY_IP: u32 = 6101;
        const CMD_NET_SETTINGS: u32 = 6102;
        const CMD_VPN_BASE: u32 = 6200;

        let snap = match self.state.lock() {
            Ok(s) => (
                s.stats.net_down_kbps,
                s.stats.net_up_kbps,
                s.network.ipv4.trim().to_string(),
                s.vpn_entries.clone(),
            ),
            Err(_) => return,
        };
        let (down_kbps, up_kbps, ipv4, vpn_entries) = snap;

        let cmd = unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return;
            };
            let speed_line = format!(
                "\u{2193} {}  \u{2191} {}",
                format_net_speed(down_kbps),
                format_net_speed(up_kbps)
            );
            let speed_w = to_wide(&speed_line);
            let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(speed_w.as_ptr()));

            if !ipv4.is_empty() {
                let ip_line = format!("Copy IP: {ipv4}");
                let ip_w = to_wide(&ip_line);
                let _ = AppendMenuW(menu, MF_STRING, CMD_COPY_IP as usize, PCWSTR(ip_w.as_ptr()));
            }

            if !vpn_entries.is_empty() {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                for (i, entry) in vpn_entries.iter().enumerate() {
                    let escaped = entry.name.replace('&', "&&");
                    let label = if entry.busy {
                        format!("{escaped} (Working...)")
                    } else {
                        escaped
                    };
                    let wide = to_wide(&label);
                    let mut flags = MF_STRING;
                    if entry.connected {
                        flags |= MF_CHECKED;
                    }
                    if entry.busy {
                        flags |= MF_GRAYED;
                    }
                    let _ = AppendMenuW(
                        menu,
                        flags,
                        (CMD_VPN_BASE + i as u32) as usize,
                        PCWSTR(wide.as_ptr()),
                    );
                }
            }

            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_NET_SETTINGS as usize,
                w!("Network Settings..."),
            );

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let chosen = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            )
            .0 as u32;
            let _ = PostMessageW(self.hwnd, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            chosen
        };

        match cmd {
            0 => {}
            CMD_COPY_IP => {
                if !ipv4.is_empty() && clipboard::set_clipboard_text(&ipv4).is_ok() {
                    if let Ok(mut s) = self.state.lock() {
                        s.push_notice(
                            "Network",
                            format!("Copied IP: {ipv4}"),
                            None,
                            NoticeKind::Clipboard,
                        );
                    }
                }
            }
            CMD_NET_SETTINGS => {
                crate::win32::taskbar_ctrl::open_shell_uri("ms-settings:network");
            }
            c if c >= CMD_VPN_BASE => {
                let idx = (c - CMD_VPN_BASE) as usize;
                if let Some(entry) = vpn_entries.get(idx) {
                    vpn::toggle_vpn_async(self.state.clone(), entry.name.clone());
                }
            }
            _ => {}
        }
    }

    fn hide_calendar_popup(&mut self) {
        if let Some(ref mut cal) = self.calendar_popup {
            cal.hide();
        }
    }

    fn toggle_calendar_popup(&mut self, clock_local: RectF) {
        if self.calendar_popup.as_ref().is_some_and(|c| c.is_visible()) {
            self.hide_calendar_popup();
            return;
        }

        let mon = self.monitor();
        let scale = taskbar_res_scale_for(&mon);
        let (pos, detached_vertical, exclude) = match self.state.lock() {
            Ok(s) => (
                s.config.taskbar_position,
                s.config.taskbar_detached_vertical,
                s.config.hide_from_capture,
            ),
            Err(_) => return,
        };
        let clock_screen = RectF::new(
            self.win_x as f32 + clock_local.x,
            self.win_y as f32 + clock_local.y,
            clock_local.w,
            clock_local.h,
        );

        if self.calendar_popup.is_none() {
            match CalendarPopup::create(self.state.clone(), self.engine.clone(), exclude) {
                Ok(popup) => self.calendar_popup = Some(popup),
                Err(_) => return,
            }
        }
        if let Some(ref mut cal) = self.calendar_popup {
            cal.show_anchored(clock_screen, pos, detached_vertical, &mon, scale);
        }
    }

    fn handle_set_cursor(&self) -> bool {
        let cursor_id =
            if self.drag.is_some() || self.pinned_drag.as_ref().is_some_and(|d| d.active) {
                IDC_SIZEALL
            } else if let Some((hx, hy)) = self.hover_pos {
                match self.hit_test(hx, hy).map(|r| &r.target) {
                    Some(HitTarget::DragHandle) => IDC_SIZEALL,
                    Some(HitTarget::Background) | None => IDC_ARROW,
                    _ => IDC_HAND,
                }
            } else {
                IDC_ARROW
            };
        unsafe {
            if let Ok(hcur) = LoadCursorW(None, cursor_id) {
                SetCursor(hcur);
                return true;
            }
        }
        false
    }
}

fn toggle_show_desktop() {
    let make_key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        },
    };
    let d_vk = VIRTUAL_KEY(b'D' as u16);
    let inputs = [
        make_key(VK_LWIN, false),
        make_key(d_vk, false),
        make_key(d_vk, true),
        make_key(VK_LWIN, true),
    ];
    unsafe {
        let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

fn matches_pinned(pinned: &PinnedApp, running: &RunningApp) -> bool {
    if !pinned.exe_path.is_empty() && !running.exe_path.is_empty() {
        if pinned.exe_path.eq_ignore_ascii_case(&running.exe_path) {
            return true;
        }
        let p_stem = Path::new(&pinned.exe_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let r_stem = Path::new(&running.exe_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if !p_stem.is_empty() && p_stem.eq_ignore_ascii_case(r_stem) {
            return true;
        }
        if p_stem.eq_ignore_ascii_case("wt") && r_stem.eq_ignore_ascii_case("windowsterminal") {
            return true;
        }
    }
    !pinned.name.is_empty() && pinned.name.eq_ignore_ascii_case(&running.exe_name)
}

fn display_group_key(exe_path: &str, name: &str) -> String {
    if exe_path.is_empty() {
        name.to_ascii_lowercase()
    } else {
        exe_path.to_ascii_lowercase()
    }
}

/// Collapse buttons of the same executable into the first one (keeping its
/// stable slot). The button targets the group's active window, else its most
/// recently used one (`running` is Z-ordered, front first).
fn group_display_apps(apps: &mut Vec<DisplayApp>, running: &[RunningApp]) {
    let z_rank = |h: isize| {
        running
            .iter()
            .position(|r| r.hwnd == h)
            .unwrap_or(usize::MAX)
    };
    let mut out: Vec<DisplayApp> = Vec::with_capacity(apps.len());
    for app in apps.drain(..) {
        let key = display_group_key(&app.exe_path, &app.name);
        let target = out.iter_mut().find(|o| {
            !o.group.is_empty()
                && !app.group.is_empty()
                && display_group_key(&o.exe_path, &o.name) == key
        });
        match target {
            Some(head) => {
                head.group.extend(app.group.iter().copied());
                head.is_active |= app.is_active;
                head.is_minimized &= app.is_minimized;
            }
            None => out.push(app),
        }
    }
    for app in out.iter_mut().filter(|a| a.group.len() > 1) {
        let rep = app
            .group
            .iter()
            .copied()
            .find(|h| running.iter().any(|r| r.hwnd == *h && r.is_active))
            .or_else(|| app.group.iter().copied().min_by_key(|h| z_rank(*h)));
        if let Some(h) = rep {
            app.hwnd = Some(h);
            if let Some(r) = running.iter().find(|r| r.hwnd == h) {
                app.title = r.title.clone();
                if app.icon_rgba.is_none() {
                    app.icon_rgba = r.icon_rgba.clone();
                }
            }
        }
    }
    *apps = out;
}

/// Re-orders `local` (Z-ordered, as returned by `EnumWindows`) into a stable
/// launch order: each window keeps the slot it got when first seen, and windows
/// of the same executable stay grouped at the slot of the oldest one (Windows
/// taskbar behaviour). Focus changes therefore never reshuffle the buttons.
fn stable_order_apps(
    local: &mut [&RunningApp],
    first_seen: &mut HashMap<isize, u64>,
    next_seq: &mut u64,
    all_running: &[RunningApp],
) {
    // Forget windows that no longer exist (on any display).
    if first_seen.len() > all_running.len() {
        first_seen.retain(|h, _| all_running.iter().any(|r| r.hwnd == *h));
    }
    // New windows: assign from the back of the Z-order first, so on a cold start
    // long-lived background windows land before the one currently focused.
    for r in all_running.iter().rev() {
        first_seen.entry(r.hwnd).or_insert_with(|| {
            *next_seq += 1;
            *next_seq
        });
    }
    let group_key = |r: &RunningApp| -> String {
        if r.exe_path.is_empty() {
            r.exe_name.to_ascii_lowercase()
        } else {
            r.exe_path.to_ascii_lowercase()
        }
    };
    let mut group_seq: HashMap<String, u64> = HashMap::new();
    for r in local.iter() {
        let s = first_seen.get(&r.hwnd).copied().unwrap_or(u64::MAX);
        group_seq
            .entry(group_key(r))
            .and_modify(|g| *g = (*g).min(s))
            .or_insert(s);
    }
    local.sort_by_key(|r| {
        let own = first_seen.get(&r.hwnd).copied().unwrap_or(u64::MAX);
        (group_seq.get(&group_key(r)).copied().unwrap_or(own), own)
    });
}

fn running_apps_changed(old: &[RunningApp], new: &[RunningApp]) -> bool {
    if old.len() != new.len() {
        return true;
    }
    old.iter().zip(new.iter()).any(|(a, b)| {
        a.hwnd != b.hwnd
            || a.is_active != b.is_active
            || a.is_minimized != b.is_minimized
            || a.title != b.title
            || a.monitor_key != b.monitor_key
    })
}

fn background_apps_changed(old: &[BackgroundApp], new: &[BackgroundApp]) -> bool {
    if old.len() != new.len() {
        return true;
    }
    old.iter().zip(new.iter()).any(|(a, b)| {
        a.pid != b.pid || a.name != b.name || a.hwnd != b.hwnd || a.exe_path != b.exe_path
    })
}

fn extract_exe_icon_rgba(exe_path: &str) -> Option<(u32, u32, Vec<u8>)> {
    if exe_path.trim().is_empty() {
        return None;
    }
    let wide = to_wide(exe_path);
    unsafe {
        let mut large = HICON::default();
        let count = ExtractIconExW(PCWSTR(wide.as_ptr()), 0, Some(&mut large), None, 1);
        if count == 0 || large.0.is_null() {
            return None;
        }
        let rgba = hicon_to_rgba32(large);
        let _ = DestroyIcon(large);
        rgba
    }
}

fn register_taskbar_class() -> windows::core::Result<()> {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    if REGISTERED.get().is_some() {
        return Ok(());
    }
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(taskbar_wndproc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("NotchMonardTaskbarClass"),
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

unsafe extern "system" fn taskbar_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<TaskbarInner>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let cell = &*ptr;

    match msg {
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
                inner.handle_lbutton_up(lparam_x(lparam), lparam_y(lparam));
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_rbutton_up(lparam_x(lparam), lparam_y(lparam));
            }
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_mbutton_up(lparam_x(lparam), lparam_y(lparam));
            }
            LRESULT(0)
        }
        WM_MOUSEHWHEEL => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                let delta = ((wparam.0 >> 16) as u16) as i16;
                let sx = (lparam.0 & 0xFFFF) as i16 as i32;
                let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                inner.handle_mouse_hwheel(delta, sx, sy);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.drag = None;
                inner.pinned_drag = None;
                inner.local_dirty = true;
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
        WM_APPBAR_CALLBACK => {
            if wparam.0 == ABN_POSCHANGED as usize {
                if let Ok(mut inner) = cell.try_borrow_mut() {
                    // Ignore self-triggered ABN_POSCHANGED echoes right after ABM_SETPOS
                    let in_cooldown = inner
                        .last_appbar_reserve_at
                        .map(|t| t.elapsed() < Duration::from_millis(700))
                        .unwrap_or(false);
                    if !in_cooldown {
                        if let Some((pos, _, replace_win_tray, thickness, _, _)) =
                            inner.last_appbar_spec
                        {
                            let mon = inner.monitor();
                            if work_area_drifted(pos, thickness, &mon, replace_win_tray) {
                                inner.last_appbar_spec = None;
                                inner.local_dirty = true;
                            }
                        }
                    }
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Reserved top work-area height in physical pixels for a top-docked taskbar.
///
/// Accounts for the resting Island/Notch pill overhang (`hh + 7` logical px in
/// `island::mod::compute_target_logical_size`) regardless of whether `shape` is
/// `IslandShape::Island` or `IslandShape::Notch`, plus `distance_from_top` when
/// floating in `IslandShape::Island` mode, so maximized windows never slide
/// underneath the pill after the work-area clamp watchdog ticks.
fn top_reserved_thickness(cfg: &AppConfig, dpi_s: f32) -> i32 {
    let hh_logical = horiz_bar_h(cfg);
    let hh = (hh_logical * dpi_s).max(1.0);
    let split_margin = if cfg.taskbar_layout == TaskbarLayout::Split {
        dpi_s
    } else {
        0.0
    };
    let bar_bottom = hh + split_margin;
    let total = if cfg.island_enabled {
        let island_top_off = if cfg.shape == crate::config::IslandShape::Island {
            (cfg.distance_from_top.max(0) as f32) * dpi_s
        } else {
            0.0
        };
        // Island pill overhangs 7 logical px below `hh`; add 1 logical px clearance.
        let island_bottom = island_top_off + (hh_logical + 8.0) * dpi_s;
        bar_bottom.max(island_bottom)
    } else {
        bar_bottom
    };
    total.ceil() as i32
}

/// Reorder a pinned taskbar app from `from_idx` to insertion boundary `insert_before`
/// (`0..=apps.len()`). Returns `true` if the order actually changed.
fn reorder_pinned_apps(apps: &mut Vec<PinnedApp>, from_idx: usize, insert_before: usize) -> bool {
    let len = apps.len();
    if from_idx >= len || len < 2 {
        return false;
    }
    let ins = insert_before.min(len);
    if ins == from_idx || ins == from_idx + 1 {
        return false;
    }
    let item = apps.remove(from_idx);
    let target = if ins > from_idx { ins - 1 } else { ins };
    apps.insert(target, item);
    true
}

/// Format KB/s throughput cleanly for the Network right-click context menu.
fn format_net_speed(kbps: f32) -> String {
    let v = kbps.max(0.0);
    if v >= 1024.0 {
        format!("{:.1} MB/s", v / 1024.0)
    } else if v >= 10.0 {
        format!("{:.0} KB/s", v)
    } else if v > 0.05 {
        format!("{:.1} KB/s", v)
    } else {
        "0 KB/s".to_string()
    }
}

/// Build a 1-based lookup table `[bool; 32]` marking which days in `(year, month)`
/// have at least one overlapping `CalendarEvent`.
fn compute_event_days_in_month(events: &[CalendarEvent], year: i32, month: u32) -> [bool; 32] {
    let mut days = [false; 32];
    let Some(first) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return days;
    };
    let next_first = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };
    let Some(last) = next_first.and_then(|d| d.pred_opt()) else {
        return days;
    };

    for ev in events {
        let s_date = ev.start_local.date_naive();
        let mut e_date = ev.end_local.date_naive();
        if ev.end_local > ev.start_local && ev.end_local.time() == NaiveTime::MIN && e_date > s_date
        {
            if let Some(prev) = e_date.pred_opt() {
                e_date = prev;
            }
        }
        if e_date < s_date {
            e_date = s_date;
        }
        let clamped_start = s_date.max(first);
        let clamped_end = e_date.min(last);
        if clamped_start <= clamped_end {
            let mut cur = clamped_start;
            while cur <= clamped_end {
                let d = cur.day() as usize;
                if d < days.len() {
                    days[d] = true;
                }
                match cur.succ_opt() {
                    Some(next) => cur = next,
                    None => break,
                }
            }
        }
    }
    days
}

fn shift_month(year: i32, month: u32, delta_months: i32) -> (i32, u32) {
    let total = year * 12 + (month as i32 - 1) + delta_months;
    let new_year = total.div_euclid(12);
    let new_month = (total.rem_euclid(12) + 1) as u32;
    (new_year, new_month)
}

struct CalendarPopupInner {
    hwnd: HWND,
    state: AppState,
    engine: Rc<D2dEngine>,
    surface: LayeredSurface,
    visible: bool,
    opened_at: Instant,
    focus_lost: bool,
    pending_hide: bool,
    win_x: i32,
    win_y: i32,
    win_w: u32,
    win_h: u32,
    scale: f32,
    anchor_clock_screen: RectF,
    anchor_pos: TaskbarPosition,
    anchor_detached_vertical: bool,
    anchor_mon: dpi::MonitorRect,
    today: NaiveDate,
    view_year: i32,
    view_month: u32,
    selected_date: NaiveDate,
    event_days: [bool; 32],
    day_events: Vec<CalendarEvent>,
    hover_pos: Option<(f32, f32)>,
    hovered_idx: Option<usize>,
    mouse_inside: bool,
    hit_regions: Vec<CalendarHitRegion>,
    dirty: bool,
}

/// Lightweight per-monitor floating Calendar + Selected Day Events popup owned by a Taskbar instance.
pub(super) struct CalendarPopup {
    inner: Rc<RefCell<CalendarPopupInner>>,
}

impl CalendarPopup {
    fn create(
        state: AppState,
        engine: Rc<D2dEngine>,
        exclude_from_capture: bool,
    ) -> windows::core::Result<Self> {
        register_calendar_popup_class()?;

        let hinstance = unsafe { GetModuleHandleW(None)? };
        let init_w = 296u32;
        let init_h = 380u32;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                w!("NotchMonardCalendarPopupClass"),
                w!("NotchMonard Calendar"),
                WS_POPUP,
                0,
                0,
                init_w as i32,
                init_h as i32,
                None,
                None,
                hinstance,
                None,
            )?
        };
        set_capture_exclusion(hwnd, exclude_from_capture);

        let surface = LayeredSurface::new(&engine, init_w, init_h)?;
        let today = Local::now().date_naive();
        let inner = Rc::new(RefCell::new(CalendarPopupInner {
            hwnd,
            state,
            engine,
            surface,
            visible: false,
            opened_at: Instant::now(),
            focus_lost: false,
            pending_hide: false,
            win_x: 0,
            win_y: 0,
            win_w: init_w,
            win_h: init_h,
            scale: 1.0,
            anchor_clock_screen: RectF::new(0.0, 0.0, 100.0, 40.0),
            anchor_pos: TaskbarPosition::Top,
            anchor_detached_vertical: false,
            anchor_mon: dpi::primary_monitor(),
            today,
            view_year: today.year(),
            view_month: today.month(),
            selected_date: today,
            event_days: [false; 32],
            day_events: Vec::new(),
            hover_pos: None,
            hovered_idx: None,
            mouse_inside: false,
            hit_regions: Vec::with_capacity(48),
            dirty: true,
        }));

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&inner) as isize);
        }

        Ok(Self { inner })
    }

    fn is_visible(&self) -> bool {
        self.inner.borrow().visible
    }

    fn apply_capture_exclusion(&self, exclude: bool) {
        let hwnd = self.inner.borrow().hwnd;
        set_capture_exclusion(hwnd, exclude);
    }

    fn hide(&mut self) {
        let (hwnd, was_visible) = {
            let mut inner = self.inner.borrow_mut();
            let was = inner.visible;
            inner.visible = false;
            inner.focus_lost = false;
            inner.pending_hide = false;
            inner.hover_pos = None;
            inner.hovered_idx = None;
            inner.mouse_inside = false;
            (inner.hwnd, was)
        };
        if was_visible && !hwnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    fn show_anchored(
        &mut self,
        clock_screen: RectF,
        pos: TaskbarPosition,
        detached_vertical: bool,
        mon: &dpi::MonitorRect,
        scale: f32,
    ) {
        let (hwnd, win_x, win_y, win_w, win_h) = {
            let mut inner = self.inner.borrow_mut();
            let today = Local::now().date_naive();
            inner.today = today;
            inner.view_year = today.year();
            inner.view_month = today.month();
            inner.selected_date = today;
            inner.scale = scale;
            inner.anchor_clock_screen = clock_screen;
            inner.anchor_pos = pos;
            inner.anchor_detached_vertical = detached_vertical;
            inner.anchor_mon = *mon;
            inner.hover_pos = None;
            inner.hovered_idx = None;
            inner.mouse_inside = false;
            inner.focus_lost = false;
            inner.pending_hide = false;
            inner.opened_at = Instant::now();
            inner.reload_month_and_day_events();
            inner.dirty = true;
            if !inner.redraw() {
                return;
            }
            inner.visible = true;
            inner.dirty = false;
            (
                inner.hwnd,
                inner.win_x,
                inner.win_y,
                inner.win_w,
                inner.win_h,
            )
        };

        if !hwnd.0.is_null() {
            activate_calendar_popup(hwnd, win_x, win_y, win_w, win_h);
        }
    }

    fn tick(&mut self, force_redraw: bool) {
        let should_hide = {
            let mut inner = self.inner.borrow_mut();
            if !inner.visible {
                return;
            }
            if inner.pending_hide {
                true
            } else if inner.opened_at.elapsed().as_millis() >= CALENDAR_FOCUS_GRACE_MS {
                if inner.focus_lost {
                    true
                } else {
                    let fg = unsafe { GetForegroundWindow() };
                    !fg.0.is_null() && fg != inner.hwnd
                }
            } else {
                inner.focus_lost = false;
                false
            }
        };

        if should_hide {
            self.hide();
            return;
        }

        let mut inner = self.inner.borrow_mut();
        let today_now = Local::now().date_naive();
        if inner.today != today_now {
            inner.today = today_now;
            inner.reload_month_and_day_events();
            inner.dirty = true;
        }
        if force_redraw || inner.dirty {
            inner.redraw();
            inner.dirty = false;
        }
    }
}

impl Drop for CalendarPopup {
    fn drop(&mut self) {
        let hwnd = {
            let mut inner = self.inner.borrow_mut();
            inner.visible = false;
            let h = inner.hwnd;
            inner.hwnd = HWND::default();
            h
        };
        if !hwnd.0.is_null() {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

impl CalendarPopupInner {
    fn reload_month_and_day_events(&mut self) {
        let month_events = calendar::events_for_month(self.view_year, self.view_month);
        self.event_days =
            compute_event_days_in_month(&month_events, self.view_year, self.view_month);
        self.day_events = calendar::events_for_day(self.selected_date);
    }

    fn reload_day_events(&mut self) {
        self.day_events = calendar::events_for_day(self.selected_date);
    }

    fn step_month(&mut self, delta: i32) {
        let (ny, nm) = shift_month(self.view_year, self.view_month, delta);
        self.view_year = ny;
        self.view_month = nm;
        // Keep selected day in the newly viewed month (prefer today if returning to current month).
        if ny == self.today.year() && nm == self.today.month() {
            self.selected_date = self.today;
        } else if let Some(d) = NaiveDate::from_ymd_opt(ny, nm, 1) {
            self.selected_date = d;
        }
        self.reload_month_and_day_events();
        self.dirty = true;
        self.redraw();
        self.dirty = false;
    }

    fn select_date(&mut self, date: NaiveDate) {
        let month_changed = date.year() != self.view_year || date.month() != self.view_month;
        self.selected_date = date;
        if month_changed {
            self.view_year = date.year();
            self.view_month = date.month();
            self.reload_month_and_day_events();
        } else {
            self.reload_day_events();
        }
        self.dirty = true;
        self.redraw();
        self.dirty = false;
    }

    fn redraw(&mut self) -> bool {
        let (cfg, font) = match self.state.lock() {
            Ok(s) => (s.config.clone(), resolve_font_family(s.config.font_family)),
            Err(_) => return false,
        };
        let palette = SurfacePalette::for_config(&cfg);

        let (win_w, win_h) = calendar_popup_size(self.day_events.len(), self.scale);
        let (win_x, win_y) = compute_calendar_popup_rect(
            self.anchor_clock_screen,
            self.anchor_pos,
            self.anchor_detached_vertical,
            &self.anchor_mon,
            win_w,
            win_h,
            self.scale,
        );
        if self.surface.resize(win_w, win_h).is_err() {
            return false;
        }
        self.win_x = win_x;
        self.win_y = win_y;
        self.win_w = win_w;
        self.win_h = win_h;

        let mut regions = Vec::with_capacity(48);
        let engine = self.engine.clone();
        let draw_res = self.surface.draw(&engine, |c| {
            c.clear(Rgba::TRANSPARENT);
            draw_calendar_popup(
                c,
                &palette,
                font,
                win_w as f32,
                win_h as f32,
                self.scale,
                self.view_year,
                self.view_month,
                self.today,
                self.selected_date,
                &self.event_days,
                &self.day_events,
                self.hover_pos,
                &mut regions,
            );
        });
        if draw_res.is_err() {
            return false;
        }
        let _ = self.surface.present(self.hwnd, self.win_x, self.win_y);
        self.hit_regions = regions;
        self.hovered_idx = self.hover_pos.and_then(|(hx, hy)| {
            self.hit_regions
                .iter()
                .rposition(|r| r.rect.contains(hx, hy))
        });
        true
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
        let new_hover = self.hit_regions.iter().rposition(|r| r.rect.contains(x, y));
        if new_hover != self.hovered_idx {
            self.hovered_idx = new_hover;
            self.redraw();
        }
    }

    fn handle_mouse_leave(&mut self) {
        self.mouse_inside = false;
        self.hover_pos = None;
        if self.hovered_idx.is_some() {
            self.hovered_idx = None;
            self.redraw();
        }
    }

    fn handle_lbutton_up(&mut self, x: f32, y: f32) {
        let hit = self
            .hit_regions
            .iter()
            .rev()
            .find(|r| r.rect.contains(x, y))
            .map(|r| r.target);
        match hit {
            Some(CalendarHitTarget::PrevMonth) => self.step_month(-1),
            Some(CalendarHitTarget::NextMonth) => self.step_month(1),
            Some(CalendarHitTarget::JumpToday) => {
                let today = Local::now().date_naive();
                self.today = today;
                self.select_date(today);
            }
            Some(CalendarHitTarget::DayCell(date)) => self.select_date(date),
            None => {}
        }
    }

    fn handle_key_down(&mut self, vk: u16) {
        let key = VIRTUAL_KEY(vk);
        if key == VK_ESCAPE {
            self.pending_hide = true;
        } else if key == VK_LEFT {
            self.select_date(self.selected_date - TimeDelta::days(1));
        } else if key == VK_RIGHT {
            self.select_date(self.selected_date + TimeDelta::days(1));
        } else if key == VK_UP {
            self.select_date(self.selected_date - TimeDelta::days(7));
        } else if key == VK_DOWN {
            self.select_date(self.selected_date + TimeDelta::days(7));
        }
    }
}

fn register_calendar_popup_class() -> windows::core::Result<()> {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    if REGISTERED.get().is_some() {
        return Ok(());
    }
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(calendar_popup_wndproc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("NotchMonardCalendarPopupClass"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    }
    let _ = REGISTERED.set(true);
    Ok(())
}

fn activate_calendar_popup(hwnd: HWND, win_x: i32, win_y: i32, win_w: u32, win_h: u32) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            win_x,
            win_y,
            win_w as i32,
            win_h as i32,
            SWP_SHOWWINDOW,
        );
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = BringWindowToTop(hwnd);
        if !SetForegroundWindow(hwnd).as_bool() {
            let fg = GetForegroundWindow();
            if !fg.0.is_null() && fg != hwnd {
                let fg_tid = GetWindowThreadProcessId(fg, None);
                let cur_tid = GetCurrentThreadId();
                if fg_tid != 0 && fg_tid != cur_tid {
                    let attached = AttachThreadInput(fg_tid, cur_tid, true).as_bool();
                    let _ = BringWindowToTop(hwnd);
                    let _ = SetForegroundWindow(hwnd);
                    if attached {
                        let _ = AttachThreadInput(fg_tid, cur_tid, false);
                    }
                }
            }
        }
        let _ = SetFocus(hwnd);
    }
}

unsafe extern "system" fn calendar_popup_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }

    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<CalendarPopupInner>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let cell = &*ptr;

    match msg {
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            if state == WA_INACTIVE {
                if let Ok(mut inner) = cell.try_borrow_mut() {
                    if inner.visible
                        && inner.opened_at.elapsed().as_millis() >= CALENDAR_FOCUS_GRACE_MS
                    {
                        inner.focus_lost = true;
                    }
                }
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                if inner.visible && inner.opened_at.elapsed().as_millis() >= CALENDAR_FOCUS_GRACE_MS
                {
                    inner.focus_lost = true;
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
        WM_LBUTTONUP => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_lbutton_up(lparam_x(lparam), lparam_y(lparam));
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16) as i16;
            if delta != 0 {
                if let Ok(mut inner) = cell.try_borrow_mut() {
                    inner.step_month(if delta > 0 { -1 } else { 1 });
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let hide_now = if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_key_down((wparam.0 & 0xFFFF) as u16);
                inner.pending_hide
            } else {
                false
            };
            if hide_now {
                if let Ok(mut inner) = cell.try_borrow_mut() {
                    inner.visible = false;
                    inner.pending_hide = false;
                }
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let has_hover = cell
                .try_borrow()
                .map(|inner| inner.hovered_idx.is_some())
                .unwrap_or(false);
            let cursor_id = if has_hover { IDC_HAND } else { IDC_ARROW };
            if let Ok(cursor) = LoadCursorW(None, cursor_id) {
                let _ = SetCursor(cursor);
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(test)]
mod stable_order_tests {
    use super::*;
    use chrono::TimeZone;

    fn app(hwnd: isize, exe: &str) -> RunningApp {
        RunningApp {
            hwnd,
            pid: 1,
            title: String::new(),
            exe_path: format!("C:\\{exe}.exe"),
            exe_name: exe.to_string(),
            is_active: false,
            is_minimized: false,
            monitor_key: 0,
            icon_rgba: None,
        }
    }

    fn order(running: &[RunningApp], map: &mut HashMap<isize, u64>, seq: &mut u64) -> Vec<isize> {
        let mut local: Vec<&RunningApp> = running.iter().collect();
        stable_order_apps(&mut local, map, seq, running);
        local.iter().map(|r| r.hwnd).collect()
    }

    fn disp(hwnd: isize, exe: &str) -> DisplayApp {
        DisplayApp {
            hwnd: Some(hwnd),
            name: exe.to_string(),
            title: format!("{exe}#{hwnd}"),
            exe_path: format!("C:\\{exe}.exe"),
            is_pinned: false,
            pinned_idx: None,
            is_running: true,
            is_active: false,
            is_minimized: false,
            icon_rgba: None,
            group: vec![hwnd],
        }
    }

    fn pinned(name: &str) -> PinnedApp {
        PinnedApp {
            name: name.to_string(),
            exe_path: format!("C:\\{name}.exe"),
        }
    }

    #[test]
    fn grouping_collapses_same_exe_and_targets_mru_window() {
        // Stable order: brave#1, telegram#2, brave#4. Z-order: brave#4 most recent.
        let mut apps = vec![disp(1, "brave"), disp(2, "telegram"), disp(4, "brave")];
        let running = vec![app(4, "brave"), app(2, "telegram"), app(1, "brave")];
        group_display_apps(&mut apps, &running);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].group, vec![1, 4]);
        assert_eq!(apps[0].hwnd, Some(4));
        assert_eq!(apps[1].group, vec![2]);
    }

    #[test]
    fn focus_change_does_not_reorder_and_same_exe_stays_grouped() {
        let mut map = HashMap::new();
        let mut seq = 0;
        // Z-order: brave#1 on top, then telegram, then notepad.
        let z1 = vec![app(1, "brave"), app(2, "telegram"), app(3, "notepad")];
        assert_eq!(order(&z1, &mut map, &mut seq), vec![3, 2, 1]);
        // A second Brave window opens and gets focus (top of Z-order).
        let z2 = vec![
            app(4, "brave"),
            app(1, "brave"),
            app(2, "telegram"),
            app(3, "notepad"),
        ];
        assert_eq!(order(&z2, &mut map, &mut seq), vec![3, 2, 1, 4]);
        // Focus notepad: Z-order changes, the button order does not.
        let z3 = vec![
            app(3, "notepad"),
            app(4, "brave"),
            app(1, "brave"),
            app(2, "telegram"),
        ];
        assert_eq!(order(&z3, &mut map, &mut seq), vec![3, 2, 1, 4]);
        // Closing a window drops it; the rest keep their slots.
        let z4 = vec![app(4, "brave"), app(3, "notepad")];
        assert_eq!(order(&z4, &mut map, &mut seq), vec![3, 4]);
    }

    #[test]
    fn pinned_app_reorder_handles_forward_backward_end_and_noop() {
        let mut list = vec![pinned("A"), pinned("B"), pinned("C"), pinned("D")];
        // No-op when dropped before self or immediately after self
        assert!(!reorder_pinned_apps(&mut list, 1, 1));
        assert!(!reorder_pinned_apps(&mut list, 1, 2));
        // Move A (0) before C (2) -> [B, A, C, D]
        assert!(reorder_pinned_apps(&mut list, 0, 2));
        assert_eq!(
            list.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            vec!["B", "A", "C", "D"]
        );
        // Move D (3) before B (0) -> [D, B, A, C]
        assert!(reorder_pinned_apps(&mut list, 3, 0));
        assert_eq!(
            list.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            vec!["D", "B", "A", "C"]
        );
        // Move D (0) to the end (insert_before=4) -> [B, A, C, D]
        assert!(reorder_pinned_apps(&mut list, 0, 4));
        assert_eq!(
            list.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            vec!["B", "A", "C", "D"]
        );
    }

    #[test]
    fn net_speed_formatting_covers_zero_kb_and_mb() {
        assert_eq!(format_net_speed(0.0), "0 KB/s");
        assert_eq!(format_net_speed(-5.0), "0 KB/s");
        assert_eq!(format_net_speed(4.2), "4.2 KB/s");
        assert_eq!(format_net_speed(512.0), "512 KB/s");
        assert_eq!(format_net_speed(2560.0), "2.5 MB/s");
    }

    #[test]
    fn vdesktop_visible_range_caps_at_six_and_slides() {
        assert_eq!(render::vdesktop_visible_range(3, 1), 0..3);
        assert_eq!(render::vdesktop_visible_range(6, 5), 0..6);
        assert_eq!(render::vdesktop_visible_range(9, 0), 0..6);
        assert_eq!(render::vdesktop_visible_range(9, 5), 3..9);
        assert_eq!(render::vdesktop_visible_range(9, 8), 3..9);
    }

    #[test]
    fn calendar_grid_starts_monday_and_event_days_handles_all_day() {
        // Dec 2026 starts on Tuesday -> grid starts Monday Nov 30, 2026
        let grid = render::calendar_grid_cells(2026, 12);
        assert_eq!(grid[0], NaiveDate::from_ymd_opt(2026, 11, 30).unwrap());
        assert_eq!(grid[1], NaiveDate::from_ymd_opt(2026, 12, 1).unwrap());
        assert_eq!(grid[41], NaiveDate::from_ymd_opt(2027, 1, 10).unwrap());

        let start = Local
            .from_local_datetime(
                &NaiveDate::from_ymd_opt(2026, 12, 20)
                    .unwrap()
                    .and_hms_opt(0, 0, 0)
                    .unwrap(),
            )
            .earliest()
            .unwrap();
        let end = Local
            .from_local_datetime(
                &NaiveDate::from_ymd_opt(2026, 12, 21)
                    .unwrap()
                    .and_hms_opt(0, 0, 0)
                    .unwrap(),
            )
            .earliest()
            .unwrap();
        let ev = CalendarEvent {
            title: "All-day holiday".into(),
            start_local: start,
            end_local: end,
            all_day: true,
            location: String::new(),
        };
        let days = compute_event_days_in_month(&[ev], 2026, 12);
        assert!(days[20]);
        assert!(!days[21]);
        assert!(!days[19]);
    }

    #[test]
    fn calendar_popup_rect_clamps_strictly_to_owning_monitor() {
        let secondary_mon = dpi::MonitorRect {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1080,
            work_left: 1920,
            work_top: 44,
            work_right: 3840,
            work_bottom: 1080,
            dpi: 96,
            is_primary: false,
        };
        // Clock near right edge of secondary monitor
        let clock = RectF::new(3720.0, 0.0, 100.0, 44.0);
        let (x, y) = compute_calendar_popup_rect(
            clock,
            TaskbarPosition::Top,
            false,
            &secondary_mon,
            296,
            380,
            1.0,
        );
        assert!(x >= secondary_mon.left + 8);
        assert!(x + 296 <= secondary_mon.right - 8);
        assert!(y >= secondary_mon.top + 44);
        assert!(y + 380 <= secondary_mon.bottom - 8);

        assert_eq!(shift_month(2026, 12, 1), (2027, 1));
        assert_eq!(shift_month(2026, 1, -1), (2025, 12));
    }

    #[test]
    fn top_reserved_thickness_covers_island_and_notch_overhang() {
        let mut cfg = AppConfig::default();
        cfg.taskbar_position = TaskbarPosition::Top;
        cfg.taskbar_layout = TaskbarLayout::Split;
        cfg.taskbar_horizontal_height = 40;
        cfg.island_enabled = true;
        cfg.shape = crate::config::IslandShape::Island;
        cfg.taskbar_style = crate::config::IslandShape::Island;
        cfg.distance_from_top = 0;
        // Island pill overhangs 7px below 40px bar + 1px clearance = 48px at 100% DPI
        assert_eq!(top_reserved_thickness(&cfg, 1.0), 48);
        assert_eq!(top_reserved_thickness(&cfg, 1.25), 60);

        // Floating Island adds distance_from_top
        cfg.distance_from_top = 6;
        assert_eq!(top_reserved_thickness(&cfg, 1.0), 54);

        // Notch shape ignores distance_from_top
        cfg.shape = crate::config::IslandShape::Notch;
        assert_eq!(top_reserved_thickness(&cfg, 1.0), 48);

        // Island disabled reserves only bar + split margin
        cfg.island_enabled = false;
        assert_eq!(top_reserved_thickness(&cfg, 1.0), 41);
    }
}
