pub mod files;
pub mod indexer;
pub mod recent;
pub mod render;

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::size_of;
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VK_CONTROL, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN,
    VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreateWindowExW, DefWindowProcW, DestroyWindow, GetForegroundWindow,
    GetWindowLongPtrW, GetWindowThreadProcessId, LoadCursorW, PostQuitMessage, RegisterClassExW,
    SetCursor, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWLP_USERDATA,
    HWND_TOPMOST, IDC_ARROW, IDC_HAND, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE,
    SW_SHOW, WA_INACTIVE, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DPICHANGED,
    WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEHWHEEL,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::config::{FontChoice, PinnedApp, SurfaceStyle};
use crate::services::notifications;
use crate::services::quick_tools::{self, PowerCommand};
use crate::services::snippets::{self, Snippet};
use crate::state::{AppState, NoticeKind};
use crate::ui::icons::IconId;
use crate::win32::d2d::{D2dEngine, LayeredSurface};
use crate::win32::dpi::{self, MonitorRect};
use crate::win32::jumplist::{self, ResumeItem};
use crate::win32::set_capture_exclusion;
use crate::win32::taskbar_ctrl::{launch_exe, open_windows_start_menu};

use indexer::{
    build_search_results, compute_anchored_position, dpi_scale_for_monitor, scale_from_dpi,
    spawn_start_menu_indexer, IndexedApp,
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
const RESUME_MAX: usize = 4;
pub(super) const PINNED_COLS: usize = 4;
pub(super) const FOOTER_BUTTON_COUNT: usize = 5;

#[derive(Debug, Clone)]
pub(super) enum SearchTarget {
    QuickAction(QuickActionId),
    LaunchPath {
        path: String,
    },
    /// Copy a text result (calculator) to the clipboard.
    CopyText(String),
    /// Copy a currency conversion result to the clipboard with a currency toast.
    CopyCurrency(String),
    /// Copy a Snippet / Prompt Vault entry to the clipboard.
    CopySnippet {
        title: String,
        content: String,
    },
    /// Execute a PowerShell command in Windows Terminal (falling back to powershell.exe).
    RunTerminalCommand(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SearchCategory {
    Action,
    Pinned,
    App,
    Calc,
    Currency,
    Terminal,
    Snippet,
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
            SearchCategory::Currency => "FX",
            SearchCategory::Terminal => "Shell",
            SearchCategory::Snippet => "Snippet",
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
    pub(super) subtitle: Option<String>,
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
    /// Launch a Resume / Jump List item by index in `StartMenuInner::resume_items`.
    OpenResume(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HomeFocus {
    Search,
    Pinned,
    Recent,
    Resume,
    Footer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HomeNavKey {
    Tab,
    BackTab,
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct HomeSectionCounts {
    pub(super) pinned: usize,
    pub(super) recent: usize,
    pub(super) resume: usize,
    pub(super) footer: usize,
}

impl HomeSectionCounts {
    pub(super) fn count_for(self, section: HomeFocus) -> usize {
        match section {
            HomeFocus::Search => 1,
            HomeFocus::Pinned => self.pinned,
            HomeFocus::Recent => self.recent,
            HomeFocus::Resume => self.resume,
            HomeFocus::Footer => self.footer,
        }
    }
}

const HOME_FOCUS_ORDER: [HomeFocus; 5] = [
    HomeFocus::Search,
    HomeFocus::Pinned,
    HomeFocus::Recent,
    HomeFocus::Resume,
    HomeFocus::Footer,
];

pub(super) fn next_focus_section(
    current: HomeFocus,
    reverse: bool,
    counts: HomeSectionCounts,
) -> HomeFocus {
    let cur_pos = HOME_FOCUS_ORDER
        .iter()
        .position(|&s| s == current)
        .unwrap_or(0);
    let len = HOME_FOCUS_ORDER.len();
    for step in 1..=len {
        let idx = if reverse {
            (cur_pos + len - (step % len)) % len
        } else {
            (cur_pos + step) % len
        };
        let cand = HOME_FOCUS_ORDER[idx];
        if counts.count_for(cand) > 0 {
            return cand;
        }
    }
    HomeFocus::Search
}

pub(super) fn step_home_selection(
    focus: HomeFocus,
    idx: usize,
    key: HomeNavKey,
    counts: HomeSectionCounts,
    pinned_cols: usize,
) -> (HomeFocus, usize) {
    match key {
        HomeNavKey::Tab => return (next_focus_section(focus, false, counts), 0),
        HomeNavKey::BackTab => return (next_focus_section(focus, true, counts), 0),
        _ => {}
    }

    match focus {
        HomeFocus::Search => match key {
            HomeNavKey::Down => (next_focus_section(HomeFocus::Search, false, counts), 0),
            HomeNavKey::Up => (next_focus_section(HomeFocus::Search, true, counts), 0),
            HomeNavKey::Left | HomeNavKey::Right | HomeNavKey::Tab | HomeNavKey::BackTab => {
                (HomeFocus::Search, 0)
            }
        },
        HomeFocus::Pinned => {
            let n = counts.pinned;
            if n == 0 {
                return (HomeFocus::Search, 0);
            }
            let cols = pinned_cols.max(1);
            let i = idx.min(n - 1);
            let next = match key {
                HomeNavKey::Left => {
                    if i > 0 {
                        i - 1
                    } else {
                        n - 1
                    }
                }
                HomeNavKey::Right => (i + 1) % n,
                HomeNavKey::Down => {
                    if i + cols < n {
                        i + cols
                    } else if i / cols < (n - 1) / cols {
                        n - 1
                    } else {
                        i % cols
                    }
                }
                HomeNavKey::Up => {
                    if i >= cols {
                        i - cols
                    } else {
                        let col = i % cols;
                        let last_row = (n - 1) / cols;
                        (last_row * cols + col).min(n - 1)
                    }
                }
                HomeNavKey::Tab | HomeNavKey::BackTab => i,
            };
            (HomeFocus::Pinned, next)
        }
        HomeFocus::Recent | HomeFocus::Resume => {
            let n = counts.count_for(focus);
            if n == 0 {
                return (HomeFocus::Search, 0);
            }
            let i = idx.min(n - 1);
            let next = match key {
                HomeNavKey::Up | HomeNavKey::Left => {
                    if i > 0 {
                        i - 1
                    } else {
                        n - 1
                    }
                }
                HomeNavKey::Down | HomeNavKey::Right => (i + 1) % n,
                HomeNavKey::Tab | HomeNavKey::BackTab => i,
            };
            (focus, next)
        }
        HomeFocus::Footer => {
            let n = counts.footer;
            if n == 0 {
                return (HomeFocus::Search, 0);
            }
            let i = idx.min(n - 1);
            let next = match key {
                HomeNavKey::Left | HomeNavKey::Up => {
                    if i > 0 {
                        i - 1
                    } else {
                        n - 1
                    }
                }
                HomeNavKey::Right | HomeNavKey::Down => (i + 1) % n,
                HomeNavKey::Tab | HomeNavKey::BackTab => i,
            };
            (HomeFocus::Footer, next)
        }
    }
}

/// Smoothly accumulate horizontal wheel / precision touchpad deltas into discrete
/// scroll steps (`120` units per detent), resetting on direction change.
pub(super) fn accumulate_hwheel_steps(accum: &mut i32, delta: i16) -> i32 {
    if delta == 0 {
        return 0;
    }
    let d = delta as i32;
    if (*accum > 0 && d < 0) || (*accum < 0 && d > 0) {
        *accum = 0;
    }
    *accum = accum.saturating_add(d);
    let steps = *accum / 120;
    *accum %= 120;
    steps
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
    pub(super) dpi: u32,
    pub(super) resume_len: usize,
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
    pub(super) current_dpi: u32,
    pub(super) anchor_pos: Option<(i32, i32)>,
    pub(super) visible: bool,
    pub(super) opened_at: Instant,
    pub(super) focus_lost: bool,
    pub(super) pending_hide: bool,

    pub(super) query: String,
    pub(super) selected_idx: usize,
    pub(super) scroll_offset: usize,
    pub(super) hwheel_accum: i32,
    pub(super) visible_search_rows: usize,
    pub(super) cached_results: Vec<SearchEntry>,
    pub(super) results_dirty: bool,

    pub(super) home_focus: HomeFocus,
    pub(super) home_idx: usize,
    pub(super) rendered_pinned_count: usize,
    pub(super) rendered_recent_count: usize,
    pub(super) rendered_resume_count: usize,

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

    /// Snippets / Prompt Vault loaded from `%APPDATA%\NotchMonard\snippets.json`.
    pub(super) snippets: Vec<Snippet>,
    /// Recent files shown on the home screen (refreshed every time the menu opens).
    pub(super) recent_items: Vec<recent::RecentItem>,
    /// "Continuă de unde ai rămas" (recent Explorer folders + Jump List items).
    pub(super) resume_items: Vec<ResumeItem>,
    /// Shell icons for pinned apps / recent files / resume items, keyed by lowercase path.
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
        let primary = dpi::primary_monitor();
        let initial_scale = dpi_scale_for_monitor(&primary);
        let initial_w = ((416.0 * initial_scale).round() as u32).saturating_add(4);
        let initial_h = ((460.0 * initial_scale).round() as u32).saturating_add(4);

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

        let initial_dpi = if primary.dpi > 0 { primary.dpi } else { 96 };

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
            current_dpi: initial_dpi,
            anchor_pos: None,
            visible: false,
            opened_at: now,
            focus_lost: false,
            pending_hide: false,
            query: String::new(),
            selected_idx: 0,
            scroll_offset: 0,
            hwheel_accum: 0,
            visible_search_rows: 7,
            cached_results: Vec::new(),
            results_dirty: true,
            home_focus: HomeFocus::Search,
            home_idx: 0,
            rendered_pinned_count: 0,
            rendered_recent_count: 0,
            rendered_resume_count: 0,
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
            snippets: Vec::new(),
            recent_items: Vec::new(),
            resume_items: Vec::new(),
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
            inner.hwheel_accum = 0;
            inner.home_focus = HomeFocus::Search;
            inner.home_idx = 0;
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
            inner.resume_items = jumplist::recent_resume_items(RESUME_MAX);
            inner.snippets = snippets::load_snippets();
            inner.power_armed = None;
            inner.query.clear();
            inner.selected_idx = 0;
            inner.scroll_offset = 0;
            inner.hwheel_accum = 0;
            inner.home_focus = HomeFocus::Search;
            inner.home_idx = 0;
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
            inner.current_dpi = if mon.dpi > 0 { mon.dpi } else { 96 };
            inner.anchor_pos = Some((anchor_x, anchor_y));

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
            dpi: self.current_dpi,
            resume_len: self.resume_items.len(),
        })
    }

    fn compute_window_size(&self, mon: &MonitorRect) -> (u32, u32) {
        let s = if self.current_dpi > 0 {
            scale_from_dpi(self.current_dpi)
        } else {
            dpi_scale_for_monitor(mon)
        };
        self.compute_window_size_for_scale(mon, s)
    }

    fn compute_window_size_for_scale(&self, mon: &MonitorRect, s: f32) -> (u32, u32) {
        let pinned_count = self
            .state
            .lock()
            .map(|st| st.config.taskbar_pinned_apps.len())
            .unwrap_or(0);

        let resume_n = self.resume_items.len().min(RESUME_MAX);
        let base_h = if resume_n == 0 {
            if pinned_count > 4 {
                476.0
            } else {
                440.0
            }
        } else {
            let chrome = if pinned_count > 4 { 415.0 } else { 369.0 };
            chrome + 18.0 + resume_n as f32 * 34.0
        };
        let pad = 4u32; // 2px border safety margin per side inside LayeredSurface
        let w = ((416.0 * s).round() as u32)
            .saturating_add(pad)
            .min(mon.work_width().saturating_sub(16).max(280) as u32);
        let h = ((base_h * s).round() as u32)
            .saturating_add(pad)
            .min(mon.work_height().saturating_sub(16).max(320) as u32);
        (w, h)
    }

    fn handle_dpi_changed(&mut self, new_dpi: u32, suggested_rect: Option<RECT>) {
        let mon = if let Some(rc) = suggested_rect {
            let cx = rc.left.saturating_add(rc.right) / 2;
            let cy = rc.top.saturating_add(rc.bottom) / 2;
            dpi::monitor_from_point(cx, cy)
        } else {
            dpi::monitor_from_window(self.hwnd)
        };
        let effective_dpi = if new_dpi > 0 {
            new_dpi
        } else if mon.dpi > 0 {
            mon.dpi
        } else {
            96
        };
        self.current_dpi = effective_dpi;

        let s = scale_from_dpi(effective_dpi);
        let (win_w, win_h) = self.compute_window_size_for_scale(&mon, s);
        let (win_x, win_y) = if let Some((ax, ay)) = self.anchor_pos {
            if ax >= mon.left && ax <= mon.right && ay >= mon.top && ay <= mon.bottom {
                compute_anchored_position(ax, ay, win_w, win_h, &mon)
            } else if let Some(rc) = suggested_rect {
                clamp_rect_origin_to_monitor(rc.left, rc.top, win_w, win_h, &mon)
            } else {
                clamp_rect_origin_to_monitor(self.win_x, self.win_y, win_w, win_h, &mon)
            }
        } else if let Some(rc) = suggested_rect {
            clamp_rect_origin_to_monitor(rc.left, rc.top, win_w, win_h, &mon)
        } else {
            clamp_rect_origin_to_monitor(self.win_x, self.win_y, win_w, win_h, &mon)
        };

        let geom_changed = win_x != self.win_x
            || win_y != self.win_y
            || win_w != self.win_w
            || win_h != self.win_h;
        self.win_x = win_x;
        self.win_y = win_y;
        self.win_w = win_w;
        self.win_h = win_h;
        self.local_dirty = true;

        if self.visible && !self.hwnd.0.is_null() {
            if geom_changed {
                unsafe {
                    let _ = SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        self.win_x,
                        self.win_y,
                        self.win_w as i32,
                        self.win_h as i32,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            if self.redraw() {
                self.local_dirty = false;
            }
        }
    }

    pub(super) fn refresh_search_results(&mut self, pinned_apps: &[PinnedApp]) {
        if !self.results_dirty {
            return;
        }
        self.results_dirty = false;
        self.cached_results = build_search_results(
            &self.query,
            pinned_apps,
            &self.indexed_apps,
            &self.file_index,
            &self.snippets,
        );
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

    fn handle_mouse_hwheel(&mut self, delta: i16) {
        let steps = accumulate_hwheel_steps(&mut self.hwheel_accum, delta);
        if steps == 0 || self.query.trim().is_empty() || self.cached_results.is_empty() {
            return;
        }
        let vis = self.visible_search_rows.max(1);
        let max_off = self.cached_results.len().saturating_sub(vis);
        let next = if steps > 0 {
            self.scroll_offset
                .saturating_add(steps as usize)
                .min(max_off)
        } else {
            self.scroll_offset
                .saturating_sub(steps.unsigned_abs() as usize)
        };
        if next != self.scroll_offset {
            self.scroll_offset = next;
            self.local_dirty = true;
        }
    }

    fn home_section_counts(&self) -> HomeSectionCounts {
        HomeSectionCounts {
            pinned: self.rendered_pinned_count,
            recent: self.rendered_recent_count.min(self.recent_items.len()),
            resume: self.rendered_resume_count.min(self.resume_items.len()),
            footer: FOOTER_BUTTON_COUNT,
        }
    }

    fn activate_home_focus(&mut self) -> Option<HitAction> {
        match self.home_focus {
            HomeFocus::Search => None,
            HomeFocus::Pinned => {
                let pinned = self
                    .state
                    .lock()
                    .ok()
                    .map(|s| s.config.taskbar_pinned_apps.clone())
                    .unwrap_or_default();
                let tiles = render::build_home_tiles(&pinned);
                tiles.get(self.home_idx).map(|t| t.action.clone())
            }
            HomeFocus::Recent => self
                .recent_items
                .get(self.home_idx)
                .map(|r| HitAction::OpenRecent(r.path.clone())),
            HomeFocus::Resume => {
                if self.home_idx < self.resume_items.len() {
                    Some(HitAction::OpenResume(self.home_idx))
                } else {
                    None
                }
            }
            HomeFocus::Footer => match self.home_idx {
                0 => {
                    if self.power_armed.is_some() {
                        self.power_armed = None;
                        self.local_dirty = true;
                        None
                    } else {
                        Some(HitAction::OpenWindowsStart)
                    }
                }
                1 => Some(HitAction::QuickAction(QuickActionId::LockPc)),
                2 => Some(HitAction::QuickAction(QuickActionId::Sleep)),
                3 => Some(HitAction::QuickAction(QuickActionId::Restart)),
                4 => Some(HitAction::QuickAction(QuickActionId::ShutDown)),
                _ => None,
            },
        }
    }

    fn handle_key_down(&mut self, vk: u16) -> Option<HitAction> {
        let is_search = !self.query.trim().is_empty();

        match vk {
            x if x == VK_ESCAPE.0 => {
                if !self.query.is_empty() {
                    self.query.clear();
                    self.home_focus = HomeFocus::Search;
                    self.home_idx = 0;
                    self.selected_idx = 0;
                    self.scroll_offset = 0;
                    self.results_dirty = true;
                    self.cursor_on = true;
                    self.last_blink_at = Instant::now();
                    self.local_dirty = true;
                } else if self.home_focus != HomeFocus::Search {
                    self.home_focus = HomeFocus::Search;
                    self.home_idx = 0;
                    self.power_armed = None;
                    self.cursor_on = true;
                    self.last_blink_at = Instant::now();
                    self.local_dirty = true;
                } else {
                    self.pending_hide = true;
                }
                None
            }
            x if x == VK_TAB.0 => {
                if !is_search {
                    let shift_held = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
                    let key = if shift_held {
                        HomeNavKey::BackTab
                    } else {
                        HomeNavKey::Tab
                    };
                    let counts = self.home_section_counts();
                    let (next_focus, next_idx) = step_home_selection(
                        self.home_focus,
                        self.home_idx,
                        key,
                        counts,
                        PINNED_COLS,
                    );
                    self.home_focus = next_focus;
                    self.home_idx = next_idx;
                    self.cursor_on = next_focus == HomeFocus::Search;
                    self.last_blink_at = Instant::now();
                    self.local_dirty = true;
                }
                None
            }
            x if x == VK_RETURN.0 => {
                if is_search {
                    // Same path as clicking the row (handles power confirmation,
                    // calculator/currency/snippet copy, terminal commands, settings / web links).
                    self.cached_results
                        .get(self.selected_idx)
                        .map(|_| HitAction::SelectSearchRow(self.selected_idx))
                } else {
                    self.activate_home_focus()
                }
            }
            x if x == VK_LEFT.0 || x == VK_RIGHT.0 => {
                if !is_search {
                    let key = if x == VK_LEFT.0 {
                        HomeNavKey::Left
                    } else {
                        HomeNavKey::Right
                    };
                    let counts = self.home_section_counts();
                    let (next_focus, next_idx) = step_home_selection(
                        self.home_focus,
                        self.home_idx,
                        key,
                        counts,
                        PINNED_COLS,
                    );
                    if next_focus != self.home_focus || next_idx != self.home_idx {
                        self.home_focus = next_focus;
                        self.home_idx = next_idx;
                        self.local_dirty = true;
                    }
                }
                None
            }
            x if x == VK_UP.0 => {
                if is_search {
                    if !self.cached_results.is_empty() {
                        if self.selected_idx > 0 {
                            self.selected_idx -= 1;
                        } else {
                            self.selected_idx = self.cached_results.len() - 1;
                        }
                        self.ensure_selection_visible();
                        self.local_dirty = true;
                    }
                } else {
                    let counts = self.home_section_counts();
                    let (next_focus, next_idx) = step_home_selection(
                        self.home_focus,
                        self.home_idx,
                        HomeNavKey::Up,
                        counts,
                        PINNED_COLS,
                    );
                    if next_focus != self.home_focus || next_idx != self.home_idx {
                        self.home_focus = next_focus;
                        self.home_idx = next_idx;
                        self.local_dirty = true;
                    }
                }
                None
            }
            x if x == VK_DOWN.0 => {
                if is_search {
                    if !self.cached_results.is_empty() {
                        if self.selected_idx + 1 < self.cached_results.len() {
                            self.selected_idx += 1;
                        } else {
                            self.selected_idx = 0;
                        }
                        self.ensure_selection_visible();
                        self.local_dirty = true;
                    }
                } else {
                    let counts = self.home_section_counts();
                    let (next_focus, next_idx) = step_home_selection(
                        self.home_focus,
                        self.home_idx,
                        HomeNavKey::Down,
                        counts,
                        PINNED_COLS,
                    );
                    if next_focus != self.home_focus || next_idx != self.home_idx {
                        self.home_focus = next_focus;
                        self.home_idx = next_idx;
                        self.local_dirty = true;
                    }
                }
                None
            }
            x if x == VK_PRIOR.0 => {
                if is_search && !self.cached_results.is_empty() {
                    let step = self.visible_search_rows.max(1);
                    self.selected_idx = self.selected_idx.saturating_sub(step);
                    self.ensure_selection_visible();
                    self.local_dirty = true;
                }
                None
            }
            x if x == VK_NEXT.0 => {
                if is_search && !self.cached_results.is_empty() {
                    let step = self.visible_search_rows.max(1);
                    self.selected_idx =
                        (self.selected_idx + step).min(self.cached_results.len() - 1);
                    self.ensure_selection_visible();
                    self.local_dirty = true;
                }
                None
            }
            x if x == VK_HOME.0 => {
                if is_search && !self.cached_results.is_empty() {
                    self.selected_idx = 0;
                    self.ensure_selection_visible();
                    self.local_dirty = true;
                } else if !is_search && self.home_focus != HomeFocus::Search {
                    self.home_idx = 0;
                    self.local_dirty = true;
                }
                None
            }
            x if x == VK_END.0 => {
                if is_search && !self.cached_results.is_empty() {
                    self.selected_idx = self.cached_results.len() - 1;
                    self.ensure_selection_visible();
                    self.local_dirty = true;
                } else if !is_search && self.home_focus != HomeFocus::Search {
                    let n = self.home_section_counts().count_for(self.home_focus);
                    if n > 0 {
                        self.home_idx = n - 1;
                        self.local_dirty = true;
                    }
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
        self.home_focus = HomeFocus::Search;
        self.home_idx = 0;
        self.selected_idx = 0;
        self.scroll_offset = 0;
        self.hwheel_accum = 0;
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
                    SearchTarget::LaunchPath { path } => {
                        Some(ResolvedExec::LaunchPath(path.clone()))
                    }
                    SearchTarget::CopyText(text) => Some(ResolvedExec::CopyText(text.clone())),
                    SearchTarget::CopyCurrency(text) => {
                        Some(ResolvedExec::CopyCurrency(text.clone()))
                    }
                    SearchTarget::CopySnippet { title, content } => {
                        Some(ResolvedExec::CopySnippet {
                            title: title.clone(),
                            content: content.clone(),
                        })
                    }
                    SearchTarget::RunTerminalCommand(cmd) => {
                        Some(ResolvedExec::RunTerminalCommand(cmd.clone()))
                    }
                }
            }
            HitAction::LaunchPath(path) => Some(ResolvedExec::LaunchPath(path)),
            HitAction::OpenRecent(path) => Some(ResolvedExec::LaunchPath(path)),
            HitAction::OpenResume(idx) => self
                .resume_items
                .get(idx)
                .cloned()
                .map(ResolvedExec::LaunchResume),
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
    CopyCurrency(String),
    CopySnippet { title: String, content: String },
    RunTerminalCommand(String),
    LaunchResume(ResumeItem),
    QuickAction(QuickActionId),
    OpenWindowsStart,
}

fn clamp_rect_origin_to_monitor(
    raw_x: i32,
    raw_y: i32,
    win_w: u32,
    win_h: u32,
    mon: &MonitorRect,
) -> (i32, i32) {
    let margin = 10;
    let min_x = mon.work_left + margin;
    let max_x = (mon.work_right - win_w as i32 - margin).max(min_x);
    let min_y = mon.work_top + margin;
    let max_y = (mon.work_bottom - win_h as i32 - margin).max(min_y);
    (raw_x.clamp(min_x, max_x), raw_y.clamp(min_y, max_y))
}

fn launch_terminal_command(cmd: String) {
    let trimmed = cmd.trim().to_string();
    if trimmed.is_empty() {
        return;
    }
    let _ = thread::Builder::new()
        .name("start-terminal-cmd".to_string())
        .spawn(move || {
            let user_profile = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
            // Escape `;` for Windows Terminal's own command-line splitter so PowerShell receives it intact.
            let wt_cmd = trimmed.replace(';', r"\;");
            let wt_ok = Command::new("wt.exe")
                .args([
                    "-d",
                    &user_profile,
                    "powershell",
                    "-NoExit",
                    "-Command",
                    &wt_cmd,
                ])
                .spawn()
                .is_ok();
            if !wt_ok {
                let _ = Command::new("powershell.exe")
                    .current_dir(&user_profile)
                    .args(["-NoExit", "-Command", &trimmed])
                    .spawn();
            }
        });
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
        inner.hwheel_accum = 0;
        inner.home_focus = HomeFocus::Search;
        inner.home_idx = 0;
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
        ResolvedExec::CopyCurrency(text) => {
            if crate::services::clipboard::set_clipboard_text(&text).is_ok() {
                notifications::push_toast(
                    &state,
                    "Currency copied",
                    text,
                    None,
                    NoticeKind::Clipboard,
                );
            }
        }
        ResolvedExec::CopySnippet { title, content } => {
            if crate::services::clipboard::set_clipboard_text(&content).is_ok() {
                notifications::push_toast(
                    &state,
                    "Snippet copied",
                    title,
                    None,
                    NoticeKind::Clipboard,
                );
            }
        }
        ResolvedExec::RunTerminalCommand(cmd) => {
            launch_terminal_command(cmd);
        }
        ResolvedExec::LaunchResume(item) => {
            item.launch();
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
                    if enabled {
                        "Island enabled"
                    } else {
                        "Island hidden"
                    },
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
        WM_MOUSEHWHEEL => {
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_mouse_hwheel(wparam_wheel_delta(wparam));
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            let suggested = if lparam.0 != 0 {
                Some(*(lparam.0 as *const RECT))
            } else {
                None
            };
            if let Ok(mut inner) = cell.try_borrow_mut() {
                inner.handle_dpi_changed(new_dpi, suggested);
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

#[cfg(test)]
mod nav_tests {
    use super::*;

    #[test]
    fn tab_cycles_all_home_sections_forward_and_backward() {
        let counts = HomeSectionCounts {
            pinned: 6,
            recent: 3,
            resume: 4,
            footer: FOOTER_BUTTON_COUNT,
        };
        let mut focus = HomeFocus::Search;
        for expected in [
            HomeFocus::Pinned,
            HomeFocus::Recent,
            HomeFocus::Resume,
            HomeFocus::Footer,
            HomeFocus::Search,
        ] {
            let (f, idx) = step_home_selection(focus, 2, HomeNavKey::Tab, counts, PINNED_COLS);
            assert_eq!(f, expected);
            assert_eq!(idx, 0);
            focus = f;
        }

        for expected in [
            HomeFocus::Footer,
            HomeFocus::Resume,
            HomeFocus::Recent,
            HomeFocus::Pinned,
            HomeFocus::Search,
        ] {
            let (f, idx) = step_home_selection(focus, 1, HomeNavKey::BackTab, counts, PINNED_COLS);
            assert_eq!(f, expected);
            assert_eq!(idx, 0);
            focus = f;
        }
    }

    #[test]
    fn tab_skips_empty_sections_cleanly() {
        let counts = HomeSectionCounts {
            pinned: 4,
            recent: 0,
            resume: 0,
            footer: FOOTER_BUTTON_COUNT,
        };
        assert_eq!(
            next_focus_section(HomeFocus::Pinned, false, counts),
            HomeFocus::Footer
        );
        assert_eq!(
            next_focus_section(HomeFocus::Footer, true, counts),
            HomeFocus::Pinned
        );
    }

    #[test]
    fn pinned_grid_arrows_respect_columns_and_partial_rows() {
        let counts = HomeSectionCounts {
            pinned: 6,
            recent: 2,
            resume: 2,
            footer: FOOTER_BUTTON_COUNT,
        };
        // Row 0: 0, 1, 2, 3 | Row 1: 4, 5
        assert_eq!(
            step_home_selection(HomeFocus::Pinned, 0, HomeNavKey::Down, counts, PINNED_COLS),
            (HomeFocus::Pinned, 4)
        );
        assert_eq!(
            step_home_selection(HomeFocus::Pinned, 4, HomeNavKey::Down, counts, PINNED_COLS),
            (HomeFocus::Pinned, 0)
        );
        // Col 2 in row 0 moves to last available tile (5) in partial row 1
        assert_eq!(
            step_home_selection(HomeFocus::Pinned, 2, HomeNavKey::Down, counts, PINNED_COLS),
            (HomeFocus::Pinned, 5)
        );
        // Left wraps from 0 to 5; Right wraps from 5 to 0
        assert_eq!(
            step_home_selection(HomeFocus::Pinned, 0, HomeNavKey::Left, counts, PINNED_COLS),
            (HomeFocus::Pinned, 5)
        );
        assert_eq!(
            step_home_selection(HomeFocus::Pinned, 5, HomeNavKey::Right, counts, PINNED_COLS),
            (HomeFocus::Pinned, 0)
        );
        // Up from row 0 col 1 wraps to row 1 col 1 (index 5)
        assert_eq!(
            step_home_selection(HomeFocus::Pinned, 1, HomeNavKey::Up, counts, PINNED_COLS),
            (HomeFocus::Pinned, 5)
        );
    }

    #[test]
    fn hwheel_accumulator_handles_precision_touchpad_micro_deltas() {
        let mut accum = 0i32;
        assert_eq!(accumulate_hwheel_steps(&mut accum, 40), 0);
        assert_eq!(accumulate_hwheel_steps(&mut accum, 40), 0);
        assert_eq!(accumulate_hwheel_steps(&mut accum, 40), 1);
        assert_eq!(accum, 0);
        // Direction reversal clears stale remainder cleanly
        assert_eq!(accumulate_hwheel_steps(&mut accum, 50), 0);
        assert_eq!(accumulate_hwheel_steps(&mut accum, -120), -1);
    }
}
