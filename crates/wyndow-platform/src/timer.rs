//! One waitable timer: armed by Core, waited on by the Events thread.

#![allow(unsafe_code)]

use std::io;
use std::sync::Arc;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{
    CancelWaitableTimer, CreateWaitableTimerExW, SetWaitableTimer, TIMER_ALL_ACCESS,
};
use windows::core::PCWSTR;

use crate::wait::{Keep, Registry};

struct Handle(HANDLE);

// SAFETY: a kernel handle, and the timer calls are safe from any thread.
unsafe impl Send for Handle {}
// SAFETY: as above.
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: our handle, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Fires once per arming.
#[derive(Clone)]
pub struct Timer(Arc<Handle>);

impl Timer {
    pub fn new() -> io::Result<Timer> {
        // SAFETY: no name and default security. Without the manual-reset flag a
        // wait consumes the signal.
        let handle =
            unsafe { CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS.0) }?;
        Ok(Timer(Arc::new(Handle(handle))))
    }

    /// Fires `after` from now, replacing any earlier arming; `None` disarms.
    pub fn set(&self, after: Option<Duration>) {
        let handle = self.0.0;
        let result = match after {
            // SAFETY: the handle is ours; a negative due time is relative, in
            // units of 100 ns.
            Some(after) => unsafe {
                let due = -i64::try_from(after.as_nanos() / 100)
                    .unwrap_or(i64::MAX)
                    .max(1);
                SetWaitableTimer(handle, &due, 0, None, None, false)
            },
            // SAFETY: the handle is ours.
            None => unsafe { CancelWaitableTimer(handle) },
        };
        if let Err(error) = result {
            log::error!("waitable timer: {error}");
        }
    }

    /// Calls `fired` on the thread running the registry.
    pub fn register(&self, registry: &mut Registry, fired: impl Fn() + 'static) {
        let keep = self.clone();
        registry.add(
            self.0.0,
            Box::new(move |_| {
                // The handle lives as long as this handler.
                let _ = &keep;
                fired();
                Keep::Yes
            }),
        );
    }
}
