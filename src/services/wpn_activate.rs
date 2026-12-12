use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CString};
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::core::{w, Interface, GUID, PCWSTR, PROPVARIANT};
use windows::Win32::Foundation::{HMODULE, HWND, MAX_PATH};
use windows::Win32::System::Com::StructuredStorage::{
    PropVariantClear, PropVariantToGUID, PropVariantToString,
};
use windows::Win32::System::Com::{
    CLSIDFromString, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    KEY_READ, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::UI::Notifications::INotificationActivationCallback;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PROPERTYKEY};
use windows::Win32::UI::Shell::{IShellLinkW, ShellExecuteW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY, SW_SHOWNORMAL};

use crate::config::canonical_app_key;
use crate::state::{NotificationActivation, RunningApp};

const SQLITE_OPEN_READONLY: c_int = 1;
const SQLITE_ROW: c_int = 100;

const PKEY_APPUSERMODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};
const PKEY_APPUSERMODEL_TOAST_ACTIVATOR_CLSID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 26,
};

type SqliteOpenV2Fn =
    unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
type SqlitePrepareV2Fn = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    c_int,
    *mut *mut c_void,
    *mut *const c_char,
) -> c_int;
type SqliteStepFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type SqliteColumnInt64Fn = unsafe extern "C" fn(*mut c_void, c_int) -> i64;
type SqliteColumnTextFn = unsafe extern "C" fn(*mut c_void, c_int) -> *const u8;
type SqliteColumnBlobFn = unsafe extern "C" fn(*mut c_void, c_int) -> *const c_void;
type SqliteColumnBytesFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type SqliteFinalizeFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type SqliteCloseFn = unsafe extern "C" fn(*mut c_void) -> c_int;

struct WinSqliteApi {
    _module: HMODULE,
    open_v2: SqliteOpenV2Fn,
    prepare_v2: SqlitePrepareV2Fn,
    step: SqliteStepFn,
    column_int64: SqliteColumnInt64Fn,
    column_text: SqliteColumnTextFn,
    column_blob: SqliteColumnBlobFn,
    column_bytes: SqliteColumnBytesFn,
    finalize: SqliteFinalizeFn,
    close: SqliteCloseFn,
}

unsafe impl Send for WinSqliteApi {}
unsafe impl Sync for WinSqliteApi {}

static WINSQLITE: OnceLock<Option<WinSqliteApi>> = OnceLock::new();
static CLSID_CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();

fn sqlite_api() -> Option<&'static WinSqliteApi> {
    WINSQLITE
        .get_or_init(|| unsafe {
            let module = LoadLibraryW(w!("C:\\Windows\\System32\\winsqlite3.dll")).ok()?;
            macro_rules! sym {
                ($name:literal, $ty:ty) => {{
                    let p = GetProcAddress(module, windows::core::PCSTR($name.as_ptr()))?;
                    std::mem::transmute::<_, $ty>(p)
                }};
            }
            Some(WinSqliteApi {
                _module: module,
                open_v2: sym!(b"sqlite3_open_v2\0", SqliteOpenV2Fn),
                prepare_v2: sym!(b"sqlite3_prepare_v2\0", SqlitePrepareV2Fn),
                step: sym!(b"sqlite3_step\0", SqliteStepFn),
                column_int64: sym!(b"sqlite3_column_int64\0", SqliteColumnInt64Fn),
                column_text: sym!(b"sqlite3_column_text\0", SqliteColumnTextFn),
                column_blob: sym!(b"sqlite3_column_blob\0", SqliteColumnBlobFn),
                column_bytes: sym!(b"sqlite3_column_bytes\0", SqliteColumnBytesFn),
                finalize: sym!(b"sqlite3_finalize\0", SqliteFinalizeFn),
                close: sym!(b"sqlite3_close\0", SqliteCloseFn),
            })
        })
        .as_ref()
}

/// A historical Windows toast notification read from `wpndatabase.db`.
#[derive(Debug, Clone)]
pub struct WpnHistoryNotification {
    pub wpn_id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    pub timestamp: String,
    pub activation: NotificationActivation,
}

/// Safely snapshot `%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db`
/// (along with `-wal` and `-shm`) into `%TEMP%\NotchMonard_wpn_snap\w.db` so we never
/// lock Windows' live WPN SQLite database.
fn snapshot_wpn_db() -> Option<PathBuf> {
    let local_app = std::env::var("LOCALAPPDATA").ok()?;
    let src_db = PathBuf::from(local_app)
        .join("Microsoft")
        .join("Windows")
        .join("Notifications")
        .join("wpndatabase.db");
    if !src_db.exists() {
        return None;
    }

    let snap_dir = std::env::temp_dir().join("NotchMonard_wpn_snap");
    let _ = fs::create_dir_all(&snap_dir);
    let dst_db = snap_dir.join("w.db");
    fs::copy(&src_db, &dst_db).ok()?;
    for suffix in ["-wal", "-shm"] {
        let s_src = PathBuf::from(format!("{}{}", src_db.display(), suffix));
        let s_dst = PathBuf::from(format!("{}{}", dst_db.display(), suffix));
        if s_src.exists() {
            let _ = fs::copy(&s_src, &s_dst);
        } else {
            let _ = fs::remove_file(&s_dst);
        }
    }
    Some(dst_db)
}

