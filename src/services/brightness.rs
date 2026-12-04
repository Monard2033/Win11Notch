use std::mem::size_of;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::{self, Thread};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::{w, BSTR, PCSTR, VARIANT};
use windows::Win32::Foundation::{BOOL, HANDLE, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE, WBEM_INFINITE,
};

use crate::services::{should_quit, ComGuard};
use crate::state::{AppState, NoticeKind};

// RPC_C_AUTHN_WINNT / RPC_C_AUTHZ_NONE constants for CoSetProxyBlanket
const RPC_C_AUTHN_WINNT: u32 = 10;
const RPC_C_AUTHZ_NONE: u32 = 0;

static PENDING_TARGET: AtomicI32 = AtomicI32::new(-1);
static LAST_LOCAL_SET_MS: AtomicU64 = AtomicU64::new(0);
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

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Request an asynchronous monitor brightness update (`0..=100`).
/// Coalesces rapid drag movements cleanly on the `nm-brightness` worker thread.
pub fn request_set(percent: u32) {
    let clamped = percent.min(100) as i32;
    PENDING_TARGET.store(clamped, Ordering::Release);
    LAST_LOCAL_SET_MS.store(now_epoch_ms(), Ordering::Release);
    if let Some(lock) = WORKER_THREAD.get() {
        if let Ok(guard) = lock.lock() {
            if let Some(ref th) = *guard {
                th.unpark();
            }
        }
    }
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

    let mut last_applied: Option<u32> = None;
    let mut last_polled: Option<u32> = read_current_brightness(&mut wmi_svc, dxva.as_ref());
    if let Some(pct) = last_polled {
        if let Ok(mut s) = state.lock() {
            s.stats.brightness_percent = Some(pct);
            s.dirty_island = true;
        }
    }

    let mut last_poll_at = Instant::now();

    loop {
        if should_quit(&state) {
            break;
        }

        // 1. Drain any pending local slider/wheel brightness updates (coalesced to latest value)
        let pending = PENDING_TARGET.swap(-1, Ordering::AcqRel);
        if (0..=100).contains(&pending) {
            let target = pending as u32;
            if last_applied != Some(target) {
                if !set_monitor_brightness(&mut wmi_svc, dxva.as_ref(), target) {
                    // Retry WMI reconnect once on transient error
                    wmi_svc = connect_wmi().ok();
                    let _ = set_monitor_brightness(&mut wmi_svc, dxva.as_ref(), target);
                }
                last_applied = Some(target);
                last_polled = Some(target);
                LAST_LOCAL_SET_MS.store(now_epoch_ms(), Ordering::Release);
            }
        }

        // 2. Periodically poll external brightness changes (keyboard Fn keys / Action Center)
        if last_poll_at.elapsed() >= Duration::from_millis(1200) {
            last_poll_at = Instant::now();
            let since_local_ms = now_epoch_ms().saturating_sub(LAST_LOCAL_SET_MS.load(Ordering::Acquire));
            if since_local_ms >= 1500 {
                if dxva.is_none() {
                    dxva = unsafe { Dxva2Api::load() };
                }
                if let Some(cur) = read_current_brightness(&mut wmi_svc, dxva.as_ref()) {
                    let changed = last_polled.is_some_and(|prev| prev != cur);
                    last_polled = Some(cur);
                    last_applied = Some(cur);
                    if let Ok(mut s) = state.lock() {
                        if s.stats.brightness_percent != Some(cur) {
                            s.stats.brightness_percent = Some(cur);
                            s.dirty_island = true;
                            if changed && s.config.brightness_hud && !s.island_expanded {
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

        // Sleep briefly or wake immediately when request_set() unparks us
        if PENDING_TARGET.load(Ordering::Acquire) < 0 {
            thread::park_timeout(Duration::from_millis(250));
        }
    }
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

fn read_current_brightness(wmi: &mut Option<IWbemServices>, dxva: Option<&Dxva2Api>) -> Option<u32> {
    if let Some(svc) = wmi.as_ref() {
        if let Some(val) = wmi_get_brightness(svc) {
            return Some(val);
        }
    }
    if let Some(api) = dxva {
        if let Some(val) = api.get_primary_brightness() {
            return Some(val);
        }
    }
    None
}

fn set_monitor_brightness(
    wmi: &mut Option<IWbemServices>,
    dxva: Option<&Dxva2Api>,
    percent: u32,
) -> bool {
    let mut ok = false;
    if let Some(svc) = wmi.as_ref() {
        if wmi_set_brightness(svc, percent) {
            ok = true;
        }
    }
    if let Some(api) = dxva {
        if api.set_all_monitors_brightness(percent) {
            ok = true;
        }
    }
    ok
}

fn wmi_get_brightness(svc: &IWbemServices) -> Option<u32> {
    unsafe {
        let enumerator = svc
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from("SELECT CurrentBrightness FROM WmiMonitorBrightness"),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )
            .ok()?;
        let mut objs: [Option<IWbemClassObject>; 1] = [None];
        let mut returned = 0u32;
        if enumerator
            .Next(WBEM_INFINITE, &mut objs, &mut returned)
            .is_err()
            || returned == 0
        {
            return None;
        }
        let obj = objs[0].as_ref()?;
        let mut var = VARIANT::default();
        obj.Get(w!("CurrentBrightness"), 0, &mut var, None, None)
            .ok()?;
        u32::try_from(&var)
            .map(|v| v.min(100))
            .ok()
            .or_else(|| i32::try_from(&var).map(|v| v.clamp(0, 100) as u32).ok())
            .or_else(|| {
                let raw = var.as_raw().Anonymous.Anonymous;
                if raw.vt == 17 {
                    // VT_UI1 (uint8)
                    Some((raw.Anonymous.bVal as u32).min(100))
                } else {
                    None
                }
            })
    }
}

fn wmi_set_brightness(svc: &IWbemServices, percent: u32) -> bool {
    wmi_set_brightness_res(svc, percent).unwrap_or(false)
}

fn wmi_set_brightness_res(svc: &IWbemServices, percent: u32) -> windows::core::Result<bool> {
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
        let p_num = GetProcAddress(hmod, PCSTR(b"GetNumberOfPhysicalMonitorsFromHMONITOR\0".as_ptr()))?;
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

    fn enum_hmonitors() -> Vec<HMONITOR> {
        unsafe extern "system" fn enum_cb(
            hmon: HMONITOR,
            _hdc: HDC,
            _rc: *mut RECT,
            lparam: LPARAM,
        ) -> BOOL {
            let list = &mut *(lparam.0 as *mut Vec<HMONITOR>);
            list.push(hmon);
            BOOL(1)
        }
        let mut list: Vec<HMONITOR> = Vec::with_capacity(4);
        unsafe {
            let _ = EnumDisplayMonitors(
                HDC::default(),
                None,
                Some(enum_cb),
                LPARAM(&mut list as *mut Vec<HMONITOR> as isize),
            );
        }
        list
    }

    fn get_primary_brightness(&self) -> Option<u32> {
        for hmon in Self::enum_hmonitors() {
            let mut count = 0u32;
            unsafe {
                if !(self.get_num)(hmon, &mut count).as_bool() || count == 0 {
                    continue;
                }
                let mut mons = vec![PhysicalMonitor::default(); count as usize];
                if !(self.get_phys)(hmon, count, mons.as_mut_ptr()).as_bool() {
                    continue;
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
                if found.is_some() {
                    return found;
                }
            }
        }
        None
    }

    fn set_all_monitors_brightness(&self, percent: u32) -> bool {
        let mut any_ok = false;
        let ratio = (percent.min(100) as f32) / 100.0;
        let _ = size_of::<PhysicalMonitor>();
        for hmon in Self::enum_hmonitors() {
            let mut count = 0u32;
            unsafe {
                if !(self.get_num)(hmon, &mut count).as_bool() || count == 0 {
                    continue;
                }
                let mut mons = vec![PhysicalMonitor::default(); count as usize];
                if !(self.get_phys)(hmon, count, mons.as_mut_ptr()).as_bool() {
                    continue;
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
        }
        any_ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_monitor_struct_size_matches_win32_abi() {
        let expected = size_of::<HANDLE>() + 128 * 2;
        assert_eq!(size_of::<PhysicalMonitor>(), expected);
    }

    #[test]
    fn wmi_brightness_round_trip_preserves_current_level_when_supported() {
        let _com = ComGuard::init_mta();
        if let Ok(svc) = connect_wmi() {
            if let Some(cur) = wmi_get_brightness(&svc) {
                assert!(cur <= 100);
                let res = wmi_set_brightness_res(&svc, cur);
                assert!(
                    matches!(res, Ok(true)),
                    "WmiSetBrightness failed for current brightness {cur}: {res:?}"
                );
            }
        }
    }
}
