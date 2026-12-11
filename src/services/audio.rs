use std::collections::HashMap;
use std::thread;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eRender, AudioSessionStateExpired, IAudioSessionControl2,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

use crate::services::system_monitor::resolve_process_exe_name;
use crate::services::{should_quit, ComGuard};
use crate::state::{AppAudioSession, AppState, AudioCommand, NoticeKind};

/// Spawn the Windows Core Audio (WASAPI) volume/mic/session mixer worker thread.
pub fn spawn(state: AppState) {
    let _ = thread::Builder::new()
        .name("nm-audio".into())
        .spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_loop(state);
            }));
        });
}

fn run_loop(state: AppState) {
    let _com = ComGuard::init_mta();

    let enumerator: IMMDeviceEnumerator =
        match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
            Ok(e) => e,
            Err(_) => return,
        };

    let mut last_vol: Option<f32> = None;
    let mut last_muted: Option<bool> = None;
    let mut last_mic_muted: Option<bool> = None;
    let mut last_sessions_poll = Instant::now() - Duration::from_secs(10);

    loop {
        if should_quit(&state) {
            break;
        }

        // Fullscreen game: the HUD/mixer are not visible, so skip the WASAPI
        // endpoint polling to keep the render thread's CPU budget free.
        if state
            .lock()
            .map(|s| s.all_islands_hidden_by_gaming)
            .unwrap_or(false)
        {
            thread::sleep(Duration::from_millis(500));
            continue;
        }

        // 1. Drain pending AudioCommands
        let cmds: Vec<AudioCommand> = if let Ok(mut s) = state.lock() {
            s.audio.pending_commands.drain(..).collect()
        } else {
            Vec::new()
        };

        let render_dev = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok() };
        let capture_dev = unsafe {
            enumerator
                .GetDefaultAudioEndpoint(eCapture, eCommunications)
                .or_else(|_| enumerator.GetDefaultAudioEndpoint(eCapture, eConsole))
                .ok()
        };

        let mut internal_master_change = false;
        let mut force_session_refresh = false;

        if !cmds.is_empty() {
            for cmd in cmds {
                match cmd {
                    AudioCommand::SetMasterVolume(v) => {
                        if let Some(ref dev) = render_dev {
                            if let Ok(ep) = unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) } {
                                let clamped = v.clamp(0.0, 1.0);
                                let _ = unsafe {
                                    ep.SetMasterVolumeLevelScalar(clamped, std::ptr::null())
                                };
                                internal_master_change = true;
                            }
                        }
                    }
                    AudioCommand::ToggleMasterMute => {
                        if let Some(ref dev) = render_dev {
                            if let Ok(ep) = unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) } {
                                let cur = unsafe { ep.GetMute().map(|b| b.as_bool()).unwrap_or(false) };
                                let _ = unsafe { ep.SetMute(!cur, std::ptr::null()) };
                                internal_master_change = true;
                            }
                        }
                    }
                    AudioCommand::SetMasterMute(m) => {
                        if let Some(ref dev) = render_dev {
                            if let Ok(ep) = unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) } {
                                let _ = unsafe { ep.SetMute(m, std::ptr::null()) };
                                internal_master_change = true;
                            }
                        }
                    }
                    AudioCommand::ToggleMicMute => {
                        if let Some(ref dev) = capture_dev {
                            if let Ok(ep) = unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) } {
                                let cur = unsafe { ep.GetMute().map(|b| b.as_bool()).unwrap_or(false) };
                                let _ = unsafe { ep.SetMute(!cur, std::ptr::null()) };
                            }
                        }
                    }
                    AudioCommand::SetSessionVolume(pid, v) => {
                        if let Some(ref dev) = render_dev {
                            apply_session_volume(dev, pid, v.clamp(0.0, 1.0));
                            force_session_refresh = true;
                        }
                    }
                    AudioCommand::ToggleSessionMute(pid) => {
                        if let Some(ref dev) = render_dev {
                            toggle_session_mute(dev, pid);
                            force_session_refresh = true;
                        }
                    }
                }
            }
        }

        // 2. Poll master volume & mute (~120ms responsiveness for keyboard volume keys)
        if let Some(ref dev) = render_dev {
            if let Ok(ep) = unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) } {
                let vol = unsafe { ep.GetMasterVolumeLevelScalar().unwrap_or(0.5) }.clamp(0.0, 1.0);
                let muted = unsafe { ep.GetMute().map(|b| b.as_bool()).unwrap_or(false) };

                let changed = match (last_vol, last_muted) {
                    (Some(pv), Some(pm)) => (vol - pv).abs() > 0.004 || muted != pm,
                    _ => false,
                };

                let first_read = last_vol.is_none();
                last_vol = Some(vol);
                last_muted = Some(muted);

                if first_read || changed {
                    if let Ok(mut s) = state.lock() {
                        s.audio.master_volume = vol;
                        s.audio.master_muted = muted;
                        s.dirty_island = true;
                        s.dirty_taskbar = true;

                        if changed && !internal_master_change && s.config.volume_hud {
                            let pct = (vol * 100.0).round() as u32;
                            if muted {
                                s.push_notice("Volume", "Muted", Some(0.0), NoticeKind::Volume);
                            } else {
                                s.push_notice(
                                    "Volume",
                                    format!("{pct}%"),
                                    Some(vol),
                                    NoticeKind::Volume,
                                );
                            }
                        }
                    }
                }
            }

            let raw_peak = unsafe { dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) }
                .ok()
                .and_then(|meter| unsafe { meter.GetPeakValue().ok() })
                .unwrap_or(0.0);
            let peak = if raw_peak.is_finite() {
                raw_peak.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if let Ok(mut s) = state.lock() {
                s.audio.master_peak = peak;
            }
        } else if let Ok(mut s) = state.lock() {
            s.audio.master_peak = 0.0;
        }

        // 3. Poll default capture (mic) mute state
        if let Some(ref dev) = capture_dev {
            if let Ok(ep) = unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) } {
                let mic_muted = unsafe { ep.GetMute().map(|b| b.as_bool()).unwrap_or(false) };
                if last_mic_muted != Some(mic_muted) {
                    last_mic_muted = Some(mic_muted);
                    if let Ok(mut s) = state.lock() {
                        s.audio.mic_muted = mic_muted;
                        s.dirty_island = true;
                        s.dirty_taskbar = true;
                    }
                }
            }
        }

        // 4. Enumerate per-app audio sessions every ~1.2s (or immediately after a mixer command)
        let now = Instant::now();
        if force_session_refresh || now.duration_since(last_sessions_poll) >= Duration::from_millis(1200) {
            last_sessions_poll = now;
            if let Some(ref dev) = render_dev {
                let sessions = enumerate_audio_sessions(dev);
                if let Ok(mut s) = state.lock() {
                    s.audio.sessions = sessions;
                    s.dirty_island = true;
                }
            }
        }

        thread::sleep(Duration::from_millis(120));
    }
}