fn current_windows_filetime() -> i64 {
    const EPOCH_DIFF_TICKS: i64 = 116_444_736_000_000_000;
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| {
            (d.as_secs() as i64)
                .saturating_mul(10_000_000)
                .saturating_add((d.subsec_nanos() / 100) as i64)
                .saturating_add(EPOCH_DIFF_TICKS)
        })
        .unwrap_or(0)
}

fn filetime_to_local_hhmm(filetime: i64) -> String {
    const EPOCH_DIFF_SECS: i64 = 11_644_473_600;
    if filetime <= 0 {
        return String::new();
    }
    let unix_secs = (filetime / 10_000_000) - EPOCH_DIFF_SECS;
    if let Some(dt) = chrono::DateTime::from_timestamp(unix_secs, 0) {
        dt.with_timezone(&chrono::Local).format("%H:%M").to_string()
    } else {
        String::new()
    }
}

fn derive_friendly_app_name(primary_id: &str, display_name_asset: &str) -> String {
    let asset = display_name_asset.trim();
    if !asset.is_empty()
        && !asset.to_ascii_lowercase().starts_with("ms-resource:")
        && !asset.starts_with("@{")
    {
        return asset.to_string();
    }

    let low = primary_id.to_ascii_lowercase();
    if low.contains("telegram") {
        return "Telegram".to_string();
    }
    if low.contains("outlook") {
        return "Outlook".to_string();
    }
    if low.contains("msteams") || low.contains("microsoft.teams") {
        return "Microsoft Teams".to_string();
    }
    if low.contains("armourycrate") {
        return "Armoury Crate".to_string();
    }
    if low.contains("viber") {
        return "Viber".to_string();
    }
    if low.contains("whatsapp") {
        return "WhatsApp".to_string();
    }
    if low.contains("discord") {
        return "Discord".to_string();
    }
    if low.contains("steam") {
        return "Steam".to_string();
    }
    if low.contains("nvidia") {
        return "NVIDIA".to_string();
    }
    if low.contains("securityandmaintenance") || low.contains("securityhealth") {
        return "Windows Security".to_string();
    }

    // Strip `!AppId` suffix and `_publisherHash` suffix from AUMIDs
    let base = primary_id.split('!').next().unwrap_or(primary_id).trim();
    let without_hash = if let Some((left, right)) = base.rsplit_once('_') {
        if right.len() >= 8 && right.chars().all(|c| c.is_ascii_alphanumeric()) {
            left
        } else {
            base
        }
    } else {
        base
    };

    // Handle `electron.app.Antigravity` or reverse-DNS/path IDs cleanly
    let seg = without_hash
        .rsplit(['\\', '/', '.'])
        .find(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("exe"))
        .unwrap_or(without_hash)
        .trim();

    let cleaned = seg
        .strip_suffix(".exe")
        .or_else(|| seg.strip_suffix(".EXE"))
        .unwrap_or(seg)
        .trim();

    if cleaned.is_empty() {
        "Windows".to_string()
    } else {
        cleaned.to_string()
    }
}

/// Load recent non-expired toast notifications directly from the Windows Notification Center
/// SQLite database (`wpndatabase.db`) so the Notifications tab is populated immediately on startup.
pub fn load_windows_notification_history(limit: usize) -> Vec<WpnHistoryNotification> {
    let mut out = Vec::new();
    let Some(api) = sqlite_api() else {
        return out;
    };
    let Some(dst_db) = snapshot_wpn_db() else {
        return out;
    };
    let Ok(db_cstr) = CString::new(dst_db.to_string_lossy().as_bytes()) else {
        return out;
    };

    let mut db_ptr: *mut c_void = ptr::null_mut();
    let rc = unsafe {
        (api.open_v2)(
            db_cstr.as_ptr(),
            &mut db_ptr,
            SQLITE_OPEN_READONLY,
            ptr::null(),
        )
    };
    if rc != 0 || db_ptr.is_null() {
        if !db_ptr.is_null() {
            unsafe { (api.close)(db_ptr) };
        }
        return out;
    }

    let clamped_limit = limit.clamp(1, 200);
    let sql_str = format!(
        "SELECT n.Id, n.Payload, h.PrimaryId, a.AssetValue, n.ArrivalTime, n.ExpiryTime \
         FROM Notification n \
         JOIN NotificationHandler h ON n.HandlerId = h.RecordId \
         LEFT JOIN HandlerAssets a ON a.HandlerId = h.RecordId AND a.AssetKey = 'DisplayName' \
         WHERE n.Type = 'toast' AND n.Payload IS NOT NULL \
         ORDER BY n.\"Order\" DESC \
         LIMIT {clamped_limit}"
    );
    let Ok(sql) = CString::new(sql_str) else {
        unsafe { (api.close)(db_ptr) };
        return out;
    };

    let mut stmt: *mut c_void = ptr::null_mut();
    let prep_rc = unsafe { (api.prepare_v2)(db_ptr, sql.as_ptr(), -1, &mut stmt, ptr::null_mut()) };

    if prep_rc == 0 && !stmt.is_null() {
        let now_ft = current_windows_filetime();
        let mut seen_ids = std::collections::HashSet::new();

        while unsafe { (api.step)(stmt) } == SQLITE_ROW {
            let wpn_id = unsafe { (api.column_int64)(stmt, 0) } as u32;
            if !seen_ids.insert(wpn_id) {
                continue;
            }

            let expiry_time = unsafe { (api.column_int64)(stmt, 5) };
            if expiry_time > 0 && now_ft > 0 && expiry_time < now_ft {
                continue;
            }

            let payload_xml = unsafe {
                let len = (api.column_bytes)(stmt, 1);
                let ptr = (api.column_blob)(stmt, 1);
                if ptr.is_null() || len <= 0 {
                    String::new()
                } else {
                    let slice = std::slice::from_raw_parts(ptr as *const u8, len as usize);
                    String::from_utf8_lossy(slice)
                        .trim_end_matches('\0')
                        .to_string()
                }
            };
            if payload_xml.is_empty() {
                continue;
            }

            let parsed = parse_toast_xml(&payload_xml);
            if parsed.texts.is_empty() {
                continue;
            }

            let primary_id = unsafe {
                let p = (api.column_text)(stmt, 2);
                if p.is_null() {
                    String::new()
                } else {
                    std::ffi::CStr::from_ptr(p as *const c_char)
                        .to_string_lossy()
                        .into_owned()
                }
            };
            let display_asset = unsafe {
                let p = (api.column_text)(stmt, 3);
                if p.is_null() {
                    String::new()
                } else {
                    std::ffi::CStr::from_ptr(p as *const c_char)
                        .to_string_lossy()
                        .into_owned()
                }
            };
            let arrival_time = unsafe { (api.column_int64)(stmt, 4) };

            let app = derive_friendly_app_name(&primary_id, &display_asset);
            let title = parsed.texts[0].clone();
            let body = if parsed.texts.len() > 1 {
                parsed.texts[1..].join(" · ")
            } else {
                String::new()
            };
            let timestamp = filetime_to_local_hhmm(arrival_time);

            let clsid = if parsed.launch_args.is_some()
                && parsed.activation_type.as_deref() != Some("protocol")
                && !primary_id.is_empty()
            {
                resolve_activator_clsid(&primary_id)
            } else {
                None
            };

            let activation = NotificationActivation {
                aumid: if primary_id.is_empty() {
                    None
                } else {
                    Some(primary_id)
                },
                launch_args: parsed.launch_args,
                activation_type: parsed.activation_type,
                activator_clsid: clsid,
            };

            out.push(WpnHistoryNotification {
                wpn_id,
                app,
                title,
                body,
                timestamp,
                activation,
            });
        }
        unsafe { (api.finalize)(stmt) };
    }

    unsafe { (api.close)(db_ptr) };
    out
}

