//! The monitors, in physical pixels (the process is per-monitor DPI aware).

#![allow(unsafe_code)]

use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MONITORINFOEXW, MonitorFromRect,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::BOOL;
use wyndow_core::geom::Rect;
use wyndow_core::model::MonitorInfo;

use crate::window::from_rect;

/// Makes every coordinate a physical pixel. Call before any window API.
pub fn set_dpi_aware() {
    // SAFETY: a constant argument.
    if let Err(error) =
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
    {
        log::debug!("DPI awareness not changed: {error}");
    }
}

unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the `Vec` passed below; the call is synchronous.
    let found = unsafe { &mut *(data.0 as *mut Vec<MonitorInfo>) };
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `cbSize` says the buffer is the extended struct.
    let ok = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) };
    if ok.as_bool() {
        let (mut dpi, mut dpi_y) = (96, 96);
        // SAFETY: both out pointers are locals.
        let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) };
        let name = &info.szDevice;
        let length = name.iter().position(|c| *c == 0).unwrap_or(name.len());
        found.push(MonitorInfo {
            device: String::from_utf16_lossy(&name[..length]),
            rect: from_rect(info.monitorInfo.rcMonitor),
            work_area: from_rect(info.monitorInfo.rcWork),
            dpi,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    true.into()
}

/// The effective DPI of the monitor most of `rect` is on.
pub fn dpi_at(rect: Rect) -> u32 {
    let rect = RECT {
        left: rect.x,
        top: rect.y,
        right: rect.right(),
        bottom: rect.bottom(),
    };
    let (mut dpi, mut dpi_y) = (96, 96);
    // SAFETY: the rect and out pointers are locals.
    unsafe {
        let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
    }
    dpi
}

pub fn monitors() -> Vec<MonitorInfo> {
    let mut found: Vec<MonitorInfo> = Vec::new();
    // SAFETY: the callback only runs during this call.
    let ok =
        unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM((&raw mut found) as isize)) };
    if !ok.as_bool() {
        log::warn!("EnumDisplayMonitors failed");
    }
    found
}
