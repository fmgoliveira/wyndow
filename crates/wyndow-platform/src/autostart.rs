//! "Start with Windows": a value under the user's `Run` key (P5).

#![allow(unsafe_code)]

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{PCWSTR, w};

const KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const VALUE: PCWSTR = w!("Wyndow");

/// Whether Windows is set to start Wyndow, this copy or another.
pub fn enabled() -> bool {
    // SAFETY: only the size is asked for.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            VALUE,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        )
    };
    result == ERROR_SUCCESS
}

/// Starts this executable at sign in, or stops doing so.
pub fn set(enabled: bool) {
    let result = if enabled {
        let Ok(exe) = std::env::current_exe() else {
            log::warn!("autostart: the executable has no path");
            return;
        };
        let line: Vec<u16> = format!("\"{}\"\0", exe.display()).encode_utf16().collect();
        // SAFETY: the data is `line`, its size in bytes with the terminator.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                KEY,
                VALUE,
                REG_SZ.0,
                Some(line.as_ptr().cast()),
                (line.len() * 2) as u32,
            )
        }
    } else {
        // SAFETY: static names.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, VALUE) }
    };
    if result != ERROR_SUCCESS && result != ERROR_FILE_NOT_FOUND {
        log::warn!("autostart: registry error {}", result.0);
    }
}
