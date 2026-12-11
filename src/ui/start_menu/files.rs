//! Lightweight background file index for Start search.
//!
//! Indexes names (not contents) of files and folders in the user's own
//! folders (Desktop, Documents, Downloads, Pictures, Videos, Music, OneDrive).
//! Built off the UI thread, typically well under a second, and refreshed when
//! the menu opens and the index is older than [`REFRESH_AFTER`].

use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

const MAX_ENTRIES: usize = 60_000;
const MAX_DEPTH: usize = 7;
pub(super) const REFRESH_AFTER: Duration = Duration::from_secs(10 * 60);
pub(super) const MAX_FILE_RESULTS: usize = 8;

const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

#[derive(Debug, Clone)]
pub(super) struct FileEntry {
    pub(super) name: String,
    pub(super) name_lower: String,
    pub(super) path: String,
    pub(super) is_dir: bool,
    /// Last-modified time, seconds since the Unix epoch.
    pub(super) modified: i64,
}

/// Finished index handed from the worker thread to the Start menu.
pub(super) type SharedFileIndex = Arc<Mutex<Option<Arc<Vec<FileEntry>>>>>;

fn index_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(home) = std::env::var("USERPROFILE") {
        let home = PathBuf::from(home);
        for sub in ["Desktop", "Documents", "Downloads", "Pictures", "Videos", "Music"] {
            roots.push(home.join(sub));
        }
    }
    for var in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Ok(od) = std::env::var(var) {
            let od = PathBuf::from(od);
            for sub in ["Desktop", "Documents", "Pictures"] {
                roots.push(od.join(sub));
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    roots
        .into_iter()
        .filter(|p| p.is_dir())
        .filter(|p| seen.insert(p.to_string_lossy().to_ascii_lowercase()))
        .collect()
}

/// Folders that are huge and never what a person searches Start for.
fn skip_dir(name_lower: &str) -> bool {
    name_lower.starts_with('.')
        || name_lower.starts_with('$')
        || matches!(
            name_lower,
            "node_modules"
                | "target"
                | "__pycache__"
                | "venv"
                | "site-packages"
                | "obj"
                | "packages"
                | "bower_components"
                | "my music"
                | "my pictures"
                | "my videos"
        )
}

pub(super) fn build_index(stop: &AtomicBool) -> Vec<FileEntry> {
    let mut out = Vec::with_capacity(8192);
    let mut stack: Vec<(PathBuf, usize)> = index_roots().into_iter().map(|p| (p, 0)).collect();
    while let Some((dir, depth)) = stack.pop() {
        if stop.load(Ordering::Relaxed) || out.len() >= MAX_ENTRIES {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let attrs = meta.file_attributes();
            if attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let name_lower = name.to_ascii_lowercase();
            let is_dir = meta.is_dir();
            if is_dir && skip_dir(&name_lower) {
                continue;
            }
            if name_lower == "desktop.ini" || name_lower.starts_with("~$") {
                continue;
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let path = entry.path();
            if is_dir && depth < MAX_DEPTH {
                stack.push((path.clone(), depth + 1));
            }
            out.push(FileEntry {
                name,
                name_lower,
                path: path.to_string_lossy().into_owned(),
                is_dir,
                modified,
            });
            if out.len() >= MAX_ENTRIES {
                break;
            }
        }
    }
    out
}

/// Build the index on a worker thread unless a build is already running.
pub(super) fn spawn_file_indexer(
    shared: SharedFileIndex,
    building: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    if building.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = thread::Builder::new()
        .name("start-file-indexer".to_string())
        .spawn({
            let building = Arc::clone(&building);
            move || {
                let files = build_index(&stop);
                if !stop.load(Ordering::Relaxed) {
                    if let Ok(mut guard) = shared.lock() {
                        *guard = Some(Arc::new(files));
                    }
                }
                building.store(false, Ordering::Release);
            }
        });
    if spawned.is_err() {
        building.store(false, Ordering::Release);
    }
}

/// Best file/folder matches for a lowercase query: every word must appear in
/// the name; prefix and word-start matches and recent files rank higher.
pub(super) fn search_files<'a>(q_lower: &str, files: &'a [FileEntry]) -> Vec<(i32, &'a FileEntry)> {
    let words: Vec<&str> = q_lower.split_whitespace().collect();
    if words.is_empty() || q_lower.trim().chars().count() < 2 {
        return Vec::new();
    }
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut hits: Vec<(i32, &FileEntry)> = Vec::new();
    for f in files {
        let Some(pos) = f.name_lower.find(words[0]) else {
            continue;
        };
        if !words[1..].iter().all(|w| f.name_lower.contains(w)) {
            continue;
        }
        let mut score = 1_200i32;
        if pos == 0 {
            score += 1_500;
        } else if !f.name_lower[..pos]
            .chars()
            .next_back()
            .map(|c| c.is_alphanumeric())
            .unwrap_or(false)
        {
            score += 400;
        }
        let age_days = (now - f.modified).max(0) / 86_400;
        score += match age_days {
            0..=2 => 500,
            3..=14 => 300,
            15..=90 => 120,
            _ => 0,
        };
        score -= (f.name_lower.chars().count() as i32).min(120);
        hits.push((score, f));
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.modified.cmp(&a.1.modified)));
    hits.truncate(MAX_FILE_RESULTS);
    hits
}

/// "Documents\Work" for `C:\Users\me\Documents\Work\x.docx` (path relative to
/// the user profile, parent folder only).
pub(super) fn short_parent(path: &str) -> String {
    let parent = Path::new(path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Ok(home) = std::env::var("USERPROFILE") {
        if parent.len() > home.len() && parent[..home.len()].eq_ignore_ascii_case(&home) {
            return parent[home.len()..].trim_start_matches('\\').to_string();
        }
    }
    parent
}

/// Explorer search over the user profile (`search-ms:` protocol).
pub(super) fn explorer_search_uri(query: &str) -> String {
    let enc = |s: &str| -> String {
        let mut out = String::new();
        for b in s.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    out.push(b as char)
                }
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
        out
    };
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\Users".to_string());
    format!(
        "search-ms:query={}&crumb=location:{}",
        enc(query.trim()),
        enc(&home)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, age_days: i64) -> FileEntry {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        FileEntry {
            name: name.into(),
            name_lower: name.to_ascii_lowercase(),
            path: format!("C:\\x\\{name}"),
            is_dir: false,
            modified: now - age_days * 86_400,
        }
    }

    #[test]
    fn ranking_prefers_prefix_and_recent_and_requires_all_words() {
        let files = vec![
            entry("old_report_final.docx", 400),
            entry("report.docx", 400),
            entry("Report 2026 budget.xlsx", 1),
            entry("unrelated.txt", 1),
        ];
        let r = search_files("report", &files);
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].1.name, "Report 2026 budget.xlsx");
        assert_eq!(r[2].1.name, "old_report_final.docx");
        let r = search_files("report budget", &files);
        assert_eq!(r.len(), 1);
        assert!(search_files("r", &files).is_empty());
        assert!(explorer_search_uri("a b").starts_with("search-ms:query=a%20b&crumb=location:"));
    }

    #[test]
    fn live_index_builds() {
        let t = std::time::Instant::now();
        let idx = build_index(&AtomicBool::new(false));
        eprintln!("file index: {} entries in {:?}", idx.len(), t.elapsed());
    }
}
