use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, GetDC, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    PostMessageW, SetForegroundWindow, TrackPopupMenu, HICON, ICONINFO, MF_CHECKED, MF_POPUP,
    MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP,
    WM_NULL,
};

use crate::config::{AppConfig, TaskbarPosition};
use crate::win32::to_wide;

/// Default custom message ID for tray icon mouse callbacks (`WM_APP + 100`).
pub const WM_TRAY_ICON: u32 = WM_APP + 100;

const TRAY_UID: u32 = 1;
const DEFAULT_TOOLTIP: &str = "NotchMonard \u{2014} Dynamic Island & Detachable Taskbar";

const CMD_OPEN_SETTINGS: u32 = 1001;
const CMD_TOGGLE_ISLAND: u32 = 1002;
const CMD_TOGGLE_TASKBAR: u32 = 1003;
const CMD_POS_TOP: u32 = 1010;
const CMD_POS_BOTTOM: u32 = 1011;
const CMD_POS_LEFT: u32 = 1012;
const CMD_POS_RIGHT: u32 = 1013;
const CMD_POS_DETACHED: u32 = 1014;
const CMD_TOGGLE_REPLACE_WIN_TASKBAR: u32 = 1020;
const CMD_TOGGLE_KEEP_AWAKE: u32 = 1021;
const CMD_QUIT: u32 = 1099;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenSettings,
    ToggleIsland,
    ToggleTaskbar,
    SetTaskbarPosition(TaskbarPosition),
    ToggleReplaceWinTaskbar,
    ToggleKeepAwake,
    Quit,
}

/// System tray icon with procedurally generated crisp dark-pill "N" icon and RAII cleanup.
pub struct TrayIcon {
    hwnd: HWND,
    callback_msg: u32,
    hicon: HICON,
    installed: bool,
}

impl TrayIcon {
    /// Create and register the NotchMonard tray icon bound to `hwnd` using `callback_msg`
    /// (typically `WM_TRAY_ICON`).
    pub fn new(hwnd: HWND, callback_msg: u32) -> windows::core::Result<Self> {
        let hicon = create_notch_monard_icon()?;
        let mut nid = build_nid(hwnd, callback_msg, hicon, DEFAULT_TOOLTIP);
        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &mut nid).as_bool() };
        if !ok {
            unsafe {
                let _ = DestroyIcon(hicon);
            }
            return Err(windows::core::Error::from_win32());
        }
        Ok(Self {
            hwnd,
            callback_msg,
            hicon,
            installed: true,
        })
    }

    /// Update the hover tooltip text on the tray icon.
    pub fn set_tooltip(&mut self, tip: &str) {
        if !self.installed {
            return;
        }
        let nid = build_nid(self.hwnd, self.callback_msg, self.hicon, tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    /// Explicitly remove the tray icon from the Windows notification area.
    pub fn remove(&mut self) {
        if self.installed {
            let nid = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_UID,
                ..Default::default()
            };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.installed = false;
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.remove();
        if !self.hicon.0.is_null() {
            unsafe {
                let _ = DestroyIcon(self.hicon);
            }
            self.hicon = HICON::default();
        }
    }
}

fn build_nid(hwnd: HWND, callback_msg: u32, hicon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: callback_msg,
        hIcon: hicon,
        ..Default::default()
    };
    let wide = to_wide(tip);
    let max_copy = wide.len().min(nid.szTip.len() - 1);
    nid.szTip[..max_copy].copy_from_slice(&wide[..max_copy]);
    nid.szTip[max_copy] = 0;
    nid
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundAppAction {
    Open,
    OpenFolder,
    Quit,
}

unsafe fn track_popup_menu_at_cursor(hwnd: HWND, menu: windows::Win32::UI::WindowsAndMessaging::HMENU) -> u32 {
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    // Win32 requirement so clicking outside properly dismisses the popup menu.
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    )
    .0 as u32;
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    cmd
}

/// One line of a popup menu built from data (jump lists).
pub enum MenuLine {
    /// Greyed, non-clickable group title ("Tasks", "Recently closed").
    Header(String),
    Item(String),
    Separator,
}

