//! A test window with content that never stops changing, so a proxy that is
//! not live is easy to see. It stands in for a video, hence the timer.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

static TICK: AtomicU32 = AtomicU32::new(0);

fn fill(dc: HDC, rect: RECT, color: u32) {
    // SAFETY: the brush is deleted after use.
    unsafe {
        let brush = CreateSolidBrush(COLORREF(color));
        FillRect(dc, &rect, brush);
        let _ = DeleteObject(brush.into());
    }
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: standard window procedure.
    unsafe {
        match message {
            WM_TIMER => {
                TICK.fetch_add(1, Relaxed);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            WM_SIZE => {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                let mut client = RECT::default();
                let _ = GetClientRect(hwnd, &mut client);
                // Magenta field and a moving green bar. COLORREF is 0x00BBGGRR.
                fill(dc, client, 0x00ff_00ff);
                let x = (TICK.load(Relaxed) as i32 * 8) % client.right.max(1);
                let bar = RECT {
                    left: x,
                    right: x + 40,
                    ..client
                };
                fill(dc, bar, 0x0000_ff00);
                let text: Vec<u16> =
                    format!("{}x{} {}", client.right, client.bottom, TICK.load(Relaxed))
                        .encode_utf16()
                        .collect();
                let _ = TextOutW(dc, 16, 16, &text);
                let _ = EndPaint(hwnd, &paint);
                return LRESULT(0);
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => {}
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

/// With `tool`, the window is a top-most tool window that window managers leave
/// alone. The shell has no view for it, so it cannot be cloaked.
pub fn run(tool: bool) -> Result<()> {
    // SAFETY: standard class registration, window creation and message loop.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: w!("spike-anim-source"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            if tool {
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST
            } else {
                WINDOW_EX_STYLE(0)
            },
            class.lpszClassName,
            w!("spike-anim source"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            100,
            100,
            800,
            600,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        SetTimer(Some(hwnd), 1, 16, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            DispatchMessageW(&message);
        }
    }
    Ok(())
}
