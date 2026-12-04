use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICBitmapFrameEncode, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapEncoderNoCache,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{
    CreateStreamOnHGlobal, GetHGlobalFromStream,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

use crate::services::{should_quit, ComGuard};
use crate::state::{AppState, ClipboardItem, NoticeKind};

const CF_DIB_U32: u32 = 8;
const CF_UNICODETEXT_U32: u32 = 13;
const CF_HDROP_U32: u32 = 15;
const CF_DIBV5_U32: u32 = 17;

const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;

const MAX_CLIPBOARD_CHARS: usize = 65_536;
const MAX_IMAGE_DIM: u32 = 16_384;
const MAX_IMAGE_BYTES: usize = 256 * 1024 * 1024;
const THUMB_MAX_W: u32 = 240;
const THUMB_MAX_H: u32 = 150;

/// Sequence number recorded right after NotchMonard itself writes to the clipboard.
static LAST_SELF_SEQ: AtomicU32 = AtomicU32::new(0);

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Result<Self, String> {
        for _ in 0..4 {
            if unsafe { OpenClipboard(HWND::default()) }.is_ok() {
                return Ok(Self);
            }
            thread::sleep(Duration::from_millis(15));
        }
        Err("Failed to open Windows clipboard".to_string())
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

enum ClipboardContent {
    Text {
        text: String,
        is_file_list: bool,
    },
    Image {
        dims: (u32, u32),
        thumb_rgba: (u32, u32, Vec<u8>),
        png_bytes: Vec<u8>,
    },
}

/// Spawn the lightweight clipboard sequence-number watcher (350ms polling, 0% work when unchanged).
pub fn spawn(state: AppState) {
    let _ = thread::Builder::new()
        .name("nm-clipboard".into())
        .spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_loop(state);
            }));
        });
}

fn run_loop(state: AppState) {
    let _com = ComGuard::init_mta();
    let mut last_seq = unsafe { GetClipboardSequenceNumber() };

    loop {
        if should_quit(&state) {
            break;
        }

        let seq = unsafe { GetClipboardSequenceNumber() };
        if seq != 0 && seq != last_seq {
            last_seq = seq;

            let enabled = state
                .lock()
                .map(|s| s.config.clipboard_history_enabled)
                .unwrap_or(false);

            if enabled {
                let is_self_write = LAST_SELF_SEQ.load(Ordering::Relaxed) == seq;
                match read_clipboard_content() {
                    Some(ClipboardContent::Text { text, is_file_list }) => {
                        if let Ok(mut s) = state.lock() {
                            s.add_clipboard_item(text.clone(), is_file_list);
                            if !is_self_write {
                                let preview: String = text
                                    .trim()
                                    .lines()
                                    .next()
                                    .unwrap_or("")
                                    .chars()
                                    .take(44)
                                    .collect();
                                if !preview.is_empty() {
                                    let title = if is_file_list {
                                        "Copied Files"
                                    } else {
                                        "Copied"
                                    };
                                    s.push_notice(title, preview, None, NoticeKind::Clipboard);
                                }
                            }
                        }
                    }
                    Some(ClipboardContent::Image {
                        dims,
                        thumb_rgba,
                        png_bytes,
                    }) => {
                        if let Ok(mut s) = state.lock() {
                            s.add_clipboard_image(dims, thumb_rgba, png_bytes);
                            if !is_self_write {
                                s.push_notice(
                                    "Copied Image",
                                    format!("{}×{}", dims.0, dims.1),
                                    None,
                                    NoticeKind::Clipboard,
                                );
                            }
                        }
                    }
                    None => {}
                }
            }
        }

        thread::sleep(Duration::from_millis(350));
    }
}

