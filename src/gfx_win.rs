//! Windows backend. Rendering: Direct2D (software, GDI-compatible) + DirectWrite drawing into a
//! 32-bit premultiplied DIB that is pushed to a layered window with
//! `UpdateLayeredWindow`. Nothing here runs unless something changes on screen.

use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Matrix3x2;

pub use crate::gfx::{Align, Color, Rect};

/// Convert the shared geometry/colour types to their Direct2D forms.
trait D2d<T> {
    fn d2d(&self) -> T;
}
impl D2d<D2D_RECT_F> for Rect {
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}
impl D2d<D2D1_COLOR_F> for Color {
    fn d2d(&self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.0, g: self.1, b: self.2, a: self.3 }
    }
}

/// Platform-neutral names used by the rest of the app.
pub type Font = IDWriteTextFormat;
#[allow(dead_code)]
pub type Bitmap = ID2D1Bitmap;

pub struct Fonts {
    pub title: IDWriteTextFormat,
    pub body: IDWriteTextFormat,
    pub small: IDWriteTextFormat,
    pub menu: IDWriteTextFormat,
    pub tiny: IDWriteTextFormat,
    pub big: IDWriteTextFormat,
    pub icon14: IDWriteTextFormat,
    pub icon18: IDWriteTextFormat,
    pub icon22: IDWriteTextFormat,
    pub lyric_active: IDWriteTextFormat,
    pub lyric_near: IDWriteTextFormat,
    pub lyric_far: IDWriteTextFormat,
}

// ----------------------------------------------------------------------- Gfx

pub struct Gfx {
    d2d: ID2D1Factory,
    pub wic: IWICImagingFactory,
    rt: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    memdc: HDC,
    dib: HBITMAP,
    old: HGDIOBJ,
    pub fonts: Fonts,
    /// whole-window opacity used by `present` (255 = solid); lets a window fade
    alpha: std::cell::Cell<u8>,
    /// backing bitmap size; only the test snapshot helper reads it
    #[allow(dead_code)]
    dims: (i32, i32),
}

impl Gfx {
    /// `max_w` / `max_h` are the largest window size in *physical* pixels.
    pub fn new(max_w: i32, max_h: i32, scale: f32) -> Result<Gfx> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;

