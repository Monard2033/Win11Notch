//! Read an app's Jump List (the native taskbar's right-click menu) from
//! `%APPDATA%\Microsoft\Windows\Recent\CustomDestinations\*.customDestinations-ms`.
//!
//! The native taskbar is disabled while NotchMonard replaces it, so it cannot
//! show jump lists itself; these files hold what an app published through
//! `ICustomDestinationList`: its Tasks ("New window", "New private window")
//! and custom categories (Brave/Chrome "Recently closed", "Most visited").
//!
//! File layout (version 2): header `u32 version, u32 category_count, u32`;
//! per category a `u32` type — 0 = custom (`u16` name length, UTF-16 name,
//! `u32` entry count, entries), 1 = known Frequent/Recent (`u32` id, no
//! entries), 2 = Tasks (`u32` entry count, entries) — and a `0xBABFFBAB`
//! footer. Each entry is a 16-byte CLSID followed by that object's
//! `IPersistStream` data (a shell link or shell item), so the objects
//! themselves are loaded through COM and the stream position says where the
//! next entry starts.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::{Interface, GUID, PCWSTR, PWSTR};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile, IPersistStream,
    IStream, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ, STREAM_SEEK_CUR,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PROPERTYKEY};
use windows::Win32::UI::Shell::{
    IShellItem, IShellLinkW, SHCreateMemStream, SHLoadIndirectString, ShellExecuteW, ShellLink,
    SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const FOOTER: u32 = 0xBABF_FBAB;
const MAX_ITEMS_PER_CATEGORY: usize = 10;
const RESUME_CACHE_TTL: Duration = Duration::from_secs(30);
const RESUME_CACHE_CAP: usize = 16;
const MAX_RECENT_FOLDERS: usize = 3;
const MAX_RECENT_LNK_SCAN: usize = 80;
const MAX_JUMP_ITEMS_PER_APP: usize = 3;

const KNOWN_RESUME_APPS: &[(&str, &str)] = &[
    ("brave.exe", "Brave"),
    ("chrome.exe", "Chrome"),
    ("msedge.exe", "Edge"),
    ("code.exe", "VS Code"),
    ("cursor.exe", "Cursor"),
];

static RESUME_CACHE: OnceLock<Mutex<Option<(Instant, Vec<ResumeItem>)>>> = OnceLock::new();

const PKEY_TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
    pid: 2,
};
const PKEY_APPUSERMODEL_IS_DEST_LIST_SEPARATOR: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 6,
};

/// One jump list entry.
#[derive(Debug, Clone)]
pub struct JumpItem {
    pub title: String,
    pub path: String,
    pub args: String,
    pub workdir: String,
}

/// A titled group of entries ("Tasks", "Recently closed", ...).
#[derive(Debug, Clone)]
pub struct JumpCategory {
    pub name: String,
    pub items: Vec<JumpItem>,
}

/// One entry for the Start Menu's "Continuă de unde ai rămas" (Continue where
/// you left off) section — either a recently opened Explorer folder or a recent
/// app Jump List item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeItem {
    pub title: String,
    pub subtitle: String,
    pub path: String,
    pub args: String,
    pub workdir: String,
    pub is_folder: bool,
}

impl JumpItem {
    /// Run the entry the way the shell would.
    pub fn launch(&self) {
        launch_shell_open(&self.path, &self.args, &self.workdir);
    }
}

impl ResumeItem {
    /// Launch this resume entry (folder, recent browser tab, workspace, etc.)
    /// via the Windows shell.
    pub fn launch(&self) {
        let path = self.path.trim();
        if path.is_empty() {
            return;
        }
        launch_shell_open(path, &self.args, &self.workdir);
    }
}

fn launch_shell_open(path: &str, args: &str, workdir: &str) {
    let file: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let args_w: Vec<u16> = args.encode_utf16().chain(std::iter::once(0)).collect();
    let dir_w: Vec<u16> = workdir.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = ShellExecuteW(
            None,
            windows::core::w!("open"),
            PCWSTR(file.as_ptr()),
            if args.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(args_w.as_ptr())
            },
            if workdir.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(dir_w.as_ptr())
            },
            SW_SHOWNORMAL,
        );
    }
}

fn recent_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(Path::new(&appdata).join(r"Microsoft\Windows\Recent"))
}

