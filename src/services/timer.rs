use std::thread;
use std::time::{Duration, Instant};

use crate::services::{notifications, quick_tools, should_quit};
use crate::state::{AppState, NoticeKind};

#[link(name = "user32")]
extern "system" {
    fn MessageBeep(utype: u32) -> i32;
}

const MB_ICONASTERISK: u32 = 0x0000_0040;

/// Play a subtle native Windows notification chime.
pub fn play_notification_beep() {
    unsafe {
        let _ = MessageBeep(MB_ICONASTERISK);
    }
}

/// Spawn the lightweight 1-second timer ticker & notice expiration worker thread.
pub fn spawn(state: AppState) {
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

        // 1-second timer tick
        let now = Instant::now();
        if now.duration_since(last_sec_tick) >= Duration::from_secs(1) {
            last_sec_tick = now;

            let completed_msg = if let Ok(mut s) = state.lock() {
                if s.timer.running {
                    let msg = s.timer.tick_one_sec();
                    s.dirty_island = true;
                    s.dirty_taskbar = true;
                    if let Some(ref text) = msg {
                        s.push_notification("Timer", "Timer Complete", text.clone(), NoticeKind::Timer);
                        s.push_notice("Timer Complete", text.clone(), None, NoticeKind::Timer);
                    }
                    msg
                } else {
                    None
                }
            } else {
                None
            };

            if completed_msg.is_some() {
                play_notification_beep();
            }
        }

        thread::sleep(Duration::from_millis(250));
    }
}
