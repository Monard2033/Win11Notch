use std::collections::HashMap;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::AppConfig;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const FX_API_URL: &str = "https://open.er-api.com/v6/latest/USD";
const REFRESH_INTERVAL_SECS: u64 = 12 * 3600;
const RETRY_COOLDOWN: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq)]
pub struct ConversionResult {
    pub amount: f64,
    pub from: String,
    pub to: String,
    pub converted: f64,
    pub rate: f64,
    pub live: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedRates {
    fetched_unix: u64,
    rates: HashMap<String, f64>,
}

#[derive(Debug, Deserialize)]
struct ErApiResponse {
    result: Option<String>,
    rates: Option<HashMap<String, f64>>,
}

struct RatesCache {
    rates: HashMap<String, f64>,
    live: bool,
    fetched_unix: u64,
    last_attempt: Option<Instant>,
    refreshing: bool,
}

static CACHE: OnceLock<Mutex<RatesCache>> = OnceLock::new();

fn baseline_rates() -> HashMap<String, f64> {
    // Baseline units per 1 USD (offline fallback).
    let pairs: &[(&str, f64)] = &[
        ("USD", 1.0),
        ("EUR", 0.92),
        ("MDL", 17.85),
        ("RON", 4.58),
        ("GBP", 0.79),
        ("UAH", 41.20),
        ("CHF", 0.88),
        ("JPY", 154.0),
        ("PLN", 3.98),
        ("CAD", 1.38),
        ("AUD", 1.52),
        ("SEK", 10.60),
        ("NOK", 10.85),
        ("CZK", 23.30),
        ("HUF", 368.0),
        ("TRY", 34.50),
        ("BGN", 1.80),
        ("BTC", 0.0000115),
        ("ETH", 0.00033),
    ];
    pairs.iter().map(|&(k, v)| (k.to_string(), v)).collect()
}

fn rates_file_path() -> PathBuf {
    AppConfig::config_dir().join("fx_rates.json")
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cache() -> &'static Mutex<RatesCache> {
    CACHE.get_or_init(|| {
        let mut rates = baseline_rates();
        let mut live = false;
        let mut fetched_unix = 0u64;

        if let Ok(raw) = fs::read_to_string(rates_file_path()) {
            if let Ok(persisted) = serde_json::from_str::<PersistedRates>(&raw) {
                if !persisted.rates.is_empty() {
                    for (code, val) in persisted.rates {
                        if val.is_finite() && val > 0.0 {
                            rates.insert(code.to_ascii_uppercase(), val);
                        }
                    }
                    fetched_unix = persisted.fetched_unix;
                    live = fetched_unix > 0;
                }
            }
        }

        Mutex::new(RatesCache {
            rates,
            live,
            fetched_unix,
            last_attempt: None,
            refreshing: false,
        })
    })
}

/// Trigger a safe, non-blocking, rate-limited background refresh of live FX rates.
/// Runs at most once every 12 hours (with a 60s cooldown between failed attempts).
pub fn refresh_rates_async() {
    let now_unix = unix_now();
    let should_spawn = if let Ok(mut guard) = cache().lock() {
        let fresh = guard.fetched_unix > 0
            && now_unix.saturating_sub(guard.fetched_unix) < REFRESH_INTERVAL_SECS;
        let cooling_down = guard
            .last_attempt
            .map(|t| t.elapsed() < RETRY_COOLDOWN)
            .unwrap_or(false);
        if guard.refreshing || fresh || cooling_down {
            false
        } else {
            guard.refreshing = true;
            guard.last_attempt = Some(Instant::now());
            true
        }
    } else {
        false
    };

    if !should_spawn {
        return;
    }

    let _ = thread::Builder::new()
        .name("nm-fx-refresh".into())
        .spawn(|| {
            let fetched = fetch_live_rates();
            if let Ok(mut guard) = cache().lock() {
                if let Some(new_rates) = fetched {
                    for (code, val) in &new_rates {
                        if val.is_finite() && *val > 0.0 {
                            guard.rates.insert(code.to_ascii_uppercase(), *val);
                        }
                    }
                    guard.fetched_unix = unix_now();
                    guard.live = true;
                    let snapshot = PersistedRates {
                        fetched_unix: guard.fetched_unix,
                        rates: guard.rates.clone(),
                    };
                    drop(guard);
                    let _ = save_rates(&snapshot);
                }
            }
            if let Ok(mut guard) = cache().lock() {
                guard.refreshing = false;
            }
        });
}

fn fetch_live_rates() -> Option<HashMap<String, f64>> {
    let out = Command::new("curl.exe")
        .args(["-fsS", "--max-time", "4", FX_API_URL])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let body = String::from_utf8(out.stdout).ok()?;
    let parsed: ErApiResponse = serde_json::from_str(&body).ok()?;
    if parsed
        .result
        .as_deref()
        .map(|r| !r.eq_ignore_ascii_case("success"))
        .unwrap_or(false)
    {
        return None;
    }
    let rates = parsed.rates?;
    if rates.is_empty() {
        None
    } else {
        Some(rates)
    }
}

fn save_rates(data: &PersistedRates) -> std::io::Result<()> {
    let dir = AppConfig::config_dir();
    fs::create_dir_all(&dir)?;
    let json = serde_json::to_string_pretty(data)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let path = rates_file_path();
    let tmp = dir.join("fx_rates.json.tmp");
    fs::write(&tmp, json)?;
    if fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&path);
        fs::rename(&tmp, &path)?;
    }
    Ok(())
}

