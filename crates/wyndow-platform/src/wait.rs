//! The Events thread's one blocking wait: window messages (and with them
//! WinEvent callbacks) plus any number of kernel handles. The pipe, and later
//! the timer, config watch and socket, register a handle and a handler here.

#![allow(unsafe_code)]

use std::io;

use windows::Win32::Foundation::{HANDLE, WAIT_FAILED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::INFINITE;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_NOREMOVE,
    PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage, WM_QUIT, WM_USER,
};

/// What a handler wants done with its handle after being called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    Yes,
    No,
}

pub type Handler = Box<dyn FnMut(&mut Registry) -> Keep>;

struct Entry {
    handle: HANDLE,
    handler: Option<Handler>,
}

/// The handles being waited on. Handlers may add more.
#[derive(Default)]
pub struct Registry {
    entries: Vec<Entry>,
}

impl Registry {
    /// The handle must stay valid until its handler returns [`Keep::No`] or the
    /// loop ends.
    pub fn add(&mut self, handle: HANDLE, handler: Handler) {
        self.entries.push(Entry {
            handle,
            handler: Some(handler),
        });
    }
}

/// Creates the calling thread's message queue, so that others may post to it
/// before [`run`] is reached.
pub fn ensure_queue() {
    let mut message = MSG::default();
    // SAFETY: peeks at nothing, into a local.
    let _ = unsafe { PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE) };
}

/// Blocks until `WM_QUIT`, dispatching messages and calling handlers.
pub fn run(mut registry: Registry) -> io::Result<()> {
    let mut handles: Vec<HANDLE> = Vec::with_capacity(16);
    loop {
        handles.clear();
        handles.extend(registry.entries.iter().map(|entry| entry.handle));
        // SAFETY: every registered handle is valid, per `Registry::add`.
        let woke = unsafe {
            MsgWaitForMultipleObjectsEx(Some(&handles), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        if woke == WAIT_FAILED {
            return Err(io::Error::last_os_error());
        }
        let index = woke.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        if index < handles.len()
            && let Some(mut handler) = registry.entries[index].handler.take()
        {
            match handler(&mut registry) {
                Keep::Yes => registry.entries[index].handler = Some(handler),
                Keep::No => {
                    registry.entries.remove(index);
                }
            }
        }
        // Drain the queue after every wake so neither source starves the other.
        let mut message = MSG::default();
        // SAFETY: standard message pump over a local MSG.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                if message.message == WM_QUIT {
                    return Ok(());
                }
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}
