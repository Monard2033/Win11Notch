use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use qrcode::{Color, QrCode};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::services::{clipboard, should_quit, sleep_interruptible};
use crate::state::{AppState, NoticeKind, ShelfFile};

const MAX_UPLOAD_BYTES: usize = 100 * 1024 * 1024; // 100 MB safety cap

/// `%APPDATA%\NotchMonard\files_shelf.json`: the parked paths, newest first.
/// Lives with the config, so it survives restarts and reinstalls.
fn shelf_store_path() -> PathBuf {
    crate::config::AppConfig::config_dir().join("files_shelf.json")
}

/// Parked items from the last session; paths that no longer exist are dropped.
pub fn load_shelf() -> Vec<ShelfFile> {
    if cfg!(test) {
        return Vec::new();
    }
    let Ok(raw) = fs::read_to_string(shelf_store_path()) else {
        return Vec::new();
    };
    let paths: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
    paths
        .into_iter()
        .filter_map(|path| {
            let meta = fs::metadata(&path).ok()?;
            let name = Path::new(&path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            Some(ShelfFile {
                path,
                name,
                size_bytes: meta.len(),
                is_dir: meta.is_dir(),
            })
        })
        .take(32)
        .collect()
}

/// Persist the shelf (atomic replace). Errors are ignored: the shelf still
/// works in memory.
pub fn save_shelf(files: &[ShelfFile]) {
    if cfg!(test) {
        return;
    }
    let dir = crate::config::AppConfig::config_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    let Ok(json) = serde_json::to_string_pretty(&paths) else {
        return;
    };
    let path = shelf_store_path();
    let tmp = dir.join("files_shelf.json.tmp");
    if fs::write(&tmp, json).is_err() {
        return;
    }
    if fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&path);
        let _ = fs::rename(&tmp, &path);
    }
}

/// Add a list of file/folder paths to the Files Shelf, reading filesystem metadata.
pub fn add_paths_to_shelf(state: &AppState, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let count = paths.len();
    if let Ok(mut s) = state.lock() {
        for path in paths {
            s.add_shelf_file(path.to_string_lossy().into_owned());
        }
        let subtitle = if count == 1 {
            s.shelf_files
                .first()
                .map(|f| f.name.clone())
                .unwrap_or_else(|| "1 item".to_string())
        } else {
            format!("{count} items parked")
        };
        s.push_notice("Files Shelf", subtitle, None, NoticeKind::Info);
    }
}

/// Reveal a file or open a folder in Windows Explorer.
pub fn open_path_in_explorer(path: &Path) {
    if path.is_dir() {
        let _ = Command::new("explorer.exe").arg(path).spawn();
    } else {
        let select_arg = format!("/select,{}", path.display());
        let _ = Command::new("explorer.exe").arg(select_arg).spawn();
    }
}

/// Open a file or folder with its default registered Windows application.
pub fn open_file_default(path: &Path) {
    let target = HSTRING::from(path.as_os_str());
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            w!("open"),
            &target,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Determine the machine's local LAN IPv4 address using the zero-packet UDP connect trick.
pub fn get_local_lan_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    let addr = sock.local_addr().ok()?;
    Some(addr.ip().to_string())
}

/// Generate a compact 2D boolean QR matrix (`true` = dark module) for native Direct2D rendering.
pub fn qr_matrix_for_url(url: &str) -> Option<Vec<Vec<bool>>> {
    let code = QrCode::new(url.as_bytes()).ok()?;
    let width = code.width();
    let mut rows = Vec::with_capacity(width);
    for y in 0..width {
        let mut row = Vec::with_capacity(width);
        for x in 0..width {
            row.push(code[(x, y)] == Color::Dark);
        }
        rows.push(row);
    }
    Some(rows)
}

