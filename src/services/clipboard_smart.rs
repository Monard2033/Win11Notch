use chrono::{DateTime, Local, Utc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SmartKind {
    Url,
    Email,
    ColorHex,
    Json,
    Base64,
    UrlEncoded,
    UnixTimestamp,
    FilePath,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmartAction {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: SmartKind,
    pub result_preview: String,
}

/// Detect the primary semantic type of a clipboard snippet.
pub fn detect_kind(text: &str) -> Option<SmartKind> {
    let s = text.trim();
    if s.is_empty() {
        return None;
    }

    if parse_hex_color(s).is_some() {
        return Some(SmartKind::ColorHex);
    }
    if is_url(s) {
        return Some(SmartKind::Url);
    }
    if is_email(s) {
        return Some(SmartKind::Email);
    }
    if is_json(s) {
        return Some(SmartKind::Json);
    }
    if parse_unix_timestamp(s).is_some() {
        return Some(SmartKind::UnixTimestamp);
    }
    if is_file_path(s) {
        return Some(SmartKind::FilePath);
    }
    if is_url_encoded(s) {
        return Some(SmartKind::UrlEncoded);
    }
    if decode_plausible_base64(s).is_some() {
        return Some(SmartKind::Base64);
    }

    None
}

/// Return a short badge tag and kind suitable for compact clipboard rows.
pub fn badge_for(text: &str) -> Option<(&'static str, SmartKind)> {
    let kind = detect_kind(text)?;
    let label = match kind {
        SmartKind::Url => "URL",
        SmartKind::Email => "EMAIL",
        SmartKind::ColorHex => "HEX",
        SmartKind::Json => "JSON",
        SmartKind::Base64 => "B64",
        SmartKind::UrlEncoded => "URL%",
        SmartKind::UnixTimestamp => "TIME",
        SmartKind::FilePath => "PATH",
    };
    Some((label, kind))
}

/// List all instant smart actions available for `text` along with compact previews.
pub fn actions_for(text: &str) -> Vec<SmartAction> {
    let s = text.trim();
    let Some(kind) = detect_kind(s) else {
        return Vec::new();
    };

    let mut actions = Vec::new();
    match kind {
        SmartKind::Url => {
            if let Some(res) = apply_action(s, "open_url") {
                actions.push(SmartAction {
                    id: "open_url",
                    label: "Open URL",
                    kind: SmartKind::Url,
                    result_preview: preview_compact(&res, 56),
                });
            }
            if is_url_encoded(s) {
                if let Some(decoded) = apply_action(s, "url_decode") {
                    actions.push(SmartAction {
                        id: "url_decode",
                        label: "URL Decode",
                        kind: SmartKind::UrlEncoded,
                        result_preview: preview_compact(&decoded, 56),
                    });
                }
            }
        }
        SmartKind::Email => {
            if let Some(res) = apply_action(s, "mailto") {
                actions.push(SmartAction {
                    id: "mailto",
                    label: "Compose Email",
                    kind: SmartKind::Email,
                    result_preview: preview_compact(&res, 56),
                });
            }
        }
        SmartKind::ColorHex => {
            if let Some(rgb) = apply_action(s, "to_rgb") {
                actions.push(SmartAction {
                    id: "to_rgb",
                    label: "Copy RGB",
                    kind: SmartKind::ColorHex,
                    result_preview: preview_compact(&rgb, 56),
                });
            }
            if let Some(hsl) = apply_action(s, "to_hsl") {
                actions.push(SmartAction {
                    id: "to_hsl",
                    label: "Copy HSL",
                    kind: SmartKind::ColorHex,
                    result_preview: preview_compact(&hsl, 56),
                });
            }
        }
        SmartKind::Json => {
            if let Some(pretty) = apply_action(s, "json_pretty") {
                actions.push(SmartAction {
                    id: "json_pretty",
                    label: "Pretty JSON",
                    kind: SmartKind::Json,
                    result_preview: preview_compact(&pretty, 56),
                });
            }
            if let Some(mini) = apply_action(s, "json_minify") {
                actions.push(SmartAction {
                    id: "json_minify",
                    label: "Minify JSON",
                    kind: SmartKind::Json,
                    result_preview: preview_compact(&mini, 56),
                });
            }
        }
        SmartKind::Base64 => {
            if let Some(decoded) = apply_action(s, "b64_decode") {
                actions.push(SmartAction {
                    id: "b64_decode",
                    label: "Decode Base64",
                    kind: SmartKind::Base64,
                    result_preview: preview_compact(&decoded, 56),
                });
            }
        }
        SmartKind::UrlEncoded => {
            if let Some(decoded) = apply_action(s, "url_decode") {
                actions.push(SmartAction {
                    id: "url_decode",
                    label: "URL Decode",
                    kind: SmartKind::UrlEncoded,
                    result_preview: preview_compact(&decoded, 56),
                });
            }
        }
        SmartKind::UnixTimestamp => {
            if let Some(formatted) = apply_action(s, "ts_date") {
                actions.push(SmartAction {
                    id: "ts_date",
                    label: "Epoch -> Date",
                    kind: SmartKind::UnixTimestamp,
                    result_preview: preview_compact(&formatted, 56),
                });
            }
        }
        SmartKind::FilePath => {
            if let Some(flipped) = apply_action(s, "flip_slashes") {
                actions.push(SmartAction {
                    id: "flip_slashes",
                    label: "Flip \\ /",
                    kind: SmartKind::FilePath,
                    result_preview: preview_compact(&flipped, 56),
                });
            }
        }
    }

    actions
}

/// Apply a smart transformation by `action_id` to `text`.
pub fn apply_action(text: &str, action_id: &str) -> Option<String> {
    let s = text.trim();
    if s.is_empty() {
        return None;
    }

    match action_id {
        "open_url" => is_url(s).then(|| s.to_string()),
        "mailto" => is_email(s).then(|| format!("mailto:{s}")),
        "to_rgb" => {
            let (r, g, b, a) = parse_hex_color(s)?;
            if let Some(alpha) = a {
                let af = (alpha as f64 / 255.0 * 100.0).round() / 100.0;
                Some(format!("rgba({r}, {g}, {b}, {af:.2})"))
            } else {
                Some(format!("rgb({r}, {g}, {b})"))
            }
        }
        "to_hsl" => {
            let (r, g, b, a) = parse_hex_color(s)?;
            let (h, sat, light) = rgb_to_hsl(r, g, b);
            if let Some(alpha) = a {
                let af = (alpha as f64 / 255.0 * 100.0).round() / 100.0;
                Some(format!("hsla({h}, {sat}%, {light}%, {af:.2})"))
            } else {
                Some(format!("hsl({h}, {sat}%, {light}%)"))
            }
        }
        "json_pretty" => {
            if !is_json(s) {
                return None;
            }
            let val: serde_json::Value = serde_json::from_str(s).ok()?;
            serde_json::to_string_pretty(&val).ok()
        }
        "json_minify" => {
            if !is_json(s) {
                return None;
            }
            let val: serde_json::Value = serde_json::from_str(s).ok()?;
            serde_json::to_string(&val).ok()
        }
        "b64_decode" => decode_plausible_base64(s),
        "url_decode" => percent_decode(s).filter(|decoded| decoded != s),
        "ts_date" => {
            let utc_dt = parse_unix_timestamp(s)?;
            let local_dt = utc_dt.with_timezone(&Local);
            Some(format!(
                "{} (UTC {})",
                local_dt.format("%Y-%m-%d %H:%M:%S"),
                utc_dt.format("%Y-%m-%dT%H:%M:%SZ")
            ))
        }
        "flip_slashes" => {
            if !is_file_path(s) {
                return None;
            }
            let unquoted = strip_surrounding_quotes(s);
            let flipped = if unquoted.contains('\\') {
                unquoted.replace('\\', "/")
            } else {
                unquoted.replace('/', "\\")
            };
            Some(flipped)
        }
        _ => None,
    }
}

fn preview_compact(text: &str, max_chars: usize) -> String {
    let single_line: String = text
        .chars()
        .map(|c| {
            if c == '\n' || c == '\r' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let trimmed = single_line.trim();
    let count = trimmed.chars().count();
    if count <= max_chars {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn strip_surrounding_quotes(s: &str) -> &str {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        &s[1..s.len() - 1]
    } else if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn is_url(s: &str) -> bool {
    if s.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if let Some(r) = lower.strip_prefix("http://") {
        r
    } else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_no_port = host.split(':').next().unwrap_or("");
    !host_no_port.is_empty()
        && (host_no_port == "localhost" || host_no_port.contains('.'))
        && !host_no_port.starts_with('.')
        && !host_no_port.ends_with('.')
}

fn is_email(s: &str) -> bool {
    if s.len() > 254 || s.chars().any(|c| c.is_whitespace()) {
        return false;
    }
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    if local.is_empty()
        || domain.is_empty()
        || domain.contains('@')
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
    {
        return false;
    }
    let local_ok = local
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-'));
    if !local_ok {
        return false;
    }

    let labels: Vec<&str> = domain.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let tld = *labels.last().unwrap_or(&"");
    if tld.len() < 2 || !tld.chars().all(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    labels.iter().all(|lbl| {
        !lbl.is_empty()
            && !lbl.starts_with('-')
            && !lbl.ends_with('-')
            && lbl.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

fn parse_hex_color(s: &str) -> Option<(u8, u8, u8, Option<u8>)> {
    let hex = s.strip_prefix('#')?;
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some((r, g, b, None))
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some((r, g, b, None))
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some((r, g, b, Some(a)))
        }
        _ => None,
    }
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (u16, u8, u8) {
    let rf = r as f64 / 255.0;
    let gf = g as f64 / 255.0;
    let bf = b as f64 / 255.0;

    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let l = (max + min) / 2.0;

    let (h, s) = if delta.abs() < 1e-12 {
        (0.0, 0.0)
    } else {
        let s = delta / (1.0 - (2.0 * l - 1.0).abs());
        let mut h = if (max - rf).abs() < 1e-12 {
            ((gf - bf) / delta) % 6.0
        } else if (max - gf).abs() < 1e-12 {
            (bf - rf) / delta + 2.0
        } else {
            (rf - gf) / delta + 4.0
        };
        h *= 60.0;
        if h < 0.0 {
            h += 360.0;
        }
        (h, s)
    };

    (
        (h.round() as u16) % 360,
        (s * 100.0).round().clamp(0.0, 100.0) as u8,
        (l * 100.0).round().clamp(0.0, 100.0) as u8,
    )
}

fn is_json(s: &str) -> bool {
    let looks_like_container =
        (s.starts_with('{') && s.ends_with('}')) || (s.starts_with('[') && s.ends_with(']'));
    looks_like_container && serde_json::from_str::<serde_json::Value>(s).is_ok()
}

fn parse_unix_timestamp(s: &str) -> Option<DateTime<Utc>> {
    // Plausible range: 2000-01-01T00:00:00Z ..= 2100-01-01T00:00:00Z
    const MIN_SECS: i64 = 946_684_800;
    const MAX_SECS: i64 = 4_102_444_800;

    if !s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }

    match s.len() {
        10 => {
            let secs: i64 = s.parse().ok()?;
            if (MIN_SECS..=MAX_SECS).contains(&secs) {
                DateTime::from_timestamp(secs, 0)
            } else {
                None
            }
        }
        13 => {
            let ms: i64 = s.parse().ok()?;
            let secs = ms / 1000;
            if (MIN_SECS..=MAX_SECS).contains(&secs) {
                DateTime::from_timestamp_millis(ms)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn is_file_path(s: &str) -> bool {
    let p = strip_surrounding_quotes(s);
    if p.len() < 3 || p.contains('\n') || p.contains('\r') {
        return false;
    }
    let bytes = p.as_bytes();

    // Windows drive path: C:\... or C:/...
    if bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return !p.contains("://");
    }

    // Windows UNC path: \\server\share
    if let Some(rest) = p.strip_prefix(r"\\") {
        if let Some((server, share)) = rest.split_once('\\') {
            return !server.is_empty()
                && !share.is_empty()
                && !server.chars().any(|c| c.is_whitespace());
        }
    }

    // Unix absolute path with at least 2 slashes (e.g. /usr/local/bin), excluding short slash commands.
    if p.starts_with('/') && !p.starts_with("//") && p.matches('/').count() >= 2 {
        return !p.contains("://") && !p.contains('%');
    }

    false
}

fn is_url_encoded(s: &str) -> bool {
    if !s.contains('%') {
        return false;
    }
    let bytes = s.as_bytes();
    let mut has_escape = false;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 < bytes.len()
                && bytes[i + 1].is_ascii_hexdigit()
                && bytes[i + 2].is_ascii_hexdigit()
            {
                has_escape = true;
                i += 3;
                continue;
            }
        }
        i += 1;
    }
    has_escape && percent_decode(s).map(|d| d != s).unwrap_or(false)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// Pure Base64 decoder (supports standard `+/` and URL-safe `-_` alphabets).
fn decode_base64_bytes(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return None;
    }

    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    let mut chunks = bytes.chunks_exact(4).peekable();

    while let Some(chunk) = chunks.next() {
        let is_last = chunks.peek().is_none();
        let pad_count = chunk.iter().rev().take_while(|&&b| b == b'=').count();
        if pad_count > 2 || (pad_count > 0 && !is_last) {
            return None;
        }
        // Padding '=' may only appear in trailing positions of the final quartet.
        for &b in &chunk[..4 - pad_count] {
            if b == b'=' {
                return None;
            }
        }

        let v0 = b64_val(chunk[0])?;
        let v1 = b64_val(chunk[1])?;
        let v2 = if pad_count >= 2 {
            0
        } else {
            b64_val(chunk[2])?
        };
        let v3 = if pad_count >= 1 {
            0
        } else {
            b64_val(chunk[3])?
        };

        out.push((v0 << 2) | (v1 >> 4));
        if pad_count < 2 {
            out.push(((v1 & 0x0F) << 4) | (v2 >> 2));
        }
        if pad_count < 1 {
            out.push(((v2 & 0x03) << 6) | v3);
        }
    }

    Some(out)
}

#[inline]
fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    }
}

fn decode_plausible_base64(s: &str) -> Option<String> {
    if s.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    let has_padding = s.ends_with('=');
    let has_b64_sym = s.bytes().any(|b| matches!(b, b'+' | b'/' | b'-' | b'_'));

    // Require >= 8 chars with padding or >= 12 chars without padding to avoid short words.
    if has_padding {
        if s.len() < 8 {
            return None;
        }
    } else if s.len() < 12 {
        return None;
    }

    // Without padding or base64 symbols, require mixed character classes so plain English words
    // or all-digit/all-lowercase identifiers never false-positive.
    if !has_padding && !has_b64_sym {
        let has_upper = s.bytes().any(|b| b.is_ascii_uppercase());
        let has_lower = s.bytes().any(|b| b.is_ascii_lowercase());
        let has_digit = s.bytes().any(|b| b.is_ascii_digit());
        let classes = (has_upper as u8) + (has_lower as u8) + (has_digit as u8);
        if classes < 2 {
            return None;
        }
    }

    let decoded_bytes = decode_base64_bytes(s)?;
    if decoded_bytes.len() < 3 {
        return None;
    }

    let decoded = String::from_utf8(decoded_bytes).ok()?;
    let total_chars = decoded.chars().count();
    if total_chars < 3 {
        return None;
    }

    // Reject control characters (except common whitespace) and non-printable binary noise.
    let mut printable = 0usize;
    let mut has_alnum = false;
    for ch in decoded.chars() {
        if ch == '\0' || (ch.is_control() && !matches!(ch, '\n' | '\r' | '\t')) {
            return None;
        }
        if !ch.is_control() || matches!(ch, '\n' | '\r' | '\t') {
            printable += 1;
        }
        if ch.is_alphanumeric() {
            has_alnum = true;
        }
    }

    if !has_alnum || printable * 10 < total_chars * 9 {
        return None;
    }

    Some(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_and_transforms_url_and_email() {
        assert_eq!(
            detect_kind("https://example.com/path?q=1"),
            Some(SmartKind::Url)
        );
        assert_eq!(
            badge_for("https://example.com/path"),
            Some(("URL", SmartKind::Url))
        );
        assert_eq!(
            apply_action("https://example.com/path", "open_url").as_deref(),
            Some("https://example.com/path")
        );

        assert_eq!(
            detect_kind("user.name+tag@example.md"),
            Some(SmartKind::Email)
        );
        assert_eq!(
            badge_for("user@example.md"),
            Some(("EMAIL", SmartKind::Email))
        );
        assert_eq!(
            apply_action("user@example.md", "mailto").as_deref(),
            Some("mailto:user@example.md")
        );
    }

    #[test]
    fn detects_and_transforms_hex_colors() {
        assert_eq!(detect_kind("#3B82F6"), Some(SmartKind::ColorHex));
        assert_eq!(badge_for("#3B82F6"), Some(("HEX", SmartKind::ColorHex)));
        assert_eq!(
            apply_action("#3B82F6", "to_rgb").as_deref(),
            Some("rgb(59, 130, 246)")
        );
        assert_eq!(
            apply_action("#FF0000", "to_hsl").as_deref(),
            Some("hsl(0, 100%, 50%)")
        );
        assert_eq!(
            apply_action("#0f8", "to_rgb").as_deref(),
            Some("rgb(0, 255, 136)")
        );

        let actions = actions_for("#3B82F6");
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].id, "to_rgb");
        assert_eq!(actions[1].id, "to_hsl");
    }

    #[test]
    fn detects_and_transforms_json() {
        let raw = r#"{"b":2,"a":[1,true]}"#;
        assert_eq!(detect_kind(raw), Some(SmartKind::Json));
        assert_eq!(badge_for(raw), Some(("JSON", SmartKind::Json)));

        let pretty = apply_action(raw, "json_pretty").expect("pretty");
        assert!(pretty.contains('\n'));
        let minified = apply_action(&pretty, "json_minify").expect("minify");
        assert!(!minified.contains('\n'));
    }

    #[test]
    fn detects_and_transforms_base64_without_false_positives() {
        // "hello world" -> "aGVsbG8gd29ybGQ="
        assert_eq!(detect_kind("aGVsbG8gd29ybGQ="), Some(SmartKind::Base64));
        assert_eq!(
            badge_for("aGVsbG8gd29ybGQ="),
            Some(("B64", SmartKind::Base64))
        );
        assert_eq!(
            apply_action("aGVsbG8gd29ybGQ=", "b64_decode").as_deref(),
            Some("hello world")
        );

        // Unpadded base64 for `{"key":"value"}` -> "eyJrZXkiOiJ2YWx1ZSJ9"
        assert_eq!(detect_kind("eyJrZXkiOiJ2YWx1ZSJ9"), Some(SmartKind::Base64));
        assert_eq!(
            apply_action("eyJrZXkiOiJ2YWx1ZSJ9", "b64_decode").as_deref(),
            Some(r#"{"key":"value"}"#)
        );

        // False-positive avoidance on normal words / identifiers / numbers:
        assert_eq!(detect_kind("Password"), None);
        assert_eq!(detect_kind("authentication"), None);
        assert_eq!(detect_kind("CONFIGURATION"), None);
        assert_eq!(detect_kind("ApplicationState"), None);
        assert_eq!(detect_kind("HelloWorld123456"), None);
        assert_eq!(detect_kind("123456789012"), None);
    }

    #[test]
    fn detects_and_transforms_url_encoded_strings() {
        let enc = "hello%20world%21%20%E2%9C%93";
        assert_eq!(detect_kind(enc), Some(SmartKind::UrlEncoded));
        assert_eq!(badge_for(enc), Some(("URL%", SmartKind::UrlEncoded)));
        assert_eq!(
            apply_action(enc, "url_decode").as_deref(),
            Some("hello world! ✓")
        );

        // Plain percent without hex escapes should not trigger
        assert_eq!(detect_kind("100% done"), None);
    }

    #[test]
    fn detects_and_transforms_unix_timestamps() {
        // 2024-01-01T00:00:00Z = 1704067200
        assert_eq!(detect_kind("1704067200"), Some(SmartKind::UnixTimestamp));
        assert_eq!(
            badge_for("1704067200"),
            Some(("TIME", SmartKind::UnixTimestamp))
        );
        let formatted = apply_action("1704067200", "ts_date").expect("ts_date");
        assert!(formatted.contains("2024-01-01T00:00:00Z"));

        // Milliseconds
        assert_eq!(detect_kind("1704067200000"), Some(SmartKind::UnixTimestamp));
        let formatted_ms = apply_action("1704067200000", "ts_date").expect("ts_date ms");
        assert!(formatted_ms.contains("2024-01-01T00:00:00Z"));

        // Out of plausible range (1970 or 9999999999)
        assert_eq!(detect_kind("1234567890"), Some(SmartKind::UnixTimestamp)); // 2009
        assert_eq!(detect_kind("0000000001"), None);
        assert_eq!(detect_kind("9999999999"), None);
    }

    #[test]
    fn detects_and_flips_file_paths() {
        let win_path = r"C:\Users\Monard\Documents\main.rs";
        assert_eq!(detect_kind(win_path), Some(SmartKind::FilePath));
        assert_eq!(badge_for(win_path), Some(("PATH", SmartKind::FilePath)));
        assert_eq!(
            apply_action(win_path, "flip_slashes").as_deref(),
            Some("C:/Users/Monard/Documents/main.rs")
        );

        let unix_path = "C:/Users/Monard/Documents/main.rs";
        assert_eq!(detect_kind(unix_path), Some(SmartKind::FilePath));
        assert_eq!(
            apply_action(unix_path, "flip_slashes").as_deref(),
            Some(r"C:\Users\Monard\Documents\main.rs")
        );
    }
}
