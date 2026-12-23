## Win11Notch v0.7.0

Fast, ultra-low-RAM native **Windows 11 Dynamic Island / MacBook Notch**, **Detachable & Top-Bar-Dockable Taskbar**, and **Desktop Utility Suite** built in pure Rust + Win32 + Direct2D/DirectWrite.

> **Zero external dependencies:** No Rust toolchain, no .NET, no Electron, no WebView2, and statically linked CRT (`+crt-static`) — works out of the box on any Windows 10/11 x64 PC.

---

### What's New in v0.7.0

- **Taffy Flexbox / CSS Grid Layout Engine (`src/ui/layout.rs`, `Cargo.toml`):**
  - Added pure-Rust `taffy = "0.7"` CSS Flexbox & Grid layout bridge over Direct2D for crisp, overlap-free UI layout across Island tabs and controls.
- **New Productivity Services (`src/services/`):**
  - **Calendar (`calendar.rs`):** ICS event parsing (timed & all-day events, upcoming window filtering) integrated with the taskbar calendar popup grid.
  - **Smart Clipboard (`clipboard_smart.rs`):** Auto-detection and transforms for Base64, URL encoding, JSON, HEX colors, URLs/emails, Unix timestamps, and file path separators.
  - **Currency Converter (`currency.rs`):** Fast currency conversion directly in Start Menu smart search (supports symbols and compact queries).
  - **Git Context (`git_context.rs`):** Repository branch/status detection and agent context prompt builder.
  - **Snippets (`snippets.rs`):** Persistent trigger-ranked text snippets with smart search support.
  - **Virtual Desktops (`virtual_desktop.rs`):** Live Windows virtual desktop indexing and sliding taskbar range indicator.
  - **Window Snap (`window_snap.rs`):** Left/right half, center focus, and maximize layout calculations clamped to the live work area.
- **Island, Taskbar, Start Menu & Jump List Upgrades (`src/ui/`, `src/win32/jumplist.rs`):**
  - Refreshed icons, Island primary/secondary tabs, Settings sections, gamer overlay, Start Menu keyboard/touchpad navigation (`Tab`, arrow keys, horizontal wheel), taskbar pinned-app drag reordering, network speed formatting, and Jump List recent-item deduplication.
  - Expanded unit test suite to **111 passing tests**.

### Previous Highlights (v0.6.0)

- **Live Call Pill & Notifications Call Strip (`src/services/privacy.rs`, `src/ui/island/`):**
  - Known calling apps (Telegram, Viber, Teams, Skype, WhatsApp, Discord, Zoom, etc.) actively capturing the microphone now display a live call pill with elapsed duration in the collapsed notch.
  - The pill names the peer from the call window's title (e.g. `"Telegram · Victor Starshiy"`); clicking brings that call window forward (falling back to the app's main window or relaunching it), and hovering opens the Island on the **Notifications** tab.
  - Added a live-call strip with a **Show** button on the **Notifications** tab.
  - Reads microphone capture directly from live WASAPI capture sessions (also feeding privacy dots) since `CapabilityAccessManager` can stop updating, and persists call start times in `%APPDATA%\NotchMonard\capture_seen.json` (keyed by exe and PID) so restarts no longer reset call duration.
- **Persistent Files Shelf (`src/services/files_shelf.rs`):**
  - Parked file paths now persist across restarts and reinstalls in `%APPDATA%\NotchMonard\files_shelf.json` (missing paths are automatically dropped on load).