/// Spawn the built-in local Wi-Fi **Send to Phone** HTTP server worker thread.
pub fn spawn_send_to_phone(state: AppState) {
    let _ = thread::Builder::new()
        .name("nm-send2phone".into())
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
            .map(|s| (s.config.send_to_phone_enabled, s.config.send_to_phone_port))
            .unwrap_or((false, 47829));

        if !enabled {
            if listener.take().is_some() {
                if let Ok(mut s) = state.lock() {
                    s.send_to_phone_url = None;
                    s.dirty_island = true;
                }
            }
            if sleep_interruptible(&state, Duration::from_millis(600)) {
                break;
            }
            continue;
        }

        // Bind or rebind if port changed
        let need_bind = match listener {
            Some((bound_port, _)) => bound_port != port,
            None => true,
        };
        if need_bind {
            listener = None;
            if let Ok(tcp) = TcpListener::bind(("0.0.0.0", port)) {
                let _ = tcp.set_nonblocking(true);
                let ip = get_local_lan_ip().unwrap_or_else(|| "127.0.0.1".to_string());
                let url = format!("http://{ip}:{port}");
                if let Ok(mut s) = state.lock() {
                    s.send_to_phone_url = Some(url);
                    s.dirty_island = true;
                }
                listener = Some((port, tcp));
            } else {
                if let Ok(mut s) = state.lock() {
                    s.send_to_phone_url = None;
                }
                if sleep_interruptible(&state, Duration::from_secs(3)) {
                    break;
                }
                continue;
            }
        }

        if let Some((_, ref tcp)) = listener {
            match tcp.accept() {
                Ok((stream, _peer)) => {
                    let st = state.clone();
                    let _ = thread::Builder::new()
                        .name("nm-s2p-req".into())
                        .spawn(move || {
                            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                handle_client(stream, st);
                            }));
                        });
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

fn handle_client(mut stream: TcpStream, state: AppState) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));

    // Read HTTP headers up to \r\n\r\n
    let mut raw = Vec::with_capacity(4096);
    let mut buf = [0u8; 4096];
    let header_end = loop {
        match stream.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if let Some(pos) = find_subslice(&raw, b"\r\n\r\n") {
                    break pos + 4;
                }
                if raw.len() > 32 * 1024 {
                    write_text_response(
                        &mut stream,
                        "431 Request Header Fields Too Large",
                        "Headers too large",
                    );
                    return;
                }
            }
            Err(_) => return,
        }
    };

    let header_str = String::from_utf8_lossy(&raw[..header_end]).into_owned();
    let mut lines = header_str.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");

    let mut content_length: usize = 0;
    let mut content_type = String::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("content-type") {
                content_type = v.trim().to_string();
            }
        }
    }

    let path_only = target.split('?').next().unwrap_or("/");
    let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");

    match (method, path_only) {
        ("GET", "/") => {
            let files: Vec<ShelfFile> = state
                .lock()
                .map(|s| s.shelf_files.clone())
                .unwrap_or_default();
            let ok_banner = query.contains("ok=1");
            let html = render_mobile_html(&files, ok_banner);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                html.len(),
                html
            );
            let _ = stream.write_all(resp.as_bytes());
        }
        ("GET", p) if p.starts_with("/download/") => {
            let idx_str = &p["/download/".len()..];
            let Ok(idx) = idx_str.parse::<usize>() else {
                write_text_response(&mut stream, "400 Bad Request", "Invalid file index");
                return;
            };
            let file_opt = state
                .lock()
                .ok()
                .and_then(|s| s.shelf_files.get(idx).cloned());
            let Some(shelf_file) = file_opt else {
                write_text_response(&mut stream, "404 Not Found", "File not found");
                return;
            };
            if shelf_file.is_dir {
                write_text_response(
                    &mut stream,
                    "400 Bad Request",
                    "Cannot download a directory",
                );
                return;
            }
            serve_file_download(&mut stream, Path::new(&shelf_file.path), &shelf_file.name);
        }
        ("POST", "/upload") => {
            if content_length == 0 || content_length > MAX_UPLOAD_BYTES {
                write_text_response(
                    &mut stream,
                    "413 Payload Too Large",
                    "Upload empty or exceeds 100MB limit",
                );
                return;
            }
            let Some(body) = read_exact_body(&mut stream, &raw[header_end..], content_length)
            else {
                write_text_response(&mut stream, "400 Bad Request", "Incomplete upload");
                return;
            };
            if let Some(boundary) = extract_multipart_boundary(&content_type) {
                let saved = handle_multipart_upload(&body, &boundary, &state);
                if saved > 0 {
                    write_redirect(&mut stream, "/?ok=1");
                } else {
                    write_text_response(&mut stream, "400 Bad Request", "No file received");
                }
            } else {
                write_text_response(
                    &mut stream,
                    "400 Bad Request",
                    "Expected multipart/form-data",
                );
            }
        }
        ("POST", "/text") => {
            if content_length > 256 * 1024 {
                write_text_response(&mut stream, "413 Payload Too Large", "Text too long");
                return;
            }
            let Some(body) = read_exact_body(&mut stream, &raw[header_end..], content_length)
            else {
                write_text_response(&mut stream, "400 Bad Request", "Incomplete body");
                return;
            };
            let raw_text = String::from_utf8_lossy(&body);
            let extracted = if content_type.contains("application/x-www-form-urlencoded") {
                parse_form_field(&raw_text, "text").unwrap_or_default()
            } else {
                raw_text.into_owned()
            };
            let trimmed = extracted.trim().to_string();
            if !trimmed.is_empty() {
                let _ = clipboard::set_clipboard_text(&trimmed);
                if let Ok(mut s) = state.lock() {
                    s.add_clipboard_item(trimmed.clone(), false);
                    let preview: String = trimmed.chars().take(48).collect();
                    s.push_notice("From Phone", preview, None, NoticeKind::Clipboard);
                }
            }
            write_redirect(&mut stream, "/?ok=1");
        }
        _ => {
            write_text_response(&mut stream, "404 Not Found", "Not Found");
        }
    }
}

