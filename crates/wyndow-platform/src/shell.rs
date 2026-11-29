//! Focus, `shell-exec` and other requests to the shell.

#![allow(unsafe_code)]

use std::path::Path;

use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT, SendInput,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWNORMAL, SetForegroundWindow};
use windows::core::{HSTRING, w};

use crate::input::OWN_INPUT;
use crate::window::{self, Hwnd};

/// Gives a window the keyboard focus. Windows only lets the process that had the
/// last input do this, so an empty mouse input is sent first, as GlazeWM does:
/// <https://github.com/glzr-io/glazewm/blob/5709ad0a3c7c386bbc3e38166a865ffc12937515/packages/wm-platform/src/platform_impl/windows/native_window.rs>
pub fn focus(hwnd: Hwnd) {
    let input = [INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwExtraInfo: OWN_INPUT,
                ..Default::default()
            },
        },
    }];
    // SAFETY: the array and element size match.
    unsafe { SendInput(&input, size_of::<INPUT>() as i32) };
    // SAFETY: any handle may be passed.
    if !unsafe { SetForegroundWindow(window::raw(hwnd)) }.as_bool() {
        log::debug!("SetForegroundWindow {:#x} refused", hwnd.0);
    }
}

/// `%NAME%` replaced by the environment, as `cmd` and GlazeWM do.
pub fn expand_environment(text: &str) -> String {
    let source = HSTRING::from(text);
    // SAFETY: no output buffer: this asks for the length.
    let needed = unsafe { ExpandEnvironmentStringsW(&source, None) };
    if needed == 0 {
        return text.to_owned();
    }
    let mut buffer = vec![0u16; needed as usize];
    // SAFETY: the buffer is as long as requested.
    let written = unsafe { ExpandEnvironmentStringsW(&source, Some(&mut buffer)) };
    let length = (written as usize).saturating_sub(1).min(buffer.len());
    String::from_utf16_lossy(&buffer[..length])
}

/// Starts a program with `ShellExecuteW`, so App Paths and file associations
/// work. No `cmd.exe` is involved.
pub fn execute(program: &str, arguments: &str, directory: &Path) -> Result<(), String> {
    let program = HSTRING::from(program);
    let arguments = HSTRING::from(arguments);
    let directory = HSTRING::from(directory.as_os_str());
    // SAFETY: the strings outlive the call.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &program,
            &arguments,
            &directory,
            SW_SHOWNORMAL,
        )
    };
    // Values above 32 mean success.
    match result.0 as isize {
        code if code > 32 => Ok(()),
        code => Err(format!("ShellExecute failed with {code}")),
    }
}
