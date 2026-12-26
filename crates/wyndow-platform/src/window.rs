//! Facts about one top-level window, and the few things done to it directly.

#![allow(unsafe_code)]

use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetAncestor, GetClassNameW,
    GetForegroundWindow, GetShellWindow, GetWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST, IsHungAppWindow,
    IsIconic, IsWindow, IsWindowVisible, IsZoomed, SW_MAXIMIZE, SW_MINIMIZE, SW_SHOWNOACTIVATE,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SendNotifyMessageW, SetWindowPos,
    ShowWindow, ShowWindowAsync, WM_CLOSE, WS_CAPTION, WS_CHILD, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_MAXIMIZEBOX, WS_THICKFRAME,
};
use windows::core::{BOOL, PWSTR};
use wyndow_core::geom::Rect;
pub use wyndow_core::model::Hwnd;
use wyndow_core::rules::manageable::Facts;

pub(crate) fn raw(hwnd: Hwnd) -> HWND {
    HWND(hwnd.0 as *mut c_void)
}

pub(crate) fn wrap(hwnd: HWND) -> Hwnd {
    Hwnd(hwnd.0 as isize)
}

pub(crate) fn from_rect(rect: RECT) -> Rect {
    Rect::new(
        rect.left,
        rect.top,
        rect.right - rect.left,
        rect.bottom - rect.top,
    )
}

/// Every top-level window, front to back.
pub fn enum_top_level() -> Vec<Hwnd> {
    unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `Vec` passed to `EnumWindows` below, which
        // calls this synchronously.
        let windows = unsafe { &mut *(data.0 as *mut Vec<Hwnd>) };
        windows.push(wrap(hwnd));
        true.into()
    }
    let mut windows: Vec<Hwnd> = Vec::with_capacity(256);
    // SAFETY: the callback only runs during this call.
    if let Err(error) = unsafe { EnumWindows(Some(each), LPARAM((&raw mut windows) as isize)) } {
        log::warn!("EnumWindows failed: {error}");
    }
    windows
}

pub fn exists(hwnd: Hwnd) -> bool {
    // SAFETY: any value may be passed.
    unsafe { IsWindow(Some(raw(hwnd))) }.as_bool()
}

pub fn process_id(hwnd: Hwnd) -> u32 {
    let mut pid = 0;
    // SAFETY: the out pointer is a local.
    unsafe { GetWindowThreadProcessId(raw(hwnd), Some(&mut pid)) };
    pid
}

