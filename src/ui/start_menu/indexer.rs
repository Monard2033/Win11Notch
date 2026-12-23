use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::GetDpiForWindow;

use crate::config::PinnedApp;
use crate::services::{currency, snippets};
use crate::ui::icons::IconId;
use crate::win32::dpi::MonitorRect;

use super::{SearchCategory, SearchEntry, SearchTarget, ALL_QUICK_ACTIONS};

const MAX_INDEX_DEPTH: usize = 4;
const MAX_SEARCH_RESULTS: usize = 40;
pub(super) const MIN_DPI_SCALE: f32 = 0.85;
pub(super) const MAX_DPI_SCALE: f32 = 2.0;

#[derive(Debug, Clone)]
pub(super) struct IndexedApp {
    pub(super) name: String,
    pub(super) name_lower: String,
    pub(super) path: String,
}

/// Convert an effective Windows DPI value into a clamped UI scale factor (`96 DPI = 1.0`).
pub(super) fn scale_from_dpi(dpi: u32) -> f32 {
    let effective = if dpi == 0 { 96.0 } else { dpi as f32 };
    (effective / 96.0).clamp(MIN_DPI_SCALE, MAX_DPI_SCALE)
}

/// Per-monitor DPI scale sourced from `MonitorRect::dpi` (`GetDpiForMonitor`, fallback `96.0`).
pub(super) fn dpi_scale_for_monitor(mon: &MonitorRect) -> f32 {
    scale_from_dpi(mon.dpi)
}

/// Live per-monitor DPI scale for an existing window handle (`GetDpiForWindow` with
/// `GetDpiForMonitor` / `96.0` fallback).
pub(super) fn dpi_scale_for_window(hwnd: HWND, mon: &MonitorRect) -> f32 {
    if !hwnd.0.is_null() {
        let win_dpi = unsafe { GetDpiForWindow(hwnd) };
        if win_dpi > 0 {
            return scale_from_dpi(win_dpi);
        }
    }
    dpi_scale_for_monitor(mon)
}

pub(super) fn compute_anchored_position(
    anchor_x: i32,
    anchor_y: i32,
    win_w: u32,
    win_h: u32,
    mon: &MonitorRect,
) -> (i32, i32) {
    let w = win_w as i32;
    let h = win_h as i32;
    let margin = 10;

    let min_x = mon.work_left + margin;
    let max_x = (mon.work_right - w - margin).max(min_x);
    let raw_x = anchor_x - 24;
    let x = raw_x.clamp(min_x, max_x);

    let min_y = mon.work_top + margin;
    let max_y = (mon.work_bottom - h - margin).max(min_y);
    let mon_mid_y = (mon.top + mon.bottom) / 2;

    let raw_y = if anchor_y <= mon_mid_y {
        anchor_y + 8
    } else {
        anchor_y - h - 8
    };
    let y = raw_y.clamp(min_y, max_y);
    (x, y)
}

pub(super) fn monogram_for(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().filter(|w| !w.is_empty()).collect();
    if words.len() >= 2 {
        let a = words[0].chars().next().unwrap_or('A');
        let b = words[1].chars().next().unwrap_or(' ');
        format!("{}{}", a.to_ascii_uppercase(), b.to_ascii_uppercase())
    } else {
        let mut chars = name.trim().chars();
        let a = chars.next().unwrap_or('A').to_ascii_uppercase();
        if let Some(b) = chars.next() {
            format!("{}{}", a, b.to_ascii_uppercase())
        } else {
            a.to_string()
        }
    }
}

pub(super) fn icon_for_app_name(name: &str, path: &str) -> Option<IconId> {
    let combined = format!(
        "{} {}",
        name.to_ascii_lowercase(),
        path.to_ascii_lowercase()
    );
    if combined.contains("explorer") {
        Some(IconId::Folder)
    } else if combined.contains("terminal")
        || combined.contains("wt.exe")
        || combined.contains("powershell")
        || combined.contains("cmd.exe")
    {
        Some(IconId::Terminal)
    } else if combined.contains("taskmgr") || combined.contains("task manager") {
        Some(IconId::Cpu)
    } else if combined.contains("settings") || combined.contains("control") {
        Some(IconId::Gear)
    } else if combined.contains("chrome")
        || combined.contains("edge")
        || combined.contains("firefox")
        || combined.contains("brave")
        || combined.contains("browser")
    {
        Some(IconId::Globe)
    } else if combined.contains("spotify") || combined.contains("music") {
        Some(IconId::Music)
    } else if combined.contains("paint") || combined.contains("figma") {
        Some(IconId::Palette)
    } else {
        None
    }
}