/// Look up the newest matching WPN toast record in `%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db`
/// so clicking a notification in the Notch can invoke its exact `launch` payload / chat ID.
pub fn lookup_wpn_activation(
    known_aumid: Option<&str>,
    app_name: &str,
    title: &str,
    body: &str,
) -> Option<NotificationActivation> {
    let api = sqlite_api()?;
    let dst_db = snapshot_wpn_db()?;

    let db_cstr = CString::new(dst_db.to_string_lossy().as_bytes()).ok()?;
    let mut db_ptr: *mut c_void = ptr::null_mut();
    let rc = unsafe { (api.open_v2)(db_cstr.as_ptr(), &mut db_ptr, SQLITE_OPEN_READONLY, ptr::null()) };
    if rc != 0 || db_ptr.is_null() {
        if !db_ptr.is_null() {
            unsafe { (api.close)(db_ptr) };
        }
        return None;
    }

    let sql = CString::new(
        "SELECT h.PrimaryId, n.Payload \
         FROM Notification n \
         JOIN NotificationHandler h ON n.HandlerId = h.RecordId \
         WHERE n.Type = 'toast' AND n.Payload IS NOT NULL \
         ORDER BY n.\"Order\" DESC LIMIT 48",
    )
    .ok()?;
    let mut stmt: *mut c_void = ptr::null_mut();
    let prep_rc = unsafe { (api.prepare_v2)(db_ptr, sql.as_ptr(), -1, &mut stmt, ptr::null_mut()) };

    let mut best: Option<(i32, NotificationActivation)> = None;
    if prep_rc == 0 && !stmt.is_null() {
        let norm_title = normalize_match_text(title);
        let norm_body = normalize_match_text(body);
        let target_app_key = canonical_app_key(app_name);

        let mut row_idx = 0i32;
        while unsafe { (api.step)(stmt) } == SQLITE_ROW {
            row_idx += 1;
            let primary_id = unsafe {
                let p = (api.column_text)(stmt, 0);
                if p.is_null() {
                    String::new()
                } else {
                    std::ffi::CStr::from_ptr(p as *const c_char)
                        .to_string_lossy()
                        .into_owned()
                }
            };
            if primary_id.is_empty() {
                continue;
            }

            let payload_xml = unsafe {
                let len = (api.column_bytes)(stmt, 1);
                let ptr = (api.column_blob)(stmt, 1);
                if ptr.is_null() || len <= 0 {
                    String::new()
                } else {
                    let slice = std::slice::from_raw_parts(ptr as *const u8, len as usize);
                    String::from_utf8_lossy(slice)
                        .trim_end_matches('\0')
                        .to_string()
                }
            };
            if payload_xml.is_empty() {
                continue;
            }

            let aumid_exact = known_aumid.is_some_and(|k| primary_id.eq_ignore_ascii_case(k));
            let app_match = aumid_exact
                || (!target_app_key.is_empty()
                    && canonical_app_key(&primary_id) == target_app_key);
            if !app_match {
                continue;
            }

            let parsed = parse_toast_xml(&payload_xml);
            let joined_texts = normalize_match_text(&parsed.texts.join(" · "));
            let title_hit = !norm_title.is_empty()
                && (joined_texts.contains(&norm_title)
                    || parsed
                        .texts
                        .iter()
                        .any(|t| normalize_match_text(t) == norm_title));
            let body_hit = !norm_body.is_empty()
                && parsed.texts.iter().any(|t| {
                    let nt = normalize_match_text(t);
                    !nt.is_empty() && (norm_body.contains(&nt) || nt.contains(&norm_body))
                });

            if !title_hit && !body_hit {
                continue;
            }

            let mut score = 100 - row_idx;
            if aumid_exact {
                score += 50;
            }
            if title_hit {
                score += 40;
            }
            if body_hit {
                score += 30;
            }
            if parsed.launch_args.is_some() {
                score += 20;
            }

            let clsid = if parsed.launch_args.is_some()
                && parsed.activation_type.as_deref() != Some("protocol")
            {
                resolve_activator_clsid(&primary_id)
            } else {
                None
            };

            let act = NotificationActivation {
                aumid: Some(primary_id),
                launch_args: parsed.launch_args,
                activation_type: parsed.activation_type,
                activator_clsid: clsid,
            };

            if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
                best = Some((score, act));
            }
        }
        unsafe { (api.finalize)(stmt) };
    }

    unsafe { (api.close)(db_ptr) };
    best.map(|(_, act)| act).or_else(|| {
        known_aumid.map(|a| NotificationActivation {
            aumid: Some(a.to_string()),
            ..Default::default()
        })
    })
}