            // Memory DC + top-down 32bpp DIB.
            let memdc = CreateCompatibleDC(None);
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = max_w;
            bmi.bmiHeader.biHeight = -max_h;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB.0;
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let dib = CreateDIBSection(Some(memdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old = SelectObject(memdc, dib.into());

            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0 * scale,
                dpiY: 96.0 * scale,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let rt = d2d.CreateDCRenderTarget(&props)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&Color::white(1.0).d2d(), None)?;

            let fonts = make_fonts(&dw)?;
            Ok(Gfx {
                d2d,
                wic,
                rt,
                brush,
                memdc,
                dib,
                old,
                fonts,
                alpha: std::cell::Cell::new(255),
                dims: (max_w, max_h),
            })
        }
    }

    /// Test helper: the whole backing bitmap as top-down BGRA (premultiplied), plus its size.
    #[cfg(test)]
    pub fn snapshot(&self) -> (i32, i32, Vec<u8>) {
        unsafe {
            let (w, h) = self.dims;
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB.0;
            let mut buf = vec![0u8; (w * h * 4) as usize];
            GetDIBits(self.memdc, self.dib, 0, h as u32, Some(buf.as_mut_ptr() as *mut _), &mut bmi, DIB_RGB_COLORS);
            (w, h, buf)
        }
    }

    // ------------------------------------------------------------ frame ----

    pub fn begin(&self, pw: i32, ph: i32) -> Result<()> {
        unsafe {
            let r = RECT {
                left: 0,
                top: 0,
                right: pw,
                bottom: ph,
            };
            self.rt.BindDC(self.memdc, &r)?;
            self.rt.BeginDraw();
            self.rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
        Ok(())
    }

    pub fn end(&self) -> Result<()> {
        unsafe { self.rt.EndDraw(None, None) }
    }

    pub fn present(&self, hwnd: HWND, x: i32, y: i32, pw: i32, ph: i32) -> Result<()> {
        unsafe {
            let dst = POINT { x, y };
            let size = SIZE { cx: pw, cy: ph };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: self.alpha.get(),
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&dst),
                Some(&size),
                Some(self.memdc),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }

    /// Set the window's opacity (0..1) right away, without redrawing it, and keep
    /// it for the next `present`.
    pub fn set_alpha(&self, hwnd: HWND, a: f32) {
        let v = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        self.alpha.set(v);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: v,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = UpdateLayeredWindow(hwnd, None, None, None, None, None, COLORREF(0), Some(&blend), ULW_ALPHA);
        }
    }

    // -------------------------------------------------------- primitives ----

    pub fn fill_rrect(&self, r: Rect, rad: f32, c: Color) {
        unsafe {
            self.brush.SetColor(&c.d2d());
            let rr = D2D1_ROUNDED_RECT {
                rect: r.d2d(),
                radiusX: rad,
                radiusY: rad,
            };
            self.rt.FillRoundedRectangle(&rr, &self.brush);
        }
    }

    /// Fill a rounded rect with a horizontal 3-stop linear gradient (left -> mid -> right).
    pub fn fill_hgradient_rrect(&self, r: Rect, rad: f32, left: Color, mid: Color, right: Color) {
        unsafe {
            let stops = [
                D2D1_GRADIENT_STOP { position: 0.0, color: left.d2d() },
                D2D1_GRADIENT_STOP { position: 0.55, color: mid.d2d() },
                D2D1_GRADIENT_STOP { position: 1.0, color: right.d2d() },
            ];
            if let Ok(coll) = self.rt.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) {
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: windows_numerics::Vector2 { X: r.x, Y: r.y },
                    endPoint: windows_numerics::Vector2 { X: r.x + r.w, Y: r.y },
                };
                if let Ok(lgb) = self.rt.CreateLinearGradientBrush(&props, None, &coll) {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: r.d2d(),
                        radiusX: rad,
                        radiusY: rad,
                    };
                    self.rt.FillRoundedRectangle(&rr, &lgb);
                }
            }
        }
    }

    /// Draw a smooth circular progress ring (`frac` 0.0..=1.0) starting from 12 o'clock.
    pub fn draw_ring_arc(&self, cx: f32, cy: f32, r: f32, stroke_w: f32, frac: f32, bg: Color, fg: Color) {
        unsafe {
            let ell = D2D1_ELLIPSE {
                point: windows_numerics::Vector2 { X: cx, Y: cy },
                radiusX: r,
                radiusY: r,
            };
            self.brush.SetColor(&bg.d2d());
            self.rt.DrawEllipse(&ell, &self.brush, stroke_w, None);

            let f = frac.clamp(0.0, 1.0);
            if f <= 0.005 {
                return;
            }
            let style_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 1.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            let stroke_style = self.d2d.CreateStrokeStyle(&style_props, None).ok();
            let steps = ((f * 64.0).ceil() as usize).max(2);
            let start = -std::f32::consts::FRAC_PI_2;
            let span = f * std::f32::consts::TAU;
            self.brush.SetColor(&fg.d2d());
            for s in 0..steps {
                let a0 = start + span * (s as f32 / steps as f32);
                let a1 = start + span * ((s + 1) as f32 / steps as f32);
                let p0 = windows_numerics::Vector2 { X: cx + r * a0.cos(), Y: cy + r * a0.sin() };
                let p1 = windows_numerics::Vector2 { X: cx + r * a1.cos(), Y: cy + r * a1.sin() };
                self.rt.DrawLine(p0, p1, &self.brush, stroke_w, stroke_style.as_ref());
            }
        }
    }

    /// Draw a DJ/studio-style rotary knob with a 270-degree active arc, matte dial, and rotating tick.
    pub fn draw_rotary_knob(&self, cx: f32, cy: f32, r: f32, frac: f32, accent: Color) {
        unsafe {
            let start_deg = 135.0f32;
            let sweep_deg = 270.0f32;
            let style_props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 1.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            let stroke_style = self.d2d.CreateStrokeStyle(&style_props, None).ok();
            let draw_arc = |f: f32, col: Color| {
                let steps = 40usize;
                let max_s = ((f.clamp(0.0, 1.0) * steps as f32).round() as usize).max(1);
                self.brush.SetColor(&col.d2d());
                for s in 0..max_s {
                    let a0 = (start_deg + sweep_deg * (s as f32 / steps as f32)).to_radians();
                    let a1 = (start_deg + sweep_deg * ((s + 1) as f32 / steps as f32)).to_radians();
                    let p0 = windows_numerics::Vector2 { X: cx + r * a0.cos(), Y: cy + r * a0.sin() };
                    let p1 = windows_numerics::Vector2 { X: cx + r * a1.cos(), Y: cy + r * a1.sin() };
                    self.rt.DrawLine(p0, p1, &self.brush, 4.5, stroke_style.as_ref());
                }
            };
            draw_arc(1.0, Color::white(0.09));
            let f = frac.clamp(0.0, 1.0);
            if f > 0.01 {
                draw_arc(f, accent);
            }

            // Matte dial body + subtle rim
            let dial_r = r * 0.72;
            let dial = D2D1_ELLIPSE {
                point: windows_numerics::Vector2 { X: cx, Y: cy },
                radiusX: dial_r,
                radiusY: dial_r,
            };
            self.brush.SetColor(&Color(0.085, 0.090, 0.115, 1.0).d2d());
            self.rt.FillEllipse(&dial, &self.brush);
            self.brush.SetColor(&Color::white(0.14).d2d());
            self.rt.DrawEllipse(&dial, &self.brush, 1.0, None);

            // Rotating indicator tick
            let ang = (start_deg + sweep_deg * f).to_radians();
            let p_in = windows_numerics::Vector2 {
                X: cx + (dial_r * 0.36) * ang.cos(),
                Y: cy + (dial_r * 0.36) * ang.sin(),
            };
            let p_out = windows_numerics::Vector2 {
                X: cx + (dial_r * 0.80) * ang.cos(),
                Y: cy + (dial_r * 0.80) * ang.sin(),
            };
            self.brush.SetColor(&accent.d2d());
            self.rt.DrawLine(p_in, p_out, &self.brush, 2.2, stroke_style.as_ref());
        }
    }

    /// Draw Nothing-style 5x7 dot-matrix digits centered in `r`.
    pub fn draw_dot_digits(&self, text: &str, r: Rect, dot_r: f32, step: f32, col: Color) {
        const GLYPHS: [(char, [u8; 7]); 11] = [
            ('0', [0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110]),
            ('1', [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110]),
            ('2', [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111]),
            ('3', [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110]),
            ('4', [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010]),
            ('5', [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110]),
            ('6', [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110]),
            ('7', [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000]),
            ('8', [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110]),
            ('9', [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110]),
            ('-', [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000]),
        ];
        let chars: Vec<char> = text.chars().collect();
        if chars.is_empty() {
            return;
        }
        let glyph_w = 4.0 * step;
        let char_gap = step * 1.8;
        let total_w = chars.len() as f32 * glyph_w + (chars.len().saturating_sub(1)) as f32 * char_gap;
        let total_h = 6.0 * step;
        let x0 = r.cx() - total_w * 0.5;
        let y0 = r.cy() - total_h * 0.5;

        unsafe {
            self.brush.SetColor(&col.d2d());
            for (ci, ch) in chars.iter().enumerate() {
                let Some((_, rows)) = GLYPHS.iter().find(|(c, _)| c == ch) else { continue };
                let cx0 = x0 + ci as f32 * (glyph_w + char_gap);
                for (ry, bits) in rows.iter().enumerate() {
                    for rx in 0..5 {
                        if (bits >> (4 - rx)) & 1 == 1 {
                            let ell = D2D1_ELLIPSE {
                                point: windows_numerics::Vector2 {
                                    X: cx0 + rx as f32 * step,
                                    Y: y0 + ry as f32 * step,
                                },
                                radiusX: dot_r,
                                radiusY: dot_r,
                            };
                            self.rt.FillEllipse(&ell, &self.brush);
                        }
                    }
                }
            }
        }
    }

    pub fn stroke_rrect(&self, r: Rect, rad: f32, c: Color, width: f32) {
        unsafe {
            self.brush.SetColor(&c.d2d());
            let rr = D2D1_ROUNDED_RECT {
                rect: r.d2d(),
                radiusX: rad,
                radiusY: rad,
            };
            self.rt.DrawRoundedRectangle(&rr, &self.brush, width, None);
        }
    }

    /// Filled polygon (ears, capes, tails...).
    pub fn fill_poly(&self, pts: &[(f32, f32)], c: Color) {
        if pts.len() < 3 {
            return;
        }
        unsafe {
            let Ok(geo) = self.d2d.CreatePathGeometry() else { return };
            let Ok(sink) = geo.Open() else { return };
            sink.BeginFigure(
                windows_numerics::Vector2 { X: pts[0].0, Y: pts[0].1 },
                D2D1_FIGURE_BEGIN_FILLED,
            );
            let rest: Vec<windows_numerics::Vector2> = pts[1..]
                .iter()
                .map(|p| windows_numerics::Vector2 { X: p.0, Y: p.1 })
                .collect();
            sink.AddLines(&rest);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            self.brush.SetColor(&c.d2d());
            self.rt.FillGeometry(&geo, &self.brush, None);
        }
    }

    pub fn line(&self, a: (f32, f32), b: (f32, f32), width: f32, c: Color) {
        unsafe {
            self.brush.SetColor(&c.d2d());
            self.rt.DrawLine(
                windows_numerics::Vector2 { X: a.0, Y: a.1 },
                windows_numerics::Vector2 { X: b.0, Y: b.1 },
                &self.brush,
                width,
                None,
            );
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, rad: f32, c: Color) {
        unsafe {
            self.brush.SetColor(&c.d2d());
            let e = D2D1_ELLIPSE {
                point: windows_numerics::Vector2 { X: cx, Y: cy },
                radiusX: rad,
                radiusY: rad,
            };
            self.rt.FillEllipse(&e, &self.brush);
        }
    }

    /// Fill an ellipse with a smooth radial gradient (center -> edge).
    pub fn fill_radial_gradient(
        &self,
        center: (f32, f32),
        radius: (f32, f32),
        inner_col: Color,
        outer_col: Color,
    ) {
        unsafe {
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: inner_col.d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: outer_col.d2d(),
                },
            ];
            let Ok(stop_coll) = self.rt.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) else { return };

            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: windows_numerics::Vector2 { X: center.0, Y: center.1 },
                gradientOriginOffset: windows_numerics::Vector2 { X: 0.0, Y: 0.0 },
                radiusX: radius.0,
                radiusY: radius.1,
            };

            let Ok(brush) = self.rt.CreateRadialGradientBrush(&props, None, &stop_coll) else { return };
            let e = D2D1_ELLIPSE {
                point: windows_numerics::Vector2 { X: center.0, Y: center.1 },
                radiusX: radius.0,
                radiusY: radius.1,
            };
            self.rt.FillEllipse(&e, &brush);
        }
    }

    /// Fill a rounded rect with a linear gradient.
    pub fn fill_linear_gradient(
        &self,
        r: Rect,
        rad: f32,
        start_pt: (f32, f32),
        end_pt: (f32, f32),
        c1: Color,
        c2: Color,
    ) {
        unsafe {
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: c1.d2d(),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: c2.d2d(),
                },
            ];
            let Ok(stop_coll) = self.rt.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) else { return };

            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: windows_numerics::Vector2 { X: start_pt.0, Y: start_pt.1 },
                endPoint: windows_numerics::Vector2 { X: end_pt.0, Y: end_pt.1 },
            };
            let Ok(brush) = self.rt.CreateLinearGradientBrush(&props, None, &stop_coll) else { return };
            let rr = D2D1_ROUNDED_RECT {
                rect: r.d2d(),
                radiusX: rad,
                radiusY: rad,
            };
            self.rt.FillRoundedRectangle(&rr, &brush);
        }
    }

    pub fn text(&self, s: &str, r: Rect, f: &IDWriteTextFormat, c: Color, align: Align) {
        if s.is_empty() || c.3 <= 0.003 {
            return;
        }
        unsafe {
            let w: Vec<u16> = s.encode_utf16().collect();
            let _ = f.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            self.brush.SetColor(&c.d2d());
            self.rt.DrawText(
                &w,
                f,
                &r.d2d(),
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Draw a glyph from the icon font, centred in `r`.
    pub fn icon(&self, glyph: char, r: Rect, f: &IDWriteTextFormat, c: Color) {
        let mut buf = [0u8; 4];
        let s = glyph.encode_utf8(&mut buf);
        self.text(s, r, f, c, Align::Center);
    }

    /// Fill a rounded rect with a bitmap (used for album art / app icons).
    pub fn draw_bitmap(&self, bmp: &ID2D1Bitmap, r: Rect, rad: f32, alpha: f32) {
        unsafe {
            let size = bmp.GetSize();
            if size.width <= 0.0 || size.height <= 0.0 {
                return;
            }
            let props = D2D1_BITMAP_BRUSH_PROPERTIES {
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            };
            if let Ok(bb) = self.rt.CreateBitmapBrush(bmp, Some(&props), None) {
                bb.SetTransform(&Matrix3x2 {
                    M11: r.w / size.width,
                    M12: 0.0,
                    M21: 0.0,
                    M22: r.h / size.height,
                    M31: r.x,
                    M32: r.y,
                });
                bb.SetOpacity(alpha.clamp(0.0, 1.0));
                let rr = D2D1_ROUNDED_RECT {
                    rect: r.d2d(),
                    radiusX: rad,
                    radiusY: rad,
                };
                self.rt.FillRoundedRectangle(&rr, &bb);
            }
        }
    }

    /// Fill a rounded rect with a bitmap using aspect-fill ("cover") scaling,
    /// centered inside `r` so square album art never stretches in wide panels.
    pub fn draw_bitmap_cover(&self, bmp: &ID2D1Bitmap, r: Rect, rad: f32, alpha: f32) {
        unsafe {
            let size = bmp.GetSize();
            if size.width <= 0.0 || size.height <= 0.0 || r.w <= 0.0 || r.h <= 0.0 {
                return;
            }
            let props = D2D1_BITMAP_BRUSH_PROPERTIES {
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            };
            if let Ok(bb) = self.rt.CreateBitmapBrush(bmp, Some(&props), None) {
                let scale = (r.w / size.width).max(r.h / size.height);
                let draw_w = size.width * scale;
                let draw_h = size.height * scale;
                let ox = r.x + (r.w - draw_w) * 0.5;
                let oy = r.y + (r.h - draw_h) * 0.5;
                bb.SetTransform(&Matrix3x2 {
                    M11: scale,
                    M12: 0.0,
                    M21: 0.0,
                    M22: scale,
                    M31: ox,
                    M32: oy,
                });
                bb.SetOpacity(alpha.clamp(0.0, 1.0));
                let rr = D2D1_ROUNDED_RECT {
                    rect: r.d2d(),
                    radiusX: rad,
                    radiusY: rad,
                };
                self.rt.FillRoundedRectangle(&rr, &bb);
            }
        }
    }

    /// The current drawing transform, so helpers can nest and always put it back.
    fn transform(&self) -> Matrix3x2 {
        let mut m = Matrix3x2::identity();
        unsafe { self.rt.GetTransform(&mut m) };
        m
    }

    /// Draw with `local` applied first and the current transform (for example the
    /// page shift) on top of it, then restore the current transform.
    fn with_transform(&self, local: Matrix3x2, f: impl FnOnce()) {
        let base = self.transform();
        // row-vector convention: p' = p * local * base
        let m = Matrix3x2 {
            M11: local.M11 * base.M11 + local.M12 * base.M21,
            M12: local.M11 * base.M12 + local.M12 * base.M22,
            M21: local.M21 * base.M11 + local.M22 * base.M21,
            M22: local.M21 * base.M12 + local.M22 * base.M22,
            M31: local.M31 * base.M11 + local.M32 * base.M21 + base.M31,
            M32: local.M31 * base.M12 + local.M32 * base.M22 + base.M32,
        };
        unsafe { self.rt.SetTransform(&m) };
        f();
        unsafe { self.rt.SetTransform(&base) };
    }

    /// Run `f` with everything it draws moved by (dx, dy).
    pub fn shifted(&self, dx: f32, dy: f32, f: impl FnOnce()) {
        self.with_transform(Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: dx, M32: dy }, f);
    }

    /// Run `f` with everything it draws scaled by (sx, sy) about (cx, cy).
    pub fn scaled(&self, cx: f32, cy: f32, sx: f32, sy: f32, f: impl FnOnce()) {
        self.with_transform(
            Matrix3x2 { M11: sx, M12: 0.0, M21: 0.0, M22: sy, M31: cx - cx * sx, M32: cy - cy * sy },
            f,
        );
    }

    /// Run `f` with everything it draws rotated `deg` degrees about (cx, cy).
    pub fn with_clip(&self, r: Rect, f: impl FnOnce()) {
        unsafe {
            self.rt.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        f();
        unsafe {
            self.rt.PopAxisAlignedClip();
        }
    }

    pub fn rotated(&self, cx: f32, cy: f32, deg: f32, f: impl FnOnce()) {
        let (sn, cs) = deg.to_radians().sin_cos();
        self.with_transform(
            Matrix3x2 {
                M11: cs,
                M12: sn,
                M21: -sn,
                M22: cs,
                M31: cx - (cx * cs - cy * sn),
                M32: cy - (cx * sn + cy * cs),
            },
            f,
        );
    }

    // ------------------------------------------------------------ images ----

    /// Decode encoded image bytes (jpeg/png/...) into a GPU-less D2D bitmap and
    /// also return the average colour (cheap 8x8 downscale) for accent tinting.
    pub fn decode_image(&self, bytes: &[u8]) -> Result<(ID2D1Bitmap, Color)> {
        let (bmp, _blur, col) = self.decode_image_with_blur(bytes)?;
        Ok((bmp, col))
    }

    /// Decode image bytes into `(sharp_bmp, gaussian_blurred_bg_bmp, avg_color)`.
    /// The blurred bitmap is a 48x48 3-pass Gaussian-blurred, luminance-normalized
    /// version for smooth full-notch backdrops without pixelation or ghosting.
    pub fn decode_image_with_blur(&self, bytes: &[u8]) -> Result<(ID2D1Bitmap, ID2D1Bitmap, Color)> {
        unsafe {
            let stream = SHCreateMemStream(Some(bytes)).ok_or_else(|| Error::from(E_FAIL))?;
            let dec = self.wic.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )?;
            let frame = dec.GetFrame(0)?;
            let conv = self.wic.CreateFormatConverter()?;
            conv.Initialize(
                &frame,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )?;
            let bmp = self.rt.CreateBitmapFromWicBitmap(&conv, None)?;

            // 8x8 downscale for average accent color
            let sc = self.wic.CreateBitmapScaler()?;
            sc.Initialize(&conv, 8, 8, WICBitmapInterpolationModeFant)?;
            let mut px = [0u8; 8 * 8 * 4];
            sc.CopyPixels(std::ptr::null(), 8 * 4, &mut px)?;
            let (mut r, mut g, mut b, mut n) = (0f32, 0f32, 0f32, 0f32);
            for p in px.chunks_exact(4) {
                if p[3] > 8 {
                    let a = p[3] as f32 / 255.0;
                    b += p[0] as f32 / 255.0 / a;
                    g += p[1] as f32 / 255.0 / a;
                    r += p[2] as f32 / 255.0 / a;
                    n += 1.0;
                }
            }
            let col = if n > 0.0 {
                Color(r / n, g / n, b / n, 1.0)
            } else {
                Color(0.4, 0.6, 1.0, 1.0)
            };

            // 48x48 downscale + 3-pass separable blur for silky-smooth backdrop
            const BW: usize = 48;
            const BH: usize = 48;
            let sc_bg = self.wic.CreateBitmapScaler()?;
            sc_bg.Initialize(&conv, BW as u32, BH as u32, WICBitmapInterpolationModeFant)?;
            let mut bg_px = vec![0u8; BW * BH * 4];
            sc_bg.CopyPixels(std::ptr::null(), (BW * 4) as u32, &mut bg_px)?;
            gaussian_blur_pbgra(&mut bg_px, BW, BH, 5, 3);

            // Normalize brightness on very light covers so white lyrics never lose contrast
            let mut lum_sum = 0.0f32;
            for p in bg_px.chunks_exact(4) {
                lum_sum += (0.299 * p[2] as f32 + 0.587 * p[1] as f32 + 0.114 * p[0] as f32) / 255.0;
            }
            let avg_lum = lum_sum / (BW * BH) as f32;
            if avg_lum > 0.45 {
                let scale = (0.45 / avg_lum).clamp(0.35, 1.0);
                for p in bg_px.chunks_exact_mut(4) {
                    p[0] = (p[0] as f32 * scale) as u8;
                    p[1] = (p[1] as f32 * scale) as u8;
                    p[2] = (p[2] as f32 * scale) as u8;
                }
            }

            let bmp_props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let blur_bmp = self.rt.CreateBitmap(
                D2D_SIZE_U { width: BW as u32, height: BH as u32 },
                Some(bg_px.as_ptr() as *const _),
                (BW * 4) as u32,
                &bmp_props,
            )?;

            Ok((bmp, blur_bmp, col))
        }
    }

    /// Icon of a file (exe, folder, ...) as a D2D bitmap.
    pub fn bitmap_from_hicon(&self, icon: HICON) -> Result<ID2D1Bitmap> {
        unsafe {
            let wb = self.wic.CreateBitmapFromHICON(icon)?;
            let conv = self.wic.CreateFormatConverter()?;
            conv.Initialize(
                &wb,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )?;
            self.rt.CreateBitmapFromWicBitmap(&conv, None)
        }
    }
}

impl Drop for Gfx {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.memdc, self.old);
            let _ = DeleteObject(self.dib.into());
            let _ = DeleteDC(self.memdc);
        }
    }
}

