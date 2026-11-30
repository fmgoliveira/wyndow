//! The tray icon and its menu (P5). It lives on the Events thread: its window
//! is only woken by the shell, so it costs nothing at rest. While the menu is
//! open Windows runs its own message loop, and the thread's other waits (the
//! pipe, timers) are served again once it closes.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetSystemMetrics, HICON, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, LoadIconW, LoadImageW,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, PostMessageW, RegisterClassW, RegisterWindowMessageW,
    SM_CXSMICON, SM_CYSMICON, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WINDOW_EX_STYLE, WM_APP, WM_CONTEXTMENU, WM_NULL, WNDCLASSW,
    WS_POPUP,
};
use windows::core::{PCWSTR, w};
use wyndow_core::event::TrayAction;

use crate::autostart;

/// What the shell sends about the icon.
const CALLBACK: u32 = WM_APP + 1;
/// Core says the pause state changed.
const PAUSED: u32 = WM_APP + 2;
const ICON_ID: u32 = 1;
/// The icons in the executable's resources: as normal, and dimmed.
const NORMAL: u16 = 1;
const DIMMED: u16 = 2;

const RELOAD: usize = 1;
const OPEN_CONFIG: usize = 2;
const PAUSE: usize = 3;
const AUTOSTART: usize = 4;
const EXIT: usize = 5;

#[derive(Default)]
struct Shared {
    window: AtomicIsize,
    paused: AtomicBool,
}

/// Core's end of the icon; a clone is installed on the Events thread.
#[derive(Clone, Default)]
pub struct Tray(Arc<Shared>);

type Chosen = Box<dyn Fn(TrayAction)>;

struct State {
    shared: Arc<Shared>,
    chosen: Chosen,
    /// Sent by a restarted Explorer: the icon must be added again.
    taskbar_created: u32,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Removes the icon when the thread that has it ends.
pub struct Installed(HWND);

impl Drop for Installed {
    fn drop(&mut self) {
        let data = data(self.0);
        // SAFETY: the icon and window are ours.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            let _ = DestroyWindow(self.0);
        }
    }
}

impl Tray {
    /// Shows the icon on the calling thread, which must pump messages;
    /// `chosen` is told what is picked from the menu.
    pub fn install(&self, chosen: impl Fn(TrayAction) + 'static) -> Option<Installed> {
        let class = w!("wyndow.tray");
        // SAFETY: the class procedure and strings are static. A hidden
        // top-level window, so that `TaskbarCreated` reaches it.
        let (window, taskbar_created) = unsafe {
            let instance = GetModuleHandleW(None).ok()?;
            // Failure means the class exists already.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            });
            let window = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                w!("Wyndow"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|error| log::warn!("no tray window: {error}"))
            .ok()?;
            (window, RegisterWindowMessageW(w!("TaskbarCreated")))
        };
        STATE.set(Some(State {
            shared: self.0.clone(),
            chosen: Box::new(chosen),
            taskbar_created,
        }));
        self.0.window.store(window.0 as isize, Ordering::Release);
        add(window, self.0.paused.load(Ordering::Acquire));
        Some(Installed(window))
    }

    /// Dims the icon while paused. Does not wait.
    pub fn set_paused(&self, paused: bool) {
        self.0.paused.store(paused, Ordering::Release);
        let window = self.0.window.load(Ordering::Acquire);
        if window != 0 {
            // SAFETY: a posted message with no pointers; a window that is gone
            // returns an error.
            let _ =
                unsafe { PostMessageW(Some(HWND(window as *mut _)), PAUSED, WPARAM(0), LPARAM(0)) };
        }
    }
}

fn data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: ICON_ID,
        ..Default::default()
    }
}

