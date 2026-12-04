//! The click-through, top-most window of one monitor that proxies are drawn
//! into. It belongs to the thread that creates it, which must pump messages.

#![allow(unsafe_code)]

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, HDC, UpdateWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
    GetClientRect, GetWindowLongPtrW, HWND_TOPMOST, LWA_ALPHA, RegisterClassW, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_ERASEBKGND,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Result, w};
use wyndow_core::geom::Rect;

use crate::dwm;
use crate::window;

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: forwards the arguments unchanged.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// The four sides of a thick border around a moving proxy (T35): small layered
/// windows of one colour, above the overlay. They belong to the Animator
/// thread, which moves them every frame.
pub struct Bars([HWND; 4]);

unsafe extern "system" fn bar_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_ERASEBKGND {
        // SAFETY: the colour was stored when the window was made; the message
        // carries a device context, and the brush is deleted once used.
        unsafe {
            let color = COLORREF(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u32);
            let mut client = RECT::default();
            if GetClientRect(hwnd, &mut client).is_ok() {
                let brush = CreateSolidBrush(color);
                FillRect(HDC(wparam.0 as *mut _), &client, brush);
                let _ = DeleteObject(brush.into());
            }
        }
        return LRESULT(1);
    }
    // SAFETY: forwards the arguments unchanged.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// A small solid-colour layered window of this thread, opaque and not shown.
fn bar((red, green, blue): (u8, u8, u8)) -> Option<HWND> {
    let color = u32::from(red) | u32::from(green) << 8 | u32::from(blue) << 16;
    let class = w!("wyndow.bar");
    // SAFETY: the class procedure and strings are static.
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        // Failure means the class exists already.
        RegisterClassW(&WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(bar_procedure),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        SetWindowLongPtrW(window, GWLP_USERDATA, color as isize);
        dwm::no_transitions(window::wrap(window));
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA);
        Some(window)
    }
}

impl Bars {
    pub fn new(color: (u8, u8, u8)) -> Option<Bars> {
        let make = || bar(color);
        Some(Bars([make()?, make()?, make()?, make()?]))
    }

    /// Puts the sides where `rects` say, `None` hiding one.
    pub fn show(&self, rects: [Option<Rect>; 4], alpha: u8) {
        for (window, rect) in self.0.into_iter().zip(rects) {
            // SAFETY: our own windows.
            unsafe {
                let Some(rect) = rect else {
                    let _ = ShowWindow(window, SW_HIDE);
                    continue;
                };
                let _ = SetLayeredWindowAttributes(window, COLORREF(0), alpha, LWA_ALPHA);
                let _ = SetWindowPos(
                    window,
                    None,
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
                );
                let _ = UpdateWindow(window);
            }
        }
    }

    /// Puts them back above the overlay.
    pub fn raise(&self) {
        self.0.into_iter().for_each(top);
    }
}

impl Drop for Bars {
    fn drop(&mut self) {
        for window in self.0 {
            // SAFETY: the window belongs to this thread.
            let _ = unsafe { DestroyWindow(window) };
        }
    }
}

/// A black layer over a monitor, click-through and top-most, that darkens the
/// proxies under it.
pub struct Shade(HWND);

impl Shade {
    /// Transparent until [`Shade::show`].
    pub fn new(area: Rect) -> Option<Shade> {
        // One of a thick border's sides, in black and the size of the monitor.
        let window = bar((0, 0, 0))?;
        let shade = Shade(window);
        shade.show(0);
        // SAFETY: our own window.
        unsafe {
            let _ = SetWindowPos(
                window,
                Some(HWND_TOPMOST),
                area.x,
                area.y,
                area.w,
                area.h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = UpdateWindow(window);
        }
        Some(shade)
    }

    pub fn show(&self, alpha: u8) {
        // SAFETY: only an attribute of our own window changes.
        let _ = unsafe { SetLayeredWindowAttributes(self.0, COLORREF(0), alpha, LWA_ALPHA) };
    }

    pub fn raise(&self) {
        top(self.0);
    }
}

impl Drop for Shade {
    fn drop(&mut self) {
        // SAFETY: the window belongs to this thread.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// Puts a window of ours above the other top-most ones.
fn top(window: HWND) {
    // SAFETY: only the z-order of our own window changes.
    let _ = unsafe {
        SetWindowPos(
            window,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        )
    };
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
        top(self.window);
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: the window belongs to this thread.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}
