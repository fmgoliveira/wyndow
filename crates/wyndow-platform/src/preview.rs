//! The windows of Wyndow's own that stay on screen at rest, composed by DWM so
//! that nothing runs while they are there.
//!
//! The edge previews of a scrolling strip (D8): over the part of a monitor that
//! a partly visible column would take, a small window showing that part of the
//! hidden real window as a live thumbnail, under a scrim. And the dim layer
//! behind a shown scratchpad (T33).
//!
//! The windows belong to the Events thread, which pumps their messages. Core
//! says which should exist and waits until they do.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::io;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use windows::Win32::Foundation::{
    COLORREF, CloseHandle, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, HDC, InvalidateRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, HWND_BOTTOM, HWND_TOPMOST,
    LWA_ALPHA, MA_NOACTIVATE, RegisterClassW, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SetLayeredWindowAttributes, SetWindowPos, WINDOW_EX_STYLE, WM_ERASEBKGND, WM_LBUTTONDOWN,
    WM_MOUSEACTIVATE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;
use wyndow_core::geom::Rect;
use wyndow_core::preview::Pointer;

use crate::border::{Border, Frame};
use crate::dwm;
use crate::overview::{self, Overview};
use crate::overview_pointer::{self, Drag};
use crate::sign::{self, Drawn, Sign};
use crate::thumbnail::Thumbnail;
use crate::touchpad::Finger;
use crate::wait::{Keep, Registry};
use crate::window::{self, Hwnd};

/// How long Core waits for the windows to be as it asked.
const ANSWER_MS: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preview {
    /// The hidden window it shows.
    pub source: Hwnd,
    /// Where on screen.
    pub area: Rect,
    /// The part of `source` shown, relative to its window rect.
    pub crop: Rect,
    /// The colour over it, as red, green, blue and alpha.
    pub scrim: [u8; 4],
}

struct Handle(HANDLE);

// SAFETY: event handles may be used from any thread.
unsafe impl Send for Handle {}
// SAFETY: as above.
unsafe impl Sync for Handle {}

impl Handle {
    fn event() -> io::Result<Handle> {
        // SAFETY: an unnamed auto-reset event with default security.
        Ok(Handle(unsafe { CreateEventW(None, false, false, None) }?))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[derive(Clone, Default)]
struct Wanted {
    previews: Vec<Preview>,
    backdrop: Option<Backdrop>,
    signs: Vec<Sign>,
    borders: Vec<Border>,
    overview: Option<Overview>,
    /// What the overview zooms into as it closes.
    closing: Option<Overview>,
    drag: Option<Arc<Drag>>,
    hand: Option<Arc<Held>>,
    let_go: Option<LetGo>,
    /// Counts the times the borders were told to take their places in the
    /// z-order again.
    restack: u32,
}

/// An overview handed to the fingers (T52).
struct Held {
    swipe: u32,
    overview: Overview,
    finger: Finger,
    catch_up: Duration,
}

/// What a handed overview ends as.
#[derive(Clone, Copy)]
struct LetGo {
    swipe: u32,
    open: bool,
    speed: f64,
    instant: bool,
}

struct Shared {
    wanted: Mutex<Wanted>,
    /// The backdrop's window, 0 for none.
    backdrop: AtomicIsize,
    changed: Handle,
    applied: Handle,
    /// Set at every report while an overview is in hand.
    reported: Handle,
    swipes: AtomicU32,
}

/// The dim layer over a monitor, click-through and top-most.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Backdrop {
    pub area: Rect,
    pub color: (u8, u8, u8),
    /// Its opacity when made; [`set_opacity`] changes it later.
    pub alpha: u8,
}

/// Core's end; a clone is registered on the Events thread.
#[derive(Clone)]
pub struct Previews(Arc<Shared>);

struct Shown {
    window: HWND,
    preview: Preview,
    /// Dropped before its window.
    thumbnail: Option<Thumbnail>,
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.thumbnail = None;
        PAINT.with_borrow_mut(|paint| {
            paint.retain(|(window, ..)| *window != self.window.0 as isize);
        });
        // SAFETY: the window belongs to this thread.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

type Clicked = Box<dyn Fn(Hwnd)>;

#[derive(Default)]
struct Stage {
    shown: Vec<Shown>,
    backdrop: Option<(Backdrop, Shown)>,
    signs: Vec<(Sign, Drawn)>,
    borders: Vec<Frame>,
    restacked: u32,
    clicked: Option<Clicked>,
    overview: Option<overview::Open>,
    /// In hand, with the swipe it belongs to and its finger.
    hand: Option<(u32, Finger, overview::Hand)>,
    /// The last swipe taken up.
    taken: u32,
}

thread_local! {
    static STAGE: RefCell<Stage> = RefCell::new(Stage::default());
}

impl Previews {
    pub fn new() -> io::Result<Previews> {
        Ok(Previews(Arc::new(Shared {
            wanted: Mutex::new(Wanted::default()),
            backdrop: AtomicIsize::new(0),
            changed: Handle::event()?,
            applied: Handle::event()?,
            reported: Handle::event()?,
            swipes: AtomicU32::new(0),
        })))
    }

