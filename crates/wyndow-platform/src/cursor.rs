//! The mouse cursor.

#![allow(unsafe_code)]

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos, WindowFromPoint};
use wyndow_core::geom::Point;

use crate::window::{self, Hwnd};

pub fn position() -> Option<Point> {
    let mut point = POINT::default();
    // SAFETY: the out pointer is a local.
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some(Point {
        x: point.x,
        y: point.y,
    })
}

pub fn set_position(point: Point) {
    // SAFETY: no pointers.
    if let Err(error) = unsafe { SetCursorPos(point.x, point.y) } {
        log::debug!("SetCursorPos: {error}");
    }
}

/// The top-level window under `point`.
pub fn window_at(point: Point) -> Option<Hwnd> {
    // SAFETY: no pointers.
    let hit = unsafe {
        WindowFromPoint(POINT {
            x: point.x,
            y: point.y,
        })
    };
    (!hit.0.is_null()).then(|| window::root(window::wrap(hit)))
}
