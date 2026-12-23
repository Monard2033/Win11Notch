use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use chrono::Local;
use serde::{Deserialize, Serialize};

use crate::config::AppConfig;
use crate::services::{notifications, quick_tools, should_quit};
use crate::state::{AppState, NoticeKind, PomodoroPhase, TimerMode};

#[link(name = "user32")]
extern "system" {
    fn MessageBeep(utype: u32) -> i32;
}

const MB_ICONASTERISK: u32 = 0x0000_0040;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct FocusStatsFile {
    date: String,
    sessions: u32,
    minutes: u32,
}

fn focus_stats_path() -> PathBuf {
    AppConfig::config_dir().join("focus_stats.json")
}

fn today_key() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

pub fn load_today_focus_stats() -> (u32, u32) {
    let today = today_key();
    if let Ok(raw) = fs::read_to_string(focus_stats_path()) {
        if let Ok(stats) = serde_json::from_str::<FocusStatsFile>(&raw) {
            if stats.date == today {
                return (stats.sessions, stats.minutes);
            }
        }
    }
    (0, 0)
}

fn save_today_focus_stats(sessions: u32, minutes: u32) {
    let dir = AppConfig::config_dir();
    let _ = fs::create_dir_all(&dir);
    let data = FocusStatsFile {
        date: today_key(),
        sessions,
        minutes,
    };
    if let Ok(json) = serde_json::to_string_pretty(&data) {
        let _ = fs::write(focus_stats_path(), json);
    }
}

/// Play a subtle native Windows notification chime.
pub fn play_notification_beep() {
    unsafe {
        let _ = MessageBeep(MB_ICONASTERISK);
    }
}

/// Spawn the lightweight 1-second timer ticker, 20-20-20 eye-care tracker & notice expiration worker thread.
pub fn spawn(state: AppState) {
    let (sessions, minutes) = load_today_focus_stats();
    if let Ok(mut s) = state.lock() {
        s.focus_sessions_today = sessions;
        s.focus_minutes_today = minutes;
    }
    let _ = thread::Builder::new()
        .name("nm-timer".into())
        .spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_loop(state);
            }));
        });
}

fn run_loop(state: AppState) {
    let mut last_sec_tick = Instant::now();
    let mut applied_keep_awake = false;

    loop {
        if should_quit(&state) {
            if applied_keep_awake {
                quick_tools::apply_keep_awake(false);
            }
            break;
        }

        // Expire transient Island notices promptly (~250ms resolution)
        notifications::tick_notice_expiry(&state);

        // Keep execution state synchronized on this persistent worker thread
        let want_keep_awake = state.lock().map(|s| s.keep_awake_active).unwrap_or(false);
        if want_keep_awake != applied_keep_awake {
            quick_tools::apply_keep_awake(want_keep_awake);
            applied_keep_awake = want_keep_awake;
        }

        // 1-second timer + 20-20-20 eye-care tick
        let now = Instant::now();
        if now.duration_since(last_sec_tick) >= Duration::from_secs(1) {
            last_sec_tick = now;

            let mut persist_stats: Option<(u32, u32)> = None;
            let completed_msg = if let Ok(mut s) = state.lock() {
                let mut alert: Option<String> = None;

                if s.timer.running {
                    let was_pomodoro_focus = s.timer.mode == TimerMode::Pomodoro
                        && s.timer.pomodoro_phase == PomodoroPhase::Focus;
                    let focus_mins = (s.timer.total_sec / 60).max(1);
                    let msg = s.timer.tick_one_sec();
                    s.dirty_island = true;
                    s.dirty_taskbar = true;
                    if let Some(ref text) = msg {
                        if was_pomodoro_focus {
                            s.focus_sessions_today = s.focus_sessions_today.saturating_add(1);
                            s.focus_minutes_today =
                                s.focus_minutes_today.saturating_add(focus_mins);
                            persist_stats = Some((s.focus_sessions_today, s.focus_minutes_today));
                        }
                        s.push_notification(
                            "Timer",
                            "Timer Complete",
                            text.clone(),
                            NoticeKind::Timer,
                        );
                        s.push_notice("Timer Complete", text.clone(), None, NoticeKind::Timer);
                    }
                    alert = msg;
                }

                // 20-20-20 Eye-Care reminder (pauses during fullscreen games & DND)
                if s.config.eye_care_enabled && !s.all_islands_hidden_by_gaming && !s.dnd_active {
                    let interval_sec = s.config.eye_care_interval_min.max(5) * 60;
                    if s.eye_care_break_remaining_sec > 0 {
                        s.eye_care_break_remaining_sec =
                            s.eye_care_break_remaining_sec.saturating_sub(1);
                        if s.eye_care_break_remaining_sec == 0 {
                            s.eye_care_elapsed_sec = 0;
                            s.push_notice(
                                "Eye break done",
                                "Back to focus!",
                                None,
                                NoticeKind::Success,
                            );
                        }
                        s.dirty_island = true;
                    } else {
                        s.eye_care_elapsed_sec = s.eye_care_elapsed_sec.saturating_add(1);
                        if s.eye_care_elapsed_sec >= interval_sec {
                            s.eye_care_elapsed_sec = 0;
                            s.eye_care_break_remaining_sec = 20;
                            s.push_notice(
                                "Eye break · 20s",
                                "Look 20 ft away to rest your eyes",
                                Some(1.0),
                                NoticeKind::Timer,
                            );
                            if alert.is_none() {
                                alert = Some("Eye break".to_string());
                            }
                            s.dirty_island = true;
                        }
                    }
                } else if !s.config.eye_care_enabled
                    && (s.eye_care_elapsed_sec > 0 || s.eye_care_break_remaining_sec > 0)
                {
                    s.eye_care_elapsed_sec = 0;
                    s.eye_care_break_remaining_sec = 0;
                }

                alert
            } else {
                None
            };

            if let Some((sessions, minutes)) = persist_stats {
                save_today_focus_stats(sessions, minutes);
            }

            if completed_msg.is_some() {
                play_notification_beep();
            }
        }

        thread::sleep(Duration::from_millis(250));
    }
}
