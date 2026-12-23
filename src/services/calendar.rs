use std::fs;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone, Utc};
use serde::Deserialize;

use crate::config::AppConfig;
use crate::services::{should_quit, sleep_interruptible};
use crate::state::AppState;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const REFRESH_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    pub title: String,
    pub start_local: DateTime<Local>,
    pub end_local: DateTime<Local>,
    pub all_day: bool,
    pub location: String,
}

#[derive(Debug, Default)]
struct CalendarCache {
    events: Vec<CalendarEvent>,
    last_refresh: Option<Instant>,
    refreshing: bool,
}

static CACHE: OnceLock<Mutex<CalendarCache>> = OnceLock::new();

fn cache() -> &'static Mutex<CalendarCache> {
    CACHE.get_or_init(|| Mutex::new(CalendarCache::default()))
}

/// Spawn the background calendar worker that refreshes Windows local appointments
/// and optional `.ics` files every 5 minutes.
pub fn spawn(state: AppState) {
    let _ = thread::Builder::new()
        .name("nm-calendar".into())
        .spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_loop(state);
            }));
        });
}

fn run_loop(state: AppState) {
    // Initial sync shortly after startup so UI boot stays snappy.
    if sleep_interruptible(&state, Duration::from_millis(600)) {
        return;
    }

    loop {
        if should_quit(&state) {
            break;
        }
        perform_refresh();
        if sleep_interruptible(&state, REFRESH_INTERVAL) {
            break;
        }
    }
}

/// Trigger an asynchronous background refresh of calendar events.
pub fn refresh_now() {
    let should_spawn = if let Ok(mut guard) = cache().lock() {
        if guard.refreshing {
            false
        } else {
            guard.refreshing = true;
            true
        }
    } else {
        false
    };

    if !should_spawn {
        return;
    }

    let _ = thread::Builder::new()
        .name("nm-calendar-refresh".into())
        .spawn(|| {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let events = collect_all_events();
                if let Ok(mut guard) = cache().lock() {
                    guard.events = events;
                    guard.last_refresh = Some(Instant::now());
                    guard.refreshing = false;
                }
            }));
            // Ensure flag is cleared even if panic occurred above.
            if let Ok(mut guard) = cache().lock() {
                guard.refreshing = false;
            }
        });
}

fn perform_refresh() {
    let can_run = if let Ok(mut guard) = cache().lock() {
        if guard.refreshing {
            false
        } else {
            guard.refreshing = true;
            true
        }
    } else {
        false
    };

    if !can_run {
        return;
    }

    let events = collect_all_events();
    if let Ok(mut guard) = cache().lock() {
        guard.events = events;
        guard.last_refresh = Some(Instant::now());
        guard.refreshing = false;
    }
}

fn ensure_fresh_if_stale() {
    let stale = if let Ok(guard) = cache().lock() {
        !guard.refreshing
            && match guard.last_refresh {
                None => true,
                Some(ts) => ts.elapsed() >= REFRESH_INTERVAL,
            }
    } else {
        false
    };
    if stale {
        refresh_now();
    }
}

fn snapshot_events() -> Vec<CalendarEvent> {
    ensure_fresh_if_stale();
    cache().lock().map(|g| g.events.clone()).unwrap_or_default()
}

/// Return all cached events overlapping the given `(year, month)` (`month` in `1..=12`).
pub fn events_for_month(year: i32, month: u32) -> Vec<CalendarEvent> {
    let Some(first_day) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return Vec::new();
    };
    let next_month_first = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    };
    let Some(last_day) = next_month_first.and_then(|d| d.pred_opt()) else {
        return Vec::new();
    };

    let events = snapshot_events();
    filter_events_overlapping_range(&events, first_day, last_day)
}

/// Return all cached events occurring on `date`.
pub fn events_for_day(date: NaiveDate) -> Vec<CalendarEvent> {
    let events = snapshot_events();
    filter_events_overlapping_range(&events, date, date)
}

/// Return the earliest upcoming event starting within `0..=within_minutes` minutes
/// and not already ended, together with `minutes_until_start`.
pub fn next_upcoming_event(within_minutes: i64) -> Option<(CalendarEvent, i64)> {
    let events = snapshot_events();
    next_upcoming_in(&events, Local::now(), within_minutes)
}