/// Activate a notification on a worker thread:
/// 1) Protocol URI (`activationType="protocol"` or URI scheme) via `ShellExecuteW`
/// 2) COM `INotificationActivationCallback::Activate(aumid, launch_args)` (exact chat in Telegram, etc.)
/// 3) Focus matching window / `shell:AppsFolder\<aumid>` / Start Menu app launch fallback.
pub fn activate_notification(
    app: String,
    title: String,
    activation: Option<NotificationActivation>,
    running_apps: Vec<RunningApp>,
) {
    thread::spawn(move || {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let com_ok = hr.is_ok();

        let done = activate_inner(&app, &title, activation.as_ref(), &running_apps);
        if done {
            // Even when COM/protocol activation succeeds, `WS_EX_NOACTIVATE` on the Island
            // can prevent the target app from taking foreground focus, so reinforce it.
            let _ = try_focus_running_app(&app, &title, &running_apps);
        } else {
            focus_or_launch_fallback(&app, &title, activation.as_ref(), &running_apps);
        }

        if com_ok {
            unsafe { CoUninitialize() };
        }
    });
}

fn activate_inner(
    app: &str,
    _title: &str,
    activation: Option<&NotificationActivation>,
    running_apps: &[RunningApp],
) -> bool {
    let Some(act) = activation else {
        return false;
    };

    // 1. Protocol deep-link activation (e.g. nvidiaapp://, ms-screensketch:, tg://, msteams:, steam://)
    if let Some(ref launch) = act.launch_args {
        let is_protocol = act.activation_type.as_deref() == Some("protocol") || looks_like_uri(launch);
        if is_protocol {
            let wide: Vec<u16> = launch.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let r = ShellExecuteW(
                    HWND::default(),
                    w!("open"),
                    PCWSTR(wide.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                );
                if (r.0 as isize) > 32 {
                    return true;
                }
            }
        }
    }

    // 2. Native COM ToastActivator (`INotificationActivationCallback::Activate`)
    if let (Some(clsid_str), Some(aumid), Some(launch)) = (
        act.activator_clsid.as_deref(),
        act.aumid.as_deref(),
        act.launch_args.as_deref(),
    ) {
        if let Ok(clsid) = parse_clsid(clsid_str) {
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
            if try_com_activate(&clsid, aumid, launch) {
                return true;
            }
            // If the desktop app wasn't running yet, launch it and retry COM activation once ready
            if !launch_by_aumid(aumid) {
                super::super::ui::island::launch_app_by_name(app);
            }
            for _ in 0..12 {
                thread::sleep(Duration::from_millis(180));
                unsafe {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                }
                if try_com_activate(&clsid, aumid, launch) {
                    return true;
                }
            }
        }
    }

    // 3. Toasts only the shell can activate: no `launch` payload and no COM
    //    activator (e.g. "Mobile devices" phone photos, which CrossDevice streams
    //    from the phone into Snipping Tool only on a real toast click).
    if act.launch_args.is_none()
        && act.activator_clsid.is_none()
        && act.aumid.is_some()
        && activate_via_notification_center(_title)
    {
        return true;
    }

    // 4. If app is closed and we have an AUMID, `shell:AppsFolder\<AUMID>` launches MSIX/desktop apps reliably
    if let Some(aumid) = act.aumid.as_deref() {
        let is_running = find_matching_window(app, "", running_apps).is_some();
        if !is_running && launch_by_aumid(aumid) {
            return true;
        }
    }

    false
}