fn custom_destinations_dir() -> Option<PathBuf> {
    Some(recent_dir()?.join("CustomDestinations"))
}

fn file_name_lower(p: &str) -> String {
    Path::new(p.trim_matches('"'))
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// Jump list categories published by the app whose executable is `exe_path`.
/// The file is picked by which one's entries launch that executable (the
/// file name is a hash of the app's AppUserModelID, which desktop apps often
/// leave implicit).
pub fn jump_list_for_exe(exe_path: &str) -> Vec<JumpCategory> {
    let exe_name = file_name_lower(exe_path);
    if exe_name.is_empty() {
        return Vec::new();
    }
    let Some(dir) = custom_destinations_dir() else {
        return Vec::new();
    };
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let _com = ComGuard::new();
    let mut best: Option<(usize, std::time::SystemTime, Vec<JumpCategory>)> = None;
    for entry in read.flatten() {
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("customDestinations-ms"))
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let cats = parse(&bytes);
        let hits = cats
            .iter()
            .flat_map(|c| c.items.iter())
            .filter(|i| file_name_lower(&i.path) == exe_name)
            .count();
        if hits == 0 {
            continue;
        }
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        let better = match &best {
            None => true,
            Some((h, t, _)) => hits > *h || (hits == *h && mtime > *t),
        };
        if better {
            best = Some((hits, mtime, cats));
        }
    }
    best.map(|(_, _, c)| c).unwrap_or_default()
}

/// Collect recently opened Explorer folders and recent app Jump List items
/// (browsers and editors) for the Start Menu's "Continuă de unde ai rămas"
/// section. Cached in memory for 30 seconds so Start Menu opens instantaneously.
pub fn recent_resume_items(max_items: usize) -> Vec<ResumeItem> {
    if max_items == 0 {
        return Vec::new();
    }
    let cache = RESUME_CACHE.get_or_init(|| Mutex::new(None));
    {
        let guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((fetched_at, items)) = guard.as_ref() {
            if fetched_at.elapsed() < RESUME_CACHE_TTL
                && (max_items <= RESUME_CACHE_CAP || items.len() >= max_items)
            {
                return items.iter().take(max_items).cloned().collect();
            }
        }
    }

    let collect_cap = max_items.max(RESUME_CACHE_CAP);
    let fresh = collect_resume_items(collect_cap);

    {
        let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some((Instant::now(), fresh.clone()));
    }

    fresh.into_iter().take(max_items).collect()
}

/// Pure helper that removes empty or duplicate resume entries while preserving
/// priority order and capping the result to `max_items`.
pub fn dedupe_resume_items(items: Vec<ResumeItem>, max_items: usize) -> Vec<ResumeItem> {
    if max_items == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(max_items.min(items.len()));
    let mut seen_target: HashSet<(String, String)> = HashSet::new();
    let mut seen_title: HashSet<(String, String)> = HashSet::new();

    for item in items {
        if out.len() >= max_items {
            break;
        }
        let title_trimmed = item.title.trim();
        let path_trimmed = item.path.trim();
        if title_trimmed.is_empty() || path_trimmed.is_empty() {
            continue;
        }
        let norm_path = normalize_dedupe_path(path_trimmed);
        if norm_path.is_empty() {
            continue;
        }
        let norm_args = item.args.trim().to_lowercase();
        let norm_title = title_trimmed.to_lowercase();

        if !seen_target.insert((norm_path.clone(), norm_args)) {
            continue;
        }
        if !seen_title.insert((norm_path, norm_title)) {
            continue;
        }
        out.push(item);
    }
    out
}

fn collect_resume_items(max_items: usize) -> Vec<ResumeItem> {
    let _com = ComGuard::new();
    let mut combined = collect_recent_folders(MAX_RECENT_FOLDERS);
    let remaining = max_items.saturating_sub(combined.len());
    if remaining > 0 {
        combined.extend(collect_custom_destination_resume_items(max_items));
    }
    dedupe_resume_items(combined, max_items)
}

