use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::mem::size_of;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use windows::core::HSTRING;
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ControlTypePropertyId,
    UIA_TextControlTypeId,
};
use windows::Win32::UI::Shell::{SHGFI_ICON, SHGFI_SMALLICON, SHGetFileInfoW, SHFILEINFOW};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, EnumWindows, GetClassNameW, GetIconInfo, GetWindowTextW,
    GetWindowThreadProcessId, ICONINFO, IsWindowVisible,
};

use crate::config::canonical_app_key;
use crate::services::{wpn_activate, ComGuard, should_quit};
use crate::state::{AppState, NoticeKind, NotificationActivation, NotificationItem};
use crate::theme::Rgba;

const MAX_INBOX_ITEMS: usize = 50;

/// Record a notification in the inbox (capped at 50 items) and mirror to the Island if enabled.
pub fn push(
    state: &AppState,
    app: impl Into<String>,
    title: impl Into<String>,
    body: impl Into<String>,
    kind: NoticeKind,
) {
    if let Ok(mut s) = state.lock() {
        s.push_notification(app, title, body, kind);
        if s.notifications.len() > MAX_INBOX_ITEMS {
            s.notifications.truncate(MAX_INBOX_ITEMS);
        }
    }
}

/// Display a transient pill notice in the Island without adding it to the notification inbox.
pub fn push_toast(
    state: &AppState,
    title: impl Into<String>,
    subtitle: impl Into<String>,
    value: Option<f32>,
    kind: NoticeKind,
) {
    if let Ok(mut s) = state.lock() {
        s.push_notice(title, subtitle, value, kind);
    }
}

/// Expire the active transient notice if its deadline has elapsed.
pub fn tick_notice_expiry(state: &AppState) -> bool {
    if let Ok(mut s) = state.lock() {
        return s.expire_notice_if_needed();
    }
    false
}

/// Dismiss a single notification from the inbox by its unique ID.
pub fn dismiss_by_id(state: &AppState, id: u64) {
    if let Ok(mut s) = state.lock() {
        let before = s.notifications.len();
        s.notifications.retain(|n| n.id != id);
        if s.notifications.len() != before {
            s.dirty_island = true;
        }
    }
}

/// Clear the currently displayed transient Island notice immediately.
pub fn dismiss_active_notice(state: &AppState) {
    if let Ok(mut s) = state.lock() {
        if s.active_notice.is_some() {
            s.active_notice = None;
            s.dirty_island = true;
        }
    }
}

/// Clear all notifications from the inbox and dismiss any active notice.
pub fn clear_all(state: &AppState) {
    if let Ok(mut s) = state.lock() {
        s.notifications.clear();
        s.active_notice = None;
        s.dirty_island = true;
    }
}

/// Number of notifications currently stored in the inbox.
pub fn unread_count(state: &AppState) -> usize {
    state.lock().map(|s| s.notifications.len()).unwrap_or(0)
}