/// Click the toast titled `title` inside Windows' Notification Center (UI
/// Automation `Invoke` on its list item), which the shell turns into the same
/// activation as a click by the user. Returns false (and closes the Center) when
/// no such toast is listed there.
fn activate_via_notification_center(title: &str) -> bool {
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationInvokePattern, TreeScope_Descendants,
        UIA_ControlTypePropertyId, UIA_InvokePatternId, UIA_ListItemControlTypeId,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let needle = normalize_match_text(title);
    if needle.is_empty() {
        return false;
    }
    let restore_to = crate::win32::taskbar_ctrl::foreground_hwnd();
    if !crate::win32::taskbar_ctrl::foreground_is_shell_flyout() {
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = ShellExecuteW(
                HWND::default(),
                w!("open"),
                w!("ms-actioncenter:"),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            );
        }
    }

    let Ok(uia) = (unsafe { CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) })
    else {
        return false;
    };
    let Ok(cond) = (unsafe {
        let v = windows::core::VARIANT::from(UIA_ListItemControlTypeId.0);
        uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &v)
    }) else {
        return false;
    };

    // The Center animates in and fills its list lazily: poll for ~2 s.
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(100));
        if !crate::win32::taskbar_ctrl::foreground_is_shell_flyout() {
            continue;
        }
        let fg = unsafe { GetForegroundWindow() };
        let Ok(root) = (unsafe { uia.ElementFromHandle(fg) }) else {
            continue;
        };
        let Ok(items) = (unsafe { root.FindAll(TreeScope_Descendants, &cond) }) else {
            continue;
        };
        let len = unsafe { items.Length().unwrap_or(0) };
        if len == 0 {
            continue;
        }
        // Item names read "<title>. <body>. . Received at 3:02 PM"; newest first.
        for i in 0..len {
            let Ok(item) = (unsafe { items.GetElement(i) }) else {
                continue;
            };
            let name = unsafe { item.CurrentName() }.map(|n| n.to_string()).unwrap_or_default();
            let norm = normalize_match_text(&name);
            if !norm.starts_with(&needle) {
                continue;
            }
            let invoked = unsafe {
                item.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .and_then(|p| p.Invoke())
                    .is_ok()
            };
            if invoked {
                // The shell usually hides the Center when it activates the app;
                // if it is still up (the app opens slowly or in the background),
                // close it without moving focus away from what is opening.
                for _ in 0..12 {
                    thread::sleep(Duration::from_millis(100));
                    if !crate::win32::taskbar_ctrl::foreground_is_shell_flyout() {
                        return true;
                    }
                }
                crate::win32::taskbar_ctrl::close_flyout_with_escape();
                return true;
            }
        }
        // List is populated but the toast is not in it.
        break;
    }
    crate::win32::taskbar_ctrl::dismiss_shell_flyout(restore_to);
    false
}

fn focus_hwnd(hwnd: HWND) {
    crate::win32::taskbar_ctrl::focus_hwnd_force(hwnd);
}

