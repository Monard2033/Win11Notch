use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, ManuallyDrop};
use std::path::{Path, PathBuf};
use std::ptr;

use windows::core::{HRESULT, HSTRING, Interface};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{
    COLORREF, D2DERR_RECREATE_TARGET, HWND, POINT, RECT, RPC_E_CHANGED_MODE, SIZE, S_FALSE, S_OK,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1BitmapBrush, ID2D1DCRenderTarget, ID2D1Factory,
    ID2D1Geometry, ID2D1GradientStopCollection, ID2D1HwndRenderTarget, ID2D1Layer,
    ID2D1LinearGradientBrush, ID2D1PathGeometry, ID2D1RadialGradientBrush, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_LINE_JOIN_ROUND, D2D1_PRESENT_OPTIONS_IMMEDIATELY, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFactory5, IDWriteFontCollection,
    IDWriteFontCollection1, IDWriteFontSetBuilder1, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

use crate::theme::Rgba;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotchEdge {
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TextFormatKey {
    family: String,
    size_bits: u32,
    bold: bool,
    align: u8,
    wrapped: bool,
}

/// Core Direct2D + DirectWrite + WIC factories (create once per UI thread).
pub struct D2dEngine {
    pub factory: ID2D1Factory,
    pub dwrite: IDWriteFactory,
    pub wic: IWICImagingFactory,
    round_stroke: Option<ID2D1StrokeStyle>,
    custom_fonts: Option<IDWriteFontCollection>,
    text_formats: RefCell<HashMap<TextFormatKey, IDWriteTextFormat>>,
}

impl D2dEngine {
    /// Initialize COM safely on the current thread and create Direct2D, DirectWrite, and WIC factories.
    pub fn new() -> windows::core::Result<Self> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if hr != S_OK && hr != S_FALSE && hr != RPC_E_CHANGED_MODE {
                return Err(windows::core::Error::from(hr));
            }

            let factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            let round_stroke = factory.CreateStrokeStyle(&stroke_props, None).ok();
            let custom_fonts = load_custom_font_collection(&dwrite);

            Ok(Self {
                factory,
                dwrite,
                wic,
                round_stroke,
                custom_fonts,
                text_formats: RefCell::new(HashMap::with_capacity(32)),
            })
        }
    }

    pub fn factory(&self) -> &ID2D1Factory {
        &self.factory
    }

    pub fn dwrite(&self) -> &IDWriteFactory {
        &self.dwrite
    }

    pub fn wic(&self) -> &IWICImagingFactory {
        &self.wic
    }

    fn build_text_format(
        &self,
        font_family: &str,
        size: f32,
        bold: bool,
        align: TextAlign,
        wrapped: bool,
    ) -> Option<IDWriteTextFormat> {
        let clamped_size = size.max(6.0);
        let align_id = match align {
            TextAlign::Left => 0,
            TextAlign::Center => 1,
            TextAlign::Right => 2,
        };
        let key = TextFormatKey {
            family: font_family.to_string(),
            size_bits: clamped_size.to_bits(),
            bold,
            align: align_id,
            wrapped,
        };
        if let Some(cached) = self.text_formats.borrow().get(&key) {
            return Some(cached.clone());
        }

        let family_w = HSTRING::from(font_family);
        let locale_w = HSTRING::from("en-us");
        let weight = if bold {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
        unsafe {
            let font_collection = self.custom_fonts.as_ref().filter(|coll| {
                let mut idx = 0u32;
                let mut exists = windows::Win32::Foundation::BOOL(0);
                coll.FindFamilyName(&family_w, &mut idx, &mut exists).is_ok() && exists.as_bool()
            });
            let fmt = self
                .dwrite
                .CreateTextFormat(
                    &family_w,
                    font_collection,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    clamped_size,
                    &locale_w,
                )
                .ok()?;

            let h_align = match align {
                TextAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                TextAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            };
            let _ = fmt.SetTextAlignment(h_align);

            if wrapped {
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            } else {
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            }

            let mut map = self.text_formats.borrow_mut();
            if map.len() >= 128 {
                map.clear();
            }
            map.insert(key, fmt.clone());
            Some(fmt)
        }
    }

    /// Measure the word-wrapped `(width, height)` of `text` at a given `max_w` using DirectWrite
    /// without needing an active render target (used for exact notification banner sizing).
    pub fn measure_text_wrapped(
        &self,
        text: &str,
        font_family: &str,
        size: f32,
        bold: bool,
        max_w: f32,
    ) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, 0.0);
        }
        let Some(fmt) = self.build_text_format(font_family, size, bold, TextAlign::Left, true)
        else {
            return (0.0, 0.0);
        };
        let utf16: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let Ok(layout) =
                self.dwrite
                    .CreateTextLayout(&utf16, &fmt, max_w.max(1.0), 10_000.0)
            else {
                return (0.0, 0.0);
            };
            let mut metrics = Default::default();
            if layout.GetMetrics(&mut metrics).is_ok() {
                (metrics.width, metrics.height)
            } else {
                (0.0, 0.0)
            }
        }
    }

    /// Decode an encoded image buffer (PNG, JPEG, BMP, ICO, etc.) into straight-alpha RGBA8 pixels via WIC.
    pub fn decode_image_rgba(&self, bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
        if bytes.is_empty() {
            return None;
        }
        unsafe {
            let stream = self.wic.CreateStream().ok()?;
            stream.InitializeFromMemory(bytes).ok()?;
            let decoder = self
                .wic
                .CreateDecoderFromStream(&stream, ptr::null(), WICDecodeMetadataCacheOnDemand)
                .ok()?;
            let frame = decoder.GetFrame(0).ok()?;
            let mut w = 0u32;
            let mut h = 0u32;
            frame.GetSize(&mut w, &mut h).ok()?;
            if w == 0 || h == 0 {
                return None;
            }
            let converter = self.wic.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    &frame,
                    &GUID_WICPixelFormat32bppRGBA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .ok()?;
            let stride = w.checked_mul(4)?;
            let total = (stride as usize).checked_mul(h as usize)?;
            let mut buf = vec![0u8; total];
            converter.CopyPixels(ptr::null(), stride, &mut buf).ok()?;
            Some((w, h, buf))
        }
    }
}

/// Offscreen 32-bit premultiplied BGRA DIB + `ID2D1DCRenderTarget` for crisp transparent
/// layered windows presented via `UpdateLayeredWindow(ULW_ALPHA + AC_SRC_ALPHA)`.
pub struct LayeredSurface {
    dc_target: ID2D1DCRenderTarget,
    solid_brush: Option<ID2D1SolidColorBrush>,
    bitmap_cache: RefCell<HashMap<u64, ID2D1Bitmap>>,
    radial_cache: RefCell<HashMap<u64, ID2D1RadialGradientBrush>>,
    clip_layer: RefCell<Option<ID2D1Layer>>,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
    width: u32,
    height: u32,
    alloc_width: u32,
    alloc_height: u32,
}

