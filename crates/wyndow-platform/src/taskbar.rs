//! Taking a window's button off the taskbar, for
//! `general.show_all_in_taskbar: false`. A cloaked window keeps its button
//! otherwise (`docs/research/hooks-and-cloak.md`). GlazeWM uses the same calls.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::mem::ManuallyDrop;

use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Shell::{ITaskbarList, TaskbarList};

use crate::window::{self, Hwnd};

thread_local! {
    // `ManuallyDrop`: see `cloak`.
    static LIST: RefCell<Option<ManuallyDrop<ITaskbarList>>> = const { RefCell::new(None) };
}

fn create() -> windows::core::Result<ITaskbarList> {
    // SAFETY: plain COM calls.
    unsafe {
        // Fails harmlessly if the thread already initialised COM.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let list: ITaskbarList = CoCreateInstance(&TaskbarList, None, CLSCTX_ALL)?;
        list.HrInit()?;
        Ok(list)
    }
}

/// Adds or removes the window's taskbar button.
pub fn set_visible(hwnd: Hwnd, visible: bool) {
    let result = LIST.with_borrow_mut(|list| {
        // The interface dies with Explorer: create it again and retry once.
        let mut fresh = false;
        loop {
            if list.is_none() {
                *list = Some(ManuallyDrop::new(create()?));
                fresh = true;
            }
            let Some(taskbar) = list.as_ref() else {
                return Ok(());
            };
            // SAFETY: the interface is initialised; any handle may be passed.
            let result = unsafe {
                if visible {
                    taskbar.AddTab(window::raw(hwnd))
                } else {
                    taskbar.DeleteTab(window::raw(hwnd))
                }
            };
            match result {
                Err(_) if !fresh => drop(list.take().map(ManuallyDrop::into_inner)),
                result => return result,
            }
        }
    });
    if let Err(error) = result
        && window::exists(hwnd)
    {
        log::warn!("taskbar button of {:#x}: {error}", hwnd.0);
    }
}
