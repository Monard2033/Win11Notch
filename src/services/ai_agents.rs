use std::fs;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::services::{should_quit, sleep_interruptible};
use crate::state::AppState;

const HOOK_MARKER: &str = "NotchMonard";
const HERMES_BEGIN_MARKER: &str = "# BEGIN NotchMonard Hook";
const HERMES_END_MARKER: &str = "# END NotchMonard Hook";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentHookStatus {
    NotFound,
    NotConnected,
    Connected,
}

impl AgentHookStatus {
    pub fn label(self) -> &'static str {
        match self {
            AgentHookStatus::NotFound => "Not Found",
            AgentHookStatus::NotConnected => "Connect",
            AgentHookStatus::Connected => "Connected",
        }
    }
}

/// Spawn the loopback AI Agent HTTP hook listener on `127.0.0.1:<config.ai_hook_port>`.
pub fn spawn(state: AppState) {
    let _ = thread::Builder::new()
        .name("nm-ai-hooks".into())
        .spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_server_loop(state);
            }));
        });
}

fn run_server_loop(state: AppState) {
    let mut listener: Option<(u16, TcpListener)> = None;

    loop {
        if should_quit(&state) {
            break;
        }

        let (enabled, port) = state
            .lock()
            .map(|s| (s.config.ai_agents_enabled, s.config.ai_hook_port))
            .unwrap_or((false, 47824));

        if !enabled {
            listener = None;
            if sleep_interruptible(&state, Duration::from_millis(600)) {
                break;
            }
            continue;
        }

        let need_bind = match listener {
            Some((bound, _)) => bound != port,
            None => true,
        };
        if need_bind {
            listener = None;
            if let Ok(tcp) = TcpListener::bind(("127.0.0.1", port)) {
                let _ = tcp.set_nonblocking(true);
                listener = Some((port, tcp));
            } else {
                if sleep_interruptible(&state, Duration::from_secs(3)) {
                    break;
                }
                continue;
            }
        }

        if let Some((_, ref tcp)) = listener {
            match tcp.accept() {
                Ok((stream, _)) => {
                    handle_hook_connection(stream, &state);
                }
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(120));
                }
                Err(_) => {
                    thread::sleep(Duration::from_millis(250));
                }
            }
        }
    }
}

fn handle_hook_connection(mut stream: TcpStream, state: &AppState) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let mut raw = Vec::with_capacity(2048);
    let mut buf = [0u8; 2048];
    let header_end = loop {
        match stream.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
                if raw.len() > 16 * 1024 {
                    write_json(&mut stream, "431 Request Header Fields Too Large", r#"{"ok":false}"#);
                    return;
                }
            }
            Err(_) => return,
        }
    };

    let header_text = String::from_utf8_lossy(&raw[..header_end]).into_owned();
    let mut lines = header_text.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");

    let mut content_length: usize = 0;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));

    if method == "GET" && path == "/health" {
        write_json(&mut stream, "200 OK", r#"{"ok":true,"service":"NotchMonard"}"#);
        return;
    }

    if method != "POST" || (path != "/agent" && path != "/") {
        write_json(&mut stream, "404 Not Found", r#"{"ok":false}"#);
        return;
    }

    let capped_len = content_length.min(128 * 1024);
    let mut body = Vec::with_capacity(capped_len);
    let already = &raw[header_end..];
    body.extend_from_slice(&already[..already.len().min(capped_len)]);
    while body.len() < capped_len {
        let to_read = (capped_len - body.len()).min(buf.len());
        match stream.read(&mut buf[..to_read]) {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&buf[..n]),
        }
    }

    let query_source = query_param(query, "source");
    let payload: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));

    let source = query_source
        .or_else(|| json_str(&payload, &["source", "agent", "provider"]))
        .unwrap_or_else(|| "custom".to_string());
    let source = normalize_agent_label(&source);

    let event = json_str(&payload, &["hook_event_name", "event", "type", "hook_event"])
        .unwrap_or_else(|| "update".to_string());
    let tool = json_str(&payload, &["tool_name", "tool", "command"]).unwrap_or_default();

    let status = json_str(&payload, &["status", "state"]).unwrap_or_else(|| infer_status(&event));
    let detail = json_str(&payload, &["detail", "message", "summary", "reason"])
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if !tool.is_empty() {
                Some(format!("Using {tool}"))
            } else {
                json_str(&payload, &["cwd", "project"])
            }
        })
        .unwrap_or_else(|| event.clone());

    let needs_attention = payload
        .get("needs_attention")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| {
            let ev_l = event.to_ascii_lowercase();
            let st_l = status.to_ascii_lowercase();
            ev_l.contains("permission")
                || ev_l.contains("notification")
                || ev_l.contains("attention")
                || st_l == "waiting"
                || st_l == "error"
                || st_l == "failed"
        });

    if let Ok(mut s) = state.lock() {
        s.upsert_agent_session(source, status, detail, event, needs_attention);
    }

    write_json(&mut stream, "200 OK", r#"{"ok":true}"#);
}