/// Show `lines` as a popup menu at the cursor; returns the index (into
/// `lines`) of the chosen `Item`.
pub fn show_lines_menu(hwnd: HWND, lines: &[MenuLine]) -> Option<usize> {
    const CMD_BASE: u32 = 5000;
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (i, line) in lines.iter().enumerate() {
            match line {
                MenuLine::Separator => {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
                MenuLine::Header(text) | MenuLine::Item(text) => {
                    // `&` would become a mnemonic underline.
                    let label = text.replace('&', "&&");
                    let label = if label.chars().count() > 60 {
                        format!("{}…", label.chars().take(58).collect::<String>())
                    } else {
                        label
                    };
                    let wide: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
                    let flags = if matches!(line, MenuLine::Header(_)) {
                        MF_STRING | MF_GRAYED
                    } else {
                        MF_STRING
                    };
                    let _ = AppendMenuW(menu, flags, (CMD_BASE + i as u32) as usize, PCWSTR(wide.as_ptr()));
                }
            }
        }
        let cmd = track_popup_menu_at_cursor(hwnd, menu);
        let _ = DestroyMenu(menu);
        if cmd >= CMD_BASE {
            let idx = (cmd - CMD_BASE) as usize;
            if matches!(lines.get(idx), Some(MenuLine::Item(_))) {
                return Some(idx);
            }
        }
        None
    }
}

/// Keyboard layout menu: returns the chosen layout index, or `Some(usize::MAX)`
/// for "Language settings".
pub fn show_input_lang_menu(hwnd: HWND, items: &[(String, bool)]) -> Option<usize> {
    const CMD_BASE: u32 = 4100;
    const CMD_SETTINGS: u32 = 4099;
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (i, (label, checked)) in items.iter().enumerate() {
            let wide: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
            let flags = if *checked { MF_STRING | MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(menu, flags, (CMD_BASE + i as u32) as usize, PCWSTR(wide.as_ptr()));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_SETTINGS as usize, w!("Language settings"));
        let cmd = track_popup_menu_at_cursor(hwnd, menu);
        let _ = DestroyMenu(menu);
        match cmd {
            0 => None,
            CMD_SETTINGS => Some(usize::MAX),
            c if c >= CMD_BASE => Some((c - CMD_BASE) as usize),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardItemAction {
    Copy,
    TogglePin,
    ExtractText,
    OpenFileLocation,
    Delete,
}

/// Right-click menu for a clipboard history card.
pub fn show_clipboard_item_menu(
    hwnd: HWND,
    pinned: bool,
    is_image: bool,
    is_file: bool,
) -> Option<ClipboardItemAction> {
    const CMD_COPY: u32 = 3001;
    const CMD_PIN: u32 = 3002;
    const CMD_OCR: u32 = 3003;
    const CMD_FOLDER: u32 = 3004;
    const CMD_DELETE: u32 = 3005;
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let _ = AppendMenuW(menu, MF_STRING, CMD_COPY as usize, w!("Copy"));
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_PIN as usize,
            if pinned { w!("Unpin") } else { w!("Pin (keep on Clear)") },
        );
        if is_image {
            let _ = AppendMenuW(menu, MF_STRING, CMD_OCR as usize, w!("Extract text (OCR)"));
        }
        if is_file {
            let _ = AppendMenuW(menu, MF_STRING, CMD_FOLDER as usize, w!("Open file location"));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_DELETE as usize, w!("Delete from history"));
        let cmd = track_popup_menu_at_cursor(hwnd, menu);
        let _ = DestroyMenu(menu);
        match cmd {
            CMD_COPY => Some(ClipboardItemAction::Copy),
            CMD_PIN => Some(ClipboardItemAction::TogglePin),
            CMD_OCR => Some(ClipboardItemAction::ExtractText),
            CMD_FOLDER => Some(ClipboardItemAction::OpenFileLocation),
            CMD_DELETE => Some(ClipboardItemAction::Delete),
            _ => None,
        }
    }
}

/// Display a native Win32 context menu for a third-party Background App at the cursor.
pub fn show_background_app_menu(
    hwnd: HWND,
    app_name: &str,
    has_exe: bool,
) -> Option<BackgroundAppAction> {
    const CMD_BG_OPEN: u32 = 2001;
    const CMD_BG_FOLDER: u32 = 2002;
    const CMD_BG_QUIT: u32 = 2003;

    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let label = if app_name.trim().is_empty() {
            "App"
        } else {
            app_name.trim()
        };
        let open_w = to_wide(&format!("Open {label}"));
        let quit_w = to_wide(&format!("Quit {label}"));
        let _ = AppendMenuW(menu, MF_STRING, CMD_BG_OPEN as usize, PCWSTR(open_w.as_ptr()));
        if has_exe {
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                CMD_BG_FOLDER as usize,
                w!("Open File Location"),
            );
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_BG_QUIT as usize, PCWSTR(quit_w.as_ptr()));

        let cmd = track_popup_menu_at_cursor(hwnd, menu);
        let _ = DestroyMenu(menu);

        match cmd {
            CMD_BG_OPEN => Some(BackgroundAppAction::Open),
            CMD_BG_FOLDER => Some(BackgroundAppAction::OpenFolder),
            CMD_BG_QUIT => Some(BackgroundAppAction::Quit),
            _ => None,
        }
    }
}