/// Attempt to parse and evaluate a natural-language currency conversion query
/// such as `100 usd in mdl`, `50 eur to ron`, `250$ in mdl`, or `€40 mdl`.
pub fn try_convert(query: &str) -> Option<ConversionResult> {
    let (amount, from, to) = parse_currency_query(query)?;
    let (from_rate, to_rate, live) = {
        let guard = cache().lock().ok()?;
        let fr = *guard.rates.get(&from)?;
        let tr = *guard.rates.get(&to)?;
        (fr, tr, guard.live)
    };

    if from_rate <= 0.0 || to_rate <= 0.0 {
        return None;
    }

    // Lazily refresh in the background when stale (>12h).
    refresh_rates_async();

    let rate = to_rate / from_rate;
    let converted = amount * rate;

    Some(ConversionResult {
        amount,
        from,
        to,
        converted,
        rate,
        live,
    })
}

/// Format a conversion result into `(primary_display, subtitle_display)`.
/// Example: `("1 785.00 MDL", "100 USD · 1 USD = 17.85 MDL (cached)")`.
pub fn format_conversion(res: &ConversionResult) -> (String, String) {
    let converted_decimals = if res.to == "BTC" || res.to == "ETH" {
        if res.converted.abs() < 1.0 {
            6
        } else {
            4
        }
    } else if res.converted.abs() > 0.0 && res.converted.abs() < 0.01 {
        6
    } else {
        2
    };

    let primary = format!(
        "{} {}",
        format_number_spaced(res.converted, converted_decimals, false),
        res.to
    );

    let amount_str = format_amount_compact(res.amount);
    let rate_decimals = if res.rate >= 1.0 {
        2
    } else if res.rate >= 0.01 {
        4
    } else {
        6
    };
    let rate_str = format_number_spaced(res.rate, rate_decimals, true);
    let status = if res.live { "live" } else { "cached" };

    let subtitle = format!(
        "{} {} · 1 {} = {} {} ({})",
        amount_str, res.from, res.from, rate_str, res.to, status
    );

    (primary, subtitle)
}

fn format_amount_compact(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 && v.abs() < 1e15 {
        format_int_spaced(v.round() as i64)
    } else {
        format_number_spaced(v, 4, true)
    }
}

fn format_number_spaced(value: f64, decimals: usize, trim_trailing_zeros: bool) -> String {
    let neg = value < 0.0;
    let abs = value.abs();
    let formatted = format!("{abs:.decimals$}");
    let (int_part, frac_part) = match formatted.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (formatted.as_str(), None),
    };

    let spaced_int = insert_thousand_spaces(int_part);
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    out.push_str(&spaced_int);

    if let Some(frac) = frac_part {
        let kept = if trim_trailing_zeros {
            frac.trim_end_matches('0')
        } else {
            frac
        };
        if !kept.is_empty() {
            out.push('.');
            out.push_str(kept);
        }
    }
    out
}

fn format_int_spaced(v: i64) -> String {
    let neg = v < 0;
    let digits = v.unsigned_abs().to_string();
    let spaced = insert_thousand_spaces(&digits);
    if neg {
        format!("-{spaced}")
    } else {
        spaced
    }
}