fn try_focus_running_app(app: &str, title: &str, running_apps: &[RunningApp]) -> bool {
    if let Some(hwnd_val) = find_matching_window(app, title, running_apps)
        .or_else(|| find_matching_agent_window(app, title, running_apps))
    {
        focus_hwnd(HWND(hwnd_val as *mut c_void));
        return true;
    }

    let fresh = crate::win32::taskbar_ctrl::enumerate_running_apps();
    if let Some(hwnd_val) = find_matching_window(app, title, &fresh)
        .or_else(|| find_matching_agent_window(app, title, &fresh))
    {
        focus_hwnd(HWND(hwnd_val as *mut c_void));
        return true;
    }

    // Check tray-only / hidden background apps (e.g. Telegram closed to system tray)
    let app_key = canonical_app_key(app);
    let raw_needle = app.trim().to_ascii_lowercase();
    let bg_apps = crate::win32::taskbar_ctrl::enumerate_background_apps();
    if let Some(bg) = bg_apps.iter().find(|b| {
        let stem = Path::new(&b.exe_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let name_low = b.name.to_ascii_lowercase();
        (!app_key.is_empty()
            && (canonical_app_key(&stem) == app_key || canonical_app_key(&name_low) == app_key))
            || (!raw_needle.is_empty()
                && (stem.contains(&raw_needle) || name_low.contains(&raw_needle)))
    }) {
        crate::win32::taskbar_ctrl::activate_background_app(bg.pid, &bg.exe_path);
        return true;
    }

    false
}

/// Extract a project/workspace folder name from an agent detail string (e.g.
/// `c:\Users\Monard\.openclaw\workspace\Projects\Tiziana` -> `Some("Tiziana")`).
fn extract_workspace_hint(detail: &str) -> Option<String> {
    let trimmed = detail.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains('\\') || trimmed.contains('/') {
        let seg = trimmed
            .rsplit(['\\', '/'])
            .find(|s| !s.trim().is_empty())?
            .trim();
        if seg.chars().count() >= 2 {
            return Some(seg.to_string());
        }
    }
    None
}

fn agent_window_match_score(app: &RunningApp, source: &str) -> u8 {
    let src_low = source.trim().to_ascii_lowercase();
    if src_low.is_empty() {
        return 0;
    }
    let stem = Path::new(&app.exe_path)
        .file_stem()
        .and_then(|st| st.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let title_low = app.title.to_ascii_lowercase();

    // Exact or direct executable / title match
    if (!stem.is_empty() && (stem == src_low || src_low.contains(&stem) || stem.contains(&src_low)))
        || (!title_low.is_empty() && title_low.contains(&src_low))
    {
        return 2;
    }

    // Well-known AI agent host executables
    let direct_hosts: &[&str] = match src_low.as_str() {
        "antigravity" | "gemini" => &["antigravity"],
        "claude code" | "claude" | "claude-code" => &["claude"],
        "codex" => &["codex"],
        "hermes" => &["hermes"],
        "cursor" => &["cursor"],
        "windsurf" => &["windsurf"],
        _ => &[],
    };
    if direct_hosts.iter().any(|h| stem == *h) {
        return 2;
    }

    // CLI / IDE host fallbacks for terminal-based AI agents
    if matches!(
        src_low.as_str(),
        "claude code" | "claude" | "claude-code" | "codex" | "hermes" | "custom"
    ) && matches!(
        stem.as_str(),
        "windowsterminal" | "wt" | "pwsh" | "powershell" | "cmd" | "code" | "antigravity" | "cursor"
    ) {
        return 1;
    }

    0
}

pub fn find_matching_agent_window(
    source: &str,
    detail: &str,
    running_apps: &[RunningApp],
) -> Option<isize> {
    let ws_hint = extract_workspace_hint(detail)
        .map(|h| normalize_match_text(&h))
        .filter(|h| h.chars().count() >= 2);

    let mut best: Option<(u8, u8, u8, isize)> = None;
    for app in running_apps {
        let app_score = agent_window_match_score(app, source);
        if app_score == 0 {
            continue;
        }
        let title_norm = normalize_match_text(&app.title);
        let ws_match = ws_hint
            .as_deref()
            .is_some_and(|hint| title_norm.contains(hint)) as u8;
        let not_min = (!app.is_minimized) as u8;
        let rank = (ws_match, app_score, not_min);
        if best.is_none_or(|(bw, bs, bm, _)| rank > (bw, bs, bm)) {
            best = Some((ws_match, app_score, not_min, app.hwnd));
        }
    }
    best.map(|(_, _, _, hwnd)| hwnd)
}

/// Focus the running window corresponding to an AI Agent session (`source` + workspace `detail`).
pub fn focus_agent_app(source: &str, detail: &str, running_apps: &[RunningApp]) -> bool {
    if let Some(hwnd_val) = find_matching_agent_window(source, detail, running_apps) {
        focus_hwnd(HWND(hwnd_val as *mut c_void));
        return true;
    }

    // Refresh live window enumeration when Taskbar cache is empty or stale
    let fresh = crate::win32::taskbar_ctrl::enumerate_running_apps();
    if let Some(hwnd_val) = find_matching_agent_window(source, detail, &fresh) {
        focus_hwnd(HWND(hwnd_val as *mut c_void));
        return true;
    }
    false
}

fn focus_or_launch_fallback(
    app: &str,
    title: &str,
    activation: Option<&NotificationActivation>,
    running_apps: &[RunningApp],
) {
    if try_focus_running_app(app, title, running_apps) {
        return;
    }

    if let Some(aumid) = activation.and_then(|a| a.aumid.as_deref()) {
        if launch_by_aumid(aumid) {
            return;
        }
    }
    super::super::ui::island::launch_app_by_name(app);
}

pub fn find_matching_window(app: &str, title: &str, running_apps: &[RunningApp]) -> Option<isize> {
    let app_key = canonical_app_key(app);
    let raw_needle = app.trim().to_ascii_lowercase();
    let title_needle = normalize_match_text(title);
    if app_key.is_empty() && raw_needle.is_empty() {
        return None;
    }

    // Prefer a window of the target app whose title also matches the notification title (chat/window name)
    let matches_app = |a: &RunningApp| -> bool {
        let stem = Path::new(&a.exe_path)
            .file_stem()
            .and_then(|st| st.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let stem_key = canonical_app_key(&stem);
        let win_title = a.title.to_ascii_lowercase();
        (!app_key.is_empty() && stem_key == app_key)
            || (!stem.is_empty()
                && !raw_needle.is_empty()
                && (stem.contains(&raw_needle) || raw_needle.contains(&stem)))
            || (!win_title.is_empty()
                && !raw_needle.is_empty()
                && (win_title.contains(&raw_needle) || raw_needle.contains(&win_title)))
    };

    if title_needle.chars().count() >= 3 {
        if let Some(a) = running_apps.iter().find(|a| {
            matches_app(a) && normalize_match_text(&a.title).contains(&title_needle)
        }) {
            return Some(a.hwnd);
        }
    }

    running_apps.iter().find(|a| matches_app(a)).map(|a| a.hwnd)
}

fn try_com_activate(clsid: &GUID, aumid: &str, launch_args: &str) -> bool {
    let aumid_w: Vec<u16> = aumid.encode_utf16().chain(std::iter::once(0)).collect();
    let args_w: Vec<u16> = launch_args.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let Ok(cb) = CoCreateInstance::<_, INotificationActivationCallback>(
            clsid,
            None,
            CLSCTX_LOCAL_SERVER | CLSCTX_INPROC_SERVER,
        ) else {
            return false;
        };
        cb.Activate(PCWSTR(aumid_w.as_ptr()), PCWSTR(args_w.as_ptr()), &[])
            .is_ok()
    }
}

fn launch_by_aumid(aumid: &str) -> bool {
    let target = format!("shell:AppsFolder\\{aumid}");
    let wide: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let r = unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    (r.0 as isize) > 32
}

fn parse_clsid(s: &str) -> windows::core::Result<GUID> {
    let trimmed = s.trim();
    let braced = if trimmed.starts_with('{') {
        trimmed.to_string()
    } else {
        format!("{{{trimmed}}}")
    };
    let wide: Vec<u16> = braced.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { CLSIDFromString(PCWSTR(wide.as_ptr())) }
}

fn resolve_activator_clsid(aumid: &str) -> Option<String> {
    let key_norm = aumid.trim().to_ascii_lowercase();
    let cache = CLSID_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(hit) = guard.get(&key_norm) {
            return hit.clone();
        }
    }

    let resolved = query_registry_activator(aumid).or_else(|| query_shortcut_activator(aumid));
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key_norm, resolved.clone());
    }
    resolved
}

