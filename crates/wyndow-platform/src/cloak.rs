//! Cloaking another process's window through the shell's undocumented view
//! interface (D21), with `ShowWindow` as the fallback. Facts and call sequence:
//! `docs/research/hooks-and-cloak.md`.
//!
//! Use [`crate::restore::Guard`], which records every cloak so it can be undone.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ptr::null_mut;

use windows::Win32::Foundation::{E_FAIL, HWND};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, IServiceProvider,
};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNA, ShowWindowAsync};
use windows::core::{Error, GUID, HRESULT, IUnknown, Interface, Result};

use crate::window::{self, Hwnd};

const CLSID_IMMERSIVE_SHELL: GUID = GUID::from_u128(0xC2F03A33_21F5_47FA_B4BB_156362A2F239);
/// Both the service id and the interface id.
const IID_APPLICATION_VIEW_COLLECTION: GUID =
    GUID::from_u128(0x1841C6D7_4F9D_42C0_AF41_8747538F10E5);

const SLOT_GET_VIEW_FOR_HWND: usize = 6;
const SLOT_SET_CLOAK: usize = 12;

type GetViewForHwnd = unsafe extern "system" fn(*mut c_void, HWND, *mut *mut c_void) -> HRESULT;
type SetCloak = unsafe extern "system" fn(*mut c_void, u32, i32) -> HRESULT;

thread_local! {
    // `ManuallyDrop`: a thread-local destructor runs under the loader lock,
    // where releasing a proxy to another process can hang the exit.
    static SHELL: RefCell<Option<ManuallyDrop<IUnknown>>> = const { RefCell::new(None) };
    /// Windows hidden by the fallback, to be shown again rather than uncloaked.
    static HIDDEN: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
}

fn view_collection() -> Result<IUnknown> {
    // SAFETY: plain COM calls; the out pointer is checked before use.
    unsafe {
        // Fails harmlessly if the thread already initialised COM.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let shell: IServiceProvider = CoCreateInstance(&CLSID_IMMERSIVE_SHELL, None, CLSCTX_ALL)?;
        let mut views = null_mut();
        (shell.vtable().QueryService)(
            shell.as_raw(),
            &IID_APPLICATION_VIEW_COLLECTION,
            &IID_APPLICATION_VIEW_COLLECTION,
            &mut views,
        )
        .ok()?;
        if views.is_null() {
            return Err(Error::from_hresult(E_FAIL));
        }
        Ok(IUnknown::from_raw(views))
    }
}

/// # Safety
/// `object` must be a live COM object whose vtable has more than `slot` entries.
unsafe fn slot(object: *mut c_void, slot: usize) -> *const c_void {
    // SAFETY: a COM object starts with a pointer to its vtable.
    unsafe { *(*(object as *const *const *const c_void)).add(slot) }
}

fn set_cloak(views: &IUnknown, hwnd: Hwnd, cloaked: bool) -> Result<()> {
    // SAFETY: slot numbers and signatures match the shell's interfaces; the view
    // is owned and released by `IUnknown`.
    unsafe {
        let get: GetViewForHwnd = std::mem::transmute::<*const c_void, GetViewForHwnd>(slot(
            views.as_raw(),
            SLOT_GET_VIEW_FOR_HWND,
        ));
        let mut view = null_mut();
        get(views.as_raw(), window::raw(hwnd), &mut view).ok()?;
        if view.is_null() {
            return Err(Error::from_hresult(E_FAIL));
        }
        let view = IUnknown::from_raw(view);
        let set: SetCloak =
            std::mem::transmute::<*const c_void, SetCloak>(slot(view.as_raw(), SLOT_SET_CLOAK));
        set(view.as_raw(), 1, if cloaked { 2 } else { 0 }).ok()
    }
}

/// The interfaces die with Explorer: create them again and retry once.
fn through_shell(hwnd: Hwnd, cloaked: bool) -> Result<()> {
    SHELL.with_borrow_mut(|shell| {
        let mut fresh = false;
        loop {
            if shell.is_none() {
                *shell = Some(ManuallyDrop::new(view_collection()?));
                fresh = true;
            }
            let Some(views) = shell.as_ref() else {
                return Err(Error::from_hresult(E_FAIL));
            };
            match set_cloak(views, hwnd, cloaked) {
                Err(_) if !fresh => drop(shell.take().map(ManuallyDrop::into_inner)),
                result => return result,
            }
        }
    })
}

/// Hides a window of another process. Returns false if it is gone.
pub fn cloak(hwnd: Hwnd) -> bool {
    match through_shell(hwnd, true) {
        Ok(()) => true,
        Err(error) if window::exists(hwnd) => {
            log::warn!("cloak {:#x} failed ({error}); hiding it instead", hwnd.0);
            HIDDEN.with_borrow_mut(|hidden| hidden.insert(hwnd.0));
            // SAFETY: plain asynchronous call.
            let _ = unsafe { ShowWindowAsync(window::raw(hwnd), SW_HIDE) };
            true
        }
        Err(_) => false,
    }
}

pub fn uncloak(hwnd: Hwnd) {
    if HIDDEN.with_borrow_mut(|hidden| hidden.remove(&hwnd.0)) {
        // SAFETY: plain asynchronous call.
        let _ = unsafe { ShowWindowAsync(window::raw(hwnd), SW_SHOWNA) };
        return;
    }
    if let Err(error) = through_shell(hwnd, false)
        && window::exists(hwnd)
    {
        log::warn!("uncloak {:#x} failed: {error}", hwnd.0);
    }
}

/// Shows a window recorded by an earlier run, however it was hidden.
pub fn reveal(hwnd: Hwnd, was_hidden: bool) {
    if was_hidden {
        HIDDEN.with_borrow_mut(|hidden| hidden.insert(hwnd.0));
    }
    uncloak(hwnd);
}

/// Whether the fallback, not the shell, is hiding this window.
pub fn used_fallback(hwnd: Hwnd) -> bool {
    HIDDEN.with_borrow(|hidden| hidden.contains(&hwnd.0))
}