fn serve_file_download(stream: &mut TcpStream, path: &Path, filename: &str) {
    let Ok(mut file) = File::open(path) else {
        write_text_response(stream, "404 Not Found", "Unable to open file");
        return;
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let safe_name = filename.replace(['"', '\r', '\n', '\\', '/'], "_");
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"{safe_name}\"\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(header.as_bytes()).is_err() {
        return;
    }
    let _ = io::copy(&mut file, stream);
}

fn read_exact_body(
    stream: &mut TcpStream,
    already_read: &[u8],
    content_length: usize,
) -> Option<Vec<u8>> {
    let mut body = Vec::with_capacity(content_length);
    let take = already_read.len().min(content_length);
    body.extend_from_slice(&already_read[..take]);

    let mut chunk = [0u8; 8192];
    while body.len() < content_length {
        let to_read = (content_length - body.len()).min(chunk.len());
        let n = stream.read(&mut chunk[..to_read]).ok()?;
        if n == 0 {
            return None;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    Some(body)
}

fn extract_multipart_boundary(content_type: &str) -> Option<String> {
    for part in content_type.split(';') {
        let p = part.trim();
        if let Some(rest) = p
            .strip_prefix("boundary=")
            .or_else(|| p.strip_prefix("BOUNDARY="))
        {
            return Some(rest.trim_matches('"').to_string());
        }
    }
    None
}

fn handle_multipart_upload(body: &[u8], boundary: &str, state: &AppState) -> usize {
    let delim = format!("--{boundary}");
    let delim_bytes = delim.as_bytes();

    let dest_dir = std::env::var_os("USERPROFILE")
        .map(|u| PathBuf::from(u).join("Downloads").join("NotchMonard"))
        .unwrap_or_else(|| PathBuf::from("NotchMonard_Uploads"));
    let _ = fs::create_dir_all(&dest_dir);

    let mut saved_paths = Vec::new();
    let mut cursor = 0usize;

    while let Some(rel_pos) = find_subslice(&body[cursor..], delim_bytes) {
        let part_start = cursor + rel_pos + delim_bytes.len();
        if part_start + 2 > body.len() {
            break;
        }
        if &body[part_start..part_start + 2] == b"--" {
            break; // Final boundary
        }
        let part_data_start = if &body[part_start..part_start + 2] == b"\r\n" {
            part_start + 2
        } else {
            part_start
        };

        let Some(next_rel) = find_subslice(&body[part_data_start..], delim_bytes) else {
            break;
        };
        let mut part_end = part_data_start + next_rel;
        if part_end >= 2 && &body[part_end - 2..part_end] == b"\r\n" {
            part_end -= 2;
        }
        cursor = part_data_start + next_rel;

        let part = &body[part_data_start..part_end];
        let Some(hdr_end) = find_subslice(part, b"\r\n\r\n") else {
            continue;
        };
        let hdrs = String::from_utf8_lossy(&part[..hdr_end]);
        let content = &part[hdr_end + 4..];

        if let Some(raw_filename) = extract_disposition_filename(&hdrs) {
            let safe_name = sanitize_filename(&raw_filename);
            if safe_name.is_empty() || content.is_empty() {
                continue;
            }
            let target_path = unique_target_path(&dest_dir, &safe_name);
            if fs::write(&target_path, content).is_ok() {
                saved_paths.push(target_path);
            }
        }
    }

    let count = saved_paths.len();
    if count > 0 {
        if let Ok(mut s) = state.lock() {
            for p in &saved_paths {
                s.add_shelf_file(p.to_string_lossy().into_owned());
            }
            let sub = if count == 1 {
                saved_paths[0]
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "1 file".to_string())
            } else {
                format!("{count} files saved")
            };
            s.push_notice("Received from Phone", sub, None, NoticeKind::Success);
        }
    }
    count
}

fn extract_disposition_filename(headers: &str) -> Option<String> {
    for line in headers.lines() {
        if line
            .to_ascii_lowercase()
            .starts_with("content-disposition:")
        {
            if let Some(idx) = line.find("filename=\"") {
                let rest = &line[idx + "filename=\"".len()..];
                if let Some(end) = rest.find('"') {
                    return Some(rest[..end].to_string());
                }
            }
        }
    }
    None
}

fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['\\', '/']).next().unwrap_or(raw);
    let cleaned: String = base
        .chars()
        .filter(|&c| {
            !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') && !c.is_control()
        })
        .collect();
    cleaned.trim().trim_matches('.').to_string()
}