/// When a process began, to tell it from a later one with its id.
pub fn process_start_time(pid: u32) -> Option<u64> {
    let process = Process::open(pid)?;
    let mut created = FILETIME::default();
    let (mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: a valid handle and four local out pointers.
    unsafe { GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) }
        .ok()?;
    Some(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

struct Process(HANDLE);

impl Process {
    fn open(pid: u32) -> Option<Process> {
        // SAFETY: no pointers; the handle is closed on drop.
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            .ok()
            .map(Process)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The executable's file name without `.exe`, as GlazeWM matches
/// `window_process`. The caller caches it per process id.
pub fn process_name(pid: u32) -> Option<String> {
    let process = Process::open(pid)?;
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: the buffer and its length match.
    unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .ok()?;
    let path = String::from_utf16_lossy(&buffer[..length as usize]);
    let file = path.rsplit('\\').next().unwrap_or(&path);
    let stem = file
        .len()
        .checked_sub(4)
        .filter(|at| file.is_char_boundary(*at) && file[*at..].eq_ignore_ascii_case(".exe"))
        .map_or(file, |at| &file[..at]);
    Some(stem.to_owned())
}

fn token_is_elevated(process: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    // SAFETY: the out pointer is a local; the token is closed below.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.ok()?;
    let mut elevation = TOKEN_ELEVATION::default();
    let mut length = 0;
    // SAFETY: the buffer is a TOKEN_ELEVATION and its size is passed.
    let queried = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut length,
        )
    };
    // SAFETY: the token came from OpenProcessToken above.
    let _ = unsafe { CloseHandle(token) };
    queried.ok()?;
    Some(elevation.TokenIsElevated != 0)
}

/// Whether we are elevated ourselves.
pub fn self_is_elevated() -> bool {
    static ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // SAFETY: a pseudo handle that needs no closing.
    *ELEVATED.get_or_init(|| token_is_elevated(unsafe { GetCurrentProcess() }).unwrap_or(false))
}

/// Whether the process is elevated and we are not. A process we may not even
/// query counts as elevated.
pub fn is_elevated_above_us(pid: u32) -> bool {
    if self_is_elevated() {
        return false;
    }
    Process::open(pid)
        .and_then(|process| token_is_elevated(process.0))
        .unwrap_or(true)
}

fn text(buffer: &[u16], length: i32) -> String {
    String::from_utf16_lossy(&buffer[..length.max(0) as usize])
}

pub fn class_name(hwnd: Hwnd) -> String {
    let mut buffer = [0u16; 256];
    // SAFETY: the slice carries its length.
    let length = unsafe { GetClassNameW(raw(hwnd), &mut buffer) };
    text(&buffer, length)
}

/// The caption. This reads the window manager's copy and sends no message to a
/// window of another process.
pub fn title(hwnd: Hwnd) -> String {
    let mut buffer = [0u16; 512];
    // SAFETY: the slice carries its length.
    let length = unsafe { GetWindowTextW(raw(hwnd), &mut buffer) };
    text(&buffer, length)
}

#[derive(Clone, Copy, Debug)]
pub struct Styles {
    pub style: u32,
    pub ex_style: u32,
}

impl Styles {
    pub fn child(self) -> bool {
        self.style & WS_CHILD.0 != 0
    }

    pub fn caption(self) -> bool {
        self.style & WS_CAPTION.0 == WS_CAPTION.0
    }

    pub fn resizable(self) -> bool {
        self.style & WS_THICKFRAME.0 != 0
    }

    pub fn maximize_box(self) -> bool {
        self.style & WS_MAXIMIZEBOX.0 != 0
    }

    pub fn tool_window(self) -> bool {
        self.ex_style & WS_EX_TOOLWINDOW.0 != 0
    }

    pub fn no_activate(self) -> bool {
        self.ex_style & WS_EX_NOACTIVATE.0 != 0
    }
}

pub fn styles(hwnd: Hwnd) -> Styles {
    // SAFETY: plain queries.
    unsafe {
        Styles {
            style: GetWindowLongPtrW(raw(hwnd), GWL_STYLE) as u32,
            ex_style: GetWindowLongPtrW(raw(hwnd), GWL_EXSTYLE) as u32,
        }
    }
}

pub fn is_topmost(hwnd: Hwnd) -> bool {
    styles(hwnd).ex_style & WS_EX_TOPMOST.0 != 0
}

pub fn is_visible(hwnd: Hwnd) -> bool {
    // SAFETY: plain query.
    unsafe { IsWindowVisible(raw(hwnd)) }.as_bool()
}

fn attribute<T: Default>(
    hwnd: Hwnd,
    name: windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE,
) -> Option<T> {
    let mut value = T::default();
    // SAFETY: the buffer is a `T` and its size is passed.
    unsafe {
        DwmGetWindowAttribute(
            raw(hwnd),
            name,
            (&raw mut value).cast(),
            size_of::<T>() as u32,
        )
    }
    .ok()?;
    Some(value)
}

/// `DWMWA_CLOAKED`: 0 is not cloaked, 1 by the app, 2 by the shell, 4 inherited.
pub fn cloaked_state(hwnd: Hwnd) -> u32 {
    attribute::<u32>(hwnd, DWMWA_CLOAKED).unwrap_or(0)
}

pub fn is_cloaked(hwnd: Hwnd) -> bool {
    cloaked_state(hwnd) != 0
}

/// Whether the window has stopped answering messages.
pub fn is_hung(hwnd: Hwnd) -> bool {
    // SAFETY: plain query.
    unsafe { IsHungAppWindow(raw(hwnd)) }.as_bool()
}

pub fn is_minimized(hwnd: Hwnd) -> bool {
    // SAFETY: plain query.
    unsafe { IsIconic(raw(hwnd)) }.as_bool()
}

pub fn is_maximized(hwnd: Hwnd) -> bool {
    // SAFETY: plain query.
    unsafe { IsZoomed(raw(hwnd)) }.as_bool()
}

pub fn owner(hwnd: Hwnd) -> Option<Hwnd> {
    // SAFETY: plain query.
    unsafe { GetWindow(raw(hwnd), GW_OWNER) }
        .ok()
        .filter(|owner| !owner.0.is_null())
        .map(wrap)
}

pub fn root(hwnd: Hwnd) -> Hwnd {
    // SAFETY: plain query.
    let root = unsafe { GetAncestor(raw(hwnd), GA_ROOT) };
    if root.0.is_null() { hwnd } else { wrap(root) }
}

pub fn foreground() -> Hwnd {
    // SAFETY: no arguments.
    wrap(unsafe { GetForegroundWindow() })
}

/// The desktop's window, which takes focus on an empty workspace.
pub fn desktop() -> Hwnd {
    // SAFETY: no arguments.
    wrap(unsafe { GetShellWindow() })
}

/// The whole rect of the monitor most of the window is on.
fn monitor_rect(hwnd: Hwnd) -> Option<Rect> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: plain query; the out pointer is a local with its size set.
    unsafe {
        let monitor = MonitorFromWindow(raw(hwnd), MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(monitor, &mut info).as_bool()
    }
    .then(|| {
        let r = info.rcMonitor;
        Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
    })
}

/// What the manageability predicate needs.
pub fn facts(hwnd: Hwnd) -> Facts {
    let styles = styles(hwnd);
    let owner = owner(hwnd);
    let mut facts = Facts {
        visible: is_visible(hwnd),
        cloaked: is_cloaked(hwnd),
        child: styles.child(),
        tool_window: styles.tool_window(),
        no_activate: styles.no_activate(),
        caption: styles.caption(),
        resizable: styles.resizable(),
        fills_monitor: false,
        owned: owner.is_some(),
        owner_visible: owner.is_some_and(is_visible),
        elevated: false,
    };
    if !facts.caption && !facts.resizable {
        facts.fills_monitor = styles.ex_style & WS_EX_TRANSPARENT.0 == 0
            && !matches!(class_name(hwnd).as_str(), "Progman" | "WorkerW")
            && window_rect(hwnd).is_some_and(|rect| Some(rect) == monitor_rect(hwnd));
    }
    // Opening the process is the dear part: skip it for windows left anyway.
    if facts.visible && !facts.cloaked && !facts.tool_window {
        facts.elevated = is_elevated_above_us(process_id(hwnd));
    }
    facts
}

/// The two rects of a window, in physical pixels.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// What `SetWindowPos` takes, with the invisible resize borders.
    pub window: Rect,
    /// What is seen (`DWMWA_EXTENDED_FRAME_BOUNDS`).
    pub visual: Rect,
}

impl Frame {
    /// The rect to pass to `SetWindowPos` so the visible frame is `target`.
    pub fn outer_for(&self, target: Rect) -> Rect {
        let left = self.visual.x - self.window.x;
        let top = self.visual.y - self.window.y;
        let right = self.window.right() - self.visual.right();
        let bottom = self.window.bottom() - self.visual.bottom();
        Rect::new(
            target.x - left,
            target.y - top,
            target.w + left + right,
            target.h + top + bottom,
        )
    }
}

pub fn window_rect(hwnd: Hwnd) -> Option<Rect> {
    let mut rect = RECT::default();
    // SAFETY: the out pointer is a local.
    unsafe { GetWindowRect(raw(hwnd), &mut rect) }.ok()?;
    Some(from_rect(rect))
}

pub fn frame_bounds(hwnd: Hwnd) -> Option<Frame> {
    let window = window_rect(hwnd)?;
    // A minimized window has no meaningful frame bounds.
    let visual = attribute::<RectValue>(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS)
        .map(|value| from_rect(value.0))
        .filter(|visual| visual.w > 0 && visual.h > 0 && !is_minimized(hwnd))
        .unwrap_or(window);
    Some(Frame { window, visual })
}

#[derive(Default)]
#[repr(transparent)]
struct RectValue(RECT);

/// Asks a window to close, without waiting for it.
pub fn close(hwnd: Hwnd) {
    // SAFETY: WM_CLOSE carries no pointers.
    if let Err(error) = unsafe { SendNotifyMessageW(raw(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) } {
        log::warn!("close {:#x}: {error}", hwnd.0);
    }
}

pub fn minimize(hwnd: Hwnd) {
    // SAFETY: plain call; asynchronous so a hung app cannot block us.
    let _ = unsafe { ShowWindowAsync(raw(hwnd), SW_MINIMIZE) };
}

pub fn maximize(hwnd: Hwnd) {
    // SAFETY: as above.
    let _ = unsafe { ShowWindowAsync(raw(hwnd), SW_MAXIMIZE) };
}

/// Like [`restore_down`], but done when it returns, so the frame can be read.
/// A hung window is only asked.
pub fn restore_down_now(hwnd: Hwnd) {
    // SAFETY: plain calls.
    unsafe {
        if IsHungAppWindow(raw(hwnd)).as_bool() {
            restore_down(hwnd);
        } else {
            let _ = ShowWindow(raw(hwnd), SW_SHOWNOACTIVATE);
        }
    }
}

/// Leaves the minimized or maximized state without activating.
pub fn restore_down(hwnd: Hwnd) {
    // SAFETY: as above.
    let _ = unsafe { ShowWindowAsync(raw(hwnd), SW_SHOWNOACTIVATE) };
}

pub fn set_topmost(hwnd: Hwnd, topmost: bool) {
    let after = if topmost {
        HWND_TOPMOST
    } else {
        HWND_NOTOPMOST
    };
    // SAFETY: only the z-order changes.
    let result = unsafe {
        SetWindowPos(
            raw(hwnd),
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        )
    };
    if let Err(error) = result {
        log::warn!("set topmost {:#x}: {error}", hwnd.0);
    }
}
