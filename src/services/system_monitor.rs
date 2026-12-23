use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sysinfo::{
    CpuRefreshKind, Disks, MemoryRefreshKind, Networks, ProcessRefreshKind, ProcessesToUpdate,
    RefreshKind, System,
};
use windows::core::{GUID, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_INSUFFICIENT_BUFFER, HLOCAL, NO_ERROR,
};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::AF_INET;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
};

use crate::services::{quick_tools, sleep_interruptible};
use crate::state::{AppState, PortEntry, ProcessEntry};

const CPU_HISTORY_CAP: usize = 40;
const TOP_PROCESS_CAP: usize = 8;

/// Protected process executable names that `kill_process_by_pid` refuses to terminate.
const PROTECTED_PROCESSES: &[&str] = &[
    "node.exe",
    "system",
    "registry",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "services.exe",
    "lsass.exe",
    "winlogon.exe",
    "svchost.exe",
    "dwm.exe",
];

#[link(name = "powrprof")]
extern "system" {
    fn PowerGetActiveScheme(
        user_root_power_key: *const std::ffi::c_void,
        active_policy_guid: *mut *mut GUID,
    ) -> u32;
    fn PowerSetActiveScheme(
        user_root_power_key: *const std::ffi::c_void,
        scheme_guid: *const GUID,
    ) -> u32;
}

// Lightweight native Windows PDH GPU engine utilization query (no extra Cargo feature needed).
const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
const PDH_MORE_DATA: u32 = 0x8000_07D2;

#[repr(C)]
#[derive(Clone, Copy)]
struct PdhFmtCounterValueDouble {
    c_status: u32,
    double_value: f64,
}

#[repr(C)]
struct PdhFmtCounterValueItemW {
    sz_name: *mut u16,
    fmt_value: PdhFmtCounterValueDouble,
}

#[link(name = "pdh")]
extern "system" {
    fn PdhOpenQueryW(data_source: *const u16, user_data: usize, query: *mut isize) -> u32;
    fn PdhCloseQuery(query: isize) -> u32;
    fn PdhAddEnglishCounterW(
        query: isize,
        full_counter_path: *const u16,
        user_data: usize,
        counter: *mut isize,
    ) -> u32;
    fn PdhCollectQueryData(query: isize) -> u32;
    fn PdhGetFormattedCounterArrayW(
        counter: isize,
        dw_format: u32,
        lpdw_buffer_size: *mut u32,
        lpdw_item_count: *mut u32,
        item_buffer: *mut PdhFmtCounterValueItemW,
    ) -> u32;
}

struct GpuPdhMonitor {
    query: isize,
    counter: isize,
    primed: bool,
    buf: Vec<u8>,
}

impl GpuPdhMonitor {
    fn new() -> Option<Self> {
        unsafe {
            let mut query: isize = 0;
            if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 || query == 0 {
                return None;
            }
            let path: Vec<u16> = "\\GPU Engine(*engtype_3D*)\\Utilization Percentage\0"
                .encode_utf16()
                .collect();
            let mut counter: isize = 0;
            if PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) != 0 || counter == 0 {
                let _ = PdhCloseQuery(query);
                return None;
            }
            let primed = PdhCollectQueryData(query) == 0;
            Some(Self {
                query,
                counter,
                primed,
                buf: Vec::with_capacity(16 * 1024),
            })
        }
    }

    fn sample(&mut self) -> Option<f32> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            if !self.primed {
                self.primed = true;
                return None;
            }
            let mut buf_size: u32 = 0;
            let mut item_count: u32 = 0;
            let rc = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                std::ptr::null_mut(),
            );
            if rc != PDH_MORE_DATA || buf_size == 0 || buf_size > 2 * 1024 * 1024 {
                return Some(0.0);
            }
            if self.buf.len() < buf_size as usize {
                self.buf.resize(buf_size as usize, 0);
            }
            let rc2 = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut buf_size,
                &mut item_count,
                self.buf.as_mut_ptr() as *mut PdhFmtCounterValueItemW,
            );
            if rc2 != 0 {
                return None;
            }
            let items = std::slice::from_raw_parts(
                self.buf.as_ptr() as *const PdhFmtCounterValueItemW,
                item_count as usize,
            );
            let mut total = 0.0_f64;
            for item in items {
                if item.fmt_value.c_status == 0 && item.fmt_value.double_value.is_finite() {
                    total += item.fmt_value.double_value.max(0.0);
                }
            }
            Some((total as f32).clamp(0.0, 100.0))
        }
    }
}

