//! The harness's own test windows, on their own thread so they keep answering
//! while the harness waits.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, GetStockObject, HBRUSH, LTGRAY_BRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW,
    GetWindowLongPtrW, MINMAXINFO, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    RegisterClassW, SW_SHOWNORMAL, SWP_NOMOVE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_GETMINMAXINFO, WM_QUIT,
    WM_USER, WM_WINDOWPOSCHANGED, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};
use windows::core::{PCWSTR, w};
use wyndow_platform::window::Hwnd;

/// The user data of a window that will not close.
const STUBBORN: isize = -1;

/// The client colour of a marker window, `0x00RRGGBB`.
pub const MARKER: u32 = 0x00ff_00ff;

const OPEN: u32 = WM_APP;
const CLOSE_ALL: u32 = WM_APP + 1;

/// The `OPEN` argument for a marker window.
const MARKED: usize = 2;

thread_local! {
    static MOVED: RefCell<Option<Sender<Hwnd>>> = const { RefCell::new(None) };
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_GETMINMAXINFO => {
            // SAFETY: our own window.
            let width = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as i32;
            if width > 0 {
                // SAFETY: the system passes a MINMAXINFO to fill in.
                unsafe { (*(lparam.0 as *mut MINMAXINFO)).ptMinTrackSize.x = width };
                return LRESULT(0);
            }
        }
        WM_WINDOWPOSCHANGED => MOVED.with_borrow(|moved| {
            if let Some(moved) = moved {
                let _ = moved.send(Hwnd(hwnd.0 as isize));
            }
        }),
        // SAFETY: our own window.
        WM_CLOSE if unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } == STUBBORN => {
            return LRESULT(0);
        }
        // SAFETY: our own window.
        WM_CLOSE => {
            let _ = unsafe { DestroyWindow(hwnd) };
            return LRESULT(0);
        }
        _ => {}
    }
    // SAFETY: forwarding the arguments we were given.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn create(index: usize, resize_after_show: bool, min_width: isize, class: PCWSTR) -> Option<HWND> {
    let title: Vec<u16> = format!("wyndow-bench {index}\0").encode_utf16().collect();
    // SAFETY: the class is registered below and the title outlives the call.
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPEDWINDOW,
            100,
            100,
            640,
            480,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, min_width);
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        if resize_after_show {
            // As Firefox does: a second size once it is already visible.
            let _ = SetWindowPos(hwnd, None, 0, 0, 900, 700, SWP_NOMOVE | SWP_NOZORDER);
        }
        Some(hwnd)
    }
}

fn run(ready: Sender<u32>, opened: Sender<Hwnd>, moved: Sender<Hwnd>) {
    let mut message = MSG::default();
    // SAFETY: creates the message queue; registers a class with a static proc.
    unsafe {
        let _ = PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE);
        if let Ok(instance) = GetModuleHandleW(None) {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance.into(),
                // Painted, so that pictures show them.
                hbrBackground: HBRUSH(GetStockObject(LTGRAY_BRUSH).0),
                lpszClassName: w!("wyndow-bench"),
                ..Default::default()
            });
            // Magenta reads the same as red, green, blue or blue, green, red.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance.into(),
                hbrBackground: CreateSolidBrush(COLORREF(MARKER)),
                lpszClassName: w!("wyndow-bench.marker"),
                ..Default::default()
            });
        }
    }
    MOVED.set(Some(moved));
    // SAFETY: no arguments.
    let _ = ready.send(unsafe { GetCurrentThreadId() });
    let mut windows: Vec<HWND> = Vec::new();
    let mut created = 0;
    // SAFETY: standard message loop.
    unsafe {
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            match message.message {
                OPEN if message.hwnd.0.is_null() => {
                    created += 1;
                    let min_width = message.lParam.0;
                    let class = if message.wParam.0 == MARKED {
                        w!("wyndow-bench.marker")
                    } else {
                        w!("wyndow-bench")
                    };
                    if let Some(hwnd) = create(created, message.wParam.0 == 1, min_width, class) {
                        windows.push(hwnd);
                        let _ = opened.send(Hwnd(hwnd.0 as isize));
                    }
                }
                CLOSE_ALL if message.hwnd.0.is_null() => {
                    for hwnd in windows.drain(..) {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                _ => {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        }
        for hwnd in windows {
            let _ = DestroyWindow(hwnd);
        }
    }
}

pub struct TestWindows {
    thread: u32,
    opened: Receiver<Hwnd>,
    /// Every `WM_WINDOWPOSCHANGED` of a test window.
    pub moved: Receiver<Hwnd>,
    join: Option<JoinHandle<()>>,
}

impl TestWindows {
    pub fn new() -> Result<TestWindows, String> {
        let (ready, started) = channel();
        let (opened_sender, opened) = channel();
        let (moved_sender, moved) = channel();
        let join = std::thread::spawn(move || run(ready, opened_sender, moved_sender));
        let thread = started.recv().map_err(|error| error.to_string())?;
        Ok(TestWindows {
            thread,
            opened,
            moved,
            join: Some(join),
        })
    }

    fn post(&self, message: u32, argument: usize, second: isize) -> Result<(), String> {
        // SAFETY: a thread message with no pointers.
        unsafe { PostThreadMessageW(self.thread, message, WPARAM(argument), LPARAM(second)) }
            .map_err(|error| error.to_string())
    }

    pub fn open(&self, resize_after_show: bool) -> Result<Hwnd, String> {
        self.post(OPEN, usize::from(resize_after_show), 0)?;
        self.next()
    }

    /// A window that refuses to be narrower than `min_width`.
    pub fn open_min(&self, min_width: i32) -> Result<Hwnd, String> {
        self.post(OPEN, 0, min_width as isize)?;
        self.next()
    }

    /// A window that ignores `WM_CLOSE`.
    pub fn open_stubborn(&self) -> Result<Hwnd, String> {
        self.post(OPEN, 0, STUBBORN)?;
        self.next()
    }

    /// A window painted [`MARKER`], told apart in pictures.
    pub fn open_marker(&self) -> Result<Hwnd, String> {
        self.post(OPEN, MARKED, 0)?;
        self.next()
    }

    fn next(&self) -> Result<Hwnd, String> {
        self.opened
            .recv_timeout(Duration::from_secs(5))
            .map_err(|error| format!("no test window: {error}"))
    }

    pub fn close_all(&self) -> Result<(), String> {
        self.post(CLOSE_ALL, 0, 0)
    }
}

impl Drop for TestWindows {
    fn drop(&mut self) {
        if self.post(WM_QUIT, 0, 0).is_ok()
            && let Some(join) = self.join.take()
        {
            let _ = join.join();
        }
    }
}
