# Privacy Policy — Win11Notch

**Effective Date:** December 3, 2026  
**Project:** Win11Notch (`https://github.com/Monard2033/Win11Notch`)  
**License:** MIT  

## Summary

**Win11Notch does not collect, transmit, sell, or share any personal data, telemetry, analytics, or crash reports.**  
All features run locally on your Windows device.

## Data Processed Locally on Your Device

Win11Notch interacts with standard Windows APIs solely to provide its desktop UI features. None of this data leaves your machine unless you explicitly initiate a local LAN transfer:

- **Windows Notifications:** Reads active Windows toast notifications via the OS notification listener API to display previews in the Notch. Notifications remain local in memory and are removed when dismissed or cleared.
- **Media Controls (SMTC):** Reads currently playing track metadata and album thumbnail from Windows System Media Transport Controls in memory only.
- **Clipboard History:** Stores recent text/image clipboard entries in memory for quick access inside the Notch (up to 100 items, never persisted to external servers).
- **System Telemetry:** Reads local CPU, GPU, RAM, battery, and network throughput counters for on-screen display only.
- **AI Agent Hooks (`127.0.0.1:47824`):** Listens exclusively on the local loopback address (`127.0.0.1`) for optional status notifications sent by local developer tools on the same PC.
- **Send-to-Phone File Shelf:** Only starts a temporary local-network (`LAN`) HTTP server when you drop files or explicitly open the Send-to-Phone sharing view so your own phone on the same Wi-Fi network can download/upload files you chose.
- **Configuration & Notes:** User preferences and scratchpad notes are saved locally in `%APPDATA%\NotchMonard\`.

## Network Access

Win11Notch makes **no** background telemetry calls, **no** tracking requests, and **no** automatic update downloads. Network access is strictly limited to:
- **Loopback (`127.0.0.1:47824` / configured OBS port):** Local-only AI Agent Hook listener and user-configured local OBS Studio WebSocket connection.
- **User-Initiated LAN Sharing:** Send-to-Phone HTTP sharing over your local Wi-Fi network only when you open/drop files into the Files Shelf transfer view.
- **Optional Live Lyrics (`lrclib.net`):** Disabled by default (`lyrics_enabled = false`); when explicitly enabled by the user, only track title/artist/duration metadata is queried from `https://lrclib.net/api/get` while a song is actively playing.

## Opt-Out & Removal

- Individual features (Notifications, Clipboard history, Send-to-Phone, AI Agent hooks, System monitors) can be disabled anytime in **Settings**.
- To completely remove all local settings and notes, uninstall/exit Win11Notch and delete the `%APPDATA%\NotchMonard` directory (or run the Windows uninstaller if installed via Setup).

## Contact

For privacy questions or security reports, please open an issue at:  
`https://github.com/Monard2033/Win11Notch/issues`