/// Spawn the background Windows app-notification listener.
/// Uses WinRT `UserNotificationListener` when permitted (packaged/sparse-packaged),
/// and falls back seamlessly to UI Automation toast-window capture for unpackaged Win32 runs.
pub fn spawn(state: AppState) {
    let _ = thread::Builder::new()
        .name("notch-notifications".into())
        .spawn(move || {
            let _com = ComGuard::init_mta();

            let mut winrt_allowed = try_request_winrt_access();
            let mut seen_winrt_ids: HashSet<u32> = HashSet::new();
            let mut primed_winrt = false;
            let mut recent_uia_hashes: HashMap<u64, Instant> = HashMap::new();
            let mut color_cache: HashMap<String, Option<Rgba>> = HashMap::new();
            let mut last_winrt_retry = Instant::now();

            // Backfill recent Windows Notification Center history without popping banners
            let history = wpn_activate::load_windows_notification_history(MAX_INBOX_ITEMS);
            if !history.is_empty() {
                let mut seeded = Vec::with_capacity(history.len());
                for h in history {
                    seen_winrt_ids.insert(h.wpn_id);
                    let display_app =
                        normalize_app_display_name(h.app.trim(), h.activation.aumid.as_deref());
                    let clean_title = h.title.trim().to_string();
                    let clean_body = deduplicate_body(&clean_title, h.body.trim());
                    seeded.push(NotificationItem {
                        id: 0,
                        app: display_app,
                        title: clean_title,
                        body: clean_body,
                        timestamp: h.timestamp,
                        kind: NoticeKind::Notification,
                        accent_color: None,
                        activation: Some(h.activation),
                    });
                }
                if let Ok(mut s) = state.lock() {
                    s.seed_notification_history(seeded);
                }
            }

            let automation: Option<IUIAutomation> = unsafe {
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()
            };

            loop {
                if should_quit(&state) {
                    break;
                }

                // Periodically re-check WinRT access if user grants permission in Windows Settings
                if !winrt_allowed && last_winrt_retry.elapsed() >= Duration::from_secs(30) {
                    winrt_allowed = try_request_winrt_access();
                    last_winrt_retry = Instant::now();
                }

                if winrt_allowed {
                    if let Some(items) = poll_winrt_toasts(&mut seen_winrt_ids, primed_winrt) {
                        primed_winrt = true;
                        for (app, aumid, title, body) in items {
                            push_captured_notification(
                                &state,
                                &mut color_cache,
                                &app,
                                aumid.as_deref(),
                                &title,
                                &body,
                            );
                        }
                    } else {
                        primed_winrt = true;
                    }
                    thread::sleep(Duration::from_millis(900));
                } else {
                    if let Some(ref uia) = automation {
                        let now = Instant::now();
                        recent_uia_hashes.retain(|_, ts| now.duration_since(*ts) < Duration::from_secs(12));
                        for (app, title, body) in poll_uia_toast_popups(uia) {
                            let sig = hash_toast(&app, &title, &body);
                            if let std::collections::hash_map::Entry::Vacant(e) =
                                recent_uia_hashes.entry(sig)
                            {
                                e.insert(now);
                                push_captured_notification(
                                    &state,
                                    &mut color_cache,
                                    &app,
                                    None,
                                    &title,
                                    &body,
                                );
                            }
                        }
                    }
                    thread::sleep(Duration::from_millis(450));
                }
            }
        });
}

fn push_captured_notification(
    state: &AppState,
    color_cache: &mut HashMap<String, Option<Rgba>>,
    app: &str,
    known_aumid: Option<&str>,
    title: &str,
    body: &str,
) {
    let app_clean = app.trim();
    if app_clean.is_empty() && title.trim().is_empty() {
        return;
    }
    let display_app = normalize_app_display_name(app_clean, known_aumid);
    let clean_title = title.trim();
    let clean_body = deduplicate_body(clean_title, body.trim());
    let activation: Option<NotificationActivation> =
        wpn_activate::lookup_wpn_activation(known_aumid, &display_app, clean_title, &clean_body);
    let color = resolve_app_accent_color(state, color_cache, &display_app);

    if let Ok(mut s) = state.lock() {
        s.push_notification_with_activation(
            display_app,
            clean_title,
            clean_body,
            NoticeKind::Notification,
            color,
            activation,
        );
        if s.notifications.len() > MAX_INBOX_ITEMS {
            s.notifications.truncate(MAX_INBOX_ITEMS);
        }
    }
}

fn normalize_app_display_name(raw_app: &str, aumid: Option<&str>) -> String {
    let probe = if !raw_app.is_empty() {
        raw_app
    } else {
        aumid.unwrap_or("")
    };
    let lower = probe.to_ascii_lowercase();
    let aumid_lower = aumid.unwrap_or("").to_ascii_lowercase();
    if lower.contains("outlook")
        || lower == "olk"
        || lower.starts_with("olk.")
        || aumid_lower.contains("outlookforwindows")
        || aumid_lower.contains("office.outlook")
        || aumid_lower.contains("outlook")
    {
        return "Outlook".to_string();
    }
    if lower.contains("viber") || aumid_lower.contains("viber") {
        return "Viber".to_string();
    }
    if lower.contains("ms-teams")
        || lower.contains("msteams")
        || lower == "teams"
        || lower.contains("microsoft teams")
        || aumid_lower.contains("msteams")
        || aumid_lower.contains("microsoft.teams")
    {
        return "Microsoft Teams".to_string();
    }
    if lower.contains("steam") || aumid_lower.contains("steam") {
        return "Steam".to_string();
    }
    if lower.contains("telegram") || aumid_lower.contains("telegram") {
        return "Telegram".to_string();
    }
    if raw_app.is_empty() {
        "Windows".to_string()
    } else {
        raw_app.to_string()
    }
}

/// Remove redundant title prefix/duplication in notification body (ported from upstream PR #4630).
fn deduplicate_body(title: &str, body: &str) -> String {
    if body.is_empty() || title.is_empty() {
        return body.to_string();
    }
    if body.eq_ignore_ascii_case(title) {
        return String::new();
    }
    for sep in [" · ", " — ", ": ", " - "] {
        let prefix = format!("{title}{sep}");
        if let Some(rest) = body.strip_prefix(&prefix) {
            return rest.trim().to_string();
        }
    }
    body.to_string()
}

