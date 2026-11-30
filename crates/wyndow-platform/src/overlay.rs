//! The click-through, top-most window of one monitor that proxies are drawn
//! into. It belongs to the thread that creates it, which must pump messages.

#![allow(unsafe_code)]

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::CreateSolidBrush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, LWA_ALPHA, RegisterClassW,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetLayeredWindowAttributes,
    SetWindowPos, ShowWindow, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, Result, w};
use wyndow_core::geom::Rect;

use crate::window::{self, Hwnd};

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: forwards the arguments unchanged.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// A small window of one colour, off every screen, that thumbnails are made of
/// to draw a border's sides at any size (T35).
pub struct Swatch(HWND);

impl Swatch {
    pub const SIZE: i32 = 8;

    pub fn new((red, green, blue): (u8, u8, u8)) -> Option<Swatch> {
        let color = u32::from(red) | u32::from(green) << 8 | u32::from(blue) << 16;
        // A class of its own per colour: the brush paints the window.
        let name: Vec<u16> = format!("wyndow.swatch.{color:06x}\0")
            .encode_utf16()
            .collect();
        let class = PCWSTR(name.as_ptr());
        // SAFETY: the name outlives both calls, which copy it; the brush is the
        // class's for the life of the process.
        let window = unsafe {
            let instance = GetModuleHandleW(None).ok()?;
            // Failure means the class exists already.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance.into(),
                hbrBackground: CreateSolidBrush(COLORREF(color)),
                lpszClassName: class,
                ..Default::default()
            });
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class,
                w!(""),
                WS_POPUP,
                -32000,
                -32000,
                Swatch::SIZE,
                Swatch::SIZE,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .ok()?;
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            window
        };
        Some(Swatch(window))
    }

    pub fn window(&self) -> Hwnd {
        window::wrap(self.0)
    }
}

impl Drop for Swatch {
    fn drop(&mut self) {
        // SAFETY: the window belongs to this thread.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

pub struct Overlay {
    pub(crate) window: HWND,
    area: Rect,
}

impl Overlay {
    /// Covers `area`, the monitor's work area: covering the whole monitor
    /// would make the shell take it for a full-screen app.
    pub fn new(area: Rect) -> Result<Overlay> {
        let class = w!("wyndow.overlay");
        // SAFETY: the class procedure and strings are static.
        let window = unsafe {
            let instance = GetModuleHandleW(None)?;
            // Failure means the class exists already.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            });
            let window = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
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
            SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA)?;
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            window
        };
        Ok(Overlay { window, area })
    }

    pub fn area(&self) -> Rect {
        self.area
    }

    /// Puts it above windows made top-most since.
    pub fn raise(&self) {
        // SAFETY: only the z-order of our own window changes.
        let _ = unsafe {
            SetWindowPos(
                self.window,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            )
        };
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: the window belongs to this thread.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}