impl LayeredSurface {
    pub fn new(engine: &D2dEngine, width: u32, height: u32) -> windows::core::Result<Self> {
        let width = width.max(1);
        let height = height.max(1);
        unsafe {
            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                // Software D2D rasterizer renders directly into the CPU DIB with zero GPU readback
                // stall and avoids loading ~50 MB of D3D11/DXGI GPU driver memory for layered pills.
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let dc_target = engine.factory.CreateDCRenderTarget(&rt_props)?;
            dc_target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            // Grayscale text antialiasing preserves true per-pixel alpha on transparent layered windows.
            dc_target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let screen_dc = GetDC(HWND::default());
            let mem_dc = CreateCompatibleDC(screen_dc);
            ReleaseDC(HWND::default(), screen_dc);
            if mem_dc.0.is_null() {
                return Err(windows::core::Error::from_win32());
            }

            let (bitmap, bits) = match create_topdown_dib(mem_dc, width, height) {
                Ok(pair) => pair,
                Err(e) => {
                    let _ = DeleteDC(mem_dc);
                    return Err(e);
                }
            };
            let old_obj = SelectObject(mem_dc, HGDIOBJ(bitmap.0));

            let sub_rect = RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            };
            if let Err(e) = dc_target.BindDC(mem_dc, &sub_rect) {
                SelectObject(mem_dc, old_obj);
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(mem_dc);
                return Err(e);
            }
            let solid_brush = create_solid_brush(&dc_target, Rgba::WHITE).ok();

            Ok(Self {
                dc_target,
                solid_brush,
                bitmap_cache: RefCell::new(HashMap::new()),
                radial_cache: RefCell::new(HashMap::new()),
                clip_layer: RefCell::new(None),
                mem_dc,
                bitmap,
                old_obj,
                bits,
                width,
                height,
                alloc_width: width,
                alloc_height: height,
            })
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Raw pointer to the 32-bit premultiplied BGRA pixel buffer (size = `alloc_width * alloc_height * 4`).
    pub fn bits_ptr(&self) -> *mut u8 {
        self.bits
    }

    /// Pre-allocate the backing DIB to at least `(min_width, min_height)` without changing logical size.
    pub fn reserve(&mut self, min_width: u32, min_height: u32) -> windows::core::Result<()> {
        let min_width = min_width.max(1);
        let min_height = min_height.max(1);
        if min_width <= self.alloc_width && min_height <= self.alloc_height {
            return Ok(());
        }
        let target_w = (min_width.max(self.alloc_width) + 127) & !127;
        let target_h = (min_height.max(self.alloc_height) + 63) & !63;
        if target_w <= self.alloc_width && target_h <= self.alloc_height {
            return Ok(());
        }
        unsafe {
            let (new_bmp, new_bits) = create_topdown_dib(self.mem_dc, target_w, target_h)?;
            let prev = SelectObject(self.mem_dc, HGDIOBJ(new_bmp.0));
            let sub_rect = RECT {
                left: 0,
                top: 0,
                right: target_w as i32,
                bottom: target_h as i32,
            };
            if let Err(e) = self.dc_target.BindDC(self.mem_dc, &sub_rect) {
                // Roll back cleanly on failure
                SelectObject(self.mem_dc, prev);
                let _ = DeleteObject(HGDIOBJ(new_bmp.0));
                return Err(e);
            }
            if !self.bitmap.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            }
            self.bitmap = new_bmp;
            self.bits = new_bits;
            self.alloc_width = target_w;
            self.alloc_height = target_h;
            Ok(())
        }
    }

    /// Update logical surface dimensions, growing the backing DIB only when `(width, height)`
    /// exceeds the current allocation so spring animations never reallocate `CreateDIBSection` per frame.
    pub fn resize(&mut self, width: u32, height: u32) -> windows::core::Result<()> {
        let width = width.max(1);
        let height = height.max(1);
        self.reserve(width, height)?;
        self.width = width;
        self.height = height;
        Ok(())
    }

    pub fn begin_draw(&self) {
        unsafe {
            self.dc_target.BeginDraw();
        }
    }

    pub fn end_draw(&self) -> windows::core::Result<()> {
        unsafe { self.dc_target.EndDraw(None, None) }
    }

    /// Obtain a `Canvas` bound to this surface's Direct2D render target (call between `begin_draw` / `end_draw`).
    pub fn canvas<'a>(&'a self, engine: &'a D2dEngine) -> Canvas<'a> {
        Canvas::with_caches(
            &self.dc_target,
            &engine.factory,
            &engine.dwrite,
            self.solid_brush.as_ref(),
            engine.round_stroke.as_ref(),
            engine.custom_fonts.as_ref(),
            Some(&engine.text_formats),
            Some(&self.bitmap_cache),
            Some(&self.radial_cache),
            Some(&self.clip_layer),
        )
    }

    /// Convenience scoped draw helper: calls `BeginDraw`, runs `f(canvas)`, and calls `EndDraw`.
    pub fn draw<F>(&self, engine: &D2dEngine, f: F) -> windows::core::Result<()>
    where
        F: FnOnce(&Canvas<'_>),
    {
        self.begin_draw();
        let canvas = self.canvas(engine);
        f(&canvas);
        self.end_draw()
    }

    /// Present the offscreen premultiplied BGRA surface onto `hwnd` at `(screen_x, screen_y)` with full opacity.
    pub fn present(&self, hwnd: HWND, screen_x: i32, screen_y: i32) -> windows::core::Result<()> {
        self.present_with_alpha(hwnd, screen_x, screen_y, 255)
    }

    /// Present the offscreen premultiplied BGRA surface with an additional global opacity byte (`0..=255`).
    pub fn present_with_alpha(
        &self,
        hwnd: HWND,
        screen_x: i32,
        screen_y: i32,
        alpha: u8,
    ) -> windows::core::Result<()> {
        self.present_subrect(hwnd, screen_x, screen_y, self.width, self.height, alpha)
    }

    /// Present a `(w, h)` sub-rectangle from the top-left of the backing DIB onto `hwnd`.
    pub fn present_subrect(
        &self,
        hwnd: HWND,
        screen_x: i32,
        screen_y: i32,
        w: u32,
        h: u32,
        alpha: u8,
    ) -> windows::core::Result<()> {
        if hwnd.0.is_null() {
            return Ok(());
        }
        let pw = w.max(1).min(self.alloc_width);
        let ph = h.max(1).min(self.alloc_height);
        let dst_pt = POINT {
            x: screen_x,
            y: screen_y,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let size = SIZE {
            cx: pw as i32,
            cy: ph as i32,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let screen_dc = GetDC(HWND::default());
            let res = UpdateLayeredWindow(
                hwnd,
                screen_dc,
                Some(&dst_pt),
                Some(&size),
                self.mem_dc,
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            ReleaseDC(HWND::default(), screen_dc);
            res
        }
    }
}

impl Drop for LayeredSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.0.is_null() {
                if !self.old_obj.0.is_null() {
                    SelectObject(self.mem_dc, self.old_obj);
                }
                if !self.bitmap.0.is_null() {
                    let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
                    self.bitmap = HBITMAP::default();
                }
                let _ = DeleteDC(self.mem_dc);
                self.mem_dc = HDC::default();
            }
            self.bits = ptr::null_mut();
        }
    }
}

/// Hardware-accelerated `ID2D1HwndRenderTarget` surface for standard Win32 windows (e.g. Settings).
pub struct HwndD2dSurface {
    hwnd: HWND,
    target: ID2D1HwndRenderTarget,
    solid_brush: Option<ID2D1SolidColorBrush>,
    bitmap_cache: RefCell<HashMap<u64, ID2D1Bitmap>>,
    radial_cache: RefCell<HashMap<u64, ID2D1RadialGradientBrush>>,
    width: u32,
    height: u32,
}

