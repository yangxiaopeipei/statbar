mod button;
pub mod fonts;
pub mod icons;
pub mod meter;
pub mod popup;
mod section;
pub mod settings;
pub mod taskbar;
pub mod tray;

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::core::{Result, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
    D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_CUSTOM,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_LINE_JOIN_ROUND,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT, DWRITE_TEXT_ALIGNMENT,
    DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn service_label(url: &str) -> &str {
    let label = url.strip_prefix("https://").unwrap_or(url);
    let address = label.strip_prefix("http://").unwrap_or(label);
    if matches!(address.split_once('/'), Some((_, ""))) { label.trim_end_matches('/') } else { label }
}

// Keep both ends so different paths on the same host remain distinguishable.
fn compact_address(label: &str, fits: impl Fn(&str) -> bool) -> Option<String> {
    if fits(label) {
        return None;
    }
    let scheme = if label.starts_with("http://") { "http://" } else { "" };
    let address = &label[scheme.len()..];
    let cuts: Vec<_> = address.char_indices().map(|(i, _)| i).chain([address.len()]).collect();
    let mut low = 0;
    let mut high = cuts.len() - 1;
    let mut best = None;
    while low + 1 < high {
        let n = (low + high) / 2;
        let head = &address[..cuts[n.div_ceil(2)]];
        let tail = &address[cuts[cuts.len() - 1 - n / 2]..];
        let candidate = format!("{scheme}{head}…{tail}");
        if fits(&candidate) {
            low = n;
            best = Some(candidate);
        } else {
            high = n;
        }
    }
    best
}

pub struct Graphics {
    pub d2d: ID2D1Factory,
    pub dwrite: IDWriteFactory,
    pub ui_font_scale: f32,
    pub animations_enabled: bool,
    icon_font: &'static str,
    pub dc_target: ID2D1DCRenderTarget,
    pub dashed_stroke: ID2D1StrokeStyle,
    pub round_stroke: ID2D1StrokeStyle,
    medium_face: std::cell::RefCell<Option<(String, DWRITE_FONT_WEIGHT)>>,
}

impl Graphics {
    pub fn new() -> Result<Self> {
        let d2d: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };

        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: Default::default(),
        };
        let dc_target = unsafe { d2d.CreateDCRenderTarget(&props)? };
        unsafe {
            dc_target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }

        let dash_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE_CUSTOM,
            dashOffset: 0.0,
        };
        let dashed_stroke = unsafe { d2d.CreateStrokeStyle(&dash_props, Some(&[3.2f32, 2.4f32]))? };

        let round_props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_FLAT,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: Default::default(),
            dashOffset: 0.0,
        };
        let round_stroke = unsafe { d2d.CreateStrokeStyle(&round_props, None)? };

        let mut collection = None;
        let mut found = windows::Win32::Foundation::BOOL(0);
        unsafe {
            dwrite.GetSystemFontCollection(&mut collection, false)?;
            if let Some(fonts) = collection {
                fonts.FindFamilyName(windows::core::w!("Segoe Fluent Icons"), &mut 0, &mut found)?;
            }
        }
        Ok(Self {
            animations_enabled: crate::animations_enabled(),
            icon_font: if found.as_bool() { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" },
            d2d,
            dwrite,
            dc_target,
            dashed_stroke,
            round_stroke,
            medium_face: Default::default(),
            ui_font_scale: 1.0,
        })
    }

    pub fn brush(&self, color: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.dc_target.CreateSolidColorBrush(&color, None) }
    }

    fn contrast_panel(&self, rect: D2D_RECT_F, border: &str, fill: &str) {
        use crate::theme::hex_color;
        let (Ok(edge), Ok(face)) = (self.brush(hex_color(border)), self.brush(hex_color(fill))) else {
            return;
        };
        let inner = D2D_RECT_F {
            left: rect.left + 1.0,
            top: rect.top + 1.0,
            right: rect.right - 1.0,
            bottom: rect.bottom - 1.0,
        };
        unsafe {
            self.dc_target.FillRectangle(&rect, &edge);
            self.dc_target.FillRectangle(&inner, &face);
        }
    }

    pub fn draw_bgra_icon(&self, bgra: &[u8], w: u32, h: u32, rect: D2D_RECT_F) {
        if bgra.len() < (w * h * 4) as usize {
            return;
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        if let Ok(bmp) = unsafe {
            self.dc_target.CreateBitmap(
                D2D_SIZE_U { width: w, height: h },
                Some(bgra.as_ptr().cast()),
                w * 4,
                &props,
            )
        } {
            unsafe {
                self.dc_target.DrawBitmap(
                    &bmp,
                    Some(&rect),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        }
    }

    // Keep headings and numeric readouts inside their fixed-height layout boxes.
    pub fn ui_size(&self, size: f32, height: f32) -> f32 {
        (size * self.ui_font_scale).min(size.max(height * 0.8))
    }

    pub fn text_format(
        &self,
        family: Option<&str>,
        size_dip: f32,
        weight: DWRITE_FONT_WEIGHT,
        align: DWRITE_TEXT_ALIGNMENT,
        valign: DWRITE_PARAGRAPH_ALIGNMENT,
    ) -> Result<IDWriteTextFormat> {
        let name = family
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Segoe UI Variable Text");
        let name = if name == "Segoe Fluent Icons" { self.icon_font } else { name };
        let wide_name = to_wide(name);
        let locale = to_wide("zh-CN");
        let fmt = unsafe {
            self.dwrite.CreateTextFormat(
                PCWSTR(wide_name.as_ptr()),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size_dip.max(6.0),
                PCWSTR(locale.as_ptr()),
            )?
        };
        unsafe {
            fmt.SetTextAlignment(align)?;
            fmt.SetParagraphAlignment(valign)?;
            fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            if let Ok(ellipsis) = self.dwrite.CreateEllipsisTrimmingSign(&fmt) {
                let trim = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                let _ = fmt.SetTrimming(&trim, &ellipsis);
            }
        }
        Ok(fmt)
    }

    pub fn measure_text_width(&self, text: &str, fmt: &IDWriteTextFormat) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let Ok(layout) = (unsafe { self.dwrite.CreateTextLayout(&wide, fmt, 2000.0, 100.0) }) else {
            return text.chars().count() as f32 * 7.0;
        };
        let mut metrics = DWRITE_TEXT_METRICS::default();
        if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
            metrics.widthIncludingTrailingWhitespace.ceil()
        } else {
            text.chars().count() as f32 * 7.0
        }
    }

    pub fn strip_font_weight(strip_weight: i32) -> DWRITE_FONT_WEIGHT {
        match strip_weight {
            0 => DWRITE_FONT_WEIGHT_NORMAL,
            2 => DWRITE_FONT_WEIGHT_BOLD,
            _ => DWRITE_FONT_WEIGHT_SEMI_BOLD,
        }
    }

    /// Resolves the taskbar font weight against the actual faces installed for `family`.
    /// For "半粗" (`strip_weight == 1`), fonts like Source Han Sans SC / Noto Sans SC lack
    /// a 600 SemiBold face (DirectWrite tie-breaks 600 up to 700 Bold, making SemiBold and
    /// Bold indistinguishable), so we pick 500 Medium when 600 is absent and 500 exists.
    pub fn resolve_strip_weight(
        &self,
        family: Option<&str>,
        strip_weight: i32,
    ) -> DWRITE_FONT_WEIGHT {
        let base = Self::strip_font_weight(strip_weight);
        if strip_weight != 1 {
            return base;
        }
        let name = family
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Segoe UI Variable Text");
        if let Some((cached, weight)) = self.medium_face.borrow().as_ref() {
            if cached == name {
                return *weight;
            }
        }
        let mut collection: Option<IDWriteFontCollection> = None;
        if unsafe { self.dwrite.GetSystemFontCollection(&mut collection, false) }.is_err() {
            return base;
        }
        let Some(col) = collection else {
            return base;
        };
        let wide = to_wide(name);
        let mut idx = 0u32;
        let mut exists = windows::Win32::Foundation::BOOL(0);
        if unsafe { col.FindFamilyName(PCWSTR(wide.as_ptr()), &mut idx, &mut exists) }.is_err()
            || !exists.as_bool()
        {
            return base;
        }
        let Ok(fam) = (unsafe { col.GetFontFamily(idx) }) else {
            return base;
        };
        let mut has_600 = false;
        let mut has_500 = false;
        let cnt = unsafe { fam.GetFontCount() };
        for i in 0..cnt {
            if let Ok(f) = unsafe { fam.GetFont(i) } {
                let w = unsafe { f.GetWeight() }.0;
                if (580..=620).contains(&w) {
                    has_600 = true;
                } else if (480..=540).contains(&w) {
                    has_500 = true;
                }
            }
        }
        let weight = if !has_600 && has_500 { DWRITE_FONT_WEIGHT_MEDIUM } else { base };
        *self.medium_face.borrow_mut() = Some((name.to_owned(), weight));
        weight
    }

    pub fn draw_text(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        color: D2D1_COLOR_F,
    ) {
        if text.is_empty() || rect.right <= rect.left || rect.bottom <= rect.top {
            return;
        }
        let Ok(brush) = self.brush(color) else {
            return;
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            self.dc_target.DrawText(
                &wide,
                fmt,
                &rect,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
        }
    }

    fn tabular_layout(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        width: f32,
        height: f32,
    ) -> Result<IDWriteTextLayout> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let layout = unsafe { self.dwrite.CreateTextLayout(&wide, fmt, width, height) }?;
        if let Ok(typo) = unsafe { self.dwrite.CreateTypography() } {
            let feat = DWRITE_FONT_FEATURE {
                nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                parameter: 1,
            };
            unsafe {
                let _ = typo.AddFontFeature(feat);
                let _ = layout.SetTypography(
                    &typo,
                    DWRITE_TEXT_RANGE { startPosition: 0, length: wide.len() as u32 },
                );
            }
        }
        Ok(layout)
    }

    pub fn measure_tabular_width(&self, text: &str, fmt: &IDWriteTextFormat) -> f32 {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        if let Ok(layout) = self.tabular_layout(text, fmt, 2000.0, 100.0) {
            if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
                return metrics.widthIncludingTrailingWhitespace.ceil();
            }
        }
        self.measure_text_width(text, fmt)
    }

    /// Draws text with OpenType Tabular Figures (`tnum`) enabled so changing numeric metrics
    /// never jitter horizontally. Returns the width including tabular digit spacing.
    pub fn draw_text_tabular(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        rect: D2D_RECT_F,
        color: D2D1_COLOR_F,
    ) -> f32 {
        if text.is_empty() || rect.right <= rect.left || rect.bottom <= rect.top {
            return 0.0;
        }
        let Ok(brush) = self.brush(color) else {
            return 0.0;
        };
        let w = (rect.right - rect.left).max(1.0);
        let h = (rect.bottom - rect.top).max(1.0);
        if let Ok(layout) = self.tabular_layout(text, fmt, w, h) {
            unsafe {
                self.dc_target.DrawTextLayout(
                    D2D_POINT_2F {
                        x: rect.left,
                        y: rect.top,
                    },
                    &layout,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
            let mut metrics = DWRITE_TEXT_METRICS::default();
            return if unsafe { layout.GetMetrics(&mut metrics) }.is_ok() {
                metrics.widthIncludingTrailingWhitespace.ceil()
            } else {
                w
            };
        }
        self.draw_text(text, fmt, rect, color);
        w
    }

    /// Renders onto a 32-bit premultiplied BGRA DIB section and commits it via `UpdateLayeredWindow`.
    /// When `dst_pos` is `None`, the window's position is preserved (ideal for child HWNDs placed via `SetWindowPos`).
    pub fn paint_layered<F>(
        &self,
        hwnd: HWND,
        phys_w: i32,
        phys_h: i32,
        dpi: f32,
        dst_pos: Option<POINT>,
        draw_fn: F,
    ) -> Result<()>
    where
        F: FnOnce(&Graphics, f32, f32),
    {
        if phys_w <= 0 || phys_h <= 0 {
            return Ok(());
        }
        unsafe {
            let screen_dc = GetDC(HWND::default());
            let mem_dc = CreateCompatibleDC(screen_dc);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: phys_w,
                    biHeight: -phys_h, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let hbm: HBITMAP =
                CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old: HGDIOBJ = SelectObject(mem_dc, HGDIOBJ(hbm.0));

            let bind_rect = RECT {
                left: 0,
                top: 0,
                right: phys_w,
                bottom: phys_h,
            };
            let bind_res = self.dc_target.BindDC(mem_dc, &bind_rect);
            if bind_res.is_ok() {
                self.dc_target.SetDpi(dpi, dpi);
                self.dc_target.BeginDraw();
                self.dc_target.Clear(Some(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                }));
                let scale = (dpi / 96.0).max(1.0);
                draw_fn(self, phys_w as f32 / scale, phys_h as f32 / scale);
                let _ = self.dc_target.EndDraw(None, None);

                let size = SIZE {
                    cx: phys_w,
                    cy: phys_h,
                };
                let pt_src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    hwnd,
                    screen_dc,
                    dst_pos.as_ref().map(|p| p as *const POINT),
                    Some(&size),
                    mem_dc,
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
            }

            SelectObject(mem_dc, old);
            let _ = DeleteObject(HGDIOBJ(hbm.0));
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(HWND::default(), screen_dc);
        }
        Ok(())
    }

    /// Double-buffered Direct2D render onto a standard opaque HWND's PAINTSTRUCT HDC.
    pub fn paint_dc_buffered<F>(
        &self,
        dst_dc: HDC,
        phys_w: i32,
        phys_h: i32,
        dpi: f32,
        draw_fn: F,
    ) -> Result<()>
    where
        F: FnOnce(&Graphics, f32, f32),
    {
        if phys_w <= 0 || phys_h <= 0 {
            return Ok(());
        }
        unsafe {
            let mem_dc = CreateCompatibleDC(dst_dc);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: phys_w,
                    biHeight: -phys_h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let hbm: HBITMAP =
                CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old: HGDIOBJ = SelectObject(mem_dc, HGDIOBJ(hbm.0));
            let bind_rect = RECT {
                left: 0,
                top: 0,
                right: phys_w,
                bottom: phys_h,
            };
            if self.dc_target.BindDC(mem_dc, &bind_rect).is_ok() {
                self.dc_target.SetDpi(dpi, dpi);
                self.dc_target.BeginDraw();
                let scale = (dpi / 96.0).max(1.0);
                draw_fn(self, phys_w as f32 / scale, phys_h as f32 / scale);
                let _ = self.dc_target.EndDraw(None, None);
                let _ = BitBlt(dst_dc, 0, 0, phys_w, phys_h, mem_dc, 0, 0, SRCCOPY);
            }
            SelectObject(mem_dc, old);
            let _ = DeleteObject(HGDIOBJ(hbm.0));
            let _ = DeleteDC(mem_dc);
        }
        Ok(())
    }
}
