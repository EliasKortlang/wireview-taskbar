//! Drawing into a see-through bitmap with Direct2D and DirectWrite (the engine the Windows 11 clock
//! uses), then putting it on screen as a per-pixel transparent window.

use crate::model::Rgb;
use std::collections::HashMap;
use windows::core::{Result, HSTRING};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const TEXT_FONT: &str = "Segoe UI Variable Text";
pub const ICON_FONT: &str = "Segoe Fluent Icons";

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Align {
    Left,
    Center,
    #[allow(dead_code)]
    Right,
}

pub struct Canvas {
    write: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    size: (i32, i32),
    /// By family, weight, size, alignment and language (which picks the right glyphs for Chinese,
    /// Japanese and Korean).
    formats: HashMap<(String, i32, u32, Align, &'static str), IDWriteTextFormat>,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            self.release_bitmap();
            let _ = DeleteDC(self.dc);
        }
    }
}

pub fn color(c: Rgb, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.0 as f32 / 255.0, g: c.1 as f32 / 255.0, b: c.2 as f32 / 255.0, a: alpha }
}

impl Canvas {
    pub fn new() -> Result<Canvas> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                // On the CPU: a few small images a second need no graphics card, and loading its driver
                // would cost tens of megabytes and a dozen threads.
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let target = d2d.CreateDCRenderTarget(&props)?;
            // Grayscale like the clock: the taskbar is see-through, so colored ClearType edges would show.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let dc = CreateCompatibleDC(None);
            Ok(Canvas {
                write,
                target,
                dc,
                bitmap: HBITMAP::default(),
                old: HGDIOBJ::default(),
                bits: std::ptr::null_mut(),
                size: (0, 0),
                formats: HashMap::new(),
            })
        }
    }

    unsafe fn release_bitmap(&mut self) {
        if !self.bitmap.is_invalid() {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap);
            self.bitmap = HBITMAP::default();
        }
    }

    /// Starts a frame of `w` x `h` pixels, cleared to `background` (straight alpha).
    pub fn begin(&mut self, w: i32, h: i32, background: D2D1_COLOR_F) -> Result<()> {
        unsafe {
            if self.bitmap.is_invalid() || self.size != (w, h) {
                self.release_bitmap();
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w,
                        biHeight: -h,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits = std::ptr::null_mut();
                self.bitmap = CreateDIBSection(self.dc, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
                self.bits = bits as *mut u8;
                self.old = SelectObject(self.dc, self.bitmap);
                self.size = (w, h);
            }
            self.target.BindDC(self.dc, &RECT { left: 0, top: 0, right: w, bottom: h })?;
            self.target.BeginDraw();
            self.target.SetTransform(&Matrix3x2::identity());
            self.target.Clear(Some(&background));
        }
        Ok(())
    }

    /// Moves what is drawn next by (x, y); (0, 0) puts it back.
    pub fn translate(&self, x: f32, y: f32) {
        unsafe { self.target.SetTransform(&Matrix3x2::translation(x, y)) };
    }

    pub fn end(&mut self) -> Result<()> {
        unsafe { self.target.EndDraw(None, None) }
    }

    pub fn fill_round_rect(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, fill: D2D1_COLOR_F) {
        unsafe {
            if let Ok(brush) = self.target.CreateSolidColorBrush(&fill, None) {
                let rect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h },
                    radiusX: radius,
                    radiusY: radius,
                };
                self.target.FillRoundedRectangle(&rect, &brush);
            }
        }
    }

    /// A rounded rectangle filled with colors evenly spread left to right, or top to bottom.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_gradient(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, colors: &[D2D1_COLOR_F], across: bool) {
        let last = colors.len().saturating_sub(1).max(1) as f32;
        let stops: Vec<D2D1_GRADIENT_STOP> = colors.iter().enumerate().map(|(i, c)| D2D1_GRADIENT_STOP { position: i as f32 / last, color: *c }).collect();
        let end = if across { D2D_POINT_2F { x: x + w, y } } else { D2D_POINT_2F { x, y: y + h } };
        unsafe {
            let Ok(collection) = self.target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: D2D_POINT_2F { x, y }, endPoint: end };
            if let Ok(brush) = self.target.CreateLinearGradientBrush(&props, None, &collection) {
                let rect = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }, radiusX: radius, radiusY: radius };
                self.target.FillRoundedRectangle(&rect, &brush);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn stroke_round_rect(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, stroke: D2D1_COLOR_F, width: f32) {
        unsafe {
            if let Ok(brush) = self.target.CreateSolidColorBrush(&stroke, None) {
                let rect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h },
                    radiusX: radius,
                    radiusY: radius,
                };
                self.target.DrawRoundedRectangle(&rect, &brush, width, None);
            }
        }
    }

    /// Connected straight lines through `points`, offset by (x, y).
    pub fn polyline(&self, points: &[(f32, f32)], x: f32, y: f32, stroke: D2D1_COLOR_F, width: f32) {
        unsafe {
            let Ok(brush) = self.target.CreateSolidColorBrush(&stroke, None) else { return };
            let p = |(px, py): (f32, f32)| D2D_POINT_2F { x: x + px, y: y + py };
            if points.len() == 1 {
                // A lone reading between gaps: a short dash, so it still shows.
                let (a, b) = (points[0], points[0]);
                self.target.DrawLine(p((a.0 - width, a.1)), p((b.0 + width, b.1)), &brush, width, None);
            }
            for pair in points.windows(2) {
                self.target.DrawLine(p(pair[0]), p(pair[1]), &brush, width, None);
            }
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, r: f32, fill: D2D1_COLOR_F, edge: D2D1_COLOR_F, edge_width: f32) {
        unsafe {
            let e = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: r, radiusY: r };
            if let Ok(b) = self.target.CreateSolidColorBrush(&fill, None) {
                self.target.FillEllipse(&e, &b);
            }
            if let Ok(b) = self.target.CreateSolidColorBrush(&edge, None) {
                self.target.DrawEllipse(&e, &b, edge_width, None);
            }
        }
    }

    fn format(&mut self, family: &str, weight: i32, size: f32, align: Align) -> Result<IDWriteTextFormat> {
        let locale = crate::lang::current().code();
        let key = (family.to_string(), weight, size.to_bits(), align, locale);
        if let Some(f) = self.formats.get(&key) {
            return Ok(f.clone());
        }
        let f = unsafe {
            let f = self.write.CreateTextFormat(
                &HSTRING::from(family),
                None,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                &HSTRING::from(locale),
            )?;
            f.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            f
        };
        self.formats.insert(key, f.clone());
        Ok(f)
    }

    /// One line of text, vertically centred in the box.
    #[allow(clippy::too_many_arguments)]
    pub fn text(&mut self, s: &str, family: &str, weight: i32, size: f32, x: f32, y: f32, w: f32, h: f32, align: Align, fill: D2D1_COLOR_F) {
        let Ok(format) = self.format(family, weight, size, align) else { return };
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            if let Ok(brush) = self.target.CreateSolidColorBrush(&fill, None) {
                self.target.DrawText(
                    &wide,
                    &format,
                    &D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h },
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    /// A paragraph wrapped to `width`, ready to measure (its height) and draw.
    pub fn paragraph(&mut self, s: &str, family: &str, weight: i32, size: f32, width: f32) -> Option<IDWriteTextLayout> {
        let format = self.format(family, weight, size, Align::Left).ok()?;
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let layout = self.write.CreateTextLayout(&wide, &format, width, 10000.0).ok()?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP).ok()?;
            layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR).ok()?;
            Some(layout)
        }
    }

    pub fn layout_height(layout: &IDWriteTextLayout) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut m) }.map_or(0.0, |_| m.height)
    }

    pub fn draw_layout(&self, layout: &IDWriteTextLayout, x: f32, y: f32, fill: D2D1_COLOR_F) {
        unsafe {
            if let Ok(brush) = self.target.CreateSolidColorBrush(&fill, None) {
                self.target.DrawTextLayout(D2D_POINT_2F { x, y }, layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        }
    }

    /// The app icon in a `size` x `size` box: the power connector seen from the front, its outline,
    /// latch and six pins in Windows blue, with nothing behind it, so it suits light and dark alike.
    pub fn app_icon(&self, x0: f32, y0: f32, size: i32) {
        let blue = color(Rgb(0x00, 0x78, 0xD4), 1.0);
        let s = size as f32;
        let u = s / 16.0;
        let snap = |v: f32| (v * u).round();
        // The housing: a rounded outline, its line on whole pixels.
        let line = (1.25 * u).round().max(1.0);
        let (left, right, top, bottom) = (snap(1.0), snap(15.0), snap(4.0), snap(15.0));
        self.stroke_round_rect(x0 + left + line / 2.0, y0 + top + line / 2.0, right - left - line, bottom - top - line, (2.5 * u).max(1.5), blue, line);
        // The latch on top.
        let (lx, lw) = (snap(5.5), snap(10.5) - snap(5.5));
        self.fill_round_rect(x0 + lx, y0 + snap(1.5), lw, top - snap(1.5) + line, (0.75 * u).min(lw / 4.0), blue);
        // Six pins, two rows of three, in the middle of the housing.
        let pin = (2.0 * u).round().max(2.0);
        let gap = (1.25 * u).round().max(1.0);
        let (grid_w, grid_h) = (3.0 * pin + 2.0 * gap, 2.0 * pin + gap);
        let gx = (left + (right - left - grid_w) / 2.0).round();
        let gy = (top + (bottom - top - grid_h) / 2.0).round();
        let corner = if pin >= 6.0 { pin / 5.0 } else { 0.0 };
        for row in 0..2 {
            for col in 0..3 {
                let (x, y) = (gx + col as f32 * (pin + gap), gy + row as f32 * (pin + gap));
                self.fill_round_rect(x0 + x, y0 + y, pin, pin, corner, blue);
            }
        }
    }

    /// Width and height of one line of text.
    pub fn measure(&mut self, s: &str, family: &str, weight: i32, size: f32) -> (f32, f32) {
        let Ok(format) = self.format(family, weight, size, Align::Left) else { return (0.0, 0.0) };
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let Ok(layout) = self.write.CreateTextLayout(&wide, &format, 10000.0, 10000.0) else { return (0.0, 0.0) };
            let mut m = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut m).is_err() {
                return (0.0, 0.0);
            }
            (m.widthIncludingTrailingWhitespace, m.height)
        }
    }

    /// Shows the finished frame as the window's whole look, at (x, y) on screen.
    pub fn present(&self, hwnd: HWND, x: i32, y: i32) {
        unsafe {
            let screen = GetDC(None);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                screen,
                Some(&POINT { x, y }),
                Some(&SIZE { cx: self.size.0, cy: self.size.1 }),
                self.dc,
                Some(&POINT { x: 0, y: 0 }),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            ReleaseDC(None, screen);
        }
    }

    /// The memory device context holding the finished frame.
    pub fn dc(&self) -> HDC {
        self.dc
    }

    /// The finished frame's pixels: premultiplied blue, green, red, alpha; rows top to bottom.
    #[allow(dead_code)]
    pub fn pixels(&self) -> &[u8] {
        if self.bits.is_null() {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(self.bits, (self.size.0 * self.size.1 * 4) as usize) }
    }
}

