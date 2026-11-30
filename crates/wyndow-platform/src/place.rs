//! One `DeferWindowPos` batch per layout.

#![allow(unsafe_code)]

use windows::Win32::UI::WindowsAndMessaging::{
    BeginDeferWindowPos, DeferWindowPos, EndDeferWindowPos, IsHungAppWindow, SET_WINDOW_POS_FLAGS,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos,
};
use wyndow_core::geom::Rect;

use crate::monitor;
use crate::window::{self, Hwnd};

const FLAGS: SET_WINDOW_POS_FLAGS =
    SET_WINDOW_POS_FLAGS(SWP_NOACTIVATE.0 | SWP_NOZORDER.0 | SWP_NOOWNERZORDER.0);

#[derive(Clone, Copy, Debug)]
pub struct Move {
    pub hwnd: Hwnd,
    /// The rect passed to `SetWindowPos`.
    pub outer: Rect,
    /// The visible frame asked for.
    pub target: Rect,
    /// It crosses to a monitor of another DPI.
    rescaled: bool,
}

/// Collects moves, then applies them together. Reuse it: `push` does not
/// allocate below the initial capacity.
pub struct Batch {
    moves: Vec<Move>,
}

impl Default for Batch {
    fn default() -> Self {
        Self::new()
    }
}

impl Batch {
    pub fn new() -> Batch {
        Batch {
            moves: Vec::with_capacity(64),
        }
    }

    /// Queues `hwnd` so that its visible frame becomes `target`. Returns the
    /// move, or `None` if it is already there or the window is gone.
    pub fn push(&mut self, hwnd: Hwnd, target: Rect) -> Option<Move> {
        // A maximized or minimized window ignores its rect until restored.
        let restoring = window::is_maximized(hwnd) || window::is_minimized(hwnd);
        if restoring {
            window::restore_down_now(hwnd);
        }
        let frame = window::frame_bounds(hwnd)?;
        if !restoring && frame.visual == target {
            return None;
        }
        let queued = Move {
            hwnd,
            outer: frame.outer_for(target),
            target,
            rescaled: monitor::dpi_at(frame.visual) != monitor::dpi_at(target),
        };
        self.moves.push(queued);
        Some(queued)
    }

    pub fn is_empty(&self) -> bool {
        self.moves.is_empty()
    }

    /// Moves the queued windows. `correcting` is told of each second move,
    /// before it is made.
    pub fn apply(&mut self, mut correcting: impl FnMut(Move)) {
        // A hung window would stall the whole batch: it moves when it wakes.
        self.moves.retain(|queued| {
            // SAFETY: plain query.
            let hung = unsafe { IsHungAppWindow(window::raw(queued.hwnd)) }.as_bool();
            if hung {
                move_one(*queued, FLAGS | SWP_ASYNCWINDOWPOS);
            }
            !hung
        });
        if self.moves.is_empty() {
            return;
        }
        if !self.apply_together() {
            for queued in &self.moves {
                move_one(*queued, FLAGS);
            }
        }
        // A window that changed DPI has invisible borders of another width,
        // and may have resized itself on the way: place it once more.
        for queued in self.moves.iter().filter(|queued| queued.rescaled) {
            let Some(frame) = window::frame_bounds(queued.hwnd) else {
                continue;
            };
            if frame.visual == queued.target {
                continue;
            }
            let again = Move {
                outer: frame.outer_for(queued.target),
                ..*queued
            };
            correcting(again);
            move_one(again, FLAGS);
        }
        self.moves.clear();
    }

    fn apply_together(&self) -> bool {
        // SAFETY: the handle returned by each call is passed to the next, and a
        // failed `DeferWindowPos` frees the batch, so it is not used again.
        unsafe {
            let Ok(mut batch) = BeginDeferWindowPos(self.moves.len() as i32) else {
                return false;
            };
            for queued in &self.moves {
                let Rect { x, y, w, h } = queued.outer;
                match DeferWindowPos(batch, window::raw(queued.hwnd), None, x, y, w, h, FLAGS) {
                    Ok(next) => batch = next,
                    Err(error) => {
                        log::warn!("DeferWindowPos {:#x}: {error}", queued.hwnd.0);
                        return false;
                    }
                }
            }
            match EndDeferWindowPos(batch) {
                Ok(()) => true,
                Err(error) => {
                    log::warn!("EndDeferWindowPos: {error}");
                    false
                }
            }
        }
    }
}

/// Moves a window one frame of a `set-animation direct` move, without waiting
/// for it. `expecting` is told the rect first. Does nothing to a hung window.
pub fn glide(hwnd: Hwnd, target: Rect, expecting: impl FnOnce(Rect)) {
    if window::is_hung(hwnd) {
        return;
    }
    let Some(frame) = window::frame_bounds(hwnd) else {
        return;
    };
    if frame.visual == target {
        return;
    }
    let outer = frame.outer_for(target);
    expecting(outer);
    move_one(
        Move {
            hwnd,
            outer,
            target,
            rescaled: false,
        },
        FLAGS | SWP_ASYNCWINDOWPOS,
    );
}

fn move_one(queued: Move, flags: SET_WINDOW_POS_FLAGS) {
    let Rect { x, y, w, h } = queued.outer;
    // SAFETY: plain call.
    let result = unsafe { SetWindowPos(window::raw(queued.hwnd), None, x, y, w, h, flags) };
    if let Err(error) = result {
        log::warn!("SetWindowPos {:#x}: {error}", queued.hwnd.0);
    }
}