pub(super) fn build_search_results(
    query: &str,
    pinned_apps: &[PinnedApp],
    indexed_apps: &[IndexedApp],
    files: &[super::files::FileEntry],
    snippet_vault: &[snippets::Snippet],
) -> Vec<SearchEntry> {
    let trimmed = query.trim();
    let q_lower = trimmed.to_ascii_lowercase();
    if q_lower.is_empty() {
        return Vec::new();
    }

    // 0a. Snippet / Prompt Vault mode (`:: <query>`)
    if trimmed.starts_with("::") {
        let matches = snippets::search_snippets(snippet_vault, trimmed);
        let mut out = Vec::with_capacity(matches.len().min(MAX_SEARCH_RESULTS));
        for (idx, snip) in matches.into_iter().take(MAX_SEARCH_RESULTS).enumerate() {
            let title = if snip.trigger.trim().is_empty() {
                snip.title.clone()
            } else {
                format!("{}  ·  {}", snip.trigger.trim(), snip.title)
            };
            let preview = single_line_preview(&snip.content, 64);
            let subtitle = if snip.category.trim().is_empty() {
                preview
            } else if preview.is_empty() {
                snip.category.clone()
            } else {
                format!("{} · {}", snip.category.trim(), preview)
            };
            out.push(SearchEntry {
                title,
                subtitle: if subtitle.is_empty() {
                    None
                } else {
                    Some(subtitle)
                },
                category: SearchCategory::Snippet,
                icon: Some(IconId::Clipboard),
                target: SearchTarget::CopySnippet {
                    title: snip.title.clone(),
                    content: snip.content.clone(),
                },
                score: 60_000 - (idx as i32 * 10),
            });
        }
        return out;
    }

    // 0b. Terminal command mode (`> <cmd>`)
    if let Some(rest) = trimmed.strip_prefix('>') {
        let cmd = rest.trim();
        if !cmd.is_empty() {
            return vec![SearchEntry {
                title: format!("> {cmd}"),
                subtitle: Some("Run in Windows Terminal (PowerShell)".to_string()),
                category: SearchCategory::Terminal,
                icon: Some(IconId::Terminal),
                target: SearchTarget::RunTerminalCommand(cmd.to_string()),
                score: 65_000,
            }];
        }
        return vec![SearchEntry {
            title: "Windows Terminal".to_string(),
            subtitle: Some("Type a command after > (e.g. > git status)".to_string()),
            category: SearchCategory::Terminal,
            icon: Some(IconId::Terminal),
            target: SearchTarget::QuickAction(super::QuickActionId::WindowsTerminal),
            score: 65_000,
        }];
    }

    let mut seen_names: HashSet<String> = HashSet::with_capacity(64);
    let mut out: Vec<SearchEntry> = Vec::with_capacity(32);

    // 1. Built-in Quick Actions
    for spec in ALL_QUICK_ACTIONS {
        let title_lower = spec.title.to_ascii_lowercase();
        let title_score = fuzzy_score(&q_lower, &title_lower);
        let kw_score = fuzzy_score(&q_lower, spec.keywords).map(|sc| sc - 600);
        let best = match (title_score, kw_score) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        if let Some(sc) = best {
            seen_names.insert(title_lower);
            out.push(SearchEntry {
                title: spec.title.to_string(),
                subtitle: None,
                category: SearchCategory::Action,
                icon: Some(spec.icon),
                target: SearchTarget::QuickAction(spec.id),
                score: sc + 350,
            });
        }
    }

    // 2. Pinned Apps
    for app in pinned_apps {
        let name_lower = app.name.to_ascii_lowercase();
        let stem_lower = Path::new(&app.exe_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let name_sc = fuzzy_score(&q_lower, &name_lower);
        let stem_sc = if stem_lower.is_empty() {
            None
        } else {
            fuzzy_score(&q_lower, &stem_lower).map(|sc| sc - 300)
        };
        let best = match (name_sc, stem_sc) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        if let Some(sc) = best {
            seen_names.insert(name_lower);
            out.push(SearchEntry {
                title: app.name.clone(),
                subtitle: None,
                category: SearchCategory::Pinned,
                icon: icon_for_app_name(&app.name, &app.exe_path),
                target: SearchTarget::LaunchPath {
                    path: app.exe_path.clone(),
                },
                score: sc + 200,
            });
        }
    }

    // 3. Indexed Start Menu Shortcuts (.lnk / .url)
    for app in indexed_apps {
        if seen_names.contains(&app.name_lower) {
            continue;
        }
        if let Some(sc) = fuzzy_score(&q_lower, &app.name_lower) {
            out.push(SearchEntry {
                title: app.name.clone(),
                subtitle: None,
                category: SearchCategory::App,
                icon: icon_for_app_name(&app.name, &app.path),
                target: SearchTarget::LaunchPath {
                    path: app.path.clone(),
                },
                score: sc,
            });
        }
    }

    // 4. Files and folders from the user's own folders (name match).
    let is_command = q_lower.starts_with('=') || q_lower.starts_with('?');
    if !is_command {
        for (sc, f) in super::files::search_files(&q_lower, files) {
            let parent = super::files::short_parent(&f.path);
            out.push(SearchEntry {
                title: if parent.is_empty() {
                    f.name.clone()
                } else {
                    format!("{}  ·  {}", f.name, parent)
                },
                subtitle: None,
                category: if f.is_dir {
                    SearchCategory::Folder
                } else {
                    SearchCategory::File
                },
                icon: Some(if f.is_dir {
                    IconId::Folder
                } else {
                    IconId::Note
                }),
                target: SearchTarget::LaunchPath {
                    path: f.path.clone(),
                },
                score: sc,
            });
        }
        if trimmed.chars().count() >= 2 {
            out.push(SearchEntry {
                title: format!("Search files for \"{}\" in Explorer", trimmed),
                subtitle: None,
                category: SearchCategory::Folder,
                icon: Some(IconId::Search),
                target: SearchTarget::LaunchPath {
                    path: super::files::explorer_search_uri(query),
                },
                score: -900_000,
            });
        }
    }

    // 5. Calculator, currency conversion, Windows Settings pages, web search fallback.
    out.extend(smart_entries(query, &q_lower));

    out.sort_by(|a, b| {
        b.score.cmp(&a.score).then_with(|| {
            a.title
                .to_ascii_lowercase()
                .cmp(&b.title.to_ascii_lowercase())
        })
    });
    out.truncate(MAX_SEARCH_RESULTS);
    out
}

fn single_line_preview(content: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut prev_space = true;
    for ch in content.chars() {
        let c = if ch.is_whitespace() { ' ' } else { ch };
        if c == ' ' && prev_space {
            continue;
        }
        if out.chars().count() >= max_chars {
            out.push('…');
            break;
        }
        out.push(c);
        prev_space = c == ' ';
    }
    out.trim_end().to_string()
}

fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    if query.is_empty() || candidate.is_empty() {
        return None;
    }
    let cand_len = candidate.chars().count() as i32;

    if candidate == query {
        return Some(10_000);
    }
    if candidate.starts_with(query) {
        return Some(8_000 - cand_len);
    }

    // Acronym / word-initial match (e.g. "tm" -> "task manager", "vsc" -> "visual studio code")
    let initials: String = candidate
        .split(|c: char| !c.is_alphanumeric())
        .filter_map(|w| w.chars().next())
        .collect();
    if !initials.is_empty() && initials.starts_with(query) {
        return Some(6_500 - cand_len);
    }

    if let Some(byte_pos) = candidate.find(query) {
        let char_pos = candidate[..byte_pos].chars().count() as i32;
        let word_bonus = if byte_pos == 0
            || !candidate[..byte_pos]
                .chars()
                .next_back()
                .map(|c| c.is_alphanumeric())
                .unwrap_or(true)
        {
            450
        } else {
            0
        };
        return Some(5_000 + word_bonus - char_pos * 18 - cand_len);
    }

    // Ordered character subsequence match
    let q_chars: Vec<char> = query.chars().collect();
    let mut qi = 0usize;
    let mut score = 2_400i32;
    let mut prev_match_idx: Option<usize> = None;
    let mut prev_ch: Option<char> = None;

    for (ci, ch) in candidate.chars().enumerate() {
        if qi < q_chars.len() && ch == q_chars[qi] {
            if let Some(prev_i) = prev_match_idx {
                if ci == prev_i + 1 {
                    score += 140;
                } else {
                    score -= ((ci - prev_i) as i32).min(40) * 6;
                }
            } else {
                score -= (ci as i32).min(30) * 5;
            }
            if prev_ch.map(|p| !p.is_alphanumeric()).unwrap_or(true) {
                score += 110;
            }
            prev_match_idx = Some(ci);
            qi += 1;
            if qi == q_chars.len() {
                return Some(score - cand_len);
            }
        }
        prev_ch = Some(ch);
    }

    None
}

