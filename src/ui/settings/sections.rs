use crate::config::{
    AnimationSpeed, ClipboardViewMode, FontChoice, IslandAlignment, IslandShape, MonitorMode,
    MotionMode, MusicBackgroundStyle, MusicProgressStyle, PetKind, RestingMode, SettingsTheme,
    SurfaceStyle, TaskbarAppsMode, TaskbarLayout, TaskbarPosition, VisualizerStyle,
};
use crate::services::ai_agents;
use crate::theme::{Rgba, SurfacePalette};
use crate::win32::d2d::TextAlign;

use super::controls::UiBuilder;
use super::{Action, BoolField, RectF, SettingsSnapshot, SliderId};

// ---------------------------------------------------------------------------
// All 11 Settings Sections
// ---------------------------------------------------------------------------

pub(super) fn build_general(b: &mut UiBuilder<'_, '_>, snap: &SettingsSnapshot) {
    let cfg = &snap.cfg;
    b.group_title("APP BEHAVIOR");
    b.switch_row(
        "Run at startup",
        "Automatically launch Win11Notch when you sign in to Windows",
        cfg.run_at_startup,
        BoolField::RunAtStartup,
    );
    b.switch_row(
        "Keep Awake",
        "Prevent display and system sleep while enabled",
        cfg.keep_awake_enabled,
        BoolField::KeepAwake,
    );

    b.group_title("DISPLAYS");
    let monitor_modes: Vec<_> = MonitorMode::ALL
        .iter()
        .map(|&m| {
            (
                m.label(),
                cfg.monitor_mode == m,
                None,
                Action::SetMonitorMode(m),
            )
        })
        .collect();
    b.segmented_row_stacked(
        "Display placement",
        "Where the Island and Taskbar appear when several displays are connected",
        &monitor_modes,
    );

    b.group_title("READABILITY & MOTION");
    b.switch_row(
        "Higher contrast text",
        "Boost foreground legibility and border contrast on all surfaces",
        cfg.higher_contrast_text,
        BoolField::HigherContrast,
    );
    b.switch_row(
        "Reduce motion",
        "Snap transitions immediately without spring animations",
        cfg.reduce_motion,
        BoolField::ReduceMotion,
    );

    b.group_title("GLOBAL HOTKEYS");
    b.key_value_row("Toggle Dynamic Island", "Alt + Space");
    b.key_value_row("Cycle Taskbar Position", "Alt + Shift + T");
    b.key_value_row("Open Settings", "Alt + Shift + S");
    b.key_value_row("Screen Color Picker", "Alt + Shift + C");
    b.key_value_row("Screenshot Snip", "Alt + Shift + X");

    b.group_title("CONFIGURATION");
    b.action_row(
        "Config Folder",
        "Inspect or back up %APPDATA%\\NotchMonard\\config.json",
        "Open Config Folder",
        None,
        Action::OpenConfigFolder,
    );
    b.action_row(
        "Reset Defaults",
        "Restore all NotchMonard settings to factory defaults",
        "Reset Defaults",
        Some(Rgba::from_hex_alpha(0xEF4444, 0.28)),
        Action::ResetDefaults,
    );
}

pub(super) fn build_appearance(b: &mut UiBuilder<'_, '_>, snap: &SettingsSnapshot) {
    let cfg = &snap.cfg;
    // Appearance only holds design values shared by the whole app (Island +
    // Taskbar). The Notch/Island silhouette, resting state, and sizing live in
    // the Island section, mirroring how the Taskbar owns its own style.
    b.group_title("GLOBAL DESIGN");
    b.slider_row(
        "Corners",
        "Corner roundness shared by the Island and the Taskbar",
        cfg.corner_percent as f32 / 100.0,
        &format!("{}%", cfg.corner_percent),
        SliderId::CornerPercent,
    );

    let fonts: Vec<_> = FontChoice::ALL
        .iter()
        .map(|&f| (f.label(), cfg.font_family == f, None, Action::SetFont(f)))
        .collect();
    b.segmented_row(
        "Font",
        "DirectWrite UI typeface (falls back cleanly if uninstalled)",
        &fonts,
    );

    // Surface = colour family; its light or dark variant follows the theme below.
    let light = crate::theme::theme_is_light(cfg);
    let current = crate::theme::normalized_surface(cfg.surface);
    let surfaces: Vec<_> = SurfaceStyle::ALL
        .iter()
        .map(|&st| {
            let pal = SurfacePalette::from_style_theme(st, light, false);
            (
                st.themed_label(light),
                current == st,
                Some(pal.accent),
                Action::SetSurface(st),
            )
        })
        .collect();
    b.segmented_row(
        "Surface",
        "Colour family of the Taskbar, Notch and Start, in its light or dark variant",
        &surfaces,
    );

    let bar_themes: Vec<_> = SettingsTheme::ALL
        .iter()
        .map(|&t| (t.label(), cfg.bar_theme == t, None, Action::SetBarTheme(t)))
        .collect();
    b.segmented_row(
        "App theme",
        "Day or night base for the Taskbar, Notch, Start and Settings; System follows Windows",
        &bar_themes,
    );

    b.group_title("MOTION");
    let motions: Vec<_> = MotionMode::ALL
        .iter()
        .map(|&m| (m.label(), cfg.motion_mode == m, None, Action::SetMotion(m)))
        .collect();
    b.segmented_row("Motion", "Refresh cadence while animating", &motions);
}

