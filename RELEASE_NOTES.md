## Win11Notch v0.1.0

Fast, ultra-low-RAM (~20–25 MB) native **Windows 11 Dynamic Island / MacBook Notch**, **Detachable & Top-Bar-Dockable Taskbar**, and **Desktop Utility Suite** built in pure Rust + Win32 + Direct2D/DirectWrite.

> **Zero external dependencies:** No Rust toolchain, no .NET, no Electron, no WebView2, and statically linked CRT (`+crt-static`) — works out of the box on any Windows 10/11 x64 PC.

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

1. Download **`Win11Notch-v0.1.0-win64.zip`** (recommended — includes bundled `assets\fonts\` for Geist, Inter, Manrope, Noto Sans, Nunito, and Roboto).
2. Extract anywhere and run **`Win11Notch.exe`**.
3. *(Optional)* Use `--settings` to open Settings immediately, or press `Alt + Shift + S` anytime.