fn gaussian_blur_pbgra(buf: &mut [u8], w: usize, h: usize, radius: usize, passes: usize) {
    let mut tmp = vec![0u8; w * h * 4];
    let r = radius as isize;
    let diam = (r * 2 + 1) as u32;
    for _ in 0..passes {
        // Horizontal pass: buf -> tmp
        for y in 0..h {
            for x in 0..w {
                let (mut b, mut g, mut cr, mut a) = (0u32, 0u32, 0u32, 0u32);
                for dx in -r..=r {
                    let sx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                    let idx = (y * w + sx) * 4;
                    b += buf[idx] as u32;
                    g += buf[idx + 1] as u32;
                    cr += buf[idx + 2] as u32;
                    a += buf[idx + 3] as u32;
                }
                let out = (y * w + x) * 4;
                tmp[out] = (b / diam) as u8;
                tmp[out + 1] = (g / diam) as u8;
                tmp[out + 2] = (cr / diam) as u8;
                tmp[out + 3] = (a / diam) as u8;
            }
        }
        // Vertical pass: tmp -> buf
        for y in 0..h {
            for x in 0..w {
                let (mut b, mut g, mut cr, mut a) = (0u32, 0u32, 0u32, 0u32);
                for dy in -r..=r {
                    let sy = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                    let idx = (sy * w + x) * 4;
                    b += tmp[idx] as u32;
                    g += tmp[idx + 1] as u32;
                    cr += tmp[idx + 2] as u32;
                    a += tmp[idx + 3] as u32;
                }
                let out = (y * w + x) * 4;
                buf[out] = (b / diam) as u8;
                buf[out + 1] = (g / diam) as u8;
                buf[out + 2] = (cr / diam) as u8;
                buf[out + 3] = (a / diam) as u8;
            }
        }
    }
}