fn collect_recent_folders(max_folders: usize) -> Vec<ResumeItem> {
    if max_folders == 0 {
        return Vec::new();
    }
    let Some(dir) = recent_dir() else {
        return Vec::new();
    };
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut lnk_files: Vec<(PathBuf, SystemTime)> = read
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
            {
                return None;
            }
            let meta = entry.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
            Some((path, mtime))
        })
        .collect();

    lnk_files.sort_by(|a, b| b.1.cmp(&a.1));

    let temp_dirs = env_temp_dirs();
    let mut folders = Vec::with_capacity(max_folders);
    let mut seen_paths: HashSet<String> = HashSet::new();

    for (lnk_path, _) in lnk_files.into_iter().take(MAX_RECENT_LNK_SCAN) {
        if folders.len() >= max_folders {
            break;
        }
        let Some(raw_target) = resolve_lnk_target(&lnk_path) else {
            continue;
        };
        let target = clean_local_path(&raw_target);
        if target.is_empty() || !is_local_drive_path(&target) {
            continue;
        }
        if is_excluded_folder_with_temps(&target, &temp_dirs) {
            continue;
        }
        let norm = normalize_dedupe_path(&target);
        if seen_paths.contains(&norm) {
            continue;
        }
        if !std::fs::metadata(&target).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let (title, subtitle) = folder_title_and_subtitle(Path::new(&target));
        if title.is_empty() {
            continue;
        }
        seen_paths.insert(norm);
        folders.push(ResumeItem {
            title,
            subtitle,
            path: target,
            args: String::new(),
            workdir: String::new(),
            is_folder: true,
        });
    }

    folders
}

fn resolve_lnk_target(lnk_path: &Path) -> Option<String> {
    let wide: Vec<u16> = lnk_path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let pf: IPersistFile = link.cast().ok()?;
        pf.Load(PCWSTR(wide.as_ptr()), STGM_READ).ok()?;
        let mut target = [0u16; 1024];
        link.GetPath(&mut target, std::ptr::null_mut(), 0).ok()?;
        let s = wide_to_string(&target);
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

fn collect_custom_destination_resume_items(max_items: usize) -> Vec<ResumeItem> {
    let Some(dir) = custom_destinations_dir() else {
        return Vec::new();
    };
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };

    // Best Jump List file per known app index: (exe_hits, mtime, categories).
    let mut best_per_app: Vec<Option<(usize, SystemTime, Vec<JumpCategory>)>> =
        vec![None; KNOWN_RESUME_APPS.len()];

    for entry in read.flatten() {
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("customDestinations-ms"))
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let cats = parse(&bytes);
        if cats.is_empty() {
            continue;
        }

        // Identify which known browser/editor owns this file.
        let mut best_match: Option<(usize, usize)> = None;
        for (idx, (exe_name, _)) in KNOWN_RESUME_APPS.iter().enumerate() {
            let hits = cats
                .iter()
                .flat_map(|c| c.items.iter())
                .filter(|i| file_name_lower(&i.path) == *exe_name)
                .count();
            if hits > 0 && best_match.is_none_or(|(_, prev_hits)| hits > prev_hits) {
                best_match = Some((idx, hits));
            }
        }
        let Some((app_idx, hits)) = best_match else {
            continue;
        };

        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(UNIX_EPOCH);
        let better = match &best_per_app[app_idx] {
            None => true,
            Some((prev_hits, prev_mtime, _)) => {
                hits > *prev_hits || (hits == *prev_hits && mtime > *prev_mtime)
            }
        };
        if better {
            best_per_app[app_idx] = Some((hits, mtime, cats));
        }
    }

    let temp_dirs = env_temp_dirs();
    let mut per_app_lists: Vec<(SystemTime, Vec<ResumeItem>)> = Vec::new();

    for (app_idx, slot) in best_per_app.into_iter().enumerate() {
        let Some((_, mtime, cats)) = slot else {
            continue;
        };
        let app_label = KNOWN_RESUME_APPS[app_idx].1;
        let items = extract_app_resume_items(app_label, cats, &temp_dirs);
        if !items.is_empty() {
            per_app_lists.push((mtime, items));
        }
    }

    // Most recently updated browser/editor first.
    per_app_lists.sort_by(|a, b| b.0.cmp(&a.0));

    // Round-robin across apps so one app's Jump List doesn't crowd out the rest.
    let mut interleaved = Vec::with_capacity(max_items);
    for rank in 0..MAX_JUMP_ITEMS_PER_APP {
        for (_, items) in &per_app_lists {
            if let Some(item) = items.get(rank) {
                interleaved.push(item.clone());
                if interleaved.len() >= max_items * 2 {
                    return interleaved;
                }
            }
        }
    }
    interleaved
}

