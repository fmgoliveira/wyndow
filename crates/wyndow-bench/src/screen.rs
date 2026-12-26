//! What the harness sees: a plain curtain over the desktop so that pictures
//! hold only its own windows, pictures of a monitor, and mouse clicks.

#![allow(unsafe_code)]

use std::io::Write;
use std::path::Path;

use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection,
    CreateSolidBrush, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC, SRCCOPY,
    SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, SW_SHOWNOACTIVATE, SetCursorPos, ShowWindow, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETDRAGFULLWINDOWS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::w;
use wyndow_core::geom::{Point, Rect};
use wyndow_platform::monitor;

pub fn work_area() -> Result<Rect, String> {
    monitor::monitors()
        .into_iter()
        .find(|monitor| monitor.primary)
        .map(|monitor| monitor.work_area)
        .ok_or_else(|| "no primary monitor".into())
}

/// A grey window over the primary monitor, under the test windows. Its thread
/// pumps messages so it stays painted.
pub struct Curtain {
    stop: std::sync::mpsc::Sender<()>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Curtain {
    pub fn new() -> Result<Curtain, String> {
        let area = work_area()?;
        let (stop, stopped) = std::sync::mpsc::channel();
        let (ready, started) = std::sync::mpsc::channel();
        let join = std::thread::spawn(move || {
            // SAFETY: a window of this thread with a static class.
            let window = unsafe {
                let Ok(instance) = GetModuleHandleW(None) else {
                    return;
                };
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(DefWindowProcW_),
                    hInstance: instance.into(),
                    hbrBackground: CreateSolidBrush(COLORREF(0x0050_3830)),
                    lpszClassName: w!("wyndow-bench.curtain"),
                    ..Default::default()
                });
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    w!("wyndow-bench.curtain"),
                    w!(""),
                    WS_POPUP,
                    area.x,
                    area.y,
                    area.w,
                    area.h,
                    None,
                    None,
                    Some(instance.into()),
                    None,
                )
            };
            let Ok(window) = window else { return };
            // SAFETY: our own window.
            let _ = unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
            // Over the user's windows: the pictures hold none of them.
            raise(wyndow_platform::window::Hwnd(window.0 as isize));
            let _ = ready.send(());
            let mut message = MSG::default();
            while stopped
                .recv_timeout(std::time::Duration::from_millis(15))
                .is_err()
            {
                // SAFETY: standard message dispatch.
                unsafe {
                    while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&message);
                    }
                }
            }
            // SAFETY: our own window.
            let _ = unsafe { DestroyWindow(window) };
        });
        started
            .recv_timeout(std::time::Duration::from_secs(5))
            .map_err(|error| format!("no curtain: {error}"))?;
        Ok(Curtain {
            stop,
            join: Some(join),
        })
    }
}

impl Drop for Curtain {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[allow(non_snake_case)]
unsafe extern "system" fn DefWindowProcW_(
    hwnd: HWND,
    message: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    // SAFETY: forwards the arguments unchanged.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// The pixels of a screen rect as composed, top row first, `0x00RRGGBB`.
pub struct Picture {
    area: Rect,
    pixels: Vec<u32>,
}

impl Picture {
    pub fn of(area: Rect) -> Result<Picture, String> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: area.w,
                biHeight: -area.h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let count = (area.w * area.h) as usize;
        // SAFETY: the section holds `count` pixels; everything made here is
        // released before returning.
        unsafe {
            let screen = GetDC(None);
            let context = CreateCompatibleDC(Some(screen));
            let bitmap = CreateDIBSection(Some(context), &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|error| error.to_string())?;
            let previous = SelectObject(context, bitmap.into());
            let copied = BitBlt(
                context,
                0,
                0,
                area.w,
                area.h,
                Some(screen),
                area.x,
                area.y,
                SRCCOPY | CAPTUREBLT,
            );
            let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), count)
                .iter()
                .map(|pixel| pixel & 0x00ff_ffff)
                .collect();
            SelectObject(context, previous);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(context);
            ReleaseDC(None, screen);
            copied.map_err(|error| error.to_string())?;
            Ok(Picture { area, pixels })
        }
    }

    /// `0x00RRGGBB` at a screen point.
    pub fn at(&self, point: Point) -> u32 {
        if !self.area.contains(point) {
            return 0;
        }
        let (x, y) = (point.x - self.area.x, point.y - self.area.y);
        self.pixels[(y * self.area.w + x) as usize]
    }

    /// A 24-bit BMP file, halved in size.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let (w, h) = (self.area.w / 2, self.area.h / 2);
        let row = ((w * 3 + 3) / 4 * 4) as usize;
        let size = 54 + row * h as usize;
        let mut file = Vec::with_capacity(size);
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&(size as u32).to_le_bytes());
        file.extend_from_slice(&[0; 4]);
        for value in [54u32, 40, w as u32, h as u32] {
            file.extend_from_slice(&value.to_le_bytes());
        }
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&24u16.to_le_bytes());
        file.resize(54, 0);
        for y in (0..h).rev() {
            let start = file.len();
            for x in 0..w {
                let pixel = self.pixels[(y * 2 * self.area.w + x * 2) as usize];
                file.extend_from_slice(&pixel.to_le_bytes()[..3]);
            }
            file.resize(start + row, 0);
        }
        std::fs::File::create(path)
            .and_then(|mut out| out.write_all(&file))
            .map_err(|error| error.to_string())
    }
}

