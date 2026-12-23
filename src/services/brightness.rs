use std::collections::HashMap;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::{self, Thread};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::{w, BSTR, PCSTR, PCWSTR, VARIANT};
use windows::Win32::Foundation::{BOOL, HANDLE, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, DISPLAY_DEVICEW, HDC, HMONITOR,
    MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE, WBEM_INFINITE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EDD_GET_DEVICE_INTERFACE_NAME, MONITORINFOF_PRIMARY,
};

use crate::services::{should_quit, ComGuard};
use crate::state::{AppState, MonitorBrightnessEntry, NoticeKind};

// RPC_C_AUTHN_WINNT / RPC_C_AUTHZ_NONE constants for CoSetProxyBlanket
const RPC_C_AUTHN_WINNT: u32 = 10;
const RPC_C_AUTHZ_NONE: u32 = 0;

/// Maximum number of individual monitor brightness sliders exposed in Controls.
pub const MAX_BRIGHTNESS_MONITORS: usize = 3;

/// Empty `device_name` means broadcast to all monitors (legacy fallback).
static PENDING_UPDATES: OnceLock<Mutex<Vec<(String, u32)>>> = OnceLock::new();
static LAST_LOCAL_SET_MS: AtomicU64 = AtomicU64::new(0);
/// One DDC/CI re-read requested (Island opened). DDC/CI is never polled on a
/// timer: every I2C transaction closes the monitor's own on-screen menu.
static DDC_REFRESH: AtomicBool = AtomicBool::new(false);
static WORKER_THREAD: OnceLock<Mutex<Option<Thread>>> = OnceLock::new();

#[repr(C)]
#[derive(Clone, Copy)]
struct PhysicalMonitor {
    handle: HANDLE,
    description: [u16; 128],
}

impl Default for PhysicalMonitor {
    fn default() -> Self {
        Self {
            handle: HANDLE::default(),
            description: [0u16; 128],
        }
    }
}

#[derive(Debug, Clone)]
struct EnumeratedDisplay {
    hmon: HMONITOR,
    device_name: String,
    device_interface_id: String,
    left: i32,
    top: i32,
    is_primary: bool,
}

#[derive(Debug, Clone)]
enum MonitorBackend {
    Wmi { instance_name: String },
    DdcCi,
}

#[derive(Debug, Clone)]
struct TrackedMonitor {
    entry: MonitorBrightnessEntry,
    backend: MonitorBackend,
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn wake_worker() {
    if let Some(lock) = WORKER_THREAD.get() {
        if let Ok(guard) = lock.lock() {
            if let Some(ref th) = *guard {
                th.unpark();
            }
        }
    }
}

fn enqueue_pending(queue: &mut Vec<(String, u32)>, device_name: &str, percent: u32) {
    let clamped = percent.min(100);
    if let Some(slot) = queue.iter_mut().find(|(dev, _)| dev == device_name) {
        slot.1 = clamped;
    } else {
        queue.push((device_name.to_string(), clamped));
    }
}

/// Request an asynchronous brightness update (`0..=100`) for a specific display `device_name`
/// (e.g. `\\.\DISPLAY1`). Coalesces rapid drag movements cleanly on `nm-brightness`.
pub fn request_set_for(device_name: &str, percent: u32) {
    let lock = PENDING_UPDATES.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut q) = lock.lock() {
        enqueue_pending(&mut q, device_name, percent);
    }
    LAST_LOCAL_SET_MS.store(now_epoch_ms(), Ordering::Release);
    wake_worker();
}

/// Re-read DDC/CI monitors once (e.g. when the Island opens), so changes made
/// with the monitor's own buttons show up without polling the I2C bus.
pub fn request_ddc_refresh() {
    DDC_REFRESH.store(true, Ordering::Release);
    wake_worker();
}

/// Request an asynchronous brightness update (`0..=100`) for all controllable monitors.
pub fn request_set(percent: u32) {
    request_set_for("", percent);
}

fn drain_pending() -> Vec<(String, u32)> {
    let lock = PENDING_UPDATES.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut q) = lock.lock() {
        std::mem::take(&mut *q)
    } else {
        Vec::new()
    }
}

