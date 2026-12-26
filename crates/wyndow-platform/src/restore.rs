//! The record that lets a crash, a kill or an exit put every window back (T14).
//!
//! A 4 KB memory-mapped file holds one entry per managed window: its handle,
//! process, original rect and whether we cloaked it. Writes to mapped memory
//! survive the process being killed. It is written only on cloak, uncloak,
//! manage and unmanage.

#![allow(unsafe_code)]

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering, fence};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    PAGE_READWRITE, UnmapViewOfFile,
};
use wyndow_core::geom::Rect;

use crate::window::{self, Hwnd};
use crate::{cloak, dwm, taskbar};

const SIZE: usize = 4096;
const MAGIC: u32 = u32::from_le_bytes(*b"WYR1");
const HEADER: usize = 16;

const CLOAKED: u32 = 1;
const HIDDEN: u32 = 2;
const TOPMOST: u32 = 4;
const NO_TAB: u32 = 8;
const BORDER: u32 = 16;
const CORNER: u32 = 32;
/// `WS_EX_LAYERED` was added by us.
const LAYERED: u32 = 64;
const NO_CAPTION: u32 = 128;

/// Puts back what [`crate::dwm`] changed, as the record's flags say.
fn undress(hwnd: Hwnd, flags: u32) {
    if flags & BORDER != 0 {
        dwm::border(hwnd, None);
    }
    if flags & CORNER != 0 {
        dwm::corner(hwnd, None);
    }
    if flags & LAYERED != 0 {
        dwm::unlayer(hwnd);
    }
    if flags & NO_CAPTION != 0 {
        dwm::caption(hwnd, true);
    }
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Raw {
    /// 0 marks a free slot. Written last.
    hwnd: u32,
    pid: u32,
    flags: u32,
    rect: [i16; 4],
}

const SLOTS: usize = (SIZE - HEADER) / size_of::<Raw>();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub hwnd: Hwnd,
    pub pid: u32,
    /// The rect before Wyndow first moved it.
    pub original: Rect,
    pub cloaked: bool,
    pub hidden: bool,
    pub topmost: bool,
    /// Its taskbar button was removed.
    pub no_tab: bool,
    /// The flags of the effects applied to it.
    effects: u32,
}

/// `%LOCALAPPDATA%\wyndow\restore.bin`.
pub fn default_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|folder| PathBuf::from(folder).join("wyndow").join("restore.bin"))
}

pub(crate) struct Mapping {
    mapping: HANDLE,
    pub(crate) view: MEMORY_MAPPED_VIEW_ADDRESS,
}

impl Mapping {
    /// Maps `size` bytes of the file, zeroed unless it starts with `magic`.
    pub(crate) fn open(path: &Path, size: usize, magic: u32) -> io::Result<Mapping> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        if file.metadata()?.len() < size as u64 {
            file.set_len(size as u64)?;
        }
        // SAFETY: the file handle is valid; the mapping keeps the file open
        // after `file` is dropped.
        unsafe {
            let mapping = CreateFileMappingW(
                HANDLE(file.as_raw_handle()),
                None,
                PAGE_READWRITE,
                0,
                size as u32,
                None,
            )?;
            let view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, size);
            if view.Value.is_null() {
                let error = io::Error::last_os_error();
                let _ = CloseHandle(mapping);
                return Err(error);
            }
            let this = Mapping { mapping, view };
            if this.magic().load(Ordering::Relaxed) != magic {
                std::ptr::write_bytes(view.Value.cast::<u8>(), 0, size);
                this.magic().store(magic, Ordering::Release);
            }
            Ok(this)
        }
    }

    fn magic(&self) -> &AtomicU32 {
        // SAFETY: the view is at least 4 bytes and page aligned.
        unsafe { &*self.view.Value.cast::<AtomicU32>() }
    }

    fn slot(&self, index: usize) -> *mut Raw {
        assert!(index < SLOTS);
        // SAFETY: HEADER + SLOTS * size_of::<Raw>() fits in the view, and the
        // offset keeps `Raw`'s 4-byte alignment.
        unsafe {
            self.view
                .Value
                .cast::<u8>()
                .add(HEADER + index * size_of::<Raw>())
                .cast::<Raw>()
        }
    }

    fn read(&self, index: usize) -> Raw {
        // SAFETY: `slot` is in bounds; volatile because the panic hook may read
        // while another thread writes.
        unsafe { self.slot(index).read_volatile() }
    }

    /// Writes a slot so that a kill part way never leaves a half entry with a
    /// handle set.
    fn write(&self, index: usize, raw: Raw) {
        let slot = self.slot(index);
        // SAFETY: `slot` is in bounds and aligned.
        unsafe {
            (&raw mut (*slot).hwnd).write_volatile(0);
            fence(Ordering::SeqCst);
            slot.write_volatile(Raw { hwnd: 0, ..raw });
            fence(Ordering::SeqCst);
            (&raw mut (*slot).hwnd).write_volatile(raw.hwnd);
        }
    }

    fn entries(&self) -> impl Iterator<Item = (usize, Entry)> {
        (0..SLOTS).filter_map(|index| {
            let raw = self.read(index);
            (raw.hwnd != 0).then(|| {
                let [x, y, w, h] = raw.rect.map(i32::from);
                (
                    index,
                    Entry {
                        // Handles are sign-extended 32-bit values.
                        hwnd: Hwnd(raw.hwnd as i32 as isize),
                        pid: raw.pid,
                        original: Rect::new(x, y, w, h),
                        cloaked: raw.flags & CLOAKED != 0,
                        hidden: raw.flags & HIDDEN != 0,
                        topmost: raw.flags & TOPMOST != 0,
                        no_tab: raw.flags & NO_TAB != 0,
                        effects: raw.flags & (BORDER | CORNER | LAYERED | NO_CAPTION),
                    },
                )
            })
        })
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: view and mapping came from `open` and are released once.
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.mapping);
        }
    }
}