- **Stop DDC/CI Brightness Polling (`src/services/brightness.rs`):**
  - DDC/CI monitors are no longer polled every 3.6s (I2C reads repeatedly closed the monitor's own OSD menu). Brightness is now re-read at startup, on display topology changes, and when the Island opens.

### Previous Highlights (v0.5.8)

- **Reliable SMTC Album Art Fetching (`src/services/media.rs`):**
  - Added automatic delayed thumbnail retries (`650ms` interval, up to 15 attempts) plus a `1.6s` post-change re-check so Chromium/Brave YouTube album art updates seamlessly instead of getting stuck on the browser fallback icon.
  - Added `stream.Seek(0)` and full loop reading in `decode_thumbnail_rgba()` for partial WinRT stream loads.
- **LRCLIB UTF-8, Remix & Strict Artist Matching (`src/services/lyrics.rs`):**
  - Replaced `curl.exe --data-urlencode` with native Rust UTF-8 percent-encoding so Cyrillic and other non-ASCII tracks query LRCLIB cleanly on Windows.
  - Added progressive candidate cleanup (`strip_featuring`, `strip_all_parentheticals`, `primary_artist`) for remixes/multi-artist tracks and strict `artist_matches_result()` filtering to prevent wrong-artist lyrics.
- **Light/Dark Slider Contrast & Scaling Fixes (`src/ui/island/tabs_primary.rs`, `src/ui/taskbar/`, `src/ui/settings/`):**
  - Fixed vertical Brightness/Volume slider text & icon contrast on Light and Dark themes based on actual fill height (`fill_h`).
  - Exact work area reservation on every display, DPI-only Settings scaling, resting Notch clock scaling with taskbar height, and refined tray icon sizing (`TRAY_ICON_FRACTION = 0.40`).

### Previous Highlights (v0.5.3)

- **Right-Click Jump Lists & Uniform Native Tray Icons (`src/ui/taskbar/`):**
  - Right-clicking taskbar apps now opens native Windows Jump Lists (recent files, app tasks, and pinned items).
  - System tray glyphs are rendered natively with uniform icon sizing across DPI scales.
- **Unified Light / Dark Theme & Per-Surface Variants:**
  - Added single **Taskbar & Notch theme** (`System` / `Dark` / `Light`) applying across Taskbar, Notch/Island, and Start, with dedicated dark and light variants for every surface (`Glass`, `Graphite`, `Rose`, `Sakura`, `Frost`, `Pure White`, etc.).
  - Smooth water-drop opening animation for Settings.
- **Taskbar Status, Network & Flyout Toggles:**
  - Added right-zone network status (Wi-Fi/Ethernet), laptop battery & charging indicator, and clickable active keyboard layout indicator (`ENG`/`RON`/`RUS`) with layout switcher menu.
  - Added taskbar flyout toggles, Live Activities, smarter Start indexing, and vertical Clipboard mode.
- **Background Apps & Shell Toast Activation:**
  - Fixed Background Apps clicks to focus/open the app's real window instead of internal helper/cloaked windows, smoothed notification transitions, and switched toast activation to shell-only handling.

### Previous Highlights (v0.4.6)

- **Game-Safe Performance & Dynamic 1ms Timer (`src/main.rs`, `src/win32/dpi.rs`):**
  - `timeBeginPeriod(1)` is now acquired only while UI animations are actively running and released (`timeEndPeriod`) when idle or hidden.
  - During fullscreen games, tick rate automatically drops to **30Hz**, hidden Island rendering is skipped, foreground window checks are signature-cached, and heavy background pollers (Taskbar enumeration, System Monitor, SMTC, WASAPI) are gated.
- **Multi-Monitor Dedupe & Display Watchdog:**
  - Added per-monitor Island/Taskbar deduplication, preserved `MonitorTarget` bindings across temporary display disconnects, and a 2-second physical monitor watchdog to prevent overlapping Island instances after GPU driver resets or reconnects.
- **"Disable Notch while gaming" (`Settings → Gaming`, ON by default):**
  - Automatically hides the Island completely during fullscreen games (preventing accidental hover-open in FPS/mouse games) and restores it cleanly when exiting.
- **Instant Logon Startup (`src/services/quick_tools.rs`):**
  - Switched `Run at startup` to a zero-delay Windows Task Scheduler `LogonTrigger` (`Delay=PT0S`, `Priority=5`), eliminating Explorer's ~10s `CurrentVersion\Run` startup delay.
- **Popup-Safe Fullscreen Stealth (`src/win32/dpi.rs`):**
  - Context menus, emoji reaction bars, dropdowns, and owned modal dialogs inside fullscreen/maximized apps (e.g. Telegram Desktop right-click menus) now resolve the underlying parent window via `GW_OWNER` / `GA_ROOTOWNER` and Z-order traversal so the Notch stays in stealth mode.
- **AI Agents Tab Spotlight & Workspace Click-to-Focus (`src/ui/island/tabs_secondary.rs`, `src/services/wpn_activate.rs`):**
  - Replaced the large `Hook :47824` card with a compact header `Hooks` pill and spotlighted the active Agentic App in a full-width Hero Card showing app name, status, current event/action, and workspace details.
  - Clicking any agent card, session row, or `Agent` toast banner focuses the matching app window (including workspace folder matching, e.g. `Tiziana` vs `Default Project`).
- **Contextual Hover-Open per Active Event (`src/ui/island/mod.rs`):**
  - Hovering or clicking the closed Island automatically opens the tab matching the currently displayed collapsed event (`Music`, `AI Agents`, `Timer`, `Alerts`, `Clip`, `Controls`, `System`, etc.).

### Previous Highlights (v0.4.0)

- **Interactive Monitor Brightness Slider (`src/services/brightness.rs`):**
  - Replaced the static `CPU %` vertical pill in the **Controls** tab with a live draggable & wheel-adjustable **Monitor Brightness** vertical slider (paired alongside **Master Volume**).
  - Supports internal laptop displays via Windows COM WMI (`ROOT\WMI` `WmiMonitorBrightness` / `WmiSetBrightness`) with automatic `dxva2.dll` DDC/CI fallback for external monitors, external-change sync, and live brightness HUD feedback.
- **Live Windows & OEM Power Plan Synchronization (`src/services/system_monitor.rs`):**
  - Fixed the **Controls** tab `Battery | Balanced | Performance` selector so the active pill reflects the real active Windows power scheme (`powrprof.dll` `PowerGetActiveScheme`) instead of staying stuck on `Balanced`.
  - Added dynamic OEM power plan resolution (`powercfg /list` fallback for laptop vendor schemes like OEM `Performance`) and asynchronous plan switching.
- **2-Zone Mouse Wheel Split & Section Scrollbars:**
  - Scrolling with the cursor over the **top section strip** switches between the 12 Island tabs, while scrolling **inside any section body** locks focus to that section and scrolls its internal list (`Alerts`, `Files`, `Clipboard`, `System`, `Agents`, `Mixer`, `Downloads`) with visual scrollbar indicators.
  - In **Mixer**, when more than 4 audio sessions are present, scrolling over **App Sessions** cleanly scrolls the session list instead of changing volume accidentally.
- **Samsung One UI 9 Style `YouTube` Media Progress Bar:**
  - Redesigned the `YouTube` progress style with dual layered coral-red animated wave ribbons above the active track and a crisp white-ringed red thumb, clearly distinguishing it from `Simple`.

### Previous Highlights (v0.3.6)

- **240Hz High-Refresh Motion Tiers:** Added **Motion** cadence tiers (`Fluid` up to 240Hz, `Balanced` 60/120Hz, `Battery Saver` 30fps) powered by `CreateWaitableTimerExW` (`HIGH_RESOLUTION`) + DWM `DwmFlush` cadence pacing for buttery-smooth notch animations on 120Hz–280Hz monitors.
- **Music Card Refresh, 7 Progress Bar Styles & Rolling Lyrics:**
  - Added **Album Colours** aurora background mode alongside **Plain** surface, **YouTube** red progress bar with neutral grey position thumb (set as default, plus `Wave`, `Pixels`, `Comet`, `Song shape`, `Simple`, and `Hearts` — with `Wave` NaN geometry fix), and **Show song title in closed island** toggle (respecting fullscreen stealth).
  - Live SMTC `LastUpdatedTime` timeline extrapolation + **LRCLIB** YouTube title cleanup + containerless **Spotify-style smooth rolling lyrics** with active-line radial glow and `0.08s` lead sync.
- **Deep-Link Notification Activation & Extended App Support:**
  - Added **Outlook** (`New Outlook` `ms-outlook:` protocol & Classic `OUTLOOK.EXE`), **Viber**, **Microsoft Teams**, and **Steam** notification normalization, brand accent colors, and exclusion aliases.
  - Added `wpndatabase.db` + `INotificationActivationCallback` + protocol URI deep-linking so clicking a **Telegram** chat or **Outlook** email notification opens that exact conversation/message instead of just focusing the app window.
- **Clipboard Section Rework (2 View Modes & Category Filters):**
  - Added **`All` / `Text` / `Images` / `Files`** filter pills, **`Cards`** (3 large horizontal preview cards with color-coded headers, wrapped text, large `240×150` image thumbnails, file badges, and relative age) and **`Compact list`** (2×3 compact tile grid) switchable via the top-right toggle or **Settings → Panels & Utilities**.
  - Clicking any item immediately copies it (including `CF_HDROP` file list support) and promotes it to the active `#1` (`Now` / `Ready`) slot for instant pasting.
- **Fullscreen Stealth & Priority Polish:**
  - Strict `hide_in_fullscreen` stealth collapse eliminates idle-pet flashes when closing the island over fullscreen/maximized apps, removes the `top: 0` border seam on open notch strokes, and prioritizes **Playing Media** above routine `Antigravity · running` status in the closed island (reserving interruption for urgent `needs_attention` / `error` prompts).

### Previous Highlights (v0.3.0)

- **Official Windows Installer (`Win11Notch-0.3.0-Setup.exe`):** Inno Setup 6.7 installer targeting `C:\Program Files\Win11Notch\`, bundling all custom SIL-OFL font files (`Geist`, `Inter`, `Manrope`, `Noto Sans`, `Nunito`, `Roboto`), icons, documentation (`README.md`, `LICENSE`, `PRIVACY.md`, `SECURITY.md`), optional autostart, and graceful upgrade/uninstall hooks.
- **Unified 240Hz Scrollable Settings UI:** Scroll seamlessly through all 11 Settings sections with bold cross-section dividers, draggable scrollbar, bidirectional sidebar highlighting, animated section gliding, viewport culling, and `D2D1_PRESENT_OPTIONS_IMMEDIATELY` + 4ms smooth scrolling for 240Hz displays.
- **Event-Driven Top Bar Z-Order Guard & Clean TOP Replacement:** Switched Island topmost recovery to pure Win32 `SetWinEventHook` events (0% idle CPU, immune to Explorer/taskbar reorder races) and eliminated work-area bounce/double-stacking when replacing a top-docked native Windows taskbar, reserving `bar_h + 10px` cleanly for Top Bar + protruding Notch.
- **Crisp Unclipped Taskbar App Icons:** Unified `HICON` decoding using true `GetObjectW` bitmap dimensions (with mask/monochrome support and bilinear downsampling above 96px), removed rounded-corner icon clipping, aligned square app slots, and switched D2D bitmap cache keys to content hashing.
- **Custom Dock Sizing (`35–100 px`) & Stacked Top Clock:** Added **Horizontal dock height** (`35–100 px`, default `50 px`) and **Vertical dock width** (`36–100 px`, default `60 px`) sliders in **Settings → Taskbar**, plus 2-row Time/Date pill (`+30%` larger typography) and width-fitted Metrics/Media pills.
- **Fullscreen / Maximized Stealth Pill Override (Detached vs Attached):** Split into separate **Detached taskbar** and **Attached top bar** toggles; when enabled over fullscreen or maximized apps (including maximized Settings), the Island collapses into the unobtrusive mini black top capsule (`88×5 px`) instead of blocking tabs or disappearing completely.
- **Graceful Taskbar & Work-Area Recovery (`--quit` / `--restore-taskbar`):** Named session quit event (`Local\NotchMonardQuitEvent`) and console control handler guarantee native Windows taskbar + work area restoration on clean exits, upgrades, uninstalls, and build restarts.
- **SignPath Code Signing & Opt-In `uiAccess` Manifest:** Added `PRIVACY.md`, `SECURITY.md`, Code Signing Policy in `README.md`, and `--features uiaccess` / `WIN11NOTCH_UIACCESS=1` manifest support.

### Previous Highlights (v0.2.2)

- **Clean Top Bar Spacing:** Restored `1px` top spacing for the `Split` Top Bar and invisible AppBar safe-zone separation.

### Previous Highlights (v0.2.1)

- **Taskbar `Island` vs `Notch` Styles:** Implemented distinct **Island** and **Notch** rendering across Top, Bottom, Left, and Right docked bars, Custom Only lock state, and `Win11Notch` branding.

### Previous Highlights (v0.2.0)

- **Notification Border Accent & Maximal App Support:** Incoming Windows app notifications (WinRT `UserNotificationListener` + universal UI Automation fallback) light up the Notch border with a crisp `2px solid` color sampled from the app's icon, plus per-app Allow/Exclude filters in **Settings → Panels → Notification App Filters**.
- **Proportional Music Card & Stage Visualizer:** Expanded Notch (`100%–200%` in `10%` steps) scales content proportionally with `1:1` center-cropped (`cover`) album/video art, artwork-accented typography & source chip, dense NotchPixel-style waveform scrubber, **LRCLIB** synced lyrics, a 48-bar mirrored **Stage** visualizer with real `IAudioMeterInformation` master audio peak reactivity, and a compact centered volume slider.
- **Samsung One UI 7 Style Controls Tab:** Redesigned Controls panel with two tall vertical pills (`CPU %` and interactive vertical `Master Volume`), a `2×3` colored badge tile grid, and a `Battery | Balanced | Performance` Windows power-plan strip.
- **Run at Startup & 3-State Settings Theme (`System` / `Dark` / `Light`):** Native Windows Registry `HKCU\...\Run\Win11Notch` startup integration, crisp White/Light Settings theme following Windows system theme or manual override, plus `+30%` larger Orbit buttons and prominent **Enable Notch** & **Hidden until hover** controls.

- **Orbit Button Soft Tooltips:** Hovering over the orbiting Quick Access buttons around the Notch now smoothly fades in action tooltips after a 40ms delay.
- **100-Item Text & Image Clipboard History:** Clipboard shelf now stores up to 100 entries including both text and bitmap images (`CF_DIB` / `CF_DIBV5`, e.g., Lightshot Copy) with live thumbnail previews.
- **Antigravity AI Agent Hooks (`:47824`):** Updated top-level `win11notch` hook configuration (`PreInvocation` + `Stop`) so Antigravity activity and final completion messages stream cleanly into the Notch.
- **Top Bar & Notch Safe-Zone:** Tightened collapsed Notch hover trigger to prevent accidental activation on browser tabs, added a 5px AppBar safe-zone below the Top Bar + Notch, and added a 1px accent separator line.
- **Taskbar Drag & Side Dock Polish:** Fixed drag `grab_offset` anchoring when detaching or dragging near screen edges, and added `>= 5px` rounded inner corners for `Left` and `Right` docked sidebars.

---

### Highlights

- **Dynamic Island / MacBook Notch**
  - Smooth spring animations (~60+ fps), artwork-tinted ambient glow, dot-matrix waveform scrubber, and 9 surface themes (`Glass`, `Graphite`, `Acrylic`, `Pure Black`, `Rose`, `Lavender`, `Peach`, `Sakura`, `Candy`) + 7 bundled SIL-OFL fonts (`Geist`, `Inter`, `Roboto`, `Noto Sans`, `Manrope`, `Nunito`, `Segoe UI`).
  - Stealth bar mode (`Left` / `Center` / `Right`), animated Pet (`Cat` / `Dog` / `Bunny`), Orbiting Quick Access Arc Buttons, and 12 interactive tabs (`Music`, `Controls`, `Alerts`, `Files + Wi-Fi Send-to-Phone QR`, `Clipboard`, `Timer/Pomodoro`, `System + Processes + TCP Ports`, `Scratchpad`, `AI Agents`, `WASAPI Mixer`, `Downloads`, `Tools`).
- **Detachable & Top-Bar-Dockable Taskbar**
  - Docks seamlessly to **Top** (`Full` continuous or `Split` bordered wings), **Bottom**, **Left**, **Right**, or **Detached** floating dock (horizontal/vertical) with magnetic edge-snapping.
  - **Mini Start Launcher** with instant search across installed Start Menu apps and quick actions, **Live Window Previews** (`PrintWindow`) on hover, `Win+D` **Show Desktop** strip, and **3-way Taskbar mode** (`Both` / `Custom Only` / `Windows Only`) with panic-safe Windows taskbar recovery.
- **Interactive Color Picker Loupe & Utilities**
  - `15×15` circular magnifying loupe around the cursor (`#RRGGBB` live copy), Screen Snip, Keep Awake, Dark Mode toggle, Mic Mute, Gamer Telemetry Overlay, Capture Exclusion (`WDA_EXCLUDEFROMCAPTURE`), and AI Agent hooks (`127.0.0.1:47824`).

### Installation

1. **Recommended (Full Installer):** Download **`Win11Notch-0.4.6-Setup.exe`** and run it to install into **`C:\Program Files\Win11Notch\`** (includes `Win11Notch.exe`, all bundled `assets\fonts\*.ttf`, and docs).
2. **Portable ZIP:** Or download **`Win11Notch-v0.4.6-win64.zip`**, extract anywhere, and run **`Win11Notch.exe`**.
3. *(Optional)* Use `--settings` to open Settings immediately, or press `Alt + Shift + S` anytime.
