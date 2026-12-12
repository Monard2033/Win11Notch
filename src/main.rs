#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[allow(dead_code)]
mod config;
#[allow(dead_code)]
mod services;
#[allow(dead_code)]
mod state;
#[allow(dead_code)]
mod theme;
#[allow(dead_code)]
mod ui;
#[allow(dead_code)]
mod win32;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::mem::size_of;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Once;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{
    BOOL, CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM,
    LRESULT, WPARAM,
};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, CreateWaitableTimerExW, GetCurrentProcess, OpenEventW,
    ProcessPowerThrottling, ResetEvent, SetEvent, SetProcessInformation, SetWaitableTimerEx,
    WaitForSingleObject, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, EVENT_MODIFY_STATE, INFINITE,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
    PROCESS_POWER_THROTTLING_STATE, TIMER_ALL_ACCESS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, KillTimer, MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW,
    PostQuitMessage, RegisterClassExW, SetTimer, SetWindowLongPtrW, TranslateMessage,
    GWLP_USERDATA, HWND_MESSAGE, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_CONTEXTMENU, WM_ENDSESSION, WM_HOTKEY,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_QUERYENDSESSION, WM_QUIT, WM_RBUTTONUP, WM_TIMER,
    WNDCLASSEXW,
};

use crate::config::{AppConfig, MonitorMode, TaskbarPosition};
use crate::state::{AppState, NoticeKind, SharedState};
use crate::ui::color_picker_overlay::ColorPickerOverlay;
use crate::ui::gamer_overlay::GamerOverlayWindow;
use crate::ui::island_window::IslandWindow;
use crate::ui::settings_window::SettingsWindow;
use crate::ui::start_menu_window::StartMenuWindow;
use crate::ui::taskbar_window::TaskbarWindow;
use crate::win32::d2d::D2dEngine;
use crate::win32::hotkeys::{cycle_taskbar_position, HotkeyAction, HotkeyGuard};
use crate::win32::taskbar_ctrl::{force_restore_windows_taskbar, WindowsTaskbarGuard};
use crate::win32::tray::{show_tray_menu, TrayAction, TrayIcon, WM_TRAY_ICON};

const TIMER_TICK_ID: usize = 1;

#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(uPeriod: u32) -> u32;
    fn timeEndPeriod(uPeriod: u32) -> u32;
}

/// RAII guard raising Windows multimedia timer resolution to 1ms so `SetTimer`
/// with 15ms intervals hits 60+ fps instead of rounding up to 31.25ms (~32 fps).
/// The resolution request is only held while the UI is actually animating: an
/// idle/hidden notch must never keep the whole system on a 1ms timer (it adds
/// DPC load and frame-pacing stutter to games).
struct TimerResolutionGuard {
    period_ms: u32,
    active: bool,
}

impl TimerResolutionGuard {
    fn new(period_ms: u32) -> Self {
        Self::enable(period_ms);
        Self {
            period_ms,
            active: true,
        }
    }

    /// Hold (or release) the 1ms system timer resolution depending on animation
    /// activity. Cheap no-op when the state does not change.
    fn set_active(&mut self, active: bool) {
        if active == self.active {
            return;
        }
        if active {
            Self::enable(self.period_ms);
        } else {
            unsafe {
                let _ = timeEndPeriod(self.period_ms);
            }
        }
        self.active = active;
    }

    fn enable(period_ms: u32) {
        unsafe {
            let _ = timeBeginPeriod(period_ms);
            // Opt out of Windows 11 EcoQoS/timer-resolution throttling so 1ms period holds
            // even when the process has no visible foreground focus.
            let throttling = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
                StateMask: 0,
            };
            let _ = SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                (&throttling as *const PROCESS_POWER_THROTTLING_STATE).cast(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            );
        }
    }
}