fn has_pending() -> bool {
    PENDING_UPDATES
        .get()
        .and_then(|lock| lock.lock().ok())
        .is_some_and(|q| !q.is_empty())
}

/// Spawn the background brightness monitor/controller thread (`nm-brightness`).
pub fn spawn(state: AppState) {
    let _ = thread::Builder::new()
        .name("nm-brightness".into())
        .spawn(move || {
            let lock = WORKER_THREAD.get_or_init(|| Mutex::new(None));
            if let Ok(mut g) = lock.lock() {
                *g = Some(thread::current());
            }
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_loop(state);
            }));
            if let Ok(mut g) = lock.lock() {
                *g = None;
            }
        });
}

fn run_loop(state: AppState) {
    let _com = ComGuard::init_mta();
    let mut wmi_svc = connect_wmi().ok();
    let mut dxva = unsafe { Dxva2Api::load() };

    let mut tracked = discover_monitors(&mut wmi_svc, dxva.as_ref());
    let mut last_applied: HashMap<String, u32> = tracked
        .iter()
        .map(|m| (m.entry.device_name.clone(), m.entry.percent))
        .collect();
    let mut last_topology: Vec<String> = enumerate_displays()
        .into_iter()
        .map(|d| d.device_name)
        .collect();

    publish_to_state(&state, &tracked, false);

    let mut last_poll_at = Instant::now();
    let mut poll_cycle: u32 = 0;

    loop {
        if should_quit(&state) {
            break;
        }

        // 1. Drain any pending local slider/wheel brightness updates (coalesced per monitor)
        let pending = drain_pending();
        if !pending.is_empty() {
            for (device_name, target) in pending {
                if device_name.is_empty() {
                    // Legacy broadcast to all tracked monitors
                    let mut any_ok = false;
                    for mon in &mut tracked {
                        if apply_monitor_brightness(
                            &mut wmi_svc,
                            dxva.as_ref(),
                            &mon.entry.device_name,
                            &mon.backend,
                            target,
                        ) {
                            mon.entry.percent = target;
                            last_applied.insert(mon.entry.device_name.clone(), target);
                            any_ok = true;
                        }
                    }
                    if !any_ok {
                        let _ = set_all_fallback(&mut wmi_svc, dxva.as_ref(), target);
                    }
                } else if let Some(mon) = tracked
                    .iter_mut()
                    .find(|m| m.entry.device_name == device_name)
                {
                    if last_applied.get(&device_name).copied() != Some(target) {
                        if !apply_monitor_brightness(
                            &mut wmi_svc,
                            dxva.as_ref(),
                            &mon.entry.device_name,
                            &mon.backend,
                            target,
                        ) {
                            // Retry WMI reconnect once on transient error
                            if matches!(mon.backend, MonitorBackend::Wmi { .. }) {
                                wmi_svc = connect_wmi().ok();
                                let _ = apply_monitor_brightness(
                                    &mut wmi_svc,
                                    dxva.as_ref(),
                                    &mon.entry.device_name,
                                    &mon.backend,
                                    target,
                                );
                            }
                        }
                        mon.entry.percent = target;
                        last_applied.insert(device_name, target);
                    }
                }
            }
            LAST_LOCAL_SET_MS.store(now_epoch_ms(), Ordering::Release);
        }

        // 2. Periodically poll external brightness changes & monitor hot-plug
        if last_poll_at.elapsed() >= Duration::from_millis(1200) {
            last_poll_at = Instant::now();
            poll_cycle = poll_cycle.wrapping_add(1);

            let since_local_ms =
                now_epoch_ms().saturating_sub(LAST_LOCAL_SET_MS.load(Ordering::Acquire));
            if since_local_ms >= 1500 {
                if dxva.is_none() {
                    dxva = unsafe { Dxva2Api::load() };
                }

                let cur_topology: Vec<String> = enumerate_displays()
                    .into_iter()
                    .map(|d| d.device_name)
                    .collect();
                let topology_changed = cur_topology != last_topology;

                if topology_changed || tracked.is_empty() {
                    last_topology = cur_topology;
                    tracked = discover_monitors(&mut wmi_svc, dxva.as_ref());
                    last_applied.clear();
                    for m in &tracked {
                        last_applied.insert(m.entry.device_name.clone(), m.entry.percent);
                    }
                    publish_to_state(&state, &tracked, false);
                } else {
                    // Refresh WMI every cycle (1.2s). DDC/CI only on request: any
                    // DDC/CI read closes the monitor's OSD menu within seconds.
                    let poll_ddcci = DDC_REFRESH.swap(false, Ordering::AcqRel);
                    let wmi_readings = wmi_svc
                        .as_ref()
                        .map(wmi_get_all_brightness)
                        .unwrap_or_default();
                    let displays = if poll_ddcci {
                        enumerate_displays()
                    } else {
                        Vec::new()
                    };

                    let mut any_external_change = false;
                    let mut changed_pct: Option<u32> = None;

                    for mon in &mut tracked {
                        let new_pct = match &mon.backend {
                            MonitorBackend::Wmi { instance_name } => wmi_readings
                                .iter()
                                .find(|(inst, _)| inst.eq_ignore_ascii_case(instance_name))
                                .map(|(_, p)| *p),
                            MonitorBackend::DdcCi if poll_ddcci => {
                                if let Some(api) = dxva.as_ref() {
                                    displays
                                        .iter()
                                        .find(|d| d.device_name == mon.entry.device_name)
                                        .and_then(|d| api.get_hmonitor_brightness(d.hmon))
                                } else {
                                    None
                                }
                            }
                            MonitorBackend::DdcCi => None,
                        };

                        if let Some(cur) = new_pct {
                            if mon.entry.percent != cur {
                                mon.entry.percent = cur;
                                last_applied.insert(mon.entry.device_name.clone(), cur);
                                any_external_change = true;
                                changed_pct = Some(cur);
                            }
                        }
                    }

                    if any_external_change {
                        publish_to_state(&state, &tracked, true);
                        if let Some(cur) = changed_pct {
                            if let Ok(mut s) = state.lock() {
                                if s.config.brightness_hud && !s.island_expanded {
                                    s.push_notice(
                                        "Brightness",
                                        format!("{cur}%"),
                                        None,
                                        NoticeKind::Brightness,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        // Sleep briefly or wake immediately when request_set_for() unparks us
        if !has_pending() {
            thread::park_timeout(Duration::from_millis(250));
        }
    }
}

fn publish_to_state(state: &AppState, tracked: &[TrackedMonitor], only_if_changed: bool) {
    let entries: Vec<MonitorBrightnessEntry> = tracked.iter().map(|m| m.entry.clone()).collect();
    let primary_pct = entries
        .iter()
        .find(|e| e.is_primary)
        .or_else(|| entries.first())
        .map(|e| e.percent);

    if let Ok(mut s) = state.lock() {
        if only_if_changed
            && s.stats.monitor_brightness == entries
            && s.stats.brightness_percent == primary_pct
        {
            return;
        }
        s.stats.monitor_brightness = entries;
        if let Some(pct) = primary_pct {
            s.stats.brightness_percent = Some(pct);
        }
        s.dirty_island = true;
    }
}

fn utf16_z_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn enumerate_displays() -> Vec<EnumeratedDisplay> {
    unsafe extern "system" fn enum_cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let list = &mut *(lparam.0 as *mut Vec<EnumeratedDisplay>);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            let device_name = utf16_z_to_string(&mi.szDevice);
            let mut dd = DISPLAY_DEVICEW::default();
            dd.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            let device_interface_id = if EnumDisplayDevicesW(
                PCWSTR(mi.szDevice.as_ptr()),
                0,
                &mut dd,
                EDD_GET_DEVICE_INTERFACE_NAME,
            )
            .as_bool()
            {
                utf16_z_to_string(&dd.DeviceID)
            } else {
                String::new()
            };

            list.push(EnumeratedDisplay {
                hmon,
                device_name,
                device_interface_id,
                left: mi.monitorInfo.rcMonitor.left,
                top: mi.monitorInfo.rcMonitor.top,
                is_primary: (mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0,
            });
        }
        BOOL(1)
    }

    let mut list: Vec<EnumeratedDisplay> = Vec::with_capacity(4);
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(enum_cb),
            LPARAM(&mut list as *mut Vec<EnumeratedDisplay> as isize),
        );
    }
    // Sort physically left-to-right, then top-to-bottom so slider 1, 2, 3 match desk layout.
    list.sort_by(|a, b| {
        a.left
            .cmp(&b.left)
            .then_with(|| a.top.cmp(&b.top))
            .then_with(|| a.device_name.cmp(&b.device_name))
    });
    list
}

/// Normalize a Win32 `DISPLAY_DEVICEW.DeviceID` (`\\?\DISPLAY#BOE0CE4#4&...#{guid}`)
/// and check if it matches a WMI `InstanceName` (`DISPLAY\BOE0CE4\4&..._0`).
fn device_interface_matches_wmi(device_interface_id: &str, wmi_instance: &str) -> bool {
    if device_interface_id.is_empty() || wmi_instance.is_empty() {
        return false;
    }
    let dev_norm = device_interface_id
        .trim_start_matches(r"\\?\")
        .split("#{")
        .next()
        .unwrap_or("")
        .replace('#', "\\")
        .to_ascii_lowercase();
    let wmi_norm = wmi_instance
        .rsplit_once('_')
        .map(|(prefix, _)| prefix)
        .unwrap_or(wmi_instance)
        .to_ascii_lowercase();
    !dev_norm.is_empty()
        && !wmi_norm.is_empty()
        && (dev_norm == wmi_norm
            || wmi_norm.starts_with(&dev_norm)
            || dev_norm.starts_with(&wmi_norm))
}

fn discover_monitors(
    wmi: &mut Option<IWbemServices>,
    dxva: Option<&Dxva2Api>,
) -> Vec<TrackedMonitor> {
    let displays = enumerate_displays();
    let wmi_instances = wmi.as_ref().map(wmi_get_all_brightness).unwrap_or_default();

    let mut used_wmi = vec![false; wmi_instances.len()];
    let mut results: Vec<TrackedMonitor> = Vec::with_capacity(MAX_BRIGHTNESS_MONITORS);
    let mut unmatched_displays: Vec<(usize, &EnumeratedDisplay)> = Vec::new();

    for (idx, disp) in displays.iter().enumerate() {
        let display_index = (idx + 1) as u8;
        // 1. Exact WMI match via DeviceID <-> InstanceName (internal laptop panels)
        if let Some((w_idx, (inst_name, pct))) =
            wmi_instances.iter().enumerate().find(|(wi, (inst, _))| {
                !used_wmi[*wi] && device_interface_matches_wmi(&disp.device_interface_id, inst)
            })
        {
            used_wmi[w_idx] = true;
            results.push(TrackedMonitor {
                entry: MonitorBrightnessEntry {
                    device_name: disp.device_name.clone(),
                    display_index,
                    is_internal: true,
                    is_primary: disp.is_primary,
                    percent: *pct,
                },
                backend: MonitorBackend::Wmi {
                    instance_name: inst_name.clone(),
                },
            });
            continue;
        }

        // 2. External monitor DDC/CI probe on this exact HMONITOR
        if let Some(pct) = dxva.and_then(|api| api.get_hmonitor_brightness(disp.hmon)) {
            results.push(TrackedMonitor {
                entry: MonitorBrightnessEntry {
                    device_name: disp.device_name.clone(),
                    display_index,
                    is_internal: false,
                    is_primary: disp.is_primary,
                    percent: pct,
                },
                backend: MonitorBackend::DdcCi,
            });
            continue;
        }

        unmatched_displays.push((idx, disp));
    }

    // 3. Fallback: if a WMI panel wasn't matched by DeviceID string (unusual OEM driver),
    // bind it to the first non-DDC/CI display.
    for (idx, disp) in unmatched_displays {
        if let Some((w_idx, (inst_name, pct))) = wmi_instances
            .iter()
            .enumerate()
            .find(|(wi, _)| !used_wmi[*wi])
        {
            used_wmi[w_idx] = true;
            results.push(TrackedMonitor {
                entry: MonitorBrightnessEntry {
                    device_name: disp.device_name.clone(),
                    display_index: (idx + 1) as u8,
                    is_internal: true,
                    is_primary: disp.is_primary,
                    percent: *pct,
                },
                backend: MonitorBackend::Wmi {
                    instance_name: inst_name.clone(),
                },
            });
        }
    }

    // Preserve physical left-to-right order and cap to MAX_BRIGHTNESS_MONITORS
    results.sort_by_key(|m| m.entry.display_index);
    results.truncate(MAX_BRIGHTNESS_MONITORS);
    results
}

fn apply_monitor_brightness(
    wmi: &mut Option<IWbemServices>,
    dxva: Option<&Dxva2Api>,
    device_name: &str,
    backend: &MonitorBackend,
    percent: u32,
) -> bool {
    match backend {
        MonitorBackend::Wmi { instance_name } => {
            if let Some(svc) = wmi.as_ref() {
                wmi_set_brightness(svc, Some(instance_name.as_str()), percent)
            } else {
                false
            }
        }
        MonitorBackend::DdcCi => {
            let Some(api) = dxva else {
                return false;
            };
            let displays = enumerate_displays();
            if let Some(disp) = displays.iter().find(|d| d.device_name == device_name) {
                api.set_hmonitor_brightness(disp.hmon, percent)
            } else {
                false
            }
        }
    }
}

fn set_all_fallback(
    wmi: &mut Option<IWbemServices>,
    dxva: Option<&Dxva2Api>,
    percent: u32,
) -> bool {
    let mut ok = false;
    if let Some(svc) = wmi.as_ref() {
        if wmi_set_brightness(svc, None, percent) {
            ok = true;
        }
    }
    if let Some(api) = dxva {
        for disp in enumerate_displays() {
            if api.set_hmonitor_brightness(disp.hmon, percent) {
                ok = true;
            }
        }
    }
    ok
}

fn connect_wmi() -> windows::core::Result<IWbemServices> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let svc = locator.ConnectServer(
            &BSTR::from("ROOT\\WMI"),
            &BSTR::new(),
            &BSTR::new(),
            &BSTR::new(),
            0,
            &BSTR::new(),
            None,
        )?;
        let _ = CoSetProxyBlanket(
            &svc,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        );
        Ok(svc)
    }
}

fn wmi_get_all_brightness(svc: &IWbemServices) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(enumerator) = svc.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from("SELECT InstanceName, CurrentBrightness FROM WmiMonitorBrightness"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        ) else {
            return out;
        };

        loop {
            let mut objs: [Option<IWbemClassObject>; 1] = [None];
            let mut returned = 0u32;
            if enumerator
                .Next(WBEM_INFINITE, &mut objs, &mut returned)
                .is_err()
                || returned == 0
            {
                break;
            }
            let Some(obj) = objs[0].as_ref() else {
                continue;
            };
            let mut inst_var = VARIANT::default();
            let inst_name = if obj
                .Get(w!("InstanceName"), 0, &mut inst_var, None, None)
                .is_ok()
            {
                BSTR::try_from(&inst_var)
                    .map(|b| b.to_string())
                    .unwrap_or_default()
            } else {
                String::new()
            };

            let mut var = VARIANT::default();
            if obj
                .Get(w!("CurrentBrightness"), 0, &mut var, None, None)
                .is_err()
            {
                continue;
            }
            let val = u32::try_from(&var)
                .map(|v| v.min(100))
                .ok()
                .or_else(|| i32::try_from(&var).map(|v| v.clamp(0, 100) as u32).ok())
                .or_else(|| {
                    let raw = var.as_raw().Anonymous.Anonymous;
                    if raw.vt == 17 {
                        Some((raw.Anonymous.bVal as u32).min(100))
                    } else {
                        None
                    }
                });
            if let Some(pct) = val {
                out.push((inst_name, pct));
            }
        }
    }
    out
}

fn wmi_set_brightness(svc: &IWbemServices, target_instance: Option<&str>, percent: u32) -> bool {
    wmi_set_brightness_res(svc, target_instance, percent).unwrap_or(false)
}

fn wmi_set_brightness_res(
    svc: &IWbemServices,
    target_instance: Option<&str>,
    percent: u32,
) -> windows::core::Result<bool> {
    let pct = percent.min(100) as u8;
    unsafe {
        let enumerator = svc.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from("SELECT * FROM WmiMonitorBrightnessMethods"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )?;

        let mut class_obj: Option<IWbemClassObject> = None;
        svc.GetObject(
            &BSTR::from("WmiMonitorBrightnessMethods"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            Some(&mut class_obj),
            None,
        )?;
        let Some(class_obj) = class_obj else {
            return Ok(false);
        };

        let mut in_sig: Option<IWbemClassObject> = None;
        class_obj.GetMethod(w!("WmiSetBrightness"), 0, &mut in_sig, std::ptr::null_mut())?;
        let Some(in_sig) = in_sig else {
            return Ok(false);
        };

        let mut any_ok = false;
        loop {
            let mut objs: [Option<IWbemClassObject>; 1] = [None];
            let mut returned = 0u32;
            if enumerator
                .Next(WBEM_INFINITE, &mut objs, &mut returned)
                .is_err()
                || returned == 0
            {
                break;
            }
            let Some(ref inst) = objs[0] else {
                continue;
            };

            if let Some(wanted) = target_instance {
                let mut inst_var = VARIANT::default();
                if inst
                    .Get(w!("InstanceName"), 0, &mut inst_var, None, None)
                    .is_ok()
                {
                    let cur_inst = BSTR::try_from(&inst_var)
                        .map(|b| b.to_string())
                        .unwrap_or_default();
                    if !cur_inst.eq_ignore_ascii_case(wanted) {
                        continue;
                    }
                }
            }

            let mut path_var = VARIANT::default();
            inst.Get(w!("__RELPATH"), 0, &mut path_var, None, None)?;
            let rel_path = BSTR::try_from(&path_var)?;

            let in_params = in_sig.SpawnInstance(0)?;
            // WMI maps uint32 -> VT_I4 (i32) and uint8 -> VT_UI1 (u8)
            let timeout_var = VARIANT::from(1i32);
            let bright_var = VARIANT::from(pct);
            in_params.Put(w!("Timeout"), 0, &timeout_var, 0)?;
            in_params.Put(w!("Brightness"), 0, &bright_var, 0)?;
            svc.ExecMethod(
                &rel_path,
                &BSTR::from("WmiSetBrightness"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                &in_params,
                None,
                None,
            )?;
            any_ok = true;
        }
        Ok(any_ok)
    }
}

struct Dxva2Api {
    get_num: unsafe extern "system" fn(HMONITOR, *mut u32) -> BOOL,
    get_phys: unsafe extern "system" fn(HMONITOR, u32, *mut PhysicalMonitor) -> BOOL,
    get_bright: unsafe extern "system" fn(HANDLE, *mut u32, *mut u32, *mut u32) -> BOOL,
    set_bright: unsafe extern "system" fn(HANDLE, u32) -> BOOL,
    destroy_phys: unsafe extern "system" fn(u32, *const PhysicalMonitor) -> BOOL,
}

impl Dxva2Api {
    unsafe fn load() -> Option<Self> {
        let hmod = LoadLibraryW(w!("dxva2.dll")).ok()?;
        let p_num = GetProcAddress(
            hmod,
            PCSTR(b"GetNumberOfPhysicalMonitorsFromHMONITOR\0".as_ptr()),
        )?;
        let p_phys = GetProcAddress(hmod, PCSTR(b"GetPhysicalMonitorsFromHMONITOR\0".as_ptr()))?;
        let p_get = GetProcAddress(hmod, PCSTR(b"GetMonitorBrightness\0".as_ptr()))?;
        let p_set = GetProcAddress(hmod, PCSTR(b"SetMonitorBrightness\0".as_ptr()))?;
        let p_dest = GetProcAddress(hmod, PCSTR(b"DestroyPhysicalMonitors\0".as_ptr()))?;
        Some(Self {
            get_num: std::mem::transmute(p_num),
            get_phys: std::mem::transmute(p_phys),
            get_bright: std::mem::transmute(p_get),
            set_bright: std::mem::transmute(p_set),
            destroy_phys: std::mem::transmute(p_dest),
        })
    }

    fn get_hmonitor_brightness(&self, hmon: HMONITOR) -> Option<u32> {
        let mut count = 0u32;
        unsafe {
            if !(self.get_num)(hmon, &mut count).as_bool() || count == 0 {
                return None;
            }
            let mut mons = vec![PhysicalMonitor::default(); count as usize];
            if !(self.get_phys)(hmon, count, mons.as_mut_ptr()).as_bool() {
                return None;
            }
            let mut found = None;
            for m in &mons {
                let (mut min_b, mut cur_b, mut max_b) = (0u32, 0u32, 0u32);
                if (self.get_bright)(m.handle, &mut min_b, &mut cur_b, &mut max_b).as_bool()
                    && max_b > min_b
                {
                    let pct = ((cur_b.saturating_sub(min_b) as f32 / (max_b - min_b) as f32)
                        * 100.0)
                        .round()
                        .clamp(0.0, 100.0) as u32;
                    found = Some(pct);
                    break;
                }
            }
            let _ = (self.destroy_phys)(count, mons.as_ptr());
            found
        }
    }

    fn set_hmonitor_brightness(&self, hmon: HMONITOR, percent: u32) -> bool {
        let mut any_ok = false;
        let ratio = (percent.min(100) as f32) / 100.0;
        let _ = size_of::<PhysicalMonitor>();
        let mut count = 0u32;
        unsafe {
            if !(self.get_num)(hmon, &mut count).as_bool() || count == 0 {
                return false;
            }
            let mut mons = vec![PhysicalMonitor::default(); count as usize];
            if !(self.get_phys)(hmon, count, mons.as_mut_ptr()).as_bool() {
                return false;
            }
            for m in &mons {
                let (mut min_b, mut cur_b, mut max_b) = (0u32, 0u32, 0u32);
                if (self.get_bright)(m.handle, &mut min_b, &mut cur_b, &mut max_b).as_bool()
                    && max_b > min_b
                {
                    let raw = min_b + ((max_b - min_b) as f32 * ratio).round() as u32;
                    if (self.set_bright)(m.handle, raw.clamp(min_b, max_b)).as_bool() {
                        any_ok = true;
                    }
                }
            }
            let _ = (self.destroy_phys)(count, mons.as_ptr());
        }
        any_ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_monitor_struct_size_matches_win32_abi() {
        // HANDLE (8 bytes on x64) + WCHAR[128] (256 bytes) = 264 bytes
        assert_eq!(
            size_of::<PhysicalMonitor>(),
            size_of::<HANDLE>() + 128 * size_of::<u16>()
        );
    }

    #[test]
    fn device_interface_matches_wmi_instance_name() {
        let dev_id =
            r"\\?\DISPLAY#BOE0CE4#4&2af07c85&1&UID8388688#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        let wmi_inst = r"DISPLAY\BOE0CE4\4&2af07c85&1&UID8388688_0";
        assert!(device_interface_matches_wmi(dev_id, wmi_inst));
        assert!(!device_interface_matches_wmi(
            r"\\?\DISPLAY#DELA1B2#5&11111111&0&UID256#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}",
            wmi_inst
        ));
    }

    #[test]
    fn enqueue_pending_coalesces_per_device() {
        let mut q = Vec::new();
        enqueue_pending(&mut q, r"\\.\DISPLAY1", 40);
        enqueue_pending(&mut q, r"\\.\DISPLAY5", 80);
        enqueue_pending(&mut q, r"\\.\DISPLAY1", 65);
        assert_eq!(q.len(), 2);
        assert_eq!(q[0], (r"\\.\DISPLAY1".to_string(), 65));
        assert_eq!(q[1], (r"\\.\DISPLAY5".to_string(), 80));
    }
}