/// Read current clipboard text (`CF_UNICODETEXT`), file paths (`CF_HDROP`), or image (`CF_DIBV5` / `CF_DIB`).
fn read_clipboard_content() -> Option<ClipboardContent> {
    let dib_raw = {
        let _guard = ClipboardGuard::open().ok()?;

        // 1. Prefer Unicode text
        if let Some(text) = read_unicode_text() {
            return Some(ClipboardContent::Text {
                text,
                is_file_list: false,
            });
        }

        // 2. Fallback: copied file list (CF_HDROP)
        if let Some(paths) = read_hdrop_paths() {
            return Some(ClipboardContent::Text {
                text: paths,
                is_file_list: true,
            });
        }

        // 3. Fallback: DIB image (Lightshot / Snipping Tool / screenshots)
        read_dib_bytes(CF_DIBV5_U32).or_else(|| read_dib_bytes(CF_DIB_U32))
    };

    let dib_bytes = dib_raw?;
    let (w, h, rgba) = decode_dib_to_rgba(&dib_bytes)?;
    let thumb_rgba = make_thumbnail_rgba(&rgba, w, h, THUMB_MAX_W, THUMB_MAX_H);
    let png_bytes = encode_rgba_to_png(&rgba, w, h).ok()?;

    Some(ClipboardContent::Image {
        dims: (w, h),
        thumb_rgba,
        png_bytes,
    })
}

fn read_unicode_text() -> Option<String> {
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT_U32) }.ok()?;
    if handle.0.is_null() {
        return None;
    }
    let hglobal = HGLOBAL(handle.0);
    let ptr = unsafe { GlobalLock(hglobal) } as *const u16;
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    unsafe {
        while len < MAX_CLIPBOARD_CHARS && *ptr.add(len) != 0 {
            len += 1;
        }
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    let text = String::from_utf16_lossy(slice);
    unsafe {
        let _ = GlobalUnlock(hglobal);
    }
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn read_hdrop_paths() -> Option<String> {
    let handle = unsafe { GetClipboardData(CF_HDROP_U32) }.ok()?;
    if handle.0.is_null() {
        return None;
    }
    let hdrop = HDROP(handle.0);
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    if count == 0 {
        return None;
    }
    let capped = count.min(24);
    let mut paths = Vec::with_capacity(capped as usize);
    for idx in 0..capped {
        let chars = unsafe { DragQueryFileW(hdrop, idx, None) };
        if chars == 0 || chars > 4096 {
            continue;
        }
        let mut buf = vec![0u16; (chars + 1) as usize];
        let written = unsafe { DragQueryFileW(hdrop, idx, Some(&mut buf)) };
        if written > 0 {
            let os = OsString::from_wide(&buf[..written as usize]);
            paths.push(os.to_string_lossy().into_owned());
        }
    }
    if paths.is_empty() {
        None
    } else {
        Some(paths.join("\n"))
    }
}

fn read_dib_bytes(format: u32) -> Option<Vec<u8>> {
    let handle = unsafe { GetClipboardData(format) }.ok()?;
    if handle.0.is_null() {
        return None;
    }
    let hglobal = HGLOBAL(handle.0);
    let size = unsafe { GlobalSize(hglobal) };
    if size < 40 || size > MAX_IMAGE_BYTES {
        return None;
    }
    let ptr = unsafe { GlobalLock(hglobal) } as *const u8;
    if ptr.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(ptr, size) }.to_vec();
    unsafe {
        let _ = GlobalUnlock(hglobal);
    }
    Some(bytes)
}

#[inline]
fn read_u16_le(data: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([data[off], data[off + 1]])
}

#[inline]
fn read_u32_le(data: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
}

#[inline]
fn read_i32_le(data: &[u8], off: usize) -> i32 {
    i32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
}

#[inline]
fn extract_masked_channel(val: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let bits = (mask >> shift).count_ones();
    let raw = (val & mask) >> shift;
    if bits >= 8 {
        (raw >> (bits - 8)) as u8
    } else if bits > 0 {
        ((raw * 255) / ((1u32 << bits) - 1)) as u8
    } else {
        0
    }
}

