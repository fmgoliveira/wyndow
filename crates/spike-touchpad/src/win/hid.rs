//! The precision touchpad's collection, decoded with the `HidP_*` functions.

use std::ffi::c_void;

use spike_touchpad::frame::Contact;
use windows::Win32::Devices::HumanInterfaceDevice::*;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::UI::Input::{
    GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RID_DEVICE_INFO,
    RIDI_DEVICEINFO, RIDI_PREPARSEDDATA, RIM_TYPEHID,
};

use super::Result;

pub const PAGE_DIGITIZER: u16 = 0x0D;
pub const USAGE_TOUCHPAD: u16 = 0x05;
const PAGE_GENERIC: u16 = 0x01;
const USAGE_X: u16 = 0x30;
const USAGE_Y: u16 = 0x31;
const USAGE_TIP: u16 = 0x42;
const USAGE_CONFIDENCE: u16 = 0x47;
const USAGE_CONTACT_ID: u16 = 0x51;
const USAGE_CONTACT_COUNT: u16 = 0x54;
const USAGE_SCAN_TIME: u16 = 0x56;

pub struct Device {
    /// The preparsed data, as `u64`s for its alignment.
    preparsed: Vec<u64>,
    bytes: usize,
    /// The link collection of each finger slot.
    fingers: Vec<u16>,
    pub width: i32,
    pub height: i32,
}

/// The handles of the precision touchpads present.
pub fn touchpads() -> Vec<HANDLE> {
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
            if read == u32::MAX {
                return false;
            }
            // SAFETY: the list said this is a HID device.
            let hid = unsafe { info.Anonymous.hid };
            hid.usUsagePage == PAGE_DIGITIZER && hid.usUsage == USAGE_TOUCHPAD
        })
        .map(|d| d.hDevice)
        .collect()
}

impl Device {
    pub fn open(handle: HANDLE) -> Result<Device> {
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
            return Err("no preparsed data for the touchpad".into());
        }
        let mut device = Device {
            preparsed,
            bytes: bytes as usize,
            fingers: Vec::new(),
            width: 0,
            height: 0,
        };
        let mut caps = HIDP_CAPS::default();
        // SAFETY: the preparsed data came from Windows.
        unsafe { HidP_GetCaps(device.data(), &mut caps) }.ok()?;
        let mut length = caps.NumberInputValueCaps;
        let mut values = vec![HIDP_VALUE_CAPS::default(); usize::from(length)];
        // SAFETY: the array holds `length` entries.
        unsafe { HidP_GetValueCaps(HidP_Input, values.as_mut_ptr(), &mut length, device.data()) }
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
        if device.fingers.is_empty() || device.width <= 0 || device.height <= 0 {
            return Err("the touchpad's reports have no contacts".into());
        }
        Ok(device)
    }

    fn data(&self) -> PHIDP_PREPARSED_DATA {
        PHIDP_PREPARSED_DATA(self.preparsed.as_ptr() as isize)
    }

    pub fn preparsed_bytes(&self) -> Vec<u8> {
        self.preparsed
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .take(self.bytes)
            .collect()
    }

    pub fn slots(&self) -> usize {
        self.fingers.len()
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

    /// All that the early return reads.
    pub fn contact_count(&self, report: &[u8]) -> usize {
        self.value(PAGE_DIGITIZER, 0, USAGE_CONTACT_COUNT, report) as usize
    }

    pub fn scan_time(&self, report: &[u8]) -> u32 {
        self.value(PAGE_DIGITIZER, 0, USAGE_SCAN_TIME, report)
    }

    /// Every finger slot of the report, used or not.
    pub fn contacts(&self, report: &mut [u8]) -> Vec<Contact> {
        self.fingers
            .iter()
            .map(|&link| {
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
            })
            .collect()
    }
}
