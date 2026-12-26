//! The workspace preview (T40): top-most windows over a monitor's work area.
//! A backdrop, blurred by DWM; a card for each workspace; and a window for
//! each of theirs with a live thumbnail. DWM rounds them and composes it all,
//! so nothing runs while they are up. They belong to the Events thread.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, HDC};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect,
    GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, LoadCursorW, MA_NOACTIVATE, RegisterClassW,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, WM_ERASEBKGND,
    WM_MOUSEACTIVATE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{s, w};
use wyndow_core::anim::{Motion, Timeline};
use wyndow_core::geom::Rect;
use wyndow_core::preview::{Part, between};

use crate::composition;
use crate::dwm::{self, Corner};
use crate::overlay::Overlay;
use crate::overview_pointer::{self as pointer, Drag, Parts};
use crate::thumbnail::Thumbnail;
use crate::touchpad::Finger;
use crate::window::{self, Hwnd};

pub type Rgb = (u8, u8, u8);

#[derive(Clone, Debug, PartialEq)]
pub struct Overview {
    /// On screen. The other rects are relative to it.
    pub area: Rect,
    /// The backdrop's colour and opacity.
    pub tint: (Rgb, u8),
    /// Whether what is behind shows through the backdrop, blurred.
    pub blur: bool,
    pub corner: Corner,
    /// Plain panels, bottom first.
    pub cards: Vec<(Rect, Rgb)>,
    /// Over the cards: the window, where, and which part of it.
    pub thumbnails: Vec<(Hwnd, Rect, Part)>,
    /// The displayed workspace's screen: it opens from filling the area and
    /// closes back to it.
    pub screen: Rect,
    /// Where each of `thumbnails` is before zooming out: the window's own
    /// place for those on screen.
    pub starts: Vec<Rect>,
    /// `None` appears or goes at once.
    pub opening: Option<Motion>,
    pub closing: Option<Motion>,
}

/// One window of ours; destroyed on drop.
pub(crate) struct Pane {
    pub(crate) window: HWND,
    /// Dropped before its window.
    thumbnail: Option<Thumbnail>,
}

impl Drop for Pane {
    fn drop(&mut self) {
        self.thumbnail = None;
        // SAFETY: the window belongs to this thread.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

/// The overview on screen.
pub(crate) struct Open {
    wanted: Overview,
    /// Dropped after the panes over it.
    panes: Vec<Pane>,
    /// Each card's rect and window.
    cards: Vec<(Rect, HWND)>,
    /// Each thumbnail's source, window, and place on screen.
    windows: Vec<(Hwnd, HWND, Rect)>,
    backdrop: Pane,
}

fn colorref((red, green, blue): Rgb) -> u32 {
    u32::from(red) | u32::from(green) << 8 | u32::from(blue) << 16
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

/// A window at `area` on screen painted `color`, not yet shown.
fn new_pane(area: Rect, color: u32) -> Option<Pane> {
    let class = w!("wyndow.overview");
    // SAFETY: the class procedure and strings are static.
    let window = unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        // Failure means the class exists already.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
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
            // SAFETY: our own window; the colour is read when it is erased.
            unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, color as isize) };
            dwm::no_transitions(window::wrap(window));
            dwm::no_border(window::wrap(window));
            Some(Pane {
                window,
                thumbnail: None,
            })
        }
        Err(error) => {
            log::warn!("no workspace preview: {error}");
            None
        }
    }
}

/// Puts a pane above those shown before it.
fn show(pane: &Pane, area: Rect) {
    place(pane, area, HWND_TOPMOST);
}

