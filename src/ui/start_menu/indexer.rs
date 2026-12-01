use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::config::PinnedApp;
use crate::ui::icons::IconId;
use crate::win32::dpi::MonitorRect;

use super::{SearchCategory, SearchEntry, SearchTarget, ALL_QUICK_ACTIONS};

const MAX_INDEX_DEPTH: usize = 4;
const MAX_SEARCH_RESULTS: usize = 40;

#[derive(Debug, Clone)]
pub(super) struct IndexedApp {
    pub(super) name: String,
    pub(super) name_lower: String,
    pub(super) path: String,
}

pub(super) fn resolution_scale(mon: &MonitorRect) -> f32 {
    (mon.height() as f32 / 1080.0).clamp(0.82, 1.85)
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
    let combined = format!("{} {}", name.to_ascii_lowercase(), path.to_ascii_lowercase());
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
) -> Vec<SearchEntry> {
    let q_lower = query.trim().to_ascii_lowercase();
    if q_lower.is_empty() {
        return Vec::new();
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
                category: SearchCategory::App,
                icon: icon_for_app_name(&app.name, &app.path),
                target: SearchTarget::LaunchPath {
                    path: app.path.clone(),
                },
                score: sc,
            });
        }
    }

    out.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()))
    });
    out.truncate(MAX_SEARCH_RESULTS);
    out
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

    collected.sort_by(|a, b| {
        a.name_lower
            .cmp(&b.name_lower)
            .then_with(|| a.name.cmp(&b.name))
    });
    collected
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

        let set_results = build_search_results("set", &pinned, &indexed);
        assert!(!set_results.is_empty());
        assert_eq!(set_results[0].title, "Settings");
        assert_eq!(set_results[0].category, SearchCategory::Action);

        let vsc_results = build_search_results("vsc", &pinned, &indexed);
        assert_eq!(vsc_results.len(), 1);
        assert_eq!(vsc_results[0].title, "Visual Studio Code");

        let term_results = build_search_results("term", &pinned, &indexed);
        assert!(term_results.iter().any(|r| r.title == "Terminal"));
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
