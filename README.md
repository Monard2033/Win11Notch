# NotchMonard

Fast, ultra-low-RAM native Windows 11 **Dynamic Island / MacBook Notch** + **Detachable & Top-Bar-Dockable Taskbar** + **Desktop Utility Suite**, built in pure Rust with Win32, Direct2D, DirectWrite, and WIC (zero Electron / WebView2 overhead).

## Key Features

- **Dynamic Island / MacBook Notch (`src/ui/island/`)**
  - Spring-physics pill/notch expansion with **3 Motion cadence tiers** (`Fluid` up to 240Hz via high-res waitable timer, `Balanced` 60/120Hz, `Battery Saver` 30fps), 9 surface materials (`Glass`, `Graphite`, `Acrylic`, `Pure Black`, `Rose`, `Lavender`, `Peach`, `Sakura`, `Candy`), and 7 font families.
  - Strict fullscreen/maximized stealth capsule mode (`88×5 px` trigger bar, hover-only expansion) with seamless `left`/`bottom`/`right` notch stroke, popup-safe parent window resolution (context menus, reaction bars, and modals inside fullscreen/maximized apps keep stealth active), and **Disable Notch while gaming** full blackout mode (**Settings → Gaming**, enabled by default).
  - **Game-Safe Performance & Multi-Monitor Watchdog:** Dynamic `timeBeginPeriod(1)` held only during active animations (released when idle or in fullscreen games alongside a `30Hz` tick, skipped hidden rendering, cached foreground signatures, and gated background pollers for Taskbar, System Monitor, SMTC, and WASAPI), plus per-monitor instance deduplication and a 2-second physical display watchdog to prevent overlapping Islands after GPU driver resets/reconnects.
  - 5 resting modes (`Clock`, `Pet` with Cat/Dog/Bunny, `Metrics`, `Music Mini`, `Nothing`), **Contextual Hover-Open** (hovering or clicking the closed Island automatically opens the tab matching the active event — `Music`, `AI Agents`, `Timer`, `Alerts`, `Clip`, `Controls`, etc.), and 12 interactive tabs: **Music**, **Controls**, **Alerts**, **Files**, **Clip**, **Timer**, **System**, **Notes**, **Agents**, **Mixer**, **Downloads**, **Tools**.
  - **2-Zone Wheel Navigation & Controls Center:** Scroll over the top icon strip to switch tabs, or scroll inside any section body to scroll its list without losing tab focus (including vertical **Monitor Brightness** via WMI/DDC-CI and **Master Volume** sliders, plus live Windows/OEM **Power Plan** syncing across `Battery`, `Balanced`, and `Performance`).
  - **Rich Music Card & Synced Rolling Lyrics:** `Album Colours` aurora streaks or `Plain` dark backdrop, 7 progress bar styles (**`YouTube`** Samsung One UI 9 layered red wave + white-ringed red thumb, `Wave`, `Pixels`, `Comet`, `Song shape`, `Simple`, `Hearts`), optional song title in the closed island, live SMTC timeline extrapolation, and Spotify-style containerless **LRCLIB** rolling lyrics with active-line glow.
  - **Deep-Link Notifications (`src/services/wpn_activate.rs`):** Captures **Telegram**, **Outlook** (`ms-outlook:` deep-link), **Viber**, **Microsoft Teams**, **Steam**, and other Windows toast notifications with per-app brand colors, filters, and direct chat/message activation via `wpndatabase.db` + `INotificationActivationCallback`.
  - **2-Mode Clipboard Manager:** Filter by `All`, `Text`, `Images`, or `Files` (`CF_HDROP` + `CF_DIB`/`CF_DIBV5`), switch between **Large Preview Cards** and a **Compact 2-Column Grid**, pin favorites, and click any item to copy and promote it as active for immediate pasting.
  - Drag-and-drop Files Shelf + built-in local Wi-Fi **Send to Phone** HTTP server with native Direct2D QR code.
