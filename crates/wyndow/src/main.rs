//! `wyndow.exe`: the window manager and its CLI client.

// No console flashes on start. The CLI path (T13) attaches to the parent console.
#![windows_subsystem = "windows"]

// TEMPORARY: a 5 MB payload to fail the size check.
static DUMMY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/dummy.bin"));

fn main() {
    std::hint::black_box(DUMMY);
}