/// Display the NotchMonard context menu at the current cursor position and return the selected `TrayAction`.
pub fn show_tray_menu(hwnd: HWND, config: &AppConfig) -> Option<TrayAction> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let pos_sub = CreatePopupMenu().ok()?;

        let pos_flag = |p: TaskbarPosition| {
            MF_STRING
                | if config.taskbar_position == p {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                }
        };

        let _ = AppendMenuW(
            pos_sub,
            pos_flag(TaskbarPosition::Top),
            CMD_POS_TOP as usize,
            w!("Top Bar"),
        );
        let _ = AppendMenuW(
            pos_sub,
            pos_flag(TaskbarPosition::Bottom),
            CMD_POS_BOTTOM as usize,
            w!("Bottom"),
        );
        let _ = AppendMenuW(
            pos_sub,
            pos_flag(TaskbarPosition::Left),
            CMD_POS_LEFT as usize,
            w!("Left"),
        );
        let _ = AppendMenuW(
            pos_sub,
            pos_flag(TaskbarPosition::Right),
            CMD_POS_RIGHT as usize,
            w!("Right"),
        );
        let _ = AppendMenuW(
            pos_sub,
            pos_flag(TaskbarPosition::Detached),
            CMD_POS_DETACHED as usize,
            w!("Detached (Floating)"),
        );

        let check_flag = |checked: bool| {
            MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED }
        };

        let _ = AppendMenuW(
            menu,
            MF_STRING,
            CMD_OPEN_SETTINGS as usize,
            w!("Open Settings..."),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            menu,
            check_flag(config.island_enabled),
            CMD_TOGGLE_ISLAND as usize,
            w!("Dynamic Island"),
        );
        let _ = AppendMenuW(
            menu,
            check_flag(config.taskbar_enabled),
            CMD_TOGGLE_TASKBAR as usize,
            w!("NotchMonard Taskbar"),
        );
        let _ = AppendMenuW(
            menu,
            MF_POPUP,
            pos_sub.0 as usize,
            w!("Taskbar Position"),
        );
        let _ = AppendMenuW(
            menu,
            check_flag(config.taskbar_replace_windows),
            CMD_TOGGLE_REPLACE_WIN_TASKBAR as usize,
            w!("Replace Windows Taskbar"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            menu,
            check_flag(config.keep_awake_enabled),
            CMD_TOGGLE_KEEP_AWAKE as usize,
            w!("Keep Awake"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT as usize, w!("Quit NotchMonard"));

        let cmd = track_popup_menu_at_cursor(hwnd, menu);

        // Destroying the parent menu also destroys its attached submenu (`pos_sub`).
        let _ = DestroyMenu(menu);

        match cmd {
            CMD_OPEN_SETTINGS => Some(TrayAction::OpenSettings),
            CMD_TOGGLE_ISLAND => Some(TrayAction::ToggleIsland),
            CMD_TOGGLE_TASKBAR => Some(TrayAction::ToggleTaskbar),
            CMD_POS_TOP => Some(TrayAction::SetTaskbarPosition(TaskbarPosition::Top)),
            CMD_POS_BOTTOM => Some(TrayAction::SetTaskbarPosition(TaskbarPosition::Bottom)),
            CMD_POS_LEFT => Some(TrayAction::SetTaskbarPosition(TaskbarPosition::Left)),
            CMD_POS_RIGHT => Some(TrayAction::SetTaskbarPosition(TaskbarPosition::Right)),
            CMD_POS_DETACHED => Some(TrayAction::SetTaskbarPosition(TaskbarPosition::Detached)),
            CMD_TOGGLE_REPLACE_WIN_TASKBAR => Some(TrayAction::ToggleReplaceWinTaskbar),
            CMD_TOGGLE_KEEP_AWAKE => Some(TrayAction::ToggleKeepAwake),
            CMD_QUIT => Some(TrayAction::Quit),
            _ => None,
        }
    }
}

