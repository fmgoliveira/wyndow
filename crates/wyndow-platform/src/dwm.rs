//! Borders, corners, transparency and title bars of other windows (T19, D19).
//!
//! Use these through [`crate::restore::Guard`], which records what was changed
//! so that it can be put back.

#![allow(unsafe_code)]

use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE, DWMWA_TRANSITIONS_FORCEDISABLED,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_DONOTROUND, DWMWCP_ROUND,
    DWMWCP_ROUNDSMALL, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GWL_STYLE, LWA_ALPHA, SWP_ASYNCWINDOWPOS, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes,
    SetWindowLongPtrW, SetWindowPos, WS_CAPTION, WS_EX_LAYERED,
};
use windows::core::BOOL;

use crate::window::{self, Hwnd};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    Square,
    Rounded,
    SmallRounded,
}

fn set<T>(hwnd: Hwnd, name: DWMWINDOWATTRIBUTE, value: &T) {
    // SAFETY: the buffer is a `T` and its size is passed.
    let result = unsafe {
        DwmSetWindowAttribute(
            window::raw(hwnd),
            name,
            std::ptr::from_ref(value).cast(),
            size_of::<T>() as u32,
        )
    };
    if let Err(error) = result {
        log::debug!("DwmSetWindowAttribute {:#x}: {error}", hwnd.0);
    }
}

/// No fade in or out for a window of our own.
pub(crate) fn no_transitions(hwnd: Hwnd) {
    set(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &BOOL(1));
}

/// No border at all, for a window of our own.
pub(crate) fn no_border(hwnd: Hwnd) {
    set(hwnd, DWMWA_BORDER_COLOR, &COLORREF(DWMWA_COLOR_NONE));
}

/// `None` is the system's own border.
pub fn border(hwnd: Hwnd, rgb: Option<(u8, u8, u8)>) {
    let color = rgb.map_or(DWMWA_COLOR_DEFAULT, |(r, g, b)| {
        u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16
    });
    set(hwnd, DWMWA_BORDER_COLOR, &COLORREF(color));
}

/// `None` is the system's own choice.
pub fn corner(hwnd: Hwnd, corner: Option<Corner>) {
    let preference = match corner {
        None => DWMWCP_DEFAULT,
        Some(Corner::Square) => DWMWCP_DONOTROUND,
        Some(Corner::Rounded) => DWMWCP_ROUND,
        Some(Corner::SmallRounded) => DWMWCP_ROUNDSMALL,
    };
    set(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &preference);
}

pub fn is_layered(hwnd: Hwnd) -> bool {
    window::styles(hwnd).ex_style & WS_EX_LAYERED.0 != 0
}

fn set_style(
    hwnd: Hwnd,
    index: windows::Win32::UI::WindowsAndMessaging::WINDOW_LONG_PTR_INDEX,
    value: u32,
) {
    // A hung window would hang this call with it.
    if window::is_hung(hwnd) {
        return;
    }
    // SAFETY: only style bits change. The previous value may be zero, so a
    // zero return does not tell success from failure.
    unsafe { SetWindowLongPtrW(window::raw(hwnd), index, value as isize) };
}

/// Makes the window `alpha` opaque, adding `WS_EX_LAYERED` if needed.
pub fn opacity(hwnd: Hwnd, alpha: u8) {
    if !is_layered(hwnd) {
        set_style(
            hwnd,
            GWL_EXSTYLE,
            window::styles(hwnd).ex_style | WS_EX_LAYERED.0,
        );
    }
    // SAFETY: no pointers.
    let result =
        unsafe { SetLayeredWindowAttributes(window::raw(hwnd), COLORREF(0), alpha, LWA_ALPHA) };
    if let Err(error) = result {
        log::debug!("SetLayeredWindowAttributes {:#x}: {error}", hwnd.0);
    }
}

/// Takes away a `WS_EX_LAYERED` that [`opacity`] added.
pub fn unlayer(hwnd: Hwnd) {
    set_style(
        hwnd,
        GWL_EXSTYLE,
        window::styles(hwnd).ex_style & !WS_EX_LAYERED.0,
    );
}

pub fn has_caption(hwnd: Hwnd) -> bool {
    window::styles(hwnd).caption()
}

/// Shows or removes the title bar and redraws the frame.
pub fn caption(hwnd: Hwnd, shown: bool) {
    let style = window::styles(hwnd).style;
    let style = if shown {
        style | WS_CAPTION.0
    } else {
        style & !WS_CAPTION.0
    };
    set_style(hwnd, GWL_STYLE, style);
    // SAFETY: only the frame is recalculated.
    let result = unsafe {
        SetWindowPos(
            window::raw(hwnd),
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED
                | SWP_NOMOVE
                | SWP_NOSIZE
                | SWP_NOZORDER
                | SWP_NOOWNERZORDER
                | SWP_NOACTIVATE
                | SWP_ASYNCWINDOWPOS,
        )
    };
    if let Err(error) = result {
        log::debug!("frame change {:#x}: {error}", hwnd.0);
    }
}