impl Drop for GpuPdhMonitor {
    fn drop(&mut self) {
        if self.query != 0 {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
        }
    }
}

/// Returns `true` for common local developer server ports worth highlighting in the Ports Radar.
pub fn is_dev_server_port(port: u16) -> bool {
    matches!(
        port,
        3000 | 3001
            | 3333
            | 4000
            | 4173
            | 4200
            | 4321
            | 5000
            | 5173
            | 5174
            | 5175
            | 5500
            | 6006
            | 8000
            | 8001
            | 8080
            | 8081
            | 8443
            | 8787
            | 8888
            | 9000
            | 9222
            | 47824
    )
}

/// Open `http://localhost:<port>` in the default browser.
pub fn open_localhost_port(port: u16) {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let url = format!("http://localhost:{port}");
    let url_w: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(url_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

static LAST_LOCAL_PLAN_SET_MS: AtomicU64 = AtomicU64::new(0);
static OEM_SCHEME_CACHE: OnceLock<Mutex<Vec<(String, String)>>> = OnceLock::new();

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn format_guid_lower(g: &GUID) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7],
    )
}

fn parse_guid_str(s: &str) -> Option<GUID> {
    let hex: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 32 {
        return None;
    }
    let d1 = u32::from_str_radix(&hex[0..8], 16).ok()?;
    let d2 = u16::from_str_radix(&hex[8..12], 16).ok()?;
    let d3 = u16::from_str_radix(&hex[12..16], 16).ok()?;
    let mut d4 = [0u8; 8];
    for i in 0..8 {
        d4[i] = u8::from_str_radix(&hex[16 + i * 2..18 + i * 2], 16).ok()?;
    }
    Some(GUID {
        data1: d1,
        data2: d2,
        data3: d3,
        data4: d4,
    })
}

fn classify_power_scheme(guid_lower: &str, name_lower: Option<&str>) -> Option<u8> {
    match guid_lower {
        "a1841308-3541-4fab-bc81-f71556f20b4a" => return Some(0), // Power saver
        "381b4222-f694-41f0-9685-ff5bb260df2e" => return Some(1), // Balanced
        "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c" | "e9a42b02-d5df-448d-aa00-03f14749eb61" => {
            return Some(2)
        } // High / Ultimate Performance
        _ => {}
    }
    let name = name_lower?;
    if name.contains("saver") || name.contains("battery") || name.contains("silent") {
        Some(0)
    } else if name.contains("performance") || name.contains("turbo") {
        Some(2)
    } else if name.contains("balanced") {
        Some(1)
    } else {
        None
    }
}

fn parse_powercfg_list_output(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(g_pos) = lower.find("guid:") {
            let after = lower[g_pos + 5..].trim_start();
            let guid_tok: String = after
                .chars()
                .take_while(|c| c.is_ascii_hexdigit() || *c == '-')
                .collect();
            if guid_tok.len() == 36 {
                let name = if let (Some(l), Some(r)) = (after.find('('), after.rfind(')')) {
                    if r > l + 1 {
                        after[l + 1..r].trim().to_string()
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                };
                if !out.iter().any(|(g, _): &(String, String)| g == &guid_tok) {
                    out.push((guid_tok, name));
                }
            }
        }
    }
    out
}

fn list_power_schemes_cached(force_refresh: bool) -> Vec<(String, String)> {
    let lock = OEM_SCHEME_CACHE.get_or_init(|| Mutex::new(Vec::new()));
    if !force_refresh {
        if let Ok(guard) = lock.lock() {
            if !guard.is_empty() {
                return guard.clone();
            }
        }
    }
    use std::os::windows::process::CommandExt;
    let parsed = std::process::Command::new("powercfg")
        .arg("/list")
        .creation_flags(0x0800_0000)
        .output()
        .ok()
        .map(|o| {
            let txt = String::from_utf8_lossy(&o.stdout);
            parse_powercfg_list_output(&txt)
        })
        .unwrap_or_default();
    if let Ok(mut guard) = lock.lock() {
        if !parsed.is_empty() {
            *guard = parsed.clone();
        }
        return guard.clone();
    }
    parsed
}

