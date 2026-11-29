//! `wyndow.exe`: the window manager and its CLI client.

// No console flashes on start. The CLI path (T13) attaches to the parent console.
#![windows_subsystem = "windows"]

use std::io::Write;
use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.first().map(String::as_str) {
        Some("schema") => print(&wyndow_core::config::schema::json()),
        _ => ExitCode::FAILURE,
    }
}

fn print(text: &str) -> ExitCode {
    match std::io::stdout().write_all(text.as_bytes()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