    /// Makes the previews on screen exactly these, and waits until they are.
    pub fn set(&self, wanted: Vec<Preview>) {
        self.change(|all| all.previews = wanted);
    }

    /// Shows, replaces or removes the backdrop. Returns its window.
    pub fn backdrop(&self, wanted: Option<Backdrop>) -> Option<Hwnd> {
        self.change(|all| all.backdrop = wanted);
        let window = self.0.backdrop.load(Ordering::Acquire);
        (window != 0).then_some(Hwnd(window))
    }

    /// Makes Wyndow's own drawings on screen exactly these (T32).
    pub fn signs(&self, wanted: Vec<Sign>) {
        self.change(|all| all.signs = wanted);
    }

    /// Shows, redraws or closes the workspace preview (T40).
    pub fn overview(&self, wanted: Option<Overview>) {
        self.change(|all| {
            all.overview = wanted;
            all.closing = None;
        });
    }

    /// Closes the workspace preview, zooming into `last` (T48).
    pub fn close_overview(&self, last: Option<Overview>) {
        self.change(|all| {
            all.overview = None;
            all.closing = last;
        });
    }

    /// Hands the overview to the fingers: the open one, to close it, or
    /// `overview`, to open it. Then [`Previews::let_go`].
    pub fn hand_overview(&self, overview: Overview, finger: Finger, catch_up: Duration) {
        let swipe = self.0.swipes.fetch_add(1, Ordering::Relaxed) + 1;
        self.change(|all| {
            all.hand = Some(Arc::new(Held {
                swipe,
                overview,
                finger,
                catch_up,
            }));
        });
    }

    /// Ends what [`Previews::hand_overview`] started, open or closed.
    pub fn let_go(&self, open: bool, speed: f64, instant: bool) {
        let swipe = self.0.swipes.load(Ordering::Relaxed);
        self.change(|all| {
            if let Some(held) = all.hand.take() {
                all.overview = open.then(|| held.overview.clone());
                all.closing = None;
            }
            all.let_go = Some(LetGo {
                swipe,
                open,
                speed,
                instant,
            });
        });
    }

    /// What the window being dragged over the preview would do, or that
    /// nothing is being dragged (T48).
    pub fn overview_drag(&self, drag: Option<Drag>) {
        self.change(|all| all.drag = drag.map(Arc::new));
    }

    /// Makes the thick borders exactly these (T35). With `restack`, each is put
    /// above its window again, as after the focus moved.
    pub fn borders(&self, wanted: Vec<Border>, restack: bool) {
        self.change(|all| {
            all.borders = wanted;
            all.restack = all.restack.wrapping_add(u32::from(restack));
        });
    }

    fn change(&self, change: impl FnOnce(&mut Wanted)) {
        change(&mut self.0.wanted.lock().unwrap_or_else(PoisonError::into_inner));
        // SAFETY: both handles are open as long as `self`.
        unsafe {
            if SetEvent(self.0.changed.0).is_ok() {
                WaitForSingleObject(self.0.applied.0, ANSWER_MS);
            }
        }
    }