/// Read the currently active Windows power plan (`0` = Battery, `1` = Balanced, `2` = Performance).
pub fn active_power_plan() -> Option<u8> {
    let mut ptr: *mut GUID = std::ptr::null_mut();
    let rc = unsafe { PowerGetActiveScheme(std::ptr::null(), &mut ptr) };
    if rc != 0 || ptr.is_null() {
        return None;
    }
    let guid_lower = unsafe {
        let g = *ptr;
        let _ = LocalFree(HLOCAL(ptr as *mut std::ffi::c_void));
        format_guid_lower(&g)
    };
    if let Some(plan) = classify_power_scheme(&guid_lower, None) {
        return Some(plan);
    }
    let schemes = list_power_schemes_cached(false);
    if let Some((_, name)) = schemes.iter().find(|(g, _)| g == &guid_lower) {
        return classify_power_scheme(&guid_lower, Some(name));
    }
    let schemes = list_power_schemes_cached(true);
    schemes
        .iter()
        .find(|(g, _)| g == &guid_lower)
        .and_then(|(_, name)| classify_power_scheme(&guid_lower, Some(name)))
}

fn candidate_guids_for_plan(plan: u8) -> Vec<String> {
    let mut out = Vec::new();
    match plan {
        0 => out.push("a1841308-3541-4fab-bc81-f71556f20b4a".to_string()),
        2 => {
            out.push("8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c".to_string());
            out.push("e9a42b02-d5df-448d-aa00-03f14749eb61".to_string());
        }
        _ => out.push("381b4222-f694-41f0-9685-ff5bb260df2e".to_string()),
    }
    for (guid, name) in list_power_schemes_cached(false) {
        if classify_power_scheme(&guid, Some(&name)) == Some(plan) && !out.contains(&guid) {
            out.push(guid);
        }
    }
    out
}

/// Apply the requested power plan (`0` = Battery, `1` = Balanced, `2` = Performance) asynchronously
/// and resync `SharedState.stats.power_plan` with the active Windows scheme.
pub fn apply_power_plan_async(plan: u8, state: AppState) -> &'static str {
    LAST_LOCAL_PLAN_SET_MS.store(now_epoch_ms(), Ordering::Release);
    let clamped = plan.min(2);
    let label = match clamped {
        0 => "Power Saver",
        2 => "High Performance",
        _ => "Balanced",
    };
    std::thread::spawn(move || {
        let candidates = candidate_guids_for_plan(clamped);
        let mut applied = false;
        for guid_str in &candidates {
            if let Some(guid) = parse_guid_str(guid_str) {
                if unsafe { PowerSetActiveScheme(std::ptr::null(), &guid) } == 0 {
                    applied = true;
                    break;
                }
            }
        }
        if !applied {
            use std::os::windows::process::CommandExt;
            for guid_str in &candidates {
                if std::process::Command::new("powercfg")
                    .args(["/setactive", guid_str])
                    .creation_flags(0x0800_0000)
                    .status()
                    .is_ok_and(|s| s.success())
                {
                    break;
                }
            }
        }
        LAST_LOCAL_PLAN_SET_MS.store(now_epoch_ms(), Ordering::Release);
        if let Some(actual) = active_power_plan() {
            if let Ok(mut s) = state.lock() {
                s.stats.power_plan = Some(actual);
                s.dirty_island = true;
            }
        }
    });
    label
}

/// Spawn the low-overhead system monitor worker (reuses `sysinfo` buffers, polls every ~1.2s).
pub fn spawn(state: AppState) {
    let _ = thread::Builder::new()
        .name("nm-sysmon".into())
        .spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_loop(state);
            }));
        });
}