impl Drop for TimerResolutionGuard {
    fn drop(&mut self) {
        if self.active {
            unsafe {
                let _ = timeEndPeriod(self.period_ms);
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct CliOptions {
    open_settings: bool,
    smoke_test_ms: Option<u64>,
    quit_running: bool,
    restore_taskbar_only: bool,
}

impl CliOptions {
    fn parse() -> Self {
        let mut open_settings = false;
        let mut smoke_test_ms = None;
        let mut quit_running = false;
        let mut restore_taskbar_only = false;
        let mut args = std::env::args().skip(1).peekable();
        while let Some(arg) = args.next() {
            if arg == "--settings" {
                open_settings = true;
            } else if arg == "--quit" {
                quit_running = true;
            } else if arg == "--restore-taskbar" {
                restore_taskbar_only = true;
            } else if arg == "--smoke-test" {
                let ms = args
                    .peek()
                    .and_then(|s| s.parse::<u64>().ok())
                    .map(|v| {
                        let _ = args.next();
                        v
                    })
                    .unwrap_or(2500);
                smoke_test_ms = Some(ms.clamp(250, 60_000));
            } else if let Some(val) = arg.strip_prefix("--smoke-test=") {
                let ms = val.parse::<u64>().unwrap_or(2500);
                smoke_test_ms = Some(ms.clamp(250, 60_000));
            }
        }
        Self {
            open_settings,
            smoke_test_ms,
            quit_running,
            restore_taskbar_only,
        }
    }
}

fn signal_running_instance_to_quit() {
    unsafe {
        if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, w!("Local\\NotchMonardQuitEvent")) {
            let _ = SetEvent(ev);
            let _ = CloseHandle(ev);
        }
    }
    // Wait up to 2.5s for the live instance to restore the native Windows taskbar and release its mutex.
    let deadline = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < deadline {
        if let Some(guard) = SingleInstanceGuard::acquire(false) {
            drop(guard);
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    // Ensure native Windows taskbar is never left hidden even if the process was already gone.
    force_restore_windows_taskbar();
}

unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> BOOL {
    // 0 = CTRL_C, 1 = CTRL_BREAK, 2 = CTRL_CLOSE, 5 = CTRL_LOGOFF, 6 = CTRL_SHUTDOWN
    if matches!(ctrl_type, 0 | 1 | 2 | 5 | 6) {
        if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, w!("Local\\NotchMonardQuitEvent")) {
            let _ = SetEvent(ev);
            let _ = CloseHandle(ev);
        }
        force_restore_windows_taskbar();
        return BOOL(1);
    }
    BOOL(0)
}

struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    fn acquire(smoke_test: bool) -> Option<Self> {
        let name = if smoke_test {
            w!("Local\\NotchMonardSmokeTestMutex")
        } else {
            w!("Local\\NotchMonardSingleInstanceMutex")
        };
        unsafe {
            let handle = CreateMutexW(None, false, name).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Self { handle })
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
            self.handle = HANDLE::default();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostEvent {
    Tick,
    TrayOpenSettings,
    TrayContextMenu,
    Hotkey(HotkeyAction),
    Shutdown,
}

struct HostQueue {
    events: VecDeque<HostEvent>,
    tick_pending: bool,
}

impl HostQueue {
    fn new() -> Self {
        Self {
            events: VecDeque::with_capacity(16),
            tick_pending: false,
        }
    }

    fn push(&mut self, ev: HostEvent) {
        if ev == HostEvent::Tick {
            if self.tick_pending {
                return;
            }
            self.tick_pending = true;
        }
        self.events.push_back(ev);
    }

    fn drain_into(&mut self, out: &mut Vec<HostEvent>) {
        out.clear();
        while let Some(ev) = self.events.pop_front() {
            if ev == HostEvent::Tick {
                self.tick_pending = false;
            }
            out.push(ev);
        }
    }
}

static REGISTER_HOST_CLASS: Once = Once::new();

struct HostWindow {
    hwnd: HWND,
    queue: Rc<RefCell<HostQueue>>,
    raw_userdata: *const RefCell<HostQueue>,
}

impl HostWindow {
    fn create() -> windows::core::Result<Self> {
        let hmod = unsafe { GetModuleHandleW(None)? };
        let hinst = HINSTANCE(hmod.0);

        REGISTER_HOST_CLASS.call_once(|| unsafe {
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(host_wnd_proc),
                hInstance: hinst,
                lpszClassName: w!("NotchMonardHostWnd"),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });

        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("NotchMonardHostWnd"),
                w!("NotchMonard Host"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                hinst,
                None,
            )?
        };

        let queue = Rc::new(RefCell::new(HostQueue::new()));
        let raw_userdata = Rc::into_raw(Rc::clone(&queue));
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_userdata as isize);
        }

        Ok(Self {
            hwnd,
            queue,
            raw_userdata,
        })
    }

    fn hwnd(&self) -> HWND {
        self.hwnd
    }

    fn drain_events(&self, out: &mut Vec<HostEvent>) {
        if let Ok(mut q) = self.queue.try_borrow_mut() {
            q.drain_into(out);
        }
    }
}

impl Drop for HostWindow {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_TICK_ID);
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

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<HostQueue>;

    match msg {
        WM_TIMER if wparam.0 == TIMER_TICK_ID => {
            if !ptr.is_null() {
                if let Ok(mut q) = (*ptr).try_borrow_mut() {
                    q.push(HostEvent::Tick);
                }
            }
            return LRESULT(0);
        }
        WM_TRAY_ICON => {
            let mouse_msg = (lparam.0 & 0xFFFF) as u32;
            let ev = match mouse_msg {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => Some(HostEvent::TrayOpenSettings),
                WM_RBUTTONUP | WM_CONTEXTMENU => Some(HostEvent::TrayContextMenu),
                _ => None,
            };
            if let (Some(ev), false) = (ev, ptr.is_null()) {
                if let Ok(mut q) = (*ptr).try_borrow_mut() {
                    q.push(ev);
                }
            }
            return LRESULT(0);
        }
        WM_HOTKEY => {
            if let Some(action) = HotkeyAction::from_id(wparam.0 as i32) {
                if !ptr.is_null() {
                    if let Ok(mut q) = (*ptr).try_borrow_mut() {
                        q.push(HostEvent::Hotkey(action));
                    }
                }
            }
            return LRESULT(0);
        }
        WM_QUERYENDSESSION => {
            force_restore_windows_taskbar();
            return LRESULT(1);
        }
        WM_ENDSESSION | WM_CLOSE => {
            force_restore_windows_taskbar();
            if !ptr.is_null() {
                if let Ok(mut q) = (*ptr).try_borrow_mut() {
                    q.push(HostEvent::Shutdown);
                }
            }
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Unconditionally restore Windows Shell_TrayWnd / Shell_SecondaryTrayWnd on any panic.
        force_restore_windows_taskbar();
        prev(info);
    }));
}