    /// Serves the previews on the thread running the registry; `clicked` is
    /// told the window whose preview was clicked, and `pointed` what the mouse
    /// does on the workspace preview.
    pub fn register(
        &self,
        registry: &mut Registry,
        clicked: impl Fn(Hwnd) + 'static,
        pointed: impl Fn(Pointer) + 'static,
    ) {
        overview_pointer::listen(pointed);
        STAGE.with_borrow_mut(|stage| stage.clicked = Some(Box::new(clicked)));
        registry.add(
            self.0.reported.0,
            Box::new(|_| {
                STAGE.with_borrow_mut(|stage| {
                    if let Some((_, _, hand)) = &mut stage.hand {
                        hand.frame();
                    }
                });
                Keep::Yes
            }),
        );
        let shared = self.0.clone();
        registry.add(
            self.0.changed.0,
            Box::new(move |_| {
                let wanted = shared
                    .wanted
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                apply(&wanted.previews);
                let window = apply_backdrop(wanted.backdrop);
                apply_signs(&wanted.signs);
                apply_borders(&wanted.borders, wanted.restack);
                apply_hand(&wanted, shared.reported.0);
                // In hand, it is drawn from the reports alone.
                if STAGE.with_borrow(|stage| stage.hand.is_none()) {
                    let had = STAGE.with_borrow_mut(|stage| stage.overview.take());
                    let open =
                        overview::apply(had, wanted.overview.as_ref(), wanted.closing.as_ref());
                    overview::drag(open.as_ref(), wanted.drag.as_ref());
                    STAGE.with_borrow_mut(|stage| stage.overview = open);
                }
                shared.backdrop.store(window, Ordering::Release);
                // SAFETY: the handle lives as long as `shared`.
                let _ = unsafe { SetEvent(shared.applied.0) };
                Keep::Yes
            }),
        );
    }
}

/// Takes a handed overview up, and lets it go.
fn apply_hand(wanted: &Wanted, reported: HANDLE) {
    if let Some(held) = &wanted.hand
        && STAGE.with_borrow(|stage| stage.taken != held.swipe)
    {
        let had = STAGE.with_borrow_mut(|stage| stage.overview.take());
        let hand = overview::Hand::begin(had, &held.overview, held.finger.clone(), held.catch_up);
        if hand.is_some() {
            held.finger.wake(Some(reported));
        }
        STAGE.with_borrow_mut(|stage| {
            stage.taken = held.swipe;
            stage.hand = hand.map(|hand| (held.swipe, held.finger.clone(), hand));
        });
    }
    let Some(let_go) = wanted.let_go else { return };
    let held =
        STAGE.with_borrow_mut(|stage| stage.hand.take_if(|(swipe, ..)| *swipe == let_go.swipe));
    if let Some((_, finger, hand)) = held {
        finger.wake(None);
        let open = hand.let_go(let_go.open, let_go.speed, let_go.instant);
        STAGE.with_borrow_mut(|stage| stage.overview = open);
    }
}

fn apply_borders(wanted: &[Border], restack: u32) {
    let (mut had, restacked) = STAGE.with_borrow_mut(|stage| {
        (
            std::mem::take(&mut stage.borders),
            std::mem::replace(&mut stage.restacked, restack),
        )
    });
    let borders: Vec<Frame> = wanted
        .iter()
        .map(
            |border| match had.iter().position(|frame| frame.target() == border.target) {
                Some(at) => {
                    let frame = had.swap_remove(at).update(*border);
                    if restack != restacked {
                        frame.restack();
                    }
                    frame
                }
                None => Frame::new(*border),
            },
        )
        .collect();
    STAGE.with_borrow_mut(|stage| stage.borders = borders);
}

/// Keeps the signs that have not changed and draws the rest anew.
fn apply_signs(wanted: &[Sign]) {
    let mut had = STAGE.with_borrow_mut(|stage| std::mem::take(&mut stage.signs));
    let signs = wanted
        .iter()
        .filter_map(|sign| match had.iter().position(|(was, _)| was == sign) {
            Some(at) => Some(had.swap_remove(at)),
            None => sign::draw(sign).map(|drawn| (sign.clone(), drawn)),
        })
        .collect();
    STAGE.with_borrow_mut(|stage| stage.signs = signs);
}

/// The backdrop's window afterwards, 0 for none.
fn apply_backdrop(wanted: Option<Backdrop>) -> isize {
    let had = STAGE.with_borrow_mut(|stage| stage.backdrop.take());
    let kept = match (had, wanted) {
        // Unchanged: its opacity is the Animator's to fade.
        (Some((was, shown)), Some(wanted)) if was.area == wanted.area => Some((wanted, shown)),
        (_, Some(wanted)) => create_backdrop(wanted).map(|shown| (wanted, shown)),
        (_, None) => None,
    };
    let window = kept
        .as_ref()
        .map_or(0, |(_, shown)| shown.window.0 as isize);
    STAGE.with_borrow_mut(|stage| stage.backdrop = kept);
    window
}

fn create_backdrop(backdrop: Backdrop) -> Option<Shown> {
    let Backdrop { area, color, alpha } = backdrop;
    let preview = Preview {
        source: Hwnd(0),
        area,
        crop: Rect::default(),
        scrim: [color.0, color.1, color.2, u8::MAX],
    };
    let window = new_window(area, WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST)?;
    let shown = Shown {
        window,
        preview,
        thumbnail: None,
    };
    PAINT.with_borrow_mut(|paint| {
        paint.push((window.0 as isize, preview.source, preview.scrim));
    });
    set_opacity(window::wrap(window), alpha);
    // SAFETY: our own window. The scratchpad's windows are raised over it.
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
    }
    Some(shown)
}

/// Sets the opacity of a layered window of ours, from any of our threads.
pub fn set_opacity(window: Hwnd, alpha: u8) {
    // SAFETY: only an attribute of the window changes.
    if let Err(error) =
        unsafe { SetLayeredWindowAttributes(window::raw(window), COLORREF(0), alpha, LWA_ALPHA) }
    {
        log::debug!("backdrop opacity: {error}");
    }
}

/// Creates, moves and destroys windows to match `wanted`. The window procedure
/// is entered during these calls, so the stage is not borrowed over them.
fn apply(wanted: &[Preview]) {
    let mut had = STAGE.with_borrow_mut(|stage| std::mem::take(&mut stage.shown));
    let mut shown = Vec::with_capacity(wanted.len());
    for preview in wanted {
        let existing = had
            .iter()
            .position(|entry| entry.preview.source == preview.source);
        let entry = match existing {
            Some(at) => {
                let mut entry = had.swap_remove(at);
                if entry.preview != *preview {
                    entry.preview = *preview;
                    // Before it is placed, so the click handler and the paint
                    // see the new one.
                    place(&entry);
                }
                Some(entry)
            }
            None => create(*preview),
        };
        shown.extend(entry);
    }
    STAGE.with_borrow_mut(|stage| stage.shown = shown);
    // Those no longer wanted are destroyed here.
    drop(had);
}

fn new_window(area: Rect, extra: WINDOW_EX_STYLE) -> Option<HWND> {
    let class = w!("wyndow.preview");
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
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | extra,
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
            log::warn!("no window of our own: {error}");
            None
        }
    }
}