impl HwndD2dSurface {
    pub fn new(
        engine: &D2dEngine,
        hwnd: HWND,
        width: u32,
        height: u32,
    ) -> windows::core::Result<Self> {
        let width = width.max(1);
        let height = height.max(1);
        let target = create_hwnd_rt(&engine.factory, hwnd, width, height)?;
        let solid_brush = unsafe { create_solid_brush(&target, Rgba::WHITE).ok() };
        Ok(Self {
            hwnd,
            target,
            solid_brush,
            bitmap_cache: RefCell::new(HashMap::new()),
            radial_cache: RefCell::new(HashMap::new()),
            width,
            height,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn resize(&mut self, width: u32, height: u32) -> windows::core::Result<()> {
        let width = width.max(1);
        let height = height.max(1);
        if self.width == width && self.height == height {
            return Ok(());
        }
        unsafe {
            self.target.Resize(&D2D_SIZE_U { width, height })?;
        }
        self.width = width;
        self.height = height;
        Ok(())
    }

    pub fn recreate(&mut self, engine: &D2dEngine) -> windows::core::Result<()> {
        self.bitmap_cache.borrow_mut().clear();
        self.radial_cache.borrow_mut().clear();
        self.target = create_hwnd_rt(&engine.factory, self.hwnd, self.width, self.height)?;
        self.solid_brush = unsafe { create_solid_brush(&self.target, Rgba::WHITE).ok() };
        Ok(())
    }

    pub fn begin_draw(&self) {
        unsafe {
            self.target.BeginDraw();
        }
    }

    pub fn end_draw(&self) -> windows::core::Result<()> {
        unsafe { self.target.EndDraw(None, None) }
    }

    pub fn canvas<'a>(&'a self, engine: &'a D2dEngine) -> Canvas<'a> {
        Canvas::with_caches(
            &self.target,
            &engine.factory,
            &engine.dwrite,
            self.solid_brush.as_ref(),
            engine.round_stroke.as_ref(),
            engine.custom_fonts.as_ref(),
            Some(&engine.text_formats),
            Some(&self.bitmap_cache),
            Some(&self.radial_cache),
            None,
        )
    }

    /// Scoped draw helper that automatically recovers from `D2DERR_RECREATE_TARGET`.
    pub fn draw<F>(&mut self, engine: &D2dEngine, mut f: F) -> windows::core::Result<()>
    where
        F: FnMut(&Canvas<'_>),
    {
        self.begin_draw();
        {
            let canvas = self.canvas(engine);
            f(&canvas);
        }
        match self.end_draw() {
            Ok(()) => Ok(()),
            Err(e) if e.code() == D2DERR_RECREATE_TARGET => {
                self.recreate(engine)?;
                self.begin_draw();
                {
                    let canvas = self.canvas(engine);
                    f(&canvas);
                }
                self.end_draw()
            }
            Err(e) => Err(e),
        }
    }
}

fn create_hwnd_rt(
    factory: &ID2D1Factory,
    hwnd: HWND,
    width: u32,
    height: u32,
) -> windows::core::Result<ID2D1HwndRenderTarget> {
    let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
        dpiX: 96.0,
        dpiY: 96.0,
        ..Default::default()
    };
    let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
        hwnd,
        pixelSize: D2D_SIZE_U { width, height },
        presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    };
    unsafe {
        let rt = factory.CreateHwndRenderTarget(&rt_props, &hwnd_props)?;
        rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
        Ok(rt)
    }
}

unsafe fn create_topdown_dib(
    mem_dc: HDC,
    width: u32,
    height: u32,
) -> windows::core::Result<(HBITMAP, *mut u8)> {
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width as i32,
        // Negative height creates a top-down DIB matching Direct2D's top-left origin.
        biHeight: -(height as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let mut bits: *mut c_void = ptr::null_mut();
    let bmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
    if bmp.0.is_null() || bits.is_null() {
        return Err(windows::core::Error::from_win32());
    }
    Ok((bmp, bits as *mut u8))
}

/// ABI-exact layout matching Direct2D's `D2D1_BRUSH_PROPERTIES` (`opacity` + `D2D1_MATRIX_3X2_F`).
/// Calling the standardized `ID2D1RenderTarget` COM vtable slots (7, 8, 10) avoids requiring the
/// optional `Foundation_Numerics` Cargo feature while maintaining 100% binary compatibility.
#[repr(C)]
#[derive(Clone, Copy)]
struct RawBrushProperties {
    opacity: f32,
    m11: f32,
    m12: f32,
    m21: f32,
    m22: f32,
    m31: f32,
    m32: f32,
}

unsafe fn rt_vtable_fn(rt: &ID2D1RenderTarget, slot: usize) -> *const c_void {
    let raw = rt.as_raw();
    let vtable = *(raw as *const *const *const c_void);
    *vtable.add(slot)
}

unsafe fn create_solid_brush(
    rt: &ID2D1RenderTarget,
    color: Rgba,
) -> windows::core::Result<ID2D1SolidColorBrush> {
    type FnCreateSolidColorBrush = unsafe extern "system" fn(
        this: *mut c_void,
        color: *const D2D1_COLOR_F,
        brush_props: *const RawBrushProperties,
        out_brush: *mut *mut c_void,
    ) -> HRESULT;

    // ID2D1RenderTarget slot 8: CreateSolidColorBrush
    let func: FnCreateSolidColorBrush = std::mem::transmute(rt_vtable_fn(rt, 8));
    let c = color.to_d2d();
    let mut out: *mut c_void = ptr::null_mut();
    let hr = func(rt.as_raw(), &c, ptr::null(), &mut out);
    hr.ok()?;
    if out.is_null() {
        return Err(windows::core::Error::from(HRESULT(-2147467261))); // E_POINTER
    }
    Ok(ID2D1SolidColorBrush::from_raw(out))
}

unsafe fn create_linear_gradient_brush(
    rt: &ID2D1RenderTarget,
    lin_props: &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    stops: &ID2D1GradientStopCollection,
) -> windows::core::Result<ID2D1LinearGradientBrush> {
    type FnCreateLinearGradientBrush = unsafe extern "system" fn(
        this: *mut c_void,
        lin_props: *const D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
        brush_props: *const RawBrushProperties,
        stops: *mut c_void,
        out_brush: *mut *mut c_void,
    ) -> HRESULT;

    // ID2D1RenderTarget slot 10: CreateLinearGradientBrush
    let func: FnCreateLinearGradientBrush = std::mem::transmute(rt_vtable_fn(rt, 10));
    let mut out: *mut c_void = ptr::null_mut();
    let hr = func(rt.as_raw(), lin_props, ptr::null(), stops.as_raw(), &mut out);
    hr.ok()?;
    if out.is_null() {
        return Err(windows::core::Error::from(HRESULT(-2147467261)));
    }
    Ok(ID2D1LinearGradientBrush::from_raw(out))
}

unsafe fn create_radial_gradient_brush(
    rt: &ID2D1RenderTarget,
    rad_props: &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    stops: &ID2D1GradientStopCollection,
) -> windows::core::Result<ID2D1RadialGradientBrush> {
    type FnCreateRadialGradientBrush = unsafe extern "system" fn(
        this: *mut c_void,
        rad_props: *const D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
        brush_props: *const RawBrushProperties,
        stops: *mut c_void,
        out_brush: *mut *mut c_void,
    ) -> HRESULT;

    // ID2D1RenderTarget slot 11: CreateRadialGradientBrush
    let func: FnCreateRadialGradientBrush = std::mem::transmute(rt_vtable_fn(rt, 11));
    let mut out: *mut c_void = ptr::null_mut();
    let hr = func(rt.as_raw(), rad_props, ptr::null(), stops.as_raw(), &mut out);
    hr.ok()?;
    if out.is_null() {
        return Err(windows::core::Error::from(HRESULT(-2147467261)));
    }
    Ok(ID2D1RadialGradientBrush::from_raw(out))
}

unsafe fn create_bitmap_brush(
    rt: &ID2D1RenderTarget,
    bitmap: &ID2D1Bitmap,
    bmp_props: &D2D1_BITMAP_BRUSH_PROPERTIES,
    brush_props: &RawBrushProperties,
) -> windows::core::Result<ID2D1BitmapBrush> {
    type FnCreateBitmapBrush = unsafe extern "system" fn(
        this: *mut c_void,
        bitmap: *mut c_void,
        bmp_props: *const D2D1_BITMAP_BRUSH_PROPERTIES,
        brush_props: *const RawBrushProperties,
        out_brush: *mut *mut c_void,
    ) -> HRESULT;

    // ID2D1RenderTarget slot 7: CreateBitmapBrush
    let func: FnCreateBitmapBrush = std::mem::transmute(rt_vtable_fn(rt, 7));
    let mut out: *mut c_void = ptr::null_mut();
    let hr = func(
        rt.as_raw(),
        bitmap.as_raw(),
        bmp_props,
        brush_props,
        &mut out,
    );
    hr.ok()?;
    if out.is_null() {
        return Err(windows::core::Error::from(HRESULT(-2147467261)));
    }
    Ok(ID2D1BitmapBrush::from_raw(out))
}

/// Ergonomic Direct2D + DirectWrite immediate-mode drawing helper.
pub struct Canvas<'a> {
    rt: &'a ID2D1RenderTarget,
    factory: &'a ID2D1Factory,
    dwrite: &'a IDWriteFactory,
    solid_brush: Option<&'a ID2D1SolidColorBrush>,
    round_stroke: Option<&'a ID2D1StrokeStyle>,
    custom_fonts: Option<&'a IDWriteFontCollection>,
    text_formats: Option<&'a RefCell<HashMap<TextFormatKey, IDWriteTextFormat>>>,
    bitmap_cache: Option<&'a RefCell<HashMap<u64, ID2D1Bitmap>>>,
    radial_cache: Option<&'a RefCell<HashMap<u64, ID2D1RadialGradientBrush>>>,
    clip_layer: Option<&'a RefCell<Option<ID2D1Layer>>>,
    alpha_mul: Cell<f32>,
}

impl<'a> Canvas<'a> {
    pub fn new(
        rt: &'a ID2D1RenderTarget,
        factory: &'a ID2D1Factory,
        dwrite: &'a IDWriteFactory,
    ) -> Self {
        Self {
            rt,
            factory,
            dwrite,
            solid_brush: None,
            round_stroke: None,
            custom_fonts: None,
            text_formats: None,
            bitmap_cache: None,
            radial_cache: None,
            clip_layer: None,
            alpha_mul: Cell::new(1.0),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn with_caches(
        rt: &'a ID2D1RenderTarget,
        factory: &'a ID2D1Factory,
        dwrite: &'a IDWriteFactory,
        solid_brush: Option<&'a ID2D1SolidColorBrush>,
        round_stroke: Option<&'a ID2D1StrokeStyle>,
        custom_fonts: Option<&'a IDWriteFontCollection>,
        text_formats: Option<&'a RefCell<HashMap<TextFormatKey, IDWriteTextFormat>>>,
        bitmap_cache: Option<&'a RefCell<HashMap<u64, ID2D1Bitmap>>>,
        radial_cache: Option<&'a RefCell<HashMap<u64, ID2D1RadialGradientBrush>>>,
        clip_layer: Option<&'a RefCell<Option<ID2D1Layer>>>,
    ) -> Self {
        Self {
            rt,
            factory,
            dwrite,
            solid_brush,
            round_stroke,
            custom_fonts,
            text_formats,
            bitmap_cache,
            radial_cache,
            clip_layer,
            alpha_mul: Cell::new(1.0),
        }
    }

    /// Set a global alpha multiplier (`0.0..=1.0`) applied to all subsequent solid fills,
    /// strokes, text, radial glows, and bitmaps on this `Canvas`.
    pub fn set_alpha_mul(&self, a: f32) {
        self.alpha_mul.set(a.clamp(0.0, 1.0));
    }

    pub fn alpha_mul(&self) -> f32 {
        self.alpha_mul.get()
    }

    pub fn render_target(&self) -> &'a ID2D1RenderTarget {
        self.rt
    }

    pub fn factory(&self) -> &'a ID2D1Factory {
        self.factory
    }

    pub fn round_stroke(&self) -> Option<&'a ID2D1StrokeStyle> {
        self.round_stroke
    }

    #[inline]
    fn solid_brush(&self, mut color: Rgba) -> Option<ID2D1SolidColorBrush> {
        color.a *= self.alpha_mul.get();
        if let Some(brush) = self.solid_brush {
            unsafe {
                brush.SetColor(&color.to_d2d());
            }
            Some(brush.clone())
        } else {
            unsafe { create_solid_brush(self.rt, color).ok() }
        }
    }

    pub fn clear(&self, color: Rgba) {
        let c: D2D1_COLOR_F = color.to_d2d();
        unsafe {
            self.rt.Clear(Some(&c));
        }
    }

    pub fn fill_rounded_rect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rx: f32,
        ry: f32,
        color: Rgba,
    ) {
        if w <= 0.0 || h <= 0.0 || color.a <= 0.001 {
            return;
        }
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: rx.max(0.0).min(w * 0.5),
            radiusY: ry.max(0.0).min(h * 0.5),
        };
        unsafe {
            if let Some(brush) = self.solid_brush(color) {
                self.rt.FillRoundedRectangle(&rr, &brush);
            }
        }
    }

    pub fn stroke_rounded_rect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rx: f32,
        ry: f32,
        stroke_w: f32,
        color: Rgba,
    ) {
        if w <= 0.0 || h <= 0.0 || stroke_w <= 0.0 || color.a <= 0.001 {
            return;
        }
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: rx.max(0.0).min(w * 0.5),
            radiusY: ry.max(0.0).min(h * 0.5),
        };
        unsafe {
            if let Some(brush) = self.solid_brush(color) {
                self.rt.DrawRoundedRectangle(&rr, &brush, stroke_w, None);
            }
        }
    }

    pub fn fill_rect(&self, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
        if w <= 0.0 || h <= 0.0 || color.a <= 0.001 {
            return;
        }
        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        unsafe {
            if let Some(brush) = self.solid_brush(color) {
                self.rt.FillRectangle(&rect, &brush);
            }
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, r: f32, color: Rgba) {
        if r <= 0.0 || color.a <= 0.001 {
            return;
        }
        let ellipse = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            if let Some(brush) = self.solid_brush(color) {
                self.rt.FillEllipse(&ellipse, &brush);
            }
        }
    }

    pub fn stroke_circle(&self, cx: f32, cy: f32, r: f32, stroke_w: f32, color: Rgba) {
        if r <= 0.0 || stroke_w <= 0.0 || color.a <= 0.001 {
            return;
        }
        let ellipse = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            if let Some(brush) = self.solid_brush(color) {
                self.rt.DrawEllipse(&ellipse, &brush, stroke_w, None);
            }
        }
    }

    pub fn draw_line(&self, x1: f32, y1: f32, x2: f32, y2: f32, stroke_w: f32, color: Rgba) {
        if stroke_w <= 0.0 || color.a <= 0.001 {
            return;
        }
        unsafe {
            if let Some(brush) = self.solid_brush(color) {
                self.rt.DrawLine(
                    D2D_POINT_2F { x: x1, y: y1 },
                    D2D_POINT_2F { x: x2, y: y2 },
                    &brush,
                    stroke_w,
                    self.round_stroke,
                );
            }
        }
    }

    /// Fill an elliptical radial gradient glow centered at `(cx, cy)` with radii `(rx, ry)`.
    pub fn fill_radial_glow(
        &self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        mut center_color: Rgba,
        mut edge_color: Rgba,
    ) {
        let alpha = self.alpha_mul.get();
        center_color.a *= alpha;
        edge_color.a *= alpha;
        if rx <= 0.0 || ry <= 0.0 || (center_color.a <= 0.001 && edge_color.a <= 0.001) {
            return;
        }
        let ellipse = D2D1_ELLIPSE {
            point: D2D_POINT_2F { x: cx, y: cy },
            radiusX: rx,
            radiusY: ry,
        };
        let key = hash_radial_key(center_color, edge_color);
        let cached = self
            .radial_cache
            .and_then(|c| c.borrow().get(&key).cloned());
        unsafe {
            let brush = if let Some(brush) = cached {
                brush.SetCenter(D2D_POINT_2F { x: cx, y: cy });
                brush.SetRadiusX(rx);
                brush.SetRadiusY(ry);
                brush
            } else {
                let stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: center_color.to_d2d(),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: edge_color.to_d2d(),
                    },
                ];
                let rad_props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: D2D_POINT_2F { x: cx, y: cy },
                    gradientOriginOffset: D2D_POINT_2F { x: 0.0, y: 0.0 },
                    radiusX: rx,
                    radiusY: ry,
                };
                let Ok(stop_col) = self.rt.CreateGradientStopCollection(
                    &stops,
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                ) else {
                    return;
                };
                let Ok(brush) = create_radial_gradient_brush(self.rt, &rad_props, &stop_col) else {
                    return;
                };
                if let Some(cache) = self.radial_cache {
                    let mut map = cache.borrow_mut();
                    if map.len() >= 64 {
                        map.clear();
                    }
                    map.insert(key, brush.clone());
                }
                brush
            };
            self.rt.FillEllipse(&ellipse, &brush);
        }
    }

    /// Stroke a polyline (or closed polygon) with anti-aliased round caps and joins.
    pub fn stroke_polyline(
        &self,
        points: &[(f32, f32)],
        stroke_w: f32,
        color: Rgba,
        closed: bool,
    ) {
        if points.len() < 2 || stroke_w <= 0.0 || color.a <= 0.001 {
            return;
        }
        unsafe {
            let Ok(geom) = self.factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geom.Open() else {
                return;
            };
            sink.BeginFigure(
                D2D_POINT_2F {
                    x: points[0].0,
                    y: points[0].1,
                },
                D2D1_FIGURE_BEGIN_HOLLOW,
            );
            for &(px, py) in &points[1..] {
                sink.AddLine(D2D_POINT_2F { x: px, y: py });
            }
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            if sink.Close().is_err() {
                return;
            }
            if let Some(brush) = self.solid_brush(color) {
                self.rt
                    .DrawGeometry(&geom, &brush, stroke_w, self.round_stroke);
            }
        }
    }

    /// Fill a closed polygon defined by `points`.
    pub fn fill_polygon(&self, points: &[(f32, f32)], color: Rgba) {
        if points.len() < 3 || color.a <= 0.001 {
            return;
        }
        unsafe {
            let Ok(geom) = self.factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geom.Open() else {
                return;
            };
            sink.BeginFigure(
                D2D_POINT_2F {
                    x: points[0].0,
                    y: points[0].1,
                },
                D2D1_FIGURE_BEGIN_FILLED,
            );
            for &(px, py) in &points[1..] {
                sink.AddLine(D2D_POINT_2F { x: px, y: py });
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_err() {
                return;
            }
            if let Some(brush) = self.solid_brush(color) {
                self.rt.FillGeometry(&geom, &brush, None);
            }
        }
    }

    /// Draw a pill-shaped bar whose corner radius is `min(w, h) * 0.5`.
    pub fn draw_rounded_bar(&self, x: f32, y: f32, w: f32, h: f32, color: Rgba) {
        if w <= 0.0 || h <= 0.0 || color.a <= 0.001 {
            return;
        }
        let r = w.min(h) * 0.5;
        self.fill_rounded_rect(x, y, w, h, r, r, color);
    }

    /// Draw NotchPixel's signature dot-waveform media scrubber across `(x, y, w, h)`.
    /// `samples` are normalized `0.0..=1.0` amplitudes; `progress` is `0.0..=1.0`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_dot_waveform_scrubber(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        progress: f32,
        samples: &[f32],
        active_color: Rgba,
        inactive_color: Rgba,
    ) {
        if w <= 2.0 || h <= 2.0 || samples.is_empty() {
            return;
        }
        let progress = progress.clamp(0.0, 1.0);
        let n = samples.len();
        let slot_w = w / n as f32;
        let bar_w = (slot_w * 0.46).clamp(1.6, 2.8);
        for (i, &amp) in samples.iter().enumerate() {
            let t = (i as f32 + 0.5) / n as f32;
            let bar_h = (amp.clamp(0.08, 1.0) * h).max(bar_w);
            let bar_x = x + i as f32 * slot_w + (slot_w - bar_w) * 0.5;
            let bar_y = y + (h - bar_h) * 0.5;
            let col = if t <= progress {
                active_color
            } else {
                inactive_color
            };
            self.draw_rounded_bar(bar_x, bar_y, bar_w, bar_h, col);
        }
    }

    /// Draw a crisp vector heart centered at `(cx, cy)` with width/height ~`size`.
    pub fn draw_heart(
        &self,
        cx: f32,
        cy: f32,
        size: f32,
        fill: Rgba,
        stroke: Option<(f32, Rgba)>,
    ) {
        if size <= 1.0 {
            return;
        }
        let s = size * 0.5;
        let pt = |nx: f32, ny: f32| D2D_POINT_2F {
            x: cx + nx * s,
            y: cy + ny * s,
        };
        unsafe {
            let Ok(geom) = self.factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geom.Open() else {
                return;
            };
            sink.BeginFigure(pt(0.0, 0.90), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(-1.05, 0.22),
                point2: pt(-1.12, -0.78),
                point3: pt(-0.48, -0.82),
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(-0.18, -0.84),
                point2: pt(-0.02, -0.58),
                point3: pt(0.0, -0.42),
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(0.02, -0.58),
                point2: pt(0.18, -0.84),
                point3: pt(0.48, -0.82),
            });
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: pt(1.12, -0.78),
                point2: pt(1.05, 0.22),
                point3: pt(0.0, 0.90),
            });
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_err() {
                return;
            }
            if fill.a > 0.001 {
                if let Some(brush) = self.solid_brush(fill) {
                    self.rt.FillGeometry(&geom, &brush, None);
                }
            }
            if let Some((sw, scol)) = stroke {
                if sw > 0.0 && scol.a > 0.001 {
                    if let Some(brush) = self.solid_brush(scol) {
                        self.rt.DrawGeometry(&geom, &brush, sw, self.round_stroke);
                    }
                }
            }
        }
    }

    /// Build a MacBook-style concave-shoulder cubic Bezier notch geometry anchored to `edge`.
    /// When `closed_fill` is `true`, includes the straight seam along `edge` and closes the figure
    /// (for fills and clips). When `closed_fill` is `false`, omits the `v = 0` seam and leaves the
    /// path open so border strokes draw only left/bottom/right edges (no line along `top: 0`).
    #[allow(clippy::too_many_arguments)]
    fn build_notch_path_ex(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        shoulder_r: f32,
        bottom_r: f32,
        edge: NotchEdge,
        closed_fill: bool,
    ) -> Option<ID2D1PathGeometry> {
        if w <= 2.0 || h <= 2.0 {
            return None;
        }
        // Circular arc Bezier kappa constant (~4/3 * tan(pi/8))
        const K: f32 = 0.552_284_8;

        let (span, depth) = match edge {
            NotchEdge::Top | NotchEdge::Bottom => (w, h),
            NotchEdge::Left | NotchEdge::Right => (h, w),
        };

        let sr = shoulder_r.max(0.0).min(span * 0.25).min(depth * 0.45);
        let inner_span = (span - 2.0 * sr).max(0.0);
        let br = bottom_r
            .max(0.0)
            .min(inner_span * 0.48)
            .min((depth - sr).max(0.0));

        let map_pt = |u: f32, v: f32| -> D2D_POINT_2F {
            match edge {
                NotchEdge::Top => D2D_POINT_2F { x: x + u, y: y + v },
                NotchEdge::Bottom => D2D_POINT_2F {
                    x: x + u,
                    y: y + h - v,
                },
                NotchEdge::Left => D2D_POINT_2F { x: x + v, y: y + u },
                NotchEdge::Right => D2D_POINT_2F {
                    x: x + w - v,
                    y: y + u,
                },
            }
        };

        unsafe {
            let geom = self.factory.CreatePathGeometry().ok()?;
            let sink = geom.Open().ok()?;

            if closed_fill {
                // Start at left anchor flare (0, 0) and draw flat seam along the screen edge to (span, 0)
                sink.BeginFigure(map_pt(0.0, 0.0), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(map_pt(span, 0.0));
            } else {
                // Start directly at right anchor flare (span, 0) so the v=0 top seam is never stroked
                sink.BeginFigure(map_pt(span, 0.0), D2D1_FIGURE_BEGIN_HOLLOW);
            }

            // Right concave shoulder curve from (span, 0) -> (span - sr, sr)
            if sr > 0.01 {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: map_pt(span - sr * K, 0.0),
                    point2: map_pt(span - sr, sr * (1.0 - K)),
                    point3: map_pt(span - sr, sr),
                });
            }

            // Right body edge down to outer corner
            sink.AddLine(map_pt(span - sr, depth - br));

            // Outer-right convex rounded corner
            if br > 0.01 {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: map_pt(span - sr, depth - br * (1.0 - K)),
                    point2: map_pt(span - sr - br * (1.0 - K), depth),
                    point3: map_pt(span - sr - br, depth),
                });
            }

            // Outer flat edge across bottom of notch
            sink.AddLine(map_pt(sr + br, depth));

            // Outer-left convex rounded corner
            if br > 0.01 {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: map_pt(sr + br * (1.0 - K), depth),
                    point2: map_pt(sr, depth - br * (1.0 - K)),
                    point3: map_pt(sr, depth - br),
                });
            }

            // Left body edge up to left concave shoulder
            sink.AddLine(map_pt(sr, sr));

            // Left concave shoulder flaring back out to (0, 0)
            if sr > 0.01 {
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: map_pt(sr, sr * (1.0 - K)),
                    point2: map_pt(sr * K, 0.0),
                    point3: map_pt(0.0, 0.0),
                });
            }

            sink.EndFigure(if closed_fill {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            sink.Close().ok()?;
            Some(geom)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_notch_path(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        shoulder_r: f32,
        bottom_r: f32,
        edge: NotchEdge,
    ) -> Option<ID2D1PathGeometry> {
        self.build_notch_path_ex(x, y, w, h, shoulder_r, bottom_r, edge, true)
    }

    /// Draw a silky MacBook-style concave-shoulder cubic Bezier notch silhouette anchored to `edge`.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_notch_path(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        shoulder_r: f32,
        bottom_r: f32,
        edge: NotchEdge,
        fill: Rgba,
        border: Option<(f32, Rgba)>,
    ) {
        unsafe {
            if fill.a > 0.001 {
                if let Some(fill_geom) =
                    self.build_notch_path_ex(x, y, w, h, shoulder_r, bottom_r, edge, true)
                {
                    if let Some(fill_brush) = self.solid_brush(fill) {
                        self.rt.FillGeometry(&fill_geom, &fill_brush, None);
                    }
                }
            }
            if let Some((stroke_w, border_col)) = border {
                if stroke_w > 0.0 && border_col.a > 0.001 {
                    if let Some(stroke_geom) =
                        self.build_notch_path_ex(x, y, w, h, shoulder_r, bottom_r, edge, false)
                    {
                        if let Some(stroke_brush) = self.solid_brush(border_col) {
                            self.rt
                                .DrawGeometry(&stroke_geom, &stroke_brush, stroke_w, None);
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_vertical_gradient_rounded_rect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        top_color: Rgba,
        bottom_color: Rgba,
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: top_color.to_d2d(),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: bottom_color.to_d2d(),
            },
        ];
        let lin_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: D2D_POINT_2F { x, y },
            endPoint: D2D_POINT_2F { x, y: y + h },
        };
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: r.max(0.0).min(w * 0.5),
            radiusY: r.max(0.0).min(h * 0.5),
        };
        unsafe {
            let Ok(stop_col) = self.rt.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) else {
                return;
            };
            if let Ok(brush) = create_linear_gradient_brush(self.rt, &lin_props, &stop_col) {
                self.rt.FillRoundedRectangle(&rr, &brush);
            }
        }
    }

    fn build_text_format(
        &self,
        font_family: &str,
        size: f32,
        bold: bool,
        align: TextAlign,
        wrapped: bool,
    ) -> Option<IDWriteTextFormat> {
        let clamped_size = size.max(6.0);
        let align_id = match align {
            TextAlign::Left => 0,
            TextAlign::Center => 1,
            TextAlign::Right => 2,
        };
        let key = TextFormatKey {
            family: font_family.to_string(),
            size_bits: clamped_size.to_bits(),
            bold,
            align: align_id,
            wrapped,
        };
        if let Some(cache) = self.text_formats {
            if let Some(cached) = cache.borrow().get(&key) {
                return Some(cached.clone());
            }
        }

        let family_w = HSTRING::from(font_family);
        let locale_w = HSTRING::from("en-us");
        let weight = if bold {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
        unsafe {
            let font_collection = self.custom_fonts.filter(|coll| {
                let mut idx = 0u32;
                let mut exists = windows::Win32::Foundation::BOOL(0);
                coll.FindFamilyName(&family_w, &mut idx, &mut exists).is_ok() && exists.as_bool()
            });
            let fmt = self
                .dwrite
                .CreateTextFormat(
                    &family_w,
                    font_collection,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    clamped_size,
                    &locale_w,
                )
                .ok()?;

            let h_align = match align {
                TextAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                TextAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            };
            let _ = fmt.SetTextAlignment(h_align);

            if wrapped {
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            } else {
                let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                if let Ok(ellipsis) = self.dwrite.CreateEllipsisTrimmingSign(&fmt) {
                    let trimming = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        delimiter: 0,
                        delimiterCount: 0,
                    };
                    let _ = fmt.SetTrimming(&trimming, &ellipsis);
                }
            }

            if let Some(cache) = self.text_formats {
                let mut map = cache.borrow_mut();
                if map.len() >= 128 {
                    map.clear();
                }
                map.insert(key, fmt.clone());
            }

            Some(fmt)
        }
    }

    /// Draw single-line text centered vertically in `(x, y, w, h)` with clean ellipsis trimming.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        font_family: &str,
        size: f32,
        bold: bool,
        color: Rgba,
        align: TextAlign,
    ) {
        if text.is_empty() || w <= 0.0 || h <= 0.0 || color.a <= 0.001 {
            return;
        }
        let Some(fmt) = self.build_text_format(font_family, size, bold, align, false) else {
            return;
        };
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        unsafe {
            if let Some(brush) = self.solid_brush(color) {
                self.rt.DrawText(
                    &utf16,
                    &fmt,
                    &rect,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    /// Draw multi-line word-wrapped text clipped to `(x, y, w, h)`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_wrapped(
        &self,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        font_family: &str,
        size: f32,
        bold: bool,
        color: Rgba,
    ) {
        if text.is_empty() || w <= 0.0 || h <= 0.0 || color.a <= 0.001 {
            return;
        }
        let Some(fmt) = self.build_text_format(font_family, size, bold, TextAlign::Left, true)
        else {
            return;
        };
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        unsafe {
            if let Some(brush) = self.solid_brush(color) {
                self.rt.DrawText(
                    &utf16,
                    &fmt,
                    &rect,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    /// Measure the rendered `(width, height)` of `text` within `(max_w, max_h)`.
    pub fn measure_text(
        &self,
        text: &str,
        font_family: &str,
        size: f32,
        bold: bool,
        max_w: f32,
        max_h: f32,
    ) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, 0.0);
        }
        let key = measure_key(text, font_family, size, bold, false, max_w, max_h);
        if let Some(hit) = measure_cache_get(key) {
            return hit;
        }
        let Some(fmt) = self.build_text_format(font_family, size, bold, TextAlign::Left, false)
        else {
            return (0.0, 0.0);
        };
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let result = unsafe {
            let Ok(layout) = self
                .dwrite
                .CreateTextLayout(&utf16, &fmt, max_w.max(1.0), max_h.max(1.0))
            else {
                return (0.0, 0.0);
            };
            let mut metrics = Default::default();
            if layout.GetMetrics(&mut metrics).is_ok() {
                (metrics.width, metrics.height)
            } else {
                (0.0, 0.0)
            }
        };
        measure_cache_put(key, result);
        result
    }

    /// Measure the word-wrapped height of `text` at a given width (used to size
    /// auto-height info banners without leaving empty space).
    pub fn measure_text_wrapped(
        &self,
        text: &str,
        font_family: &str,
        size: f32,
        bold: bool,
        max_w: f32,
    ) -> (f32, f32) {
        if text.is_empty() {
            return (0.0, 0.0);
        }
        let key = measure_key(text, font_family, size, bold, true, max_w, 10_000.0);
        if let Some(hit) = measure_cache_get(key) {
            return hit;
        }
        let Some(fmt) = self.build_text_format(font_family, size, bold, TextAlign::Left, true)
        else {
            return (0.0, 0.0);
        };
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let result = unsafe {
            let Ok(layout) =
                self.dwrite
                    .CreateTextLayout(&utf16, &fmt, max_w.max(1.0), 10_000.0)
            else {
                return (0.0, 0.0);
            };
            let mut metrics = Default::default();
            if layout.GetMetrics(&mut metrics).is_ok() {
                (metrics.width, metrics.height)
            } else {
                (0.0, 0.0)
            }
        };
        measure_cache_put(key, result);
        result
    }

    /// Draw a straight-alpha RGBA8 bitmap into `(dst_x, dst_y, dst_w, dst_h)`, converting to
    /// premultiplied BGRA and applying anti-aliased rounded corners when `corner_radius > 0.5`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_rgba_bitmap(
        &self,
        rgba: &[u8],
        img_w: u32,
        img_h: u32,
        dst_x: f32,
        dst_y: f32,
        dst_w: f32,
        dst_h: f32,
        corner_radius: f32,
    ) {
        let alpha = self.alpha_mul.get();
        if alpha <= 0.001 || img_w == 0 || img_h == 0 || dst_w <= 0.0 || dst_h <= 0.0 {
            return;
        }
        let Some(expected) = (img_w as usize)
            .checked_mul(img_h as usize)
            .and_then(|n| n.checked_mul(4))
        else {
            return;
        };
        if rgba.len() < expected {
            return;
        }

        let key = hash_rgba_bitmap_key(rgba, expected, img_w, img_h);
        let cached = self
            .bitmap_cache
            .and_then(|c| c.borrow().get(&key).cloned());

        unsafe {
            let bitmap = if let Some(bmp) = cached {
                bmp
            } else {
                // Convert straight RGBA -> premultiplied BGRA
                let mut pbgra = vec![0u8; expected];
                for (src, dst) in rgba[..expected]
                    .chunks_exact(4)
                    .zip(pbgra.chunks_exact_mut(4))
                {
                    let a = src[3] as u32;
                    dst[0] = ((src[2] as u32 * a + 127) / 255) as u8; // B
                    dst[1] = ((src[1] as u32 * a + 127) / 255) as u8; // G
                    dst[2] = ((src[0] as u32 * a + 127) / 255) as u8; // R
                    dst[3] = src[3]; // A
                }

                let bmp_props = D2D1_BITMAP_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                };

                let Ok(bmp) = self.rt.CreateBitmap(
                    D2D_SIZE_U {
                        width: img_w,
                        height: img_h,
                    },
                    Some(pbgra.as_ptr() as *const c_void),
                    img_w * 4,
                    &bmp_props,
                ) else {
                    return;
                };

                if let Some(cache) = self.bitmap_cache {
                    let mut map = cache.borrow_mut();
                    if map.len() >= 64 {
                        map.clear();
                    }
                    map.insert(key, bmp.clone());
                }
                bmp
            };

            if corner_radius > 0.5 {
                let bmp_brush_props = D2D1_BITMAP_BRUSH_PROPERTIES {
                    extendModeX: D2D1_EXTEND_MODE_CLAMP,
                    extendModeY: D2D1_EXTEND_MODE_CLAMP,
                    interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                };
                let brush_props = RawBrushProperties {
                    opacity: alpha,
                    m11: dst_w / img_w as f32,
                    m12: 0.0,
                    m21: 0.0,
                    m22: dst_h / img_h as f32,
                    m31: dst_x,
                    m32: dst_y,
                };
                if let Ok(brush) =
                    create_bitmap_brush(self.rt, &bitmap, &bmp_brush_props, &brush_props)
                {
                    let r = corner_radius.min(dst_w * 0.5).min(dst_h * 0.5);
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: dst_x,
                            top: dst_y,
                            right: dst_x + dst_w,
                            bottom: dst_y + dst_h,
                        },
                        radiusX: r,
                        radiusY: r,
                    };
                    self.rt.FillRoundedRectangle(&rr, &brush);
                }
            } else {
                let dst_rect = D2D_RECT_F {
                    left: dst_x,
                    top: dst_y,
                    right: dst_x + dst_w,
                    bottom: dst_y + dst_h,
                };
                self.rt.DrawBitmap(
                    &bitmap,
                    Some(&dst_rect),
                    alpha,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        }
    }

    pub fn push_clip(&self, x: f32, y: f32, w: f32, h: f32) {
        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w.max(0.0),
            bottom: y + h.max(0.0),
        };
        unsafe {
            self.rt
                .PushAxisAlignedClip(&rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
    }

    pub fn pop_clip(&self) {
        unsafe {
            self.rt.PopAxisAlignedClip();
        }
    }

    /// Push a leak-free Direct2D geometric mask layer clip onto the render target stack.
    fn push_geometry_clip(&self, x: f32, y: f32, w: f32, h: f32, geom: &ID2D1Geometry) -> bool {
        if w <= 0.0 || h <= 0.0 {
            return false;
        }
        unsafe {
            let layer: ID2D1Layer = if let Some(cache) = self.clip_layer {
                let mut slot = cache.borrow_mut();
                if let Some(existing) = slot.as_ref() {
                    existing.clone()
                } else {
                    let Ok(created) = self.rt.CreateLayer(None) else {
                        return false;
                    };
                    *slot = Some(created.clone());
                    created
                }
            } else {
                let Ok(created) = self.rt.CreateLayer(None) else {
                    return false;
                };
                created
            };
            let mut params = D2D1_LAYER_PARAMETERS {
                contentBounds: D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
                geometricMask: ManuallyDrop::new(Some(geom.clone())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2 {
                    M11: 1.0,
                    M12: 0.0,
                    M21: 0.0,
                    M22: 1.0,
                    M31: 0.0,
                    M32: 0.0,
                },
                opacity: 1.0,
                opacityBrush: ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            self.rt.PushLayer(&params, &layer);
            ManuallyDrop::drop(&mut params.geometricMask);
            true
        }
    }

    /// Push a geometric mask layer clip matching the concave-shoulder notch silhouette.
    #[allow(clippy::too_many_arguments)]
    pub fn push_notch_clip(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        shoulder_r: f32,
        bottom_r: f32,
        edge: NotchEdge,
    ) -> bool {
        let Some(path) = self.build_notch_path(x, y, w, h, shoulder_r, bottom_r, edge) else {
            return false;
        };
        let Ok(geom) = path.cast::<ID2D1Geometry>() else {
            return false;
        };
        self.push_geometry_clip(x, y, w, h, &geom)
    }

    /// Push a geometric mask layer clip matching a rounded rectangle silhouette.
    pub fn push_rounded_rect_clip(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        rx: f32,
        ry: f32,
    ) -> bool {
        if w <= 0.0 || h <= 0.0 {
            return false;
        }
        let rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: rx.max(0.0).min(w * 0.5),
            radiusY: ry.max(0.0).min(h * 0.5),
        };
        unsafe {
            let Ok(rr_geom) = self.factory.CreateRoundedRectangleGeometry(&rr) else {
                return false;
            };
            let Ok(geom) = rr_geom.cast::<ID2D1Geometry>() else {
                return false;
            };
            self.push_geometry_clip(x, y, w, h, &geom)
        }
    }

    /// Pop a previously pushed geometric mask layer clip.
    pub fn pop_layer_clip(&self) {
        unsafe {
            self.rt.PopLayer();
        }
    }
}

/// Fast sampled average of vibrant pixels from straight-alpha RGBA8 album art.
pub fn extract_dominant_color(rgba: &[u8]) -> Rgba {
    let pixel_count = rgba.len() / 4;
    if pixel_count == 0 {
        return Rgba::from_hex(0x6366F1);
    }
    let step = (pixel_count / 512).max(1);
    let mut sum_r = 0.0f32;
    let mut sum_g = 0.0f32;
    let mut sum_b = 0.0f32;
    let mut total_w = 0.0f32;

    for idx in (0..pixel_count).step_by(step) {
        let off = idx * 4;
        let r = rgba[off] as f32;
        let g = rgba[off + 1] as f32;
        let b = rgba[off + 2] as f32;
        let a = rgba[off + 3];
        if a < 64 {
            continue;
        }
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        if max_c < 24.0 {
            continue;
        }
        let sat = (max_c - min_c) / max_c.max(1.0);
        // Weight vibrant pixels strongly while still allowing monochrome covers to produce a clean tint.
        let weight = sat * sat * 4.0 + 0.04;
        sum_r += r * weight;
        sum_g += g * weight;
        sum_b += b * weight;
        total_w += weight;
    }

    if total_w <= 0.001 {
        return Rgba::from_hex(0x6366F1);
    }

    Rgba::new(
        (sum_r / (total_w * 255.0)).clamp(0.0, 1.0),
        (sum_g / (total_w * 255.0)).clamp(0.0, 1.0),
        (sum_b / (total_w * 255.0)).clamp(0.0, 1.0),
        1.0,
    )
}

/// Extract 4 quadrant-sampled vibrant colors from straight-alpha RGBA8 album art for
/// NotchPixel-style multi-color aurora background streaks.
pub fn extract_album_palette(w: u32, h: u32, rgba: &[u8]) -> [Rgba; 4] {
    let dom = extract_dominant_color(rgba);
    if w < 2 || h < 2 || rgba.len() < (w as usize) * (h as usize) * 4 {
        return [dom; 4];
    }

    let sample_quad = |x0: u32, x1: u32, y0: u32, y1: u32| -> Rgba {
        let step_x = ((x1 - x0) / 16).max(1);
        let step_y = ((y1 - y0) / 16).max(1);
        let mut sr = 0.0f32;
        let mut sg = 0.0f32;
        let mut sb = 0.0f32;
        let mut tw = 0.0f32;
        let mut y = y0;
        while y < y1 {
            let mut x = x0;
            while x < x1 {
                let off = ((y as usize) * (w as usize) + (x as usize)) * 4;
                if off + 3 < rgba.len() {
                    let r = rgba[off] as f32;
                    let g = rgba[off + 1] as f32;
                    let b = rgba[off + 2] as f32;
                    let a = rgba[off + 3];
                    if a >= 64 {
                        let max_c = r.max(g).max(b);
                        let min_c = r.min(g).min(b);
                        if max_c >= 22.0 {
                            let sat = (max_c - min_c) / max_c.max(1.0);
                            let weight = sat * sat * 5.0 + 0.06;
                            sr += r * weight;
                            sg += g * weight;
                            sb += b * weight;
                            tw += weight;
                        }
                    }
                }
                x += step_x;
            }
            y += step_y;
        }
        if tw <= 0.001 {
            return dom;
        }
        let mut col = Rgba::new(
            (sr / (tw * 255.0)).clamp(0.0, 1.0),
            (sg / (tw * 255.0)).clamp(0.0, 1.0),
            (sb / (tw * 255.0)).clamp(0.0, 1.0),
            1.0,
        );
        // Lift dark covers slightly so streaks stay softly visible over dark surfaces
        let peak = col.r.max(col.g).max(col.b);
        if peak > 0.02 && peak < 0.55 {
            let boost = 0.55 / peak;
            col.r = (col.r * boost).min(1.0);
            col.g = (col.g * boost).min(1.0);
            col.b = (col.b * boost).min(1.0);
        }
        col
    };

    let mx = w / 2;
    let my = h / 2;
    [
        sample_quad(0, mx, 0, my),
        sample_quad(mx, w, 0, my),
        sample_quad(0, mx, my, h),
        sample_quad(mx, w, my, h),
    ]
}

fn find_fonts_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("assets").join("fonts");
            if candidate.is_dir() {
                return Some(candidate);
            }
            // Handle running from target/debug or target/release
            if let Some(target_dir) = dir.parent().and_then(|p| p.parent()) {
                let candidate = target_dir.join("assets").join("fonts");
                if candidate.is_dir() {
                    return Some(candidate);
                }
            }
        }
    }
    let manifest_fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("fonts");
    if manifest_fonts.is_dir() {
        return Some(manifest_fonts);
    }
    let cwd_fonts = PathBuf::from("assets").join("fonts");
    if cwd_fonts.is_dir() {
        return Some(cwd_fonts);
    }
    None
}