pub(super) fn build_island(b: &mut UiBuilder<'_, '_>, snap: &SettingsSnapshot) {
    let cfg = &snap.cfg;
    b.group_title("NOTCH & ISLAND");
    b.switch_row(
        "Enable Notch / Dynamic Island",
        "Turn the top-center NotchMonard Island on or off",
        cfg.island_enabled,
        BoolField::IslandEnabled,
    );

    b.group_title("SILHOUETTE & RESTING STATE");
    let shapes: Vec<_> = IslandShape::ALL
        .iter()
        .map(|&s| (s.label(), cfg.shape == s, None, Action::SetShape(s)))
        .collect();
    b.segmented_row(
        "Shape",
        "Floating rounded pill or edge-hugging concave notch",
        &shapes,
    );

    b.slider_row(
        "Distance from top",
        "Vertical inset when using Island shape",
        cfg.distance_from_top as f32 / 40.0,
        &format!("{} px", cfg.distance_from_top),
        SliderId::DistanceFromTop,
    );
    b.slider_row(
        "Size",
        "Compact resting scale factor",
        (cfg.size_percent as f32 - 75.0) / 65.0,
        &format!("{}%", cfg.size_percent),
        SliderId::SizePercent,
    );
    b.slider_row(
        "Open size",
        "Expanded panel scale (100–200%)",
        ((cfg.open_size_percent as f32 - 100.0) / 100.0).clamp(0.0, 1.0),
        &format!("{}%", cfg.open_size_percent),
        SliderId::OpenSizePercent,
    );

    let rest_opts: Vec<_> = RestingMode::ALL
        .iter()
        .map(|&m| {
            (
                m.label(),
                cfg.resting_mode == m,
                None,
                Action::SetRestingMode(m),
            )
        })
        .collect();
    b.segmented_row_stacked(
        "When resting show",
        "Idle indicator displayed inside the compact island",
        &rest_opts,
    );

    let pets: Vec<_> = PetKind::ALL
        .iter()
        .map(|&k| (k.label(), cfg.pet == k, None, Action::SetPet(k)))
        .collect();
    b.segmented_row("Pet", "Companion shown in Pet resting mode", &pets);

    b.group_title("INTERACTION & BEHAVIOR");
    let alignments: Vec<_> = IslandAlignment::ALL
        .iter()
        .map(|&al| {
            (
                al.label(),
                cfg.island_alignment == al,
                None,
                Action::SetIslandAlignment(al),
            )
        })
        .collect();
    b.segmented_row(
        "Alignment",
        "Horizontal anchor along the top edge",
        &alignments,
    );
    let hover_locked = cfg.taskbar_enabled;
    let hover_sub = if hover_locked {
        "Inactive while the Win11Notch Taskbar is enabled — disable the Taskbar to use hover-only hiding"
    } else {
        "Desktop: hide until your cursor touches the top edge; fullscreen collapses to the mini pill"
    };
    b.switch_row_locked(
        "Hidden until hover",
        hover_sub,
        cfg.hidden_until_hover,
        BoolField::HiddenUntilHover,
        hover_locked,
    );
    b.switch_row(
        "Orbiting quick access buttons",
        "Show circular frosted quick-action buttons orbiting the expanded Island",
        cfg.orbit_buttons,
        BoolField::OrbitButtons,
    );
    b.slider_row(
        "Open delay",
        "Dwell before opening (50–300 ms)",
        ((cfg.open_delay_ms as f32 - 50.0) / 250.0).clamp(0.0, 1.0),
        &format!("{} ms", cfg.open_delay_ms),
        SliderId::OpenDelayMs,
    );
    b.slider_row(
        "Close delay",
        "Grace delay before collapse (80–600 ms)",
        ((cfg.hover_close_delay_ms as f32 - 80.0) / 520.0).clamp(0.0, 1.0),
        &format!("{} ms", cfg.hover_close_delay_ms),
        SliderId::HoverCloseDelayMs,
    );
    b.switch_row(
        "Reverse scrolling on island",
        "Invert mouse wheel tab cycling direction over the island",
        cfg.reverse_scroll,
        BoolField::ReverseScroll,
    );
    b.slider_row(
        "Tab scroll hold",
        "Hold delay per tab when scrolling (50–180 ms)",
        ((cfg.tab_scroll_delay_ms as f32 - 50.0) / 130.0).clamp(0.0, 1.0),
        &format!("{} ms", cfg.tab_scroll_delay_ms),
        SliderId::TabScrollDelayMs,
    );

    let speeds: Vec<_> = AnimationSpeed::ALL
        .iter()
        .map(|&sp| {
            (
                sp.label(),
                cfg.animation_speed == sp,
                None,
                Action::SetAnimSpeed(sp),
            )
        })
        .collect();
    b.segmented_row(
        "Animation speed",
        "Spring stiffness when expanding and collapsing",
        &speeds,
    );

    b.switch_row(
        "Hide in fullscreen / maximized (Detached taskbar)",
        "Collapse to the mini pill over fullscreen apps (detached dock)",
        cfg.hide_in_fullscreen,
        BoolField::HideInFullscreen,
    );
    b.switch_row(
        "Hide in fullscreen / maximized (Attached top bar)",
        "Collapse to the mini pill over fullscreen apps (top bar)",
        cfg.hide_in_fullscreen_attached,
        BoolField::HideInFullscreenAttached,
    );
    b.info_banner(
        "Hidden until hover vs. fullscreen hiding",
        "Hidden until hover applies only while the Taskbar is off. On the desktop it hides the island; in fullscreen or maximized apps it collapses to the mini pill — the same result as the switches above, so they never fight.",
        Rgba::from_hex(0x60A5FA),
    );

    b.group_title("NOW PLAYING & LYRICS");
    b.switch_row(
        "Show the song title in the closed island",
        "While music plays (non-fullscreen), show song title and artist between cover and bars",
        cfg.show_song_title_closed,
        BoolField::ShowSongTitleClosed,
    );
    b.switch_row(
        "Live Lyrics (LRCLIB)",
        "Look up synced lyrics from lrclib.net when a song is playing (no requests when off)",
        cfg.lyrics_enabled,
        BoolField::LyricsEnabled,
    );

    let music_bgs: Vec<_> = MusicBackgroundStyle::ALL
        .iter()
        .map(|&bg| {
            (
                bg.label(),
                cfg.music_background == bg,
                None,
                Action::SetMusicBackground(bg),
            )
        })
        .collect();
    b.segmented_row(
        "Card background",
        "Album colours or a plain dark surface",
        &music_bgs,
    );

    let progress_styles: Vec<_> = MusicProgressStyle::ALL
        .iter()
        .map(|&ps| {
            (
                ps.label(),
                cfg.music_progress_style == ps,
                None,
                Action::SetMusicProgressStyle(ps),
            )
        })
        .collect();
    b.segmented_row(
        "Music progress bar",
        "One UI wave, ripples, pixels, comet, song shape, simple, hearts",
        &progress_styles,
    );

    let vis: Vec<_> = VisualizerStyle::ALL
        .iter()
        .map(|&v| {
            (
                v.label(),
                cfg.visualizer_style == v,
                None,
                Action::SetVisualizer(v),
            )
        })
        .collect();
    b.segmented_row("Visualizer", "Now Playing audio spectrum style", &vis);
}

