//! Borders thicker than Windows draws (T35, D19): for each window, four thin
//! click-through layered windows along its edges, just inside them. Each holds
//! a bitmap the size of its strip, redrawn only when the window's size or the
//! colour changes; a move only moves them.

#![allow(unsafe_code)]

use windows::Win32::UI::WindowsAndMessaging::{
    GW_HWNDPREV, GetWindow, HWND_TOP, SWP_NOACTIVATE, SWP_NOSIZE, SetWindowPos,
};
use wyndow_core::geom::Rect;

use crate::sign::{self, Drawn, Rgba};
use crate::window::{self, Hwnd};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Border {
    /// The window it goes around.
    pub target: Hwnd,
    /// That window's visual rect.
    pub rect: Rect,
    pub color: Rgba,
    pub width: i32,
    /// Of the outer corners.
    pub radius: i32,
}

/// The top, bottom, left and right strips of a border around a `w` × `h` rect,
/// relative to it. The top and bottom hold the corners.
pub fn strips(w: i32, h: i32, width: i32, radius: i32) -> [Rect; 4] {
    let cap = width.max(radius).min(h / 2).max(0);
    let width = width.min(w / 2).max(0);
    let side = (h - 2 * cap).max(0);
    [
        Rect::new(0, 0, w, cap),
        Rect::new(0, h - cap, w, cap),
        Rect::new(0, cap, width, side),
        Rect::new(w - width, cap, width, side),
    ]
}

/// How much of the pixel at `x`, `y` a rounded rect covers, 0 to 1.
fn covered(x: f32, y: f32, w: f32, h: f32, radius: f32) -> f32 {
    // Distance outside the rect, negative inside, from the pixel's centre.
    let across = (x - w / 2.0).abs() - (w / 2.0 - radius);
    let down = (y - h / 2.0).abs() - (h / 2.0 - radius);
    let corner = (across.max(0.0).powi(2) + down.max(0.0).powi(2)).sqrt();
    let distance = corner + across.max(down).min(0.0) - radius;
    (0.5 - distance).clamp(0.0, 1.0)
}

/// The opacity, 0 to 1, of the border's pixel at `x`, `y` of a `w` × `h` rect.
pub fn coverage(x: i32, y: i32, w: i32, h: i32, width: i32, radius: i32) -> f32 {
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let radius = radius.min(w / 2).min(h / 2).max(0);
    let outer = covered(px, py, w as f32, h as f32, radius as f32);
    let (inner_w, inner_h) = (w - 2 * width, h - 2 * width);
    let inner = if inner_w > 0 && inner_h > 0 {
        covered(
            px - width as f32,
            py - width as f32,
            inner_w as f32,
            inner_h as f32,
            (radius - width).max(0) as f32,
        )
    } else {
        0.0
    };
    (outer - inner).clamp(0.0, 1.0)
}

/// One window's border on screen.
pub(crate) struct Frame {
    border: Border,
    strips: Vec<Drawn>,
}

impl Frame {
    pub(crate) fn new(border: Border) -> Frame {
        let Border {
            rect,
            color: [red, green, blue, alpha],
            width,
            radius,
            ..
        } = border;
        let drawn = strips(rect.w, rect.h, width, radius)
            .into_iter()
            .filter(|strip| strip.w > 0 && strip.h > 0)
            .filter_map(|strip| {
                let area = Rect::new(rect.x + strip.x, rect.y + strip.y, strip.w, strip.h);
                sign::paint(area, |x, y| {
                    let share = coverage(strip.x + x, strip.y + y, rect.w, rect.h, width, radius);
                    [red, green, blue, (f32::from(alpha) * share).round() as u8]
                })
            })
            .collect();
        let frame = Frame {
            border,
            strips: drawn,
        };
        frame.restack();
        frame
    }

    /// Takes on `wanted`: moved where only the place differs, else redrawn.
    pub(crate) fn update(mut self, wanted: Border) -> Frame {
        let was = self.border;
        if was == wanted {
            return self;
        }
        let moved = Border {
            rect: Rect::new(was.rect.x, was.rect.y, wanted.rect.w, wanted.rect.h),
            ..wanted
        };
        if moved != was {
            return Frame::new(wanted);
        }
        let offsets = strips(wanted.rect.w, wanted.rect.h, wanted.width, wanted.radius)
            .into_iter()
            .filter(|strip| strip.w > 0 && strip.h > 0);
        for (drawn, strip) in self.strips.iter().zip(offsets) {
            let (x, y) = (wanted.rect.x + strip.x, wanted.rect.y + strip.y);
            // SAFETY: our own window; only its place changes.
            let _ = unsafe {
                SetWindowPos(
                    drawn.window(),
                    None,
                    x,
                    y,
                    0,
                    0,
                    SWP_NOACTIVATE
                        | SWP_NOSIZE
                        | windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER,
                )
            };
        }
        self.border = wanted;
        self
    }

    /// Puts the strips just above their window.
    pub(crate) fn restack(&self) {
        let target = window::raw(self.border.target);
        for drawn in &self.strips {
            // SAFETY: a query, then a z-order change of our own window.
            unsafe {
                let above = GetWindow(target, GW_HWNDPREV).ok();
                // Already there: the window above the target is this strip.
                if above == Some(drawn.window()) {
                    continue;
                }
                let _ = SetWindowPos(
                    drawn.window(),
                    Some(above.unwrap_or(HWND_TOP)),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE
                        | SWP_NOSIZE
                        | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE,
                );
            }
        }
    }

    pub(crate) fn target(&self) -> Hwnd {
        self.border.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strips_ring_the_window_without_overlapping() {
        let [top, bottom, left, right] = strips(200, 100, 3, 8);
        assert_eq!(top, Rect::new(0, 0, 200, 8));
        assert_eq!(bottom, Rect::new(0, 92, 200, 8));
        assert_eq!(left, Rect::new(0, 8, 3, 84));
        assert_eq!(right, Rect::new(197, 8, 3, 84));
    }

    #[test]
    fn coverage_follows_the_rounded_corners() {
        let at = |x, y| coverage(x, y, 200, 100, 3, 8);
        // Outside the corner, on the straight edge, and inside the window.
        assert_eq!(at(0, 0), 0.0);
        assert_eq!(at(100, 0), 1.0);
        assert_eq!(at(100, 2), 1.0);
        assert_eq!(at(100, 3), 0.0);
        assert_eq!(at(0, 50), 1.0);
        assert_eq!(at(100, 50), 0.0);
        // On the arc: neither empty nor full.
        assert!((0..8).any(|x| (0.05..0.95).contains(&at(x, 2))));
    }
}
