---
name: win11notch-build-run
description: >-
  Build, test, smoke-verify, detach-launch, package (Inno Setup 6), and release
  Win11Notch (NotchMonard) on Windows using MSVC + Windows 10 SDK, with strict
  per-monitor invariants and mutex-safe launch sequencing.
---

# Win11Notch Build & Run Runbook

Use this skill whenever compiling, testing, packaging, or restarting `Win11Notch.exe`.

## 1. Preset Paths & Toolchain
- **Workspace / Repo:** `c:\Users\Monard\Documents\Default Project\NotchMonard`
- **Release Binary:** `c:\Users\Monard\Documents\Default Project\NotchMonard\target\release\Win11Notch.exe`
- **Live Config:** `C:\Users\Monard\AppData\Roaming\NotchMonard\config.json`
- **Installer Script:** `c:\Users\Monard\Documents\Default Project\NotchMonard\installer\Win11Notch_Setup.iss` (`C:\Program Files (x86)\Inno Setup 6\ISCC.exe`)
- **Startup Task:** Windows Task Scheduler `\Win11Notch`
- **Required Toolchain:** `stable-x86_64-pc-windows-msvc` (`rust-toolchain.toml`, `+crt-static`) + **Windows 10 SDK** (`C:\Program Files (x86)\Windows Kits\10\Lib\10.0.*`, e.g. `10.0.26100.0`, needed for `rc.exe` icon embedding and `kernel32.lib`).
- **Always pass `--locked`** to `cargo test` and `cargo build`.

## 2. Strict Build -> Smoke Test -> Detached Launch Sequence

Never overlap `--smoke-test <ms>` and the live launch: `Win11Notch.exe` uses `#![windows_subsystem = "windows"]` and a single-instance mutex. PowerShell does **not** wait on direct `& "...\Win11Notch.exe"` calls, so an unwaited smoke test causes the subsequent launch to hit the mutex and exit immediately.

1. **Verify Windows Kits 10 & run unit tests:**
   ```powershell
   Set-Location "c:\Users\Monard\Documents\Default Project\NotchMonard"
   Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\Lib" -ErrorAction Stop | Select-Object Name
   cargo test --locked
   ```
   *(Emergency fallback for unit tests only if Windows Kits is temporarily absent: prepend `C:\msys64\mingw64\bin` to `$env:PATH` and run `cargo +stable-x86_64-pc-windows-gnu test --locked`. Never ship a GNU build as final release.)*

2. **Stop running `Win11Notch.exe` before linking** (prevents `os error 5` file lock):
   ```powershell
   $p = Get-Process Win11Notch -ErrorAction SilentlyContinue
   if ($p) {
       & "c:\Users\Monard\Documents\Default Project\NotchMonard\target\release\Win11Notch.exe" --quit
       Start-Sleep -Milliseconds 1200
       Get-Process Win11Notch -ErrorAction SilentlyContinue | Stop-Process -Force
   }
   ```
   *(NEVER run `taskkill /IM node.exe`.)*

3. **Compile MSVC release binary:**
   ```powershell
   Set-Location "c:\Users\Monard\Documents\Default Project\NotchMonard"
   cargo build --release --locked
   ```