/// Shows a pane at `area`, just under `above` in the z-order.
pub(crate) fn place(pane: &Pane, area: Rect, above: HWND) {
    // SAFETY: our own window.
    unsafe {
        let _ = SetWindowPos(
            pane.window,
            Some(above),
            area.x,
            area.y,
            area.w,
            area.h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

/// Has DWM blur what is behind `window`, under `tint`. There is no public call
/// that does this for a window that never has the focus (D21).
fn acrylic(window: HWND, (color, alpha): (Rgb, u8)) -> bool {
    #[repr(C)]
    struct Policy {
        state: u32,
        flags: u32,
        gradient: u32,
        animation: u32,
    }
    #[repr(C)]
    struct Data {
        attribute: u32,
        data: *mut c_void,
        size: usize,
    }
    type Set = unsafe extern "system" fn(HWND, *mut Data) -> i32;
    const ACCENT_POLICY: u32 = 19;
    const ACRYLIC: u32 = 4;
    let mut policy = Policy {
        state: ACRYLIC,
        flags: 0,
        gradient: u32::from(alpha.max(1)) << 24 | colorref(color),
        animation: 0,
    };
    let mut data = Data {
        attribute: ACCENT_POLICY,
        data: (&raw mut policy).cast(),
        size: size_of::<Policy>(),
    };
    // SAFETY: the export has this signature on every Windows 11, and the
    // structs outlive the call.
    unsafe {
        let Ok(user32) = GetModuleHandleW(w!("user32.dll")) else {
            return false;
        };
        let Some(address) = GetProcAddress(user32, s!("SetWindowCompositionAttribute")) else {
            return false;
        };
        let set: Set = std::mem::transmute(address);
        set(window, &mut data) != 0
    }
}

/// Shown on top, or just under `under`.
fn backdrop(wanted: &Overview, under: Option<HWND>) -> Option<Pane> {
    let (color, _) = wanted.tint;
    let pane = new_pane(wanted.area, colorref(color))?;
    if wanted.blur {
        if acrylic(pane.window, wanted.tint) {
            // Black drawn by GDI is clear, which lets the blur through.
            // SAFETY: our own window.
            unsafe { SetWindowLongPtrW(pane.window, GWLP_USERDATA, 0) };
        } else {
            log::warn!("no blur behind the workspace preview; it is plain");
        }
    }
    match under {
        Some(above) => place(&pane, wanted.area, above),
        None => show(&pane, wanted.area),
    }
    Some(pane)
}

/// The cards and thumbnails, bottom first, and where the mouse finds them.
#[derive(Default)]
struct Panes {
    all: Vec<Pane>,
    cards: Vec<(Rect, HWND)>,
    windows: Vec<(Hwnd, HWND, Rect)>,
}

impl Panes {
    fn open(self, wanted: &Overview, backdrop: Pane) -> Open {
        Open {
            wanted: wanted.clone(),
            panes: self.all,
            cards: self.cards,
            windows: self.windows,
            backdrop,
        }
    }
}

fn panes(wanted: &Overview) -> Panes {
    let area = wanted.area;
    let on_screen = |rect: Rect| Rect::new(area.x + rect.x, area.y + rect.y, rect.w, rect.h);
    let mut panes = Panes {
        all: Vec::with_capacity(wanted.cards.len() + wanted.thumbnails.len()),
        ..Panes::default()
    };
    for &(rect, color) in &wanted.cards {
        let rect = on_screen(rect);
        if let Some(pane) = new_pane(rect, colorref(color)) {
            dwm::corner(window::wrap(pane.window), Some(wanted.corner));
            show(&pane, rect);
            let relative = Rect::new(rect.x - area.x, rect.y - area.y, rect.w, rect.h);
            panes.cards.push((relative, pane.window));
            panes.all.push(pane);
        }
    }
    for &(source, destination, part) in &wanted.thumbnails {
        let Some(from) = crop(source, part) else {
            continue;
        };
        let rect = on_screen(destination);
        let behind = wanted.cards.last().map_or(0, |(_, color)| colorref(*color));
        let Some(mut pane) = new_pane(rect, behind) else {
            continue;
        };
        dwm::corner(window::wrap(pane.window), Some(wanted.corner));
        pane.thumbnail = Thumbnail::register_into(pane.window, source);
        if let Some(thumbnail) = &pane.thumbnail {
            thumbnail.show(Rect::new(0, 0, rect.w, rect.h), from, u8::MAX);
        }
        show(&pane, rect);
        panes.windows.push((source, pane.window, rect));
        panes.all.push(pane);
    }
    panes
}

/// One thumbnail of the zoom.
struct Moving {
    thumbnail: Thumbnail,
    /// Closed and open, relative to the overview.
    ends: (Rect, Rect),
    /// What of the source it shows.
    from: Rect,
}

/// The overview in motion: thumbnails alone, all in one window, so that each
/// frame changes them together and no window is moved or repainted. Cards and
/// rounded corners come once it rests.
struct Zoom {
    /// Dropped before the overlay they are drawn into.
    moving: Vec<Moving>,
    overlay: Overlay,
}

impl Zoom {
    /// Transparent until [`Zoom::frame`].
    fn new(wanted: &Overview) -> Option<Zoom> {
        let overlay = Overlay::new(wanted.area)
            .inspect_err(|error| log::warn!("no overview animation: {error}"))
            .ok()?;
        let mut moving = Vec::with_capacity(wanted.thumbnails.len());
        for (&(source, destination, part), &start) in wanted.thumbnails.iter().zip(&wanted.starts) {
            let Some(from) = crop(source, part) else {
                continue;
            };
            moving.extend(
                Thumbnail::register(&overlay, source).map(|thumbnail| Moving {
                    thumbnail,
                    ends: (start, destination),
                    from,
                }),
            );
        }
        Some(Zoom { moving, overlay })
    }

    /// Draws it `progress` of the way open. What is outside the area is cut
    /// off.
    fn frame(&self, progress: f64) {
        let area = self.overlay.area();
        for moving in &self.moving {
            let whole = between(moving.ends.0, moving.ends.1, progress);
            let (x, y) = (whole.x.max(0), whole.y.max(0));
            let (right, bottom) = (whole.right().min(area.w), whole.bottom().min(area.h));
            if right <= x || bottom <= y {
                moving.thumbnail.hide();
                continue;
            }
            let (width, height) = (right - x, bottom - y);
            let part = |value: i32, from: i32, to: i32| {
                (i64::from(value) * i64::from(to) / i64::from(from.max(1))) as i32
            };
            let source = Rect::new(
                moving.from.x + part(x - whole.x, whole.w, moving.from.w),
                moving.from.y + part(y - whole.y, whole.h, moving.from.h),
                part(width, whole.w, moving.from.w),
                part(height, whole.h, moving.from.h),
            );
            moving
                .thumbnail
                .show(Rect::new(x, y, width, height), source, u8::MAX);
        }
    }

    /// Moves from `from` to `to` of the way open, a frame at a time, setting
    /// off at `speed` of the way a second. It holds this thread for the few
    /// hundred milliseconds that takes.
    fn travel(&self, motion: Motion, from: f64, to: f64, speed: f64) {
        /// Progress in units a spring's rest threshold suits.
        const WHOLE: f64 = 1000.0;
        let period = composition::frame_period();
        let epoch = Instant::now();
        let mut timeline = Timeline::new(motion, [from * WHOLE], [from * WHOLE], 0.5, 0.0);
        timeline.release(motion, [to * WHOLE], [speed * WHOLE], 0.0);
        while !timeline.done() {
            composition::flush();
            let [value] = timeline.sample(epoch.elapsed().as_secs_f64(), period);
            self.frame(value / WHOLE);
        }
    }
}

/// The overview the fingers are opening or closing (T52).
pub(crate) struct Hand {
    zoom: Zoom,
    /// Under the zoom, over the screen as it was.
    backdrop: Pane,
    wanted: Overview,
    finger: Finger,
    /// How far open it was: 0 or 1.
    base: f64,
    shown: f64,
    catch_up: Duration,
    last: Instant,
}

impl Hand {
    /// Takes over the `open` overview to close it, or starts one.
    pub(crate) fn begin(
        open: Option<Open>,
        wanted: &Overview,
        finger: Finger,
        catch_up: Duration,
    ) -> Option<Hand> {
        pointer::reset(Rect::default());
        let zoom = Zoom::new(wanted)?;
        let base = if open.is_some() { 1.0 } else { 0.0 };
        zoom.frame(base);
        composition::flush();
        let backdrop = match open {
            // Its panes go, unseen under the zoom.
            Some(open) => open.backdrop,
            None => backdrop(wanted, Some(zoom.overlay.window))?,
        };
        let mut hand = Hand {
            zoom,
            backdrop,
            wanted: wanted.clone(),
            finger,
            base,
            shown: base,
            catch_up,
            last: Instant::now(),
        };
        hand.frame();
        Some(hand)
    }

    /// Draws it where the fingers are: up opens, down closes. Late, it catches
    /// up rather than jumps.
    pub(crate) fn frame(&mut self) {
        let target = (self.base - f64::from(self.finger.get())).clamp(0.0, 1.0);
        let now = Instant::now();
        let tau = self.catch_up.as_secs_f64();
        let elapsed = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        let part = if tau > 0.0 {
            1.0 - (-elapsed / tau).exp()
        } else {
            1.0
        };
        self.shown += (target - self.shown) * part;
        self.zoom.frame(self.shown);
    }

    /// Ends it open or closed, along its motion, or at once when `instant`.
    pub(crate) fn let_go(self, open: bool, speed: f64, instant: bool) -> Option<Open> {
        let (motion, to) = if open {
            (self.wanted.opening, 1.0)
        } else {
            (self.wanted.closing, 0.0)
        };
        if let Some(motion) = motion.filter(|_| !instant) {
            self.zoom.travel(motion, self.shown, to, speed);
        }
        if !open {
            drop(self.backdrop);
            composition::flush();
            return None;
        }
        pointer::reset(self.wanted.area);
        let panes = panes(&self.wanted);
        composition::flush();
        drop(self.zoom);
        Some(panes.open(&self.wanted, self.backdrop))
    }
}

/// Opens, redraws or closes the overview. It zooms into `closing` when that
/// is given, rather than into what is on screen.
pub(crate) fn apply(
    had: Option<Open>,
    wanted: Option<&Overview>,
    closing: Option<&Overview>,
) -> Option<Open> {
    let Some(wanted) = wanted else {
        if let Some(open) = had {
            pointer::reset(Rect::default());
            let last = closing.unwrap_or(&open.wanted);
            if let Some(motion) = last.closing
                && let Some(zoom) = Zoom::new(last)
            {
                // Over the panes, which then go unseen.
                zoom.frame(1.0);
                composition::flush();
                drop(open.panes);
                zoom.travel(motion, 1.0, 0.0, 0.0);
                // Now like the screen itself: the backdrop first.
                drop(open.backdrop);
                composition::flush();
            }
        }
        return None;
    };
    if let Some(open) = &had
        && open.wanted == *wanted
    {
        return had;
    }
    pointer::reset(wanted.area);
    if let Some(motion) = wanted.opening.filter(|_| had.is_none())
        && let Some(zoom) = Zoom::new(wanted)
    {
        zoom.frame(0.0);
        composition::flush();
        // Under the zoom, which covers the screen as it was.
        let backdrop = backdrop(wanted, Some(zoom.overlay.window))?;
        zoom.travel(motion, 0.0, 1.0, 0.0);
        let panes = panes(wanted);
        composition::flush();
        drop(zoom);
        return Some(panes.open(wanted, backdrop));
    }
    let (kept, old) = match had {
        Some(open)
            if (open.wanted.area, open.wanted.tint, open.wanted.blur)
                == (wanted.area, wanted.tint, wanted.blur) =>
        {
            (Some(open.backdrop), open.panes)
        }
        _ => (None, Vec::new()),
    };
    let backdrop = match kept {
        Some(pane) => pane,
        None => backdrop(wanted, None)?,
    };
    let panes = panes(wanted);
    // Only now, so that nothing blinks.
    drop(old);
    Some(panes.open(wanted, backdrop))
}

/// Starts or ends a drag on the open overview.
pub(crate) fn drag(open: Option<&Open>, wanted: Option<&Arc<Drag>>) {
    let Some(wanted) = wanted else {
        pointer::dropped();
        return;
    };
    let Some(open) = open else { return };
    if !pointer::waiting() {
        return;
    }
    let Some(&(_, window, home)) = open
        .windows
        .iter()
        .find(|(source, ..)| *source == wanted.source)
    else {
        return;
    };
    let Some(ring) = new_pane(open.wanted.area, colorref(wanted.ring)) else {
        return;
    };
    pointer::carry(
        wanted.clone(),
        Parts {
            dragged: (window, home),
            cards: open.cards.clone(),
            ring,
            corner: open.wanted.corner,
        },
    );
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        // A click on it never takes the focus.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => {
            let mut client = RECT::default();
            // SAFETY: the message carries a device context for this window;
            // the brush is deleted once used.
            unsafe {
                if GetClientRect(hwnd, &mut client).is_ok() {
                    let color = COLORREF(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u32);
                    let brush = CreateSolidBrush(color);
                    FillRect(HDC(wparam.0 as *mut _), &client, brush);
                    let _ = DeleteObject(brush.into());
                }
            }
            return LRESULT(1);
        }
        _ if pointer::message(hwnd, message) => return LRESULT(0),
        _ => {}
    }
    // SAFETY: forwards the arguments unchanged.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}