fn event_inclusive_dates(ev: &CalendarEvent) -> (NaiveDate, NaiveDate) {
    let start_date = ev.start_local.date_naive();
    let mut end_date = ev.end_local.date_naive();
    // ICS and Windows all-day / midnight-ending events use exclusive end at 00:00:00.
    if ev.end_local > ev.start_local
        && ev.end_local.time() == NaiveTime::MIN
        && end_date > start_date
    {
        if let Some(prev) = end_date.pred_opt() {
            end_date = prev;
        }
    }
    if end_date < start_date {
        end_date = start_date;
    }
    (start_date, end_date)
}

fn filter_events_overlapping_range(
    events: &[CalendarEvent],
    range_start: NaiveDate,
    range_end: NaiveDate,
) -> Vec<CalendarEvent> {
    let mut out: Vec<CalendarEvent> = events
        .iter()
        .filter(|ev| {
            let (s, e) = event_inclusive_dates(ev);
            s <= range_end && e >= range_start
        })
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        a.start_local
            .cmp(&b.start_local)
            .then_with(|| a.title.cmp(&b.title))
    });
    out
}

fn next_upcoming_in(
    events: &[CalendarEvent],
    now: DateTime<Local>,
    within_minutes: i64,
) -> Option<(CalendarEvent, i64)> {
    if within_minutes < 0 {
        return None;
    }
    let max_secs = within_minutes.saturating_mul(60);
    let mut best: Option<(CalendarEvent, i64)> = None;

    for ev in events {
        if ev.end_local <= now {
            continue;
        }
        let diff_secs = (ev.start_local - now).num_seconds();
        if diff_secs < 0 || diff_secs > max_secs {
            continue;
        }
        let mins_until = diff_secs / 60;
        let replace = match &best {
            None => true,
            Some((cur_ev, _)) => ev.start_local < cur_ev.start_local,
        };
        if replace {
            best = Some((ev.clone(), mins_until));
        }
    }

    best
}

fn collect_all_events() -> Vec<CalendarEvent> {
    let mut all = fetch_windows_appointments();
    all.extend(load_local_ics_files());

    all.sort_by(|a, b| {
        a.start_local
            .cmp(&b.start_local)
            .then_with(|| a.end_local.cmp(&b.end_local))
            .then_with(|| a.title.cmp(&b.title))
    });
    all.dedup_by(|a, b| {
        a.start_local == b.start_local
            && a.end_local == b.end_local
            && a.title.eq_ignore_ascii_case(&b.title)
    });
    all
}

#[derive(Debug, Deserialize)]
struct PsAppointmentDto {
    title: Option<String>,
    start_iso: Option<String>,
    duration_sec: Option<i64>,
    all_day: Option<bool>,
    location: Option<String>,
}

