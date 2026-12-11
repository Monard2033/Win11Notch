pub mod files;
pub mod indexer;
pub mod recent;
pub mod render;

use std::cell::RefCell;
use std::mem::size_of;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VK_CONTROL, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_NEXT, VK_PRIOR,
    VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreateWindowExW, DefWindowProcW, DestroyWindow, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowThreadProcessId, LoadCursorW, PostQuitMessage, RegisterClassExW,
    SetCursor, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWLP_USERDATA,
    HWND_TOPMOST, IDC_ARROW, IDC_HAND, SWP_SHOWWINDOW, SW_HIDE, SW_SHOW, WA_INACTIVE,
    WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETCURSOR,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::config::{FontChoice, PinnedApp, SurfaceStyle};
use crate::services::quick_tools::{self, PowerCommand};
use crate::services::notifications;
use crate::state::{AppState, NoticeKind};
use crate::ui::icons::IconId;
use crate::win32::d2d::{D2dEngine, LayeredSurface};
use crate::win32::dpi::{self, MonitorRect};
use crate::win32::set_capture_exclusion;
use crate::win32::taskbar_ctrl::{launch_exe, open_windows_start_menu};

use indexer::{
    build_search_results, compute_anchored_position, resolution_scale, spawn_start_menu_indexer,
    IndexedApp,
};

