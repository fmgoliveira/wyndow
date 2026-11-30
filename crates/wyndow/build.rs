//! Puts the icons into `wyndow.exe`: writes a resource file from the `.ico`
//! files in `assets/` and gives it to the MSVC linker, so that no resource
//! compiler or crate is needed. Group 1 is the app's icon and the tray's, group
//! 2 the dimmed one of the paused tray.

use std::env;
use std::fs;
use std::path::PathBuf;

const ICON: u16 = 3;
const GROUP_ICON: u16 = 14;

/// One entry of a `.res` file.
fn resource(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for value in [0xffff, kind, 0xffff, id] {
        out.extend(value.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes()); // data version
    out.extend(0x1030u16.to_le_bytes()); // memory flags
    out.extend(0x0409u16.to_le_bytes()); // language
    out.extend([0; 8]); // version, characteristics
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

/// Adds an `.ico` file's images, and the group `id` that names them.
fn icon(out: &mut Vec<u8>, id: u16, file: &[u8], next: &mut u16) {
    let word = |at: usize| u16::from_le_bytes([file[at], file[at + 1]]);
    let long = |at: usize| u32::from(word(at)) | u32::from(word(at + 2)) << 16;
    let count = word(4);
    let mut group = file[..6].to_vec();
    for index in 0..usize::from(count) {
        let entry = 6 + 16 * index;
        let (length, offset) = (long(entry + 8) as usize, long(entry + 12) as usize);
        resource(out, ICON, *next, &file[offset..offset + length]);
        // The group's entry ends in the image's id in place of its offset.
        group.extend(&file[entry..entry + 12]);
        group.extend(next.to_le_bytes());
        *next += 1;
    }
    resource(out, GROUP_ICON, id, &group);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return Ok(());
    }
    // The empty entry that marks a 32-bit resource file.
    let mut out = Vec::new();
    resource(&mut out, 0, 0, &[]);
    out[20..24].fill(0);
    let mut next = 1;
    for (id, name) in [(1, "wyndow.ico"), (2, "wyndow-paused.ico")] {
        icon(
            &mut out,
            id,
            &fs::read(format!("assets/{name}"))?,
            &mut next,
        );
    }
    let path = PathBuf::from(env::var("OUT_DIR")?).join("wyndow.res");
    fs::write(&path, out)?;
    println!("cargo:rustc-link-arg-bins={}", path.display());
    Ok(())
}
