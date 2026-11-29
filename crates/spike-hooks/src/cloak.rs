//! Cloaking another process's window through the shell's undocumented view
//! interface, the way GlazeWM does it (see `docs/research/hooks-and-cloak.md`).
//!
//! Sequence: `CoCreateInstance(ImmersiveShell)` as `IServiceProvider` →
//! `QueryService(IApplicationViewCollection)` → `GetViewForHwnd` (vtable slot 6)
//! → `IApplicationView::SetCloak(1, 2 | 0)` (vtable slot 12).

use std::ffi::c_void;
use std::ptr::null_mut;

use windows::Win32::Foundation::{E_FAIL, HWND};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IServiceProvider,
};
use windows::core::{Error, GUID, HRESULT, IUnknown, Interface, Result};

pub const CLSID_IMMERSIVE_SHELL: GUID = GUID::from_u128(0xC2F03A33_21F5_47FA_B4BB_156362A2F239);
pub const IID_APPLICATION_VIEW_COLLECTION: GUID =
    GUID::from_u128(0x1841C6D7_4F9D_42C0_AF41_8747538F10E5);
pub const IID_APPLICATION_VIEW: GUID = GUID::from_u128(0x372E1D3B_38D3_42E4_A15B_8AB2B178F513);

const SLOT_GET_VIEW_FOR_HWND: usize = 6;
const SLOT_SET_CLOAK: usize = 12;

type GetViewForHwnd = unsafe extern "system" fn(*mut c_void, HWND, *mut *mut c_void) -> HRESULT;
type SetCloak = unsafe extern "system" fn(*mut c_void, u32, i32) -> HRESULT;

pub struct Cloaker {
    views: IUnknown,
}

/// # Safety
/// `object` must be a live COM object whose vtable has at least `slot + 1` entries.
unsafe fn slot(object: *mut c_void, slot: usize) -> *const c_void {
    // SAFETY: a COM object starts with a pointer to its vtable.
    unsafe { *(*(object as *const *const *const c_void)).add(slot) }
}

impl Cloaker {
    /// Initialises COM (apartment threaded) on the calling thread.
    pub fn new() -> Result<Self> {
        // SAFETY: plain COM calls; every out pointer is checked before use.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let shell: IServiceProvider =
                CoCreateInstance(&CLSID_IMMERSIVE_SHELL, None, CLSCTX_ALL)?;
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
            Ok(Self {
                views: IUnknown::from_raw(views),
            })
        }
    }

    pub fn set(&self, hwnd: HWND, cloaked: bool) -> Result<()> {
        // SAFETY: slot numbers and signatures match the interfaces named above.
        unsafe {
            let get: GetViewForHwnd =
                std::mem::transmute(slot(self.views.as_raw(), SLOT_GET_VIEW_FOR_HWND));
            let mut view = null_mut();
            get(self.views.as_raw(), hwnd, &mut view).ok()?;
            if view.is_null() {
                return Err(Error::from_hresult(E_FAIL));
            }
            let view = IUnknown::from_raw(view);
            let set: SetCloak = std::mem::transmute(slot(view.as_raw(), SLOT_SET_CLOAK));
            set(view.as_raw(), 1, if cloaked { 2 } else { 0 }).ok()
        }
    }
}

/// The `DWMWA_CLOAKED` value: 0 means not cloaked, 2 means cloaked by the shell.
pub fn cloaked_state(hwnd: HWND) -> u32 {
    let mut value = 0u32;
    // SAFETY: the buffer is a u32 and its size is passed.
    let _ = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut value).cast(),
            size_of::<u32>() as u32,
        )
    };
    value
}
