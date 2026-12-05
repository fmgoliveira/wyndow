//! The workspace preview (T40): top-most windows over a monitor's work area.
//! A backdrop, blurred by DWM; a card for each workspace; and a window for
//! each of theirs with a live thumbnail. DWM rounds them and composes it all,
//! so nothing runs while they are up. They belong to the Events thread.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::time::Instant;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, HDC, UpdateWindow};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClientRect,
    GetWindowLongPtrW, HWND_TOPMOST, MA_NOACTIVATE, RegisterClassW, SW_HIDE, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_ERASEBKGND, WM_MOUSEACTIVATE,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{s, w};
use wyndow_core::anim::{Motion, Timeline};
use wyndow_core::geom::Rect;
use wyndow_core::preview::{Part, zoomed};

use crate::composition;
use crate::dwm::{self, Corner};
use crate::thumbnail::Thumbnail;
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
    /// `None` appears or goes at once.
    pub opening: Option<Motion>,
    pub closing: Option<Motion>,
}

/// One window of ours; destroyed on drop.
struct Pane {
    window: HWND,
    /// Dropped before its window.
    thumbnail: Option<Thumbnail>,
    /// Where it is when open, relative to the overview.
    rest: Rect,
    /// What of the source window the thumbnail shows then.
    from: Rect,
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
                rest: area,
                from: Rect::new(0, 0, 0, 0),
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
    // SAFETY: our own window.
    unsafe {
        let _ = SetWindowPos(
            pane.window,
            Some(HWND_TOPMOST),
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

fn backdrop(wanted: &Overview) -> Option<Pane> {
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
    show(&pane, wanted.area);
    Some(pane)
}

/// The cards and thumbnails, bottom first, as they are `progress` of the way
/// open.
fn panes(wanted: &Overview, progress: f64) -> Vec<Pane> {
    let area = wanted.area;
    let mut panes = Vec::with_capacity(wanted.cards.len() + wanted.thumbnails.len());
    let hidden = Rect::new(area.x, area.y, 0, 0);
    for &(rect, color) in &wanted.cards {
        if let Some(mut pane) = new_pane(hidden, colorref(color)) {
            dwm::corner(window::wrap(pane.window), Some(wanted.corner));
            pane.rest = rect;
            frame(wanted, &pane, progress);
            panes.push(pane);
        }
    }
    for &(source, destination, part) in &wanted.thumbnails {
        let Some(from) = crop(source, part) else {
            continue;
        };
        let behind = wanted.cards.last().map_or(0, |(_, color)| colorref(*color));
        let Some(mut pane) = new_pane(hidden, behind) else {
            continue;
        };
        dwm::corner(window::wrap(pane.window), Some(wanted.corner));
        pane.thumbnail = Thumbnail::register_into(pane.window, source);
        pane.rest = destination;
        pane.from = from;
        frame(wanted, &pane, progress);
        panes.push(pane);
    }
    panes
}

/// Puts a pane where it is `progress` of the way open, and above those placed
/// before it. What is outside the area is cut off, off other monitors.
fn frame(wanted: &Overview, pane: &Pane, progress: f64) {
    let area = wanted.area;
    let whole = zoomed(pane.rest, wanted.screen, (area.w, area.h), progress);
    let (x, y) = (whole.x.max(0), whole.y.max(0));
    let (right, bottom) = (whole.right().min(area.w), whole.bottom().min(area.h));
    if right <= x || bottom <= y {
        // SAFETY: our own window.
        let _ = unsafe { ShowWindow(pane.window, SW_HIDE) };
        return;
    }
    let (width, height) = (right - x, bottom - y);
    if let Some(thumbnail) = &pane.thumbnail {
        let part = |value: i32, from: i32, to: i32| {
            (i64::from(value) * i64::from(to) / i64::from(from.max(1))) as i32
        };
        let from = Rect::new(
            pane.from.x + part(x - whole.x, whole.w, pane.from.w),
            pane.from.y + part(y - whole.y, whole.h, pane.from.h),
            part(width, whole.w, pane.from.w),
            part(height, whole.h, pane.from.h),
        );
        thumbnail.show(Rect::new(0, 0, width, height), from, u8::MAX);
    }
    show(pane, Rect::new(area.x + x, area.y + y, width, height));
    // SAFETY: our own window; paints what the resize uncovered.
    let _ = unsafe { UpdateWindow(pane.window) };
}

/// Moves every pane between `from` and `to` of the way open, a frame at a time.
/// It holds this thread for the few hundred milliseconds that takes.
fn travel(wanted: &Overview, panes: &[Pane], motion: Motion, from: f64, to: f64) {
    /// Progress in units a spring's rest threshold suits.
    const WHOLE: f64 = 1000.0;
    let period = composition::frame_period();
    let epoch = Instant::now();
    let mut timeline = Timeline::new(motion, [from * WHOLE], [to * WHOLE], 0.5, 0.0);
    while !timeline.done() {
        composition::flush();
        let [value] = timeline.sample(epoch.elapsed().as_secs_f64(), period);
        for pane in panes {
            frame(wanted, pane, value / WHOLE);
        }
    }
}

/// Opens, redraws or closes the overview.
pub(crate) fn apply(had: Option<Open>, wanted: Option<&Overview>) -> Option<Open> {
    let Some(wanted) = wanted else {
        if let Some(open) = had
            && let Some(motion) = open.wanted.closing
        {
            travel(&open.wanted, &open.panes, motion, 1.0, 0.0);
        }
        return None;
    };
    let opening = wanted.opening.filter(|_| had.is_none());
    let (kept, old) = match had {
        Some(open) if open.wanted == *wanted => return Some(open),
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
        None => backdrop(wanted)?,
    };
    let panes = panes(wanted, if opening.is_some() { 0.0 } else { 1.0 });
    // Only now, so that nothing blinks.
    drop(old);
    if let Some(motion) = opening {
        travel(wanted, &panes, motion, 0.0, 1.0);
    }
    Some(Open {
        wanted: wanted.clone(),
        panes,
        backdrop,
    })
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
        _ => {}
    }
    // SAFETY: forwards the arguments unchanged.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}
