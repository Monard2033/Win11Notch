use std::collections::HashMap;
use std::io::ErrorKind;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CACHE_TTL: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitContext {
    pub workspace_path: String,
    pub branch: String,
    pub dirty_count: usize,
    pub status_short: String,
    pub updated_at: Instant,
}

struct CacheEntry {
    context: Option<GitContext>,
    checked_at: Instant,
}

static GIT_CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();
static GIT_MISSING: AtomicBool = AtomicBool::new(false);

fn cache() -> &'static Mutex<HashMap<String, CacheEntry>> {
    GIT_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Extract an existing workspace directory path from an AI agent session's detail string.
/// Supports Windows `C:\...` and `c:/...` paths (including paths with spaces) and walks up
/// to the parent directory if the extracted path points to a file.
pub fn extract_workspace_dir(detail: &str) -> Option<String> {
    let bytes = detail.as_bytes();
    let mut i = 0;

    while i + 2 < bytes.len() {
        let is_drive_start = bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/')
            && (i == 0
                || matches!(
                    bytes[i - 1],
                    b' ' | b'\t'
                        | b'\n'
                        | b'\r'
                        | b'"'
                        | b'\''
                        | b'('
                        | b'['
                        | b'='
                        | b':'
                        | b'|'
                        | b','
                ));

        if is_drive_start {
            let quoted = i > 0 && (bytes[i - 1] == b'"' || bytes[i - 1] == b'\'');
            let quote_char = if quoted { bytes[i - 1] } else { 0 };

            let mut end = i + 3;
            while end < bytes.len() {
                let b = bytes[end];
                if quoted && b == quote_char {
                    break;
                }
                if matches!(b, b'\n' | b'\r' | b'|' | b';' | b'<' | b'>' | b'"') {
                    break;
                }
                end += 1;
            }

            let raw_slice = &detail[i..end];
            if let Some(dir) = resolve_existing_dir_prefix(raw_slice) {
                return Some(dir);
            }
            i = end;
        } else {
            i += 1;
        }
    }

    None
}

fn resolve_existing_dir_prefix(candidate: &str) -> Option<String> {
    let trimmed = trim_path_edge(candidate);
    if trimmed.len() < 3 {
        return None;
    }

    // Try full candidate first (handles directories with spaces cleanly), then progressively
    // peel off trailing whitespace-separated tokens (handles `"C:\proj\file.rs — editing"`).
    let mut slice = trimmed;
    loop {
        let clean = trim_path_edge(slice);
        if clean.len() < 3 {
            break;
        }
        let path = Path::new(clean);
        if path.exists() {
            let target_dir = if path.is_dir() { path } else { path.parent()? };
            if target_dir.is_dir() {
                return Some(target_dir.to_string_lossy().into_owned());
            }
        }
        match clean.rfind(|c: char| c.is_whitespace()) {
            Some(pos) if pos >= 3 => slice = &clean[..pos],
            _ => break,
        }
    }

    None
}

fn trim_path_edge(s: &str) -> &str {
    s.trim().trim_end_matches(|c: char| {
        matches!(
            c,
            '.' | ',' | ':' | ';' | ')' | ']' | '}' | '"' | '\'' | '`'
        )
    })
}

/// Inspect Git branch & working tree status for `workspace_dir`, cached for 15 seconds per dir.
/// Returns `None` without blocking if `git` is unavailable or `workspace_dir` is not a Git repo.
pub fn get_git_context_cached(workspace_dir: &str) -> Option<GitContext> {
    let dir = workspace_dir.trim();
    if dir.is_empty() || GIT_MISSING.load(Ordering::Relaxed) {
        return None;
    }

    let key = dir.to_ascii_lowercase();
    if let Ok(guard) = cache().lock() {
        if let Some(entry) = guard.get(&key) {
            if entry.checked_at.elapsed() < CACHE_TTL {
                return entry.context.clone();
            }
        }
    }

    let fresh = query_git_status(dir);

    if let Ok(mut guard) = cache().lock() {
        if guard.len() > 64 {
            guard.retain(|_, entry| entry.checked_at.elapsed() < CACHE_TTL);
        }
        guard.insert(
            key,
            CacheEntry {
                context: fresh.clone(),
                checked_at: Instant::now(),
            },
        );
    }

    fresh
}