/// Saves the app icon as a PNG file (for the notifications, which want an image file).
pub fn save_icon_png(path: &std::path::Path, size: i32) -> Result<()> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    let mut c = Canvas::new()?;
    c.begin(size, size, D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 })?;
    c.app_icon(0.0, 0.0, size);
    c.end()?;
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bitmap = wic.CreateBitmapFromMemory(size as u32, size as u32, &GUID_WICPixelFormat32bppPBGRA, (size * 4) as u32, c.pixels())?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), windows::Win32::Foundation::GENERIC_WRITE.0)?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame: Option<IWICBitmapFrameEncode> = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        frame.Initialize(None)?;
        frame.SetSize(size as u32, size as u32)?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut format)?;
        frame.WriteSource(&bitmap, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()
    }
}

/// The app icon at `size` x `size` pixels: straight (not premultiplied) blue, green, red, alpha.
#[cfg(test)]
pub fn icon_pixels(size: i32) -> Vec<u8> {
    let mut c = Canvas::new().unwrap();
    c.begin(size, size, D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }).unwrap();
    c.app_icon(0.0, 0.0, size);
    c.end().unwrap();
    let mut px = c.pixels().to_vec();
    #[allow(clippy::manual_checked_ops)]
    for p in px.chunks_mut(4) {
        let a = p[3] as u32;
        if a > 0 {
            for ch in &mut p[..3] {
                *ch = ((*ch as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::WHITE;

    fn coverage(weight: i32, text: &str) -> u64 {
        let mut c = Canvas::new().unwrap();
        c.begin(80, 24, D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }).unwrap();
        c.text(text, TEXT_FONT, weight, 15.0, 0.0, 0.0, 80.0, 24.0, Align::Left, color(WHITE, 1.0));
        c.end().unwrap();
        c.pixels().chunks(4).map(|p| p[3] as u64).sum()
    }

    #[test]
    fn the_logo_has_no_tile_behind_it_so_it_suits_light_and_dark() {
        for n in [16, 32, 96] {
            let px = icon_pixels(n);
            let at = |x: i32, y: i32| &px[((y * n + x) * 4) as usize..((y * n + x) * 4 + 4) as usize];
            // The corners are see-through: no dark square on a light taskbar.
            assert_eq!(at(0, 0)[3], 0, "{n} px");
            assert_eq!(at(n - 1, n - 1)[3], 0, "{n} px");
            // Everything drawn is Windows blue (#0078D4), nothing dark.
            let solid: Vec<&[u8]> = px.chunks(4).filter(|p| p[3] == 255).collect();
            assert!(solid.len() as i32 > n * n / 8, "{n} px: too little drawn");
            assert!(solid.iter().all(|p| p[0] > 150 && p[2] < 40), "{n} px: not blue");
        }
    }

    #[test]
    fn heavier_weights_cover_more() {
        let (regular, semibold, bold) = (coverage(400, "0,8 A"), coverage(600, "0,8 A"), coverage(700, "0,8 A"));
        assert!(regular > 0);
        assert!(semibold > regular * 11 / 10, "regular {regular}, semibold {semibold}");
        assert!(bold > semibold, "semibold {semibold}, bold {bold}");
    }

    #[test]
    fn empty_text_draws_nothing() {
        assert_eq!(coverage(400, ""), 0);
    }

    #[test]
    fn text_has_solid_cores() {
        let mut c = Canvas::new().unwrap();
        c.begin(40, 24, D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }).unwrap();
        c.text("8", TEXT_FONT, 400, 15.0, 0.0, 0.0, 40.0, 24.0, Align::Center, color(WHITE, 1.0));
        c.end().unwrap();
        assert!(c.pixels().chunks(4).filter(|p| p[3] > 200).count() > 5);
    }
}