/// Brings a window above every other that is not top-most, such as a preview
/// above the curtain. Passing through top-most does it without the foreground.
pub fn raise(window: wyndow_platform::window::Hwnd) {
    for band in [HWND_TOPMOST, HWND_NOTOPMOST] {
        // SAFETY: only a z-order change is asked for.
        let _ = unsafe {
            SetWindowPos(
                HWND(window.0 as *mut _),
                Some(band),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            )
        };
    }
}

/// Holds the left button at `from` and moves to `to` in steps, calls `held`
/// there, and lets go.
pub fn drag(from: Point, to: Point, held: impl FnOnce()) -> Result<(), String> {
    let button = |flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    let to_cursor = |x, y| {
        // SAFETY: plain call.
        unsafe { SetCursorPos(x, y) }.map_err(|error| error.to_string())
    };
    let send = |input: INPUT| {
        // SAFETY: the slice and element size match.
        match unsafe { SendInput(&[input], size_of::<INPUT>() as i32) } {
            1 => Ok(()),
            _ => Err("SendInput was blocked".to_owned()),
        }
    };
    to_cursor(from.x, from.y)?;
    pause(100);
    send(button(MOUSEEVENTF_LEFTDOWN))?;
    for step in 1..=20 {
        pause(15);
        to_cursor(
            from.x + (to.x - from.x) * step / 20,
            from.y + (to.y - from.y) * step / 20,
        )?;
    }
    pause(300);
    held();
    send(button(MOUSEEVENTF_LEFTUP))
}

/// Puts the cursor at a screen point, which the window under it is told.
pub fn point_at(point: Point) -> Result<(), String> {
    // SAFETY: plain call.
    unsafe { SetCursorPos(point.x, point.y) }.map_err(|error| error.to_string())
}

/// Windows' "Show window contents while dragging".
pub fn drags_full_windows() -> bool {
    let mut enabled = windows::core::BOOL(1);
    // SAFETY: this action writes one BOOL.
    let result = unsafe {
        SystemParametersInfoW(
            SPI_GETDRAGFULLWINDOWS,
            0,
            Some((&raw mut enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    result.is_err() || enabled.as_bool()
}

/// A left click at a screen point.
pub fn click(point: Point) -> Result<(), String> {
    let input = |flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    // SAFETY: plain calls; the slice and element size match.
    unsafe {
        SetCursorPos(point.x, point.y).map_err(|error| error.to_string())?;
        std::thread::sleep(std::time::Duration::from_millis(50));
        let inputs = [input(MOUSEEVENTF_LEFTDOWN), input(MOUSEEVENTF_LEFTUP)];
        if SendInput(&inputs, size_of::<INPUT>() as i32) as usize != inputs.len() {
            return Err("SendInput was blocked".into());
        }
    }
    Ok(())
}
