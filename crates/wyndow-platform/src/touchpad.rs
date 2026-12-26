//! The precision touchpad, read with Raw Input on the Input thread (T52).
//! Reports are decoded with the `HidP_*` functions into the recogniser of
//! `wyndow-core`. Everything is allocated when the gestures are turned on;
//! nothing per report.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE, HWND};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::Threading::SetEvent;
use windows::Win32::UI::Input::{
    GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUT, RAWINPUTDEVICE, RAWINPUTDEVICELIST,
    RID_DEVICE_INFO, RIDEV_INPUTSINK, RIDEV_REMOVE, RIDI_DEVICEINFO, RIDI_PREPARSEDDATA,
    RIM_TYPEHID, RegisterRawInputDevices,
};
use windows::core::w;
use wyndow_core::gesture::{
    Assembler, Contact, Frame, MOST_CONTACTS, Recogniser, Setup, Swipe, Tuning,
};

const PAGE_DIGITIZER: u16 = 0x0D;
const USAGE_TOUCHPAD: u16 = 0x05;
const PAGE_GENERIC: u16 = 0x01;
const USAGE_X: u16 = 0x30;
const USAGE_Y: u16 = 0x31;
const USAGE_TIP: u16 = 0x42;
const USAGE_CONFIDENCE: u16 = 0x47;
const USAGE_CONTACT_ID: u16 = 0x51;
const USAGE_CONTACT_COUNT: u16 = 0x54;
const USAGE_SCAN_TIME: u16 = 0x56;

/// The finger's progress through a swipe, in steps: written by the Input thread
/// at every report and read by whatever draws, at every frame.
#[derive(Clone, Default)]
pub struct Finger(Arc<Read>);

#[derive(Default)]
struct Read {
    progress: AtomicU32,
    /// An event set at every report, for a drawer that has no frames of its
    /// own; 0 for none.
    wake: AtomicIsize,
}

impl Finger {
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.progress.load(Ordering::Acquire))
    }

    pub fn set(&self, progress: f32) {
        self.0.progress.store(progress.to_bits(), Ordering::Release);
        let wake = self.0.wake.load(Ordering::Relaxed);
        if wake != 0 {
            // SAFETY: an event of `Previews`, which outlives the swipe; a
            // closed one only makes the call fail.
            let _ = unsafe { SetEvent(HANDLE(wake as *mut c_void)) };
        }
    }

    pub(crate) fn wake(&self, event: Option<HANDLE>) {
        let handle = event.map_or(0, |event| event.0 as isize);
        self.0.wake.store(handle, Ordering::Relaxed);
    }
}

/// What the Input thread needs to read swipes: the configured gestures and the
/// `gesture.*` tokens it applies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub setup: Setup,
    pub lock: f32,
    pub step: f32,
    pub speed_window: Duration,
    pub lost: Duration,
}

struct Device {
    handle: isize,
    /// The preparsed data, as `u64`s for its alignment.
    preparsed: Vec<u64>,
    /// The link collection of each finger slot.
    fingers: Vec<u16>,
    width: i32,
    height: i32,
    assembler: Assembler,
}

/// The handles of the precision touchpads present.
fn touchpads() -> Vec<HANDLE> {
    let size = size_of::<RAWINPUTDEVICELIST>() as u32;
    let mut count = 0;
    // SAFETY: a null list asks for the count.
    unsafe { GetRawInputDeviceList(None, &mut count, size) };
    let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
    // SAFETY: the list holds `count` entries.
    let written = unsafe { GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut count, size) };
    if written == u32::MAX {
        return Vec::new();
    }
    list.truncate(written as usize);
    list.iter()
        .filter(|d| d.dwType == RIM_TYPEHID)
        .filter(|d| {
            let mut info = RID_DEVICE_INFO {
                cbSize: size_of::<RID_DEVICE_INFO>() as u32,
                ..Default::default()
            };
            let mut bytes = info.cbSize;
            // SAFETY: the buffer is a RID_DEVICE_INFO of `bytes` bytes.
            let read = unsafe {
                GetRawInputDeviceInfoW(
                    Some(d.hDevice),
                    RIDI_DEVICEINFO,
                    Some((&raw mut info).cast::<c_void>()),
                    &mut bytes,
                )
            };
            // SAFETY: the list said this is a HID device.
            read != u32::MAX
                && unsafe {
                    let hid = info.Anonymous.hid;
                    hid.usUsagePage == PAGE_DIGITIZER && hid.usUsage == USAGE_TOUCHPAD
                }
        })
        .map(|d| d.hDevice)
        .collect()
}

