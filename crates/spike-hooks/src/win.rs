//! Window lookup helpers shared by the spikes.

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::BOOL;

use crate::cloak::cloaked_state;

pub fn title(hwnd: HWND) -> String {
    let mut buffer = [0u16; 512];
    // SAFETY: the buffer length comes from the slice.
    let len = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

pub fn class(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    // SAFETY: the buffer length comes from the slice.
    let len = unsafe { GetClassNameW(hwnd, &mut buffer) };
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

pub fn pid(hwnd: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: writes one u32.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
    // SAFETY: `list` is the `Vec` passed to `EnumWindows` below, which outlives it.
    unsafe {
        if IsWindowVisible(hwnd).as_bool() {
            (*(list.0 as *mut Vec<HWND>)).push(hwnd);
        }
    }
    true.into()
}

/// The one visible top-level window whose title contains `needle` (any case).
/// Cloaked windows count only with `cloaked`: suspended UWP apps leave some.
pub fn find(needle: &str, cloaked: bool) -> Result<HWND, String> {
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: the callback only runs during this call.
    unsafe { EnumWindows(Some(collect), LPARAM(&raw mut all as isize)) }
        .map_err(|e| e.to_string())?;
    let needle = needle.to_lowercase();
    let matches: Vec<HWND> = all
        .into_iter()
        .filter(|&h| title(h).to_lowercase().contains(&needle))
        .filter(|&h| cloaked || cloaked_state(h) == 0)
        .collect();
    match matches[..] {
        [one] => Ok(one),
        [] => Err(format!("no visible window title contains {needle:?}")),
        _ => Err(format!(
            "{} windows match {needle:?}, be more specific: {:?}",
            matches.len(),
            matches.iter().map(|&h| title(h)).collect::<Vec<_>>()
        )),
    }
}
