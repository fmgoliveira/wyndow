//! The window of the workspace preview (T40): one top-most window over a
//! monitor's work area, with live thumbnails that DWM composes. Nothing runs
//! while it is up. It belongs to the Events thread.

#![allow(unsafe_code)]

use std::cell::RefCell;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, InvalidateRect, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, MA_NOACTIVATE, RegisterClassW,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, WM_MOUSEACTIVATE, WM_PAINT, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::w;
use wyndow_core::geom::Rect;
use wyndow_core::preview::Part;

use crate::dwm;
use crate::thumbnail::Thumbnail;
use crate::window::{self, Hwnd};

pub type Fill = (Rect, (u8, u8, u8));

#[derive(Clone, Debug, PartialEq)]
pub struct Overview {
    /// On screen.
    pub area: Rect,
    /// Rects relative to `area` and their colours, painted in order; the first
    /// is usually the whole of it.
    pub fills: Vec<Fill>,
    /// Over the fills: the window, where, and which part of it.
    pub thumbnails: Vec<(Hwnd, Rect, Part)>,
}

/// The overview on screen.
pub(crate) struct Open {
    window: HWND,
    wanted: Overview,
    thumbnails: Vec<Thumbnail>,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.thumbnails.clear();
        // SAFETY: the window belongs to this thread.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

thread_local! {
    /// What the window paints.
    static FILLS: RefCell<Vec<Fill>> = const { RefCell::new(Vec::new()) };
}

/// The part of `source`'s visible frame that `part` names, relative to its
/// window rect.
fn crop(source: Hwnd, part: Part) -> Option<Rect> {
    let frame = window::frame_bounds(source)?;
    let (width, height) = part.of;
    let along = |value: i32, real: i32, logical: i32| {
        (i64::from(value) * i64::from(real) / i64::from(logical.max(1))) as i32
    };
    Some(Rect::new(
        frame.visual.x - frame.window.x + along(part.shown.x, frame.visual.w, width),
        frame.visual.y - frame.window.y + along(part.shown.y, frame.visual.h, height),
        along(part.shown.w, frame.visual.w, width),
        along(part.shown.h, frame.visual.h, height),
    ))
}

fn new_window(area: Rect) -> Option<HWND> {
    let class = w!("wyndow.overview");
    // SAFETY: the class procedure and strings are static.
    let window = unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        // Failure means the class exists already.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        });
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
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
        )
    };
    match window {
        Ok(window) => {
            dwm::no_transitions(window::wrap(window));
            Some(window)
        }
        Err(error) => {
            log::warn!("no workspace preview: {error}");
            None
        }
    }
}

/// Opens, redraws or closes the overview. The window procedure runs during
/// these calls.
pub(crate) fn apply(had: Option<Open>, wanted: Option<&Overview>) -> Option<Open> {
    let wanted = wanted?;
    let mut open = match had {
        Some(open) if open.wanted == *wanted => return Some(open),
        Some(open) if open.wanted.area == wanted.area => open,
        _ => Open {
            window: new_window(wanted.area)?,
            wanted: wanted.clone(),
            thumbnails: Vec::new(),
        },
    };
    open.wanted = wanted.clone();
    FILLS.with_borrow_mut(|fills| fills.clone_from(&wanted.fills));
    let area = wanted.area;
    // SAFETY: our own window.
    unsafe {
        let _ = SetWindowPos(
            open.window,
            Some(HWND_TOPMOST),
            area.x,
            area.y,
            area.w,
            area.h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(Some(open.window), None, false);
    }
    // Registered anew, in drawing order. The old ones go once these are shown.
    let thumbnails = wanted
        .thumbnails
        .iter()
        .filter_map(|&(source, destination, part)| {
            let from = crop(source, part)?;
            let thumbnail = Thumbnail::register_into(open.window, source)?;
            thumbnail.show(destination, from, u8::MAX);
            Some(thumbnail)
        })
        .collect();
    open.thumbnails = thumbnails;
    Some(open)
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        // A click on it goes nowhere.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            // SAFETY: our own window; the context is used between Begin and
            // End, and each brush is deleted once used.
            unsafe {
                let context = BeginPaint(hwnd, &mut paint);
                FILLS.with_borrow(|fills| {
                    for &(rect, (red, green, blue)) in fills {
                        let color = u32::from(red) | u32::from(green) << 8 | u32::from(blue) << 16;
                        let brush = CreateSolidBrush(COLORREF(color));
                        let target = windows::Win32::Foundation::RECT {
                            left: rect.x,
                            top: rect.y,
                            right: rect.right(),
                            bottom: rect.bottom(),
                        };
                        FillRect(context, &target, brush);
                        let _ = DeleteObject(brush.into());
                    }
                });
                let _ = EndPaint(hwnd, &paint);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    // SAFETY: forwards the arguments unchanged.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}
