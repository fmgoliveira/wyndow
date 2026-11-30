//! Watches one file for being written, created or renamed into place, on the
//! Events thread's wait. Its folder is what is watched, so editors that save by
//! renaming are seen. Changes are reported once they have stopped for a moment.

#![allow(unsafe_code)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
};
use windows::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::CreateEventW;
use windows::core::{PCWSTR, Result};

use crate::timer::Timer;
use crate::wait::{Keep, Registry};

/// 4 KB, aligned as `FILE_NOTIFY_INFORMATION` needs.
type Buffer = [u32; 1024];

struct Watch {
    folder: HANDLE,
    event: HANDLE,
    overlapped: Box<OVERLAPPED>,
    buffer: Box<Buffer>,
    /// The file's name, lower case.
    name: String,
}

impl Watch {
    fn open(path: &Path) -> Result<Watch> {
        let folder = match path.parent() {
            Some(folder) if !folder.as_os_str().is_empty() => folder,
            _ => Path::new("."),
        };
        let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        // SAFETY: the path is nul terminated and outlives the call; both
        // handles are closed on drop.
        unsafe {
            let folder = CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )?;
            let event = match CreateEventW(None, false, false, PCWSTR::null()) {
                Ok(event) => event,
                Err(error) => {
                    let _ = CloseHandle(folder);
                    return Err(error);
                }
            };
            Ok(Watch {
                folder,
                event,
                overlapped: Box::default(),
                buffer: Box::new([0; 1024]),
                name,
            })
        }
    }

    /// Asks for the next changes.
    fn listen(&mut self) -> Result<()> {
        *self.overlapped = OVERLAPPED {
            hEvent: self.event,
            ..Default::default()
        };
        // SAFETY: the buffer and overlapped struct are boxed, so they stay put
        // until the read completes or is cancelled in `drop`.
        unsafe {
            ReadDirectoryChangesW(
                self.folder,
                self.buffer.as_mut_ptr().cast::<c_void>(),
                size_of::<Buffer>() as u32,
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_SIZE,
                None,
                Some(&mut *self.overlapped),
                None,
            )
        }
    }

    /// Whether the changes just reported touch the file.
    fn completed(&mut self) -> io::Result<bool> {
        let mut length = 0;
        // SAFETY: the read on this handle has signalled its event.
        unsafe { GetOverlappedResult(self.folder, &*self.overlapped, &mut length, false) }?;
        // Nothing written means too much happened to list: assume the worst.
        if length == 0 {
            return Ok(true);
        }
        // SAFETY: viewing the `u32` buffer as the bytes the system wrote.
        let bytes = unsafe {
            std::slice::from_raw_parts(
                self.buffer.as_ptr().cast::<u8>(),
                (length as usize).min(size_of::<Buffer>()),
            )
        };
        Ok(names(bytes).any(|name| name.to_lowercase() == self.name))
    }
}

/// The file names of a `FILE_NOTIFY_INFORMATION` list: next offset, action,
/// name length in bytes, then the name.
fn names(bytes: &[u8]) -> impl Iterator<Item = String> + '_ {
    let word = |at: usize| {
        bytes
            .get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map(|b| u32::from_le_bytes(b) as usize)
    };
    let mut next = Some(0);
    std::iter::from_fn(move || {
        let at = next?;
        let offset = word(at)?;
        let length = word(at + 8)?;
        let name: Vec<u16> = bytes
            .get(at + 12..at + 12 + length)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        next = (offset != 0).then_some(at + offset);
        Some(String::from_utf16_lossy(&name))
    })
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: our handles. The pending read is cancelled and waited for
        // before its buffer is freed.
        unsafe {
            if CancelIo(self.folder).is_ok() {
                let mut length = 0;
                let _ = GetOverlappedResult(self.folder, &*self.overlapped, &mut length, true);
            }
            let _ = CloseHandle(self.folder);
            let _ = CloseHandle(self.event);
        }
    }
}

/// Calls `changed` on the registry's thread once `path` has changed and then
/// been left alone for `settle`.
pub fn watch(
    registry: &mut Registry,
    path: &Path,
    settle: Duration,
    changed: impl Fn() + 'static,
) -> io::Result<()> {
    let mut watch = Watch::open(path)?;
    watch.listen()?;
    let debounce = Timer::new()?;
    debounce.register(registry, changed);
    let event = watch.event;
    let watch = Rc::new(RefCell::new(watch));
    registry.add(
        event,
        Box::new(move |_| {
            let mut watch = watch.borrow_mut();
            match watch.completed() {
                Ok(true) => debounce.set(Some(settle)),
                Ok(false) => {}
                Err(error) => {
                    log::error!("watching the config stopped: {error}");
                    return Keep::No;
                }
            }
            match watch.listen() {
                Ok(()) => Keep::Yes,
                Err(error) => {
                    log::error!("watching the config stopped: {error}");
                    Keep::No
                }
            }
        }),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::names;

    fn record(next: u32, name: &str) -> Vec<u8> {
        let name: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut bytes = Vec::new();
        for word in [next, 1, name.len() as u32] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(name);
        bytes
    }

    #[test]
    fn reads_a_list_of_names() {
        let mut first = record(0, "a.tmp");
        first.resize(first.len().next_multiple_of(4), 0);
        let length = first.len() as u32;
        first[..4].copy_from_slice(&length.to_le_bytes());
        first.extend(record(0, "config.yaml"));
        assert_eq!(names(&first).collect::<Vec<_>>(), ["a.tmp", "config.yaml"]);
        assert_eq!(names(&[1, 2, 3]).count(), 0);
    }
}