fn write_json(stream: &mut TcpStream, status: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
}

fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k.eq_ignore_ascii_case(key) && !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn json_str(val: &Value, keys: &[&str]) -> Option<String> {
    for &k in keys {
        if let Some(s) = val.get(k).and_then(|v| v.as_str()) {
            let t = s.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    None
}

fn infer_status(event: &str) -> String {
    let lower = event.to_ascii_lowercase();
    if lower.contains("stop")
        || lower.contains("finish")
        || lower.contains("complete")
        || lower.contains("sessionend")
        || lower.contains("done")
    {
        "finished".to_string()
    } else if lower.contains("permission") || lower.contains("wait") || lower.contains("notification")
    {
        "waiting".to_string()
    } else if lower.contains("error") || lower.contains("fail") {
        "error".to_string()
    } else {
        "running".to_string()
    }
}

fn normalize_agent_label(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" | "claude_code" => "Claude Code".to_string(),
        "codex" => "Codex".to_string(),
        "antigravity" | "gemini" => "Antigravity".to_string(),
        "hermes" => "Hermes".to_string(),
        other => other.to_string(),
    }
}

/// Clear all tracked AI agent sessions from shared state.
pub fn clear_sessions(state: &AppState) {
    if let Ok(mut s) = state.lock() {
        s.agents.clear();
        s.dirty_island = true;
        s.dirty_taskbar = true;
    }
}

// -----------------------------------------------------------------------------
// Safe, non-destructive hook discovery & toggling for supported AI coding agents
// -----------------------------------------------------------------------------

fn agent_config_path(agent: &str) -> Option<(&'static str, PathBuf)> {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from)?;
    match agent.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" | "claude_code" => {
            Some(("claude", home.join(".claude").join("settings.json")))
        }
        "codex" => Some(("codex", home.join(".codex").join("hooks.json"))),
        "antigravity" | "gemini" => {
            Some(("antigravity", home.join(".gemini").join("config").join("hooks.json")))
        }
        "hermes" => {
            let local_app = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
            Some(("hermes", local_app.join("hermes").join("config.yaml")))
        }
        _ => None,
    }
}

/// Inspect whether an AI agent's configuration exists and has NotchMonard's hook connected.
pub fn check_agent_hook_status(agent: &str) -> AgentHookStatus {
    let Some((_canonical, path)) = agent_config_path(agent) else {
        return AgentHookStatus::NotFound;
    };

    let parent_exists = path.parent().map(|p| p.exists()).unwrap_or(false);
    if !path.exists() && !parent_exists {
        return AgentHookStatus::NotFound;
    }

    if let Ok(raw) = fs::read_to_string(&path) {
        if raw.contains(HOOK_MARKER) {
            return AgentHookStatus::Connected;
        }
    }

    AgentHookStatus::NotConnected
}

/// Safely add or remove ONLY NotchMonard's hook entry for `agent` (creating a `.notchmonard-backup`
/// copy before modifying any existing config). Returns `Ok(true)` if now connected, `Ok(false)` if disconnected.
pub fn toggle_agent_hook(agent: &str, port: u16) -> Result<bool, String> {
    let (canonical, path) = agent_config_path(agent)
        .ok_or_else(|| format!("Unsupported agent identifier: {agent}"))?;

    if let Some(parent) = path.parent() {
        if !parent.exists() {
            return Err(format!(
                "Agent config directory not found: {}",
                parent.display()
            ));
        }
    }

    backup_if_exists(&path)?;

    if canonical == "hermes" {
        toggle_hermes_yaml(&path, port)
    } else {
        toggle_json_hooks(&path, canonical, port)
    }
}

fn backup_if_exists(path: &Path) -> Result<(), String> {
    if path.exists() {
        let mut backup_os = path.as_os_str().to_os_string();
        backup_os.push(".notchmonard-backup");
        let backup_path = PathBuf::from(backup_os);
        fs::copy(path, &backup_path)
            .map_err(|e| format!("Failed to create backup {}: {e}", backup_path.display()))?;
    }
    Ok(())
}

fn hook_command_for(canonical: &str, port: u16) -> String {
    format!(
        "curl.exe -s -m 2 -X POST -H \"Content-Type: application/json\" -H \"X-NotchMonard: 1\" --data-binary @- \"http://127.0.0.1:{port}/agent?source={canonical}\""
    )
}

fn is_notchmonard_entry(val: &Value) -> bool {
    val.to_string().contains(HOOK_MARKER)
}