fn query_registry_activator(aumid: &str) -> Option<String> {
    let subkey = format!("Software\\Classes\\AppUserModelId\\{aumid}");
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut hkey = HKEY::default();
        let rc = unsafe { RegOpenKeyExW(root, PCWSTR(subkey_w.as_ptr()), 0, KEY_READ, &mut hkey) };
        if rc.is_err() {
            continue;
        }
        let mut buf = [0u16; 128];
        let mut bytes = (buf.len() * 2) as u32;
        let mut ty = REG_VALUE_TYPE::default();
        let qrc = unsafe {
            RegQueryValueExW(
                hkey,
                w!("CustomActivator"),
                None,
                Some(&mut ty),
                Some(buf.as_mut_ptr() as *mut u8),
                Some(&mut bytes),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if qrc.is_ok() && ty == REG_SZ {
            let len = (bytes as usize / 2).min(buf.len());
            let s = String::from_utf16_lossy(&buf[..len])
                .trim_end_matches('\0')
                .trim()
                .to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

fn query_shortcut_activator(target_aumid: &str) -> Option<String> {
    let mut roots = Vec::new();
    for var in ["APPDATA", "ProgramData"] {
        if let Ok(base) = std::env::var(var) {
            roots.push(
                PathBuf::from(base)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs"),
            );
        }
    }

    fn walk(dir: &Path, target_aumid: &str, depth: usize) -> Option<String> {
        if depth > 4 {
            return None;
        }
        let entries = fs::read_dir(dir).ok()?;
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(hit) = walk(&p, target_aumid, depth + 1) {
                    return Some(hit);
                }
            } else if p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
            {
                if let Some((aumid, Some(clsid))) = read_lnk_app_props(&p) {
                    if aumid.eq_ignore_ascii_case(target_aumid) {
                        return Some(clsid);
                    }
                }
            }
        }
        None
    }

    for root in roots {
        if let Some(hit) = walk(&root, target_aumid, 0) {
            return Some(hit);
        }
    }
    None
}

fn read_lnk_app_props(path: &Path) -> Option<(String, Option<String>)> {
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = link.cast().ok()?;
        pf.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
        let store: IPropertyStore = link.cast().ok()?;

        let mut pv_id: PROPVARIANT = store.GetValue(&PKEY_APPUSERMODEL_ID).ok()?;
        let mut id_buf = [0u16; MAX_PATH as usize];
        let id_ok = PropVariantToString(&pv_id, &mut id_buf).is_ok();
        let _ = PropVariantClear(&mut pv_id);
        if !id_ok {
            return None;
        }
        let nul = id_buf.iter().position(|&c| c == 0).unwrap_or(id_buf.len());
        let aumid = String::from_utf16_lossy(&id_buf[..nul]).trim().to_string();
        if aumid.is_empty() {
            return None;
        }

        let clsid_str = match store.GetValue(&PKEY_APPUSERMODEL_TOAST_ACTIVATOR_CLSID) {
            Ok(mut pv_clsid) => {
                let g = PropVariantToGUID(&pv_clsid).ok();
                let _ = PropVariantClear(&mut pv_clsid);
                g.filter(|guid| *guid != GUID::zeroed()).map(format_guid)
            }
            Err(_) => None,
        };
        Some((aumid, clsid_str))
    }
}

fn format_guid(g: GUID) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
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

struct ParsedToastXml {
    launch_args: Option<String>,
    activation_type: Option<String>,
    texts: Vec<String>,
}

fn parse_toast_xml(xml: &str) -> ParsedToastXml {
    let toast_tag = if let Some(start) = xml.find("<toast") {
        let rest = &xml[start..];
        rest.find('>').map(|end| &rest[..=end]).unwrap_or("")
    } else {
        ""
    };
    let launch_args = extract_xml_attr(toast_tag, "launch")
        .map(|s| xml_unescape(&s))
        .filter(|s| !s.is_empty());
    let activation_type = extract_xml_attr(toast_tag, "activationType")
        .map(|s| xml_unescape(&s).to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let mut texts = Vec::new();
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find("<text") {
        let tag_start = pos + rel;
        let Some(gt_rel) = xml[tag_start..].find('>') else {
            break;
        };
        let content_start = tag_start + gt_rel + 1;
        if xml[tag_start..content_start].ends_with("/>") {
            pos = content_start;
            continue;
        }
        let Some(end_rel) = xml[content_start..].find("</text>") else {
            break;
        };
        let raw_inner = &xml[content_start..content_start + end_rel];
        let clean = xml_unescape(raw_inner).trim().to_string();
        if !clean.is_empty() {
            texts.push(clean);
        }
        pos = content_start + end_rel + "</text>".len();
    }

    ParsedToastXml {
        launch_args,
        activation_type,
        texts,
    }
}

fn extract_xml_attr(tag: &str, name: &str) -> Option<String> {
    let mut search_from = 0;
    while let Some(rel) = tag[search_from..].find(name) {
        let idx = search_from + rel;
        let prev_ok = idx == 0
            || tag.as_bytes()[idx - 1].is_ascii_whitespace();
        let after = idx + name.len();
        if prev_ok && tag[after..].starts_with('=') {
            let val_part = &tag[after + 1..];
            let quote = val_part.as_bytes().first().copied()?;
            if quote == b'"' || quote == b'\'' {
                let inner = &val_part[1..];
                if let Some(end) = inner.find(quote as char) {
                    return Some(inner[..end].to_string());
                }
            }
        }
        search_from = after;
    }
    None
}

fn xml_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn looks_like_uri(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    if let Some(colon) = lower.find(':') {
        let scheme = &lower[..colon];
        !scheme.is_empty()
            && !scheme.contains('=')
            && !scheme.contains('&')
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    } else {
        false
    }
}

fn normalize_match_text(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            !matches!(
                c,
                '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
            )
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_telegram_toast_xml_launch_and_texts() {
        let xml = r#"<toast launch="action=open&amp;pid=15120&amp;session=51798&amp;peer=12345&amp;msg=999"><visual><binding template="ToastGeneric"><text>Dream team 🚀</text><text>Gheorghe Chiorescu ×× · Sticker</text></binding></visual></toast>"#;
        let parsed = parse_toast_xml(xml);
        assert_eq!(
            parsed.launch_args.as_deref(),
            Some("action=open&pid=15120&session=51798&peer=12345&msg=999")
        );
        assert_eq!(parsed.texts.len(), 2);
        assert_eq!(parsed.texts[0], "Dream team 🚀");
    }

    #[test]
    fn detects_protocol_uri_schemes() {
        assert!(looks_like_uri("tg://resolve?domain=test"));
        assert!(looks_like_uri("ms-screensketch:edit?filePath=foo"));
        assert!(looks_like_uri(
            "ms-outlook:toastActivated?notificationType=NewEmail&itemId=abc"
        ));
        assert!(!looks_like_uri("action=open&pid=15120&peer=12345"));
    }

    #[test]
    fn parses_new_outlook_protocol_toast_xml() {
        let xml = r#"<toast activationType="protocol" launch="ms-outlook:toastActivated?notificationType=NewEmail&amp;buttonId=Click&amp;itemId=AAkALg"><visual><binding template="ToastGeneric"><text>support@unisim-soft.com</text><text>Raport de lucru zilnic 01.12.2026</text><text>Detalii raport</text></binding></visual></toast>"#;
        let parsed = parse_toast_xml(xml);
        assert_eq!(parsed.activation_type.as_deref(), Some("protocol"));
        assert_eq!(
            parsed.launch_args.as_deref(),
            Some("ms-outlook:toastActivated?notificationType=NewEmail&buttonId=Click&itemId=AAkALg")
        );
        assert_eq!(parsed.texts[0], "support@unisim-soft.com");
        assert_eq!(parsed.texts[1], "Raport de lucru zilnic 01.12.2026");
    }

    #[test]
    fn matches_agent_window_by_source_and_workspace_hint() {
        assert_eq!(
            extract_workspace_hint(r"c:\Users\Monard\.openclaw\workspace\Projects\Tiziana")
                .as_deref(),
            Some("Tiziana")
        );
        let apps = vec![
            RunningApp {
                hwnd: 101,
                pid: 1,
                title: "Default Project - Antigravity".to_string(),
                exe_path: r"C:\Apps\Antigravity\Antigravity.exe".to_string(),
                exe_name: "Antigravity.exe".to_string(),
                is_active: true,
                is_minimized: false,
                monitor_key: 1,
                icon_rgba: None,
            },
            RunningApp {
                hwnd: 202,
                pid: 2,
                title: "Tiziana - Antigravity".to_string(),
                exe_path: r"C:\Apps\Antigravity\Antigravity.exe".to_string(),
                exe_name: "Antigravity.exe".to_string(),
                is_active: false,
                is_minimized: false,
                monitor_key: 1,
                icon_rgba: None,
            },
        ];
        assert_eq!(
            find_matching_agent_window(
                "Antigravity",
                r"c:\Users\Monard\.openclaw\workspace\Projects\Tiziana",
                &apps
            ),
            Some(202)
        );
        assert_eq!(find_matching_agent_window("Antigravity", "", &apps), Some(101));
    }

    #[test]
    fn loads_live_windows_notification_history_cleanly() {
        assert_eq!(
            derive_friendly_app_name("electron.app.Antigravity", ""),
            "Antigravity"
        );
        assert_eq!(
            derive_friendly_app_name("B9ECED6F.ArmouryCrate_qmba6cd70vzyy!App", "ms-resource:DisplayName"),
            "Armoury Crate"
        );
        assert_eq!(
            derive_friendly_app_name(
                "Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows",
                ""
            ),
            "Outlook"
        );

        let items = load_windows_notification_history(50);
        eprintln!("WPN_HISTORY_COUNT={}", items.len());
        assert!(items.len() <= 50);
        for item in &items {
            assert!(!item.app.trim().is_empty(), "app name must be non-empty");
            assert!(
                !item.title.trim().is_empty() || !item.body.trim().is_empty(),
                "notification must have text"
            );
            if !item.timestamp.is_empty() {
                assert_eq!(item.timestamp.len(), 5, "timestamp should be HH:MM, got {}", item.timestamp);
                assert_eq!(item.timestamp.as_bytes()[2], b':');
            }
        }
    }
}