- **Top-Bar & Detachable Taskbar (`src/ui/taskbar/`)**
  - Docks seamlessly to **Top Bar** (default, auto-coexisting with the centered Dynamic Island), **Bottom**, **Left**, **Right**, or **Detached (Floating)** in horizontal or vertical orientation.
  - Grab the drag handle (`⋮⋮`) to peel off into a floating bar and drag near any screen edge to snap-dock.
  - Optional Windows `SHAppBarMessage` work-area reservation and safe RAII Windows taskbar replacement (`Shell_TrayWnd` / `Shell_SecondaryTrayWnd` are unconditionally restored on exit, shutdown, or panic).
  - Live running-window enumeration with extracted app icons, right-click native Jump Lists (recent files, tasks, and pinned items), pinned apps, media pill, CPU/RAM metrics, volume control, clock, and Start/Notification Center triggers.
  - Right-zone status: native tray glyphs with uniform icon sizing, network (Wi-Fi/Ethernet), battery level and charging (laptops), and the keyboard layout of the window you are typing into (`ENG`/`RON`/`RUS`). Click the layout to switch it from a menu.
  - Light mode: the **Taskbar & Notch theme** setting (System / Dark / Light) applies to the Taskbar, the Notch/Island and Start. The theme is the day/night base and **Surface** is the colour family: every surface (Glass, Graphite, Rose, Sakura…) has a dark and a light variant, e.g. Sakura + Light gives a pale pink bar with a deep pink accent. Pure Black becomes Pure White and Acrylic becomes Frost in Light. System follows the Windows app theme.
- **Click-Through Gamer Telemetry Strip (`src/ui/gamer_overlay.rs`)**
  - Lightweight FPS, CPU, GPU, RAM, and Network HUD strip (fullscreen-only or always-on).
- **Native Dark/Light Settings Window (`src/ui/settings/`)**
  - Unified continuous multi-section scrolling at up to 240 Hz with viewport culling, bold cross-section dividers, draggable scrollbar, two-way sidebar sync, live interactive previews, and 11 categorized sections (`General`, `Appearance`, `Island`, `Taskbar`, `Panels`, `HUDs & Audio`, `Gaming`, `Streaming`, `AI Agents`, `Utilities`, `About`).
- **Capture Privacy & Streaming**
  - `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` toggle across all 4 windows + OBS WebSocket probe.
- **Live AI Coding Agent Hooks (`127.0.0.1:47824`)**
  - Local HTTP JSON hook server (`POST /agent`, `GET /health`) for Antigravity, Claude Code, Codex, and Hermes, featuring a full-width active app spotlight card, workspace-aware click-to-focus on agent cards and banners, and a compact header hooks badge.

## Background Apps: how a click opens an app

Tray apps hide their windows in different ways, and forcing a hidden window visible from outside breaks them. The panel used to do that, which caused these failures:

- **Viber showed a blank white window.** The window NotchMonard picked was an internal Qt helper window (`Qt…ThemeChangeObserverWindow`) with no content.
- **Volumey showed a white window.** It was the real WPF window, but WPF still considered it hidden, so it never painted it.
- **Telegram did nothing.** When it sits in the tray, Telegram keeps its window "visible" but DWM-cloaks it itself (`DWMWA_CLOAKED = 1`). Bringing that window forward from outside has no visible effect.

What a click in Background Apps does now (`activate_background_app` in `src/win32/taskbar_ctrl.rs`):

1. If the app has a real window that is open or minimized, the window is brought forward. A real window is visible, not cloaked, has a title, and is not a dialog of another visible window. Hidden windows are never made visible.
2. Otherwise the app is launched again, the way the Start menu does it. Single-instance apps (Telegram, Viber, Discord, Steam…) pass the request to the running instance, which shows its own window with its own code. Packaged/Store apps (e.g. Volumey) are launched through their AppUserModelID (`shell:AppsFolder\<AUMID>`).
3. The panel closes after an app is opened.

The same logic runs when you click a notification from an app that lives in the tray.

## Architecture

| Layer | Modules | Role |
|---|---|---|
| Core | `src/config.rs`, `src/state.rs`, `src/theme.rs` | Persisted JSON config (`%APPDATA%\NotchMonard\config.json`), shared state, palettes, spring physics |
| Win32 / Graphics | `src/win32/{d2d,dpi,hotkeys,taskbar_ctrl,tray}.rs` | Direct2D/DirectWrite/WIC layered surfaces, Per-Monitor DPI v2, global hotkeys, AppBar & taskbar guard, procedural tray icon |
| Background Services | `src/services/*.rs` | Media (SMTC), Audio/WASAPI mixer, System Monitor, Clipboard history, Files Shelf & Send-to-Phone, Timer/Pomodoro, Downloads watcher, Scratchpad, AI Agents hook server, Notifications & `wpn_activate` deep-linking, Live Lyrics (LRCLIB), Quick Tools |
| Native UI | `src/ui/{island,taskbar,settings,start_menu}/`, `gamer_overlay.rs`, `color_picker_overlay.rs`, `icons.rs` | Event-driven Direct2D windows, Mini Start search launcher, interactive 15×15 Color Picker loupe, 46 monochrome vector icons |
| Entrypoint | `src/main.rs` | Panic-safe taskbar recovery, single-instance mutex, 1ms timer resolution (`ProcessPowerThrottling` opt-out), `--settings` & `--smoke-test` |

