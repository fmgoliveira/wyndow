//! The mouse on the workspace preview (T48). Its own windows report it, so
//! there is no hook, and nothing runs while the mouse is still. A dragged
//! window is one of the preview's own, moved with the cursor: no other is
//! touched, and nothing is allocated per move. Events thread only.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetMessagePos, GetSystemMetrics, HWND_TOPMOST, SM_CXDRAG, SM_CYDRAG, SW_HIDE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, ShowWindow,
    WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
};
use wyndow_core::geom::{Point, Rect};
use wyndow_core::preview::{Pointer, card};

use crate::dwm::{self, Corner};
use crate::sign::{self, Drawn, Sign};
use crate::window::{self, Hwnd};

/// What Core lets be dragged, and what that would do where. Rects are relative
/// to the overview.
#[derive(Debug, PartialEq)]
pub struct Drag {
    pub source: Hwnd,
    /// The first holding the cursor counts.
    pub zones: Vec<DragZone>,
    /// How far the highlight reaches beyond a card, and its colour.
    pub edge: i32,
    pub ring: (u8, u8, u8),
}

#[derive(Clone, Debug, PartialEq)]
pub struct DragZone {
    pub hit: Rect,
    /// The card to highlight.
    pub card: Option<Rect>,
    /// Where the window would land.
    pub preview: Option<Sign>,
}

/// The preview's windows a drag works with.
pub(crate) struct Parts {
    /// The dragged window's, and where it is on screen.
    pub dragged: (HWND, Rect),
    /// Each card's rect, relative to the overview, and window.
    pub cards: Vec<(Rect, HWND)>,
    /// The highlight, not yet shown.
    pub ring: crate::overview::Pane,
    pub corner: Corner,
}

struct Carry {
    drag: Arc<Drag>,
    parts: Parts,
    /// Where in the dragged window the cursor took hold.
    grab: (i32, i32),
    /// The zone shown.
    zone: Option<usize>,
    preview: Option<Drawn>,
}

struct Press {
    /// Screen coordinates.
    start: Point,
    dragging: bool,
}

type Sink = Rc<dyn Fn(Pointer)>;

