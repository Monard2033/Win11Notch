use std::thread;
use std::time::{Duration, Instant};

use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

use crate::services::{should_quit, ComGuard};
use crate::state::{AppState, MediaCommand, NoticeKind};

const MAX_THUMBNAIL_BYTES: usize = 12 * 1024 * 1024;
const THUMBNAIL_MAX_DIM: u32 = 128;

/// Spawn the Windows SMTC media integration + rhythmic visualizer worker thread.
pub fn spawn(state: AppState) {
    let _ = thread::Builder::new()
        .name("nm-media".into())
        .spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_loop(state);
            }));
        });
}

fn run_loop(state: AppState) {
    let _com = ComGuard::init_mta();

    let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
    let mut last_manager_attempt = Instant::now() - Duration::from_secs(10);
    let mut last_meta_poll = Instant::now() - Duration::from_secs(10);
    let mut last_frame = Instant::now();

    let mut cached_track_key = String::new();
    let mut cached_thumbnail: Option<(u32, u32, Vec<u8>)> = None;
    let mut last_thumb_attempt = Instant::now() - Duration::from_secs(10);
    let mut thumb_retries: u8 = 0;
    let mut thumb_recheck_at: Option<Instant> = None;
    let mut initial_sync_done = false;

    let mut last_smtc_pos_ticks: i64 = -1;
    let mut last_smtc_updated_utc: i64 = 0;
    let mut est_pos_sec: f64 = 0.0;
    let mut est_dur_sec: f64 = 0.0;
    let mut is_playing = false;

    let mut viz_phase: f32 = 0.0;
    let mut viz_bars: [f32; 12] = [0.0; 12];

    loop {
        if should_quit(&state) {
            break;
        }

        // Fullscreen game: nothing can display media state, so back off the
        // SMTC/WinRT polling to keep the game's CPU/DPC budget clean.
        if state
            .lock()
            .map(|s| s.all_islands_hidden_by_gaming)
            .unwrap_or(false)
        {
            thread::sleep(Duration::from_millis(1000));
            continue;
        }

        let now = Instant::now();
        let dt = now.duration_since(last_frame).as_secs_f32().clamp(0.01, 0.5);
        last_frame = now;

        // 1. Acquire SMTC session manager lazily and retry every 5s if unavailable
        if manager.is_none() && now.duration_since(last_manager_attempt) >= Duration::from_secs(5) {
            last_manager_attempt = now;
            manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .ok()
                .and_then(|op| op.get().ok());
        }

        // 2. Drain and execute any pending MediaCommands immediately
        let pending_cmds: Vec<MediaCommand> = if let Ok(mut s) = state.lock() {
            s.media.pending_commands.drain(..).collect()
        } else {
            Vec::new()
        };

        let mut force_poll = false;
        if !pending_cmds.is_empty() {
            if let Some(ref mgr) = manager {
                if let Ok(session) = mgr.GetCurrentSession() {
                    for cmd in pending_cmds {
                        apply_media_command(&session, cmd);
                    }
                    force_poll = true;
                }
            }
        }

        // 3. Poll SMTC metadata & timeline every ~500ms (or immediately after a command)
        if force_poll || now.duration_since(last_meta_poll) >= Duration::from_millis(500) {
            last_meta_poll = now;

            let session_opt = manager
                .as_ref()
                .and_then(|mgr| mgr.GetCurrentSession().ok());

            if let Some(session) = session_opt {
                let raw_app = session
                    .SourceAppUserModelId()
                    .map(|h| h.to_string())
                    .unwrap_or_default();
                let source_app = clean_app_name(&raw_app);

                let playing_now = session
                    .GetPlaybackInfo()
                    .and_then(|info| info.PlaybackStatus())
                    .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                    .unwrap_or(false);
                is_playing = playing_now;

                // Timeline (extrapolate from LastUpdatedTime so active sessions already mid-video sync immediately)
                if let Ok(timeline) = session.GetTimelineProperties() {
                    let start_ticks = timeline.StartTime().map(|t| t.Duration).unwrap_or(0);
                    let end_ticks = timeline.EndTime().map(|t| t.Duration).unwrap_or(0);
                    let pos_ticks = timeline.Position().map(|t| t.Duration).unwrap_or(0);
                    let updated_utc = timeline
                        .LastUpdatedTime()
                        .map(|dt| dt.UniversalTime)
                        .unwrap_or(0);

                    let dur = ((end_ticks - start_ticks).max(0) as f64) / 10_000_000.0;
                    est_dur_sec = dur;
                    let live_pos = compute_live_smtc_pos_sec(
                        start_ticks,
                        pos_ticks,
                        updated_utc,
                        now_filetime_100ns(),
                        dur,
                        is_playing,
                    );

                    if pos_ticks != last_smtc_pos_ticks
                        || updated_utc != last_smtc_updated_utc
                        || !is_playing
                        || (live_pos - est_pos_sec).abs() > 0.25
                    {
                        last_smtc_pos_ticks = pos_ticks;
                        last_smtc_updated_utc = updated_utc;
                        est_pos_sec = live_pos;
                    }
                }

                // Media properties (title, artist, album, cached thumbnail)
                if let Ok(props) = session
                    .TryGetMediaPropertiesAsync()
                    .and_then(|op| op.get())
                {
                    let title = props.Title().map(|h| h.to_string()).unwrap_or_default();
                    let artist = props.Artist().map(|h| h.to_string()).unwrap_or_default();
                    let album = props.AlbumTitle().map(|h| h.to_string()).unwrap_or_default();

                    let track_key = format!("{source_app}|{title}|{artist}|{album}");
                    let track_changed = track_key != cached_track_key;
                    let mut thumb_updated = false;

                    if track_changed {
                        cached_track_key = track_key;
                        last_smtc_pos_ticks = -1;
                        last_smtc_updated_utc = 0;
                        thumb_retries = 0;
                        last_thumb_attempt = Instant::now();
                        cached_thumbnail = props
                            .Thumbnail()
                            .ok()
                            .and_then(|thumb_ref| decode_thumbnail_rgba(&thumb_ref));
                        // Chromium/Brave often publishes Title/Artist to SMTC before the new
                        // YouTube artwork finishes downloading (or while still holding the
                        // previous video's thumbnail), so schedule a follow-up check.
                        thumb_recheck_at = Some(Instant::now() + Duration::from_millis(1600));
                        thumb_updated = true;
                    } else if cached_thumbnail.is_none()
                        && thumb_retries < 15
                        && last_thumb_attempt.elapsed() >= Duration::from_millis(650)
                    {
                        thumb_retries += 1;
                        last_thumb_attempt = Instant::now();
                        if let Some(decoded) = props
                            .Thumbnail()
                            .ok()
                            .and_then(|thumb_ref| decode_thumbnail_rgba(&thumb_ref))
                        {
                            cached_thumbnail = Some(decoded);
                            thumb_recheck_at = None;
                            thumb_updated = true;
                        }
                    } else if let Some(recheck_at) = thumb_recheck_at {
                        if Instant::now() >= recheck_at {
                            thumb_recheck_at = None;
                            if let Some(decoded) = props
                                .Thumbnail()
                                .ok()
                                .and_then(|thumb_ref| decode_thumbnail_rgba(&thumb_ref))
                            {
                                if cached_thumbnail.as_ref() != Some(&decoded) {
                                    cached_thumbnail = Some(decoded);
                                    thumb_updated = true;
                                }
                            }
                        }
                    }

                    if let Ok(mut s) = state.lock() {
                        let was_different = s.media.title != title
                            || s.media.artist != artist
                            || s.media.is_playing != is_playing
                            || !s.media.has_session;

                        s.media.has_session = true;
                        s.media.title = title.clone();
                        s.media.artist = artist.clone();
                        s.media.album = album;
                        s.media.source_app = source_app;
                        s.media.is_playing = is_playing;
                        s.media.position_sec = est_pos_sec;
                        s.media.duration_sec = est_dur_sec;
                        if thumb_updated {
                            s.media.thumbnail_rgba = cached_thumbnail.clone();
                        }

                        if track_changed && !title.is_empty() && (initial_sync_done || is_playing) {
                            let sub = if artist.is_empty() {
                                s.media.source_app.clone()
                            } else {
                                artist
                            };
                            s.push_notice(title, sub, None, NoticeKind::Media);
                        }

                        if was_different || track_changed || thumb_updated {
                            s.dirty_island = true;
                            s.dirty_taskbar = true;
                        }
                    }
                    initial_sync_done = true;
                }
            } else {
                // No active media session
                is_playing = false;
                if !cached_track_key.is_empty() {
                    cached_track_key.clear();
                    cached_thumbnail = None;
                    thumb_retries = 0;
                    thumb_recheck_at = None;
                }
                if let Ok(mut s) = state.lock() {
                    if s.media.has_session {
                        s.media.has_session = false;
                        s.media.is_playing = false;
                        s.media.title.clear();
                        s.media.artist.clear();
                        s.media.album.clear();
                        s.media.source_app.clear();
                        s.media.position_sec = 0.0;
                        s.media.duration_sec = 0.0;
                        s.media.thumbnail_rgba = None;
                        s.dirty_island = true;
                        s.dirty_taskbar = true;
                    }
                }
                initial_sync_done = true;
            }
        }

        // 4. Smoothly advance position & rhythmic visualizer bars when playing (or decay to 0)
        let viz_active = if is_playing {
            let peak = state
                .lock()
                .map(|s| s.audio.master_peak.clamp(0.0, 1.0))
                .unwrap_or(0.0);
            let peak_scale = 0.35 + 0.65 * peak;
            if est_dur_sec > 0.1 {
                est_pos_sec = (est_pos_sec + dt as f64).min(est_dur_sec);
            }
            viz_phase += dt * 4.8;
            if viz_phase > std::f32::consts::TAU * 64.0 {
                viz_phase -= std::f32::consts::TAU * 64.0;
            }
            for (i, bar) in viz_bars.iter_mut().enumerate() {
                let idx = i as f32;
                let w1 = ((viz_phase * (1.0 + idx * 0.13)) + idx * 0.75).sin();
                let w2 = ((viz_phase * (1.7 - idx * 0.07)) + idx * 1.4).cos();
                let w3 = ((viz_phase * 2.35) + idx * 0.45).sin();
                let base_target = (0.46 + 0.24 * w1 + 0.18 * w2 + 0.12 * w3).clamp(0.14, 1.0);
                let target = (base_target * peak_scale).clamp(0.05, 1.0);
                *bar += (target - *bar) * (dt * 12.0).clamp(0.15, 0.75);
            }
            true
        } else {
            let mut any_nonzero = false;
            for bar in viz_bars.iter_mut() {
                if *bar > 0.005 {
                    *bar *= (1.0 - dt * 8.0).clamp(0.0, 0.85);
                    if *bar < 0.005 {
                        *bar = 0.0;
                    }
                    any_nonzero = true;
                }
            }
            any_nonzero
        };

        if viz_active {
            if let Ok(mut s) = state.lock() {
                s.media.visualizer_bars = viz_bars;
                if is_playing {
                    s.media.position_sec = est_pos_sec;
                }
                s.dirty_island = true;
            }
            // ~14 Hz visualizer tick when playing (very low CPU)
            thread::sleep(Duration::from_millis(70));
        } else {
            // Completely idle when paused & decayed
            thread::sleep(Duration::from_millis(220));
        }
    }
}