/// Parse a Windows `CF_DIB` / `CF_DIBV5` buffer into straight RGBA pixels.
fn decode_dib_to_rgba(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if data.len() < 40 {
        return None;
    }

    let bi_size = read_u32_le(data, 0) as usize;
    if bi_size < 40 || bi_size > data.len() {
        return None;
    }

    let bi_width = read_i32_le(data, 4);
    let bi_height = read_i32_le(data, 8);
    let bi_bit_count = read_u16_le(data, 14);
    let bi_compression = read_u32_le(data, 16);
    let bi_clr_used = read_u32_le(data, 32) as usize;

    if bi_width <= 0 || bi_height == 0 {
        return None;
    }
    let w = bi_width as u32;
    let h = bi_height.unsigned_abs();
    if w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM {
        return None;
    }

    let total_rgba = (w as usize)
        .checked_mul(h as usize)?
        .checked_mul(4)?;
    if total_rgba > MAX_IMAGE_BYTES {
        return None;
    }

    if bi_bit_count != 24 && bi_bit_count != 32 {
        return None;
    }
    if bi_compression != BI_RGB && !(bi_compression == BI_BITFIELDS && bi_bit_count == 32) {
        return None;
    }

    let mut r_mask = 0x00FF_0000u32;
    let mut g_mask = 0x0000_FF00u32;
    let mut b_mask = 0x0000_00FFu32;
    let mut a_mask = if bi_size >= 56 {
        read_u32_le(data, 52)
    } else {
        0u32
    };

    let mut extra_masks = 0usize;
    if bi_compression == BI_BITFIELDS {
        if bi_size == 40 {
            if data.len() < 52 {
                return None;
            }
            r_mask = read_u32_le(data, 40);
            g_mask = read_u32_le(data, 44);
            b_mask = read_u32_le(data, 48);
            a_mask = 0;
            extra_masks = 12;
        } else if bi_size >= 52 {
            r_mask = read_u32_le(data, 40);
            g_mask = read_u32_le(data, 44);
            b_mask = read_u32_le(data, 48);
        }
    }

    let palette_bytes = bi_clr_used.checked_mul(4)?;
    let pixel_offset = bi_size.checked_add(extra_masks)?.checked_add(palette_bytes)?;
    let row_bytes = match bi_bit_count {
        24 => ((w as usize).checked_mul(3)? + 3) & !3,
        32 => (w as usize).checked_mul(4)?,
        _ => return None,
    };
    let needed = pixel_offset.checked_add(row_bytes.checked_mul(h as usize)?)?;
    if data.len() < needed {
        return None;
    }

    let top_down = bi_height < 0;
    let mut rgba = vec![0u8; total_rgba];
    let mut any_nonzero_alpha = false;

    for dst_y in 0..h as usize {
        let src_y = if top_down { dst_y } else { h as usize - 1 - dst_y };
        let src_row = &data[pixel_offset + src_y * row_bytes..];
        let dst_row = &mut rgba[dst_y * w as usize * 4..(dst_y + 1) * w as usize * 4];

        if bi_bit_count == 24 {
            for x in 0..w as usize {
                let s = x * 3;
                let d = x * 4;
                dst_row[d] = src_row[s + 2];
                dst_row[d + 1] = src_row[s + 1];
                dst_row[d + 2] = src_row[s];
                dst_row[d + 3] = 255;
            }
            any_nonzero_alpha = true;
        } else if bi_compression == BI_RGB {
            for x in 0..w as usize {
                let s = x * 4;
                let d = x * 4;
                let a = src_row[s + 3];
                if a != 0 {
                    any_nonzero_alpha = true;
                }
                dst_row[d] = src_row[s + 2];
                dst_row[d + 1] = src_row[s + 1];
                dst_row[d + 2] = src_row[s];
                dst_row[d + 3] = a;
            }
        } else {
            for x in 0..w as usize {
                let s = x * 4;
                let d = x * 4;
                let px = read_u32_le(src_row, s);
                let a = if a_mask != 0 {
                    extract_masked_channel(px, a_mask)
                } else {
                    255
                };
                if a != 0 {
                    any_nonzero_alpha = true;
                }
                dst_row[d] = extract_masked_channel(px, r_mask);
                dst_row[d + 1] = extract_masked_channel(px, g_mask);
                dst_row[d + 2] = extract_masked_channel(px, b_mask);
                dst_row[d + 3] = a;
            }
        }
    }

    // Standard 32-bit BI_RGB DIBs (e.g. Lightshot / GDI) often leave the 4th byte as 0.
    if !any_nonzero_alpha {
        for px in rgba.chunks_exact_mut(4) {
            px[3] = 255;
        }
    }

    Some((w, h, rgba))
}