#[derive(Default)]
struct State {
    sink: Option<Sink>,
    /// The overview on screen.
    area: Rect,
    press: Option<Press>,
    carry: Option<Carry>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// `sink` is told what the mouse does.
pub(crate) fn listen(sink: impl Fn(Pointer) + 'static) {
    STATE.with_borrow_mut(|state| state.sink = Some(Rc::new(sink)));
}

/// The overview's windows are about to change or go: forgets the press.
pub(crate) fn reset(area: Rect) {
    let (held, carry) = STATE.with_borrow_mut(|state| {
        state.area = area;
        (state.press.take(), state.carry.take())
    });
    drop(carry);
    if held.is_some() {
        release();
    }
}

/// Whether a drag waits to be told what it may do.
pub(crate) fn waiting() -> bool {
    STATE.with_borrow(|state| {
        state.carry.is_none() && state.press.as_ref().is_some_and(|press| press.dragging)
    })
}

/// Takes hold of the dragged window.
pub(crate) fn carry(drag: Arc<Drag>, parts: Parts) {
    STATE.with_borrow_mut(|state| {
        let Some(press) = state.press.as_ref().filter(|press| press.dragging) else {
            return;
        };
        let (window, home) = parts.dragged;
        let grab = (press.start.x - home.x, press.start.y - home.y);
        // SAFETY: our own window, raised over the other cards and windows.
        unsafe {
            let _ = SetWindowPos(
                window,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
        state.carry = Some(Carry {
            drag,
            parts,
            grab,
            zone: None,
            preview: None,
        });
    });
    let mut at = POINT::default();
    // SAFETY: the pointer is to a local.
    if unsafe { GetCursorPos(&mut at) }.is_ok() {
        follow(Point { x: at.x, y: at.y });
    }
}

/// Core no longer has a drag: the window goes back to its place.
pub(crate) fn dropped() {
    let carry = STATE.with_borrow_mut(|state| {
        // A press made since is another drag's.
        state.carry.take().inspect(|_| state.press = None)
    });
    if let Some(carry) = carry {
        go_home(&carry);
        release();
    }
}

fn release() {
    // SAFETY: no arguments; fails if nothing is captured.
    let _ = unsafe { ReleaseCapture() };
}

fn move_to(window: HWND, x: i32, y: i32) {
    // SAFETY: our own window.
    unsafe {
        let _ = SetWindowPos(
            window,
            None,
            x,
            y,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
        );
    }
}

fn go_home(carry: &Carry) {
    let (window, home) = carry.parts.dragged;
    move_to(window, home.x, home.y);
}

/// Puts the dragged window under the cursor and shows what a drop would do.
fn follow(cursor: Point) {
    STATE.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else {
            return;
        };
        let area = state.area;
        if state.press.is_none() {
            return;
        }
        let Some(carry) = state.carry.as_mut() else {
            return;
        };
        move_to(
            carry.parts.dragged.0,
            cursor.x - carry.grab.0,
            cursor.y - carry.grab.1,
        );
        let at = Point {
            x: cursor.x - area.x,
            y: cursor.y - area.y,
        };
        let zone = carry.drag.zones.iter().position(|z| z.hit.contains(at));
        if zone != carry.zone {
            show_zone(carry, area, zone);
        }
    });
}

fn show_zone(carry: &mut Carry, area: Rect, zone: Option<usize>) {
    let drag = carry.drag.clone();
    let of = |at: Option<usize>| at.map(|at| &drag.zones[at]);
    let (had, now) = (of(carry.zone), of(zone));
    carry.zone = zone;
    let highlighted = now.and_then(|z| z.card);
    if highlighted != had.and_then(|z| z.card) {
        let ring = carry.parts.ring.window;
        let under = highlighted
            .and_then(|wanted| carry.parts.cards.iter().find(|(rect, _)| *rect == wanted));
        match under {
            Some(&(rect, over)) if drag.edge > 0 => {
                let rect = card(rect, drag.edge);
                dwm::corner(window::wrap(ring), Some(carry.parts.corner));
                crate::overview::place(
                    &carry.parts.ring,
                    Rect::new(area.x + rect.x, area.y + rect.y, rect.w, rect.h),
                    over,
                );
            }
            // SAFETY: our own window.
            _ => unsafe {
                let _ = ShowWindow(ring, SW_HIDE);
            },
        }
    }
    let preview = now.and_then(|z| z.preview.as_ref());
    if preview != had.and_then(|z| z.preview.as_ref()) {
        carry.preview = preview.and_then(sign::draw);
    }
}

fn emit(pointer: Pointer) {
    let sink = STATE.with_borrow(|state| state.sink.clone());
    if let Some(sink) = sink {
        sink(pointer);
    }
}

/// Where the message being handled was, on screen.
fn message_point() -> Point {
    // SAFETY: no arguments.
    let packed = unsafe { GetMessagePos() };
    Point {
        x: i32::from(packed as u16 as i16),
        y: i32::from((packed >> 16) as u16 as i16),
    }
}

fn relative(point: Point, area: Rect) -> Point {
    Point {
        x: point.x - area.x,
        y: point.y - area.y,
    }
}

/// The mouse messages of the preview's windows. True if it was one.
pub(crate) fn message(hwnd: HWND, message: u32) -> bool {
    match message {
        WM_LBUTTONDOWN => {
            // SAFETY: our own window.
            unsafe { SetCapture(hwnd) };
            STATE.with_borrow_mut(|state| {
                state.press = Some(Press {
                    start: message_point(),
                    dragging: false,
                });
            });
        }
        WM_MOUSEMOVE => {
            let at = message_point();
            // SAFETY: no pointers.
            let (dx, dy) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
            let (started, area) = STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else {
                    return (None, Rect::default());
                };
                let area = state.area;
                let started = state.press.as_mut().and_then(|press| {
                    let far =
                        (at.x - press.start.x).abs() > dx || (at.y - press.start.y).abs() > dy;
                    (!press.dragging && far).then(|| {
                        press.dragging = true;
                        press.start
                    })
                });
                (started, area)
            });
            match started {
                Some(start) => emit(Pointer::DragStart(relative(start, area))),
                None => follow(at),
            }
        }
        WM_LBUTTONUP => {
            let at = message_point();
            let taken = STATE.with_borrow_mut(|state| {
                // The dragged window stays where it is until Core answers.
                if let Some(carry) = state.carry.as_mut() {
                    carry.preview = None;
                    carry.zone = None;
                    // SAFETY: our own window.
                    let _ = unsafe { ShowWindow(carry.parts.ring.window, SW_HIDE) };
                }
                state.press.take().map(|press| (press.dragging, state.area))
            });
            release();
            if let Some((dragging, area)) = taken {
                let at = relative(at, area);
                emit(if dragging {
                    Pointer::Drop(at)
                } else {
                    Pointer::Click(at)
                });
            }
        }
        WM_CAPTURECHANGED => {
            // Taken from us: our own release has no press left by now.
            let (press, carry) = STATE.with(|state| {
                state.try_borrow_mut().map_or((None, None), |mut state| {
                    let press = state.press.take();
                    let carry = press.as_ref().and_then(|_| state.carry.take());
                    (press, carry)
                })
            });
            if let Some(carry) = carry {
                go_home(&carry);
            }
            if press.is_some_and(|press| press.dragging) {
                emit(Pointer::Cancel);
            }
        }
        _ => return false,
    }
    true
}