// -------------------------------------------------------------------- fonts

fn load_plus_jakarta_collection(dw: &IDWriteFactory) -> Option<IDWriteFontCollection> {
    static FONT_400: &[u8] = include_bytes!("fonts/PlusJakartaSans_400.ttf");
    static FONT_600: &[u8] = include_bytes!("fonts/PlusJakartaSans_600.ttf");
    static FONT_700: &[u8] = include_bytes!("fonts/PlusJakartaSans_700.ttf");

    unsafe {
        let dw5: IDWriteFactory5 = dw.cast().ok()?;
        let loader: IDWriteInMemoryFontFileLoader = dw5.CreateInMemoryFontFileLoader().ok()?;
        let file_loader: IDWriteFontFileLoader = loader.cast().ok()?;
        let _ = dw5.RegisterFontFileLoader(&file_loader);

        let builder: IDWriteFontSetBuilder1 = dw5.CreateFontSetBuilder().ok()?;
        for bytes in [FONT_400, FONT_600, FONT_700] {
            let ff = loader
                .CreateInMemoryFontFileReference(
                    dw,
                    bytes.as_ptr() as *const _,
                    bytes.len() as u32,
                    None,
                )
                .ok()?;
            builder.AddFontFile(&ff).ok()?;
        }
        let set = builder.CreateFontSet().ok()?;
        let coll1 = dw5.CreateFontCollectionFromFontSet(&set).ok()?;
        coll1.cast().ok()
    }
}