fn try_request_winrt_access() -> bool {
    let Ok(listener) = UserNotificationListener::Current() else {
        return false;
    };
    let Ok(op) = listener.RequestAccessAsync() else {
        return false;
    };
    matches!(op.get(), Ok(UserNotificationListenerAccessStatus::Allowed))
}

fn poll_winrt_toasts(
    seen_ids: &mut HashSet<u32>,
    primed: bool,
) -> Option<Vec<(String, Option<String>, String, String)>> {
    let listener = UserNotificationListener::Current().ok()?;
    let list = listener
        .GetNotificationsAsync(NotificationKinds::Toast)
        .ok()?
        .get()
        .ok()?;
    let count = list.Size().ok()?;
    let mut current_ids = HashSet::with_capacity(count as usize);
    let mut new_items = Vec::new();
    let generic_binding: HSTRING = KnownNotificationBindings::ToastGeneric().ok()?;

    for idx in 0..count {
        let Ok(notif) = list.GetAt(idx) else {
            continue;
        };
        let Ok(id) = notif.Id() else {
            continue;
        };
        current_ids.insert(id);
        if !primed || seen_ids.contains(&id) {
            continue;
        }

        let app_info = notif.AppInfo().ok();
        let aumid = app_info
            .as_ref()
            .and_then(|info| info.AppUserModelId().ok())
            .map(|h| h.to_string_lossy())
            .filter(|s| !s.is_empty());
        let app_name = app_info
            .and_then(|info| info.DisplayInfo().ok())
            .and_then(|disp| disp.DisplayName().ok())
            .map(|h| h.to_string_lossy())
            .unwrap_or_else(|| "App".to_string());

        let mut lines: Vec<String> = Vec::new();
        if let Ok(visual) = notif.Notification().and_then(|n| n.Visual()) {
            if let Ok(binding) = visual.GetBinding(&generic_binding) {
                if let Ok(texts) = binding.GetTextElements() {
                    let tcount = texts.Size().unwrap_or(0);
                    for ti in 0..tcount {
                        if let Ok(el) = texts.GetAt(ti) {
                            if let Ok(txt) = el.Text() {
                                let s = txt.to_string_lossy();
                                let trimmed = s.trim();
                                if !trimmed.is_empty() {
                                    lines.push(trimmed.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }

        let title = lines.first().cloned().unwrap_or_else(|| app_name.clone());
        let body = if lines.len() > 1 {
            lines[1..].join(" · ")
        } else {
            String::new()
        };
        new_items.push((app_name, aumid, title, body));
    }

    *seen_ids = current_ids;
    Some(new_items)
}

fn poll_uia_toast_popups(uia: &IUIAutomation) -> Vec<(String, String, String)> {
    let mut results = Vec::new();
    let toast_hwnds = find_toast_windows();
    if toast_hwnds.is_empty() {
        return results;
    }

    let cond = unsafe {
        let v = windows::core::VARIANT::from(UIA_TextControlTypeId.0);
        uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &v)
    };
    let Ok(cond) = cond else {
        return results;
    };

    for hwnd in toast_hwnds {
        let Ok(root) = (unsafe { uia.ElementFromHandle(hwnd) }) else {
            continue;
        };
        let Ok(found) = (unsafe { root.FindAll(TreeScope_Descendants, &cond) }) else {
            continue;
        };
        let len = unsafe { found.Length().unwrap_or(0) };
        let mut texts: Vec<String> = Vec::new();
        for i in 0..len {
            let Ok(el) = (unsafe { found.GetElement(i) }) else {
                continue;
            };
            let Ok(name) = (unsafe { el.CurrentName() }) else {
                continue;
            };
            let s = name.to_string();
            let trimmed = s.trim();
            if trimmed.is_empty() {
                continue;
            }
            // Skip common Windows toast chrome labels
            if matches!(
                trimmed,
                "Dismiss" | "Close" | "Settings" | "Notification" | "New notification" | "More options"
            ) {
                continue;
            }
            if texts.last().map(|p| p.as_str()) != Some(trimmed) {
                texts.push(trimmed.to_string());
            }
        }

        if texts.len() >= 2 {
            let app = texts[0].clone();
            let title = texts[1].clone();
            let body = if texts.len() > 2 {
                texts[2..].join(" · ")
            } else {
                String::new()
            };
            results.push((app, title, body));
        } else if texts.len() == 1 {
            results.push(("Windows".to_string(), texts[0].clone(), String::new()));
        }
    }

    results
}

fn find_toast_windows() -> Vec<HWND> {
    let mut hwnds: Vec<HWND> = Vec::new();
    let ptr = &mut hwnds as *mut Vec<HWND> as isize;
    unsafe {
        let _ = EnumWindows(Some(enum_toast_window_cb), LPARAM(ptr));
    }
    hwnds
}

unsafe extern "system" fn enum_toast_window_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let mut cls_buf = [0u16; 96];
    let cls_len = GetClassNameW(hwnd, &mut cls_buf);
    if cls_len <= 0 {
        return BOOL(1);
    }
    let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
    if cls != "Windows.UI.Core.CoreWindow" && cls != "Xaml_WindowedPopupClass" {
        return BOOL(1);
    }

    let mut title_buf = [0u16; 128];
    let title_len = GetWindowTextW(hwnd, &mut title_buf);
    let title = if title_len > 0 {
        String::from_utf16_lossy(&title_buf[..title_len as usize])
    } else {
        String::new()
    };

    let lower = title.to_ascii_lowercase();
    let is_toast_title = lower.contains("notification")
        || lower.contains("notificare")
        || lower.contains("уведомлен");

    if is_toast_title {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0 {
            let list = &mut *(lparam.0 as *mut Vec<HWND>);
            list.push(hwnd);
        }
    }
    BOOL(1)
}

fn hash_toast(app: &str, title: &str, body: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    app.hash(&mut h);
    title.hash(&mut h);
    body.hash(&mut h);
    h.finish()
}

/// Resolve a crisp, vibrant accent color for an app:
/// 1) Cached color by lowercase app name
/// 2) Dominant vibrant color sampled from the matching running app's `.exe` icon
/// 3) Fast brand-color fallback for well-known apps
fn resolve_app_accent_color(
    state: &AppState,
    cache: &mut HashMap<String, Option<Rgba>>,
    app_name: &str,
) -> Option<Rgba> {
    let key = canonical_app_key(app_name);
    if let Some(cached) = cache.get(&key) {
        return *cached;
    }

    let exe_path: Option<String> = state.lock().ok().and_then(|s| {
        s.running_apps
            .iter()
            .find(|a| {
                let t = a.title.to_ascii_lowercase();
                let exe_stem = Path::new(&a.exe_path)
                    .file_stem()
                    .and_then(|st| st.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let stem_key = canonical_app_key(&exe_stem);
                (!key.is_empty() && stem_key == key)
                    || (!exe_stem.is_empty() && (key.contains(&exe_stem) || exe_stem.contains(&key)))
                    || (!t.is_empty() && (t.contains(&key) || key.contains(&t)))
            })
            .map(|a| a.exe_path.clone())
    });

    let sampled = exe_path
        .as_deref()
        .and_then(extract_dominant_exe_icon_color)
        .or_else(|| known_app_brand_color(&key));

    cache.insert(key, sampled);
    sampled
}

fn extract_dominant_exe_icon_color(exe_path: &str) -> Option<Rgba> {
    let wide: Vec<u16> = exe_path.encode_utf16().chain(std::iter::once(0)).collect();
    let mut shfi = SHFILEINFOW::default();
    let res = unsafe {
        SHGetFileInfoW(
            windows::core::PCWSTR(wide.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
            Some(&mut shfi),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_SMALLICON,
        )
    };
    if res == 0 || shfi.hIcon.is_invalid() {
        return None;
    }

    let color = unsafe { sample_hicon_dominant_color(shfi.hIcon) };
    unsafe {
        let _ = DestroyIcon(shfi.hIcon);
    }
    color
}

unsafe fn sample_hicon_dominant_color(hicon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Option<Rgba> {
    let mut ii = ICONINFO::default();
    if GetIconInfo(hicon, &mut ii).is_err() {
        return None;
    }
    let hbm = if !ii.hbmColor.is_invalid() {
        ii.hbmColor
    } else {
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(ii.hbmMask);
        }
        return None;
    };

    let mut bm = BITMAP::default();
    if GetObjectW(hbm, size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) == 0 {
        let _ = DeleteObject(ii.hbmColor);
        if !ii.hbmMask.is_invalid() {
            let _ = DeleteObject(ii.hbmMask);
        }
        return None;
    }

    let w = bm.bmWidth.clamp(1, 64);
    let h = bm.bmHeight.clamp(1, 64);
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let hdc = CreateCompatibleDC(None);
    let rows = if !hdc.is_invalid() {
        let r = GetDIBits(
            hdc,
            hbm,
            0,
            h as u32,
            Some(pixels.as_mut_ptr() as *mut _),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(hdc);
        r
    } else {
        0
    };

    let _ = DeleteObject(ii.hbmColor);
    if !ii.hbmMask.is_invalid() {
        let _ = DeleteObject(ii.hbmMask);
    }
    if rows == 0 {
        return None;
    }

    // Score pixels by vibrancy (saturation * alpha), accumulating weighted RGB
    let mut sum_r = 0.0f32;
    let mut sum_g = 0.0f32;
    let mut sum_b = 0.0f32;
    let mut weight_sum = 0.0f32;

    for chunk in pixels.chunks_exact(4) {
        let b = chunk[0] as f32 / 255.0;
        let g = chunk[1] as f32 / 255.0;
        let r = chunk[2] as f32 / 255.0;
        let a = chunk[3] as f32 / 255.0;
        if a < 0.35 {
            continue;
        }
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let sat = max_c - min_c;
        if sat < 0.14 || max_c < 0.15 {
            continue;
        }
        let w_px = sat * sat * a;
        sum_r += r * w_px;
        sum_g += g * w_px;
        sum_b += b * w_px;
        weight_sum += w_px;
    }

    if weight_sum <= 0.01 {
        return None;
    }

    let mut r = (sum_r / weight_sum).clamp(0.0, 1.0);
    let mut g = (sum_g / weight_sum).clamp(0.0, 1.0);
    let mut b = (sum_b / weight_sum).clamp(0.0, 1.0);

    // Ensure border color is bright enough to pop crisply against dark Notch surfaces
    let max_c = r.max(g).max(b);
    if max_c > 0.01 && max_c < 0.65 {
        let boost = 0.78 / max_c;
        r = (r * boost).min(1.0);
        g = (g * boost).min(1.0);
        b = (b * boost).min(1.0);
    }

    Some(Rgba::new(r, g, b, 1.0))
}

fn known_app_brand_color(lower_app: &str) -> Option<Rgba> {
    if lower_app.contains("telegram") {
        Some(Rgba::from_hex(0x2AABEE))
    } else if lower_app.contains("viber") {
        Some(Rgba::from_hex(0x7360F2))
    } else if lower_app.contains("discord") {
        Some(Rgba::from_hex(0x5865F2))
    } else if lower_app.contains("whatsapp") {
        Some(Rgba::from_hex(0x25D366))
    } else if lower_app.contains("spotify") {
        Some(Rgba::from_hex(0x1DB954))
    } else if lower_app.contains("slack") {
        Some(Rgba::from_hex(0xE01E5A))
    } else if lower_app.contains("teams") || lower_app.contains("msteams") {
        Some(Rgba::from_hex(0x6264A7))
    } else if lower_app.contains("brave") {
        Some(Rgba::from_hex(0xFB542B))
    } else if lower_app.contains("chrome") {
        Some(Rgba::from_hex(0x4285F4))
    } else if lower_app.contains("edge") || lower_app.contains("outlook") || lower_app == "olk" {
        Some(Rgba::from_hex(0x0078D4))
    } else if lower_app.contains("code") {
        Some(Rgba::from_hex(0x007ACC))
    } else if lower_app.contains("steam") {
        Some(Rgba::from_hex(0x66C0F4))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_viber_teams_steam_and_dedups_body() {
        assert_eq!(normalize_app_display_name("Viber", None), "Viber");
        assert_eq!(
            normalize_app_display_name("ms-teams", Some("MSTeams_8wekyb3d8bbwe!MSTeams")),
            "Microsoft Teams"
        );
        assert_eq!(normalize_app_display_name("Steam Client WebHelper", None), "Steam");
        assert_eq!(deduplicate_body("Dream team", "Dream team"), "");
        assert_eq!(
            deduplicate_body("Dream team", "Dream team · Gheorghe"),
            "Gheorghe"
        );
        assert!(known_app_brand_color("viber").is_some());
        assert!(known_app_brand_color("teams").is_some());
        assert!(known_app_brand_color("steam").is_some());
        assert_eq!(normalize_app_display_name("Outlook (new)", None), "Outlook");
        assert_eq!(
            normalize_app_display_name(
                "App",
                Some("Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows"),
            ),
            "Outlook"
        );
        assert_eq!(normalize_app_display_name("olk.exe", None), "Outlook");
        assert!(known_app_brand_color("outlook").is_some());
        assert!(known_app_brand_color("olk").is_some());
    }
}
