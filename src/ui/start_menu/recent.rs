//! "Recent files" source for the Start menu home: the shell's own Recent
//! folder (`%APPDATA%\Microsoft\Windows\Recent`), newest first.

use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Debug, Clone)]
pub(super) struct RecentItem {
    /// Display name: the shortcut name without `.lnk` (keeps the file extension).
    pub(super) name: String,
    /// Path of the `.lnk` in the Recent folder (ShellExecute opens the target).
    pub(super) path: String,
    pub(super) modified: SystemTime,
}

fn recent_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join(r"Microsoft\Windows\Recent"))
}

/// Up to `max` most recently used files (folders are skipped: they have no
/// extension in the shortcut name and are better reached from Explorer).
pub(super) fn load_recent_items(max: usize) -> Vec<RecentItem> {
    let Some(dir) = recent_dir() else {
        return Vec::new();
    };
    let Ok(read) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut items: Vec<RecentItem> = read
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let path = e.path();
            let ext_ok = path
                .extension()
                .map(|x| x.eq_ignore_ascii_case("lnk"))
                .unwrap_or(false);
            if !ext_ok {
                return None;
            }
            let name = path.file_stem()?.to_string_lossy().into_owned();
            // "Folder.lnk" (no inner extension) -> skip; "report.docx.lnk" -> keep.
            if !name.contains('.') || name.ends_with('.') {
                return None;
            }
            let modified = e.metadata().ok()?.modified().ok()?;
            Some(RecentItem {
                name,
                path: path.to_string_lossy().into_owned(),
                modified,
            })
        })
        .collect();
    items.sort_by(|a, b| b.modified.cmp(&a.modified));
    items.truncate(max);
    items
}

/// Compact relative age: "now", "5m", "3h", "Yesterday", "4d", "12 Mar".
pub(super) fn relative_age(modified: SystemTime, now: SystemTime) -> String {
    let secs = now
        .duration_since(modified)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    match secs {
        0..=59 => "now".to_string(),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86_399 => format!("{}h", secs / 3600),
        86_400..=172_799 => "Yesterday".to_string(),
        172_800..=604_799 => format!("{}d", secs / 86_400),
        _ => {
            let dt: chrono::DateTime<chrono::Local> = modified.into();
            dt.format("%d %b").to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn relative_age_buckets() {
        let now = SystemTime::now();
        assert_eq!(relative_age(now, now), "now");
        assert_eq!(relative_age(now - Duration::from_secs(300), now), "5m");
        assert_eq!(relative_age(now - Duration::from_secs(7200), now), "2h");
        assert_eq!(relative_age(now - Duration::from_secs(90_000), now), "Yesterday");
        assert_eq!(relative_age(now - Duration::from_secs(3 * 86_400), now), "3d");
    }

    #[test]
    fn load_is_sorted_and_bounded() {
        let items = load_recent_items(5);
        assert!(items.len() <= 5);
        for w in items.windows(2) {
            assert!(w[0].modified >= w[1].modified);
        }
    }
}
