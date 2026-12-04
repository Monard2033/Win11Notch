use std::cmp::Ordering;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::thread;
use std::time::Duration;

use serde::Deserialize;

use crate::services::{should_quit, sleep_interruptible};
use crate::state::{AppState, LyricsState};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const LRCLIB_GET_URL: &str = "https://lrclib.net/api/get";
const LRCLIB_SEARCH_URL: &str = "https://lrclib.net/api/search";
const USER_AGENT: &str = "Win11Notch/0.3.6 (https://github.com/Monard2033/Win11Notch)";
/// Slight lookahead (80 ms) so each lyric line renders just before the vocal hits.
pub const LYRIC_LEAD_SEC: f64 = 0.08;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrclibResponse {
    duration: Option<f64>,
    instrumental: Option<bool>,
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
}

/// Spawn the background LRCLIB lyrics fetcher and timeline sync worker thread.
pub fn spawn(state: AppState) {
    let _ = thread::Builder::new()
        .name("nm-lyrics".into())
        .spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_loop(state);
            }));
        });
}

fn run_loop(state: AppState) {
    let mut last_queried_key = String::new();

    loop {
        if should_quit(&state) {
            break;
        }

        let snapshot = if let Ok(mut s) = state.lock() {
            let enabled = s.config.lyrics_enabled;
            if !enabled {
                if !s.media.lyrics.current_track_key.is_empty()
                    || !s.media.lyrics.current_line.is_empty()
                    || s.media.lyrics.loading
                    || !s.media.lyrics.lines.is_empty()
                    || s.media.lyrics.plain_text.is_some()
                {
                    s.media.lyrics = LyricsState::default();
                    s.dirty_island = true;
                }
                last_queried_key.clear();
                None
            } else if !s.media.has_session || s.media.title.trim().is_empty() {
                if !s.media.lyrics.current_track_key.is_empty()
                    || !s.media.lyrics.current_line.is_empty()
                    || s.media.lyrics.loading
                {
                    s.media.lyrics = LyricsState::default();
                    s.dirty_island = true;
                }
                last_queried_key.clear();
                None
            } else {
                Some((
                    s.media.title.trim().to_string(),
                    s.media.artist.trim().to_string(),
                    s.media.album.trim().to_string(),
                    s.media.duration_sec,
                    s.media.position_sec,
                ))
            }
        } else {
            None
        };

        let Some((title, artist, album, duration_sec, position_sec)) = snapshot else {
            if sleep_interruptible(&state, Duration::from_millis(400)) {
                break;
            }
            continue;
        };

        let track_key = format!("{title} — {artist}");

        if track_key != last_queried_key {
            last_queried_key = track_key.clone();

            if let Ok(mut s) = state.lock() {
                s.media.lyrics = LyricsState {
                    current_track_key: track_key.clone(),
                    lines: Vec::new(),
                    plain_text: None,
                    current_line: String::new(),
                    loading: true,
                };
                s.dirty_island = true;
            }

            let fetched = fetch_lrclib_lyrics(&title, &artist, &album, duration_sec);

            if should_quit(&state) {
                break;
            }

            if let Ok(mut s) = state.lock() {
                if s.config.lyrics_enabled && s.media.lyrics.current_track_key == track_key {
                    let mut lines = Vec::new();
                    let mut plain_text = None;
                    let mut instrumental = false;

                    if let Some(resp) = fetched {
                        instrumental = resp.instrumental.unwrap_or(false);
                        if let Some(ref synced) = resp.synced_lyrics {
                            lines = parse_synced_lyrics(synced);
                        }
                        if lines.is_empty() {
                            if let Some(plain) = resp.plain_lyrics {
                                let trimmed = plain.trim().to_string();
                                if !trimmed.is_empty() {
                                    plain_text = Some(trimmed);
                                }
                            }
                        }
                    }

                    let current_line = compute_current_line(
                        &lines,
                        plain_text.as_deref(),
                        instrumental,
                        s.media.position_sec,
                    );

                    s.media.lyrics.lines = lines;
                    s.media.lyrics.plain_text = plain_text;
                    s.media.lyrics.current_line = current_line;
                    s.media.lyrics.loading = false;
                    s.dirty_island = true;
                }
            }
        } else if let Ok(mut s) = state.lock() {
            if !s.media.lyrics.loading && !s.media.lyrics.lines.is_empty() {
                let next_line = compute_current_line(
                    &s.media.lyrics.lines,
                    s.media.lyrics.plain_text.as_deref(),
                    false,
                    position_sec,
                );
                if next_line != s.media.lyrics.current_line {
                    s.media.lyrics.current_line = next_line;
                    s.dirty_island = true;
                }
            }
        }

        if sleep_interruptible(&state, Duration::from_millis(60)) {
            break;
        }
    }
}