fn now_filetime_100ns() -> i64 {
    let ft = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    ((ft.dwHighDateTime as i64) << 32) | (ft.dwLowDateTime as i64)
}

fn compute_live_smtc_pos_sec(
    start_ticks: i64,
    pos_ticks: i64,
    updated_utc: i64,
    now_utc: i64,
    dur_sec: f64,
    is_playing: bool,
) -> f64 {
    let mut pos = ((pos_ticks - start_ticks).max(0) as f64) / 10_000_000.0;
    // Windows DateTime / FILETIME since 1601: 11_644_473_600_000_0000 is 1970-01-01.
    if is_playing && updated_utc > 11_644_473_600_000_0000 && now_utc > updated_utc {
        let elapsed = ((now_utc - updated_utc) as f64) / 10_000_000.0;
        if elapsed < dur_sec.max(14_400.0) {
            pos += elapsed;
        }
    }
    pos.clamp(0.0, dur_sec.max(pos))
}

fn apply_media_command(session: &GlobalSystemMediaTransportControlsSession, cmd: MediaCommand) {
    match cmd {
        MediaCommand::PlayPause => {
            let _ = session.TryTogglePlayPauseAsync().and_then(|op| op.get());
        }
        MediaCommand::Next => {
            let _ = session.TrySkipNextAsync().and_then(|op| op.get());
        }
        MediaCommand::Prev => {
            let _ = session.TrySkipPreviousAsync().and_then(|op| op.get());
        }
        MediaCommand::Stop => {
            let _ = session.TryStopAsync().and_then(|op| op.get());
        }
        MediaCommand::Seek(secs) => {
            let ticks = (secs.max(0.0) * 10_000_000.0) as i64;
            let _ = session
                .TryChangePlaybackPositionAsync(ticks)
                .and_then(|op| op.get());
        }
    }
}