/// The only way Core cloaks: everything it hides is recorded first.
pub struct Guard {
    mapping: Mapping,
    slots: HashMap<Hwnd, usize>,
    /// Hidden windows also leave the taskbar.
    pub hide_from_taskbar: bool,
}

impl Guard {
    /// Opens the record, first putting back whatever an earlier run left hidden.
    pub fn open(path: &Path) -> io::Result<Guard> {
        let recovered = restore_all(path)?;
        if recovered > 0 {
            log::warn!("restored {recovered} window(s) left hidden by an earlier run");
        }
        Ok(Guard {
            mapping: Mapping::open(path, SIZE, MAGIC)?,
            slots: HashMap::new(),
            hide_from_taskbar: false,
        })
    }

    fn free_slot(&mut self) -> Option<usize> {
        (0..SLOTS)
            .find(|index| self.mapping.read(*index).hwnd == 0)
            .or_else(|| {
                // Full: give up the record of a window that is not hidden.
                let index = (0..SLOTS).find(|index| {
                    self.mapping.read(*index).flags & (CLOAKED | TOPMOST | LAYERED | NO_CAPTION)
                        == 0
                })?;
                self.slots.retain(|_, slot| *slot != index);
                Some(index)
            })
    }

    /// Records a newly managed window and its rect.
    pub fn manage(&mut self, hwnd: Hwnd, original: Rect) -> bool {
        if self.slots.contains_key(&hwnd) {
            return true;
        }
        let Some(index) = self.free_slot() else {
            return false;
        };
        let clamp = |v: i32| v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        self.mapping.write(
            index,
            Raw {
                hwnd: hwnd.0 as u32,
                pid: window::process_id(hwnd),
                flags: 0,
                rect: [
                    clamp(original.x),
                    clamp(original.y),
                    clamp(original.w),
                    clamp(original.h),
                ],
            },
        );
        self.slots.insert(hwnd, index);
        true
    }

    fn set_flags(&mut self, hwnd: Hwnd, set: u32, clear: u32) -> bool {
        if !self.slots.contains_key(&hwnd) {
            let rect = window::window_rect(hwnd).unwrap_or_default();
            if !self.manage(hwnd, rect) {
                return false;
            }
        }
        let index = self.slots[&hwnd];
        let mut raw = self.mapping.read(index);
        raw.flags = (raw.flags | set) & !clear;
        self.mapping.write(index, raw);
        true
    }

    pub fn cloak(&mut self, hwnd: Hwnd) {
        // Record first: a kill between the two must still find the window.
        if !self.set_flags(hwnd, CLOAKED, 0) {
            log::error!("too many windows to record; leaving {:#x} visible", hwnd.0);
            return;
        }
        if !cloak::cloak(hwnd) {
            self.set_flags(hwnd, 0, CLOAKED);
        } else if cloak::used_fallback(hwnd) {
            // A hidden window has no taskbar button anyway.
            self.set_flags(hwnd, HIDDEN, 0);
        } else if self.hide_from_taskbar {
            self.set_flags(hwnd, NO_TAB, 0);
            taskbar::set_visible(hwnd, false);
        }
    }

    /// Hides a window while its proxy is animated: recorded like any cloak, but
    /// its taskbar button stays. False if it could not be cloaked in a way
    /// that keeps the proxy live.
    pub fn cloak_for_animation(&mut self, hwnd: Hwnd) -> bool {
        if !self.set_flags(hwnd, CLOAKED, 0) {
            return false;
        }
        if !cloak::cloak(hwnd) {
            self.set_flags(hwnd, 0, CLOAKED);
            false
        } else if cloak::used_fallback(hwnd) {
            self.uncloak(hwnd);
            false
        } else {
            true
        }
    }

