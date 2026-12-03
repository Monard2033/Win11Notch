use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::Write;
use std::mem::size_of;
use std::thread;
use std::time::{Duration, Instant};

use chrono::Local;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::UI::Shell::SHQueryUserNotificationState;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetClassNameW, GetForegroundWindow, GetTopWindow, GetWindow, GetWindowLongW,
    GetWindowRect, GetWindowTextW, IsIconic, IsWindowVisible, IsZoomed, GWL_EXSTYLE, GWL_STYLE,
    GW_HWNDNEXT, WS_EX_TOPMOST,
};

fn win_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

fn win_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 96];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

fn win_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    let ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut c_void,
            size_of::<RECT>() as u32,
        )
        .is_ok()
    };
    if !ok {
        unsafe {
            let _ = GetWindowRect(hwnd, &mut r);
        }
    }
    r
}

fn windows_above(target: HWND) -> Vec<String> {
    let mut above = Vec::new();
    let mut cur = unsafe { GetTopWindow(None).unwrap_or_default() };
    let mut guard = 0;
    while !cur.0.is_null() && guard < 120 {
        guard += 1;
        if cur == target {
            break;
        }
        if unsafe { IsWindowVisible(cur).as_bool() } {
            let ex = unsafe { GetWindowLongW(cur, GWL_EXSTYLE) as u32 };
            let r = win_rect(cur);
            if r.right - r.left > 1 && r.bottom - r.top > 1 {
                let topmost = (ex & WS_EX_TOPMOST.0) != 0;
                above.push(format!(
                    "{:?}[top={}][{}]({})@{},{}-{},{}",
                    cur.0,
                    topmost,
                    win_class(cur),
                    win_text(cur).chars().take(28).collect::<String>(),
                    r.left,
                    r.top,
                    r.right,
                    r.bottom
                ));
            }
        }
        cur = unsafe { GetWindow(cur, GW_HWNDNEXT).unwrap_or_default() };
    }
    above
}

fn main() {
    let log_path = std::env::temp_dir().join("win11notch_diag.log");
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&log_path)
        .expect("open log");

    let _ = writeln!(file, "=== Win11Notch Diagnostic Tracer started at {} ===", Local::now().format("%H:%M:%S%.3f"));
    let _ = writeln!(file, "Log file: {}", log_path.display());
    println!("Logging to {}", log_path.display());

    let start = Instant::now();
    let mut prev_snapshot = String::new();

    // Run for up to 35 seconds (or until stopped) sampling every 15ms
    while start.elapsed() < Duration::from_secs(35) {
        let island = unsafe { FindWindowW(w!("NotchMonard_IslandWindow"), PCWSTR::null()).unwrap_or_default() };
        let taskbar = unsafe { FindWindowW(w!("NotchMonardTaskbarClass"), PCWSTR::null()).unwrap_or_default() };
        let fg = unsafe { GetForegroundWindow() };

        let isl_vis = !island.0.is_null() && unsafe { IsWindowVisible(island).as_bool() };
        let isl_ex = if !island.0.is_null() {
            unsafe { GetWindowLongW(island, GWL_EXSTYLE) as u32 }
        } else {
            0
        };
        let isl_topmost = (isl_ex & WS_EX_TOPMOST.0) != 0;
        let isl_r = if !island.0.is_null() { win_rect(island) } else { RECT::default() };

        let tb_vis = !taskbar.0.is_null() && unsafe { IsWindowVisible(taskbar).as_bool() };
        let fg_cls = if !fg.0.is_null() { win_class(fg) } else { String::new() };
        let fg_title = if !fg.0.is_null() { win_text(fg) } else { String::new() };
        let fg_zoomed = !fg.0.is_null() && unsafe { IsZoomed(fg).as_bool() };
        let fg_iconic = !fg.0.is_null() && unsafe { IsIconic(fg).as_bool() };
        let fg_style = if !fg.0.is_null() {
            unsafe { GetWindowLongW(fg, GWL_STYLE) as u32 }
        } else {
            0
        };
        let fg_ex = if !fg.0.is_null() {
            unsafe { GetWindowLongW(fg, GWL_EXSTYLE) as u32 }
        } else {
            0
        };
        let fg_r = if !fg.0.is_null() { win_rect(fg) } else { RECT::default() };
        let quns = unsafe { SHQueryUserNotificationState().map(|s| s.0).unwrap_or(-1) };
        let above = if !island.0.is_null() {
            windows_above(island)
        } else {
            vec!["<NO ISLAND HWND>".into()]
        };

        let snapshot = format!(
            "FG={:?} cls='{}' title='{}' zoom={} icon={} style=0x{:08x} ex=0x{:08x} rect={},{}-{},{} quns={} | ISL vis={} topmost={} rect={},{}-{},{} | TB vis={} | ABOVE({}): [{}]",
            fg.0,
            fg_cls,
            fg_title.chars().take(40).collect::<String>(),
            fg_zoomed,
            fg_iconic,
            fg_style,
            fg_ex,
            fg_r.left,
            fg_r.top,
            fg_r.right,
            fg_r.bottom,
            quns,
            isl_vis,
            isl_topmost,
            isl_r.left,
            isl_r.top,
            isl_r.right,
            isl_r.bottom,
            tb_vis,
            above.len(),
            above.join(" ; ")
        );

        if snapshot != prev_snapshot {
            let line = format!("[{}] {}\n", Local::now().format("%H:%M:%S%.3f"), snapshot);
            let _ = file.write_all(line.as_bytes());
            let _ = file.flush();
            prev_snapshot = snapshot;
        }

        thread::sleep(Duration::from_millis(15));
    }

    let _ = writeln!(file, "=== Diagnostic Tracer finished ===");
}