/// The icon at the small size of the system, else Windows' plain one.
fn icon(id: u16) -> HICON {
    // SAFETY: a resource id in place of a name; shared system icons are never
    // destroyed, and ours live as long as the process.
    unsafe {
        let ours = GetModuleHandleW(None).ok().and_then(|instance| {
            LoadImageW(
                Some(instance.into()),
                PCWSTR(id as usize as *const u16),
                IMAGE_ICON,
                GetSystemMetrics(SM_CXSMICON),
                GetSystemMetrics(SM_CYSMICON),
                LR_DEFAULTCOLOR,
            )
            .ok()
        });
        ours.map_or_else(
            || LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
            |handle| HICON(handle.0),
        )
    }
}

fn filled(window: HWND, paused: bool) -> NOTIFYICONDATAW {
    let mut data = data(window);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = CALLBACK;
    data.hIcon = icon(if paused { DIMMED } else { NORMAL });
    let tip = if paused { "Wyndow (paused)" } else { "Wyndow" };
    for (into, unit) in data.szTip.iter_mut().zip(tip.encode_utf16()) {
        *into = unit;
    }
    data
}

fn add(window: HWND, paused: bool) {
    let mut data = filled(window, paused);
    // SAFETY: the structure describes our own window and icon.
    unsafe {
        if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
            // No taskbar yet: `TaskbarCreated` asks again.
            log::info!("the tray icon was not added");
            return;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &data);
    }
}

/// The menu at the cursor. Returns what was picked.
fn menu(window: HWND, at: POINT, paused: bool) -> usize {
    let autostart = if autostart::enabled() {
        MF_CHECKED
    } else {
        MF_STRING
    };
    let pause = if paused { w!("Resume") } else { w!("Pause") };
    // SAFETY: the menu is made, shown and destroyed here. The window is made
    // foreground so that a click elsewhere closes the menu, as the docs ask.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        let _ = AppendMenuW(menu, MF_STRING, RELOAD, w!("Reload config"));
        let _ = AppendMenuW(menu, MF_STRING, OPEN_CONFIG, w!("Open config file"));
        let _ = AppendMenuW(menu, MF_STRING, PAUSE, pause);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, autostart, AUTOSTART, w!("Start with Windows"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, EXIT, w!("Exit"));
        let _ = SetForegroundWindow(window);
        let picked = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
            at.x,
            at.y,
            None,
            window,
            None,
        );
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        usize::try_from(picked.0).unwrap_or(0)
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state = STATE.with_borrow(|state| {
        state.as_ref().map(|state| {
            (
                state.shared.paused.load(Ordering::Acquire),
                state.taskbar_created,
            )
        })
    });
    let Some((paused, taskbar_created)) = state else {
        // SAFETY: forwards the arguments unchanged.
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    };
    match message {
        CALLBACK => {
            let event = (lparam.0 & 0xffff) as u32;
            if event == WM_CONTEXTMENU || event == NIN_SELECT {
                // With version 4, `wparam` holds the anchor on screen.
                let at = POINT {
                    x: i32::from((wparam.0 & 0xffff) as u16 as i16),
                    y: i32::from(((wparam.0 >> 16) & 0xffff) as u16 as i16),
                };
                let action = match menu(window, at, paused) {
                    RELOAD => Some(TrayAction::ReloadConfig),
                    OPEN_CONFIG => Some(TrayAction::OpenConfig),
                    PAUSE => Some(TrayAction::TogglePause),
                    EXIT => Some(TrayAction::Exit),
                    AUTOSTART => {
                        autostart::set(!autostart::enabled());
                        None
                    }
                    _ => None,
                };
                if let Some(action) = action {
                    STATE.with_borrow(|state| {
                        if let Some(state) = state {
                            (state.chosen)(action);
                        }
                    });
                }
            }
            LRESULT(0)
        }
        PAUSED => {
            let data = filled(window, paused);
            // SAFETY: our own icon.
            let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
            LRESULT(0)
        }
        _ if message == taskbar_created => {
            add(window, paused);
            LRESULT(0)
        }
        // SAFETY: forwards the arguments unchanged.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}
