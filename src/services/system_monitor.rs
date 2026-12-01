use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use sysinfo::{
    CpuRefreshKind, Disks, MemoryRefreshKind, Networks, ProcessRefreshKind, ProcessesToUpdate,
    RefreshKind, System,
};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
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
    if sleep_interruptible(&state, Duration::from_millis(500)) {
        return;
    }

    loop {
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

        // Commit metrics to SharedState
        if let Ok(mut s) = state.lock() {
            s.stats.cpu_percent = cpu_percent;
            s.stats.ram_used_gb = ram_used_gb;
            s.stats.ram_total_gb = ram_total_gb;
            s.stats.ram_percent = ram_percent;
            s.stats.net_down_kbps = net_down_kbps;
            s.stats.net_up_kbps = net_up_kbps;
            s.stats.disk_percent = disk_percent;
            s.stats.has_battery = has_battery;
            s.stats.battery_percent = battery_percent;
            s.stats.battery_charging = battery_charging;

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
    let max_rows = buffer
        .len()
        .saturating_sub(header_size)
        / std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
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