fn fetch_lrclib_lyrics(
    title: &str,
    artist: &str,
    album: &str,
    duration_sec: f64,
) -> Option<LrclibResponse> {
    let candidates = build_search_candidates(title, artist);
    for (cand_title, cand_artist) in &candidates {
        if !cand_artist.is_empty() {
            if !album.is_empty() || duration_sec > 1.0 {
                if let Some(resp) =
                    query_lrclib(cand_title, cand_artist, Some(album), Some(duration_sec))
                {
                    return Some(resp);
                }
            }
            if let Some(resp) = query_lrclib(cand_title, cand_artist, None, None) {
                return Some(resp);
            }
        }
    }

    for (cand_title, cand_artist) in &candidates {
        let query = if cand_artist.is_empty() {
            cand_title.clone()
        } else {
            format!("{cand_artist} {cand_title}")
        };
        if let Some(resp) = query_lrclib_search(&query, duration_sec) {
            return Some(resp);
        }
    }
    None
}

fn build_search_candidates(raw_title: &str, raw_artist: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let clean_title = strip_video_noise(raw_title);
    let clean_artist = strip_video_noise(raw_artist);

    // If YouTube/browser title is "Artist - 'Track'", try split (Track, Artist) first!
    for sep in [" — ", " – ", " - "] {
        if let Some((left, right)) = clean_title.split_once(sep) {
            let parsed_artist = strip_quotes(left.trim());
            let parsed_track = strip_quotes(right.trim());
            if !parsed_artist.is_empty() && !parsed_track.is_empty() {
                out.push((parsed_track, parsed_artist));
                break;
            }
        }
    }

    let t = strip_quotes(&clean_title);
    let a = strip_quotes(&clean_artist);
    if !t.is_empty() {
        let pair = (t, a);
        if !out.contains(&pair) {
            out.push(pair);
        }
    }
    out
}

fn strip_quotes(s: &str) -> String {
    let t = s.trim();
    let stripped = t
        .strip_prefix('\'')
        .and_then(|x| x.strip_suffix('\''))
        .or_else(|| t.strip_prefix('"').and_then(|x| x.strip_suffix('"')))
        .unwrap_or(t);
    stripped.trim().to_string()
}