pub(super) fn build_taskbar(b: &mut UiBuilder<'_, '_>, snap: &SettingsSnapshot) {
    let cfg = &snap.cfg;
    b.group_title("TASKBAR MODE");
    let modes = [
        (
            "Both",
            cfg.taskbar_enabled && !cfg.taskbar_replace_windows,
            None,
            Action::SetTaskbarMode(true, false),
        ),
        (
            "Custom Only",
            cfg.taskbar_enabled && cfg.taskbar_replace_windows,
            None,
            Action::SetTaskbarMode(true, true),
        ),
        (
            "Windows Only",
            !cfg.taskbar_enabled,
            None,
            Action::SetTaskbarMode(false, false),
        ),
    ];
    b.segmented_row(
        "Taskbar mode",
        "Run both taskbars side-by-side, replace Windows taskbar, or use Windows only",
        &modes,
    );

    if cfg.taskbar_enabled {
        b.group_title("PLACEMENT & DETACHABLE DOCKING");

        let positions: Vec<_> = TaskbarPosition::ALL
            .iter()
            .map(|&pos| {
                (
                    pos.label(),
                    cfg.taskbar_position == pos,
                    None,
                    Action::SetTaskbarPosition(pos),
                )
            })
            .collect();
        b.segmented_row(
            "Position",
            "Dock to Top Bar (coexists with Island), Bottom, Left, Right, or float Detached",
            &positions,
        );

        let styles: Vec<_> = IslandShape::ALL
            .iter()
            .map(|&st| {
                (
                    st.label(),
                    cfg.taskbar_style == st,
                    None,
                    Action::SetTaskbarStyle(st),
                )
            })
            .collect();
        b.segmented_row(
            "Style",
            "Floating rounded pill or edge-hugging concave notch",
            &styles,
        );

        let layouts: Vec<_> = TaskbarLayout::ALL
            .iter()
            .map(|&ly| {
                (
                    ly.label(),
                    cfg.taskbar_layout == ly,
                    None,
                    Action::SetTaskbarLayout(ly),
                )
            })
            .collect();
        b.segmented_row(
            "Top bar layout",
            "Continuous full-width top bar or split left/right glass pills around the Island",
            &layouts,
        );

        let orient = [
            (
                "Horizontal",
                !cfg.taskbar_detached_vertical,
                None,
                Action::SetTaskbarDetachedVertical(false),
            ),
            (
                "Vertical",
                cfg.taskbar_detached_vertical,
                None,
                Action::SetTaskbarDetachedVertical(true),
            ),
        ];
        b.segmented_row(
            "Detached Orientation",
            "Layout used when Taskbar is floating freely in Detached mode",
            &orient,
        );

        let hh = cfg.taskbar_horizontal_height.clamp(35, 60);
        b.slider_row(
            "Horizontal dock height",
            "Custom bar height for Top, Bottom, and Detached Horizontal modes (35–60 px)",
            (hh - 35) as f32 / 25.0,
            &format!("{} px", hh),
            SliderId::TaskbarHorizHeight,
        );

        let vw = cfg.taskbar_vertical_width.clamp(36, 100);
        b.slider_row(
            "Vertical dock width",
            "Custom bar width for Left, Right, and Detached Vertical modes (36–100 px)",
            (vw - 36) as f32 / 64.0,
            &format!("{} px", vw),
            SliderId::TaskbarVertWidth,
        );

        b.info_banner(
        "Drag-to-Detach & Magnetic Edge Snap",
        "Grab the drag handle (or any empty bar area) and drag >20px off any edge to detach freely across monitors. Release within 24px of Top, Bottom, Left, or Right to snap & dock!",
        Rgba::from_hex(0x60A5FA),
    );

        b.group_title("DESKTOP INTEGRATION");
        let replace_sub = if cfg.taskbar_replace_windows {
            "Locked ON in Custom Only mode — switch Taskbar mode to Both or Windows Only to restore native taskbar"
        } else {
            "Off in Both mode — turn ON to switch to Custom Only and hide native Windows taskbar"
        };
        b.switch_row_locked(
            "Replace Windows Taskbar",
            replace_sub,
            cfg.taskbar_replace_windows,
            BoolField::TaskbarReplaceWindows,
            cfg.taskbar_replace_windows,
        );
        b.action_row(
            "Safety Recovery",
            "Immediately restore the native Windows taskbar if hidden",
            "Restore Windows Taskbar Now",
            Some(Rgba::from_hex_alpha(0x2563EB, 0.35)),
            Action::RestoreWindowsTaskbar,
        );
        b.switch_row(
        "Reserve Screen Work Area (AppBar)",
        "Prevents maximized and new windows from overlapping the docked taskbar (native taskbar behavior)",
        cfg.taskbar_reserve_space,
        BoolField::TaskbarReserveSpace,
    );
        b.switch_row(
            "Hide over maximized windows",
            "Automatically hide the taskbar when a maximized app is active",
            cfg.taskbar_hide_over_maximized,
            BoolField::TaskbarHideOverMax,
        );

        b.group_title("TASKBAR WIDGETS");
        b.switch_row(
            "Show Desktop button",
            "Add a slim Show Desktop strip at the far edge of the taskbar (Win+D)",
            cfg.taskbar_show_desktop_btn,
            BoolField::TaskbarShowDesktopBtn,
        );
        b.switch_row(
            "Group windows of the same app",
            "One button per app with a window count; click again to cycle its windows",
            cfg.taskbar_group_windows,
            BoolField::TaskbarGroupWindows,
        );

        b.group_title("APP BUTTONS ACROSS DISPLAYS");
        let apps_modes: Vec<_> = TaskbarAppsMode::ALL
            .iter()
            .map(|&m| {
                (
                    m.label(),
                    cfg.taskbar_apps_mode == m,
                    None,
                    Action::SetTaskbarAppsMode(m),
                )
            })
            .collect();
        b.segmented_row_stacked(
        "Taskbar apps on",
        "Mirror every app on all displays, or keep each app button on the display where its window is open",
        &apps_modes,
    );
        b.info_banner(
        "Why app icons repeat",
        "With \"All taskbars\" every running app appears on every taskbar. Pick \"Window's taskbar\" to show each app only on the display where it is open, or \"Main + window\" to keep everything on the main taskbar and only local apps on the others.",
        Rgba::from_hex(0x60A5FA),
    );
    }
}