fn handle_tray_action(
    action: TrayAction,
    state: &AppState,
    settings: &mut SettingsWindow,
    win_taskbar_guard: &mut WindowsTaskbarGuard,
    smoke_mode: bool,
) {
    match action {
        TrayAction::OpenSettings => {
            settings.show();
        }
        TrayAction::ToggleIsland => {
            let cfg_opt = state.lock().ok().map(|mut s| {
                s.config.island_enabled = !s.config.island_enabled;
                s.dirty_island = true;
                s.dirty_settings = true;
                s.config.clone()
            });
            if let Some(cfg) = cfg_opt {
                if !smoke_mode {
                    let _ = cfg.save();
                }
            }
        }
        TrayAction::ToggleTaskbar => {
            let cfg_opt = state.lock().ok().map(|mut s| {
                s.config.taskbar_enabled = !s.config.taskbar_enabled;
                s.dirty_taskbar = true;
                s.dirty_settings = true;
                s.config.clone()
            });
            if let Some(cfg) = cfg_opt {
                if !smoke_mode {
                    let _ = cfg.save();
                }
            }
        }
        TrayAction::SetTaskbarPosition(pos) => {
            set_taskbar_position(state, pos, smoke_mode);
        }
        TrayAction::ToggleReplaceWinTaskbar => {
            let cfg_opt = state.lock().ok().map(|mut s| {
                s.config.taskbar_replace_windows = !s.config.taskbar_replace_windows;
                s.dirty_taskbar = true;
                s.dirty_settings = true;
                s.config.clone()
            });
            if let Some(cfg) = cfg_opt {
                if !smoke_mode {
                    win_taskbar_guard.set_hidden(cfg.taskbar_replace_windows);
                    let _ = cfg.save();
                }
            }
        }
        TrayAction::ToggleKeepAwake => {
            let result = state.lock().ok().map(|mut s| {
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
                (enabled, s.config.clone())
            });
            if let Some((enabled, cfg)) = result {
                services::quick_tools::apply_keep_awake(enabled);
                if !smoke_mode {
                    let _ = cfg.save();
                }
            }
        }
        TrayAction::Quit => {
            if let Ok(mut s) = state.lock() {
                s.request_quit = true;
            }
            unsafe {
                PostQuitMessage(0);
            }
        }
    }
}

fn set_taskbar_position(state: &AppState, pos: TaskbarPosition, smoke_mode: bool) {
    let cfg_opt = state.lock().ok().map(|mut s| {
        s.config.taskbar_position = pos;
        s.dirty_taskbar = true;
        s.dirty_settings = true;
        s.dirty_overlay = true;
        s.push_notice(
            "Taskbar Position",
            format!("Docked: {}", pos.label()),
            None,
            NoticeKind::Info,
        );
        s.config.clone()
    });
    if let Some(cfg) = cfg_opt {
        if !smoke_mode {
            let _ = cfg.save();
        }
    }
}

fn handle_hotkey_action(
    action: HotkeyAction,
    state: &AppState,
    islands: &mut [IslandWindow],
    settings: &mut SettingsWindow,
    smoke_mode: bool,
) {
    match action {
        HotkeyAction::ToggleIsland => {
            // Toggle only the notch on the display under the cursor so two monitors
            // never open/close together unless the user explicitly hovers both.
            let (cx, cy) = win32::dpi::cursor_pos();
            let key = win32::dpi::monitor_key(&win32::dpi::monitor_from_point(cx, cy));
            let mut toggled = false;
            for island in islands.iter_mut() {
                if island.monitor_key() == key {
                    island.toggle_expanded();
                    toggled = true;
                }
            }
            if !toggled {
                if let Some(first) = islands.first_mut() {
                    first.toggle_expanded();
                }
            }
        }
        HotkeyAction::CycleTaskbar => {
            let next_pos = state
                .lock()
                .ok()
                .map(|s| cycle_taskbar_position(s.config.taskbar_position));
            if let Some(pos) = next_pos {
                set_taskbar_position(state, pos, smoke_mode);
            }
        }
        HotkeyAction::OpenSettings => {
            settings.show();
        }
        HotkeyAction::ColorPicker => {
            if let Ok(mut s) = state.lock() {
                s.request_color_picker = true;
            }
        }
        HotkeyAction::Snip => {
            services::quick_tools::trigger_screenshot_snip();
        }
    }
}

fn write_smoke_telemetry(elapsed_ms: u128, ticks: u64) {
    let mut pmc = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX) as *mut _,
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
        .is_ok()
    };

    let (ws_mb, peak_ws_mb, private_mb) = if ok {
        (
            pmc.WorkingSetSize as f64 / (1024.0 * 1024.0),
            pmc.PeakWorkingSetSize as f64 / (1024.0 * 1024.0),
            pmc.PrivateUsage as f64 / (1024.0 * 1024.0),
        )
    } else {
        (0.0, 0.0, 0.0)
    };

    let report = format!(
        "STATUS=OK\nELAPSED_MS={elapsed_ms}\nTICKS={ticks}\nWORKING_SET_MB={ws_mb:.2}\nPEAK_WORKING_SET_MB={peak_ws_mb:.2}\nPRIVATE_BYTES_MB={private_mb:.2}\n"
    );

    let out_path = std::env::var_os("TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("notchmonard_smoke.txt");
    let _ = std::fs::write(out_path, report);
}

