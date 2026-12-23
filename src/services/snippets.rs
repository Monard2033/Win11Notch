use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::AppConfig;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Snippet {
    pub id: u64,
    pub trigger: String,
    pub title: String,
    pub content: String,
    pub category: String,
}

fn snippets_path() -> PathBuf {
    AppConfig::config_dir().join("snippets.json")
}

/// Built-in starter snippets covering common engineering, AI prompt, SQL, Git, and shell workflows.
pub fn default_snippets() -> Vec<Snippet> {
    vec![
        Snippet {
            id: 1,
            trigger: "/review".to_string(),
            title: "Code Review".to_string(),
            content: "Review this change for correctness, edge cases, security risks, and performance regressions. Prioritize concrete findings with file/line references and minimal fixes.".to_string(),
            category: "AI".to_string(),
        },
        Snippet {
            id: 2,
            trigger: "/debug".to_string(),
            title: "Root-Cause Debug".to_string(),
            content: "Reproduce this issue first, list the top 3 root-cause hypotheses ordered by likelihood, verify each against logs/code, and apply the smallest verified fix.".to_string(),
            category: "AI".to_string(),
        },
        Snippet {
            id: 3,
            trigger: "/sql".to_string(),
            title: "SQL Query Helper".to_string(),
            content: "SELECT *\nFROM table_name\nWHERE created_at >= CURRENT_DATE - INTERVAL '7 days'\nORDER BY created_at DESC\nLIMIT 100;".to_string(),
            category: "Data".to_string(),
        },
        Snippet {
            id: 4,
            trigger: "/commit".to_string(),
            title: "Conventional Commit".to_string(),
            content: "Write a concise Conventional Commit message (feat|fix|refactor|perf|docs|chore) summarizing the staged diff, with a short body explaining why the change was needed.".to_string(),
            category: "Git".to_string(),
        },
        Snippet {
            id: 5,
            trigger: "/perf".to_string(),
            title: "Performance Audit".to_string(),
            content: "Profile the hot path, identify allocations/locks/I/O bottlenecks, and propose measurable optimizations with before/after benchmarks.".to_string(),
            category: "Engineering".to_string(),
        },
        Snippet {
            id: 6,
            trigger: "/ps".to_string(),
            title: "PowerShell One-Liner".to_string(),
            content: "Get-ChildItem -Recurse -File | Sort-Object Length -Descending | Select-Object -First 20 FullName, @{N='MB';E={[math]::Round($_.Length/1MB,2)}}".to_string(),
            category: "Shell".to_string(),
        },
        Snippet {
            id: 7,
            trigger: "/tdd".to_string(),
            title: "Test-Driven Plan".to_string(),
            content: "Start by writing failing unit tests covering the happy path and edge cases, implement the minimal code to pass them, then refactor cleanly with all tests green.".to_string(),
            category: "Engineering".to_string(),
        },
    ]
}

/// Load snippets from `%APPDATA%\NotchMonard\snippets.json`.
/// Creates and persists the default snippet set if the file does not yet exist.
pub fn load_snippets() -> Vec<Snippet> {
    let path = snippets_path();
    if !path.exists() {
        let defaults = default_snippets();
        let _ = save_snippets(&defaults);
        return defaults;
    }

    match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<Vec<Snippet>>(&raw) {
            Ok(list) => list,
            Err(_) => default_snippets(),
        },
        Err(_) => default_snippets(),
    }
}

/// Atomically save snippets to `%APPDATA%\NotchMonard\snippets.json`.
pub fn save_snippets(snippets: &[Snippet]) -> io::Result<()> {
    let dir = AppConfig::config_dir();
    fs::create_dir_all(&dir)?;

    let json = serde_json::to_string_pretty(snippets)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    let path = snippets_path();
    let tmp_path = dir.join("snippets.json.tmp");
    fs::write(&tmp_path, json)?;

    if fs::rename(&tmp_path, &path).is_err() {
        let _ = fs::remove_file(&path);
        fs::rename(&tmp_path, &path)?;
    }
    Ok(())
}