fn clean_app_name(aumid: &str) -> String {
    if aumid.is_empty() {
        return String::new();
    }
    let lower = aumid.to_ascii_lowercase();
    for (needle, label) in [
        ("brave", "Brave"),
        ("chrome", "Chrome"),
        ("msedge", "Edge"),
        ("firefox", "Firefox"),
        ("opera", "Opera"),
        ("vivaldi", "Vivaldi"),
        ("spotify", "Spotify"),
        ("telegram", "Telegram"),
        ("discord", "Discord"),
        ("vlc", "VLC"),
        ("foobar", "foobar2000"),
    ] {
        if lower.contains(needle) {
            return label.to_string();
        }
    }

    let candidate = aumid.rsplit('!').next().unwrap_or(aumid);
    let candidate = candidate.rsplit(['\\', '/']).next().unwrap_or(candidate);
    let stripped = candidate
        .strip_suffix(".exe")
        .or_else(|| candidate.strip_suffix(".EXE"))
        .unwrap_or(candidate);
    // For UWP package names like `SpotifyAB.SpotifyMusic_zpdnekdrzrea0`, take segment before `_`
    let base = stripped.split('_').next().unwrap_or(stripped);
    let last = base.rsplit('.').next().unwrap_or(base);
    // Avoid Chromium/Electron random profile/app hash suffixes like `ECFMEJRX25YRFWQFGHZX4BELFY`
    let nice = if last.len() >= 14
        && last
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        base.split('.').next().unwrap_or(last)
    } else {
        last
    };
    if nice.is_empty() {
        aumid.to_string()
    } else {
        nice.to_string()
    }
}