fn extract_app_resume_items(
    app_label: &str,
    cats: Vec<JumpCategory>,
    temp_dirs: &[String],
) -> Vec<ResumeItem> {
    let mut ranked: Vec<(u8, JumpCategory)> = cats
        .into_iter()
        .filter(|cat| !is_tasks_category(&cat.name))
        .map(|cat| (category_priority(&cat.name), cat))
        .collect();
    ranked.sort_by_key(|(prio, _)| *prio);

    let mut out = Vec::new();
    for (_, cat) in ranked {
        let cat_name = cat.name.trim();
        let subtitle = if cat_name.is_empty() {
            app_label.to_string()
        } else {
            format!("{app_label} · {cat_name}")
        };
        for item in cat.items {
            let title = item.title.trim();
            let raw_path = item.path.trim();
            if title.is_empty() || raw_path.is_empty() || is_generic_task_title(title) {
                continue;
            }
            let cleaned_path = clean_local_path(raw_path);
            if !is_valid_resume_target(&cleaned_path) {
                continue;
            }
            let is_local = is_local_drive_path(&cleaned_path);
            let is_dir = item.args.trim().is_empty()
                && is_local
                && std::fs::metadata(&cleaned_path).is_ok_and(|m| m.is_dir());
            if is_dir && is_excluded_folder_with_temps(&cleaned_path, temp_dirs) {
                continue;
            }
            out.push(ResumeItem {
                title: title.to_string(),
                subtitle: subtitle.clone(),
                path: cleaned_path,
                args: item.args.trim().to_string(),
                workdir: item.workdir.trim().to_string(),
                is_folder: is_dir,
            });
        }
    }

    dedupe_resume_items(out, MAX_JUMP_ITEMS_PER_APP)
}

fn is_tasks_category(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    lower == "tasks" || lower == "sarcini" || lower == "profile" || lower == "profiles"
}

fn category_priority(name: &str) -> u8 {
    let lower = name.trim().to_lowercase();
    if lower.contains("recent")
        || lower.contains("closed")
        || lower.contains("închis")
        || lower.contains("workspace")
        || lower.contains("project")
        || lower.contains("proiect")
    {
        0
    } else {
        1
    }
}

fn is_generic_task_title(title: &str) -> bool {
    let lower = title.trim().to_lowercase();
    matches!(
        lower.as_str(),
        "new window"
            | "new private window"
            | "new incognito window"
            | "new inprivate window"
            | "new tab"
            | "new profile"
            | "open new window"
            | "fereastră nouă"
            | "fereastra noua"
            | "filă nouă"
            | "fila noua"
    )
}

fn clean_local_path(raw: &str) -> String {
    let mut s = raw.trim().trim_matches('"').to_string();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        if is_local_drive_path(stripped) {
            s = stripped.to_string();
        }
    }
    // Trim redundant trailing backslashes except for drive roots like `C:\`.
    while s.len() > 3 && (s.ends_with('\\') || s.ends_with('/')) {
        s.pop();
    }
    s
}