/// Downscale straight RGBA to fit within `max_w × max_h` using box sampling.
fn make_thumbnail_rgba(
    src: &[u8],
    src_w: u32,
    src_h: u32,
    max_w: u32,
    max_h: u32,
) -> (u32, u32, Vec<u8>) {
    if src_w <= max_w && src_h <= max_h {
        return (src_w, src_h, src.to_vec());
    }

    let scale = (max_w as f32 / src_w as f32).min(max_h as f32 / src_h as f32);
    let dst_w = ((src_w as f32 * scale).round() as u32).clamp(1, max_w);
    let dst_h = ((src_h as f32 * scale).round() as u32).clamp(1, max_h);
    let mut dst = vec![0u8; (dst_w * dst_h * 4) as usize];

    for dy in 0..dst_h {
        let y0 = (dy as u64 * src_h as u64 / dst_h as u64) as u32;
        let y1 = (((dy as u64 + 1) * src_h as u64 + dst_h as u64 - 1) / dst_h as u64)
            .min(src_h as u64) as u32;
        let y1 = y1.max(y0 + 1).min(src_h);

        for dx in 0..dst_w {
            let x0 = (dx as u64 * src_w as u64 / dst_w as u64) as u32;
            let x1 = (((dx as u64 + 1) * src_w as u64 + dst_w as u64 - 1) / dst_w as u64)
                .min(src_w as u64) as u32;
            let x1 = x1.max(x0 + 1).min(src_w);

            let mut r_sum = 0u64;
            let mut g_sum = 0u64;
            let mut b_sum = 0u64;
            let mut a_sum = 0u64;
            let mut count = 0u64;

            for sy in y0..y1 {
                let row_off = (sy * src_w) as usize * 4;
                for sx in x0..x1 {
                    let off = row_off + (sx as usize) * 4;
                    r_sum += src[off] as u64;
                    g_sum += src[off + 1] as u64;
                    b_sum += src[off + 2] as u64;
                    a_sum += src[off + 3] as u64;
                    count += 1;
                }
            }

            let d_off = ((dy * dst_w + dx) * 4) as usize;
            dst[d_off] = (r_sum / count) as u8;
            dst[d_off + 1] = (g_sum / count) as u8;
            dst[d_off + 2] = (b_sum / count) as u8;
            dst[d_off + 3] = (a_sum / count) as u8;
        }
    }

    (dst_w, dst_h, dst)
}

fn encode_rgba_to_png(rgba: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let mut bgra = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        bgra.push(px[2]);
        bgra.push(px[1]);
        bgra.push(px[0]);
        bgra.push(px[3]);
    }

    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("WIC factory failed: {e}"))?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)
            .map_err(|e| format!("CreateStreamOnHGlobal failed: {e}"))?;
        let encoder = factory
            .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())
            .map_err(|e| format!("CreateEncoder failed: {e}"))?;
        encoder
            .Initialize(&stream, WICBitmapEncoderNoCache)
            .map_err(|e| format!("Encoder Initialize failed: {e}"))?;

        let mut frame: Option<IWICBitmapFrameEncode> = None;
        encoder
            .CreateNewFrame(&mut frame, std::ptr::null_mut())
            .map_err(|e| format!("CreateNewFrame failed: {e}"))?;
        let frame = frame.ok_or_else(|| "WIC returned null frame".to_string())?;

        frame
            .Initialize(None)
            .map_err(|e| format!("Frame Initialize failed: {e}"))?;
        frame
            .SetSize(w, h)
            .map_err(|e| format!("Frame SetSize failed: {e}"))?;

        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame
            .SetPixelFormat(&mut fmt)
            .map_err(|e| format!("Frame SetPixelFormat failed: {e}"))?;
        frame
            .WritePixels(h, w * 4, &bgra)
            .map_err(|e| format!("Frame WritePixels failed: {e}"))?;
        frame
            .Commit()
            .map_err(|e| format!("Frame Commit failed: {e}"))?;
        encoder
            .Commit()
            .map_err(|e| format!("Encoder Commit failed: {e}"))?;

        let hglobal = GetHGlobalFromStream(&stream)
            .map_err(|e| format!("GetHGlobalFromStream failed: {e}"))?;
        let size = GlobalSize(hglobal);
        if size == 0 {
            return Err("Encoded PNG stream is empty".to_string());
        }
        let ptr = GlobalLock(hglobal) as *const u8;
        if ptr.is_null() {
            return Err("GlobalLock on PNG stream failed".to_string());
        }
        let png = std::slice::from_raw_parts(ptr, size).to_vec();
        let _ = GlobalUnlock(hglobal);
        Ok(png)
    }
}