pub(super) fn build_panels(b: &mut UiBuilder<'_, '_>, snap: &SettingsSnapshot) {
    let cfg = &snap.cfg;
    b.group_title("NOTIFICATIONS");
    b.switch_row(
        "Mirror notifications",
        "Surface incoming alerts as crisp Island banner pills",
        cfg.mirror_notifications,
        BoolField::MirrorNotifications,
    );
    b.slider_row(
        "Notification duration",
        "How long alert banners stay visible on the Island",
        ((cfg.notification_time_sec.clamp(2, 15) as f32) - 2.0) / 13.0,
        &format!("{} s", cfg.notification_time_sec),
        SliderId::NotificationTimeSec,
    );
    b.switch_row(
        "Clock times on notifications",
        "Show exact HH:MM timestamps instead of relative time labels",
        cfg.notifications_clock_times,
        BoolField::NotificationsClockTimes,
    );
    b.switch_row(
        "Keep notices longer",
        "Double the display time of temporary Island alerts",
        cfg.keep_notices_longer,
        BoolField::KeepNoticesLonger,
    );

    b.group_title("NOTIFICATION APP FILTERS");
    let mut filter_apps: Vec<String> = snap.seen_notification_apps.clone();
    for ex in &cfg.excluded_notification_apps {
        if !filter_apps.iter().any(|a| a.eq_ignore_ascii_case(ex)) {
            filter_apps.push(ex.clone());
        }
    }
    for app_name in filter_apps {
        let excluded = cfg.is_notification_app_excluded(&app_name);
        let sub = if excluded {
            "Excluded — notifications from this app will not appear in Notch"
        } else {
            "Allowed — notifications from this app appear in Notch"
        };
        let btn_label = if excluded { "Allow" } else { "Exclude" };
        b.action_row(
            &app_name,
            sub,
            btn_label,
            if excluded {
                Some(crate::theme::Rgba::from_hex_alpha(0xEF4444, 0.28))
            } else {
                None
            },
            Action::ToggleNotificationAppExclusion(app_name.clone()),
        );
    }

    b.group_title("PRODUCTIVITY PANELS");
    b.switch_row(
        "Files Shelf tab",
        "Keep a quick drag-and-drop file tray inside the Island",
        cfg.files_tab_enabled,
        BoolField::FilesTabEnabled,
    );
    let phone_sub = match &snap.send_to_phone_url {
        Some(url) => format!("Active LAN URL: {url}"),
        None => format!("Local Wi-Fi drop server on port {}", cfg.send_to_phone_port),
    };
    b.switch_row(
        "Send to Phone over local Wi-Fi",
        &phone_sub,
        cfg.send_to_phone_enabled,
        BoolField::SendToPhoneEnabled,
    );
    b.switch_row(
        "Clipboard History",
        "Track recent copied text, images, files, and #HEX color swatches",
        cfg.clipboard_history_enabled,
        BoolField::ClipboardHistoryEnabled,
    );
    let clip_views: Vec<_> = ClipboardViewMode::ALL
        .iter()
        .map(|&vm| {
            (
                vm.label(),
                cfg.clipboard_view_mode == vm,
                None,
                Action::SetClipboardViewMode(vm),
            )
        })
        .collect();
    b.segmented_row(
        "Clipboard view",
        "Large preview cards with type headers or a compact 2-column grid (also switchable from the Clipboard tab)",
        &clip_views,
    );
    b.switch_row(
        "Downloads watcher",
        "Watch your Downloads folder for quick drag/open access",
        cfg.downloads_watch_enabled,
        BoolField::DownloadsWatchEnabled,
    );
}