pub(super) fn spawn_start_menu_indexer(
    shared_index: Arc<Mutex<Vec<IndexedApp>>>,
    index_ready: Arc<AtomicBool>,
    stop_flag: Arc<AtomicBool>,
) {
    let _ = thread::Builder::new()
        .name("start-menu-indexer".to_string())
        .spawn(move || {
            let apps = collect_start_menu_shortcuts(&stop_flag);
            if stop_flag.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(mut guard) = shared_index.lock() {
                *guard = apps;
                index_ready.store(true, Ordering::Release);
            }
        });
}

fn collect_start_menu_shortcuts(stop_flag: &AtomicBool) -> Vec<IndexedApp> {
    let mut roots: Vec<PathBuf> = Vec::with_capacity(2);
    if let Ok(appdata) = std::env::var("APPDATA") {
        roots.push(
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    if let Ok(program_data) = std::env::var("ProgramData") {
        roots.push(
            PathBuf::from(program_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }

    let mut seen: HashSet<String> = HashSet::with_capacity(256);
    let mut collected: Vec<IndexedApp> = Vec::with_capacity(256);

    for root in roots {
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }
        if root.is_dir() {
            scan_shortcuts_dir(&root, 0, &mut seen, &mut collected, stop_flag);
        }
    }

    // Store / packaged apps (and desktop apps without a Start Menu shortcut).
    if !stop_flag.load(Ordering::Relaxed) {
        let _com = crate::services::ComGuard::init_mta();
        for (name, path) in crate::win32::taskbar_ctrl::enumerate_apps_folder() {
            if !is_useful_apps_folder_entry(&name, &path) {
                continue;
            }
            let name_lower = name.to_ascii_lowercase();
            if seen.insert(name_lower.clone()) {
                collected.push(IndexedApp {
                    name,
                    name_lower,
                    path,
                });
            }
        }
    }

    collected.sort_by(|a, b| {
        a.name_lower
            .cmp(&b.name_lower)
            .then_with(|| a.name.cmp(&b.name))
    });
    collected
}

/// Skip AppsFolder noise: web links, documents, uninstallers and help files.
fn is_useful_apps_folder_entry(name: &str, path: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    let p = path.to_ascii_lowercase();
    if n.is_empty() || n.contains("uninstall") || n.starts_with("readme") {
        return false;
    }
    let target = p.trim_start_matches("shell:appsfolder\\");
    if target.starts_with("http:") || target.starts_with("https:") {
        return false;
    }
    const DOC_EXT: &[&str] = &[
        ".url", ".txt", ".pdf", ".chm", ".htm", ".html", ".rtf", ".md", ".hlp", ".ini", ".log",
    ];
    !DOC_EXT.iter().any(|ext| target.ends_with(ext))
}

fn scan_shortcuts_dir(
    dir: &Path,
    depth: usize,
    seen: &mut HashSet<String>,
    out: &mut Vec<IndexedApp>,
    stop_flag: &AtomicBool,
) {
    if depth > MAX_INDEX_DEPTH || stop_flag.load(Ordering::Relaxed) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        if stop_flag.load(Ordering::Relaxed) {
            return;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            if depth < MAX_INDEX_DEPTH {
                scan_shortcuts_dir(&path, depth + 1, seen, out, stop_flag);
            }
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("lnk") && !ext.eq_ignore_ascii_case("url") {
            continue;
        }
        let Some(stem) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let name_lower = stem.to_ascii_lowercase();
        if seen.insert(name_lower.clone()) {
            out.push(IndexedApp {
                name: stem.to_string(),
                name_lower,
                path: path.to_string_lossy().into_owned(),
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Smart search: inline calculator, Windows Settings deep links, web fallback.
// ---------------------------------------------------------------------------

/// Windows Settings pages reachable by name (title, extra keywords, URI).
const SETTINGS_LINKS: &[(&str, &str, &str)] = &[
    (
        "Bluetooth & devices",
        "bluetooth pair headphones mouse keyboard",
        "ms-settings:bluetooth",
    ),
    (
        "Wi-Fi",
        "wifi wireless network internet",
        "ms-settings:network-wifi",
    ),
    (
        "Network & internet",
        "ethernet network ip proxy",
        "ms-settings:network-status",
    ),
    ("VPN", "vpn tunnel", "ms-settings:network-vpn"),
    (
        "Display",
        "display screen resolution brightness scale hdr monitor",
        "ms-settings:display",
    ),
    (
        "Night light",
        "night light blue warm",
        "ms-settings:nightlight",
    ),
    (
        "Sound",
        "sound audio volume speakers microphone output input",
        "ms-settings:sound",
    ),
    (
        "Notifications",
        "notifications do not disturb focus",
        "ms-settings:notifications",
    ),
    (
        "Power & battery",
        "power battery sleep energy saver",
        "ms-settings:powersleep",
    ),
    (
        "Storage",
        "storage disk space cleanup",
        "ms-settings:storagesense",
    ),
    (
        "Apps & features",
        "apps installed uninstall programs",
        "ms-settings:appsfeatures",
    ),
    (
        "Default apps",
        "default apps browser",
        "ms-settings:defaultapps",
    ),
    (
        "Startup apps",
        "startup autostart boot",
        "ms-settings:startupapps",
    ),
    (
        "Personalization",
        "personalization wallpaper background colors theme",
        "ms-settings:personalization",
    ),
    ("Taskbar settings", "taskbar", "ms-settings:taskbar"),
    (
        "Date & time",
        "date time clock timezone",
        "ms-settings:dateandtime",
    ),
    (
        "Language & region",
        "language region keyboard input",
        "ms-settings:regionlanguage",
    ),
    ("Mouse", "mouse pointer cursor", "ms-settings:mousetouchpad"),
    (
        "Touchpad",
        "touchpad gestures scroll",
        "ms-settings:devices-touchpad",
    ),
    (
        "Printers & scanners",
        "printer scanner print",
        "ms-settings:printers",
    ),
    (
        "Windows Update",
        "update upgrade patch",
        "ms-settings:windowsupdate",
    ),
    (
        "Privacy & security",
        "privacy security permissions camera location",
        "ms-settings:privacy",
    ),
    (
        "Accounts",
        "account user sign-in password",
        "ms-settings:yourinfo",
    ),
    (
        "About this PC",
        "about pc specs system info rename",
        "ms-settings:about",
    ),
    (
        "Gaming",
        "game mode xbox capture",
        "ms-settings:gaming-gamemode",
    ),
];

/// Small recursive-descent evaluator: + - * / % ^, x (times), parentheses,
/// unary minus, decimals with '.' or ','. Returns None for anything else.
pub(super) fn eval_math(input: &str) -> Option<f64> {
    struct P<'a> {
        s: &'a [u8],
        i: usize,
    }
    impl P<'_> {
        fn ws(&mut self) {
            while self.i < self.s.len() && self.s[self.i] == b' ' {
                self.i += 1;
            }
        }
        fn peek(&mut self) -> Option<u8> {
            self.ws();
            self.s.get(self.i).copied()
        }
        fn expr(&mut self) -> Option<f64> {
            let mut v = self.term()?;
            while let Some(c) = self.peek() {
                match c {
                    b'+' => {
                        self.i += 1;
                        v += self.term()?;
                    }
                    b'-' => {
                        self.i += 1;
                        v -= self.term()?;
                    }
                    _ => break,
                }
            }
            Some(v)
        }
        fn term(&mut self) -> Option<f64> {
            let mut v = self.power()?;
            while let Some(c) = self.peek() {
                match c {
                    b'*' | b'x' | b'X' => {
                        self.i += 1;
                        v *= self.power()?;
                    }
                    b'/' | b':' => {
                        self.i += 1;
                        let d = self.power()?;
                        if d == 0.0 {
                            return None;
                        }
                        v /= d;
                    }
                    b'%' => {
                        self.i += 1;
                        let d = self.power()?;
                        if d == 0.0 {
                            return None;
                        }
                        v %= d;
                    }
                    _ => break,
                }
            }
            Some(v)
        }
        fn power(&mut self) -> Option<f64> {
            let base = self.unary()?;
            if self.peek() == Some(b'^') {
                self.i += 1;
                let exp = self.power()?;
                return Some(base.powf(exp));
            }
            Some(base)
        }
        fn unary(&mut self) -> Option<f64> {
            match self.peek()? {
                b'-' => {
                    self.i += 1;
                    Some(-self.unary()?)
                }
                b'+' => {
                    self.i += 1;
                    self.unary()
                }
                b'(' => {
                    self.i += 1;
                    let v = self.expr()?;
                    if self.peek() != Some(b')') {
                        return None;
                    }
                    self.i += 1;
                    Some(v)
                }
                _ => self.number(),
            }
        }
        fn number(&mut self) -> Option<f64> {
            self.ws();
            let start = self.i;
            while self.i < self.s.len()
                && (self.s[self.i].is_ascii_digit() || matches!(self.s[self.i], b'.' | b','))
            {
                self.i += 1;
            }
            if start == self.i {
                return None;
            }
            let txt = std::str::from_utf8(&self.s[start..self.i])
                .ok()?
                .replace(',', ".");
            txt.parse::<f64>().ok()
        }
    }

    let q = input.trim();
    let explicit = q.starts_with('=');
    let body = q.trim_start_matches('=').trim();
    if body.is_empty() {
        return None;
    }
    // Without a leading '=', only treat it as math if it has an operator
    // between digits (so "7zip" or "2048" stay normal searches).
    let has_op = body
        .char_indices()
        .skip(1)
        .any(|(_, c)| matches!(c, '+' | '-' | '*' | '/' | '^' | '%' | 'x' | 'X' | ':'));
    if !explicit
        && (!has_op || !body.starts_with(|c: char| c.is_ascii_digit() || c == '(' || c == '-'))
    {
        return None;
    }
    let mut p = P {
        s: body.as_bytes(),
        i: 0,
    };
    let v = p.expr()?;
    if p.peek().is_some() || !v.is_finite() {
        return None;
    }
    Some(v)
}

/// Human-friendly number: integers without decimals, else up to 10 places.
pub(super) fn format_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v:.10}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Calculator result, currency conversion, matching Windows Settings pages, and
/// a web search fallback (always last).
pub(super) fn smart_entries(query: &str, q_lower: &str) -> Vec<SearchEntry> {
    let mut out = Vec::new();
    if let Some(conv) = currency::try_convert(query) {
        currency::refresh_rates_async();
        let (primary, subtitle) = currency::format_conversion(&conv);
        out.push(SearchEntry {
            title: format!("= {primary}"),
            subtitle: Some(subtitle),
            category: SearchCategory::Currency,
            icon: Some(IconId::Copy),
            target: SearchTarget::CopyCurrency(primary),
            score: 55_000,
        });
    }
    if let Some(v) = eval_math(query) {
        let result = format_number(v);
        out.push(SearchEntry {
            title: format!("= {result}   (Enter copies)"),
            subtitle: None,
            category: SearchCategory::Calc,
            icon: Some(IconId::Copy),
            target: SearchTarget::CopyText(result),
            score: 50_000,
        });
    }
    for (title, keywords, uri) in SETTINGS_LINKS {
        let t = fuzzy_score(q_lower, &title.to_ascii_lowercase());
        let k = fuzzy_score(q_lower, keywords).map(|sc| sc - 600);
        let best = t.max(k);
        if let Some(sc) = best {
            if q_lower.len() >= 2 {
                out.push(SearchEntry {
                    title: (*title).to_string(),
                    subtitle: None,
                    category: SearchCategory::Setting,
                    icon: Some(IconId::Gear),
                    target: SearchTarget::LaunchPath {
                        path: (*uri).to_string(),
                    },
                    score: sc + 150,
                });
            }
        }
    }
    let trimmed = query.trim().trim_start_matches('?').trim();
    if trimmed.chars().count() >= 2 {
        out.push(SearchEntry {
            title: format!("Search the web for \"{trimmed}\""),
            subtitle: None,
            category: SearchCategory::Web,
            icon: Some(IconId::Globe),
            target: SearchTarget::LaunchPath {
                path: format!("https://www.google.com/search?q={}", url_encode(trimmed)),
            },
            // '?' prefix forces web search to the top.
            score: if query.trim_start().starts_with('?') {
                60_000
            } else {
                -1_000_000
            },
        });
    }
    out
}

#[cfg(test)]
mod apps_folder_tests {
    use super::*;

    #[test]
    fn filters_noise_and_lists_store_apps() {
        assert!(is_useful_apps_folder_entry(
            "Calculator",
            "shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"
        ));
        assert!(!is_useful_apps_folder_entry(
            "Uninstall Foo",
            "shell:AppsFolder\\x"
        ));
        assert!(!is_useful_apps_folder_entry(
            "Docs",
            "shell:AppsFolder\\https://x.y"
        ));
        assert!(!is_useful_apps_folder_entry(
            "Read me",
            "shell:AppsFolder\\C:\\a\\readme.txt"
        ));
        let _com = crate::services::ComGuard::init_mta();
        let apps = crate::win32::taskbar_ctrl::enumerate_apps_folder();
        let store = apps.iter().filter(|(_, p)| p.contains('!')).count();
        eprintln!("AppsFolder: {} entries, {} packaged", apps.len(), store);
        assert!(!apps.is_empty());
    }
}

#[cfg(test)]
mod smart_tests {
    use super::*;

    #[test]
    fn calculator() {
        assert_eq!(eval_math("=12*7"), Some(84.0));
        assert_eq!(eval_math("2+3*4"), Some(14.0));
        assert_eq!(eval_math("(2+3)*4"), Some(20.0));
        assert_eq!(eval_math("2^10"), Some(1024.0));
        assert_eq!(eval_math("10/4"), Some(2.5));
        assert_eq!(eval_math("1,5 x 2"), Some(3.0));
        assert_eq!(eval_math("7zip"), None);
        assert_eq!(eval_math("2048"), None);
        assert_eq!(eval_math("=2048"), Some(2048.0));
        assert_eq!(eval_math("1/0"), None);
        assert_eq!(format_number(2.5), "2.5");
        assert_eq!(format_number(84.0), "84");
    }

    #[test]
    fn smart_entries_cover_settings_and_web() {
        let e = smart_entries("bluetooth", "bluetooth");
        assert!(e.iter().any(|x| x.category == SearchCategory::Setting));
        assert!(e.iter().any(|x| x.category == SearchCategory::Web));
        let c = smart_entries("=6*7", "=6*7");
        assert!(matches!(&c[0].target, SearchTarget::CopyText(t) if t == "42"));
        assert_eq!(url_encode("a b&c"), "a+b%26c");
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn search_ranking_prioritizes_exact_prefix_and_actions() {
        let pinned = vec![PinnedApp {
            name: "Terminal".to_string(),
            exe_path: "wt.exe".to_string(),
        }];
        let indexed = vec![
            IndexedApp {
                name: "System Settings Helper".to_string(),
                name_lower: "system settings helper".to_string(),
                path: r"C:\ProgramData\...\System Settings Helper.lnk".to_string(),
            },
            IndexedApp {
                name: "Visual Studio Code".to_string(),
                name_lower: "visual studio code".to_string(),
                path: r"C:\Users\Test\Visual Studio Code.lnk".to_string(),
            },
        ];

        let set_results = build_search_results("set", &pinned, &indexed, &[], &[]);
        assert!(!set_results.is_empty());
        assert_eq!(set_results[0].title, "Settings");
        assert_eq!(set_results[0].category, SearchCategory::Action);

        let vsc_results = build_search_results("vsc", &pinned, &indexed, &[], &[]);
        assert_eq!(vsc_results[0].title, "Visual Studio Code");
        // The web-search fallback is always present and always last.
        assert_eq!(
            vsc_results.last().map(|r| r.category),
            Some(SearchCategory::Web)
        );

        let term_results = build_search_results("term", &pinned, &indexed, &[], &[]);
        assert!(term_results.iter().any(|r| r.title == "Terminal"));
    }

    #[test]
    fn smart_search_supports_currency_terminal_and_snippets() {
        let snips = snippets::default_snippets();

        let fx = build_search_results("100 usd in mdl", &[], &[], &[], &snips);
        assert!(!fx.is_empty());
        assert_eq!(fx[0].category, SearchCategory::Currency);
        assert!(fx[0].title.contains("MDL"));
        assert!(fx[0].subtitle.as_deref().unwrap_or("").contains("100 USD"));
        assert!(matches!(&fx[0].target, SearchTarget::CopyCurrency(v) if v.contains("MDL")));

        let fx_sym = build_search_results("$25 in mdl", &[], &[], &[], &snips);
        assert_eq!(fx_sym[0].category, SearchCategory::Currency);

        let fx_ron = build_search_results("50 eur to ron", &[], &[], &[], &snips);
        assert_eq!(fx_ron[0].category, SearchCategory::Currency);

        let term = build_search_results("> git status", &[], &[], &[], &snips);
        assert_eq!(term.len(), 1);
        assert_eq!(term[0].category, SearchCategory::Terminal);
        assert!(
            matches!(&term[0].target, SearchTarget::RunTerminalCommand(c) if c == "git status")
        );

        let bare_term = build_search_results(">", &[], &[], &[], &snips);
        assert_eq!(bare_term.len(), 1);
        assert_eq!(bare_term[0].category, SearchCategory::Terminal);

        let vault_all = build_search_results("::", &[], &[], &[], &snips);
        assert_eq!(vault_all.len(), snips.len());
        assert!(vault_all
            .iter()
            .all(|e| e.category == SearchCategory::Snippet));

        let vault_rev = build_search_results(":: review", &[], &[], &[], &snips);
        assert!(!vault_rev.is_empty());
        assert_eq!(vault_rev[0].category, SearchCategory::Snippet);
        assert!(matches!(
            &vault_rev[0].target,
            SearchTarget::CopySnippet { title, content }
            if title == "Code Review" && !content.is_empty()
        ));
    }

    #[test]
    fn dpi_scale_clamps_and_falls_back_to_96() {
        assert!((scale_from_dpi(0) - 1.0).abs() < 1e-6);
        assert!((scale_from_dpi(96) - 1.0).abs() < 1e-6);
        assert!((scale_from_dpi(120) - 1.25).abs() < 1e-6);
        assert!((scale_from_dpi(144) - 1.5).abs() < 1e-6);
        assert!((scale_from_dpi(192) - 2.0).abs() < 1e-6);
        assert!((scale_from_dpi(300) - MAX_DPI_SCALE).abs() < 1e-6);
        assert!((scale_from_dpi(48) - MIN_DPI_SCALE).abs() < 1e-6);
    }

    #[test]
    fn anchored_position_clamps_to_monitor_work_area() {
        let mon = MonitorRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
            work_left: 0,
            work_top: 44,
            work_right: 1920,
            work_bottom: 1080,
            is_primary: true,
            dpi: 96,
        };
        let (x_top, y_top) = compute_anchored_position(12, 44, 404, 464, &mon);
        assert!(x_top >= mon.work_left + 10);
        assert!(y_top >= mon.work_top + 8);
        assert!(x_top + 404 <= mon.work_right - 10);
        assert!(y_top + 464 <= mon.work_bottom - 10);

        let (x_bot, y_bot) = compute_anchored_position(1900, 1030, 404, 464, &mon);
        assert!(x_bot + 404 <= mon.work_right - 10);
        assert!(y_bot + 464 <= mon.work_bottom - 10);
        assert!(y_bot >= mon.work_top + 10);
    }

    #[test]
    fn monogram_extracts_initials() {
        assert_eq!(monogram_for("Visual Studio Code"), "VS");
        assert_eq!(monogram_for("Notepad"), "NO");
        assert_eq!(monogram_for("X"), "X");
    }
}