fn create(preview: Preview) -> Option<Shown> {
    let window = new_window(preview.area, WINDOW_EX_STYLE(0))?;
    let thumbnail = Thumbnail::register_into(window, preview.source);
    let entry = Shown {
        window,
        preview,
        thumbnail,
    };
    place(&entry);
    Some(entry)
}

fn place(entry: &Shown) {
    let Preview {
        area, crop, scrim, ..
    } = entry.preview;
    // The window procedure reads these while the window is shown and painted.
    PAINT.with_borrow_mut(|paint| {
        paint.retain(|(window, ..)| *window != entry.window.0 as isize);
        paint.push((entry.window.0 as isize, entry.preview.source, scrim));
    });
    // SAFETY: our own window. At the bottom of the z-order: floating windows
    // and the rest stay above, as above a tiled window.
    unsafe {
        let _ = SetWindowPos(
            entry.window,
            Some(HWND_BOTTOM),
            area.x,
            area.y,
            area.w,
            area.h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let _ = InvalidateRect(Some(entry.window), None, true);
    }
    if let Some(thumbnail) = &entry.thumbnail {
        // The thumbnail over the scrim's colour, this opaque, is the scrim
        // over the thumbnail.
        let destination = Rect::new(0, 0, area.w, area.h);
        thumbnail.show(destination, crop, u8::MAX - scrim[3]);
    }
}

thread_local! {
    /// Each preview window's source and background, for its procedure.
    static PAINT: RefCell<Vec<(isize, Hwnd, [u8; 4])>> = const { RefCell::new(Vec::new()) };
}

fn painted(window: HWND) -> Option<(Hwnd, [u8; 4])> {
    PAINT.with_borrow(|paint| {
        paint
            .iter()
            .find(|(of, ..)| *of == window.0 as isize)
            .map(|(_, source, scrim)| (*source, *scrim))
    })
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            if let Some((source, _)) = painted(hwnd) {
                STAGE.with(|stage| {
                    if let Ok(stage) = stage.try_borrow()
                        && let Some(clicked) = &stage.clicked
                    {
                        clicked(source);
                    }
                });
            }
            return LRESULT(0);
        }
        WM_ERASEBKGND => {
            if let Some((_, [red, green, blue, _])) = painted(hwnd) {
                let mut client = RECT::default();
                let color = u32::from(red) | u32::from(green) << 8 | u32::from(blue) << 16;
                // SAFETY: the message carries a device context for this window;
                // the brush is deleted once used.
                unsafe {
                    if GetClientRect(hwnd, &mut client).is_ok() {
                        let brush = CreateSolidBrush(COLORREF(color));
                        FillRect(HDC(wparam.0 as *mut _), &client, brush);
                        let _ = DeleteObject(brush.into());
                    }
                }
                return LRESULT(1);
            }
        }
        _ => {}
    }
    // SAFETY: forwards the arguments unchanged.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}