pub(super) fn build_huds_audio(b: &mut UiBuilder<'_, '_>, snap: &SettingsSnapshot) {
    let cfg = &snap.cfg;
    b.group_title("ON-SCREEN HUDS");
    b.switch_row(
        "Volume HUD on island",
        "Show live volume bar pill whenever system volume changes",
        cfg.volume_hud,
        BoolField::VolumeHud,
    );
    b.switch_row(
        "Brightness HUD on island",
        "Show display brightness indicator pill on the island",
        cfg.brightness_hud,
        BoolField::BrightnessHud,
    );

    b.group_title("LIVE AUDIO CONTROLS");
    b.slider_row(
        "Master Volume",
        "Adjust default Windows playback endpoint directly",
        snap.audio_vol,
        &format!("{:.0}%", snap.audio_vol * 100.0),
        SliderId::MasterVolume,
    );
    b.action_row(
        "Speaker Output",
        if snap.audio_muted {
            "Currently muted"
        } else {
            "Audio output active"
        },
        if snap.audio_muted {
            "Unmute Speakers"
        } else {
            "Mute Speakers"
        },
        if snap.audio_muted {
            Some(Rgba::from_hex_alpha(0xEF4444, 0.32))
        } else {
            None
        },
        Action::ToggleMasterMute,
    );
    b.action_row(
        "Microphone Input",
        if snap.mic_muted {
            "Default microphone is muted"
        } else {
            "Default microphone is live"
        },
        if snap.mic_muted {
            "Unmute Mic"
        } else {
            "Mute Mic"
        },
        if snap.mic_muted {
            Some(Rgba::from_hex_alpha(0xEF4444, 0.32))
        } else {
            None
        },
        Action::ToggleMicMute,
    );
}