fn is_local_drive_path(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

fn is_valid_resume_target(path: &str) -> bool {
    if path.is_empty() || path.starts_with(r"\\") {
        return false;
    }
    if is_local_drive_path(path) {
        return Path::new(path).exists();
    }
    true
}

fn normalize_dedupe_path(path: &str) -> String {
    let mut s = clean_local_path(path).replace('/', "\\").to_lowercase();
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

fn env_temp_dirs() -> Vec<String> {
    ["TEMP", "TMP"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|v| normalize_dedupe_path(&v.to_string_lossy()))
        .filter(|s| !s.is_empty())
        .collect()
}

fn is_excluded_folder_with_temps(path: &str, temp_dirs: &[String]) -> bool {
    let norm = normalize_dedupe_path(path);
    if norm.is_empty() || norm.starts_with(r"\\") {
        return true;
    }
    const EXCLUDED_SUBSTRINGS: &[&str] = &[
        r"\$recycle.bin",
        r"\recycler",
        r"\appdata\",
        r"\programdata\",
        r"\windows\temp",
        r"\windows\prefetch",
        r"\windows\winsxs",
        r"\windows\system32",
        r"\windows\syswow64",
        r"\system volume information",
        r"\temp\",
        r"\tmp\",
    ];
    if EXCLUDED_SUBSTRINGS.iter().any(|pat| norm.contains(pat)) {
        return true;
    }
    if norm.ends_with(r"\appdata")
        || norm.ends_with(r"\programdata")
        || norm.ends_with(r"\temp")
        || norm.ends_with(r"\tmp")
    {
        return true;
    }
    for temp in temp_dirs {
        if norm == *temp || norm.starts_with(&format!(r"{temp}\")) {
            return true;
        }
    }
    false
}

fn folder_title_and_subtitle(path: &Path) -> (String, String) {
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        let root = path.to_string_lossy().into_owned();
        return (root, "Folder".to_string());
    };
    let subtitle = match path.parent() {
        Some(parent) => {
            let parent_label = parent
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| parent.to_string_lossy().trim_end_matches('\\').to_string());
            if parent_label.is_empty() {
                "Folder".to_string()
            } else {
                format!("Folder · {parent_label}")
            }
        }
        None => "Folder".to_string(),
    };
    (name, subtitle)
}

struct ComGuard(bool);
impl ComGuard {
    fn new() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn u16(&mut self) -> Option<u16> {
        let b = self.data.get(self.pos..self.pos + 2)?;
        self.pos += 2;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        let b = self.data.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn utf16(&mut self, chars: usize) -> Option<String> {
        let b = self.data.get(self.pos..self.pos + chars * 2)?;
        self.pos += chars * 2;
        let w: Vec<u16> = b
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        Some(String::from_utf16_lossy(&w))
    }
    fn guid(&mut self) -> Option<GUID> {
        let b = self.data.get(self.pos..self.pos + 16)?;
        self.pos += 16;
        let d1 = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let d2 = u16::from_le_bytes([b[4], b[5]]);
        let d3 = u16::from_le_bytes([b[6], b[7]]);
        let mut d4 = [0u8; 8];
        d4.copy_from_slice(&b[8..16]);
        Some(GUID::from_values(d1, d2, d3, d4))
    }
}

/// Parse a `.customDestinations-ms` file. Stops at the first malformed part
/// and returns what was read up to there.
pub fn parse(data: &[u8]) -> Vec<JumpCategory> {
    let mut out = Vec::new();
    let mut r = Reader { data, pos: 0 };
    let (Some(_version), Some(count), Some(_)) = (r.u32(), r.u32(), r.u32()) else {
        return out;
    };
    for _ in 0..count.min(64) {
        let Some(kind) = r.u32() else { break };
        let (name, entries) = match kind {
            0 => {
                let Some(len) = r.u16() else { break };
                let Some(name) = r.utf16(len as usize) else {
                    break;
                };
                let Some(n) = r.u32() else { break };
                (name, n)
            }
            1 => {
                // Known category (Frequent / Recent): content lives elsewhere.
                if r.u32().is_none() {
                    break;
                }
                if r.u32() != Some(FOOTER) {
                    break;
                }
                continue;
            }
            2 => {
                let Some(n) = r.u32() else { break };
                ("Tasks".to_string(), n)
            }
            _ => break,
        };
        let mut items = Vec::new();
        let mut ok = true;
        for _ in 0..entries.min(256) {
            match read_entry(&mut r) {
                Some(Some(item)) => {
                    if items.len() < MAX_ITEMS_PER_CATEGORY {
                        items.push(item);
                    }
                }
                Some(None) => {} // separator / unusable entry
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !items.is_empty() {
            out.push(JumpCategory { name, items });
        }
        if !ok || r.u32() != Some(FOOTER) {
            break;
        }
    }
    out
}

/// `None` = cannot continue parsing; `Some(None)` = entry skipped.
fn read_entry(r: &mut Reader<'_>) -> Option<Option<JumpItem>> {
    let clsid = r.guid()?;
    let rest = r.data.get(r.pos..)?;
    unsafe {
        let stream: IStream = SHCreateMemStream(Some(rest))?;
        let obj: IPersistStream = CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER).ok()?;
        obj.Load(&stream).ok()?;
        let mut consumed = 0u64;
        stream.Seek(0, STREAM_SEEK_CUR, Some(&mut consumed)).ok()?;
        if consumed == 0 {
            return None;
        }
        r.pos += consumed as usize;
        Some(describe(&obj))
    }
}

unsafe fn describe(obj: &IPersistStream) -> Option<JumpItem> {
    if let Ok(store) = obj.cast::<IPropertyStore>() {
        if prop_string(&store, &PKEY_APPUSERMODEL_IS_DEST_LIST_SEPARATOR)
            .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "-1" || v == "1")
        {
            return None;
        }
    }
    if let Ok(link) = obj.cast::<IShellLinkW>() {
        let mut path = [0u16; 1024];
        let _ = link.GetPath(&mut path, std::ptr::null_mut(), 0);
        let mut args = [0u16; 2048];
        let _ = link.GetArguments(&mut args);
        let mut dir = [0u16; 1024];
        let _ = link.GetWorkingDirectory(&mut dir);
        let path = wide_to_string(&path);
        let args = wide_to_string(&args);
        let mut title = obj
            .cast::<IPropertyStore>()
            .ok()
            .and_then(|s| prop_string(&s, &PKEY_TITLE))
            .unwrap_or_default();
        if title.is_empty() {
            let mut desc = [0u16; 512];
            let _ = link.GetDescription(&mut desc);
            title = wide_to_string(&desc);
        }
        let title = resolve_indirect(&title);
        let title = if title.is_empty() {
            Path::new(&path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            title
        };
        if path.is_empty() && args.is_empty() {
            return None;
        }
        return Some(JumpItem {
            title,
            path,
            args,
            workdir: wide_to_string(&dir),
        });
    }
    if let Ok(item) = obj.cast::<IShellItem>() {
        let path = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()
            .map(|p| take_pwstr(p))
            .unwrap_or_default();
        let title = item
            .GetDisplayName(SIGDN_NORMALDISPLAY)
            .ok()
            .map(|p| take_pwstr(p))
            .unwrap_or_default();
        if path.is_empty() {
            return None;
        }
        return Some(JumpItem {
            title,
            path,
            args: String::new(),
            workdir: String::new(),
        });
    }
    None
}

unsafe fn prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    let mut v = store.GetValue(key).ok()?;
    let s = PropVariantToStringAlloc(&v).ok().map(|p| take_pwstr(p));
    let _ = PropVariantClear(&mut v);
    s.filter(|s| !s.is_empty())
}

unsafe fn take_pwstr(p: PWSTR) -> String {
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
    s
}

fn wide_to_string(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// Resolve `@C:\path\file.dll,-123` / `ms-resource:` titles to their text.
fn resolve_indirect(s: &str) -> String {
    if !s.starts_with('@') {
        return s.to_string();
    }
    let src: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    let mut out = [0u16; 512];
    unsafe {
        if SHLoadIndirectString(PCWSTR(src.as_ptr()), &mut out, None).is_ok() {
            return wide_to_string(&out);
        }
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_garbage() {
        assert!(parse(&[]).is_empty());
        assert!(parse(&[2, 0, 0, 0, 1, 0, 0, 0]).is_empty());
    }

    fn sample_item(title: &str, path: &str, args: &str, is_folder: bool) -> ResumeItem {
        ResumeItem {
            title: title.to_string(),
            subtitle: if is_folder {
                "Folder · Work".to_string()
            } else {
                "Brave · Recently closed".to_string()
            },
            path: path.to_string(),
            args: args.to_string(),
            workdir: String::new(),
            is_folder,
        }
    }

    #[test]
    fn dedupe_resume_items_removes_case_and_slash_duplicates() {
        let items = vec![
            sample_item(
                "NotchMonard",
                r"C:\Users\Monard\Documents\NotchMonard\",
                "",
                true,
            ),
            sample_item(
                "NotchMonard",
                "c:/users/monard/documents/notchmonard",
                "",
                true,
            ),
            sample_item(
                "NotchMonard",
                r#""C:\Users\Monard\Documents\NotchMonard""#,
                "",
                true,
            ),
            sample_item("Downloads", r"C:\Users\Monard\Downloads", "", true),
        ];
        let deduped = dedupe_resume_items(items, 10);
        assert_eq!(deduped.len(), 2);
        assert_eq!(deduped[0].title, "NotchMonard");
        assert_eq!(deduped[1].title, "Downloads");
    }

    #[test]
    fn dedupe_resume_items_handles_app_titles_and_distinct_folders() {
        let items = vec![
            // Same browser tab listed in both Recently closed and Most visited
            sample_item(
                "GitHub",
                r"C:\Program Files\Brave\brave.exe",
                "https://github.com/?a=1",
                false,
            ),
            sample_item(
                "github",
                r"c:\program files\brave\brave.exe",
                "https://github.com/",
                false,
            ),
            // Different tab on the same browser executable is kept
            sample_item(
                "Rust Docs",
                r"C:\Program Files\Brave\brave.exe",
                "https://doc.rust-lang.org",
                false,
            ),
            // Two distinct folders that happen to share the same basename are both kept
            sample_item("src", r"C:\Work\Alpha\src", "", true),
            sample_item("src", r"D:\Work\Beta\src", "", true),
        ];
        let deduped = dedupe_resume_items(items, 10);
        assert_eq!(deduped.len(), 4);
        assert_eq!(deduped[0].title, "GitHub");
        assert_eq!(deduped[1].title, "Rust Docs");
        assert_eq!(deduped[2].path, r"C:\Work\Alpha\src");
        assert_eq!(deduped[3].path, r"D:\Work\Beta\src");
    }

    #[test]
    fn dedupe_resume_items_skips_empty_and_respects_max_items() {
        let items = vec![
            sample_item("", r"C:\Users\Monard\Docs", "", true),
            sample_item("NoPath", "   ", "", true),
            sample_item("One", r"C:\One", "", true),
            sample_item("Two", r"C:\Two", "", true),
            sample_item("Three", r"C:\Three", "", true),
        ];
        assert!(dedupe_resume_items(items.clone(), 0).is_empty());
        let deduped = dedupe_resume_items(items, 2);
        assert_eq!(deduped.len(), 2);
        assert_eq!(deduped[0].title, "One");
        assert_eq!(deduped[1].title, "Two");
    }

    #[test]
    fn excluded_folder_filters_system_noise() {
        let temps = vec![r"d:\customtemp".to_string()];
        assert!(is_excluded_folder_with_temps(
            r"C:\$Recycle.Bin\S-1-5-21",
            &temps
        ));
        assert!(is_excluded_folder_with_temps(
            r"C:\Users\Monard\AppData\Local\Temp",
            &temps
        ));
        assert!(is_excluded_folder_with_temps(
            r"C:\Users\Monard\AppData\Roaming\Microsoft",
            &temps
        ));
        assert!(is_excluded_folder_with_temps(r"C:\Windows\Temp", &temps));
        assert!(is_excluded_folder_with_temps(r"D:\CustomTemp\sub", &temps));
        assert!(is_excluded_folder_with_temps(
            r"\\server\share\docs",
            &temps
        ));
        assert!(!is_excluded_folder_with_temps(
            r"C:\Users\Monard\Documents\NotchMonard",
            &temps
        ));
        assert!(!is_excluded_folder_with_temps(r"D:\Projects\Rust", &temps));
    }

    #[test]
    fn folder_title_and_subtitle_formats_parent() {
        assert_eq!(
            folder_title_and_subtitle(Path::new(r"C:\Users\Monard\Documents\NotchMonard")),
            ("NotchMonard".to_string(), "Folder · Documents".to_string())
        );
        assert_eq!(
            folder_title_and_subtitle(Path::new(r"C:\Projects")),
            ("Projects".to_string(), "Folder · C:".to_string())
        );
        assert_eq!(
            folder_title_and_subtitle(Path::new(r"C:\")),
            (r"C:\".to_string(), "Folder".to_string())
        );
    }

    /// Prints the jump list Windows keeps for an installed browser.
    #[test]
    #[ignore]
    fn live_jump_list() {
        for exe in [
            r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Users\Monard\AppData\Roaming\Telegram Desktop\Telegram.exe",
        ] {
            let cats = jump_list_for_exe(exe);
            eprintln!("== {exe}");
            for c in &cats {
                eprintln!("  [{}]", c.name);
                for i in &c.items {
                    eprintln!("    {} | {} {}", i.title, i.path, i.args);
                }
            }
        }
    }
}
