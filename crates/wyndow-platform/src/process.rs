//! Process-wide things: single instance, console, local time.

#![allow(unsafe_code)]

use std::sync::OnceLock;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LPARAM, SYSTEMTIME, WPARAM,
};
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, SetConsoleCtrlHandler,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentThread, GetCurrentThreadId, SetThreadPriority,
    THREAD_PRIORITY_ABOVE_NORMAL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_SETFOREGROUND, MessageBoxW, PostThreadMessageW, WM_QUIT,
};
use windows::core::{BOOL, HSTRING, w};

/// Holds the named mutex that marks the running instance (D23).
pub struct Instance(HANDLE);

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: our handle, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// `None` if another instance holds `Local\wyndow`.
pub fn single_instance() -> Option<Instance> {
    // SAFETY: a static name.
    let handle = unsafe { CreateMutexW(None, false, w!("Local\\wyndow")) }.ok()?;
    // SAFETY: read right after the call that sets it.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        drop(Instance(handle));
        return None;
    }
    Some(Instance(handle))
}

/// Lets a GUI-subsystem process write to the console that started it. Redirected
/// output works without this.
pub fn attach_parent_console() {
    // SAFETY: no pointers. Failure means there is no parent console.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Whether anything can read stderr: a console, a pipe, a file or the null
/// device. A GUI process started from Explorer or at login has none.
pub fn has_stderr() -> bool {
    // SAFETY: no pointers; the handle is only compared.
    unsafe { GetStdHandle(STD_ERROR_HANDLE) }.is_ok_and(|handle| !handle.is_invalid())
}

/// An error box titled `Wyndow`. Returns when it is closed.
pub fn error_box(text: &str) {
    let text = HSTRING::from(text);
    // SAFETY: both strings outlive the call; there is no owner window.
    unsafe { MessageBoxW(None, &text, w!("Wyndow"), MB_ICONERROR | MB_SETFOREGROUND) };
}

static ON_INTERRUPT: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

unsafe extern "system" fn control_handler(_: u32) -> BOOL {
    if let Some(action) = ON_INTERRUPT.get() {
        action();
    }
    // Let the default handler end the process.
    false.into()
}

/// Runs `action` on Ctrl-C, Ctrl-Break or a closing console, on its own thread.
pub fn on_interrupt(action: impl Fn() + Send + Sync + 'static) {
    if ON_INTERRUPT.set(Box::new(action)).is_ok() {
        // SAFETY: a static handler.
        if let Err(error) = unsafe { SetConsoleCtrlHandler(Some(control_handler), true) } {
            log::debug!("no console control handler: {error}");
        }
    }
}

pub fn current_thread_id() -> u32 {
    // SAFETY: no arguments.
    unsafe { GetCurrentThreadId() }
}

/// For the threads that stand between an event and the windows moving. A new
/// window's own start-up keeps every core busy just when its event arrives, and
/// at normal priority Wyndow waits a whole time slice for one. They block when
/// idle, so this costs no CPU.
pub fn raise_thread_priority() {
    // SAFETY: the pseudo handle of this thread.
    let result = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) };
    if let Err(error) = result {
        log::warn!("thread priority: {error}");
    }
}

/// Ends the message loop of a thread.
pub fn post_quit(thread: u32) -> bool {
    // SAFETY: a thread message with no pointers.
    unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) }.is_ok()
}

fn local_time() -> SYSTEMTIME {
    // SAFETY: no arguments.
    unsafe { GetLocalTime() }
}

/// `2026-11-29 21:45:00.123`.
pub fn timestamp() -> String {
    let t = local_time();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}