fn insert_thousand_spaces(digits: &str) -> String {
    let len = digits.len();
    if len <= 3 {
        return digits.to_string();
    }
    let mut out = String::with_capacity(len + len / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

fn resolve_currency_alias(token: &str) -> Option<String> {
    let t = token.trim();
    if t.is_empty() {
        return None;
    }
    match t {
        "$" => return Some("USD".to_string()),
        "€" => return Some("EUR".to_string()),
        "£" => return Some("GBP".to_string()),
        "¥" => return Some("JPY".to_string()),
        "₴" => return Some("UAH".to_string()),
        _ => {}
    }

    let lower = t.to_ascii_lowercase();
    let mapped = match lower.as_str() {
        "usd" | "dollar" | "dollars" | "us$" => "USD",
        "eur" | "euro" | "euros" => "EUR",
        "mdl" | "lei" | "leu" => "MDL",
        "ron" => "RON",
        "gbp" | "pound" | "pounds" => "GBP",
        "uah" | "grn" | "hryvnia" => "UAH",
        "chf" => "CHF",
        "jpy" | "yen" => "JPY",
        "pln" => "PLN",
        "cad" => "CAD",
        "aud" => "AUD",
        "sek" => "SEK",
        "nok" => "NOK",
        "czk" => "CZK",
        "huf" => "HUF",
        "try" => "TRY",
        "bgn" => "BGN",
        "btc" | "bitcoin" => "BTC",
        "eth" | "ethereum" => "ETH",
        _ => {
            if t.len() == 3 && t.chars().all(|c| c.is_ascii_alphabetic()) {
                let upper = t.to_ascii_uppercase();
                let known = cache()
                    .lock()
                    .map(|g| g.rates.contains_key(&upper))
                    .unwrap_or(false);
                if known {
                    return Some(upper);
                }
            }
            return None;
        }
    };
    Some(mapped.to_string())
}

fn is_currency_symbol(ch: char) -> bool {
    matches!(ch, '$' | '€' | '£' | '¥' | '₴')
}

fn tokenize_query(query: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = query.trim().chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            i += 1;
            continue;
        }

        // Split `->` or `=` connectors cleanly.
        if ch == '=' {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            tokens.push("=".to_string());
            i += 1;
            continue;
        }
        if ch == '-' && i + 1 < chars.len() && chars[i + 1] == '>' {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            tokens.push("->".to_string());
            i += 2;
            continue;
        }

        // Split currency symbols attached to numbers (`$50`, `250$`, `€40`, `40€`).
        if is_currency_symbol(ch) {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            tokens.push(ch.to_string());
            i += 1;
            continue;
        }

        cur.push(ch);
        i += 1;
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }

    // Also split attached `<number><3-letter-code>` like `100usd` or `50.5eur`.
    let mut expanded = Vec::with_capacity(tokens.len() + 1);
    for tok in tokens {
        if let Some((num_part, cur_part)) = split_attached_number_currency(&tok) {
            expanded.push(num_part);
            expanded.push(cur_part);
        } else {
            expanded.push(tok);
        }
    }
    expanded
}

fn split_attached_number_currency(tok: &str) -> Option<(String, String)> {
    let split_idx = tok.find(|c: char| c.is_ascii_alphabetic())?;
    if split_idx == 0 {
        return None;
    }
    let (left, right) = tok.split_at(split_idx);
    if parse_amount(left).is_some() && resolve_currency_alias(right).is_some() {
        Some((left.to_string(), right.to_string()))
    } else {
        None
    }
}

fn parse_amount(tok: &str) -> Option<f64> {
    let s = tok.trim();
    if s.is_empty() || !s.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    if !s
        .chars()
        .all(|c| c.is_ascii_digit() || c == '.' || c == ',' || c == '_')
    {
        return None;
    }

    let cleaned = s.replace('_', "");
    let normalized = if cleaned.contains(',') && !cleaned.contains('.') {
        // Treat single comma with != 3 trailing digits (e.g. `12,5` or `12,50`) as decimal separator;
        // otherwise treat commas as thousands separators (`1,000`).
        let comma_count = cleaned.matches(',').count();
        if comma_count == 1 {
            let after = cleaned.split_once(',').map(|(_, r)| r).unwrap_or("");
            if after.len() == 3 {
                cleaned.replace(',', "")
            } else {
                cleaned.replace(',', ".")
            }
        } else {
            cleaned.replace(',', "")
        }
    } else {
        cleaned.replace(',', "")
    };

    let val: f64 = normalized.parse().ok()?;
    if val.is_finite() && val >= 0.0 {
        Some(val)
    } else {
        None
    }
}