fn spawn_foreground_monitor(state: AppState) {
    let _ = std::thread::Builder::new()
        .name("fg_monitor".to_string())
        .spawn(move || {
            let mut last_sig: Option<(isize, i32, i32, i32, i32)> = None;
            let mut any_fs = false;
            let mut idle_ticks: u32 = 0;
            loop {
                let quit = state.lock().map(|s| s.request_quit).unwrap_or(true);
                if quit {
                    break;
                }
                // Expensive fullscreen analysis only when the focused window or
                // its rect actually changed, plus a lightweight periodic refresh (~600ms)
                // so a non-focused monitor exiting fullscreen restores its bar promptly.
                let sig = win32::dpi::foreground_signature();
                if last_sig == Some(sig) {
                    idle_ticks = idle_ticks.wrapping_add(1);
                    if idle_ticks % 3 == 0 {
                        let states = win32::dpi::detect_all_monitor_states();
                        any_fs = states.iter().any(|m| m.fullscreen);
                        if let Ok(mut s) = state.lock() {
                            s.update_monitor_states(states);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(if any_fs { 500 } else { 200 }));
                    continue;
                }
                last_sig = Some(sig);
                idle_ticks = 0;
                let states = win32::dpi::detect_all_monitor_states();
                any_fs = states.iter().any(|m| m.fullscreen);
                if let Ok(mut s) = state.lock() {
                    if s.request_quit {
                        break;
                    }
                    s.update_monitor_states(states);
                }
                std::thread::sleep(Duration::from_millis(if any_fs { 500 } else { 200 }));
            }
        });
}

/// Build one Island + Taskbar instance per display required by `mode`.
/// The first instance owns the native-taskbar / work-area duties.
fn create_display_windows(
    state: &AppState,
    engine: &Rc<D2dEngine>,
    mode: MonitorMode,
) -> windows::core::Result<(Vec<IslandWindow>, Vec<TaskbarWindow>)> {
    let targets = mode.targets();
    let mut islands: Vec<IslandWindow> = Vec::with_capacity(targets.len());
    let mut taskbars: Vec<TaskbarWindow> = Vec::with_capacity(targets.len());
    let mut used_monitors: Vec<i64> = Vec::with_capacity(targets.len());
    for (target, is_primary) in targets.into_iter() {
        // Never create two instances for the same physical display: stale
        // index targets after a display reconnect would otherwise stack two
        // Islands (each with its own tab) on top of each other.
        let mon_key = win32::dpi::monitor_key(&target.resolve());
        if used_monitors.contains(&mon_key) {
            continue;
        }
        used_monitors.push(mon_key);
        let primary = is_primary;
        let island = match IslandWindow::create_on(state.clone(), Rc::clone(engine), target) {
            Ok(win) => win,
            Err(err) => {
                if primary {
                    return Err(err);
                }
                continue;
            }
        };
        islands.push(island);
        match TaskbarWindow::create_on(state.clone(), Rc::clone(engine), target, primary) {
            Ok(win) => taskbars.push(win),
            Err(err) => {
                if primary {
                    return Err(err);
                }
            }
        }
    }
    Ok((islands, taskbars))
}

fn run_app() -> windows::core::Result<()> {
    install_panic_hook();

    let cli = CliOptions::parse();
    if cli.restore_taskbar_only {
        win32::dpi::init_dpi_awareness();
        force_restore_windows_taskbar();
        return Ok(());
    }
    if cli.quit_running {
        win32::dpi::init_dpi_awareness();
        signal_running_instance_to_quit();
        return Ok(());
    }
    let smoke_mode = cli.smoke_test_ms.is_some();

    let _single_instance = match SingleInstanceGuard::acquire(smoke_mode) {
        Some(guard) => guard,
        None => return Ok(()),
    };

    unsafe {
        let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), true);
    }

    let mut timer_res_guard = TimerResolutionGuard::new(1);

    win32::dpi::init_dpi_awareness();

    let mut config = AppConfig::load();
    if smoke_mode {
        // Never touch the user's real Windows taskbar during automated smoke verification.
        config.taskbar_replace_windows = false;
    } else if config.run_at_startup {
        std::thread::spawn(|| {
            let _ = services::quick_tools::set_run_at_startup(true);
        });
    }

    let initial_timer_ms = config.motion_mode.frame_interval_ms();
    let initial_hide_from_capture = config.hide_from_capture;
    let initial_replace_win_taskbar = config.taskbar_replace_windows;
    let mut applied_monitor_mode = config.monitor_mode;

    let state = SharedState::new_shared(config);
    let engine = Rc::new(D2dEngine::new()?);

    // Spawn all background worker threads (Media, Audio, System Monitor, Clipboard,
    // Send-to-Phone, Timer, Downloads, AI Agents).
    services::spawn_all(state.clone());

    // Poll foreground fullscreen/maximized state off the UI thread so DWM/Win32 queries
    // never stall the main message loop.
    spawn_foreground_monitor(state.clone());

    // Create hidden host message window owning TrayIcon, HotkeyGuard, and WindowsTaskbarGuard.
    let host = HostWindow::create()?;
    let host_hwnd = host.hwnd();

    // Named quit event allows installers, build scripts, or `--quit` across desktops in this
    // user session to trigger graceful WM_CLOSE so Windows taskbar/work area are always restored.
    let quit_event = if !smoke_mode {
        unsafe {
            CreateEventW(None, true, false, w!("Local\\NotchMonardQuitEvent"))
                .ok()
                .map(|ev| {
                    let _ = ResetEvent(ev);
                    let raw_hwnd = host_hwnd.0 as usize;
                    let raw_ev = ev.0 as usize;
                    let _ = std::thread::Builder::new()
                        .name("quit_waiter".to_string())
                        .spawn(move || {
                            let h_ev = HANDLE(raw_ev as *mut std::ffi::c_void);
                            let _ = WaitForSingleObject(h_ev, INFINITE);
                            let _ = PostMessageW(
                                HWND(raw_hwnd as *mut std::ffi::c_void),
                                WM_CLOSE,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        });
                    ev
                })
        }
    } else {
        None
    };

    let _tray_icon = TrayIcon::new(host_hwnd, WM_TRAY_ICON).ok();
    let _hotkey_guard = HotkeyGuard::register(host_hwnd);
    let mut win_taskbar_guard = WindowsTaskbarGuard::new();
    if !smoke_mode && initial_replace_win_taskbar {
        win_taskbar_guard.set_hidden(true);
    }

    // Create all native Direct2D UI windows.
    let (mut islands, mut taskbars) =
        create_display_windows(&state, &engine, applied_monitor_mode)?;
    let mut overlay = GamerOverlayWindow::create(state.clone(), engine.clone())?;
    let mut settings = SettingsWindow::create(state.clone(), engine.clone())?;
    let mut start_menu = StartMenuWindow::create(state.clone(), engine.clone())?;
    let mut color_picker = ColorPickerOverlay::create(state.clone(), engine.clone())?;

    if cli.open_settings {
        settings.show();
    }

    if let Ok(mut s) = state.lock() {
        s.push_notice(
            "NotchMonard",
            "Top Bar Taskbar & Island ready · Alt+Space",
            None,
            NoticeKind::Info,
        );
    }

    // Drive smooth UI updates via a high-resolution waitable timer (true 30/60/120/240Hz cadence)
    // with automatic fallback to Win32 SetTimer if unavailable.
    let hi_timer: Option<HANDLE> = unsafe {
        CreateWaitableTimerExW(
            None,
            None,
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS.0,
        )
        .ok()
    };
    let mut current_timer_ms = initial_timer_ms;
    if hi_timer.is_none() {
        unsafe {
            let _ = SetTimer(host_hwnd, TIMER_TICK_ID, current_timer_ms, None);
        }
    }

    let app_start = Instant::now();
    let mut last_tick = Instant::now();
    let mut next_tick_at = Instant::now();
    let mut monitor_hz = win32::dpi::monitor_refresh_hz_at(0, 0);
    let mut last_hz_check = Instant::now();
    let mut last_hide_from_capture = initial_hide_from_capture;
    let mut last_native_taskbar_repair = Instant::now() - Duration::from_secs(5);
    let mut applied_display_keys: Vec<i64> = win32::dpi::all_monitors()
        .iter()
        .map(win32::dpi::monitor_key)
        .collect();
    let mut last_layout_check = Instant::now();
    let mut tick_count: u64 = 0;
    let mut pending_events: Vec<HostEvent> = Vec::with_capacity(8);

    let mut msg = MSG::default();
    let mut should_break = false;
    loop {
        if hi_timer.is_some() {
            unsafe {
                while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        should_break = true;
                        break;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if should_break {
                break;
            }
            if Instant::now() >= next_tick_at {
                host.queue.borrow_mut().push(HostEvent::Tick);
            }
        } else {
            let gm = unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0).0 };
            if gm <= 0 {
                break;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        host.drain_events(&mut pending_events);
        for ev in pending_events.drain(..) {
            match ev {
                HostEvent::TrayOpenSettings => {
                    settings.show();
                }
                HostEvent::TrayContextMenu => {
                    let cfg_snapshot = state
                        .lock()
                        .map(|s| s.config.clone())
                        .unwrap_or_default();
                    if let Some(action) = show_tray_menu(host_hwnd, &cfg_snapshot) {
                        handle_tray_action(
                            action,
                            &state,
                            &mut settings,
                            &mut win_taskbar_guard,
                            smoke_mode,
                        );
                    }
                }
                HostEvent::Hotkey(action) => {
                    handle_hotkey_action(
                        action,
                        &state,
                        &mut islands,
                        &mut settings,
                        smoke_mode,
                    );
                }
                HostEvent::Shutdown => {
                    if let Ok(mut s) = state.lock() {
                        s.request_quit = true;
                    }
                    unsafe {
                        PostQuitMessage(0);
                    }
                }
                HostEvent::Tick => {
                    let now = Instant::now();
                    let dt = now
                        .duration_since(last_tick)
                        .as_secs_f32()
                        .clamp(0.001, 0.1);
                    last_tick = now;
                    tick_count = tick_count.saturating_add(1);

                    if last_hz_check.elapsed() >= Duration::from_secs(2) {
                        let (cx, cy) = win32::dpi::cursor_pos();
                        monitor_hz = win32::dpi::monitor_refresh_hz_at(cx, cy);
                        last_hz_check = now;
                    }

                    // 1. Read lifecycle & dynamic config flags once per tick
                    let (
                        motion_mode,
                        replace_win_taskbar,
                        hide_from_capture,
                        open_settings_req,
                        color_picker_req,
                        quit_req,
                        monitor_mode,
                        any_gaming_fullscreen,
                    ) = match state.lock() {
                        Ok(mut s) => {
                            let open = s.request_open_settings;
                            if open {
                                s.request_open_settings = false;
                            }
                            let cp = s.request_color_picker;
                            if cp {
                                s.request_color_picker = false;
                            }
                            (
                                s.config.motion_mode,
                                s.config.taskbar_replace_windows,
                                s.config.hide_from_capture,
                                open,
                                cp,
                                s.request_quit,
                                s.config.monitor_mode,
                                s.any_gaming_fullscreen(),
                            )
                        }
                        Err(_) => (
                            crate::config::MotionMode::Fluid,
                            false,
                            last_hide_from_capture,
                            false,
                            false,
                            true,
                            applied_monitor_mode,
                            false,
                        ),
                    };

                    // Rebuild the Island/Taskbar instances when the user changes
                    // which display(s) they should live on.
                    if monitor_mode != applied_monitor_mode {
                        applied_monitor_mode = monitor_mode;
                        for window in taskbars.drain(..) {
                            drop(window);
                        }
                        for window in islands.drain(..) {
                            drop(window);
                        }
                        if let Ok(mut s) = state.lock() {
                            // Drop any stale per-display commands from the old layout.
                            s.island_expand_requests.clear();
                        }
                        let (new_islands, new_taskbars) =
                            create_display_windows(&state, &engine, monitor_mode)?;
                        islands = new_islands;
                        taskbars = new_taskbars;
                    }

                    if color_picker_req {
                        color_picker.start();
                    }

                    // Rebuild the per-display instances if the physical monitor set
                    // changed (driver reset, display reconnect/rearrange). Without
                    // this, stale index-based targets can put two Islands or two
                    // Taskbars on the same display, where they overlap visually.
                    if !smoke_mode && last_layout_check.elapsed() >= Duration::from_secs(2) {
                        last_layout_check = Instant::now();
                        let keys: Vec<i64> = win32::dpi::all_monitors()
                            .iter()
                            .map(win32::dpi::monitor_key)
                            .collect();
                        if keys != applied_display_keys && !keys.is_empty() {
                            applied_display_keys = keys;
                            for window in taskbars.drain(..) {
                                drop(window);
                            }
                            for window in islands.drain(..) {
                                drop(window);
                            }
                            if let Ok(mut s) = state.lock() {
                                s.island_expand_requests.clear();
                            }
                            let (new_islands, new_taskbars) =
                                create_display_windows(&state, &engine, monitor_mode)?;
                            islands = new_islands;
                            taskbars = new_taskbars;
                        }
                    }

                    // 4. Sync native Windows taskbar visibility guard (never hide in smoke mode)
                    if !smoke_mode {
                        win_taskbar_guard.set_hidden(replace_win_taskbar);
                    }

                    // 4b. Heal native secondary taskbars when Windows manages them again:
                    // switching from "Custom Only" to "Windows Only" can leave a shrunk
                    // secondary bar (thin black line) where our AppBar used to be.
                    if !smoke_mode
                        && !replace_win_taskbar
                        && last_native_taskbar_repair.elapsed() >= Duration::from_millis(500)
                    {
                        last_native_taskbar_repair = Instant::now();
                        win32::taskbar_ctrl::repair_native_taskbar_layout();
                    }

                    // 5. Sync screen-capture exclusion across all UI windows when toggled
                    if hide_from_capture != last_hide_from_capture {
                        last_hide_from_capture = hide_from_capture;
                        for window in islands.iter() {
                            window.apply_capture_exclusion(hide_from_capture);
                        }
                        for window in taskbars.iter() {
                            window.apply_capture_exclusion(hide_from_capture);
                        }
                        overlay.apply_capture_exclusion(hide_from_capture);
                        settings.apply_capture_exclusion(hide_from_capture);
                        start_menu.apply_capture_exclusion(hide_from_capture);
                    }

                    // 6. Handle queued open-settings or quit signals
                    if open_settings_req {
                        settings.show();
                    }

                    if quit_req {
                        unsafe {
                            PostQuitMessage(0);
                        }
                        continue;
                    }

                    // 7. Tick all UI windows
                    color_picker.tick();
                    for window in islands.iter_mut() {
                        window.tick(dt);
                    }
                    // Shared dirty flag is consumed by every Island instance above,
                    // then cleared once here so every monitor processes the same update.
                    // Background pollers suspend only when EVERY Island display is hidden by
                    // a fullscreen game (so dual-monitor users keep their 2nd monitor Notch live).
                    let all_islands_hidden_by_gaming = any_gaming_fullscreen
                        && !islands.is_empty()
                        && islands.iter().all(|w| !w.is_visible());
                    if let Ok(mut s) = state.lock() {
                        s.dirty_island = false;
                        s.all_islands_hidden_by_gaming = all_islands_hidden_by_gaming;
                    }
                    for window in taskbars.iter_mut() {
                        window.tick();
                    }
                    if let Ok(mut s) = state.lock() {
                        s.dirty_taskbar = false;
                    }
                    for window in taskbars.iter_mut() {
                        if let Some((ax, ay)) = window.take_start_menu_request() {
                            start_menu.toggle_at(ax, ay);
                        }
                    }
                    start_menu.tick();
                    overlay.tick();
                    settings.tick();

                    // 3. Adapt frame cadence: full 30/60/120/240fps while animating, low-overhead polling at idle
                    let is_animating = islands.iter().any(|w| w.is_animating())
                        || taskbars.iter().any(|w| w.is_animating())
                        || color_picker.is_active()
                        || settings.is_animating();
                    // While EVERY Island is hidden by a fullscreen game, stay at a light
                    // 30Hz poll and release the global 1ms timer. When a second monitor's
                    // Island is visible, idle state still releases the 1ms timer automatically
                    // while allowing smooth animation if the user interacts on the 2nd screen.
                    let gaming_mode = all_islands_hidden_by_gaming;
                    let interval_us = if is_animating && !gaming_mode {
                        let base = motion_mode.active_interval_us(monitor_hz);
                        if color_picker.is_active() {
                            base.min(8_333)
                        } else {
                            base
                        }
                    } else if gaming_mode {
                        33_333
                    } else {
                        motion_mode.idle_interval_us()
                    };
                    timer_res_guard.set_active(is_animating && !gaming_mode);
                    let step = Duration::from_micros(interval_us as u64);
                    let after_tick = Instant::now();
                    next_tick_at = if after_tick.saturating_duration_since(next_tick_at) > step {
                        after_tick + step
                    } else {
                        next_tick_at + step
                    };

                    if hi_timer.is_none() {
                        let desired_timer_ms = (interval_us / 1000).max(10);
                        if desired_timer_ms != current_timer_ms {
                            current_timer_ms = desired_timer_ms;
                            unsafe {
                                let _ = SetTimer(host_hwnd, TIMER_TICK_ID, current_timer_ms, None);
                            }
                        }
                    }

                    // 8. Automated live smoke-test completion & RAM telemetry capture
                    if let Some(target_ms) = cli.smoke_test_ms {
                        let elapsed_ms = app_start.elapsed().as_millis();
                        if elapsed_ms >= target_ms as u128 {
                            write_smoke_telemetry(elapsed_ms, tick_count);
                            if let Ok(mut s) = state.lock() {
                                s.request_quit = true;
                            }
                            unsafe {
                                PostQuitMessage(0);
                            }
                        }
                    }
                }
            }
        }

        if let Some(timer_h) = hi_timer {
            let now = Instant::now();
            let rem_us = next_tick_at
                .saturating_duration_since(now)
                .as_micros()
                .max(200) as i64;
            let due_100ns = -(rem_us * 10);
            unsafe {
                let _ = SetWaitableTimerEx(timer_h, &due_100ns, 0, None, None, None, 0);
                let handles = [timer_h];
                let _ = MsgWaitForMultipleObjectsEx(
                    Some(&handles),
                    INFINITE,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
            }
        }
    }

    if let Some(timer_h) = hi_timer {
        unsafe {
            let _ = CloseHandle(timer_h);
        }
    }

    // Signal background threads to terminate cleanly and restore all system resources.
    if let Ok(mut s) = state.lock() {
        s.request_quit = true;
    }
    services::quick_tools::apply_keep_awake(false);

    // Explicit deterministic drop order: UI windows (including AppBar space release),
    // then WindowsTaskbarGuard (restores Shell_TrayWnd), then hotkeys, tray icon, and host.
    drop(color_picker);
    drop(start_menu);
    drop(settings);
    drop(overlay);
    for window in taskbars.drain(..) {
        drop(window);
    }
    for window in islands.drain(..) {
        drop(window);
    }
    win_taskbar_guard.restore();
    drop(win_taskbar_guard);
    drop(_hotkey_guard);
    drop(_tray_icon);
    drop(host);
    if let Some(ev) = quit_event {
        unsafe {
            let _ = CloseHandle(ev);
        }
    }

    Ok(())
}

fn main() {
    let _ = run_app();
}

#[cfg(test)]
mod tests {
    use crate::config::{AnimationSpeed, AppConfig, TaskbarPosition};
    use crate::services::files_shelf::qr_matrix_for_url;
    use crate::state::{PomodoroPhase, SharedState, TimerMode, TimerState};
    use crate::theme::SpringVal;
    use crate::win32::hotkeys::cycle_taskbar_position;

    #[test]
    fn config_round_trip_and_clamping() {
        let mut cfg = AppConfig::default();
        cfg.distance_from_top = 999;
        cfg.size_percent = 10;
        cfg.open_size_percent = 500;
        cfg.corner_percent = 250;
        cfg.open_delay_ms = 5000;
        cfg.notification_time_sec = 0;
        cfg.clipboard_max_items = 9999;
        cfg.send_to_phone_port = 0;
        cfg.obs_port = 0;
        cfg.ai_hook_port = 0;

        cfg.clamp();

        assert_eq!(cfg.distance_from_top, 40);
        assert_eq!(cfg.size_percent, 75);
        assert_eq!(cfg.open_size_percent, 200);
        assert_eq!(cfg.corner_percent, 100);
        assert_eq!(cfg.open_delay_ms, 600);
        assert_eq!(cfg.notification_time_sec, 2);
        assert_eq!(cfg.clipboard_max_items, 200);
        assert_eq!(cfg.send_to_phone_port, 47829);
        assert_eq!(cfg.obs_port, 4455);
        assert_eq!(cfg.ai_hook_port, 47824);

        let json = serde_json::to_string_pretty(&cfg).expect("serialize config");
        let mut parsed: AppConfig = serde_json::from_str(&json).expect("deserialize config");
        parsed.clamp();
        assert_eq!(parsed.taskbar_position, cfg.taskbar_position);
        assert_eq!(parsed.distance_from_top, 40);
        assert_eq!(parsed.ai_hook_port, 47824);
    }

    #[test]
    fn spring_val_settles_and_respects_reduce_motion() {
        let mut spring = SpringVal::new(0.0);
        spring.set_target(1.0);
        assert!(!spring.is_settled());

        let mut steps = 0;
        while !spring.is_settled() && steps < 400 {
            spring.step(0.016, AnimationSpeed::Quick, false);
            steps += 1;
        }
        assert!(spring.is_settled(), "spring did not settle in {steps} steps");
        assert!((spring.value - 1.0).abs() < 0.005);

        // Reduce motion should snap immediately in one step
        let mut reduced = SpringVal::new(0.0);
        reduced.set_target(1.0);
        reduced.step(0.016, AnimationSpeed::Relaxed, true);
        assert!(reduced.is_settled());
        assert_eq!(reduced.value, 1.0);
    }

    #[test]
    fn taskbar_position_cycles_in_canonical_order() {
        let p0 = TaskbarPosition::Top;
        let p1 = cycle_taskbar_position(p0);
        let p2 = cycle_taskbar_position(p1);
        let p3 = cycle_taskbar_position(p2);
        let p4 = cycle_taskbar_position(p3);
        let p5 = cycle_taskbar_position(p4);

        assert_eq!(p1, TaskbarPosition::Detached);
        assert_eq!(p2, TaskbarPosition::Bottom);
        assert_eq!(p3, TaskbarPosition::Left);
        assert_eq!(p4, TaskbarPosition::Right);
        assert_eq!(p5, TaskbarPosition::Top);
    }

    #[test]
    fn timer_state_countdown_and_pomodoro_transitions() {
        // Countdown completion
        let mut timer = TimerState::default();
        timer.set_preset(3);
        assert_eq!(timer.formatted_time(), "00:03");
        timer.toggle_running();
        assert!(timer.tick_one_sec().is_none());
        assert_eq!(timer.remaining_sec, 2);
        assert!(timer.tick_one_sec().is_none());
        assert_eq!(timer.remaining_sec, 1);
        let done_msg = timer.tick_one_sec();
        assert!(done_msg.is_some());
        assert_eq!(timer.remaining_sec, 0);
        assert!(!timer.running);

        // Pomodoro 4-cycle transition -> ShortBreak then LongBreak on 4th focus
        timer.set_mode(TimerMode::Pomodoro);
        assert_eq!(timer.pomodoro_phase, PomodoroPhase::Focus);
        for cycle in 1..=4 {
            timer.remaining_sec = 1;
            timer.running = true;
            let msg = timer.tick_one_sec();
            assert!(msg.is_some());
            assert_eq!(timer.pomodoro_completed, cycle);
            if cycle < 4 {
                assert_eq!(timer.pomodoro_phase, PomodoroPhase::ShortBreak);
                assert_eq!(timer.remaining_sec, 5 * 60);
            } else {
                assert_eq!(timer.pomodoro_phase, PomodoroPhase::LongBreak);
                assert_eq!(timer.remaining_sec, 15 * 60);
            }
            // Complete break -> back to Focus
            timer.remaining_sec = 1;
            timer.running = true;
            let break_msg = timer.tick_one_sec();
            assert!(break_msg.is_some());
            assert_eq!(timer.pomodoro_phase, PomodoroPhase::Focus);
            assert_eq!(timer.remaining_sec, 25 * 60);
        }
    }

    #[test]
    fn shared_state_clipboard_shelf_and_agents_helpers() {
        let mut s = SharedState::new(AppConfig::default());

        // Clipboard deduplication + hex color detection
        s.add_clipboard_item("#60a5fa".to_string(), false);
        s.add_clipboard_item("hello world".to_string(), false);
        assert_eq!(s.clipboard.len(), 2);
        assert_eq!(s.clipboard[0].text, "hello world");
        assert_eq!(s.clipboard[1].color_hex.as_deref(), Some("#60A5FA"));

        // Re-adding existing item promotes it to top without duplicating
        s.add_clipboard_item("#60a5fa".to_string(), false);
        assert_eq!(s.clipboard.len(), 2);
        assert_eq!(s.clipboard[0].text, "#60a5fa");

        // Shelf add / dedup / remove
        s.add_shelf_file(r"C:\Temp\demo.txt");
        s.add_shelf_file(r"c:\temp\demo.txt");
        assert_eq!(s.shelf_files.len(), 1);
        assert_eq!(s.shelf_files[0].name, "demo.txt");
        s.remove_shelf_file(0);
        assert!(s.shelf_files.is_empty());

        // AI Agent upsert + completion notice
        s.upsert_agent_session(
            "Claude Code".to_string(),
            "running".to_string(),
            "Editing main.rs".to_string(),
            "PreToolUse".to_string(),
            false,
        );
        assert_eq!(s.agents.len(), 1);
        assert!(s.active_notice.is_none());

        s.upsert_agent_session(
            "claude code".to_string(),
            "finished".to_string(),
            "All tests green".to_string(),
            "Stop".to_string(),
            true,
        );
        assert_eq!(s.agents.len(), 1);
        assert_eq!(s.agents[0].status, "finished");
        assert!(s.agents[0].needs_attention);
        assert!(s.active_notice.is_some());
    }

    #[test]
    fn qr_matrix_generation_succeeds_for_url() {
        let matrix = qr_matrix_for_url("http://192.168.1.42:47829")
            .expect("QR matrix should be generated");
        assert!(matrix.len() >= 21);
        assert!(matrix.iter().all(|row| row.len() == matrix.len()));
        assert!(matrix.iter().flatten().any(|&dark| dark));
        assert!(matrix.iter().flatten().any(|&dark| !dark));
    }
}