/// Write UTF-8 text cleanly to the Windows clipboard as `CF_UNICODETEXT`.
pub fn set_clipboard_text(text: &str) -> Result<(), String> {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = utf16.len() * std::mem::size_of::<u16>();

    let _guard = ClipboardGuard::open()?;
    unsafe {
        EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;

        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len)
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let dst = GlobalLock(hmem) as *mut u16;
        if dst.is_null() {
            let _ = GlobalFree(hmem);
            return Err("GlobalLock failed".to_string());
        }

        std::ptr::copy_nonoverlapping(utf16.as_ptr(), dst, utf16.len());
        let _ = GlobalUnlock(hmem);

        if let Err(e) = SetClipboardData(CF_UNICODETEXT_U32, HANDLE(hmem.0)) {
            let _ = GlobalFree(hmem);
            return Err(format!("SetClipboardData failed: {e}"));
        }

        let new_seq = GetClipboardSequenceNumber();
        LAST_SELF_SEQ.store(new_seq, Ordering::Relaxed);
    }

    Ok(())
}

/// Decode PNG bytes via WIC and write a 32-bit bottom-up BGRA `CF_DIB` to the Windows clipboard.
pub fn set_clipboard_image_png(png_bytes: &[u8]) -> Result<(), String> {
    if png_bytes.is_empty() {
        return Err("Empty PNG buffer".to_string());
    }
    let _com = ComGuard::init_mta();

    let (w, h, bgra) = unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("WIC factory failed: {e}"))?;
        let wic_stream = factory
            .CreateStream()
            .map_err(|e| format!("WIC CreateStream failed: {e}"))?;
        wic_stream
            .InitializeFromMemory(png_bytes)
            .map_err(|e| format!("WIC InitializeFromMemory failed: {e}"))?;

        let decoder = factory
            .CreateDecoderFromStream(&wic_stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .map_err(|e| format!("WIC CreateDecoderFromStream failed: {e}"))?;
        let frame = decoder
            .GetFrame(0)
            .map_err(|e| format!("WIC GetFrame failed: {e}"))?;

        let mut w = 0u32;
        let mut h = 0u32;
        frame
            .GetSize(&mut w, &mut h)
            .map_err(|e| format!("WIC GetSize failed: {e}"))?;
        if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM {
            return Err("Invalid PNG dimensions".to_string());
        }

        let converter = factory
            .CreateFormatConverter()
            .map_err(|e| format!("WIC CreateFormatConverter failed: {e}"))?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .map_err(|e| format!("WIC converter Initialize failed: {e}"))?;

        let stride = w * 4;
        let mut bgra = vec![0u8; (stride * h) as usize];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut bgra)
            .map_err(|e| format!("WIC CopyPixels failed: {e}"))?;
        (w, h, bgra)
    };

    let stride = (w * 4) as usize;
    let pixel_bytes = stride * h as usize;
    let mut dib = Vec::with_capacity(40 + pixel_bytes);

    // 40-byte BITMAPINFOHEADER (bottom-up 32bpp BI_RGB BGRA)
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(w as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&(h as i32).to_le_bytes()); // biHeight (>0 => bottom-up)
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&BI_RGB.to_le_bytes()); // biCompression
    dib.extend_from_slice(&(pixel_bytes as u32).to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    for y in (0..h as usize).rev() {
        dib.extend_from_slice(&bgra[y * stride..(y + 1) * stride]);
    }

    let _guard = ClipboardGuard::open()?;
    unsafe {
        EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;

        let hmem = GlobalAlloc(GMEM_MOVEABLE, dib.len())
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let dst = GlobalLock(hmem) as *mut u8;
        if dst.is_null() {
            let _ = GlobalFree(hmem);
            return Err("GlobalLock failed".to_string());
        }

        std::ptr::copy_nonoverlapping(dib.as_ptr(), dst, dib.len());
        let _ = GlobalUnlock(hmem);

        if let Err(e) = SetClipboardData(CF_DIB_U32, HANDLE(hmem.0)) {
            let _ = GlobalFree(hmem);
            return Err(format!("SetClipboardData failed: {e}"));
        }

        let new_seq = GetClipboardSequenceNumber();
        LAST_SELF_SEQ.store(new_seq, Ordering::Relaxed);
    }

    Ok(())
}