/// Read an SMTC thumbnail stream and decode it via WIC into compact RGBA bytes (<= 128x128).
fn decode_thumbnail_rgba(thumb_ref: &IRandomAccessStreamReference) -> Option<(u32, u32, Vec<u8>)> {
    let stream = thumb_ref.OpenReadAsync().ok()?.get().ok()?;
    let _ = stream.Seek(0);
    let size = stream.Size().ok()? as usize;
    if size == 0 || size > MAX_THUMBNAIL_BYTES {
        return None;
    }

    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let mut encoded = Vec::with_capacity(size);
    while encoded.len() < size {
        let remaining = (size - encoded.len()) as u32;
        let loaded = reader.LoadAsync(remaining).ok()?.get().ok()? as usize;
        if loaded == 0 {
            break;
        }
        let mut chunk = vec![0u8; loaded];
        reader.ReadBytes(&mut chunk).ok()?;
        encoded.extend_from_slice(&chunk);
    }
    if encoded.is_empty() {
        return None;
    }

    decode_image_bytes_wic(&encoded)
}

fn decode_image_bytes_wic(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let wic_stream = factory.CreateStream().ok()?;
        wic_stream.InitializeFromMemory(bytes).ok()?;

        let decoder = factory
            .CreateDecoderFromStream(&wic_stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;

        let mut src_w = 0u32;
        let mut src_h = 0u32;
        frame.GetSize(&mut src_w, &mut src_h).ok()?;
        if src_w == 0 || src_h == 0 {
            return None;
        }

        // Downscale large album art to save RAM and GPU texture upload time
        let (dst_w, dst_h) = if src_w > THUMBNAIL_MAX_DIM || src_h > THUMBNAIL_MAX_DIM {
            let scale = (THUMBNAIL_MAX_DIM as f32 / src_w.max(src_h) as f32).min(1.0);
            (
                ((src_w as f32 * scale).round() as u32).max(1),
                ((src_h as f32 * scale).round() as u32).max(1),
            )
        } else {
            (src_w, src_h)
        };

        let converter = factory.CreateFormatConverter().ok()?;
        if dst_w != src_w || dst_h != src_h {
            let scaler = factory.CreateBitmapScaler().ok()?;
            scaler
                .Initialize(&frame, dst_w, dst_h, WICBitmapInterpolationModeFant)
                .ok()?;
            converter
                .Initialize(
                    &scaler,
                    &GUID_WICPixelFormat32bppRGBA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .ok()?;
        } else {
            converter
                .Initialize(
                    &frame,
                    &GUID_WICPixelFormat32bppRGBA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .ok()?;
        }

        let stride = dst_w.checked_mul(4)?;
        let total = (stride as usize).checked_mul(dst_h as usize)?;
        let mut rgba = vec![0u8; total];
        converter.CopyPixels(std::ptr::null(), stride, &mut rgba).ok()?;
        Some((dst_w, dst_h, rgba))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extrapolates_live_smtc_position_from_last_updated_time() {
        let base_utc: i64 = 133_000_000_000_000_000;
        let now_utc = base_utc + 42 * 10_000_000; // 42s elapsed since SMTC snapshot
        let pos = compute_live_smtc_pos_sec(
            0,
            15 * 10_000_000, // SMTC reported 15s at base_utc
            base_utc,
            now_utc,
            300.0,
            true,
        );
        assert!((pos - 57.0).abs() < 0.01);

        // When paused, position stays frozen at reported snapshot
        let paused_pos = compute_live_smtc_pos_sec(0, 15 * 10_000_000, base_utc, now_utc, 300.0, false);
        assert!((paused_pos - 15.0).abs() < 0.01);
    }
}