pub(super) fn build_gaming(b: &mut UiBuilder<'_, '_>, snap: &SettingsSnapshot) {
    let cfg = &snap.cfg;
    b.group_title("GAMING SAFETY");
    b.switch_row(
        "Disable Notch while gaming",
        "Hide the Island completely while a fullscreen game is running (prevents accidental hover-open in FPS/mouse games, pauses render loop, and releases the 1ms timer)",
        cfg.disable_island_while_gaming,
        BoolField::DisableIslandWhileGaming,
    );

    b.group_title("GAMER OVERLAY");
    b.switch_row(
        "Gamer Overlay strip",
        "Ultra-lightweight translucent top-corner telemetry pill",
        cfg.gamer_overlay_enabled,
        BoolField::GamerOverlayEnabled,
    );
    b.switch_row(
        "Show strip everywhere",
        "Keep the telemetry strip visible on desktop, not only in fullscreen",
        cfg.gamer_show_everywhere,
        BoolField::GamerShowEverywhere,
    );

    b.group_title("TELEMETRY READOUTS");
    b.switch_row(
        "Show FPS",
        "Estimated frame pacing readout",
        cfg.gamer_show_fps,
        BoolField::GamerShowFps,
    );
    b.switch_row(
        "Show CPU",
        "Real-time processor load percentage",
        cfg.gamer_show_cpu,
        BoolField::GamerShowCpu,
    );
    b.switch_row(
        "Show GPU",
        "Graphics processor load readout",
        cfg.gamer_show_gpu,
        BoolField::GamerShowGpu,
    );
    b.switch_row(
        "Show RAM",
        "Memory utilization readout",
        cfg.gamer_show_ram,
        BoolField::GamerShowRam,
    );
    b.switch_row(
        "Show Network",
        "Live download/upload throughput",
        cfg.gamer_show_net,
        BoolField::GamerShowNet,
    );
}

