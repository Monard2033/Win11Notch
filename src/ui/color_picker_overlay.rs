use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::rc::Rc;
use std::sync::Once;

use windows::core::w;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, SetWindowPos, ShowWindow,
    CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, WM_ERASEBKGND, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::services::clipboard;
use crate::state::{AppState, NoticeKind};
use crate::theme::{resolve_font_family, Rgba};
use crate::win32::d2d::{D2dEngine, LayeredSurface, TextAlign};
use crate::win32::dpi::{cursor_pos, monitor_from_point};
use crate::win32::set_capture_exclusion;

const PATCH_DIM: usize = 15;
const PATCH_HALF: i32 = 7;
const LOUPE_SIZE: usize = 112;
const OVERLAY_W: u32 = 136;
const OVERLAY_H: u32 = 164;

static REGISTER_PICKER_CLASS: Once = Once::new();

fn ensure_window_class(hinstance: HINSTANCE) {
    REGISTER_PICKER_CLASS.call_once(|| unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(picker_wnd_proc),
            hInstance: hinstance,
            lpszClassName: w!("NotchMonard_ColorPickerOverlay"),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    });
}

unsafe extern "system" fn picker_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_ERASEBKGND {
        return LRESULT(1);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[inline]
fn is_vk_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

/// Live screen magnifying loupe overlay for picking `#RRGGBB` colors anywhere on the desktop.
pub struct ColorPickerOverlay {
    hwnd: HWND,
    state: AppState,
    engine: Rc<D2dEngine>,
    surface: LayeredSurface,
    sample_dc: HDC,
    sample_bmp: HBITMAP,
    sample_old: HGDIOBJ,
    sample_bits: *mut u8,
    patch_rgb: Vec<[u8; 3]>,
    loupe_rgba: Vec<u8>,
    active: bool,
    was_lbutton_down: bool,
    was_rbutton_down: bool,
    was_escape_down: bool,
    last_cursor: (i32, i32),
    center_rgb: [u8; 3],
}

impl ColorPickerOverlay {
    pub fn create(state: AppState, engine: Rc<D2dEngine>) -> windows::core::Result<Self> {
        let hmod = unsafe { GetModuleHandleW(None)? };
        let hinst = HINSTANCE(hmod.0);
        ensure_window_class(hinst);

        let ex_style = WS_EX_LAYERED
            | WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_TRANSPARENT
            | WS_EX_NOACTIVATE;

        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                w!("NotchMonard_ColorPickerOverlay"),
                w!("NotchMonard Color Picker"),
                WS_POPUP,
                0,
                0,
                OVERLAY_W as i32,
                OVERLAY_H as i32,
                None,
                None,
                hinst,
                None,
            )?
        };

        set_capture_exclusion(hwnd, true);
        let surface = LayeredSurface::new(&engine, OVERLAY_W, OVERLAY_H)?;

        let (sample_dc, sample_bmp, sample_old, sample_bits) = unsafe {
            let screen_dc = GetDC(HWND::default());
            let mem_dc = CreateCompatibleDC(screen_dc);
            ReleaseDC(HWND::default(), screen_dc);
            if mem_dc.0.is_null() {
                let _ = DestroyWindow(hwnd);
                return Err(windows::core::Error::from_win32());
            }

            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: PATCH_DIM as i32,
                biHeight: -(PATCH_DIM as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let mut bits: *mut c_void = ptr::null_mut();
            let bmp = match CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(b) if !b.0.is_null() && !bits.is_null() => b,
                Ok(b) => {
                    if !b.0.is_null() {
                        let _ = DeleteObject(HGDIOBJ(b.0));
                    }
                    let _ = DeleteDC(mem_dc);
                    let _ = DestroyWindow(hwnd);
                    return Err(windows::core::Error::from_win32());
                }
                Err(e) => {
                    let _ = DeleteDC(mem_dc);
                    let _ = DestroyWindow(hwnd);
                    return Err(e);
                }
            };
            let old = SelectObject(mem_dc, HGDIOBJ(bmp.0));
            (mem_dc, bmp, old, bits as *mut u8)
        };

        Ok(Self {
            hwnd,
            state,
            engine,
            surface,
            sample_dc,
            sample_bmp,
            sample_old,
            sample_bits,
            patch_rgb: vec![[0, 0, 0]; PATCH_DIM * PATCH_DIM],
            loupe_rgba: vec![0u8; LOUPE_SIZE * LOUPE_SIZE * 4],
            active: false,
            was_lbutton_down: false,
            was_rbutton_down: false,
            was_escape_down: false,
            last_cursor: (i32::MIN, i32::MIN),
            center_rgb: [0, 0, 0],
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn start(&mut self) {
        self.active = true;
        self.last_cursor = (i32::MIN, i32::MIN);
        // Snapshot current key/button states so an already-held click doesn't pick immediately.
        self.was_lbutton_down = is_vk_down(VK_LBUTTON.0);
        self.was_rbutton_down = is_vk_down(VK_RBUTTON.0);
        self.was_escape_down = is_vk_down(VK_ESCAPE.0);

        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        self.tick();
    }

    pub fn stop(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn tick(&mut self) {
        if !self.active {
            return;
        }

        let lbutton_down = is_vk_down(VK_LBUTTON.0);
        let rbutton_down = is_vk_down(VK_RBUTTON.0);
        let escape_down = is_vk_down(VK_ESCAPE.0);

        let r_pressed = !self.was_rbutton_down && rbutton_down;
        let esc_pressed = !self.was_escape_down && escape_down;
        let l_pressed = !self.was_lbutton_down && lbutton_down;

        self.was_lbutton_down = lbutton_down;
        self.was_rbutton_down = rbutton_down;
        self.was_escape_down = escape_down;

        if r_pressed || esc_pressed {
            self.stop();
            return;
        }

        let (cx, cy) = cursor_pos();
        if (cx, cy) != self.last_cursor || l_pressed {
            self.last_cursor = (cx, cy);
            self.sample_patch(cx, cy);
        }

        if l_pressed {
            let [r, g, b] = self.center_rgb;
            let hex = format!("#{r:02X}{g:02X}{b:02X}");
            let _ = clipboard::set_clipboard_text(&hex);
            if let Ok(mut s) = self.state.lock() {
                s.color_picker_result = Some(hex.clone());
                s.add_clipboard_item(hex.clone(), false);
                s.push_notice("Color Picked", hex, None, NoticeKind::Info);
                s.dirty_island = true;
                s.dirty_settings = true;
            }
            self.stop();
            return;
        }

        let (win_x, win_y) = self.compute_window_pos(cx, cy);
        self.render(win_x, win_y);
    }

    fn sample_patch(&mut self, cx: i32, cy: i32) {
        unsafe {
            let screen_dc = GetDC(HWND::default());
            let _ = BitBlt(
                self.sample_dc,
                0,
                0,
                PATCH_DIM as i32,
                PATCH_DIM as i32,
                screen_dc,
                cx - PATCH_HALF,
                cy - PATCH_HALF,
                SRCCOPY,
            );
            ReleaseDC(HWND::default(), screen_dc);
            let _ = GdiFlush();

            let total_px = PATCH_DIM * PATCH_DIM;
            let bgra = std::slice::from_raw_parts(self.sample_bits, total_px * 4);
            for (i, px) in bgra.chunks_exact(4).enumerate() {
                self.patch_rgb[i] = [px[2], px[1], px[0]];
            }
        }
        self.center_rgb = self.patch_rgb[(PATCH_DIM * PATCH_DIM) / 2];
    }

    fn compute_window_pos(&self, cx: i32, cy: i32) -> (i32, i32) {
        let mon = monitor_from_point(cx, cy);
        let w = OVERLAY_W as i32;
        let h = OVERLAY_H as i32;
        let offset = 18;

        let mut x = cx + offset;
        if x + w > mon.right - 6 {
            x = cx - w - offset;
        }
        let mut y = cy + offset;
        if y + h > mon.bottom - 6 {
            y = cy - h - offset;
        }

        x = x.clamp(mon.left + 4, (mon.right - w - 4).max(mon.left + 4));
        y = y.clamp(mon.top + 4, (mon.bottom - h - 4).max(mon.top + 4));
        (x, y)
    }

    fn build_loupe_rgba(&mut self) {
        // Nearest-neighbor upscale 15x15 patch into 112x112 with subtle pixel grid lines.
        let mut cell_x_of = [0usize; LOUPE_SIZE];
        let mut border_x = [false; LOUPE_SIZE];
        for px in 0..LOUPE_SIZE {
            let gx = (px * PATCH_DIM) / LOUPE_SIZE;
            cell_x_of[px] = gx;
            if px > 0 && ((px - 1) * PATCH_DIM) / LOUPE_SIZE != gx {
                border_x[px] = true;
            }
        }

        for py in 0..LOUPE_SIZE {
            let gy = (py * PATCH_DIM) / LOUPE_SIZE;
            let is_h_line = py > 0 && ((py - 1) * PATCH_DIM) / LOUPE_SIZE != gy;
            let row_off = gy * PATCH_DIM;
            for px in 0..LOUPE_SIZE {
                let gx = cell_x_of[px];
                let [mut r, mut g, mut b] = self.patch_rgb[row_off + gx];
                if is_h_line || border_x[px] {
                    // Subtle grid line contrast
                    let luma = (r as u16 * 3 + g as u16 * 6 + b as u16) / 10;
                    if luma > 128 {
                        r = (r as u16 * 82 / 100) as u8;
                        g = (g as u16 * 82 / 100) as u8;
                        b = (b as u16 * 82 / 100) as u8;
                    } else {
                        r = (r as u16 + (255 - r as u16) * 18 / 100) as u8;
                        g = (g as u16 + (255 - g as u16) * 18 / 100) as u8;
                        b = (b as u16 + (255 - b as u16) * 18 / 100) as u8;
                    }
                }
                let idx = (py * LOUPE_SIZE + px) * 4;
                self.loupe_rgba[idx] = r;
                self.loupe_rgba[idx + 1] = g;
                self.loupe_rgba[idx + 2] = b;
                self.loupe_rgba[idx + 3] = 255;
            }
        }
    }

    fn render(&mut self, win_x: i32, win_y: i32) {
        self.build_loupe_rgba();

        let font_family = self
            .state
            .lock()
            .map(|s| resolve_font_family(s.config.font_family))
            .unwrap_or("Segoe UI");

        let [cr, cg, cb] = self.center_rgb;
        let hex = format!("#{cr:02X}{cg:02X}{cb:02X}");
        let center_color = Rgba::from_rgb_u8(cr, cg, cb);

        let loupe_d = LOUPE_SIZE as f32;
        let loupe_r = loupe_d * 0.5;
        let loupe_x = (OVERLAY_W as f32 - loupe_d) * 0.5;
        let loupe_y = 6.0;
        let loupe_cx = loupe_x + loupe_r;
        let loupe_cy = loupe_y + loupe_r;

        let cell = loupe_d / PATCH_DIM as f32;
        let box_x = loupe_x + (PATCH_HALF as f32) * cell;
        let box_y = loupe_y + (PATCH_HALF as f32) * cell;

        let pill_w = 114.0;
        let pill_h = 28.0;
        let pill_x = (OVERLAY_W as f32 - pill_w) * 0.5;
        let pill_y = loupe_y + loupe_d + 10.0;

        let _ = self.surface.draw(&self.engine, |c| {
            c.clear(Rgba::TRANSPARENT);

            // Soft drop shadow behind circular loupe
            c.fill_circle(loupe_cx, loupe_cy + 2.0, loupe_r + 3.0, Rgba::BLACK.with_alpha(0.45));

            // Circular zoomed pixel patch
            c.draw_rgba_bitmap(
                &self.loupe_rgba,
                LOUPE_SIZE as u32,
                LOUPE_SIZE as u32,
                loupe_x,
                loupe_y,
                loupe_d,
                loupe_d,
                loupe_r,
            );

            // Center pixel 1px crosshair box (outer dark + inner white for universal contrast)
            c.stroke_rounded_rect(
                box_x - 1.0,
                box_y - 1.0,
                cell + 2.0,
                cell + 2.0,
                1.0,
                1.0,
                1.0,
                Rgba::BLACK.with_alpha(0.75),
            );
            c.stroke_rounded_rect(box_x, box_y, cell, cell, 0.5, 0.5, 1.0, Rgba::WHITE);

            // Crisp 2px outer white border + inner dark rim
            c.stroke_circle(loupe_cx, loupe_cy, loupe_r - 1.5, 1.0, Rgba::BLACK.with_alpha(0.65));
            c.stroke_circle(loupe_cx, loupe_cy, loupe_r, 2.0, Rgba::WHITE);

            // Sleek dark pill below showing color swatch + #RRGGBB hex code
            c.fill_rounded_rect(
                pill_x,
                pill_y + 1.5,
                pill_w,
                pill_h,
                pill_h * 0.5,
                pill_h * 0.5,
                Rgba::BLACK.with_alpha(0.40),
            );
            c.fill_rounded_rect(
                pill_x,
                pill_y,
                pill_w,
                pill_h,
                pill_h * 0.5,
                pill_h * 0.5,
                Rgba::from_hex_alpha(0x141418, 0.94),
            );
            c.stroke_rounded_rect(
                pill_x,
                pill_y,
                pill_w,
                pill_h,
                pill_h * 0.5,
                pill_h * 0.5,
                1.0,
                Rgba::WHITE.with_alpha(0.18),
            );

            let swatch_r = 7.5;
            let swatch_cx = pill_x + 16.0;
            let swatch_cy = pill_y + pill_h * 0.5;
            c.fill_circle(swatch_cx, swatch_cy, swatch_r, center_color);
            c.stroke_circle(
                swatch_cx,
                swatch_cy,
                swatch_r,
                1.0,
                Rgba::WHITE.with_alpha(0.65),
            );

            c.draw_text(
                &hex,
                pill_x + 28.0,
                pill_y,
                pill_w - 34.0,
                pill_h,
                font_family,
                12.5,
                true,
                Rgba::WHITE,
                TextAlign::Center,
            );
        });

        let _ = self.surface.present(self.hwnd, win_x, win_y);
    }
}

impl Drop for ColorPickerOverlay {
    fn drop(&mut self) {
        unsafe {
            if !self.sample_dc.0.is_null() {
                if !self.sample_old.0.is_null() {
                    SelectObject(self.sample_dc, self.sample_old);
                }
                if !self.sample_bmp.0.is_null() {
                    let _ = DeleteObject(HGDIOBJ(self.sample_bmp.0));
                    self.sample_bmp = HBITMAP::default();
                }
                let _ = DeleteDC(self.sample_dc);
                self.sample_dc = HDC::default();
            }
            self.sample_bits = ptr::null_mut();
            if !self.hwnd.0.is_null() {
                let _ = DestroyWindow(self.hwnd);
                self.hwnd = HWND::default();
            }
        }
    }
}
