pub mod cpu;
pub mod helper;
pub mod hid;
pub mod input;
pub mod session;
pub mod ui;

use std::time::{Duration, Instant};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
    TranslateMessage,
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn pump() {
    let mut message = MSG::default();
    // SAFETY: standard message dispatch over a local MSG.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Sleeps for `duration` in the message wait, so that it costs nothing and
/// the window still answers.
pub fn wait(duration: Duration) {
    let end = Instant::now() + duration;
    loop {
        pump();
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        // SAFETY: waits on the message queue only.
        unsafe {
            MsgWaitForMultipleObjects(None, false, left.as_millis() as u32 + 1, QS_ALLINPUT);
        }
    }
}
