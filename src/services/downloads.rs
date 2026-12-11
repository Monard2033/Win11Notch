use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Local};

use crate::services::sleep_interruptible;
use crate::state::{AppState, DownloadItem, NoticeKind};

const MAX_DOWNLOAD_ITEMS: usize = 12;

/// Resolve `%USERPROFILE%\Downloads`.
pub fn downloads_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("Downloads"))
}

/// Scan `%USERPROFILE%\Downloads` and return up to 12 newest files/folders.
pub fn scan_downloads_now() -> Vec<DownloadItem> {
    let Some(dir) = downloads_dir() else {
        return Vec::new();
    };
    scan_dir(&dir)
}

fn is_temp_download(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".crdownload")
        || lower.ends_with(".part")
        || lower.ends_with(".tmp")
        || lower.ends_with(".opdownload")
        || lower.ends_with(".partial")
        || lower.starts_with("desktop.ini")
}

fn format_modified(modified: SystemTime) -> String {
    let now = SystemTime::now();
    if let Ok(elapsed) = now.duration_since(modified) {
        let secs = elapsed.as_secs();
        if secs < 60 {
            return "just now".to_string();
        }
        if secs < 3600 {
            return format!("{}m ago", secs / 60);
        }
        if secs < 86_400 {
            return format!("{}h ago", secs / 3600);
        }
    }
    let dt: DateTime<Local> = modified.into();
    dt.format("%b %d").to_string()
}

fn scan_dir(dir: &Path) -> Vec<DownloadItem> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut collected: Vec<(SystemTime, DownloadItem)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let modified_epoch_sec = modified
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let size_bytes = if meta.is_dir() { 0 } else { meta.len() };
        let path = entry.path().to_string_lossy().into_owned();
        let in_progress = is_temp_download(&name);
        // The directory listing's size lags for files still open for writing;
        // query the file itself so the live download readout is accurate.
        let size_bytes = if in_progress {
            fs::metadata(entry.path()).map(|m| m.len()).unwrap_or(size_bytes)
        } else {
            size_bytes
        };

        collected.push((
            modified,
            DownloadItem {
                path,
                name,
                size_bytes,
                modified_label: format_modified(modified),
                modified_epoch_sec,
                in_progress,
                speed_bps: 0,
            },
        ));
    }

    collected.sort_by(|a, b| b.0.cmp(&a.0));
    collected
        .into_iter()
        .take(MAX_DOWNLOAD_ITEMS)
        .map(|(_, item)| item)
        .collect()
}

/// Spawn the Downloads folder watcher (polls every 4 seconds).
pub fn spawn(state: AppState) {
    let _ = thread::Builder::new()
        .name("nm-downloads".into())
        .spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_loop(state);
            }));
        });
}

fn run_loop(state: AppState) {
    let Some(dir) = downloads_dir() else {
        return;
    };

    let mut seen: HashSet<String> = HashSet::new();
    let initial = scan_dir(&dir);
    for item in &initial {
        if !is_temp_download(&item.name) {
            seen.insert(item.path.to_ascii_lowercase());
        }
    }
    if let Ok(mut s) = state.lock() {
        s.downloads = initial;
        s.dirty_island = true;
    }

    // Previous size samples of in-progress downloads, for the live speed readout.
    let mut prev_sizes: std::collections::HashMap<String, (u64, std::time::Instant)> =
        std::collections::HashMap::new();
    loop {
        // Poll fast while something is downloading so the notch Live Activity stays live.
        let active = state
            .lock()
            .map(|s| s.downloads.iter().any(|d| d.in_progress))
            .unwrap_or(false);
        let wait = if active {
            Duration::from_millis(1200)
        } else {
            Duration::from_secs(4)
        };
        if sleep_interruptible(&state, wait) {
            break;
        }

        let enabled = state
            .lock()
            .map(|s| s.config.downloads_watch_enabled)
            .unwrap_or(true);
        if !enabled {
            continue;
        }

        let mut items = scan_dir(&dir);
        let now = std::time::Instant::now();
        let mut next_sizes = std::collections::HashMap::new();
        for item in items.iter_mut().filter(|i| i.in_progress) {
            if let Some((old, at)) = prev_sizes.get(&item.path) {
                let dt = now.duration_since(*at).as_secs_f64();
                if dt > 0.2 && item.size_bytes >= *old {
                    item.speed_bps = ((item.size_bytes - old) as f64 / dt) as u64;
                }
            }
            next_sizes.insert(item.path.clone(), (item.size_bytes, now));
        }
        prev_sizes = next_sizes;
        let mut newly_finished: Option<String> = None;

        for item in &items {
            if is_temp_download(&item.name) {
                continue;
            }
            let key = item.path.to_ascii_lowercase();
            if !seen.contains(&key) {
                seen.insert(key);
                if newly_finished.is_none() {
                    newly_finished = Some(item.name.clone());
                }
            }
        }

        // Prevent unbounded HashSet growth over long uptimes
        if seen.len() > 256 {
            seen.clear();
            for item in &items {
                if !is_temp_download(&item.name) {
                    seen.insert(item.path.to_ascii_lowercase());
                }
            }
        }

        if let Ok(mut s) = state.lock() {
            let changed = s.downloads.len() != items.len()
                || s.downloads
                    .iter()
                    .zip(items.iter())
                    .any(|(a, b)| a.path != b.path || a.size_bytes != b.size_bytes);
            s.downloads = items;
            if changed {
                s.dirty_island = true;
            }
            if let Some(filename) = newly_finished {
                s.push_notice("Download Ready", filename, None, NoticeKind::Success);
            }
        }
    }
}
