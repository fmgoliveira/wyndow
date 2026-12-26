//! The monitors, in physical pixels (the process is per-monitor DPI aware).

#![allow(unsafe_code)]

use std::time::Instant;

use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
    DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
    QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, LPARAM, RECT};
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
        found.push(MonitorInfo {
            device: text(name),
            name: String::new(),
            id: String::new(),
            internal: false,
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

/// A UTF-16 string that ends at its first zero, if it has one.
fn text(wide: &[u16]) -> String {
    let length = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..length])
}

/// The monitors by device name, without `name`, `id` and `internal`: those come
/// from [`Identities`], which is slow to read.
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

struct Identity {
    device: String,
    name: String,
    id: String,
    internal: bool,
}

/// What display settings knows about each monitor (T50). Read at start and when
/// the displays change: it can take several milliseconds.
#[derive(Default)]
pub struct Identities(Vec<Identity>);

impl Identities {
    /// Empty if Windows will not say.
    pub fn read() -> Identities {
        let started = Instant::now();
        let mut found = Vec::new();
        for path in active_paths() {
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                ..Default::default()
            };
            // SAFETY: each header gives the type and size of the struct it
            // starts, which is a local.
            let ok = unsafe {
                DisplayConfigGetDeviceInfo(&mut source.header) == 0
                    && DisplayConfigGetDeviceInfo(&mut target.header) == 0
            };
            if !ok {
                continue;
            }
            let device = text(&source.viewGdiDeviceName);
            // A duplicated screen has one source: its first monitor names it.
            if found.iter().any(|known: &Identity| known.device == device) {
                continue;
            }
            found.push(Identity {
                device,
                name: text(&target.monitorFriendlyDeviceName),
                id: text(&target.monitorDevicePath),
                internal: matches!(
                    target.outputTechnology,
                    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
                        | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
                        | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
                        | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
                ),
            });
        }
        log::debug!("monitor identities read in {:?}", started.elapsed());
        Identities(found)
    }

    /// Fills in `name`, `id` and `internal`. False if these are not the
    /// monitors that were read.
    pub fn apply(&self, monitors: &mut [MonitorInfo]) -> bool {
        let mut all = monitors.len() == self.0.len();
        for monitor in monitors {
            match self.0.iter().find(|known| known.device == monitor.device) {
                Some(known) => {
                    monitor.name.clone_from(&known.name);
                    monitor.id.clone_from(&known.id);
                    monitor.internal = known.internal;
                }
                None => all = false,
            }
        }
        all
    }
}

fn active_paths() -> Vec<DISPLAYCONFIG_PATH_INFO> {
    let (mut paths, mut modes) = (0, 0);
    // SAFETY: both out pointers are locals.
    let sized =
        unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes) };
    if sized != ERROR_SUCCESS {
        log::warn!("GetDisplayConfigBufferSizes: {sized:?}");
        return Vec::new();
    }
    let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
    let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
    // SAFETY: the counts are the lengths of the two buffers.
    let read = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut paths,
            path.as_mut_ptr(),
            &mut modes,
            mode.as_mut_ptr(),
            None,
        )
    };
    // It fails if a display changed in between; that change is reported too.
    if read != ERROR_SUCCESS {
        log::warn!("QueryDisplayConfig: {read:?}");
        return Vec::new();
    }
    path.truncate(paths as usize);
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs a desktop"]
    fn every_monitor_is_identified() {
        set_dpi_aware();
        let started = Instant::now();
        let identities = Identities::read();
        let took = started.elapsed();
        let mut found = monitors();
        assert!(!found.is_empty());
        assert!(identities.apply(&mut found), "a monitor was not identified");
        for monitor in &found {
            println!(
                "{}: name {:?}, internal {}, id {:?}",
                monitor.device, monitor.name, monitor.internal, monitor.id
            );
            assert!(!monitor.id.is_empty());
        }
        println!("read in {took:?}");
        // Startup has 150 ms in all.
        assert!(took < std::time::Duration::from_millis(50), "{took:?}");
    }
}