fn make_fonts(dw: &IDWriteFactory) -> Result<Fonts> {
    unsafe {
        let icon_family = if font_exists(dw, w!("Segoe Fluent Icons")) {
            w!("Segoe Fluent Icons")
        } else {
            w!("Segoe MDL2 Assets")
        };
        let text_with_coll = |family: PCWSTR,
                              coll: Option<&IDWriteFontCollection>,
                              weight: DWRITE_FONT_WEIGHT,
                              size: f32|
         -> Result<IDWriteTextFormat> {
            let f = dw.CreateTextFormat(
                family,
                coll,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let trim = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            if let Ok(sign) = dw.CreateEllipsisTrimmingSign(&f) {
                let _ = f.SetTrimming(&trim, &sign);
            }
            Ok(f)
        };
        let text = |family: PCWSTR, weight: DWRITE_FONT_WEIGHT, size: f32| {
            text_with_coll(family, None, weight, size)
        };
        let ui = w!("Segoe UI");
        let pjs_coll = load_plus_jakarta_collection(dw);
        let (lyric_family, lyric_coll) = if pjs_coll.is_some() {
            (w!("Plus Jakarta Sans"), pjs_coll.as_ref())
        } else {
            (ui, None)
        };
        Ok(Fonts {
            title: text(ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 17.0)?,
            body: text(ui, DWRITE_FONT_WEIGHT_NORMAL, 14.0)?,
            small: text(ui, DWRITE_FONT_WEIGHT_NORMAL, 12.0)?,
            menu: text(ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 13.0)?,
            tiny: text(ui, DWRITE_FONT_WEIGHT_NORMAL, 11.0)?,
            big: text(ui, DWRITE_FONT_WEIGHT_LIGHT, 34.0)?,
            icon14: text(icon_family, DWRITE_FONT_WEIGHT_NORMAL, 14.0)?,
            icon18: text(icon_family, DWRITE_FONT_WEIGHT_NORMAL, 18.0)?,
            icon22: text(icon_family, DWRITE_FONT_WEIGHT_NORMAL, 22.0)?,
            lyric_active: text_with_coll(lyric_family, lyric_coll, DWRITE_FONT_WEIGHT_BOLD, 17.5)?,
            lyric_near: text_with_coll(lyric_family, lyric_coll, DWRITE_FONT_WEIGHT_SEMI_BOLD, 13.5)?,
            lyric_far: text_with_coll(lyric_family, lyric_coll, DWRITE_FONT_WEIGHT_NORMAL, 12.0)?,
        })
    }
}

fn font_exists(dw: &IDWriteFactory, family: PCWSTR) -> bool {
    unsafe {
        let mut coll: Option<IDWriteFontCollection> = None;
        if dw.GetSystemFontCollection(&mut coll, false).is_err() {
            return false;
        }
        let Some(coll) = coll else { return false };
        let mut index = 0u32;
        let mut exists = BOOL(0);
        if coll
            .FindFamilyName(family, &mut index, &mut exists)
            .is_err()
        {
            return false;
        }
        exists.as_bool()
    }
}
