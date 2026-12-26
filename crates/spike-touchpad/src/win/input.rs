//! A thread's message-only window that reads the touchpad with Raw Input, as
//! the Input thread of Wyndow would, and optionally holds a keyboard hook to
//! time key presses. It is driven by `SendMessageW`, so that every change is
//! done when the call returns.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc::Sender;

use spike_hooks::sys;
use spike_touchpad::frame::{Assembler, Frame};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEHID, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use super::Result;
use super::hid::{Device, PAGE_DIGITIZER, USAGE_TOUCHPAD};

pub const REGISTER: u32 = WM_APP;
pub const UNREGISTER: u32 = WM_APP + 1;
pub const HOOK: u32 = WM_APP + 2;
pub const UNHOOK: u32 = WM_APP + 3;
/// The lparam is a `*const Frame` to take as if it had been read.
pub const INJECT: u32 = WM_APP + 4;

/// Marks the key presses this program injects to time them.
pub const PROBE: usize = 0x5350_4B54;

/// Raw Input reports seen since the start.
pub static REPORTS: AtomicU64 = AtomicU64::new(0);
/// When the probe key now in flight was sent, in QPC ticks.
pub static PROBE_SENT: AtomicI64 = AtomicI64::new(0);
/// Delays of probe keys, in QPC ticks.
pub static DELAYS: Mutex<Vec<i64>> = Mutex::new(Vec::new());
static HOOK_HANDLE: AtomicIsize = AtomicIsize::new(0);

/// A frame, or a raw report with its arrival in QPC ticks.
pub enum Event {
    Frame(Frame),
    Report(i64, Vec<u8>),
}

struct State {
    devices: HashMap<isize, (Option<Device>, Assembler)>,
    /// `None` in a helper: it reads the contact count and returns.
    events: Option<Sender<Event>>,
    buffer: Vec<u64>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Creates the window on the calling thread, which must then pump messages.
pub fn create(events: Option<Sender<Event>>) -> Result<HWND> {
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            devices: HashMap::new(),
            events,
            buffer: vec![0; 512],
        });
    });
    // SAFETY: static class data; the window lives with the thread.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        let instance = GetModuleHandleW(None)?;
        let class = w!("spike-touchpad-input");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        });
        Ok(CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            w!(""),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )?)
    }
}

/// Sends one of this module's messages to a window made by [`create`].
pub fn send(window: HWND, message: u32, lparam: isize) -> bool {
    // SAFETY: the only pointer passed is INJECT's, which outlives the call.
    unsafe { SendMessageW(window, message, None, Some(LPARAM(lparam))) }.0 != 0
}

fn register(window: HWND, on: bool) -> bool {
    let device = RAWINPUTDEVICE {
        usUsagePage: PAGE_DIGITIZER,
        usUsage: USAGE_TOUCHPAD,
        dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
        // Removal wants no window.
        hwndTarget: if on { window } else { HWND::default() },
    };
    // SAFETY: one device, and its size.
    unsafe { RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32) }.is_ok()
}

fn read(state: &mut State, input: HRAWINPUT) {
    let header = size_of::<RAWINPUTHEADER>() as u32;
    let mut size = (state.buffer.len() * 8) as u32;
    // SAFETY: the buffer holds `size` bytes, aligned for RAWINPUT.
    let read = unsafe {
        GetRawInputData(
            input,
            RID_INPUT,
            Some(state.buffer.as_mut_ptr().cast()),
            &mut size,
            header,
        )
    };
    if read == u32::MAX {
        return;
    }
    let raw = state.buffer.as_mut_ptr().cast::<RAWINPUT>();
    // SAFETY: Windows wrote a RAWINPUT there.
    let (kind, handle) = unsafe { ((*raw).header.dwType, (*raw).header.hDevice) };
    if kind != RIM_TYPEHID.0 {
        return;
    }
    // SAFETY: the type says the union holds HID data: `dwCount` reports of
    // `dwSizeHid` bytes, inside the `read` bytes just written.
    let (size, count, first) = unsafe {
        let hid = &raw mut (*raw).data.hid;
        (
            (*hid).dwSizeHid as usize,
            (*hid).dwCount as usize,
            (&raw mut (*hid).bRawData).cast::<u8>(),
        )
    };
    let (device, assembler) = state
        .devices
        .entry(handle.0 as isize)
        .or_insert_with(|| (open(handle), Assembler::default()));
    let Some(device) = device else { return };
    for index in 0..count {
        // SAFETY: report `index` of `count`, as above.
        let report = unsafe { std::slice::from_raw_parts_mut(first.add(index * size), size) };
        REPORTS.fetch_add(1, Ordering::Relaxed);
        let fingers = device.contact_count(report);
        if let Some(events) = &state.events {
            let _ = events.send(Event::Report(sys::qpc(), report.to_vec()));
        } else if fingers < 3 && !assembler.pending() {
            // The early return whose cost is the go or no-go.
            continue;
        }
        let scan = device.scan_time(report);
        let contacts = device.contacts(report);
        if let Some(frame) = assembler.push(fingers, scan, &contacts)
            && let Some(events) = &state.events
        {
            let _ = events.send(Event::Frame(frame));
        }
    }
}

fn open(handle: HANDLE) -> Option<Device> {
    Device::open(handle).ok()
}

unsafe extern "system" fn probe_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam.0 as u32 == WM_KEYDOWN {
        // SAFETY: for `WH_KEYBOARD_LL` the lparam points at this struct.
        let input = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if input.dwExtraInfo == PROBE {
            let delay = sys::qpc() - PROBE_SENT.load(Ordering::SeqCst);
            if let Ok(mut delays) = DELAYS.lock() {
                delays.push(delay);
            }
        }
    }
    // SAFETY: forwarding the arguments we were given.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_INPUT => STATE.with(|s| {
            if let Some(state) = s.borrow_mut().as_mut() {
                read(state, HRAWINPUT(lparam.0 as *mut _));
            }
        }),
        REGISTER => return LRESULT(register(window, true).into()),
        UNREGISTER => return LRESULT(register(window, false).into()),
        HOOK => {
            // SAFETY: a static callback in this module.
            let hook = unsafe {
                GetModuleHandleW(None).and_then(|instance| {
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(probe_hook), Some(instance.into()), 0)
                })
            };
            let Ok(hook) = hook else { return LRESULT(0) };
            HOOK_HANDLE.store(hook.0 as isize, Ordering::SeqCst);
            return LRESULT(1);
        }
        UNHOOK => {
            let hook = HOOK_HANDLE.swap(0, Ordering::SeqCst);
            if hook != 0 {
                // SAFETY: our own hook.
                let _ = unsafe { UnhookWindowsHookEx(HHOOK(hook as *mut _)) };
            }
            return LRESULT(1);
        }
        INJECT => {
            // SAFETY: `send` passes a live `Frame` for the length of the call.
            let frame = unsafe { &*(lparam.0 as *const Frame) };
            STATE.with(|s| {
                if let Some(events) = s.borrow().as_ref().and_then(|s| s.events.as_ref()) {
                    let _ = events.send(Event::Frame(frame.clone()));
                }
            });
            return LRESULT(1);
        }
        _ => {}
    }
    // SAFETY: forwarding the arguments; WM_INPUT must reach DefWindowProc.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}