/// Load all `.ttf`/`.otf` font files from `assets/fonts/` into a private DirectWrite
/// `IDWriteFontCollection` via `IDWriteFactory5` so bundled fonts resolve without OS installation.
pub fn load_custom_font_collection(dwrite: &IDWriteFactory) -> Option<IDWriteFontCollection> {
    let fonts_dir = find_fonts_dir()?;
    let entries = std::fs::read_dir(&fonts_dir).ok()?;
    unsafe {
        let factory5: IDWriteFactory5 = dwrite.cast().ok()?;
        let builder: IDWriteFontSetBuilder1 = factory5.CreateFontSetBuilder().ok()?;
        let mut loaded_any = false;
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !ext.eq_ignore_ascii_case("ttf") && !ext.eq_ignore_ascii_case("otf") {
                continue;
            }
            let wide = HSTRING::from(path.to_string_lossy().as_ref());
            if let Ok(font_file) = factory5.CreateFontFileReference(&wide, None) {
                if builder.AddFontFile(&font_file).is_ok() {
                    loaded_any = true;
                }
            }
        }
        if !loaded_any {
            return None;
        }
        let font_set = builder.CreateFontSet().ok()?;
        let coll1: IDWriteFontCollection1 =
            factory5.CreateFontCollectionFromFontSet(&font_set).ok()?;
        coll1.cast().ok()
    }
}