4. **Run synchronous waited smoke test:**
   ```powershell
   $sm = Start-Process -FilePath "c:\Users\Monard\Documents\Default Project\NotchMonard\target\release\Win11Notch.exe" `
       -ArgumentList "--smoke-test 1500" `
       -WorkingDirectory "c:\Users\Monard\Documents\Default Project\NotchMonard" `
       -Wait -PassThru
   if ($sm.ExitCode -ne 0) { throw "Smoke test failed with $($sm.ExitCode)" }
   Start-Sleep -Milliseconds 300
   ```

5. **Launch detached via WMI (survives shell/job exit):**
   ```powershell
   $res = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{
       CommandLine      = '"c:\Users\Monard\Documents\Default Project\NotchMonard\target\release\Win11Notch.exe"'
       CurrentDirectory = 'c:\Users\Monard\Documents\Default Project\NotchMonard'
   }
   Write-Output "CREATED_PID=$($res.ProcessId) RET=$($res.ReturnValue)"
   ```

6. **Verify live PID in a separate command** (Wait ~2s, confirm process survived shell exit before reporting success):
   ```powershell
   Start-Sleep -Milliseconds 2000
   Get-Process Win11Notch -ErrorAction SilentlyContinue | Select-Object Id, ProcessName, StartTime, Path
   ```

> **Flag spelling:** `main.rs` only parses `--smoke-test <ms>` or `--smoke-test=<ms>`. An unknown flag such as `--smoke-test-ms` silently starts a normal (non-smoke) instance that never exits, so a `-Wait` smoke step hangs forever. Recover with `Win11Notch.exe --quit`.

## 3. Standing Architectural Invariants (Recent Decisions)
- **Strict Per-Monitor Isolation (`MonitorWindowState`):** All Notch/Island and Taskbar states (`fullscreen`, `maximized`, `gaming_fullscreen`, `island_hovered`, `island_expanded`) MUST be resolved per `monitor_key` via `SharedState::monitor_state(my_key)` and `detect_all_monitor_states()`. Never add global cross-monitor flags.
- **Fullscreen Video Auto-Hide:** Internal logic only (do NOT add a Settings toggle); hides Taskbar + Notch strictly on the monitor displaying the fullscreen video, leaving secondary monitors visible even when focus moves.
- **Game vs. Desktop Classification:** `classify_gaming_fullscreen()` excludes desktop/browser/IDE classes (`Chrome_WidgetWin_1`, `antigravity.exe`, `brave.exe`) unless `QUNS_RUNNING_D3D_FULL_SCREEN` is active.
- **Background Apps Panel Close & Activation:**
  - Clicking an app inside `"BACKGROUND APPS"` (`HitTarget::BackgroundApp`) MUST NOT close `apps_panel_open`; the panel closes only on repeated `ToggleAppsPanel` click, `CloseAppsPanel`, `OpenWindowsSettings`, taskbar clicks outside the panel, or outside click-away.
  - `find_app_window(pid)` must skip `WS_EX_TOOLWINDOW`, `"tray"`/`"notif"`/`"hidden"` classes, and tiny (`<= 100x80`) sink windows.
  - `activate_background_app(pid, exe_path)` must use `ShowWindow(SW_SHOW / SW_RESTORE)` + `AllowSetForegroundWindow(ASFW_ANY)` + `SwitchToThisWindow(hwnd, true)` + `SetForegroundWindow(hwnd)` (to bypass `MA_NOACTIVATE` foreground locks), clamp non-maximized/non-fullscreen primary-monitor windows whose `rect.top` is above the live work-area top (`SPI_GETWORKAREA`, DPI-aware; formerly a hard-coded 46px) down to it, and fall back to `launch_exe(exe_path)` for tray-only apps.

- **Stable taskbar order:** `merge_apps` sorts windows by first-seen sequence (grouped per exe) via `stable_order_apps`; never sort `s.running_apps` itself (notification deep-links rely on its MRU/Z-order).
- **Primary work-area reserve (replace mode):** any intrusion into the reserved strip is drift (`work_area_drifted`); a 500ms primary watchdog re-clamps newly maximized windows; replace-mode `WM_SETTINGCHANGE` broadcasts are rate-limited to 1 per 5s.

## 4. Version Bump, Docs, Inno Setup Installer & GitHub Release

Follow this exact sequence when bumping to a new version `<VER>` (e.g., `0.4.7`):

1. **Audit current version references** before editing:
   ```powershell
   Set-Location "c:\Users\Monard\Documents\Default Project\NotchMonard"
   git status -s
   Select-String -Path Cargo.toml, Cargo.lock, src\services\lyrics.rs, installer\Win11Notch_Setup.iss, .github\workflows\release.yml -Pattern '<OLD_VER>'
   ```

2. **Bump version in all 5 code/packaging files** (only `notch_monard` in `Cargo.lock`):
   - `Cargo.toml` (`version = "<VER>"`)
   - `Cargo.lock` (`name = "notch_monard"` -> `version = "<VER>"`)
   - `src/services/lyrics.rs` (User-Agent / version constant)
   - `installer/Win11Notch_Setup.iss` (`#define MyAppVersion "<VER>"`)
   - `.github/workflows/release.yml` (release version/tag references if hardcoded)

3. **Update documentation:**
   - `README.md`: summarize major new features/architecture highlights.
   - `RELEASE_NOTES.md`: add a new `## v<VER>` changelog section at the top.

4. **Test, build & smoke-verify** using **Section 2** (`cargo test --locked`, stop running app, `cargo build --release --locked`, waited `--smoke-test 1500`).

5. **Compile Inno Setup 6 installer:**
   ```powershell
   & "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" "c:\Users\Monard\Documents\Default Project\NotchMonard\installer\Win11Notch_Setup.iss"
   Get-Item "c:\Users\Monard\Documents\Default Project\NotchMonard\dist\Win11Notch-<VER>-Setup.exe" | Select-Object Name, Length, LastWriteTime
   ```
   *(Note: `/dist/` and `/target/` are `.gitignore`d; GitHub Actions rebuilds the installer from tag `v<VER>` via `.github/workflows/release.yml`.)*

6. **Commit, annotated tag & push to GitHub (`https://github.com/Monard2033/Win11Notch`):**
   ```powershell
   Set-Location "c:\Users\Monard\Documents\Default Project\NotchMonard"
   git add -A
   git commit -m "Release v<VER>: <short summary>"
   git tag -a "v<VER>" -m "Release v<VER>"
   git push origin main
   git push origin "v<VER>"
   ```

7. **Launch detached & verify live PID** (Section 2, steps 5–6).