/// Write newline-separated paths onto the Windows clipboard as `CF_HDROP` (`DROPFILES` UTF-16).
pub fn set_clipboard_file_list(paths_text: &str) -> Result<(), String> {
    let paths: Vec<&str> = paths_text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if paths.is_empty() {
        return Err("Empty file list".to_string());
    }
    let mut wide_payload: Vec<u16> = Vec::new();
    for p in paths {
        wide_payload.extend(p.encode_utf16());
        wide_payload.push(0);
    }
    wide_payload.push(0); // double-null terminator

    let header_bytes = 20usize; // sizeof(DROPFILES): pFiles(4) + pt(8) + fNC(4) + fWide(4)
    let total_bytes = header_bytes + wide_payload.len() * std::mem::size_of::<u16>();

    let _guard = ClipboardGuard::open()?;
    unsafe {
        EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;

        let hmem = GlobalAlloc(GMEM_MOVEABLE, total_bytes)
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let dst = GlobalLock(hmem) as *mut u8;
        if dst.is_null() {
            let _ = GlobalFree(hmem);
            return Err("GlobalLock failed".to_string());
        }

        std::ptr::write_bytes(dst, 0, header_bytes);
        std::ptr::copy_nonoverlapping(20u32.to_le_bytes().as_ptr(), dst, 4); // pFiles = 20
        std::ptr::copy_nonoverlapping(1u32.to_le_bytes().as_ptr(), dst.add(16), 4); // fWide = TRUE
        std::ptr::copy_nonoverlapping(
            wide_payload.as_ptr() as *const u8,
            dst.add(header_bytes),
            wide_payload.len() * std::mem::size_of::<u16>(),
        );
        let _ = GlobalUnlock(hmem);

        if let Err(e) = SetClipboardData(CF_HDROP_U32, HANDLE(hmem.0)) {
            let _ = GlobalFree(hmem);
            return Err(format!("SetClipboardData(CF_HDROP) failed: {e}"));
        }

        let new_seq = GetClipboardSequenceNumber();
        LAST_SELF_SEQ.store(new_seq, Ordering::Relaxed);
    }

    Ok(())
}

/// Copy a `ClipboardItem` (image PNG, file list `CF_HDROP`, or text) back onto the Windows clipboard.
pub fn copy_clipboard_item(item: &ClipboardItem) -> Result<(), String> {
    if let Some(ref png) = item.image_png {
        set_clipboard_image_png(png)
    } else if item.is_file_list {
        set_clipboard_file_list(&item.text).or_else(|_| set_clipboard_text(&item.text))
    } else {
        set_clipboard_text(&item.text)
    }
}