/// Append a new snippet, persist to disk, and return the updated snippet list.
pub fn add_snippet(
    trigger: String,
    title: String,
    content: String,
    category: String,
) -> Vec<Snippet> {
    let mut snippets = load_snippets();
    let next_id = snippets
        .iter()
        .map(|s| s.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let clean_trigger = trigger.trim().to_string();
    let clean_title = if title.trim().is_empty() {
        clean_trigger.clone()
    } else {
        title.trim().to_string()
    };
    let clean_category = if category.trim().is_empty() {
        "General".to_string()
    } else {
        category.trim().to_string()
    };

    snippets.push(Snippet {
        id: next_id,
        trigger: clean_trigger,
        title: clean_title,
        content,
        category: clean_category,
    });
    let _ = save_snippets(&snippets);
    snippets
}

/// Delete a snippet by `id`, persist to disk, and return the updated snippet list.
pub fn delete_snippet(id: u64) -> Vec<Snippet> {
    let mut snippets = load_snippets();
    snippets.retain(|s| s.id != id);
    let _ = save_snippets(&snippets);
    snippets
}

/// Case-insensitive snippet search across trigger, title, category, and content.
/// Ignores leading `::` or `/` prefix on the query.
pub fn search_snippets<'a>(snippets: &'a [Snippet], query: &str) -> Vec<&'a Snippet> {
    let mut q = query.trim();
    if let Some(rest) = q.strip_prefix("::") {
        q = rest.trim_start();
    }
    if let Some(rest) = q.strip_prefix('/') {
        q = rest.trim_start();
    }
    let needle = q.to_ascii_lowercase();

    if needle.is_empty() {
        return snippets.iter().collect();
    }

    let mut scored: Vec<(u8, usize, &'a Snippet)> = Vec::new();
    for (idx, snip) in snippets.iter().enumerate() {
        let trig_lower = snip.trigger.trim().to_ascii_lowercase();
        let trig_bare = trig_lower.strip_prefix('/').unwrap_or(&trig_lower);
        let title_lower = snip.title.to_ascii_lowercase();
        let cat_lower = snip.category.to_ascii_lowercase();
        let content_lower = snip.content.to_ascii_lowercase();

        let rank = if trig_bare == needle || trig_lower == needle {
            0
        } else if trig_bare.starts_with(&needle) || trig_lower.starts_with(&needle) {
            1
        } else if trig_bare.contains(&needle) {
            2
        } else if title_lower.contains(&needle) {
            3
        } else if cat_lower.contains(&needle) {
            4
        } else if content_lower.contains(&needle) {
            5
        } else {
            continue;
        };

        scored.push((rank, idx, snip));
    }

    scored.sort_by_key(|(rank, idx, _)| (*rank, *idx));
    scored.into_iter().map(|(_, _, s)| s).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_snippets_include_all_expected_triggers() {
        let defaults = default_snippets();
        let triggers: Vec<&str> = defaults.iter().map(|s| s.trigger.as_str()).collect();
        for expected in [
            "/review", "/debug", "/sql", "/commit", "/perf", "/ps", "/tdd",
        ] {
            assert!(
                triggers.contains(&expected),
                "missing default snippet trigger {expected}"
            );
        }
    }

    #[test]
    fn serialization_round_trip() {
        let original = default_snippets();
        let json = serde_json::to_string_pretty(&original).expect("serialize");
        let parsed: Vec<Snippet> = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(original, parsed);
    }

    #[test]
    fn search_ignores_leading_prefixes_and_ranks_triggers_first() {
        let snips = default_snippets();

        let by_slash = search_snippets(&snips, "/sql");
        assert!(!by_slash.is_empty());
        assert_eq!(by_slash[0].trigger, "/sql");

        let by_double_colon = search_snippets(&snips, "::debug");
        assert!(!by_double_colon.is_empty());
        assert_eq!(by_double_colon[0].trigger, "/debug");

        let by_both = search_snippets(&snips, "::/REV");
        assert!(!by_both.is_empty());
        assert_eq!(by_both[0].trigger, "/review");

        let by_category = search_snippets(&snips, "git");
        assert!(by_category.iter().any(|s| s.trigger == "/commit"));

        let by_content = search_snippets(&snips, "Get-ChildItem");
        assert_eq!(by_content.len(), 1);
        assert_eq!(by_content[0].trigger, "/ps");

        let empty = search_snippets(&snips, "  ::  ");
        assert_eq!(empty.len(), snips.len());
    }
}
