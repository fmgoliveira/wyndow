//! The edge previews of a scrolling strip (D8): over the part of a monitor that
//! a partly visible column would take, a small window showing that part of the
//! hidden real window as a live thumbnail, under a scrim. DWM composes it, so
//! nothing runs while it is on screen.
//!
//! The windows belong to the Events thread, which pumps their messages. Core
//! says which should exist and waits until they do.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use windows::Win32::Foundation::{
    COLORREF, CloseHandle, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, FillRect, HDC, InvalidateRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, HWND_BOTTOM, MA_NOACTIVATE,
    RegisterClassW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, WM_ERASEBKGND, WM_LBUTTONDOWN,
    WM_MOUSEACTIVATE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::w;
use wyndow_core::geom::Rect;

use crate::dwm;
use crate::thumbnail::Thumbnail;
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

struct Shared {
    wanted: Mutex<Vec<Preview>>,
    changed: Handle,
    applied: Handle,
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
    clicked: Option<Clicked>,
}

thread_local! {
    static STAGE: RefCell<Stage> = RefCell::new(Stage::default());
}

impl Previews {
    pub fn new() -> io::Result<Previews> {
        Ok(Previews(Arc::new(Shared {
            wanted: Mutex::new(Vec::new()),
            changed: Handle::event()?,
            applied: Handle::event()?,
        })))
    }

    /// Makes the previews on screen exactly these, and waits until they are.
    pub fn set(&self, wanted: Vec<Preview>) {
        *self.0.wanted.lock().unwrap_or_else(PoisonError::into_inner) = wanted;
        // SAFETY: both handles are open as long as `self`.
        unsafe {
            if SetEvent(self.0.changed.0).is_ok() {
                WaitForSingleObject(self.0.applied.0, ANSWER_MS);
            }
        }
    }

    /// Serves the previews on the thread running the registry; `clicked` is
    /// told the window whose preview was clicked.
    pub fn register(&self, registry: &mut Registry, clicked: impl Fn(Hwnd) + 'static) {
        STAGE.with_borrow_mut(|stage| stage.clicked = Some(Box::new(clicked)));
        let shared = self.0.clone();
        registry.add(
            self.0.changed.0,
            Box::new(move |_| {
                let wanted = shared
                    .wanted
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                apply(&wanted);
                // SAFETY: the handle lives as long as `shared`.
                let _ = unsafe { SetEvent(shared.applied.0) };
                Keep::Yes
            }),
        );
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

fn create(preview: Preview) -> Option<Shown> {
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
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!(""),
            WS_POPUP,
            preview.area.x,
            preview.area.y,
            preview.area.w,
            preview.area.h,
            None,
            None,
            Some(instance.into()),
            None,
        )
    };
    let window = match window {
        Ok(window) => window,
        Err(error) => {
            log::warn!("no scroll preview: {error}");
            return None;
        }
    };
    dwm::no_transitions(window::wrap(window));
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