impl Device {
    fn open(handle: HANDLE) -> Option<Device> {
        let mut bytes = 0;
        // SAFETY: a null buffer asks for the size.
        unsafe { GetRawInputDeviceInfoW(Some(handle), RIDI_PREPARSEDDATA, None, &mut bytes) };
        let mut preparsed = vec![0u64; (bytes as usize).div_ceil(8)];
        // SAFETY: the buffer holds `bytes` bytes.
        let read = unsafe {
            GetRawInputDeviceInfoW(
                Some(handle),
                RIDI_PREPARSEDDATA,
                Some(preparsed.as_mut_ptr().cast()),
                &mut bytes,
            )
        };
        if read == u32::MAX || bytes == 0 {
            return None;
        }
        let mut device = Device {
            handle: handle.0 as isize,
            preparsed,
            fingers: Vec::new(),
            width: 0,
            height: 0,
            assembler: Assembler::default(),
        };
        let mut caps = HIDP_CAPS::default();
        // SAFETY: the preparsed data came from Windows.
        unsafe { HidP_GetCaps(device.data(), &mut caps) }
            .ok()
            .ok()?;
        let mut length = caps.NumberInputValueCaps;
        let mut values = vec![HIDP_VALUE_CAPS::default(); usize::from(length)];
        // SAFETY: the array holds `length` entries.
        unsafe { HidP_GetValueCaps(HidP_Input, values.as_mut_ptr(), &mut length, device.data()) }
            .ok()
            .ok()?;
        values.truncate(usize::from(length));
        for value in &values {
            // SAFETY: both arms of the union begin with the usage.
            let usage = unsafe { value.Anonymous.NotRange.Usage };
            match (value.UsagePage, usage) {
                (PAGE_DIGITIZER, USAGE_CONTACT_ID) => device.fingers.push(value.LinkCollection),
                (PAGE_GENERIC, USAGE_X) => device.width = value.LogicalMax,
                (PAGE_GENERIC, USAGE_Y) => device.height = value.LogicalMax,
                _ => {}
            }
        }
        device.fingers.sort_unstable();
        device.fingers.dedup();
        (!device.fingers.is_empty() && device.width > 0 && device.height > 0).then_some(device)
    }

    fn data(&self) -> PHIDP_PREPARSED_DATA {
        PHIDP_PREPARSED_DATA(self.preparsed.as_ptr() as isize)
    }

    fn value(&self, page: u16, link: u16, usage: u16, report: &[u8]) -> u32 {
        let mut value = 0;
        // SAFETY: the preparsed data is this device's. A failure leaves zero.
        let _ = unsafe {
            HidP_GetUsageValue(
                HidP_Input,
                page,
                Some(link),
                usage,
                &mut value,
                self.data(),
                report,
            )
        };
        value
    }

    fn contact(&self, link: u16, report: &mut [u8]) -> Contact {
        let mut usages = [0u16; 8];
        let mut length = usages.len() as u32;
        // SAFETY: the list holds `length` entries.
        let status = unsafe {
            HidP_GetUsages(
                HidP_Input,
                PAGE_DIGITIZER,
                Some(link),
                usages.as_mut_ptr(),
                &mut length,
                self.data(),
                report,
            )
        };
        let on = if status.is_ok() {
            &usages[..(length as usize).min(usages.len())]
        } else {
            &[]
        };
        Contact {
            id: self.value(PAGE_DIGITIZER, link, USAGE_CONTACT_ID, report),
            x: self.value(PAGE_GENERIC, link, USAGE_X, report) as i32,
            y: self.value(PAGE_GENERIC, link, USAGE_Y, report) as i32,
            tip: on.contains(&USAGE_TIP),
            confidence: on.contains(&USAGE_CONFIDENCE),
        }
    }
}

/// The touchpad while gestures are on.
pub(crate) struct Touchpad {
    settings: Settings,
    finger: Finger,
    recogniser: Recogniser,
    /// Opened as their first reports come.
    devices: Vec<Device>,
    /// For `GetRawInputData`; reports are read in place.
    pub(crate) buffer: Vec<u64>,
    registered: bool,
    /// When the last report of a swipe was read.
    heard: Instant,
    /// The contacts of the last report not yet asked about.
    contacts: Option<usize>,
}

impl Touchpad {
    /// Registers with Raw Input, if there is a precision touchpad.
    pub(crate) fn new(window: HWND, settings: Settings, finger: Finger) -> Touchpad {
        let registered = if touchpads().is_empty() {
            log::info!("no precision touchpad: no gestures");
            false
        } else {
            register(Some(window))
        };
        Touchpad {
            settings,
            finger,
            recogniser: Recogniser::new(settings.setup),
            devices: Vec::with_capacity(2),
            buffer: vec![0; 512],
            registered,
            heard: Instant::now(),
            contacts: None,
        }
    }

    /// `None` if nothing was read since the last call. Else whether the
    /// reports that follow may wait: fewer than three fingers were down and no
    /// swipe is under way.
    pub(crate) fn take_rest(&mut self) -> Option<bool> {
        let contacts = self.contacts.take()?;
        Some(
            contacts < 3
                && !self.recogniser.busy()
                && !self.devices.iter().any(|d| d.assembler.pending()),
        )
    }