/// Procedurally generate a crisp 32x32 dark-pill "N" tray icon via `CreateIconIndirect`.
fn create_notch_monard_icon() -> windows::core::Result<HICON> {
    const SIZE: i32 = 32;
    let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];

    for y in 0..SIZE {
        for x in 0..SIZE {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;

            // Signed distance to a rounded dark pill centered in 32x32 (x: 1..31, y: 4..28, r: 10)
            let sdf = rounded_rect_sdf(fx, fy, 16.0, 16.0, 14.5, 11.5, 10.5);
            let pill_alpha = (0.7 - sdf).clamp(0.0, 1.0);

            if pill_alpha <= 0.001 {
                continue;
            }

            // Subtle dark glass gradient top-to-bottom + soft blue rim glow
            let t = ((fy - 4.0) / 24.0).clamp(0.0, 1.0);
            let mut r = 14.0 + t * 8.0;
            let mut g = 17.0 + t * 9.0;
            let mut b = 26.0 + t * 14.0;

            // Thin luminous accent border on the pill edge
            let rim = (1.0 - (sdf + 1.0).abs() / 1.25).clamp(0.0, 1.0);
            if rim > 0.0 {
                r += (96.0 - r) * rim * 0.65;
                g += (165.0 - g) * rim * 0.65;
                b += (250.0 - b) * rim * 0.75;
            }

            // Crisp geometric white "N" monogram centered inside the pill
            let n_alpha = sample_n_monogram(fx, fy);
            if n_alpha > 0.0 {
                r = r + (248.0 - r) * n_alpha;
                g = g + (250.0 - g) * n_alpha;
                b = b + (255.0 - b) * n_alpha;
            }

            // Tiny cyan indicator dot on the right side of the pill (Dynamic Island cue)
            let dot_dist = ((fx - 25.2).powi(2) + (fy - 16.0).powi(2)).sqrt() - 1.7;
            let dot_alpha = (0.6 - dot_dist).clamp(0.0, 1.0);
            if dot_alpha > 0.0 {
                r = r + (56.0 - r) * dot_alpha;
                g = g + (189.0 - g) * dot_alpha;
                b = b + (248.0 - b) * dot_alpha;
            }

            let idx = ((y * SIZE + x) * 4) as usize;
            let a = (pill_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
            // BGRA byte order for 32-bit DIB
            pixels[idx] = b.round().clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = r.round().clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = a;
        }
    }

    unsafe {
        let screen_dc = GetDC(HWND::default());
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: SIZE,
            biHeight: -SIZE, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut bits: *mut c_void = ptr::null_mut();
        let hbm_color = CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0);
        ReleaseDC(HWND::default(), screen_dc);

        let hbm_color = hbm_color?;
        if hbm_color.0.is_null() || bits.is_null() {
            return Err(windows::core::Error::from_win32());
        }

        ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, pixels.len());

        // Monochrome mask (all zeros since 32-bit DIB carries full alpha channel)
        let mask_bytes = vec![0u8; ((SIZE * SIZE) / 8) as usize];
        let hbm_mask = CreateBitmap(SIZE, SIZE, 1, 1, Some(mask_bytes.as_ptr() as *const c_void));

        let icon_info = ICONINFO {
            fIcon: BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = CreateIconIndirect(&icon_info);

        let _ = DeleteObject(HGDIOBJ(hbm_color.0));
        if !hbm_mask.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(hbm_mask.0));
        }

        hicon
    }
}

fn rounded_rect_sdf(px: f32, py: f32, cx: f32, cy: f32, half_w: f32, half_h: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (half_w - r);
    let qy = (py - cy).abs() - (half_h - r);
    let out_dist = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let in_dist = qx.max(qy).min(0.0);
    out_dist + in_dist - r
}

fn sample_n_monogram(x: f32, y: f32) -> f32 {
    // Letter "N" bounding box centered slightly left to balance the cyan status dot:
    // Left stem: x in [8.5, 11.2], Right stem: x in [18.3, 21.0], y in [9.5, 22.5]
    let d_left = segment_dist(x, y, 9.8, 10.2, 9.8, 21.8) - 1.35;
    let d_right = segment_dist(x, y, 19.6, 10.2, 19.6, 21.8) - 1.35;
    let d_diag = segment_dist(x, y, 10.1, 10.5, 19.3, 21.5) - 1.25;
    let d = d_left.min(d_right).min(d_diag);
    (0.55 - d).clamp(0.0, 1.0)
}

fn segment_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let len_sq = vx * vx + vy * vy;
    let t = if len_sq > 1e-6 {
        ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = px - (ax + vx * t);
    let dy = py - (ay + vy * t);
    (dx * dx + dy * dy).sqrt()
}
