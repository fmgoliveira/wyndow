//! The compositor's clock, and the waits of the Animator thread (T23).

#![allow(unsafe_code)]

use std::io;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Graphics::DirectComposition::DCompositionWaitForCompositorClock;
use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmFlush, DwmGetCompositionTimingInfo};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentThread, INFINITE, SetEvent, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
    PeekMessageW, QS_ALLINPUT, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SystemParametersInfoW,
};
use windows::core::BOOL;

use crate::trace;

/// A frame wait ends after this even if the clock stops, as with the display
/// off.
const CLOCK_GUARD_MS: u32 = 100;

/// Ends a wait of the thread that owns the overlays. Auto-reset.
pub struct Waker(HANDLE);

// SAFETY: an event handle may be used from any thread.
unsafe impl Send for Waker {}
// SAFETY: as above.
unsafe impl Sync for Waker {}

impl Waker {
    pub fn new() -> io::Result<Waker> {
        // SAFETY: an unnamed event with default security.
        let event = unsafe { CreateEventW(None, false, false, None) }?;
        Ok(Waker(event))
    }

    pub fn wake(&self) {
        // SAFETY: the handle is ours and open.
        let _ = unsafe { SetEvent(self.0) };
    }
}

impl Drop for Waker {
    fn drop(&mut self) {
        // SAFETY: closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Blocks until the compositor starts its next frame, or `waker` is used.
pub fn wait_frame(waker: &Waker) {
    // SAFETY: the handle outlives the call.
    unsafe { DCompositionWaitForCompositorClock(Some(&[waker.0]), CLOCK_GUARD_MS) };
}

/// Blocks until `waker` is used or a message arrives. False if `limit` passed
/// first.
pub fn wait(waker: &Waker, limit: Option<Duration>) -> bool {
    let milliseconds = limit.map_or(INFINITE, |limit| {
        u32::try_from(limit.as_millis()).unwrap_or(INFINITE - 1)
    });
    // SAFETY: the handle outlives the call.
    let woke = unsafe {
        MsgWaitForMultipleObjectsEx(
            Some(&[waker.0]),
            milliseconds,
            QS_ALLINPUT,
            MWMO_INPUTAVAILABLE,
        )
    };
    if woke != WAIT_TIMEOUT && woke != WAIT_OBJECT_0 && woke.0 != WAIT_OBJECT_0.0 + 1 {
        log::warn!("animator wait: {:?}", io::Error::last_os_error());
    }
    woke != WAIT_TIMEOUT
}

/// Dispatches what is queued for this thread's windows.
pub fn pump_messages() {
    let mut message = MSG::default();
    // SAFETY: standard message dispatch.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&message);
        }
    }
}

/// Seconds between two compositor frames.
pub fn frame_period() -> f64 {
    let mut timing = DWM_TIMING_INFO {
        cbSize: size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `cbSize` is set; a null window asks for the desktop.
    let known = unsafe { DwmGetCompositionTimingInfo(Default::default(), &mut timing) }.is_ok();
    let period = timing.qpcRefreshPeriod;
    if known && period > 0 {
        period as f64 / trace::ticks_per_second() as f64
    } else {
        1.0 / 60.0
    }
}

/// Waits until what was just changed is on screen.
pub fn flush() {
    // SAFETY: no arguments.
    let _ = unsafe { DwmFlush() };
}

/// P2: the thread that moves proxies must not be late under load.
pub fn raise_thread_priority() {
    // SAFETY: the pseudo handle of this thread.
    let result = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
    if let Err(error) = result {
        log::warn!("animator priority: {error}");
    }
}

/// Windows' "Animation effects" setting.
pub fn system_animations_enabled() -> bool {
    let mut enabled = BOOL(1);
    // SAFETY: this action writes one BOOL.
    let result = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    result.is_err() || enabled.as_bool()
}