fn enumerate_audio_sessions(render_dev: &IMMDevice) -> Vec<AppAudioSession> {
    let mut by_pid: HashMap<u32, AppAudioSession> = HashMap::new();

    unsafe {
        let Ok(mgr) = render_dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            return Vec::new();
        };
        let Ok(session_enum) = mgr.GetSessionEnumerator() else {
            return Vec::new();
        };
        let count = session_enum.GetCount().unwrap_or(0);

        for i in 0..count {
            let Ok(ctrl) = session_enum.GetSession(i) else {
                continue;
            };
            if let Ok(st) = ctrl.GetState() {
                if st == AudioSessionStateExpired {
                    continue;
                }
            }

            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let is_sys = ctrl2.IsSystemSoundsSession() == S_OK;
            let pid = ctrl2.GetProcessId().unwrap_or(0);
            if pid == 0 && !is_sys {
                continue;
            }

            let Ok(simple_vol) = ctrl.cast::<ISimpleAudioVolume>() else {
                continue;
            };
            let volume = simple_vol.GetMasterVolume().unwrap_or(1.0).clamp(0.0, 1.0);
            let muted = simple_vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            let peak = ctrl
                .cast::<IAudioMeterInformation>()
                .ok()
                .and_then(|m| m.GetPeakValue().ok())
                .unwrap_or(0.0)
                .clamp(0.0, 1.0);

            let display_name = if is_sys {
                "System Sounds".to_string()
            } else {
                resolve_session_name(pid, &ctrl)
            };

            by_pid
                .entry(pid)
                .and_modify(|existing| {
                    existing.peak = existing.peak.max(peak);
                })
                .or_insert_with(|| AppAudioSession {
                    id: format!("pid-{pid}"),
                    pid,
                    name: display_name,
                    volume,
                    muted,
                    peak,
                });
        }
    }

    let mut list: Vec<AppAudioSession> = by_pid.into_values().collect();
    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    list
}

fn resolve_session_name(
    pid: u32,
    ctrl: &windows::Win32::Media::Audio::IAudioSessionControl,
) -> String {
    if let Some(exe) = resolve_process_exe_name(pid) {
        let stripped = exe
            .strip_suffix(".exe")
            .or_else(|| exe.strip_suffix(".EXE"))
            .unwrap_or(&exe);
        if !stripped.is_empty() {
            let mut chars = stripped.chars();
            if let Some(first) = chars.next() {
                return format!("{}{}", first.to_uppercase(), chars.as_str());
            }
            return stripped.to_string();
        }
    }

    unsafe {
        if let Ok(pwstr) = ctrl.GetDisplayName() {
            let text = pwstr.to_string().unwrap_or_default();
            CoTaskMemFree(Some(pwstr.0 as *const _));
            if !text.is_empty() && !text.starts_with('@') {
                return text;
            }
        }
    }

    format!("App {pid}")
}

fn apply_session_volume(render_dev: &IMMDevice, target_pid: u32, volume: f32) {
    unsafe {
        let Ok(mgr) = render_dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            return;
        };
        let Ok(session_enum) = mgr.GetSessionEnumerator() else {
            return;
        };
        let count = session_enum.GetCount().unwrap_or(0);

        for i in 0..count {
            let Ok(ctrl) = session_enum.GetSession(i) else {
                continue;
            };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            if ctrl2.GetProcessId().unwrap_or(u32::MAX) == target_pid {
                if let Ok(simple_vol) = ctrl.cast::<ISimpleAudioVolume>() {
                    let _ = simple_vol.SetMasterVolume(volume, std::ptr::null());
                }
            }
        }
    }
}

fn toggle_session_mute(render_dev: &IMMDevice, target_pid: u32) {
    unsafe {
        let Ok(mgr) = render_dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            return;
        };
        let Ok(session_enum) = mgr.GetSessionEnumerator() else {
            return;
        };
        let count = session_enum.GetCount().unwrap_or(0);

        let mut target_mute: Option<bool> = None;
        for i in 0..count {
            let Ok(ctrl) = session_enum.GetSession(i) else {
                continue;
            };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            if ctrl2.GetProcessId().unwrap_or(u32::MAX) == target_pid {
                if let Ok(simple_vol) = ctrl.cast::<ISimpleAudioVolume>() {
                    let new_mute = match target_mute {
                        Some(m) => m,
                        None => {
                            let cur = simple_vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                            target_mute = Some(!cur);
                            !cur
                        }
                    };
                    let _ = simple_vol.SetMute(new_mute, std::ptr::null());
                }
            }
        }
    }
}