    /// When a swipe under way is lost for want of reports.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.recogniser
            .driving()
            .then(|| self.heard + self.settings.lost)
    }

    pub(crate) fn expire(&mut self, now: Instant) -> Option<Swipe> {
        if self.deadline()? > now {
            return None;
        }
        self.recogniser.lost()
    }

    /// The HID reports of the `WM_INPUT` now in `buffer`. `out` is called for
    /// what Core must hear of; plain movement only moves [`Finger`].
    ///
    /// # Safety
    ///
    /// `buffer` holds a `RAWINPUT` of type HID as Windows wrote it.
    pub(crate) unsafe fn read(&mut self, mut out: impl FnMut(Swipe)) {
        let raw = self.buffer.as_mut_ptr().cast::<RAWINPUT>();
        // SAFETY: the caller's promise: `dwCount` reports of `dwSizeHid` bytes
        // follow the header, within the buffer.
        let (handle, size, count, first) = unsafe {
            let hid = &raw mut (*raw).data.hid;
            (
                (*raw).header.hDevice,
                (*hid).dwSizeHid as usize,
                (*hid).dwCount as usize,
                (&raw mut (*hid).bRawData).cast::<u8>(),
            )
        };
        let index = match self
            .devices
            .iter()
            .position(|d| d.handle == handle.0 as isize)
        {
            Some(index) => index,
            None => {
                let Some(device) = Device::open(handle) else {
                    return;
                };
                self.devices.push(device);
                self.devices.len() - 1
            }
        };
        for at in 0..count {
            // SAFETY: report `at` of `count`, as above.
            let report = unsafe { std::slice::from_raw_parts_mut(first.add(at * size), size) };
            let device = &mut self.devices[index];
            let fingers = device.value(PAGE_DIGITIZER, 0, USAGE_CONTACT_COUNT, report) as usize;
            self.contacts = Some(fingers);
            // The early return: one finger moving the pointer ends here.
            if fingers < 3 && !self.recogniser.busy() && !device.assembler.pending() {
                continue;
            }
            // Also for half a frame, which `frame` does not see.
            self.heard = Instant::now();
            let scan = device.value(PAGE_DIGITIZER, 0, USAGE_SCAN_TIME, report);
            let mut slots = [Contact::default(); MOST_CONTACTS];
            let used = device.fingers.len().min(MOST_CONTACTS);
            for (slot, &link) in slots.iter_mut().zip(&device.fingers) {
                *slot = device.contact(link, report);
            }
            let Some(frame) = device
                .assembler
                .push(fingers, scan, slots[..used].iter().copied())
            else {
                continue;
            };
            let tuning = Tuning {
                width: device.width,
                height: device.height,
                lock: self.settings.lock,
                step: self.settings.step,
                speed_window: self.settings.speed_window.as_secs_f32(),
            };
            self.frame(&frame, &tuning, &mut out);
        }
    }

    /// One whole frame, read from a device or, in a debug build, made up.
    pub(crate) fn frame(&mut self, frame: &Frame, tuning: &Tuning, out: &mut impl FnMut(Swipe)) {
        self.heard = Instant::now();
        self.contacts = Some(frame.fingers().count());
        let Some(swipe) = self.recogniser.push(frame, tuning) else {
            return;
        };
        match swipe {
            Swipe::Begin { progress, .. } => self.finger.set(progress),
            Swipe::Move { progress, turned } => {
                self.finger.set(progress);
                if !turned {
                    return;
                }
            }
            Swipe::End { progress, .. } => self.finger.set(progress),
            Swipe::Lost => {}
        }
        out(swipe);
    }

    /// A tuning for made-up frames.
    #[cfg(any(debug_assertions, feature = "bench"))]
    pub(crate) fn test_tuning(&self) -> Tuning {
        Tuning {
            width: 1200,
            height: 800,
            lock: self.settings.lock,
            step: self.settings.step,
            speed_window: self.settings.speed_window.as_secs_f32(),
        }
    }
}

impl Drop for Touchpad {
    fn drop(&mut self) {
        if self.registered {
            register(None);
        }
    }
}

/// Registers the touchpad collection for `window`, or removes it.
fn register(window: Option<HWND>) -> bool {
    let device = RAWINPUTDEVICE {
        usUsagePage: PAGE_DIGITIZER,
        usUsage: USAGE_TOUCHPAD,
        dwFlags: if window.is_some() {
            RIDEV_INPUTSINK
        } else {
            RIDEV_REMOVE
        },
        hwndTarget: window.unwrap_or_default(),
    };
    // SAFETY: one device, and its size.
    let result = unsafe { RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32) };
    if let Err(error) = &result {
        log::warn!("touchpad registration: {error}");
    }
    result.is_ok()
}

/// Whether Windows still acts on swipes with `fingers` fingers: anything but
/// Nothing in Settings. An absent value is Windows' default, which acts.
pub fn windows_swipes_on(fingers: u8) -> bool {
    let value = if fingers == 3 {
        w!("ThreeFingerSlideEnabled")
    } else {
        w!("FourFingerSlideEnabled")
    };
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the buffer is a u32 and its size is passed.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad"),
            value,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&mut size),
        )
    };
    result != ERROR_SUCCESS || data != 0
}