#[inline]
fn fnv1a_bytes(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[inline]
fn hash_rgba_bitmap_key(rgba: &[u8], expected: usize, img_w: u32, img_h: u32) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    h = fnv1a_bytes(h, &expected.to_le_bytes());
    h = fnv1a_bytes(h, &img_w.to_le_bytes());
    h = fnv1a_bytes(h, &img_h.to_le_bytes());
    let data = &rgba[..expected];
    // Sample up to 64 evenly distributed 4-byte pixels across the entire bitmap so cloned icon Vecs hit the GPU cache.
    let step = (data.len() / 256).max(1) * 4;
    let mut i = 0usize;
    while i + 4 <= data.len() {
        h = fnv1a_bytes(h, &data[i..i + 4]);
        i += step;
    }
    h
}

#[inline]
fn hash_radial_key(center: Rgba, edge: Rgba) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for v in [
        center.r.to_bits(),
        center.g.to_bits(),
        center.b.to_bits(),
        center.a.to_bits(),
        edge.r.to_bits(),
        edge.g.to_bits(),
        edge.b.to_bits(),
        edge.a.to_bits(),
    ] {
        h = fnv1a_bytes(h, &v.to_le_bytes());
    }
    h
}

// ---------------------------------------------------------------------------
// Text measurement cache. Lists (notifications, clipboard, start search) measure
// the same strings every frame; a DirectWrite layout per string per frame made
// long lists drop to ~20 fps. Results depend only on the inputs hashed below.
// ---------------------------------------------------------------------------

thread_local! {
    static MEASURE_CACHE: std::cell::RefCell<std::collections::HashMap<u64, (f32, f32)>> =
        std::cell::RefCell::new(std::collections::HashMap::with_capacity(512));
}

fn measure_key(
    text: &str,
    family: &str,
    size: f32,
    bold: bool,
    wrapped: bool,
    max_w: f32,
    max_h: f32,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    family.hash(&mut h);
    size.max(6.0).to_bits().hash(&mut h);
    bold.hash(&mut h);
    wrapped.hash(&mut h);
    max_w.max(1.0).to_bits().hash(&mut h);
    max_h.max(1.0).to_bits().hash(&mut h);
    h.finish()
}

fn measure_cache_get(key: u64) -> Option<(f32, f32)> {
    MEASURE_CACHE.with(|c| c.borrow().get(&key).copied())
}

fn measure_cache_put(key: u64, value: (f32, f32)) {
    MEASURE_CACHE.with(|c| {
        let mut map = c.borrow_mut();
        if map.len() >= 4096 {
            map.clear();
        }
        map.insert(key, value);
    });
}