fn fetch_windows_appointments() -> Vec<CalendarEvent> {
    // Lightweight single-shot PowerShell WinRT query against Windows AppointmentStore.
    // Fails silently (empty output) when calendar permission is disabled or WinRT assembly unavailable.
    const PS_SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
try {
    Add-Type -AssemblyName System.Runtime.WindowsRuntime | Out-Null
    $asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
        $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
    })[0]
    function Await-WinRt($op, $resultType) {
        $t = $asTaskGeneric.MakeGenericMethod($resultType).Invoke($null, @($op))
        $t.Wait(4000) | Out-Null
        if ($t.IsCompleted -and -not $t.IsFaulted -and -not $t.IsCanceled) { return $t.Result }
        return $null
    }
    $null = [Windows.ApplicationModel.Appointments.AppointmentManager,Windows.ApplicationModel.Appointments,ContentType=WindowsRuntime]
    $null = [Windows.ApplicationModel.Appointments.AppointmentStore,Windows.ApplicationModel.Appointments,ContentType=WindowsRuntime]
    $null = [Windows.ApplicationModel.Appointments.AppointmentStoreAccessType,Windows.ApplicationModel.Appointments,ContentType=WindowsRuntime]
    $null = [Windows.ApplicationModel.Appointments.Appointment,Windows.ApplicationModel.Appointments,ContentType=WindowsRuntime]
    $storeOp = [Windows.ApplicationModel.Appointments.AppointmentManager]::RequestStoreAsync([Windows.ApplicationModel.Appointments.AppointmentStoreAccessType]::AllCalendarsReadOnly)
    $store = Await-WinRt $storeOp ([Windows.ApplicationModel.Appointments.AppointmentStore])
    if ($null -eq $store) { exit 0 }
    $start = [System.DateTimeOffset]::Now.Date.AddDays(-35)
    $span = [System.TimeSpan]::FromDays(95)
    $listType = [System.Collections.Generic.IReadOnlyList`1].MakeGenericType([Windows.ApplicationModel.Appointments.Appointment])
    $appts = Await-WinRt ($store.FindAppointmentsAsync($start, $span)) $listType
    if ($null -eq $appts) { exit 0 }
    $out = @()
    foreach ($a in $appts) {
        $out += [PSCustomObject]@{
            title = [string]$a.Subject
            start_iso = $a.StartTime.ToString('o')
            duration_sec = [int64]$a.Duration.TotalSeconds
            all_day = [bool]$a.AllDay
            location = [string]$a.Location
        }
    }
    if ($out.Count -gt 0) {
        ConvertTo-Json -InputObject @($out) -Compress -Depth 3
    }
} catch {}
"#;

    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            PS_SCRIPT,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let Ok(out) = output else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }

    let raw = String::from_utf8_lossy(&out.stdout);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    // PowerShell may emit a single JSON object or an array.
    let items: Vec<PsAppointmentDto> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed).unwrap_or_default()
    } else if trimmed.starts_with('{') {
        serde_json::from_str::<PsAppointmentDto>(trimmed)
            .map(|one| vec![one])
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let mut events = Vec::with_capacity(items.len());
    for dto in items {
        let Some(start_iso) = dto.start_iso.as_deref() else {
            continue;
        };
        let Ok(parsed) = DateTime::parse_from_rfc3339(start_iso.trim()) else {
            continue;
        };
        let start_local = parsed.with_timezone(&Local);
        let all_day = dto.all_day.unwrap_or(false);
        let default_dur = if all_day { 86_400 } else { 3_600 };
        let dur_secs = dto.duration_sec.unwrap_or(default_dur).max(0);
        let end_local =
            start_local + TimeDelta::seconds(if dur_secs > 0 { dur_secs } else { default_dur });
        let title = dto.title.unwrap_or_default().trim().to_string();
        let title = if title.is_empty() {
            "(No title)".to_string()
        } else {
            title
        };
        let location = dto.location.unwrap_or_default().trim().to_string();
        events.push(CalendarEvent {
            title,
            start_local,
            end_local,
            all_day,
            location,
        });
    }
    events
}

fn calendar_ics_dir() -> PathBuf {
    AppConfig::config_dir().join("calendar")
}

fn load_local_ics_files() -> Vec<CalendarEvent> {
    let dir = calendar_ics_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut events = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_ics = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("ics"))
            .unwrap_or(false);
        if !is_ics {
            continue;
        }
        if let Ok(raw) = fs::read_to_string(&path) {
            events.extend(parse_ics_events(&raw));
        }
    }
    events
}

/// Pure RFC 5545 iCalendar (`.ics`) VEVENT parser.
pub fn parse_ics_events(raw: &str) -> Vec<CalendarEvent> {
    let unfolded = unfold_ics_lines(raw);
    let mut events = Vec::new();

    let mut in_event = false;
    let mut summary = String::new();
    let mut location = String::new();
    let mut start: Option<(DateTime<Local>, bool)> = None;
    let mut end: Option<(DateTime<Local>, bool)> = None;
    let mut duration: Option<TimeDelta> = None;

    for line in unfolded {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("BEGIN:VEVENT") {
            in_event = true;
            summary.clear();
            location.clear();
            start = None;
            end = None;
            duration = None;
            continue;
        }
        if trimmed.eq_ignore_ascii_case("END:VEVENT") {
            if in_event {
                if let Some((start_local, all_day)) = start.take() {
                    let end_local = if let Some((e, _)) = end.take() {
                        if e >= start_local {
                            e
                        } else {
                            start_local + default_event_duration(all_day)
                        }
                    } else if let Some(dur) = duration.take() {
                        start_local + dur
                    } else {
                        start_local + default_event_duration(all_day)
                    };
                    let title = if summary.trim().is_empty() {
                        "(No title)".to_string()
                    } else {
                        summary.trim().to_string()
                    };
                    events.push(CalendarEvent {
                        title,
                        start_local,
                        end_local,
                        all_day,
                        location: location.trim().to_string(),
                    });
                }
            }
            in_event = false;
            continue;
        }
        if !in_event {
            continue;
        }

        let Some((prop_part, value_part)) = line.split_once(':') else {
            continue;
        };
        let mut prop_iter = prop_part.split(';');
        let prop_name = prop_iter.next().unwrap_or("").trim().to_ascii_uppercase();
        let params: Vec<&str> = prop_iter.collect();

        match prop_name.as_str() {
            "SUMMARY" => {
                summary = unescape_ics_text(value_part);
            }
            "LOCATION" => {
                location = unescape_ics_text(value_part);
            }
            "DTSTART" => {
                let is_date_param = params
                    .iter()
                    .any(|p| p.trim().eq_ignore_ascii_case("VALUE=DATE"));
                start = parse_ics_datetime(value_part.trim(), is_date_param);
            }
            "DTEND" => {
                let is_date_param = params
                    .iter()
                    .any(|p| p.trim().eq_ignore_ascii_case("VALUE=DATE"));
                end = parse_ics_datetime(value_part.trim(), is_date_param);
            }
            "DURATION" => {
                duration = parse_ics_duration(value_part.trim());
            }
            _ => {}
        }
    }

    events.sort_by(|a, b| {
        a.start_local
            .cmp(&b.start_local)
            .then_with(|| a.title.cmp(&b.title))
    });
    events
}

fn default_event_duration(all_day: bool) -> TimeDelta {
    if all_day {
        TimeDelta::days(1)
    } else {
        TimeDelta::hours(1)
    }
}

fn unfold_ics_lines(raw: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw_line in raw.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some(rest) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')) {
            if let Some(last) = lines.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        lines.push(line.to_string());
    }
    lines
}

fn unescape_ics_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(',') => out.push(','),
                Some(';') => out.push(';'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn local_from_naive(naive: NaiveDateTime) -> Option<DateTime<Local>> {
    Local.from_local_datetime(&naive).earliest().or_else(|| {
        Local
            .from_local_datetime(&(naive + TimeDelta::hours(1)))
            .earliest()
    })
}

fn parse_ics_datetime(val: &str, force_date: bool) -> Option<(DateTime<Local>, bool)> {
    // Date-only: YYYYMMDD
    if force_date || (val.len() == 8 && val.chars().all(|c| c.is_ascii_digit())) {
        let date = NaiveDate::parse_from_str(val.get(0..8)?, "%Y%m%d").ok()?;
        let naive = date.and_hms_opt(0, 0, 0)?;
        return Some((local_from_naive(naive)?, true));
    }

    // UTC timestamp: YYYYMMDDTHHMMSSZ
    if let Some(stripped) = val.strip_suffix('Z').or_else(|| val.strip_suffix('z')) {
        let naive = NaiveDateTime::parse_from_str(stripped, "%Y%m%dT%H%M%S")
            .or_else(|_| NaiveDateTime::parse_from_str(stripped, "%Y%m%dT%H%M"))
            .ok()?;
        let utc_dt = DateTime::<Utc>::from_naive_utc_and_offset(naive, Utc);
        return Some((utc_dt.with_timezone(&Local), false));
    }

    // Floating / local timestamp: YYYYMMDDTHHMMSS
    let naive = NaiveDateTime::parse_from_str(val, "%Y%m%dT%H%M%S")
        .or_else(|_| NaiveDateTime::parse_from_str(val, "%Y%m%dT%H%M"))
        .ok()?;
    Some((local_from_naive(naive)?, false))
}

fn parse_ics_duration(val: &str) -> Option<TimeDelta> {
    // Supports basic RFC 5545 durations like PT1H30M, P1D, P2DT3H, PT45M, PT30S.
    let s = val.trim();
    let (sign, rest) = if let Some(r) = s.strip_prefix('-') {
        (-1i64, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (1i64, r)
    } else {
        (1i64, s)
    };
    let rest = rest.strip_prefix('P').or_else(|| rest.strip_prefix('p'))?;

    let mut total_secs: i64 = 0;
    let mut num_buf = String::new();
    let mut in_time = false;

    for ch in rest.chars() {
        if ch == 'T' || ch == 't' {
            in_time = true;
            continue;
        }
        if ch.is_ascii_digit() {
            num_buf.push(ch);
            continue;
        }
        let n: i64 = num_buf.parse().ok()?;
        num_buf.clear();
        match ch.to_ascii_uppercase() {
            'W' => total_secs = total_secs.saturating_add(n.saturating_mul(7 * 86_400)),
            'D' => total_secs = total_secs.saturating_add(n.saturating_mul(86_400)),
            'H' if in_time => total_secs = total_secs.saturating_add(n.saturating_mul(3_600)),
            'M' if in_time => total_secs = total_secs.saturating_add(n.saturating_mul(60)),
            'S' if in_time => total_secs = total_secs.saturating_add(n),
            _ => return None,
        }
    }

    if total_secs == 0 {
        return None;
    }
    Some(TimeDelta::seconds(total_secs.saturating_mul(sign)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_timed_and_all_day_ics_events() {
        let ics = concat!(
            "BEGIN:VCALENDAR\r\n",
            "VERSION:2.0\r\n",
            "BEGIN:VEVENT\r\n",
            "SUMMARY:Sprint Standup\\, Team\r\n",
            "  Continued\r\n",
            "LOCATION:Room 4B\\; Floor 2\r\n",
            "DTSTART:20260515T093000\r\n",
            "DTEND:20260515T100000\r\n",
            "END:VEVENT\r\n",
            "BEGIN:VEVENT\r\n",
            "SUMMARY:Company Holiday\r\n",
            "DTSTART;VALUE=DATE:20260520\r\n",
            "DTEND;VALUE=DATE:20260521\r\n",
            "END:VEVENT\r\n",
            "BEGIN:VEVENT\r\n",
            "SUMMARY:UTC Sync\r\n",
            "DTSTART:20260515T140000Z\r\n",
            "DURATION:PT45M\r\n",
            "END:VEVENT\r\n",
            "END:VCALENDAR\r\n",
        );

        let events = parse_ics_events(ics);
        assert_eq!(events.len(), 3);

        let standup = events
            .iter()
            .find(|e| e.title.starts_with("Sprint Standup"))
            .expect("standup event");
        assert_eq!(standup.title, "Sprint Standup, Team Continued");
        assert_eq!(standup.location, "Room 4B; Floor 2");
        assert!(!standup.all_day);
        assert_eq!((standup.end_local - standup.start_local).num_minutes(), 30);

        let holiday = events
            .iter()
            .find(|e| e.title == "Company Holiday")
            .expect("holiday event");
        assert!(holiday.all_day);
        assert_eq!(
            holiday.start_local.date_naive(),
            NaiveDate::from_ymd_opt(2026, 5, 20).unwrap()
        );

        let utc_sync = events
            .iter()
            .find(|e| e.title == "UTC Sync")
            .expect("utc event");
        assert!(!utc_sync.all_day);
        assert_eq!(
            (utc_sync.end_local - utc_sync.start_local).num_minutes(),
            45
        );
    }

    #[test]
    fn all_day_event_does_not_bleed_into_next_day() {
        let ics = "\
BEGIN:VCALENDAR
BEGIN:VEVENT
SUMMARY:May 31 Holiday
DTSTART;VALUE=DATE:20260531
DTEND;VALUE=DATE:20260601
END:VEVENT
END:VCALENDAR";

        let events = parse_ics_events(ics);
        let may31 = NaiveDate::from_ymd_opt(2026, 5, 31).unwrap();
        let jun01 = NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();

        assert_eq!(
            filter_events_overlapping_range(&events, may31, may31).len(),
            1
        );
        assert_eq!(
            filter_events_overlapping_range(&events, jun01, jun01).len(),
            0
        );
    }

    #[test]
    fn next_upcoming_respects_window_and_excludes_ended() {
        let now = Local::now();
        let past_ended = CalendarEvent {
            title: "Ended".into(),
            start_local: now - TimeDelta::minutes(60),
            end_local: now - TimeDelta::minutes(10),
            all_day: false,
            location: String::new(),
        };
        let soon = CalendarEvent {
            title: "Soon".into(),
            start_local: now + TimeDelta::minutes(12) + TimeDelta::seconds(5),
            end_local: now + TimeDelta::minutes(42),
            all_day: false,
            location: "Zoom".into(),
        };
        let later = CalendarEvent {
            title: "Later".into(),
            start_local: now + TimeDelta::minutes(45),
            end_local: now + TimeDelta::minutes(75),
            all_day: false,
            location: String::new(),
        };

        let list = vec![later, past_ended, soon.clone()];
        let found = next_upcoming_in(&list, now, 15).expect("should find soon");
        assert_eq!(found.0.title, "Soon");
        assert_eq!(found.1, 12);

        assert!(next_upcoming_in(&list, now, 5).is_none());
    }
}
