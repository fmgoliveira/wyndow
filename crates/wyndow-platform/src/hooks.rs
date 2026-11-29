//! Out-of-context WinEvent hooks, and a hidden window for the broadcast
//! messages. Both run on the Events thread and turn into [`Event`]s.
//!
//! The window is an unshown top-level one: a message-only window would not
//! receive broadcasts such as `WM_DISPLAYCHANGE`.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, CreateWindowExW, DefWindowProcW, DestroyWindow, EVENT_OBJECT_CLOAKED,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE,
    EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART, OBJID_CURSOR,
    OBJID_WINDOW, RegisterClassW, WINDOW_EX_STYLE, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ENDSESSION, WM_POWERBROADCAST, WM_SETTINGCHANGE,
    WM_WTSSESSION_CHANGE, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{Error, Result, w};
use wyndow_core::event::Event;
use wyndow_core::geom::{Point, Rect};

use crate::cursor;
use crate::window::{self, Hwnd};

/// How long a move of ours may take to be reported back.
const ECHO_LIFE_MS: u64 = 1000;
const ECHOES: usize = 128;

#[derive(Clone, Copy, Default)]
struct Echo {
    hwnd: Hwnd,
    rect: Rect,
    deadline: u64,
}

struct Shared {
    /// Windows whose `LOCATIONCHANGE` Core wants.
    managed: HashSet<isize>,
    echoes: [Echo; ECHOES],
    next: usize,
    follow_cursor: bool,
}

/// What Core tells the callback. A mutex held for a lookup or an insert: an
/// uncontended `Mutex` costs tens of nanoseconds, and a lock-free table of
/// rects would need `unsafe` outside any real contention.
#[derive(Clone)]
pub struct Filter(Arc<Mutex<Shared>>);

impl Default for Filter {
    fn default() -> Self {
        Self::new()
    }
}

impl Filter {
    pub fn new() -> Filter {
        Filter(Arc::new(Mutex::new(Shared {
            managed: HashSet::with_capacity(512),
            echoes: [Echo::default(); ECHOES],
            next: 0,
            follow_cursor: false,
        })))
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        // The data stays usable: every write is a single field or entry.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn watch(&self, hwnd: Hwnd) {
        self.lock().managed.insert(hwnd.0);
    }

    pub fn unwatch(&self, hwnd: Hwnd) {
        self.lock().managed.remove(&hwnd.0);
    }

    /// Records a move Wyndow is about to make, so its report is dropped.
    pub fn expect(&self, hwnd: Hwnd, outer: Rect) {
        // SAFETY: no arguments.
        let deadline = unsafe { GetTickCount64() } + ECHO_LIFE_MS;
        let mut shared = self.lock();
        let at = shared
            .echoes
            .iter()
            .position(|echo| echo.hwnd == hwnd)
            .unwrap_or_else(|| {
                shared.next = (shared.next + 1) % ECHOES;
                shared.next
            });
        shared.echoes[at] = Echo {
            hwnd,
            rect: outer,
            deadline,
        };
    }

    pub fn set_follow_cursor(&self, follow: bool) {
        self.lock().follow_cursor = follow;
    }

    fn wants_location(&self, hwnd: Hwnd) -> bool {
        let echo = {
            let shared = self.lock();
            if !shared.managed.contains(&hwnd.0) {
                return false;
            }
            shared.echoes.iter().find(|echo| echo.hwnd == hwnd).copied()
        };
        match echo {
            // SAFETY: no arguments.
            Some(echo) if unsafe { GetTickCount64() } <= echo.deadline => {
                window::window_rect(hwnd) != Some(echo.rect)
            }
            _ => true,
        }
    }
}

pub type Sink = Box<dyn Fn(Event)>;