fn is_connector(tok: &str) -> bool {
    matches!(
        tok.to_ascii_lowercase().as_str(),
        "in" | "to" | "into" | "as" | "->" | "="
    )
}

fn parse_currency_query(query: &str) -> Option<(f64, String, String)> {
    let tokens = tokenize_query(query);
    if tokens.len() < 3 || tokens.len() > 4 {
        return None;
    }

    // Supported shapes:
    // A) `<amount> <from> [in|to|->|=] <to>`
    // B) `<symbol> <amount> [in|to|->|=] <to>`  (e.g. `$50 to mdl`, `€40 mdl`)
    let (amount, from, rest) = if let Some(amt) = parse_amount(&tokens[0]) {
        let from_cur = resolve_currency_alias(&tokens[1])?;
        (amt, from_cur, &tokens[2..])
    } else if tokens[0].chars().count() == 1 && is_currency_symbol(tokens[0].chars().next()?) {
        let from_cur = resolve_currency_alias(&tokens[0])?;
        let amt = parse_amount(&tokens[1])?;
        (amt, from_cur, &tokens[2..])
    } else {
        return None;
    };

    let to_tok = match rest {
        [target] => target.as_str(),
        [conn, target] if is_connector(conn) => target.as_str(),
        _ => return None,
    };

    let to = resolve_currency_alias(to_tok)?;
    Some((amount, from, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_standard_queries() {
        let res = try_convert("100 usd in mdl").expect("100 usd in mdl");
        assert_eq!(res.from, "USD");
        assert_eq!(res.to, "MDL");
        assert!((res.amount - 100.0).abs() < 1e-9);
        assert!(res.converted > 1000.0);

        let res2 = try_convert("12.5 eur to ron").expect("12.5 eur to ron");
        assert_eq!(res2.from, "EUR");
        assert_eq!(res2.to, "RON");
        assert!((res2.amount - 12.5).abs() < 1e-9);
        assert!(res2.converted > 50.0);

        let res3 = try_convert("12,5 eur -> ron").expect("comma decimal");
        assert!((res3.amount - 12.5).abs() < 1e-9);
        assert_eq!(res3.to, "RON");
    }

    #[test]
    fn converts_symbol_and_compact_queries() {
        let res1 = try_convert("$50 to mdl").expect("$50 to mdl");
        assert_eq!(res1.from, "USD");
        assert_eq!(res1.to, "MDL");
        assert!((res1.amount - 50.0).abs() < 1e-9);

        let res2 = try_convert("250$ in mdl").expect("250$ in mdl");
        assert_eq!(res2.from, "USD");
        assert_eq!(res2.to, "MDL");
        assert!((res2.amount - 250.0).abs() < 1e-9);

        let res3 = try_convert("€40 mdl").expect("€40 mdl");
        assert_eq!(res3.from, "EUR");
        assert_eq!(res3.to, "MDL");
        assert!((res3.amount - 40.0).abs() < 1e-9);

        let res4 = try_convert("100usd in eur").expect("attached code");
        assert_eq!(res4.from, "USD");
        assert_eq!(res4.to, "EUR");
    }

    #[test]
    fn rejects_non_currency_queries() {
        assert!(try_convert("").is_none());
        assert!(try_convert("hello world").is_none());
        assert!(try_convert("100").is_none());
        assert!(try_convert("100 files in folder").is_none());
        assert!(try_convert("2026 in review").is_none());
        assert!(try_convert("100 usd in mdl extra words").is_none());
        assert!(try_convert("notepad.exe").is_none());
    }

    #[test]
    fn formats_conversion_output_cleanly() {
        let res = ConversionResult {
            amount: 100.0,
            from: "USD".into(),
            to: "MDL".into(),
            converted: 1785.0,
            rate: 17.85,
            live: false,
        };
        let (primary, subtitle) = format_conversion(&res);
        assert_eq!(primary, "1 785.00 MDL");
        assert_eq!(subtitle, "100 USD · 1 USD = 17.85 MDL (cached)");

        let live_res = ConversionResult { live: true, ..res };
        let (_, live_sub) = format_conversion(&live_res);
        assert!(live_sub.ends_with("(live)"));
    }
}