    pub fn uncloak(&mut self, hwnd: Hwnd) {
        cloak::uncloak(hwnd);
        if self.slots.contains_key(&hwnd) {
            if self.entry(hwnd).is_some_and(|entry| entry.no_tab) {
                taskbar::set_visible(hwnd, true);
            }
            self.set_flags(hwnd, 0, CLOAKED | HIDDEN | NO_TAB);
        }
    }

    /// `None` restores the system's border.
    pub fn set_border(&mut self, hwnd: Hwnd, rgb: Option<(u8, u8, u8)>) {
        let (set, clear) = if rgb.is_some() {
            (BORDER, 0)
        } else {
            (0, BORDER)
        };
        self.set_flags(hwnd, set, clear);
        dwm::border(hwnd, rgb);
    }

    pub fn set_corner(&mut self, hwnd: Hwnd, corner: Option<dwm::Corner>) {
        let (set, clear) = if corner.is_some() {
            (CORNER, 0)
        } else {
            (0, CORNER)
        };
        self.set_flags(hwnd, set, clear);
        dwm::corner(hwnd, corner);
    }

    /// `None` is fully opaque. A window that is layered by its own app is left
    /// alone.
    pub fn set_opacity(&mut self, hwnd: Hwnd, alpha: Option<u8>) {
        let ours = self
            .entry(hwnd)
            .is_some_and(|entry| entry.effects & LAYERED != 0);
        if !ours && (alpha.is_none() || dwm::is_layered(hwnd)) {
            return;
        }
        // Record first, and only the record can tell the layer is ours.
        if self.set_flags(hwnd, LAYERED, 0) {
            dwm::opacity(hwnd, alpha.unwrap_or(u8::MAX));
        }
    }

    /// True if the window's frame changed.
    pub fn set_title_bar(&mut self, hwnd: Hwnd, shown: bool) -> bool {
        let removed = self
            .entry(hwnd)
            .is_some_and(|entry| entry.effects & NO_CAPTION != 0);
        // Only take away what is there, and only give back what was taken.
        if shown != removed || (!shown && !dwm::has_caption(hwnd)) {
            return false;
        }
        let (set, clear) = if shown {
            (0, NO_CAPTION)
        } else {
            (NO_CAPTION, 0)
        };
        if !self.set_flags(hwnd, set, clear) {
            return false;
        }
        dwm::caption(hwnd, shown);
        true
    }

    /// A window that is top-most by itself stays so: only what was made
    /// top-most here is ever undone.
    pub fn set_topmost(&mut self, hwnd: Hwnd, topmost: bool) {
        let ours = self.entry(hwnd).is_some_and(|entry| entry.topmost);
        if !ours && (!topmost || window::is_topmost(hwnd)) {
            return;
        }
        let (set, clear) = if topmost { (TOPMOST, 0) } else { (0, TOPMOST) };
        self.set_flags(hwnd, set, clear);
        window::set_topmost(hwnd, topmost);
    }

    /// Stops tracking a window, showing it first if we hid it.
    pub fn unmanage(&mut self, hwnd: Hwnd) {
        let Some(index) = self.slots.remove(&hwnd) else {
            return;
        };
        let raw = self.mapping.read(index);
        if window::exists(hwnd) {
            if raw.flags & CLOAKED != 0 {
                cloak::uncloak(hwnd);
            }
            if raw.flags & NO_TAB != 0 {
                taskbar::set_visible(hwnd, true);
            }
            if raw.flags & TOPMOST != 0 {
                window::set_topmost(hwnd, false);
            }
            undress(hwnd, raw.flags);
        }
        self.mapping.write(index, Raw::default());
    }

    pub fn entry(&self, hwnd: Hwnd) -> Option<Entry> {
        let index = *self.slots.get(&hwnd)?;
        self.mapping
            .entries()
            .find(|(at, _)| *at == index)
            .map(|(_, entry)| entry)
    }
}

/// Every entry of the record at `path`.
pub fn entries(path: &Path) -> io::Result<Vec<Entry>> {
    Ok(Mapping::open(path, SIZE, MAGIC)?
        .entries()
        .map(|(_, entry)| entry)
        .collect())
}

/// Shows every window the record says is hidden, undoes always-on-top, and
/// clears the record. Safe to call from a panic hook, on any thread. Returns how
/// many windows were shown.
pub fn restore_all(path: &Path) -> io::Result<usize> {
    let mapping = Mapping::open(path, SIZE, MAGIC)?;
    let mut restored = 0;
    for (index, entry) in mapping.entries() {
        // A handle can be reused: the process must still be the same.
        if window::exists(entry.hwnd) && window::process_id(entry.hwnd) == entry.pid {
            if entry.cloaked {
                cloak::reveal(entry.hwnd, entry.hidden);
                restored += 1;
            }
            if entry.no_tab {
                taskbar::set_visible(entry.hwnd, true);
            }
            if entry.topmost {
                window::set_topmost(entry.hwnd, false);
            }
            undress(entry.hwnd, entry.effects);
        }
        mapping.write(index, Raw::default());
    }
    Ok(restored)
}
