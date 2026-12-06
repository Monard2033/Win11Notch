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

use chrono::Local;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SendInput, SetCapture, TrackMouseEvent, INPUT, INPUT_0,
    INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, TME_LEAVE, TRACKMOUSEEVENT, VIRTUAL_KEY, VK_LWIN,
};
use windows::Win32::UI::Shell::{ExtractIconExW, ABN_POSCHANGED};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, FindWindowW,
    GetWindowLongPtrW, IsWindowVisible, LoadCursorW, RegisterClassExW, SetCursor,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, GWLP_USERDATA, HICON, HWND_TOPMOST,
    IDC_ARROW, IDC_HAND, IDC_SIZEALL, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SW_HIDE, SW_SHOWNOACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::config::{AppConfig, PinnedApp, TaskbarLayout, TaskbarPosition};
use crate::state::{
    AppState, AudioCommand, BackgroundApp, IslandTab, MediaCommand, NoticeKind, RunningApp,
};
use crate::theme::{resolve_font_family, Rgba, SurfacePalette};
use crate::win32::d2d::{D2dEngine, LayeredSurface};
use crate::win32::dpi;
use crate::win32::taskbar_ctrl::{
    clamp_maximized_around_bar, close_window, enforce_windows_taskbar_hidden,
    enforce_work_area_and_clamp_maximized, enumerate_background_apps, enumerate_running_apps,
    find_app_window, focus_or_toggle_window, hicon_to_rgba32, launch_exe,
    open_windows_action_center, open_windows_settings, open_windows_start_menu,
    reclaim_work_area_if_replaced, AppBarGuard,
};
use crate::win32::{set_capture_exclusion, to_wide};

use geometry::{
    apps_panel_height, apps_panel_supported, apps_panel_width, compute_window_geometry,
    detect_edge_snap, horiz_bar_h, set_active_dpi_scale, set_active_render_scale,
    taskbar_res_scale_for, vert_bar_w, work_area_drifted, work_area_overlaps_bar,
};
use render::{
    capture_window_thumbnail_rgba, draw_apps_panel, draw_floating_badge, draw_horizontal_dock,
    draw_tooltip_near, draw_top_bar, draw_vertical_dock, draw_window_preview_card,
};

pub(super) const WM_APPBAR_CALLBACK: u32 = WM_APP + 101;
pub(super) const SNAP_THRESHOLD_PX: i32 = 24;
pub(super) const DETACH_DRAG_PX: i32 = 20;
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
    AppItem {
        hwnd: Option<isize>,
        exe_path: String,
        name: String,
        is_pinned: bool,
    },
    MediaPill,
    MetricsPill,
    VolumeQuick,
    DockToggle,
    RotateDetached,
    SettingsGear,
    ToggleAppsPanel,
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
pub(super) struct DisplayApp {
    pub(super) hwnd: Option<isize>,
    pub(super) name: String,
    pub(super) title: String,
    pub(super) exe_path: String,
    pub(super) is_pinned: bool,
    pub(super) is_running: bool,
    pub(super) is_active: bool,
    pub(super) is_minimized: bool,
    pub(super) icon_rgba: Option<(u32, u32, Vec<u8>)>,
}

#[derive(Debug, Clone)]
struct DragSession {
    start_cursor: (i32, i32),
    grab_offset: (i32, i32),
    started_docked: bool,
    detached_active: bool,
    snap_preview: Option<TaskbarPosition>,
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
    /// Throttle for clamping maximized windows around the bar on secondary displays.
    last_bar_clamp: Instant,
    local_dirty: bool,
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
            last_bar_clamp: Instant::now() - Duration::from_secs(5),
            local_dirty: true,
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
        let hwnd = self.inner.borrow().hwnd;
        set_capture_exclusion(hwnd, exclude);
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
        let (
            cfg,
            maximized,
            fullscreen,
            state_dirty,
            is_dragging,
            mouse_inside,
            hwnd,
            currently_visible,
        ) = {
            let inner = self.inner.borrow();
            let (cfg, max_d, full_d, dirty) = match inner.state.lock() {
                Ok(s) => (
                    s.config.clone(),
                    s.maximized_detected,
                    s.fullscreen_detected,
                    s.dirty_taskbar,
                ),
                Err(_) => return,
            };
            (
                cfg,
                max_d,
                full_d,
                dirty,
                inner.drag.is_some(),
                inner.mouse_inside,
                inner.hwnd,
                inner.visible,
            )
        };

