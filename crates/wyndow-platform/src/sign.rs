//! Wyndow's own drawings (T32): rectangles for the presel indicator and the
//! resize guide, and labels with text for the pill and toasts. Each is a
//! click-through, top-most layered window holding one bitmap, so nothing runs
//! while it is on screen. Direct2D and DirectWrite are loaded to draw a label
//! and released at once.

#![allow(unsafe_code)]

use std::ffi::c_void;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Factory,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SW_SHOWNOACTIVATE, ShowWindow,
    ULW_ALPHA, UpdateLayeredWindow, WINDOW_EX_STYLE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};

use wyndow_core::geom::{Point, Rect};

/// Red, green, blue and alpha.
pub type Rgba = [u8; 4];

/// Where a label goes; its width follows its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// Centred below the top of this rect, `margin` down.
    TopCentre(Rect, i32),
    /// Inside the bottom right corner of this rect, `margin` in.
    BottomRight(Rect, i32),
    Centre(Point),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub anchor: Anchor,
    pub text: String,
    pub font: String,
    /// Text size in pixels.
    pub size: f32,
    pub height: i32,
    pub max_width: i32,
    pub radius: f32,
    pub background: Rgba,
    pub foreground: Rgba,
    /// A stripe down the left side.
    pub accent: Option<Rgba>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Sign {
    /// The colours of some rects within `area`, in screen coordinates.
    Rects {
        area: Rect,
        fills: Vec<(Rect, Rgba)>,
    },
    Label(Label),
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: forwards the arguments unchanged.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// A sign on screen, owned by the thread that drew it; destroyed on drop.
pub(crate) struct Drawn(HWND);

impl Drawn {
    pub(crate) fn window(&self) -> HWND {
        self.0
    }
}

/// A click-through layered window over `area` whose pixel at `x`, `y` is
/// `color(x, y)`.
pub(crate) fn paint(area: Rect, color: impl Fn(i32, i32) -> Rgba) -> Option<Drawn> {
    let mut canvas = Canvas::new(area.w.max(1), area.h.max(1)).ok()?;
    let width = canvas.width;
    for (index, value) in canvas.pixels().iter_mut().enumerate() {
        let index = index as i32;
        *value = pixel(color(index % width, index / width));
    }
    match show(area, &canvas, false) {
        Ok(drawn) => Some(drawn),
        Err(error) => {
            log::warn!("no border: {error}");
            None
        }
    }
}

impl Drop for Drawn {
    fn drop(&mut self) {
        // SAFETY: the window belongs to this thread.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// A 32-bit top-down bitmap selected into its own device context.
struct Canvas {
    context: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u32,
    width: i32,
    height: i32,
}

impl Canvas {
    fn new(width: i32, height: i32) -> Result<Canvas> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        // SAFETY: the info describes a 32-bit bitmap; the section is freed with
        // the canvas.
        unsafe {
            let context = CreateCompatibleDC(None);
            let bitmap =
                match CreateDIBSection(Some(context), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                    Ok(bitmap) => bitmap,
                    Err(error) => {
                        let _ = DeleteDC(context);
                        return Err(error);
                    }
                };
            let previous = SelectObject(context, bitmap.into());
            Ok(Canvas {
                context,
                bitmap,
                previous,
                bits: bits.cast(),
                width,
                height,
            })
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        let count = (self.width * self.height) as usize;
        // SAFETY: the section holds `width * height` 32-bit pixels, and the
        // borrow of `self` keeps it alive and unshared.
        unsafe { std::slice::from_raw_parts_mut(self.bits, count) }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: everything was made by `new`, released once.
        unsafe {
            SelectObject(self.context, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.context);
        }
    }
}

/// A premultiplied pixel.
fn pixel([red, green, blue, alpha]: Rgba) -> u32 {
    let scaled = |value: u8| (u32::from(value) * u32::from(alpha) + 127) / 255;
    u32::from(alpha) << 24 | scaled(red) << 16 | scaled(green) << 8 | scaled(blue)
}

/// Paints `fills` into `pixels`, the later over the earlier.
fn fill(pixels: &mut [u32], area: Rect, fills: &[(Rect, Rgba)]) {
    for (rect, color) in fills {
        let left = (rect.x - area.x).clamp(0, area.w);
        let right = (rect.right() - area.x).clamp(0, area.w);
        let top = (rect.y - area.y).clamp(0, area.h);
        let bottom = (rect.bottom() - area.y).clamp(0, area.h);
        let value = pixel(*color);
        for row in top..bottom {
            let start = (row * area.w) as usize;
            pixels[start + left as usize..start + right as usize].fill(value);
        }
    }
}

fn color([red, green, blue, alpha]: Rgba) -> D2D1_COLOR_F {
    let part = |value: u8| f32::from(value) / 255.0;
    D2D1_COLOR_F {
        r: part(red),
        g: part(green),
        b: part(blue),
        a: part(alpha),
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

struct Text {
    factory: IDWriteFactory,
    format: IDWriteTextFormat,
}

impl Text {
    fn new(font: &str, size: f32) -> Result<Text> {
        let family = wide(font);
        // SAFETY: the strings are terminated and outlive the calls.
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = factory.CreateTextFormat(
                PCWSTR(family.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                ..Default::default()
            };
            let sign = factory.CreateEllipsisTrimmingSign(&format)?;
            format.SetTrimming(&trimming, &sign)?;
            Ok(Text { factory, format })
        }
    }

    fn width(&self, text: &[u16], limit: f32, height: f32) -> Result<f32> {
        // SAFETY: the layout reads the text only during these calls.
        unsafe {
            let layout = self
                .factory
                .CreateTextLayout(text, &self.format, limit, height)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            Ok(metrics.width)
        }
    }
}

fn label(label: &Label) -> Result<(Rect, Canvas)> {
    let text = Text::new(&label.font, label.size)?;
    let content: Vec<u16> = label.text.encode_utf16().collect();
    let height = label.height.max(1);
    // Room each side of the text; the accent stripe takes more on the left.
    let pad = (label.radius * 1.5).max(label.size / 2.0);
    let stripe = if label.accent.is_some() {
        label.radius / 2.0
    } else {
        0.0
    };
    let limit = (label.max_width as f32 - 2.0 * pad - stripe).max(1.0);
    let measured = text.width(&content, limit, height as f32)?.min(limit);
    let width = (measured + 2.0 * pad + stripe).ceil() as i32;
    let area = match label.anchor {
        Anchor::TopCentre(within, margin) => Rect::new(
            within.x + (within.w - width) / 2,
            within.y + margin,
            width,
            height,
        ),
        Anchor::BottomRight(within, margin) => Rect::new(
            within.right() - margin - width,
            within.bottom() - margin - height,
            width,
            height,
        ),
        Anchor::Centre(point) => {
            Rect::new(point.x - width / 2, point.y - height / 2, width, height)
        }
    };
    let canvas = Canvas::new(width, height)?;
    let whole = D2D_RECT_F {
        left: 0.0,
        top: 0.0,
        right: width as f32,
        bottom: height as f32,
    };
    // SAFETY: the render target draws into the canvas's device context, bound
    // for as long as the drawing lasts.
    unsafe {
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            ..Default::default()
        })?;
        target.BindDC(
            canvas.context,
            &RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            },
        )?;
        target.BeginDraw();
        // ClearType needs an opaque background.
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let background = target.CreateSolidColorBrush(&color(label.background), None)?;
        let rounded = D2D1_ROUNDED_RECT {
            rect: whole,
            radiusX: label.radius,
            radiusY: label.radius,
        };
        target.FillRoundedRectangle(&rounded, &background);
        if let Some(accent) = label.accent {
            let brush = target.CreateSolidColorBrush(&color(accent), None)?;
            let left = D2D_RECT_F {
                right: stripe,
                top: label.radius,
                bottom: height as f32 - label.radius,
                left: 0.0,
            };
            target.FillRectangle(&left, &brush);
        }
        let foreground = target.CreateSolidColorBrush(&color(label.foreground), None)?;
        let inner = D2D_RECT_F {
            left: pad + stripe,
            right: width as f32 - pad,
            ..whole
        };
        target.DrawText(
            &content,
            &text.format,
            &inner,
            &foreground,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
        target.EndDraw(None, None)?;
    }
    Ok((area, canvas))
}

/// Puts a sign on screen.
pub(crate) fn draw(sign: &Sign) -> Option<Drawn> {
    let made = match sign {
        Sign::Rects { area, fills } => {
            Canvas::new(area.w.max(1), area.h.max(1)).map(|mut canvas| {
                fill(canvas.pixels(), *area, fills);
                (*area, canvas)
            })
        }
        Sign::Label(wanted) => label(wanted),
    };
    let shown = made.and_then(|(area, canvas)| show(area, &canvas, true));
    match shown {
        Ok(drawn) => Some(drawn),
        Err(error) => {
            log::warn!("no overlay: {error}");
            None
        }
    }
}

fn show(area: Rect, canvas: &Canvas, topmost: bool) -> Result<Drawn> {
    let class = w!("wyndow.sign");
    // SAFETY: the class procedure and strings are static; the canvas outlives
    // the update, which copies it.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        // Failure means the class exists already.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        });
        let above = if topmost {
            WS_EX_TOPMOST
        } else {
            WINDOW_EX_STYLE(0)
        };
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | above | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!(""),
            WS_POPUP,
            area.x,
            area.y,
            area.w,
            area.h,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let drawn = Drawn(window);
        let position = POINT {
            x: area.x,
            y: area.y,
        };
        let size = SIZE {
            cx: area.w,
            cy: area.h,
        };
        let source = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(
            window,
            None,
            Some(&position),
            Some(&size),
            Some(canvas.context),
            Some(&source),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )?;
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        Ok(drawn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_are_premultiplied_and_clipped() {
        let area = Rect::new(10, 10, 2, 2);
        let mut pixels = [0u32; 4];
        let half = [255, 0, 0, 128];
        fill(&mut pixels, area, &[(Rect::new(11, 0, 50, 50), half)]);
        assert_eq!(pixels, [0, 0x8080_0000, 0, 0x8080_0000]);
    }

    /// Draws a toast without showing it.
    #[test]
    fn a_label_is_drawn_to_fit_its_text() {
        let work = Rect::new(0, 0, 1000, 600);
        let wanted = Label {
            anchor: Anchor::BottomRight(work, 16),
            text: "Config not reloaded".into(),
            font: "Segoe UI Variable".into(),
            size: 12.0,
            height: 28,
            max_width: 500,
            radius: 8.0,
            background: [30, 31, 36, 235],
            foreground: [230, 230, 230, 255],
            accent: Some([255, 107, 107, 255]),
        };
        let (area, mut canvas) = label(&wanted).unwrap();
        assert_eq!((area.right(), area.bottom()), (984, 584));
        assert!(area.w > 100 && area.w <= 500, "{area:?}");
        let pixels = canvas.pixels();
        let at = |x: i32, y: i32| pixels[(y * area.w + x) as usize];
        // A rounded corner, the stripe, and the surface behind the text.
        assert_eq!(at(0, 0) >> 24, 0);
        assert_eq!(at(1, 14), 0xffff_6b6b);
        assert_eq!(at(area.w / 2, 1) >> 24, 235);
        assert!(
            pixels
                .iter()
                .any(|pixel| (pixel >> 16) & 0xff > 150 && pixel >> 24 == 255)
        );
    }
}
