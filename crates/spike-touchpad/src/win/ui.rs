//! The window that shows the instructions, and the thumbnail that follows the
//! fingers.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

use super::Result;

/// The last of Space, Y, N or Esc pressed, zero when taken.
pub static KEY: AtomicU32 = AtomicU32::new(0);
/// Mouse moves over the window.
pub static MOVES: AtomicU64 = AtomicU64::new(0);
/// Times the window lost the focus.
pub static LOST: AtomicU64 = AtomicU64::new(0);
static TEXT: Mutex<String> = Mutex::new(String::new());

pub struct Window {
    pub handle: HWND,
    screen: RECT,
}

impl Window {
    /// Covers the monitor the cursor is on. A tool window, which Wyndow and
    /// other window managers leave alone.
    pub fn new() -> Result<Window> {
        // SAFETY: standard class registration and window creation.
        unsafe {
            let mut cursor = POINT::default();
            let _ = GetCursorPos(&mut cursor);
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(
                MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY),
                &mut monitor,
            );
            let screen = monitor.rcMonitor;
            let instance = GetModuleHandleW(None)?;
            let class = w!("spike-touchpad");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance.into(),
                lpszClassName: class,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                ..Default::default()
            });
            let handle = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class,
                w!("Touchpad test"),
                WS_POPUP | WS_VISIBLE,
                screen.left,
                screen.top,
                screen.right - screen.left,
                screen.bottom - screen.top,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            let window = Window { handle, screen };
            window.focus();
            Ok(window)
        }
    }

    pub fn focus(&self) {
        // SAFETY: our own window.
        unsafe {
            let _ = SetForegroundWindow(self.handle);
            let _ = SetFocus(Some(self.handle));
        }
    }

    pub fn width(&self) -> i32 {
        self.screen.right - self.screen.left
    }

    pub fn height(&self) -> i32 {
        self.screen.bottom - self.screen.top
    }

    /// Full screen, or a panel in the top left corner that leaves the rest of
    /// the screen to Windows' Settings.
    pub fn shrink(&self, small: bool) {
        let (width, height) = if small {
            (self.width() * 2 / 5, self.height() / 2)
        } else {
            (self.width(), self.height())
        };
        // SAFETY: our own window.
        let _ = unsafe {
            SetWindowPos(
                self.handle,
                Some(HWND_TOPMOST),
                self.screen.left,
                self.screen.top,
                width,
                height,
                SWP_NOACTIVATE,
            )
        };
        self.redraw();
    }

    pub fn say(&self, text: &str) {
        if let Ok(mut now) = TEXT.lock() {
            text.clone_into(&mut now);
        }
        println!("{text}\n");
        self.redraw();
    }

    fn redraw(&self) {
        // SAFETY: our own window.
        unsafe {
            let _ = InvalidateRect(Some(self.handle), None, true);
            let _ = UpdateWindow(self.handle);
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: the window belongs to this thread.
        let _ = unsafe { DestroyWindow(self.handle) };
    }
}

fn paint(window: HWND) {
    let text = TEXT.lock().map(|t| t.clone()).unwrap_or_default();
    let mut paint = PAINTSTRUCT::default();
    // SAFETY: painting between BeginPaint and EndPaint; the font is deleted
    // after it is selected out.
    unsafe {
        let dc = BeginPaint(window, &mut paint);
        let mut area = RECT::default();
        let _ = GetClientRect(window, &mut area);
        let size = (area.right / 40).clamp(18, 36);
        let font = CreateFontW(
            size,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        );
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00ee_eeee));
        area.left += size;
        area.right -= size;
        area.top += size * 2;
        let mut wide: Vec<u16> = HSTRING::from(text).to_vec();
        DrawTextW(dc, &mut wide, &mut area, DT_CENTER | DT_WORDBREAK);
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
        let _ = EndPaint(window, &paint);
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            paint(window);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            MOVES.fetch_add(1, Ordering::Relaxed);
        }
        WM_ACTIVATE if wparam.0 & 0xFFFF == 0 => {
            LOST.fetch_add(1, Ordering::Relaxed);
        }
        WM_KEYDOWN => {
            let key = wparam.0 as u32;
            if key == u32::from(VK_ESCAPE.0) || matches!(key, 0x20 | 0x59 | 0x4E) {
                KEY.store(key, Ordering::Relaxed);
            }
        }
        _ => {}
    }
    // SAFETY: forwarding the arguments unchanged.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// A live thumbnail of another window, drawn into ours.
pub struct Thumbnail {
    id: isize,
    width: i32,
    height: i32,
}

impl Thumbnail {
    pub fn new(window: &Window, source: HWND) -> Result<Thumbnail> {
        // SAFETY: both handles are checked by the call.
        let id = unsafe { DwmRegisterThumbnail(window.handle, source)? };
        Ok(Thumbnail {
            id,
            width: window.width() / 4,
            height: window.height() / 4,
        })
    }

    /// Shows it `dx`, `dy` pixels below the centre of the window's lower half.
    pub fn show(&self, window: &Window, dx: i32, dy: i32) -> bool {
        let left = (window.width() - self.width) / 2 + dx;
        let top = window.height() * 5 / 8 - self.height / 2 + dy;
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE,
            rcDestination: RECT {
                left,
                top,
                right: left + self.width,
                bottom: top + self.height,
            },
            fVisible: true.into(),
            ..Default::default()
        };
        // SAFETY: a registered thumbnail.
        unsafe { DwmUpdateThumbnailProperties(self.id, &properties) }.is_ok()
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        // SAFETY: registered once, unregistered once.
        let _ = unsafe { DwmUnregisterThumbnail(self.id) };
    }
}