fn run_loop(state: AppState) {
    let mut sys = System::new_with_specifics(
        RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::everything())
            .with_memory(MemoryRefreshKind::everything())
            .with_processes(ProcessRefreshKind::nothing().with_cpu().with_memory()),
    );
    let mut networks = Networks::new_with_refreshed_list();
    let mut disks = Disks::new_with_refreshed_list();

    let mut last_net_sample = Instant::now();
    let mut tick_count: u64 = 0;
    let mut last_taskbar_metrics: Option<(crate::config::TaskbarPosition, String)> = None;

    // Initial warmup wait so CPU deltas are valid on first sample
    let mut gpu_mon = GpuPdhMonitor::new();
    let mut last_gpu_pct: f32 = 0.0;
    if sleep_interruptible(&state, Duration::from_millis(500)) {
        return;
    }

    loop {
        // While a fullscreen game runs nothing in the UI can see these metrics:
        // skip the (relatively expensive) process-wide refresh so the monitor
        // thread does not steal CPU/DPC time from the game.
        if state
            .lock()
            .map(|s| s.all_islands_hidden_by_gaming)
            .unwrap_or(false)
        {
            if sleep_interruptible(&state, Duration::from_millis(1500)) {
                break;
            }
            continue;
        }

        // 1. Refresh CPU, memory, and process metrics in-place (zero reallocation of structs)
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory(),
        );

        let cpu_percent = sys.global_cpu_usage().clamp(0.0, 100.0);
        let total_mem = sys.total_memory() as f32;
        let used_mem = sys.used_memory() as f32;
        let gb = 1024.0 * 1024.0 * 1024.0;
        let ram_total_gb = total_mem / gb;
        let ram_used_gb = used_mem / gb;
        let ram_percent = if total_mem > 0.0 {
            (used_mem / total_mem * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };

        // 2. Network throughput (KB/s)
        let now = Instant::now();
        let elapsed_sec = now.duration_since(last_net_sample).as_secs_f32().max(0.2);
        last_net_sample = now;
        networks.refresh(true);
        let mut rx_bytes: u64 = 0;
        let mut tx_bytes: u64 = 0;
        for (_name, data) in networks.iter() {
            rx_bytes = rx_bytes.saturating_add(data.received());
            tx_bytes = tx_bytes.saturating_add(data.transmitted());
        }
        let net_down_kbps = (rx_bytes as f32 / 1024.0) / elapsed_sec;
        let net_up_kbps = (tx_bytes as f32 / 1024.0) / elapsed_sec;

        // 3. Primary disk usage %
        if tick_count % 3 == 0 {
            disks.refresh(true);
        }
        let disk_percent = primary_disk_percent(&disks);

        // 4. Top 8 processes by CPU usage (tie-break by memory)
        let num_cpus = sys.cpus().len().max(1) as f32;
        let mut procs: Vec<ProcessEntry> = sys
            .processes()
            .iter()
            .filter_map(|(pid, proc_info)| {
                let raw_pid = pid.as_u32();
                if raw_pid == 0 {
                    return None;
                }
                let cpu_norm = (proc_info.cpu_usage() / num_cpus).clamp(0.0, 100.0);
                let mem_mb = proc_info.memory() as f32 / (1024.0 * 1024.0);
                Some(ProcessEntry {
                    pid: raw_pid,
                    name: proc_info.name().to_string_lossy().into_owned(),
                    cpu_percent: cpu_norm,
                    memory_mb: mem_mb,
                })
            })
            .collect();

        procs.sort_by(|a, b| {
            b.cpu_percent
                .partial_cmp(&a.cpu_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| {
                    b.memory_mb
                        .partial_cmp(&a.memory_mb)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        procs.truncate(TOP_PROCESS_CAP);

        // 5. Battery status via Win32 GetSystemPowerStatus
        let (has_battery, battery_percent, battery_charging) = read_battery_status();

        // 5b. Real GPU 3D engine utilization via Windows PDH (~2.4s cadence)
        if tick_count % 2 == 0 {
            if let Some(ref mut gm) = gpu_mon {
                if let Some(pct) = gm.sample() {
                    last_gpu_pct = pct;
                }
            }
        }

        // 6. Open TCP listening ports every ~5 seconds (every 4th tick)
        let refreshed_ports = if tick_count % 4 == 0 {
            let pid_map: HashMap<u32, String> = sys
                .processes()
                .iter()
                .map(|(pid, p)| (pid.as_u32(), p.name().to_string_lossy().into_owned()))
                .collect();
            Some(enumerate_tcp_listening_ports(&pid_map))
        } else {
            None
        };

        // 7. Lightweight OBS WebSocket port check every ~5 seconds when enabled
        let obs_probe = if tick_count % 4 == 0 {
            let (obs_enabled, obs_port) = state
                .lock()
                .map(|s| (s.config.obs_enabled, s.config.obs_port))
                .unwrap_or((false, 4455));
            if obs_enabled {
                Some(quick_tools::probe_obs_websocket(obs_port))
            } else {
                Some(false)
            }
        } else {
            None
        };

        // 7b. Active Windows power scheme sync every ~2.4s (skipping right after a local click)
        let sampled_power_plan = if tick_count % 2 == 0
            && now_epoch_ms().saturating_sub(LAST_LOCAL_PLAN_SET_MS.load(Ordering::Acquire)) >= 2000
        {
            active_power_plan()
        } else {
            None
        };

        // Commit metrics to SharedState
        if let Ok(mut s) = state.lock() {
            s.stats.cpu_percent = cpu_percent;
            s.stats.ram_used_gb = ram_used_gb;
            s.stats.ram_total_gb = ram_total_gb;
            s.stats.ram_percent = ram_percent;
            s.stats.gpu_percent = last_gpu_pct;
            s.stats.net_down_kbps = net_down_kbps;
            s.stats.net_up_kbps = net_up_kbps;
            s.stats.disk_percent = disk_percent;
            if has_battery && s.stats.has_battery && tick_count > 2 {
                let pct = battery_percent;
                if battery_charging && !s.stats.battery_charging {
                    s.push_notice(
                        "Charging",
                        format!("{pct:.0}% · plugged in"),
                        Some((pct / 100.0).clamp(0.0, 1.0)),
                        crate::state::NoticeKind::Power,
                    );
                } else if !battery_charging && s.stats.battery_charging {
                    s.push_notice(
                        "On battery",
                        format!("{pct:.0}% remaining"),
                        Some((pct / 100.0).clamp(0.0, 1.0)),
                        crate::state::NoticeKind::Power,
                    );
                } else if !battery_charging {
                    let prev = s.stats.battery_percent;
                    for threshold in [20.0_f32, 10.0] {
                        if prev > threshold && pct <= threshold {
                            s.push_notice(
                                "Battery low",
                                format!("{pct:.0}% · plug in soon"),
                                Some((pct / 100.0).clamp(0.0, 1.0)),
                                crate::state::NoticeKind::Warning,
                            );
                        }
                    }
                }
            }
            s.stats.has_battery = has_battery;
            s.stats.battery_percent = battery_percent;
            s.stats.battery_charging = battery_charging;
            if let Some(plan) = sampled_power_plan {
                s.stats.power_plan = Some(plan);
            }

            s.stats.cpu_history.push(cpu_percent);
            if s.stats.cpu_history.len() > CPU_HISTORY_CAP {
                let excess = s.stats.cpu_history.len() - CPU_HISTORY_CAP;
                s.stats.cpu_history.drain(..excess);
            }

            s.stats.top_processes = procs;
            if let Some(ports) = refreshed_ports {
                s.stats.open_ports = ports;
            }
            if let Some(connected) = obs_probe {
                s.obs_connected = connected;
            }

            s.dirty_island = true;
            if s.config.taskbar_enabled && s.config.taskbar_show_metrics {
                let key = (
                    s.config.taskbar_position,
                    format!("{:.0}%|{:.0}%", cpu_percent, ram_percent),
                );
                if last_taskbar_metrics.as_ref() != Some(&key) {
                    s.dirty_taskbar = true;
                    last_taskbar_metrics = Some(key);
                }
            } else {
                last_taskbar_metrics = None;
            }
            if s.config.gamer_overlay_enabled {
                s.dirty_overlay = true;
            }
        }

        tick_count = tick_count.wrapping_add(1);
        if sleep_interruptible(&state, Duration::from_millis(1200)) {
            break;
        }
    }
}

fn primary_disk_percent(disks: &Disks) -> f32 {
    let chosen = disks
        .iter()
        .find(|d| {
            let mp = d.mount_point().to_string_lossy();
            mp.eq_ignore_ascii_case("C:\\") || mp.eq_ignore_ascii_case("C:")
        })
        .or_else(|| disks.iter().next());

    if let Some(disk) = chosen {
        let total = disk.total_space();
        if total > 0 {
            let used = total.saturating_sub(disk.available_space());
            return ((used as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32;
        }
    }
    0.0
}

fn read_battery_status() -> (bool, f32, bool) {
    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) }.is_ok() {
        let no_battery = (status.BatteryFlag & 128) != 0 || status.BatteryLifePercent > 100;
        if no_battery {
            return (false, 0.0, false);
        }
        let pct = status.BatteryLifePercent as f32;
        let charging = status.ACLineStatus == 1 || (status.BatteryFlag & 8) != 0;
        return (true, pct, charging);
    }
    (false, 0.0, false)
}

/// Enumerate IPv4 TCP listening sockets (`TCP_TABLE_OWNER_PID_LISTENER`) mapped to process names.
pub fn enumerate_tcp_listening_ports(pid_map: &HashMap<u32, String>) -> Vec<PortEntry> {
    let mut size: u32 = 0;
    let first = unsafe {
        GetExtendedTcpTable(
            None,
            &mut size,
            true,
            AF_INET.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        )
    };

    if first != ERROR_INSUFFICIENT_BUFFER.0 && first != NO_ERROR.0 {
        return Vec::new();
    }
    if size < std::mem::size_of::<MIB_TCPTABLE_OWNER_PID>() as u32 {
        return Vec::new();
    }

    let mut buffer = vec![0u8; size as usize];
    let second = unsafe {
        GetExtendedTcpTable(
            Some(buffer.as_mut_ptr() as *mut _),
            &mut size,
            true,
            AF_INET.0 as u32,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        )
    };
    if second != NO_ERROR.0 {
        return Vec::new();
    }

    let table_ptr = buffer.as_ptr() as *const MIB_TCPTABLE_OWNER_PID;
    let num_entries = unsafe { (*table_ptr).dwNumEntries } as usize;
    let header_size = std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table);
    let max_rows =
        buffer.len().saturating_sub(header_size) / std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
    let count = num_entries.min(max_rows);

    let rows_ptr = unsafe { (*table_ptr).table.as_ptr() };
    let mut seen = HashSet::with_capacity(count);
    let mut ports = Vec::with_capacity(count);

    for i in 0..count {
        let row = unsafe { &*rows_ptr.add(i) };
        let ip = Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes());
        let port = u16::from_be((row.dwLocalPort & 0xFFFF) as u16);
        let pid = row.dwOwningPid;

        if !seen.insert((ip, port, pid)) {
            continue;
        }

        let process_name = pid_map
            .get(&pid)
            .cloned()
            .or_else(|| resolve_process_exe_name(pid))
            .unwrap_or_else(|| format!("PID {pid}"));

        ports.push(PortEntry {
            protocol: "TCP".to_string(),
            local_addr: ip.to_string(),
            port,
            pid,
            process_name,
            state: "LISTEN".to_string(),
        });
    }

    ports.sort_by_key(|p| (p.port, p.pid));
    ports
}

/// Resolve a process's executable filename (e.g., `chrome.exe`) from its PID.
pub(crate) fn resolve_process_exe_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return Some("System Idle".to_string());
    }
    if pid == 4 {
        return Some("System".to_string());
    }

    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);

        if !ok || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&full)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .or(Some(full))
    }
}