pub(super) fn build_streaming(b: &mut UiBuilder<'_, '_>, snap: &SettingsSnapshot) {
    let cfg = &snap.cfg;
    b.group_title("CAPTURE PRIVACY");
    b.switch_row(
        "Hide from screenshots & recordings",
        "Applies WDA_EXCLUDEFROMCAPTURE across Island, Taskbar, and Overlay",
        cfg.hide_from_capture,
        BoolField::HideFromCapture,
    );

    b.group_title("OBS STUDIO WEBSOCKET");
    b.switch_row(
        "Enable OBS Studio integration",
        "Monitor live OBS streaming and recording indicators",
        cfg.obs_enabled,
        BoolField::ObsEnabled,
    );

    let status_text = if snap.obs_connected {
        let mut s = "Connected".to_string();
        if snap.obs_streaming {
            s.push_str(" · LIVE");
        }
        if snap.obs_recording {
            s.push_str(" · REC");
        }
        s
    } else {
        "Not found".to_string()
    };
    b.action_row(
        "OBS WebSocket Status",
        &format!("127.0.0.1:{} — {}", cfg.obs_port, status_text),
        if snap.obs_connected {
            "Connected · Retest"
        } else {
            "Test Connection"
        },
        if snap.obs_connected {
            Some(Rgba::from_hex_alpha(0x10B981, 0.32))
        } else {
            None
        },
        Action::ProbeObs,
    );

    // Port display & quick stepper
    let s = b.s;
    let h = 58.0 * s;
    if !b.is_drawing() || !b.is_visible(h) {
        b.y += h;
        return;
    }
    let r = b.flat_row(h);
    b.draw_row_labels(
        r,
        "OBS WebSocket Port",
        "Default OBS v5 port is 4455",
        200.0 * s,
    );
    let btn_sz = 32.0 * s;
    let port_w = 80.0 * s;
    let cy = r.y + (h - btn_sz) * 0.5;
    let minus_r = RectF::new(
        r.x + r.w - (btn_sz * 2.0 + port_w + 16.0 * s),
        cy,
        btn_sz,
        btn_sz,
    );
    let port_r = RectF::new(minus_r.x + btn_sz + 6.0 * s, cy, port_w, btn_sz);
    let plus_r = RectF::new(port_r.x + port_w + 6.0 * s, cy, btn_sz, btn_sz);
    b.draw_button(minus_r, "-", None, Action::AdjustObsPort(-1));
    b.c.fill_rounded_rect(
        port_r.x,
        port_r.y,
        port_r.w,
        port_r.h,
        7.0 * s,
        7.0 * s,
        b.pal.bg_control,
    );
    b.c.draw_text(
        &cfg.obs_port.to_string(),
        port_r.x,
        port_r.y,
        port_r.w,
        port_r.h,
        b.font,
        13.5 * s,
        true,
        b.pal.text_primary,
        TextAlign::Center,
    );
    b.draw_button(plus_r, "+", None, Action::AdjustObsPort(1));
    b.y += h;
}

pub(super) fn build_ai_agents(
    b: &mut UiBuilder<'_, '_>,
    snap: &SettingsSnapshot,
    statuses: &[(
        &'static str,
        &'static str,
        &'static str,
        ai_agents::AgentHookStatus,
    ); 4],
) {
    let cfg = &snap.cfg;
    b.group_title("AI AGENT TRACKING");
    b.switch_row(
        "Show AI Agents on island",
        "Display live coding agent status, tool use, and waiting indicators",
        cfg.ai_agents_enabled,
        BoolField::AiAgentsEnabled,
    );
    b.switch_row(
        "Tell me when one finishes",
        "Push an Island notice when an agent finishes or requests attention",
        cfg.ai_notify_on_finish,
        BoolField::AiNotifyOnFinish,
    );

    b.action_row(
        "Local Hook Server",
        &format!(
            "POST http://127.0.0.1:{}/agent (loopback only, {} active)",
            cfg.ai_hook_port, snap.agents_count
        ),
        "Clear Sessions",
        None,
        Action::ClearAgentSessions,
    );

    b.group_title("CONNECTED CODING AGENTS");
    for &(id, name, path_hint, status) in statuses {
        let (status_desc, btn_lbl, btn_bg) = match status {
            ai_agents::AgentHookStatus::Connected => (
                format!("Connected · {path_hint}"),
                "Disconnect",
                Some(Rgba::from_hex_alpha(0x10B981, 0.30)),
            ),
            ai_agents::AgentHookStatus::NotConnected => (
                format!("Not connected · {path_hint}"),
                "Connect",
                Some(Rgba::from_hex_alpha(0x2563EB, 0.32)),
            ),
            ai_agents::AgentHookStatus::NotFound => {
                (format!("Not found · {path_hint}"), "Not Found", None)
            }
        };
        b.action_row(
            name,
            &status_desc,
            btn_lbl,
            btn_bg,
            Action::ToggleAgentHook(id),
        );
    }
}