struct State {
    sink: Sink,
    filter: Filter,
    /// Top-level windows seen being shown, so that destroys of the countless
    /// other objects are dropped here.
    known: HashSet<isize>,
    hovered: Hwnd,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with_state(action: impl FnOnce(&mut State)) {
    STATE.with(|state| {
        // Re-entry happens only if the sink pumps messages; drop that event.
        if let Ok(mut state) = state.try_borrow_mut()
            && let Some(state) = state.as_mut()
        {
            action(state);
        }
    });
}

unsafe extern "system" fn callback(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object == OBJID_CURSOR.0 {
        if event == EVENT_OBJECT_LOCATIONCHANGE {
            with_state(cursor_moved);
        }
        return;
    }
    if object != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 || hwnd.0.is_null() {
        return;
    }
    let hwnd = window::wrap(hwnd);
    with_state(|state| window_event(state, event, hwnd));
}

fn cursor_moved(state: &mut State) {
    if !state.filter.lock().follow_cursor {
        return;
    }
    let Some(hovered) = cursor::position().and_then(|point: Point| cursor::window_at(point)) else {
        return;
    };
    if hovered != state.hovered {
        state.hovered = hovered;
        (state.sink)(Event::CursorEntered(hovered));
    }
}

fn window_event(state: &mut State, event: u32, hwnd: Hwnd) {
    let is_top_level = || window::root(hwnd) == hwnd;
    let out = match event {
        EVENT_OBJECT_SHOW | EVENT_OBJECT_UNCLOAKED | EVENT_SYSTEM_FOREGROUND => {
            if !is_top_level() {
                return;
            }
            state.known.insert(hwnd.0);
            match event {
                EVENT_OBJECT_SHOW => Event::Shown(hwnd),
                EVENT_OBJECT_UNCLOAKED => Event::Uncloaked(hwnd),
                _ => Event::Foreground(hwnd),
            }
        }
        EVENT_OBJECT_LOCATIONCHANGE => {
            if !state.filter.wants_location(hwnd) {
                return;
            }
            Event::LocationChanged(hwnd)
        }
        EVENT_OBJECT_DESTROY => {
            if !state.known.remove(&hwnd.0) {
                return;
            }
            Event::Destroyed(hwnd)
        }
        _ => {
            if !state.known.contains(&hwnd.0) {
                return;
            }
            match event {
                EVENT_OBJECT_HIDE => Event::Hidden(hwnd),
                EVENT_OBJECT_CLOAKED => Event::Cloaked(hwnd),
                EVENT_OBJECT_NAMECHANGE => Event::TitleChanged(hwnd),
                EVENT_SYSTEM_MINIMIZESTART => Event::MinimizeStart(hwnd),
                EVENT_SYSTEM_MINIMIZEEND => Event::MinimizeEnd(hwnd),
                EVENT_SYSTEM_MOVESIZESTART => Event::MoveSizeStart(hwnd),
                EVENT_SYSTEM_MOVESIZEEND => Event::MoveSizeEnd(hwnd),
                _ => return,
            }
        }
    };
    log::trace!("{out:?}");
    (state.sink)(out);
}

unsafe extern "system" fn window_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Power and session codes (`PBT_*`, `WTS_SESSION_*`).
    const SUSPEND: usize = 0x4;
    const RESUME: usize = 0x12;
    const LOCK: usize = 0x7;
    const UNLOCK: usize = 0x8;
    let event = match message {
        WM_DISPLAYCHANGE | WM_DPICHANGED => Some(Event::DisplayChanged),
        WM_SETTINGCHANGE => Some(Event::SettingChanged),
        WM_POWERBROADCAST if wparam.0 == SUSPEND => Some(Event::Suspended),
        WM_POWERBROADCAST if wparam.0 == RESUME => Some(Event::Resumed),
        WM_WTSSESSION_CHANGE if wparam.0 == LOCK => Some(Event::SessionLocked),
        WM_WTSSESSION_CHANGE if wparam.0 == UNLOCK => Some(Event::SessionUnlocked),
        // The process may be killed as soon as this returns: the sink must
        // restore the windows before it does.
        WM_ENDSESSION if wparam.0 != 0 => Some(Event::EndSession),
        _ => None,
    };
    if let Some(event) = event {
        with_state(|state| (state.sink)(event));
    }
    // SAFETY: forwarding the arguments we were given.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// The hooks of the calling thread; dropped when its loop ends.
pub struct Hooks {
    hooks: Vec<HWINEVENTHOOK>,
    window: HWND,
}

impl Hooks {
    /// Installs the hooks on the calling thread, which must then pump messages
    /// ([`crate::wait::run`]). `existing` are windows already on screen.
    pub fn install(
        filter: Filter,
        sink: Sink,
        existing: impl IntoIterator<Item = Hwnd>,
    ) -> Result<Hooks> {
        let mut known = HashSet::with_capacity(1024);
        known.extend(existing.into_iter().map(|hwnd| hwnd.0));
        STATE.with(|state| {
            *state.borrow_mut() = Some(State {
                sink,
                filter,
                known,
                hovered: Hwnd(0),
            });
        });

        let class = w!("wyndow.events");
        // SAFETY: the class procedure and strings are static.
        let window = unsafe {
            let instance = GetModuleHandleW(None)?;
            // Failure means the class exists already.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(window_procedure),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            });
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                w!(""),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )?
        };
        // SAFETY: the window is ours.
        if let Err(error) =
            unsafe { WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) }
        {
            log::warn!("no session notifications: {error}");
        }

        let mut hooks = Hooks {
            hooks: Vec::with_capacity(8),
            window,
        };
        for (first, last) in [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ] {
            // SAFETY: an out-of-context hook with a static callback.
            let hook = unsafe {
                SetWinEventHook(
                    first,
                    last,
                    None,
                    Some(callback),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if hook.is_invalid() {
                return Err(Error::from_thread());
            }
            hooks.hooks.push(hook);
        }
        Ok(hooks)
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        // SAFETY: everything was created on this thread by `install`.
        unsafe {
            for hook in self.hooks.drain(..) {
                let _ = UnhookWinEvent(hook);
            }
            let _ = WTSUnRegisterSessionNotification(self.window);
            let _ = DestroyWindow(self.window);
        }
        STATE.with(|state| state.borrow_mut().take());
    }
}