fn query_git_status(workspace_dir: &str) -> Option<GitContext> {
    let output = match Command::new("git")
        .args(["-C", workspace_dir, "status", "--porcelain=v1", "-b"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(out) => out,
        Err(err) => {
            if err.kind() == ErrorKind::NotFound {
                GIT_MISSING.store(true, Ordering::Relaxed);
            }
            return None;
        }
    };

    if !output.status.success() {
        return None;
    }

    let raw = String::from_utf8_lossy(&output.stdout);
    Some(parse_git_status_porcelain(workspace_dir, &raw))
}

/// Pure parser for `git status --porcelain=v1 -b` output.
pub fn parse_git_status_porcelain(workspace_dir: &str, raw: &str) -> GitContext {
    let mut branch = "HEAD".to_string();
    let mut ahead: usize = 0;
    let mut behind: usize = 0;
    let mut dirty_count: usize = 0;
    let mut untracked_count: usize = 0;
    let mut staged_count: usize = 0;
    let mut modified_count: usize = 0;

    for line in raw.lines() {
        if let Some(header) = line.strip_prefix("## ") {
            let (b, a, bh) = parse_branch_header(header.trim());
            branch = b;
            ahead = a;
            behind = bh;
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        dirty_count += 1;
        let bytes = line.as_bytes();
        if bytes.len() >= 2 {
            if bytes[0] == b'?' && bytes[1] == b'?' {
                untracked_count += 1;
            } else {
                if bytes[0] != b' ' && bytes[0] != b'?' {
                    staged_count += 1;
                }
                if bytes[1] != b' ' && bytes[1] != b'?' {
                    modified_count += 1;
                }
            }
        }
    }

    let mut status_parts: Vec<String> = Vec::new();
    if dirty_count == 0 {
        status_parts.push("clean".to_string());
    } else {
        let mut detail_bits: Vec<String> = Vec::new();
        if staged_count > 0 {
            detail_bits.push(format!("+{staged_count}"));
        }
        if modified_count > 0 {
            detail_bits.push(format!("~{modified_count}"));
        }
        if untracked_count > 0 {
            detail_bits.push(format!("?{untracked_count}"));
        }
        if detail_bits.is_empty() {
            status_parts.push(format!("{dirty_count} dirty"));
        } else {
            status_parts.push(format!("{dirty_count} dirty ({})", detail_bits.join(" ")));
        }
    }

    if ahead > 0 && behind > 0 {
        status_parts.push(format!("↑{ahead} ↓{behind}"));
    } else if ahead > 0 {
        status_parts.push(format!("↑{ahead}"));
    } else if behind > 0 {
        status_parts.push(format!("↓{behind}"));
    }

    GitContext {
        workspace_path: workspace_dir.to_string(),
        branch,
        dirty_count,
        status_short: status_parts.join(" · "),
        updated_at: Instant::now(),
    }
}

fn parse_branch_header(header: &str) -> (String, usize, usize) {
    let mut ahead = 0usize;
    let mut behind = 0usize;

    let (main_part, bracket_part) = match header.find(" [") {
        Some(idx) => (&header[..idx], Some(&header[idx + 2..])),
        None => (header, None),
    };

    if let Some(br) = bracket_part {
        let inner = br.trim_end_matches(']');
        for part in inner.split(',') {
            let p = part.trim();
            if let Some(num) = p.strip_prefix("ahead ") {
                ahead = num.trim().parse().unwrap_or(0);
            } else if let Some(num) = p.strip_prefix("behind ") {
                behind = num.trim().parse().unwrap_or(0);
            }
        }
    }

    let branch = if let Some(rest) = main_part.strip_prefix("No commits yet on ") {
        rest.trim().to_string()
    } else if let Some(rest) = main_part.strip_prefix("Initial commit on ") {
        rest.trim().to_string()
    } else if main_part.starts_with("HEAD (no branch)") {
        "detached".to_string()
    } else if let Some((local, _remote)) = main_part.split_once("...") {
        local.trim().to_string()
    } else {
        main_part.trim().to_string()
    };

    let branch = if branch.is_empty() {
        "HEAD".to_string()
    } else {
        branch
    };

    (branch, ahead, behind)
}

/// Build a concise, copy-ready context prompt summarizing an AI agent session and optional Git state.
pub fn build_agent_context_prompt(
    source: &str,
    status: &str,
    last_event: &str,
    detail: &str,
    git: Option<&GitContext>,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("Agent: {}\n", source.trim()));
    out.push_str(&format!("Status: {}\n", status.trim()));
    if !last_event.trim().is_empty() {
        out.push_str(&format!("Last Event: {}\n", last_event.trim()));
    }
    if !detail.trim().is_empty() {
        out.push_str(&format!("Detail: {}\n", detail.trim()));
    }
    if let Some(g) = git {
        out.push_str(&format!("Workspace: {}\n", g.workspace_path));
        out.push_str(&format!(
            "Git: {} ({}, {} changed)\n",
            g.branch, g.status_short, g.dirty_count
        ));
    }
    out.trim_end().to_string()
}

/// Open Windows Terminal (`wt.exe -d <dir>`) at `dir`, falling back to an interactive PowerShell
/// window set to `dir`. Uses `CREATE_NO_WINDOW` on every `Command::new` to avoid console flashes.
pub fn open_terminal_at(dir: &str) {
    let clean = dir.trim();
    if clean.is_empty() {
        return;
    }

    if Command::new("wt.exe")
        .args(["-d", clean])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .is_ok()
    {
        return;
    }

    let escaped = clean.replace('\'', "''");
    let ps_cmd = format!("Set-Location '{escaped}'");
    let _ = Command::new("cmd.exe")
        .args([
            "/C",
            "start",
            "",
            "powershell.exe",
            "-NoExit",
            "-Command",
            &ps_cmd,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// Open `dir` in VS Code (`code`), falling back to Cursor (`cursor`) and then Windows Explorer,
/// without flashing a console window.
pub fn open_editor_at(dir: &str) {
    let clean = dir.trim();
    if clean.is_empty() {
        return;
    }

    for bin in ["code.cmd", "code", "cursor.cmd", "cursor"] {
        if Command::new(bin)
            .arg(clean)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .is_ok()
        {
            return;
        }
    }

    let _ = Command::new("explorer.exe")
        .arg(clean)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn parses_clean_and_dirty_porcelain_output() {
        let clean_raw = "## main...origin/main\n";
        let clean = parse_git_status_porcelain(r"C:\repo", clean_raw);
        assert_eq!(clean.workspace_path, r"C:\repo");
        assert_eq!(clean.branch, "main");
        assert_eq!(clean.dirty_count, 0);
        assert_eq!(clean.status_short, "clean");

        let dirty_raw = "\
## feat/island-pro...origin/feat/island-pro [ahead 2, behind 1]
M  src/main.rs
 M src/state.rs
?? src/services/git_context.rs
";
        let dirty = parse_git_status_porcelain(r"C:\repo", dirty_raw);
        assert_eq!(dirty.branch, "feat/island-pro");
        assert_eq!(dirty.dirty_count, 3);
        assert!(dirty.status_short.contains("3 dirty"));
        assert!(dirty.status_short.contains("↑2 ↓1"));
    }

    #[test]
    fn parses_initial_and_detached_branch_headers() {
        let init =
            parse_git_status_porcelain(r"C:\new", "## No commits yet on main\n?? README.md\n");
        assert_eq!(init.branch, "main");
        assert_eq!(init.dirty_count, 1);

        let detached = parse_git_status_porcelain(r"C:\det", "## HEAD (no branch)\n");
        assert_eq!(detached.branch, "detached");
        assert_eq!(detached.dirty_count, 0);
    }

    #[test]
    fn extracts_existing_dir_and_walks_up_from_file() {
        let base = std::env::temp_dir().join("notch_monard_git_ctx_test");
        let _ = fs::create_dir_all(&base);
        let file = base.join("sample.rs");
        fs::write(&file, "// test").expect("write temp file");

        let detail_backslash = format!("Editing {} in workspace", file.display());
        let extracted = extract_workspace_dir(&detail_backslash).expect("extract backslash file");
        assert_eq!(Path::new(&extracted), base.as_path());

        let forward = base.to_string_lossy().replace('\\', "/");
        let detail_forward = format!("cwd={forward} | running cargo check");
        let extracted_fwd = extract_workspace_dir(&detail_forward).expect("extract forward dir");
        assert_eq!(Path::new(&extracted_fwd), base.as_path());

        let _ = fs::remove_file(&file);
        let _ = fs::remove_dir(&base);
    }

    #[test]
    fn builds_agent_context_prompt_with_git_info() {
        let git = parse_git_status_porcelain(
            r"C:\proj",
            "## main...origin/main [ahead 1]\n M src/lib.rs\n",
        );
        let prompt = build_agent_context_prompt(
            "Claude Code",
            "Running",
            "Edit src/lib.rs",
            r"Working in C:\proj",
            Some(&git),
        );
        assert!(prompt.contains("Agent: Claude Code"));
        assert!(prompt.contains("Status: Running"));
        assert!(prompt.contains("Workspace: C:\\proj"));
        assert!(prompt.contains("Git: main"));
    }
}