fn strip_video_noise(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for (open, close) in [('(', ')'), ('[', ']')] {
        loop {
            let mut removed = false;
            if let Some(start) = s.rfind(open) {
                if let Some(end_rel) = s[start..].find(close) {
                    let inside = s[start + 1..start + end_rel].to_ascii_lowercase();
                    if inside.contains("official")
                        || inside.contains("video")
                        || inside.contains("audio")
                        || inside.contains("lyric")
                        || inside.contains("visualizer")
                        || inside.contains("music")
                        || inside.contains("hd")
                        || inside.contains("4k")
                        || inside.contains("remaster")
                        || inside.contains("explicit")
                    {
                        s.replace_range(start..start + end_rel + 1, " ");
                        removed = true;
                    }
                }
            }
            if !removed {
                break;
            }
        }
    }
    if let Some((head, _)) = s.split_once(" | ") {
        s = head.to_string();
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn query_lrclib_search(query: &str, duration_sec: f64) -> Option<LrclibResponse> {
    if query.trim().is_empty() {
        return None;
    }
    let mut cmd = Command::new("curl.exe");
    cmd.creation_flags(CREATE_NO_WINDOW)
        .arg("-sS")
        .arg("--max-time")
        .arg("8")
        .arg("--get")
        .arg("-A")
        .arg(USER_AGENT)
        .arg("--data-urlencode")
        .arg(format!("q={query}"))
        .arg(LRCLIB_SEARCH_URL);

    let output = cmd.output().ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }

    let list: Vec<LrclibResponse> = serde_json::from_slice(&output.stdout).ok()?;
    list.into_iter()
        .filter(|r| {
            r.synced_lyrics.is_some() || r.plain_lyrics.is_some() || r.instrumental.unwrap_or(false)
        })
        .max_by_key(|r| {
            let mut score: i32 = 0;
            if r.synced_lyrics.is_some() {
                score += 1000;
            } else if r.plain_lyrics.is_some() {
                score += 200;
            }
            if duration_sec > 1.0 {
                if let Some(d) = r.duration {
                    let diff = (d - duration_sec).abs();
                    if diff <= 4.0 {
                        score += 500;
                    } else if diff <= 15.0 {
                        score += 250;
                    } else if diff >= 45.0 {
                        score -= 400;
                    }
                }
            }
            score
        })
}

fn query_lrclib(
    title: &str,
    artist: &str,
    album: Option<&str>,
    duration_sec: Option<f64>,
) -> Option<LrclibResponse> {
    let mut cmd = Command::new("curl.exe");
    cmd.creation_flags(CREATE_NO_WINDOW)
        .arg("-sS")
        .arg("--max-time")
        .arg("8")
        .arg("--get")
        .arg("-A")
        .arg(USER_AGENT)
        .arg("--data-urlencode")
        .arg(format!("track_name={title}"))
        .arg("--data-urlencode")
        .arg(format!("artist_name={artist}"));

    if let Some(alb) = album {
        if !alb.is_empty() {
            cmd.arg("--data-urlencode").arg(format!("album_name={alb}"));
        }
    }
    if let Some(dur) = duration_sec {
        if dur > 1.0 {
            let secs = dur.round() as u64;
            cmd.arg("--data-urlencode").arg(format!("duration={secs}"));
        }
    }

    cmd.arg(LRCLIB_GET_URL);

    let output = cmd.output().ok()?;
    if !output.status.success() || output.stdout.is_empty() {
        return None;
    }

    let resp: LrclibResponse = serde_json::from_slice(&output.stdout).ok()?;
    if resp.synced_lyrics.is_some()
        || resp.plain_lyrics.is_some()
        || resp.instrumental.unwrap_or(false)
    {
        Some(resp)
    } else {
        None
    }
}

/// Parse LRC-formatted `syncedLyrics` (`[mm:ss.xx] text`) into sorted `(seconds, text)` pairs.
pub fn parse_synced_lyrics(raw: &str) -> Vec<(f64, String)> {
    let mut out = Vec::new();

    for line in raw.lines() {
        let mut rest = line.trim();
        let mut timestamps = Vec::new();

        while rest.starts_with('[') {
            let Some(end) = rest.find(']') else {
                break;
            };
            let tag = &rest[1..end];
            if let Some(ts) = parse_lrc_timestamp(tag) {
                timestamps.push(ts);
                rest = rest[end + 1..].trim_start();
            } else {
                break;
            }
        }

        if timestamps.is_empty() {
            continue;
        }

        let text = rest.trim().to_string();
        for ts in timestamps {
            out.push((ts, text.clone()));
        }
    }

    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
    out
}

fn parse_lrc_timestamp(tag: &str) -> Option<f64> {
    let (min_str, sec_str) = tag.split_once(':')?;
    let mins: f64 = min_str.trim().parse().ok()?;
    let secs_normalized = sec_str.trim().replace(':', ".");
    let secs: f64 = secs_normalized.parse().ok()?;
    if mins < 0.0 || secs < 0.0 {
        return None;
    }
    Some(mins * 60.0 + secs)
}

fn compute_current_line(
    lines: &[(f64, String)],
    plain_text: Option<&str>,
    instrumental: bool,
    position_sec: f64,
) -> String {
    if !lines.is_empty() {
        let target = position_sec + LYRIC_LEAD_SEC;
        let mut active = "";
        for (ts, text) in lines {
            if *ts <= target {
                active = text.as_str();
            } else {
                break;
            }
        }
        return active.to_string();
    }

    if instrumental {
        return "♪ Instrumental".to_string();
    }

    if let Some(plain) = plain_text {
        if let Some(first_non_empty) = plain.lines().map(str::trim).find(|l| !l.is_empty()) {
            return first_non_empty.to_string();
        }
    }

    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synced_lrc_and_tracks_position() {
        let raw = "[ti:Test]\n[00:05.50] First line\n[00:12.00][00:45.25] Chorus line\n[00:20.00] ";
        let parsed = parse_synced_lyrics(raw);
        assert_eq!(parsed.len(), 4);
        assert!((parsed[0].0 - 5.5).abs() < 0.01);
        assert_eq!(parsed[0].1, "First line");
        assert_eq!(parsed[1].1, "Chorus line");
        assert_eq!(parsed[2].1, "");
        assert!((parsed[3].0 - 45.25).abs() < 0.01);

        assert_eq!(compute_current_line(&parsed, None, false, 1.0), "");
        assert_eq!(compute_current_line(&parsed, None, false, 5.45), "First line");
        assert_eq!(compute_current_line(&parsed, None, false, 12.5), "Chorus line");
        assert_eq!(compute_current_line(&parsed, None, false, 20.5), "");
        assert_eq!(compute_current_line(&parsed, None, false, 46.0), "Chorus line");
    }

    #[test]
    fn cleans_youtube_titles_for_lrclib_search() {
        let cands = build_search_candidates(
            "The Midnight - 'Runaways' (Official Video)",
            "TheMidnightVEVO",
        );
        assert_eq!(
            cands.first(),
            Some(&("Runaways".to_string(), "The Midnight".to_string()))
        );
    }
}