pub(super) fn build_utilities(b: &mut UiBuilder<'_, '_>, snap: &SettingsSnapshot) {
    b.group_title("VORSSAINT QUICK TOOLS");
    b.action_row(
        "Keep Awake",
        "Prevent display and system sleep while active",
        if snap.cfg.keep_awake_enabled {
            "Turn Off"
        } else {
            "Keep Awake"
        },
        None,
        Action::ToolKeepAwake,
    );
    b.action_row(
        "Screenshot Snip",
        "Launch Windows 11 native Snipping Tool overlay (Alt+Shift+X)",
        "Snip Screen",
        None,
        Action::ToolSnip,
    );
    let color_sub = match &snap.last_color {
        Some(hex) => format!("Last picked color: {hex} (copied to clipboard)"),
        None => "Sample pixel color under cursor as #RRGGBB (Alt+Shift+C)".to_string(),
    };
    b.action_row(
        "Color Picker",
        &color_sub,
        "Pick Color",
        None,
        Action::ToolColorPicker,
    );
    b.action_row(
        "Windows Dark Mode",
        "Toggle Windows 11 Apps & System dark/light theme immediately",
        "Toggle Dark Mode",
        None,
        Action::ToolDarkMode,
    );
    b.action_row(
        "Empty Recycle Bin",
        "Silently clear the Windows Recycle Bin across all drives",
        "Empty Recycle Bin",
        Some(Rgba::from_hex_alpha(0xEF4444, 0.25)),
        Action::ToolEmptyRecycleBin,
    );

    b.group_title("LIVE WORKSPACE SUMMARY");
    b.key_value_row("CPU Load", &format!("{:.1}%", snap.cpu_pct));
    b.key_value_row(
        "Memory Usage",
        &format!("{:.1} / {:.1} GB", snap.ram_used_gb, snap.ram_total_gb),
    );
    b.key_value_row("Clipboard Items", &snap.clipboard_count.to_string());
    b.key_value_row("Files Shelf Entries", &snap.files_count.to_string());
    b.key_value_row("Recorded Notifications", &snap.notif_count.to_string());
    b.key_value_row("Tracked AI Agents", &snap.agents_count.to_string());
}

pub(super) fn build_about(b: &mut UiBuilder<'_, '_>) {
    let s = b.s;
    b.group_title("APPLICATION");
    let hero_h = 114.0 * s;
    if b.is_drawing() && b.is_visible(hero_h + 14.0 * s) {
        let r = b.row_card_bg(hero_h);
        let logo_sz = 62.0 * s;
        b.c.fill_vertical_gradient_rounded_rect(
            r.x + 18.0 * s,
            r.y + 24.0 * s,
            logo_sz,
            logo_sz,
            14.0 * s,
            Rgba::from_hex(0x2563EB),
            Rgba::from_hex(0x7C3AED),
        );
        b.c.draw_text(
            "N",
            r.x + 18.0 * s,
            r.y + 24.0 * s,
            logo_sz,
            logo_sz,
            b.font,
            30.0 * s,
            true,
            Rgba::WHITE,
            TextAlign::Center,
        );
        b.c.draw_text(
            concat!("Win11Notch v", env!("CARGO_PKG_VERSION")),
            r.x + 96.0 * s,
            r.y + 22.0 * s,
            r.w - 114.0 * s,
            28.0 * s,
            b.font,
            20.0 * s,
            true,
            b.pal.text_primary,
            TextAlign::Left,
        );
        b.c.draw_text_wrapped(
            "Fast, ultra-low-RAM native Windows 11 Dynamic Island / Notch + Detachable & Top-Bar-Dockable Taskbar + Desktop Utility Suite.",
            r.x + 96.0 * s,
            r.y + 54.0 * s,
            r.w - 114.0 * s,
            48.0 * s,
            b.font,
            13.5 * s,
            false,
            b.pal.text_secondary,
        );
    }
    b.y += hero_h + 14.0 * s;

    b.group_title("ARCHITECTURE");
    b.key_value_row("Runtime Stack", "Pure Rust + Win32");
    b.key_value_row("Graphics Engine", "Direct2D + DirectWrite + WIC");
    b.key_value_row("WebView / Electron", "None (0 MB overhead)");
    b.key_value_row("Configuration File", "%APPDATA%\\NotchMonard\\config.json");

    b.spacer(8.0);
    b.info_banner(
        "Inspired by Vorssaint Utils & NotchPixel",
        "Crafted for Windows 11 power users who want a silky macOS-inspired Dynamic Island alongside a truly detachable, magnetic-snapping Top Bar Taskbar.",
        Rgba::from_hex(0xA78BFA),
    );
}