const CURSOR_BLINK_MS: u128 = 530;
const FOCUS_GRACE_MS: u128 = 120;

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
pub(super) enum QuickActionId {
    OpenSettings,
    ToggleIsland,
    KeepAwake,
    ScreenSnip,
    ColorPicker,
    ToggleDarkMode,
    EmptyRecycleBin,
    LockPc,
    TaskManager,
    FileExplorer,
    WindowsTerminal,
    QuitApp,
    Sleep,
    Restart,
    ShutDown,
    SignOut,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct QuickActionSpec {
    pub(super) id: QuickActionId,
    pub(super) title: &'static str,
    pub(super) short_hint: &'static str,
    pub(super) keywords: &'static str,
    pub(super) icon: IconId,
}

pub(super) const ALL_QUICK_ACTIONS: &[QuickActionSpec] = &[
    QuickActionSpec {
        id: QuickActionId::OpenSettings,
        title: "Settings",
        short_hint: "Prefs",
        keywords: "preferences config options notchmonard",
        icon: IconId::Gear,
    },
    QuickActionSpec {
        id: QuickActionId::KeepAwake,
        title: "Keep Awake",
        short_hint: "Awake",
        keywords: "caffeine sleep display screen prevent idle",
        icon: IconId::Coffee,
    },
    QuickActionSpec {
        id: QuickActionId::ScreenSnip,
        title: "Screen Snip",
        short_hint: "Snip",
        keywords: "screenshot capture snipping tool clip",
        icon: IconId::Scissors,
    },
    QuickActionSpec {
        id: QuickActionId::ColorPicker,
        title: "Color Picker",
        short_hint: "Hex",
        keywords: "eyedropper hex rgb color sample",
        icon: IconId::Eyedropper,
    },
    QuickActionSpec {
        id: QuickActionId::ToggleDarkMode,
        title: "Toggle Dark Mode",
        short_hint: "Theme",
        keywords: "dark light mode theme appearance windows",
        icon: IconId::Moon,
    },
    QuickActionSpec {
        id: QuickActionId::LockPc,
        title: "Lock PC",
        short_hint: "Win+L",
        keywords: "lock workstation screen security sleep",
        icon: IconId::Lock,
    },
    QuickActionSpec {
        id: QuickActionId::ToggleIsland,
        title: "Toggle Island",
        short_hint: "Island",
        keywords: "dynamic island notch show hide",
        icon: IconId::Sparkles,
    },
    QuickActionSpec {
        id: QuickActionId::EmptyRecycleBin,
        title: "Empty Recycle Bin",
        short_hint: "Clean",
        keywords: "trash bin delete clean storage",
        icon: IconId::Trash,
    },
    QuickActionSpec {
        id: QuickActionId::TaskManager,
        title: "Task Manager",
        short_hint: "CPU",
        keywords: "processes performance memory taskmgr",
        icon: IconId::Cpu,
    },
    QuickActionSpec {
        id: QuickActionId::FileExplorer,
        title: "File Explorer",
        short_hint: "Files",
        keywords: "files folders directory explorer",
        icon: IconId::Folder,
    },
    QuickActionSpec {
        id: QuickActionId::WindowsTerminal,
        title: "Windows Terminal",
        short_hint: "Shell",
        keywords: "cmd powershell console shell wt terminal",
        icon: IconId::Terminal,
    },
    QuickActionSpec {
        id: QuickActionId::QuitApp,
        title: "Quit NotchMonard",
        short_hint: "Exit",
        keywords: "exit close quit app notchmonard",
        icon: IconId::Close,
    },
    QuickActionSpec {
        id: QuickActionId::Sleep,
        title: "Sleep",
        short_hint: "Sleep",
        keywords: "suspend standby power sleep",
        icon: IconId::Moon,
    },
    QuickActionSpec {
        id: QuickActionId::Restart,
        title: "Restart",
        short_hint: "Reboot",
        keywords: "reboot restart power",
        icon: IconId::Restart,
    },
    QuickActionSpec {
        id: QuickActionId::ShutDown,
        title: "Shut down",
        short_hint: "Power",
        keywords: "shutdown power off turn off",
        icon: IconId::Power,
    },
    QuickActionSpec {
        id: QuickActionId::SignOut,
        title: "Sign out",
        short_hint: "Log off",
        keywords: "logoff logout sign out user session",
        icon: IconId::Lock,
    },
];

/// Power actions that end the session: they need a second click within
/// `POWER_CONFIRM_WINDOW` (from the footer buttons or from search + Enter).
pub(super) fn power_command_for(id: QuickActionId) -> Option<PowerCommand> {
    match id {
        QuickActionId::Sleep => Some(PowerCommand::Sleep),
        QuickActionId::Restart => Some(PowerCommand::Restart),
        QuickActionId::ShutDown => Some(PowerCommand::ShutDown),
        QuickActionId::SignOut => Some(PowerCommand::SignOut),
        _ => None,
    }
}

pub(super) const POWER_CONFIRM_WINDOW: Duration = Duration::from_millis(3500);
const RECENT_MAX: usize = 6;

#[derive(Debug, Clone)]
pub(super) enum SearchTarget {
    QuickAction(QuickActionId),
    LaunchPath { path: String },
    /// Copy a text result (calculator) to the clipboard.
    CopyText(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SearchCategory {
    Action,
    Pinned,
    App,
    Calc,
    Setting,
    File,
    Folder,
    Web,
}

impl SearchCategory {
    pub(super) fn label(self) -> &'static str {
        match self {
            SearchCategory::Action => "Action",
            SearchCategory::Pinned => "Pinned",
            SearchCategory::App => "App",
            SearchCategory::Calc => "Calc",
            SearchCategory::Setting => "Setting",
            SearchCategory::File => "File",
            SearchCategory::Folder => "Folder",
            SearchCategory::Web => "Web",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct SearchEntry {
    pub(super) title: String,
    pub(super) category: SearchCategory,
    pub(super) icon: Option<IconId>,
    pub(super) target: SearchTarget,
    pub(super) score: i32,
}

#[derive(Debug, Clone)]
pub(super) enum HitAction {
    ClearQuery,
    LaunchPath(String),
    QuickAction(QuickActionId),
    OpenWindowsStart,
    SelectSearchRow(usize),
    /// Open a recent file (its `.lnk` in the shell Recent folder).
    OpenRecent(String),
}

#[derive(Debug, Clone)]
pub(super) struct HitRegion {
    pub(super) rect: RectF,
    pub(super) action: HitAction,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RenderConfigSig {
    pub(super) surface: SurfaceStyle,
    pub(super) font: FontChoice,
    pub(super) higher_contrast: bool,
    pub(super) keep_awake: bool,
    pub(super) pinned_len: usize,
    pub(super) stats_sig: (u8, u8, u8),
}

struct StartMenuInner {
    pub(super) hwnd: HWND,
    pub(super) state: AppState,
    pub(super) engine: Rc<D2dEngine>,
    pub(super) surface: LayeredSurface,

    pub(super) win_x: i32,
    pub(super) win_y: i32,
    pub(super) win_w: u32,
    pub(super) win_h: u32,
    pub(super) visible: bool,
    pub(super) opened_at: Instant,
    pub(super) focus_lost: bool,
    pub(super) pending_hide: bool,

    pub(super) query: String,
    pub(super) selected_idx: usize,
    pub(super) scroll_offset: usize,
    pub(super) visible_search_rows: usize,
    pub(super) cached_results: Vec<SearchEntry>,
    pub(super) results_dirty: bool,

    pub(super) hover_pos: Option<(f32, f32)>,
    pub(super) hovered_idx: Option<usize>,
    pub(super) pressed_idx: Option<usize>,
    pub(super) mouse_inside: bool,
    pub(super) hit_regions: Vec<HitRegion>,

    pub(super) cursor_on: bool,
    pub(super) last_blink_at: Instant,
    pub(super) local_dirty: bool,
    pub(super) last_sig: Option<RenderConfigSig>,

    pub(super) indexed_apps: Vec<IndexedApp>,
    pub(super) shared_index: Arc<Mutex<Vec<IndexedApp>>>,
    pub(super) index_ready: Arc<AtomicBool>,
    pub(super) indexer_stop: Arc<AtomicBool>,

    /// Names of files/folders in the user's folders, for Start search.
    pub(super) file_index: Arc<Vec<files::FileEntry>>,
    pub(super) shared_files: files::SharedFileIndex,
    pub(super) files_building: Arc<AtomicBool>,
    pub(super) files_built_at: Option<Instant>,

    /// Recent files shown on the home screen (refreshed every time the menu opens).
    pub(super) recent_items: Vec<recent::RecentItem>,
    /// Shell icons for pinned apps / recent files, keyed by lowercase path.
    pub(super) icon_cache: HashMap<String, Option<(u32, u32, Vec<u8>)>>,
    /// A session-ending power action waiting for its confirmation click.
    pub(super) power_armed: Option<(QuickActionId, Instant)>,
}

/// Sleek, minimal NotchMonard Mini Start & Quick Search Launcher rendered via Direct2D `LayeredSurface`.
pub struct StartMenuWindow {
    inner: Rc<RefCell<StartMenuInner>>,
}

impl StartMenuWindow {
    pub fn create(state: AppState, engine: Rc<D2dEngine>) -> windows::core::Result<Self> {
        register_start_menu_class()?;

        let hinstance = unsafe { GetModuleHandleW(None)? };
        let initial_w = 404u32;
        let initial_h = 464u32;

        // No WS_EX_NOACTIVATE: this launcher activates on open so the user can type immediately.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("NotchMonardStartMenuClass"),
                w!("NotchMonard Start"),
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

        let exclude = state
            .lock()
            .map(|s| s.config.hide_from_capture)
            .unwrap_or(false);
        set_capture_exclusion(hwnd, exclude);

        let shared_index = Arc::new(Mutex::new(Vec::new()));
        let index_ready = Arc::new(AtomicBool::new(false));
        let indexer_stop = Arc::new(AtomicBool::new(false));

        spawn_start_menu_indexer(
            Arc::clone(&shared_index),
            Arc::clone(&index_ready),
            Arc::clone(&indexer_stop),
        );
        let shared_files: files::SharedFileIndex = Arc::new(Mutex::new(None));
        let files_building = Arc::new(AtomicBool::new(false));
        files::spawn_file_indexer(
            Arc::clone(&shared_files),
            Arc::clone(&files_building),
            Arc::clone(&indexer_stop),
        );

        let now = Instant::now();
        let inner = Rc::new(RefCell::new(StartMenuInner {
            hwnd,
            state,
            engine,
            surface,
            win_x: 0,
            win_y: 0,
            win_w: initial_w,
            win_h: initial_h,
            visible: false,
            opened_at: now,
            focus_lost: false,
            pending_hide: false,
            query: String::new(),
            selected_idx: 0,
            scroll_offset: 0,
            visible_search_rows: 7,
            cached_results: Vec::new(),
            results_dirty: true,
            hover_pos: None,
            hovered_idx: None,
            pressed_idx: None,
            mouse_inside: false,
            hit_regions: Vec::with_capacity(32),
            cursor_on: true,
            last_blink_at: now,
            local_dirty: true,
            last_sig: None,
            indexed_apps: Vec::new(),
            shared_index,
            index_ready,
            indexer_stop,
            file_index: Arc::new(Vec::new()),
            shared_files,
            files_building,
            files_built_at: None,
            recent_items: Vec::new(),
            icon_cache: HashMap::new(),
            power_armed: None,
        }));

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&inner) as isize);
        }

        Ok(Self { inner })
    }

    pub fn hwnd(&self) -> HWND {
        self.inner.borrow().hwnd
    }

    pub fn is_visible(&self) -> bool {
        self.inner.borrow().visible
    }

    pub fn apply_capture_exclusion(&self, exclude: bool) {
        let hwnd = self.inner.borrow().hwnd;
        set_capture_exclusion(hwnd, exclude);
    }

    pub fn hide(&mut self) {
        let (hwnd, was_visible) = {
            let mut inner = self.inner.borrow_mut();
            let was = inner.visible;
            inner.visible = false;
            inner.focus_lost = false;
            inner.pending_hide = false;
            inner.hover_pos = None;
            inner.hovered_idx = None;
            inner.pressed_idx = None;
            (inner.hwnd, was)
        };
        if was_visible && !hwnd.0.is_null() {
            unsafe {
                let _ = ReleaseCapture();
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    /// Toggle visibility anchored near `(anchor_x, anchor_y)` inside the target monitor's work area.
    /// When opening, resets the search query, draws immediately, and activates for instant typing.
    pub fn toggle_at(&mut self, anchor_x: i32, anchor_y: i32) {
        if self.is_visible() {
            self.hide();
            return;
        }

        let mon = dpi::monitor_from_point(anchor_x, anchor_y);
        let hwnd = {
            let mut inner = self.inner.borrow_mut();
            inner.sync_indexed_apps();
            inner.refresh_file_index_if_stale();
            inner.recent_items = recent::load_recent_items(RECENT_MAX);
            inner.power_armed = None;
            inner.query.clear();
            inner.selected_idx = 0;
            inner.scroll_offset = 0;
            inner.results_dirty = true;
            inner.hover_pos = None;
            inner.hovered_idx = None;
            inner.pressed_idx = None;
            inner.focus_lost = false;
            inner.pending_hide = false;
            inner.cursor_on = true;
            inner.last_blink_at = Instant::now();
            inner.opened_at = Instant::now();
            inner.local_dirty = true;

            let (win_w, win_h) = inner.compute_window_size(&mon);
            let (win_x, win_y) = compute_anchored_position(anchor_x, anchor_y, win_w, win_h, &mon);
            inner.win_x = win_x;
            inner.win_y = win_y;
            inner.win_w = win_w;
            inner.win_h = win_h;

            if !inner.redraw() {
                return;
            }
            inner.visible = true;
            inner.local_dirty = false;
            inner.hwnd
        };

        let (win_x, win_y, win_w, win_h) = {
            let inner = self.inner.borrow();
            (inner.win_x, inner.win_y, inner.win_w, inner.win_h)
        };

        if !hwnd.0.is_null() {
            activate_window_for_typing(hwnd, win_x, win_y, win_w, win_h);
        }
    }

    /// Handle auto-hide on focus loss, cursor blinking, background index ingestion, and dirty redraws.
    pub fn tick(&mut self) {
        let should_hide = {
            let mut inner = self.inner.borrow_mut();
            inner.sync_indexed_apps();

            if !inner.visible {
                false
            } else if inner.pending_hide {
                true
            } else if inner.opened_at.elapsed().as_millis() >= FOCUS_GRACE_MS {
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
        if !inner.visible {
            return;
        }

        if inner
            .power_armed
            .map(|(_, at)| at.elapsed() >= POWER_CONFIRM_WINDOW)
            .unwrap_or(false)
        {
            inner.power_armed = None;
            inner.local_dirty = true;
        }

        if inner.last_blink_at.elapsed().as_millis() >= CURSOR_BLINK_MS {
            inner.cursor_on = !inner.cursor_on;
            inner.last_blink_at = Instant::now();
            inner.local_dirty = true;
        }

        let current_sig = inner.read_config_sig();
        if current_sig.as_ref() != inner.last_sig.as_ref() {
            inner.local_dirty = true;
        }

        if inner.local_dirty {
            let _ = inner.redraw();
            inner.local_dirty = false;
        }
    }
}

impl Drop for StartMenuWindow {
    fn drop(&mut self) {
        let hwnd = {
            let mut inner = self.inner.borrow_mut();
            inner.indexer_stop.store(true, Ordering::Relaxed);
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

impl StartMenuInner {
    /// Rebuild the file index in the background when it is older than
    /// `files::REFRESH_AFTER` (the menu keeps using the old one meanwhile).
    fn refresh_file_index_if_stale(&mut self) {
        let stale = self
            .files_built_at
            .map(|t| t.elapsed() >= files::REFRESH_AFTER)
            .unwrap_or(false);
        if stale {
            self.files_built_at = Some(Instant::now());
            files::spawn_file_indexer(
                Arc::clone(&self.shared_files),
                Arc::clone(&self.files_building),
                Arc::clone(&self.indexer_stop),
            );
        }
    }

    fn sync_indexed_apps(&mut self) {
        let fresh_files = self.shared_files.lock().ok().and_then(|mut g| g.take());
        if let Some(files) = fresh_files {
            self.file_index = files;
            self.files_built_at = Some(Instant::now());
            self.results_dirty = true;
            if self.visible && !self.query.trim().is_empty() {
                self.local_dirty = true;
            }
        }
        if self.index_ready.swap(false, Ordering::AcqRel) {
            if let Ok(guard) = self.shared_index.lock() {
                self.indexed_apps = guard.clone();
                self.results_dirty = true;
                if self.visible && !self.query.trim().is_empty() {
                    self.local_dirty = true;
                }
            }
        }
    }

    fn read_config_sig(&self) -> Option<RenderConfigSig> {
        self.state.lock().ok().map(|s| RenderConfigSig {
            surface: s.config.surface,
            font: s.config.font_family,
            higher_contrast: s.config.higher_contrast_text,
            keep_awake: s.keep_awake_active,
            pinned_len: s.config.taskbar_pinned_apps.len(),
            stats_sig: stats_signature(&s.stats),
        })
    }

    fn compute_window_size(&self, mon: &MonitorRect) -> (u32, u32) {
        let s = resolution_scale(mon);
        let pinned_count = self
            .state
            .lock()
            .map(|st| st.config.taskbar_pinned_apps.len())
            .unwrap_or(0);

        let base_h = if pinned_count > 4 { 496.0 } else { 460.0 };
        let pad = 4u32; // 2px border safety margin per side inside LayeredSurface
        let w = ((400.0 * s).round() as u32)
            .saturating_add(pad)
            .min(mon.work_width().saturating_sub(16).max(280) as u32);
        let h = ((base_h * s).round() as u32)
            .saturating_add(pad)
            .min(mon.work_height().saturating_sub(16).max(320) as u32);
        (w, h)
    }

    pub(super) fn refresh_search_results(&mut self, pinned_apps: &[PinnedApp]) {
        if !self.results_dirty {
            return;
        }
        self.results_dirty = false;
        self.cached_results =
            build_search_results(&self.query, pinned_apps, &self.indexed_apps, &self.file_index);
        if self.cached_results.is_empty() {
            self.selected_idx = 0;
            self.scroll_offset = 0;
        } else if self.selected_idx >= self.cached_results.len() {
            self.selected_idx = self.cached_results.len() - 1;
        }
        self.ensure_selection_visible();
    }

    fn ensure_selection_visible(&mut self) {
        let vis = self.visible_search_rows.max(1);
        if self.selected_idx < self.scroll_offset {
            self.scroll_offset = self.selected_idx;
        } else if self.selected_idx >= self.scroll_offset + vis {
            self.scroll_offset = self.selected_idx + 1 - vis;
        }
        let max_off = self.cached_results.len().saturating_sub(vis);
        if self.scroll_offset > max_off {
            self.scroll_offset = max_off;
        }
    }

    fn hit_test(&self, px: f32, py: f32) -> Option<usize> {
        self.hit_regions
            .iter()
            .rposition(|r| r.rect.contains(px, py))
    }

    fn handle_mouse_move(&mut self, px: f32, py: f32) {
        if !self.mouse_inside {
            self.mouse_inside = true;
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: self.hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
        }
        self.hover_pos = Some((px, py));
        let new_idx = self.hit_test(px, py);
        if new_idx != self.hovered_idx {
            self.hovered_idx = new_idx;
            self.local_dirty = true;
        }
    }

    fn handle_mouse_leave(&mut self) {
        self.mouse_inside = false;
        if self.hover_pos.is_some() || self.hovered_idx.is_some() {
            self.hover_pos = None;
            self.hovered_idx = None;
            self.local_dirty = true;
        }
    }

    fn handle_lbutton_down(&mut self, px: f32, py: f32) {
        self.hover_pos = Some((px, py));
        self.pressed_idx = self.hit_test(px, py);
        unsafe {
            let _ = SetCapture(self.hwnd);
        }
    }

    fn handle_lbutton_up(&mut self, px: f32, py: f32) -> Option<HitAction> {
        unsafe {
            let _ = ReleaseCapture();
        }
        let pressed = self.pressed_idx.take();
        let released = self.hit_test(px, py);
        match (pressed, released) {
            (Some(p), Some(r)) if p == r => self.hit_regions.get(r).map(|hr| hr.action.clone()),
            _ => None,
        }
    }

    fn handle_mouse_wheel(&mut self, delta: i16) {
        if self.query.trim().is_empty() || self.cached_results.is_empty() {
            return;
        }
        let vis = self.visible_search_rows.max(1);
        let max_off = self.cached_results.len().saturating_sub(vis);
        if delta < 0 {
            self.scroll_offset = (self.scroll_offset + 1).min(max_off);
        } else if delta > 0 {
            self.scroll_offset = self.scroll_offset.saturating_sub(1);
        }
        self.local_dirty = true;
    }

    fn handle_key_down(&mut self, vk: u16) -> Option<HitAction> {
        match vk {
            x if x == VK_ESCAPE.0 => {
                if !self.query.is_empty() {
                    self.query.clear();
                    self.selected_idx = 0;
                    self.scroll_offset = 0;
                    self.results_dirty = true;
                    self.cursor_on = true;
                    self.last_blink_at = Instant::now();
                    self.local_dirty = true;
                } else {
                    self.pending_hide = true;
                }
                None
            }
            x if x == VK_RETURN.0 => {
                if !self.query.trim().is_empty() {
                    // Same path as clicking the row (handles power confirmation,
                    // calculator copy, settings / web links).
                    self.cached_results
                        .get(self.selected_idx)
                        .map(|_| HitAction::SelectSearchRow(self.selected_idx))
                } else {
                    None
                }
            }
            x if x == VK_UP.0 => {
                if !self.query.trim().is_empty() && !self.cached_results.is_empty() {
                    if self.selected_idx > 0 {
                        self.selected_idx -= 1;
                    } else {
                        self.selected_idx = self.cached_results.len() - 1;
                    }
                    self.ensure_selection_visible();
                    self.local_dirty = true;
                }
                None
            }
            x if x == VK_DOWN.0 => {
                if !self.query.trim().is_empty() && !self.cached_results.is_empty() {
                    if self.selected_idx + 1 < self.cached_results.len() {
                        self.selected_idx += 1;
                    } else {
                        self.selected_idx = 0;
                    }
                    self.ensure_selection_visible();
                    self.local_dirty = true;
                }
                None
            }
            x if x == VK_PRIOR.0 => {
                if !self.query.trim().is_empty() && !self.cached_results.is_empty() {
                    let step = self.visible_search_rows.max(1);
                    self.selected_idx = self.selected_idx.saturating_sub(step);
                    self.ensure_selection_visible();
                    self.local_dirty = true;
                }
                None
            }
            x if x == VK_NEXT.0 => {
                if !self.query.trim().is_empty() && !self.cached_results.is_empty() {
                    let step = self.visible_search_rows.max(1);
                    self.selected_idx =
                        (self.selected_idx + step).min(self.cached_results.len() - 1);
                    self.ensure_selection_visible();
                    self.local_dirty = true;
                }
                None
            }
            x if x == VK_HOME.0 => {
                if !self.query.trim().is_empty() && !self.cached_results.is_empty() {
                    self.selected_idx = 0;
                    self.ensure_selection_visible();
                    self.local_dirty = true;
                }
                None
            }
            x if x == VK_END.0 => {
                if !self.query.trim().is_empty() && !self.cached_results.is_empty() {
                    self.selected_idx = self.cached_results.len() - 1;
                    self.ensure_selection_visible();
                    self.local_dirty = true;
                }
                None
            }
            _ => None,
        }
    }

    fn handle_char(&mut self, code: u32) {
        if code == 0x08 {
            let ctrl_held = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };
            if ctrl_held {
                pop_last_word(&mut self.query);
            } else {
                self.query.pop();
            }
            self.on_query_edited();
            return;
        }
        if code == 0x7F {
            pop_last_word(&mut self.query);
            self.on_query_edited();
            return;
        }
        if code < 0x20 {
            return;
        }
        if let Some(ch) = char::from_u32(code) {
            if !ch.is_control() && self.query.chars().count() < 64 {
                self.query.push(ch);
                self.on_query_edited();
            }
        }
    }

    fn on_query_edited(&mut self) {
        self.selected_idx = 0;
        self.scroll_offset = 0;
        self.results_dirty = true;
        self.cursor_on = true;
        self.last_blink_at = Instant::now();
        self.local_dirty = true;
    }

    fn resolve_action(&mut self, action: HitAction) -> Option<ResolvedExec> {
        match action {
            HitAction::ClearQuery => {
                self.query.clear();
                self.on_query_edited();
                None
            }
            HitAction::SelectSearchRow(idx) => {
                let entry = self.cached_results.get(idx)?;
                match &entry.target {
                    SearchTarget::QuickAction(id) => {
                        let id = *id;
                        self.confirm_quick_action(id)
                    }
                    SearchTarget::LaunchPath { path } => Some(ResolvedExec::LaunchPath(path.clone())),
                    SearchTarget::CopyText(text) => Some(ResolvedExec::CopyText(text.clone())),
                }
            }
            HitAction::LaunchPath(path) => Some(ResolvedExec::LaunchPath(path)),
            HitAction::OpenRecent(path) => Some(ResolvedExec::LaunchPath(path)),
            HitAction::QuickAction(id) => self.confirm_quick_action(id),
            HitAction::OpenWindowsStart => Some(ResolvedExec::OpenWindowsStart),
        }
    }

    /// Session-ending power actions run only on a second activation within
    /// `POWER_CONFIRM_WINDOW`; the first one arms the button and keeps the menu open.
    fn confirm_quick_action(&mut self, id: QuickActionId) -> Option<ResolvedExec> {
        if power_command_for(id).is_none() || id == QuickActionId::Sleep {
            return Some(ResolvedExec::QuickAction(id));
        }
        let armed = matches!(self.power_armed, Some((a, at)) if a == id && at.elapsed() < POWER_CONFIRM_WINDOW);
        if armed {
            self.power_armed = None;
            Some(ResolvedExec::QuickAction(id))
        } else {
            self.power_armed = Some((id, Instant::now()));
            self.local_dirty = true;
            None
        }
    }

    /// File-type icon for a recent file name (cached per extension).
    pub(super) fn cached_type_icon(&mut self, file_name: &str) -> Option<(u32, u32, Vec<u8>)> {
        let ext = std::path::Path::new(file_name)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let key = format!("type:.{ext}");
        if let Some(hit) = self.icon_cache.get(&key) {
            return hit.clone();
        }
        let icon = crate::win32::taskbar_ctrl::extract_file_type_icon_rgba(&format!("file.{ext}"));
        if self.icon_cache.len() > 96 {
            self.icon_cache.clear();
        }
        self.icon_cache.insert(key, icon.clone());
        icon
    }
    /// Shell icon for `path`, extracted once and cached (bounded).
    pub(super) fn cached_icon(&mut self, path: &str) -> Option<(u32, u32, Vec<u8>)> {
        let key = path.trim().to_ascii_lowercase();
        if key.is_empty() {
            return None;
        }
        if let Some(hit) = self.icon_cache.get(&key) {
            return hit.clone();
        }
        let icon = crate::win32::taskbar_ctrl::extract_path_icon_rgba(path);
        if self.icon_cache.len() > 256 {
            self.icon_cache.clear();
        }
        self.icon_cache.insert(key, icon.clone());
        icon
    }
}

pub(super) fn quick_action_spec(id: QuickActionId) -> Option<&'static QuickActionSpec> {
    ALL_QUICK_ACTIONS.iter().find(|s| s.id == id)
}

enum ResolvedExec {
    LaunchPath(String),
    CopyText(String),
    QuickAction(QuickActionId),
    OpenWindowsStart,
}

fn execute_resolved(cell: &RefCell<StartMenuInner>, exec: ResolvedExec) {
    let (hwnd, state) = {
        let mut inner = cell.borrow_mut();
        inner.visible = false;
        inner.focus_lost = false;
        inner.pending_hide = false;
        inner.hover_pos = None;
        inner.hovered_idx = None;
        inner.pressed_idx = None;
        (inner.hwnd, inner.state.clone())
    };

    if !hwnd.0.is_null() {
        unsafe {
            let _ = ReleaseCapture();
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }

    match exec {
        ResolvedExec::LaunchPath(path) => {
            launch_exe(&path);
        }
        ResolvedExec::OpenWindowsStart => {
            open_windows_start_menu();
        }
        ResolvedExec::CopyText(text) => {
            if crate::services::clipboard::set_clipboard_text(&text).is_ok() {
                notifications::push_toast(&state, "Copied", text, None, NoticeKind::Clipboard);
            }
        }
        ResolvedExec::QuickAction(id) => execute_quick_action(id, &state),
    }
}

fn execute_quick_action(id: QuickActionId, state: &AppState) {
    match id {
        QuickActionId::OpenSettings => {
            if let Ok(mut s) = state.lock() {
                s.request_open_settings = true;
            }
        }
        QuickActionId::ToggleIsland => {
            let cfg_opt = state.lock().ok().map(|mut s| {
                s.config.island_enabled = !s.config.island_enabled;
                let enabled = s.config.island_enabled;
                s.dirty_island = true;
                s.dirty_settings = true;
                s.push_notice(
                    "Dynamic Island",
                    if enabled { "Island enabled" } else { "Island hidden" },
                    None,
                    NoticeKind::Info,
                );
                s.config.clone()
            });
            if let Some(cfg) = cfg_opt {
                let _ = cfg.save();
            }
        }
        QuickActionId::KeepAwake => {
            let new_val = state.lock().ok().map(|mut s| {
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
            });
            if let Some(v) = new_val {
                quick_tools::apply_keep_awake(v);
            }
        }
        QuickActionId::ScreenSnip => {
            quick_tools::trigger_screenshot_snip();
        }
        QuickActionId::ColorPicker => {
            if let Ok(mut s) = state.lock() {
                s.request_color_picker = true;
            }
        }
        QuickActionId::ToggleDarkMode => {
            let res = quick_tools::toggle_windows_dark_mode();
            if let Ok(mut s) = state.lock() {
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
            }
        }
        QuickActionId::EmptyRecycleBin => {
            let st = state.clone();
            let _ = thread::spawn(move || {
                quick_tools::empty_recycle_bin();
                notifications::push_toast(&st, "Recycle Bin", "Emptied", None, NoticeKind::Success);
            });
        }
        QuickActionId::LockPc => {
            quick_tools::lock_workstation();
        }
        QuickActionId::TaskManager => {
            launch_exe("taskmgr.exe");
        }
        QuickActionId::FileExplorer => {
            launch_exe(r"C:\Windows\explorer.exe");
        }
        QuickActionId::WindowsTerminal => {
            launch_exe("wt.exe");
        }
        QuickActionId::QuitApp => {
            if let Ok(mut s) = state.lock() {
                s.request_quit = true;
            }
            unsafe {
                PostQuitMessage(0);
            }
        }
        QuickActionId::Sleep
        | QuickActionId::Restart
        | QuickActionId::ShutDown
        | QuickActionId::SignOut => {
            if let Some(cmd) = power_command_for(id) {
                quick_tools::run_power_command(cmd);
            }
        }
    }
}

/// Coarse system-glance signature so the Start home redraws when the shown
/// CPU / RAM / disk percentages change (whole percents, not every sample).
pub(super) fn stats_signature(st: &crate::state::SystemStats) -> (u8, u8, u8) {
    (
        st.cpu_percent.clamp(0.0, 100.0) as u8,
        st.ram_percent.clamp(0.0, 100.0) as u8,
        st.disk_percent.clamp(0.0, 100.0) as u8,
    )
}

fn pop_last_word(s: &mut String) {
    while s.ends_with(' ') {
        s.pop();
    }
    while let Some(c) = s.chars().next_back() {
        if c == ' ' {
            break;
        }
        s.pop();
    }
}

fn register_start_menu_class() -> windows::core::Result<()> {
    static REGISTERED: OnceLock<bool> = OnceLock::new();
    if REGISTERED.get().is_some() {
        return Ok(());
    }
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(start_menu_wndproc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("NotchMonardStartMenuClass"),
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
fn wparam_wheel_delta(wp: WPARAM) -> i16 {
    ((wp.0 >> 16) & 0xFFFF) as u16 as i16
}

unsafe extern "system" fn start_menu_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<StartMenuInner>;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let cell = &*ptr;

    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_CLOSE => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.pending_hide = true;
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                if let Ok(mut inner) = cell.try_borrow_mut() {
                    if inner.visible && inner.opened_at.elapsed().as_millis() >= FOCUS_GRACE_MS {
                        inner.focus_lost = true;
                    }
                }
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                if inner.visible && inner.opened_at.elapsed().as_millis() >= FOCUS_GRACE_MS {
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
        WM_LBUTTONDOWN => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_lbutton_down(lparam_x(lparam), lparam_y(lparam));
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let resolved = if let Ok(mut inner) = cell.try_borrow_mut() {
                inner
                    .handle_lbutton_up(lparam_x(lparam), lparam_y(lparam))
                    .and_then(|act| inner.resolve_action(act))
            } else {
                None
            };
            if let Some(exec) = resolved {
                execute_resolved(cell, exec);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.pressed_idx = None;
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_mouse_wheel(wparam_wheel_delta(wparam));
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let resolved = if let Ok(mut inner) = cell.try_borrow_mut() {
                inner
                    .handle_key_down((wparam.0 & 0xFFFF) as u16)
                    .and_then(|act| inner.resolve_action(act))
            } else {
                None
            };
            if let Some(exec) = resolved {
                execute_resolved(cell, exec);
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_char(wparam.0 as u32);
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

fn activate_window_for_typing(hwnd: HWND, win_x: i32, win_y: i32, win_w: u32, win_h: u32) {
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