        let top_attached = cfg.taskbar_enabled && cfg.taskbar_position == TaskbarPosition::Top;
        let hide_fs = if top_attached {
            cfg.hide_in_fullscreen_attached
        } else {
            cfg.hide_in_fullscreen
        };
        let should_show = cfg.taskbar_enabled
            && !(cfg.taskbar_hide_over_maximized && maximized && !is_dragging && !mouse_inside)
            && !(hide_fs && fullscreen && !is_dragging);

        // Only enumerate windows while the bar is actually visible and no
        // fullscreen game is running (keeps the poller out of the game's way).
        {
            let inner = self.inner.borrow();
            inner
                .poller_gate
                .store(should_show && !fullscreen, Ordering::Relaxed);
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
                // Lightshot's capture overlay (and games) count as fullscreen: hide the bar,
                // but keep the AppBar registered so the reserved work area is not reset.
                let keep_reservation = cfg.taskbar_enabled && fullscreen;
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
                let island_hwnd =
                    FindWindowW(w!("NotchMonard_IslandWindow"), PCWSTR::null()).unwrap_or_default();
                let insert_after =
                    if !island_hwnd.0.is_null() && IsWindowVisible(island_hwnd).as_bool() {
                        island_hwnd
                    } else {
                        HWND_TOPMOST
                    };
                let _ = SetWindowPos(
                    hwnd,
                    insert_after,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            self.inner.borrow_mut().visible = true;
        }

        // 7. Manage AppBar reservation & clamp maximized windows when docked & enabled
        {
            let mut inner = self.inner.borrow_mut();
            let mon = inner.monitor();
            // Only the instance on the primary display may own the native
            // work-area / replaced-taskbar paths.
            let primary_like = inner.is_primary && mon.is_primary;
            let reserve_active = cfg.taskbar_reserve_space
                && cfg.taskbar_position != TaskbarPosition::Detached
                && !is_dragging;

            if reserve_active {
                // Reserved strip must follow the same DPI-aware size as the bar.
                let dpi_s = (mon.dpi as f32 / 96.0).clamp(0.85, 2.0);
                let hh = (horiz_bar_h(&cfg) * dpi_s).max(1.0);
                let vw = (vert_bar_w(&cfg) * dpi_s).max(1.0);
                let thickness = match cfg.taskbar_position {
                    TaskbarPosition::Top => {
                        let split_margin = if cfg.taskbar_layout == TaskbarLayout::Split {
                            dpi_s
                        } else {
                            0.0
                        };
                        // Reserved flush with the bar for the rounded Island style;
                        // the Notch style keeps its extra open zone so the notch can
                        // protrude cleanly below the bar.
                        let open_zone = if cfg.taskbar_style == crate::config::IslandShape::Notch {
                            10.0 * dpi_s
                        } else {
                            0.0
                        };
                        (hh + split_margin + open_zone).ceil() as i32
                    }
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
                        && if primary_like {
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
                    let appbar_replace = cfg.taskbar_replace_windows && primary_like;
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
                    if primary_like {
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
                    // Ensure Top Taskbar stays strictly underneath the Island/Notch after AppBar reserve
                    if cfg.taskbar_position == TaskbarPosition::Top {
                        unsafe {
                            if let Ok(island_hwnd) =
                                FindWindowW(w!("NotchMonard_IslandWindow"), PCWSTR::null())
                            {
                                if !island_hwnd.0.is_null()
                                    && IsWindowVisible(island_hwnd).as_bool()
                                {
                                    let _ = SetWindowPos(
                                        island_hwnd,
                                        HWND_TOPMOST,
                                        0,
                                        0,
                                        0,
                                        0,
                                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                                    );
                                }
                            }
                        }
                    }
                    inner.local_dirty = true;
                } else if cfg.taskbar_replace_windows
                    && inner.last_enforce.elapsed() >= Duration::from_millis(150)
                {
                    enforce_windows_taskbar_hidden();
                    inner.last_enforce = Instant::now();
                }

                // Secondary displays: Windows ignores third-party AppBar
                // work-area reservations there, so keep already-maximized
                // windows clamped to the strip below the bar. Runs whenever the
                // bar height/position changes and as a throttled watchdog.
                if !primary_like
                    && cfg.taskbar_replace_windows
                    && inner.last_bar_clamp.elapsed() >= Duration::from_millis(400)
                {
                    inner.last_bar_clamp = Instant::now();
                    let bar = RECT {
                        left: inner.bar_screen_x,
                        top: inner.bar_screen_y,
                        right: inner.bar_screen_x + inner.bar_w_px,
                        bottom: inner.bar_screen_y + inner.bar_h_px,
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

    fn merge_apps(&mut self, cfg: &AppConfig, running: &[RunningApp]) -> Vec<DisplayApp> {
        // Per-monitor button placement: "All taskbars" mirrors every window on
        // every display (legacy), the window modes keep an app button only on
        // the taskbar of the display that hosts the window.
        let mon = self.monitor();
        let mon_key = dpi::monitor_key(&mon);
        let is_main = mon.is_primary;
        let local: Vec<&RunningApp> = running
            .iter()
            .filter(|r| match cfg.taskbar_apps_mode {
                crate::config::TaskbarAppsMode::AllTaskbars => true,
                crate::config::TaskbarAppsMode::WindowTaskbar => r.monitor_key == mon_key,
                crate::config::TaskbarAppsMode::MainAndWindowTaskbar => {
                    is_main || r.monitor_key == mon_key
                }
            })
            .collect();

        let mut consumed = vec![false; local.len()];
        let mut result = Vec::with_capacity(cfg.taskbar_pinned_apps.len() + local.len());

        for pinned in &cfg.taskbar_pinned_apps {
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
                    is_running: true,
                    is_active: r.is_active,
                    is_minimized: r.is_minimized,
                    icon_rgba: r.icon_rgba.clone(),
                });
            } else {
                let icon = self.cached_pinned_icon(&pinned.exe_path);
                result.push(DisplayApp {
                    hwnd: None,
                    name: pinned.name.clone(),
                    title: pinned.name.clone(),
                    exe_path: pinned.exe_path.clone(),
                    is_pinned: true,
                    is_running: false,
                    is_active: false,
                    is_minimized: false,
                    icon_rgba: icon,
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
                    is_running: true,
                    is_active: r.is_active,
                    is_minimized: r.is_minimized,
                    icon_rgba: r.icon_rgba.clone(),
                });
            }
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
            island_w,
        ) = snap;

        let apps = self.merge_apps(&cfg, &running_apps);
        let palette = SurfacePalette::from_style(cfg.surface, cfg.higher_contrast_text);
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

        let (win_x, win_y, win_w, win_h, bar_rect, is_vertical) = compute_window_geometry(
            &cfg,
            &apps,
            media_has_session,
            is_dragging,
            horiz_bar_h(&cfg),
            &mon,
            render_scale,
            panel_extra,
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
                None => (bar_rect.x + bar_rect.w - panel_w - 12.0 * render_scale).clamp(min_x, max_x),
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
                    &time_str,
                    &date_str,
                    island_w,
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
                    &time_str,
                    &date_str,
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
                    &time_str,
                    &date_str,
                    panel_open,
                    hover_pos,
                    snap_preview,
                    &mut regions,
                );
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
        if self.apps_panel_open {
            let inside_panel = self
                .apps_panel_rect
                .is_some_and(|r| r.contains(x, y));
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

        let hit = self.hit_test(x, y).map(|r| (r.rect, r.target.clone()));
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
            HitTarget::AppItem {
                hwnd, exe_path, ..
            } => {
                if let Some(h) = hwnd {
                    focus_or_toggle_window(h);
                } else {
                    launch_exe(&exe_path);
                }
                if self.apps_panel_open {
                    self.apps_panel_open = false;
                    self.local_dirty = true;
                    self.redraw();
                }
            }
            HitTarget::BackgroundApp {
                pid, exe_path, ..
            } => {
                if pid == std::process::id() {
                    if let Ok(mut s) = self.state.lock() {
                        s.request_open_settings = true;
                    }
                } else if let Some(h) = find_app_window(pid) {
                    focus_or_toggle_window(h);
                } else if !exe_path.trim().is_empty() {
                    launch_exe(&exe_path);
                }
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
                    s.active_tab = IslandTab::System;
                    s.request_island_expand(key, Some(IslandTab::System));
                    s.dirty_island = true;
                }
            }
            HitTarget::VolumeQuick => {
                let key = self.island_expand_key();
                if let Ok(mut s) = self.state.lock() {
                    s.active_tab = IslandTab::Controls;
                    s.request_island_expand(key, Some(IslandTab::Controls));
                    s.dirty_island = true;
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
            HitTarget::SettingsGear => {
                if let Ok(mut s) = self.state.lock() {
                    s.request_open_settings = true;
                    s.dirty_settings = true;
                }
            }
            HitTarget::ClockDate => {
                let key = self.island_expand_key();
                if let Ok(mut s) = self.state.lock() {
                    s.active_tab = IslandTab::Timer;
                    s.request_island_expand(key, Some(IslandTab::Timer));
                    s.dirty_island = true;
                }
            }
            HitTarget::NotificationBell => {
                let key = self.island_expand_key();
                if let Ok(mut s) = self.state.lock() {
                    s.active_tab = IslandTab::Notifications;
                    s.request_island_expand(key, Some(IslandTab::Notifications));
                    s.dirty_island = true;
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
        let target = self.hit_test(x, y).map(|r| r.target.clone());
        let Some(target) = target else {
            return;
        };

        match target {
            HitTarget::AppItem {
                exe_path,
                name,
                is_pinned,
                ..
            } => {
                if exe_path.trim().is_empty() {
                    return;
                }
                if let Ok(mut s) = self.state.lock() {
                    if is_pinned {
                        s.config
                            .taskbar_pinned_apps
                            .retain(|p| !p.exe_path.eq_ignore_ascii_case(&exe_path));
                        s.push_notice("Taskbar", format!("Unpinned {name}"), None, NoticeKind::Info);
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
            HitTarget::DockToggle => {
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
            HitTarget::MediaPill => {
                let key = self.island_expand_key();
                if let Ok(mut s) = self.state.lock() {
                    s.active_tab = IslandTab::Music;
                    s.request_island_expand(key, Some(IslandTab::Music));
                    s.dirty_island = true;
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
                open_windows_action_center();
            }
            HitTarget::StartButton => {
                open_windows_start_menu();
            }
            _ => {}
        }
    }

    fn handle_mbutton_up(&mut self, x: f32, y: f32) {
        let target = self.hit_test(x, y).map(|r| r.target.clone());
        if let Some(HitTarget::AppItem {
            hwnd: Some(h), ..
        }) = target
        {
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

    fn handle_set_cursor(&self) -> bool {
        let cursor_id = if self.drag.is_some() {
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
        WM_CAPTURECHANGED => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.drag = None;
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