fn unique_target_path(dir: &Path, filename: &str) -> PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let stem = Path::new(filename)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let ext = Path::new(filename)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for i in 1..1000 {
        let alt = dir.join(format!("{stem}_{i}{ext}"));
        if !alt.exists() {
            return alt;
        }
    }
    candidate
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_form_field(body: &str, key: &str) -> Option<String> {
    for pair in body.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(url_decode(v));
            }
        }
    }
    None
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                    if let Ok(val) = u8::from_str_radix(hex, 16) {
                        out.push(val);
                        i += 3;
                        continue;
                    }
                }
                out.push(b'%');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn write_text_response(stream: &mut TcpStream, status: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
}

fn write_redirect(stream: &mut TcpStream, location: &str) {
    let resp = format!(
        "HTTP/1.1 303 See Other\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(resp.as_bytes());
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn render_mobile_html(files: &[ShelfFile], show_ok: bool) -> String {
    let mut list_html = String::new();
    if files.is_empty() {
        list_html.push_str("<p class=\"muted\">No files parked on the NotchMonard Shelf yet.</p>");
    } else {
        for (idx, f) in files.iter().enumerate() {
            let name = html_escape(&f.name);
            if f.is_dir {
                list_html.push_str(&format!(
                    "<div class=\"item\"><div><strong>{name}</strong><div class=\"sub\">Folder</div></div><span class=\"badge\">DIR</span></div>"
                ));
            } else {
                let sz = format_bytes(f.size_bytes);
                list_html.push_str(&format!(
                    "<div class=\"item\"><div><strong>{name}</strong><div class=\"sub\">{sz}</div></div><a class=\"btn\" href=\"/download/{idx}\">Download</a></div>"
                ));
            }
        }
    }

    let ok_html = if show_ok {
        "<div class=\"ok\">Sent to PC successfully!</div>"
    } else {
        ""
    };

    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>NotchMonard Send to Phone</title>
<style>
body{{margin:0;padding:18px;font-family:-apple-system,Segoe UI,Roboto,sans-serif;background:#0d1017;color:#f8fafc}}
.wrap{{max-width:520px;margin:0 auto}}
h1{{font-size:20px;margin:0 0 12px;color:#60a5fa}}
.card{{background:#171c27;border:1px solid rgba(255,255,255,.12);border-radius:14px;padding:14px;margin-bottom:14px}}
.item{{display:flex;align-items:center;justify-content:space-between;gap:10px;padding:10px 0;border-bottom:1px solid rgba(255,255,255,.08)}}
.item:last-child{{border-bottom:none}}
.sub,.muted{{color:#94a3b8;font-size:13px}}
.btn,button{{background:#3b82f6;color:#fff;border:none;border-radius:10px;padding:9px 14px;text-decoration:none;font-weight:600;font-size:14px;cursor:pointer}}
.badge{{background:#334155;color:#cbd5e1;border-radius:8px;padding:4px 8px;font-size:12px}}
input[type=file],textarea{{width:100%;box-sizing:border-box;background:#0f141e;color:#f8fafc;border:1px solid rgba(255,255,255,.15);border-radius:10px;padding:10px;margin:8px 0}}
.ok{{background:#064e3b;border:1px solid #34d399;color:#d1fae5;padding:10px 12px;border-radius:10px;margin-bottom:14px;font-size:14px}}
</style>
</head>
<body>
<div class="wrap">
<h1>NotchMonard Shelf</h1>
{ok_html}
<div class="card">
<strong>Parked PC Files</strong>
{list_html}
</div>
<div class="card">
<strong>Send File to PC</strong>
<form method="post" action="/upload" enctype="multipart/form-data">
<input type="file" name="file" required>
<button type="submit">Upload to Shelf</button>
</form>
</div>
<div class="card">
<strong>Send Text / Link to PC Clipboard</strong>
<form method="post" action="/text">
<textarea name="text" rows="3" placeholder="Paste link or note..." required></textarea>
<button type="submit">Send to Clipboard</button>
</form>
</div>
</div>
</body>
</html>"#
    )
}