fn toggle_json_hooks(path: &Path, canonical: &str, port: u16) -> Result<bool, String> {
    let mut root: Value = if path.exists() {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        if raw.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&raw)
                .map_err(|e| format!("Invalid JSON in {}: {e}", path.display()))?
        }
    } else {
        json!({})
    };

    let currently_connected = is_notchmonard_entry(&root);

    let root_obj = root
        .as_object_mut()
        .ok_or_else(|| "Root config JSON must be an object".to_string())?;

    if canonical == "antigravity" {
        if currently_connected {
            root_obj.remove("win11notch");
            if let Some(hooks_obj) = root_obj.get_mut("hooks").and_then(|v| v.as_object_mut()) {
                for (_ev, arr_val) in hooks_obj.iter_mut() {
                    if let Some(arr) = arr_val.as_array_mut() {
                        arr.retain(|item| !is_notchmonard_entry(item));
                    }
                }
                hooks_obj.retain(|_, v| v.as_array().map(|a| !a.is_empty()).unwrap_or(true));
                if hooks_obj.is_empty() {
                    root_obj.remove("hooks");
                }
            }
            write_json_atomic(path, &root)?;
            return Ok(false);
        } else {
            let cmd = hook_command_for(canonical, port);
            // Antigravity hooks.json uses top-level named groups; register PreInvocation (status) + Stop (final completion only)
            root_obj.insert(
                "win11notch".to_string(),
                json!({
                    "PreInvocation": [
                        {
                            "type": "command",
                            "command": cmd,
                            "timeout": 3
                        }
                    ],
                    "Stop": [
                        {
                            "type": "command",
                            "command": cmd,
                            "timeout": 3
                        }
                    ]
                }),
            );
            write_json_atomic(path, &root)?;
            return Ok(true);
        }
    }

    let hooks_obj = root_obj
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| "`hooks` field in config JSON is not an object".to_string())?;

    let event_keys = ["PreToolUse", "Notification", "Stop"];

    if currently_connected {
        // Remove ONLY NotchMonard entries while preserving all user hooks
        for (_ev, arr_val) in hooks_obj.iter_mut() {
            if let Some(arr) = arr_val.as_array_mut() {
                arr.retain(|item| !is_notchmonard_entry(item));
            }
        }
        write_json_atomic(path, &root)?;
        Ok(false)
    } else {
        let cmd = hook_command_for(canonical, port);
        for ev in event_keys {
            let entry = hooks_obj.entry(ev).or_insert_with(|| json!([]));
            if let Some(arr) = entry.as_array_mut() {
                arr.retain(|item| !is_notchmonard_entry(item));
                arr.push(json!({
                    "matcher": "*",
                    "hooks": [
                        {
                            "type": "command",
                            "command": cmd
                        }
                    ]
                }));
            }
        }
        write_json_atomic(path, &root)?;
        Ok(true)
    }
}

fn write_json_atomic(path: &Path, val: &Value) -> Result<(), String> {
    let formatted =
        serde_json::to_string_pretty(val).map_err(|e| format!("Failed to serialize JSON: {e}"))?;
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp_path = PathBuf::from(tmp_os);
    fs::write(&tmp_path, formatted).map_err(|e| format!("Failed to write temp file: {e}"))?;
    if fs::rename(&tmp_path, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp_path, path).map_err(|e| format!("Failed to update config file: {e}"))?;
    }
    Ok(())
}

fn toggle_hermes_yaml(path: &Path, port: u16) -> Result<bool, String> {
    let raw = if path.exists() {
        fs::read_to_string(path).map_err(|e| format!("Failed to read {}: {e}", path.display()))?
    } else {
        String::new()
    };

    if let (Some(start), Some(end_rel)) = (
        raw.find(HERMES_BEGIN_MARKER),
        raw.find(HERMES_END_MARKER),
    ) {
        let end = end_rel + HERMES_END_MARKER.len();
        let mut updated = String::with_capacity(raw.len());
        updated.push_str(raw[..start].trim_end());
        if end < raw.len() {
            let tail = raw[end..].trim_start_matches(['\r', '\n']);
            if !tail.is_empty() {
                updated.push('\n');
                updated.push_str(tail);
            }
        }
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        fs::write(path, updated).map_err(|e| format!("Failed to write Hermes config: {e}"))?;
        Ok(false)
    } else {
        let mut updated = raw;
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(&format!(
            "\n{HERMES_BEGIN_MARKER}\nnotchmonard_webhook: \"http://127.0.0.1:{port}/agent?source=hermes\"\n{HERMES_END_MARKER}\n"
        ));
        fs::write(path, updated).map_err(|e| format!("Failed to write Hermes config: {e}"))?;
        Ok(true)
    }
}