## Global Hotkeys

| Shortcut | Action |
|---|---|
| `Alt + Space` | Toggle Dynamic Island expanded / collapsed |
| `Alt + Shift + T` | Cycle Taskbar position (`Top` → `Detached` → `Bottom` → `Left` → `Right`) |
| `Alt + Shift + S` | Open Settings window |
| `Alt + Shift + C` | Pick screen pixel hex color under cursor & copy to clipboard |
| `Alt + Shift + X` | Launch Windows Snipping Tool (`ms-screenclip:`) |

## AI Agents Hook Endpoint (`127.0.0.1:47824`)

Send JSON POST payloads to `http://127.0.0.1:47824/hook` (or install hooks directly from **Settings → AI Agents**):

```json
{
  "source": "Claude Code",
  "status": "finished",
  "detail": "Build succeeded",
  "event": "Stop",
  "needs_attention": true
}
```

Check server health via `GET http://127.0.0.1:47824/health`.

## Roadmap

- **CSS Flexbox / Grid Layout Engine (`taffy` over Direct2D):** Pure-Rust declarative layout engine (`taffy`, zero runtime overhead) replacing manual pixel math while preserving native 240Hz Direct2D rendering and ~20 MB RAM footprint.
- **Target `v1.0.1` — True macOS / Glass Visual Engine:** Native DirectComposition + Windows 11 `DwmSetWindowAttribute` / Acrylic blur + Direct2D GPU effects (`D2D1_EFFECT_GAUSSIAN_BLUR`) for authentic `backdrop-filter`-grade glass with minimal GPU/RAM cost.

## Download & Releases

Pre-built Windows x64 packages are published on [GitHub Releases](https://github.com/Monard2033/Win11Notch/releases):
- **Windows Installer (Recommended):** **`Win11Notch-<version>-Setup.exe`** installs into `C:\Program Files\Win11Notch\` alongside all bundled `assets\fonts\` (Geist, Inter, Manrope, Noto Sans, Nunito, Roboto), documentation (`README.md`, `LICENSE`, `PRIVACY.md`, `SECURITY.md`), optional Start Menu / Desktop shortcuts, and graceful upgrade/uninstall cleanup.
- **Portable ZIP:** **`Win11Notch-v<version>-win64.zip`** includes `Win11Notch.exe`, bundled fonts, and docs to extract and run anywhere.

## Code Signing Policy & Privacy

- **Privacy:** Win11Notch runs offline-first with zero telemetry or analytics. See [PRIVACY.md](PRIVACY.md).
- **Security:** Supported versions and responsible disclosure instructions are documented in [SECURITY.md](SECURITY.md).
- **Network Policy:** This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it (user-initiated LAN Send-to-Phone sharing, local loopback integrations, or opt-in Live Lyrics via `lrclib.net`).
- **Code Signing (SignPath Foundation):** Official signed releases are built automatically from public tagged commits via GitHub Actions (`.github/workflows/release.yml`) and submitted for free open-source code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).
- **Team & Review Roles:** Maintainer, build reviewer, and release approver: repository owner (`@Monard2033`).

## Build & Run

```powershell
# Run unit tests
cargo test

# Build optimized release binary (no console window)
cargo build --release

# Build with uiAccess="true" manifest (for signed installs inside C:\Program Files\)
cargo build --release --features uiaccess

# Launch Win11Notch
.\target\release\Win11Notch.exe

# Launch directly into Settings
.\target\release\Win11Notch.exe --settings

# Run automated live smoke test & RAM telemetry check (writes %TEMP%\notchmonard_smoke.txt)
.\target\release\Win11Notch.exe --smoke-test-ms 1500
```