/// Terminate a process by PID with strict safety guards:
/// refuses PID 0, PID 4, NotchMonard's own PID, `node.exe`, and critical Windows system processes.
pub fn kill_process_by_pid(pid: u32) -> Result<(), String> {
    if pid == 0 {
        return Err("Refusing to terminate System Idle Process (PID 0)".to_string());
    }
    if pid == 4 {
        return Err("Refusing to terminate Windows System Process (PID 4)".to_string());
    }
    if pid == std::process::id() {
        return Err("Refusing to terminate NotchMonard itself".to_string());
    }

    if let Some(name) = resolve_process_exe_name(pid) {
        let lower = name.to_ascii_lowercase();
        if PROTECTED_PROCESSES.iter().any(|&p| p == lower) {
            return Err(format!("Refusing to terminate protected process: {name}"));
        }
    }

    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, false, pid)
            .map_err(|e| format!("Failed to open PID {pid} for termination: {e}"))?;
        let res = TerminateProcess(handle, 1);
        let _ = CloseHandle(handle);
        res.map_err(|e| format!("TerminateProcess failed for PID {pid}: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_oem_powercfg_schemes_and_reads_active_plan() {
        let sample = "\
Existing Power Schemes (* Active)\r\n\
-----------------------------------\r\n\
Power Scheme GUID: 27fa6203-3987-4dcc-918d-748559d549ec  (Performance)\r\n\
Power Scheme GUID: 381b4222-f694-41f0-9685-ff5bb260df2e  (Balanced)\r\n\
Power Scheme GUID: a1841308-3541-4fab-bc81-f71556f20b4a  (Power saver) *\r\n";
        let list = parse_powercfg_list_output(sample);
        assert_eq!(list.len(), 3);
        assert_eq!(classify_power_scheme(&list[0].0, Some(&list[0].1)), Some(2));
        assert_eq!(classify_power_scheme(&list[1].0, Some(&list[1].1)), Some(1));
        assert_eq!(classify_power_scheme(&list[2].0, Some(&list[2].1)), Some(0));

        if let Some(active) = active_power_plan() {
            assert!(active <= 2);
        }
    }
}
