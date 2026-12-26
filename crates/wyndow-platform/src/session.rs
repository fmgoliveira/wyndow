//! The record that puts windows back on their workspaces after a restart (T42).
//!
//! A 16 KB memory-mapped file: it survives a kill and needs no write to disk
//! from us. Only the slots that differ from the last snapshot are written.

#![allow(unsafe_code)]

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{Ordering, fence};

use wyndow_core::session::{SavedWindow, SavedWorkspace, Session};

use crate::restore::Mapping;
use crate::window::Hwnd;

const SIZE: usize = 16 * 1024;
const MAGIC: u32 = u32::from_le_bytes(*b"WYS1");
const HEADER: usize = 16;

const DISPLAYED: u32 = 1;
const FOCUSED: u32 = 2;
const SCROLL: u32 = 4;
const SCRATCHPAD: u32 = 8;
const TOGGLED: u32 = 16;
const FLOATING: u16 = 1;
const STICKY: u16 = 2;

#[derive(Clone, Copy, Default, PartialEq)]
#[repr(C)]
struct Workspace {
    /// 0 marks a free slot. Written last.
    name: u64,
    monitor: u64,
    flags: u32,
    reserved: u32,
}

#[derive(Clone, Copy, Default, PartialEq)]
#[repr(C)]
struct Window {
    /// 0 marks a free slot. Written last.
    hwnd: u32,
    pid: u32,
    started: u64,
    workspace: u64,
    order: u16,
    flags: u16,
    reserved: u32,
}

const WORKSPACES: usize = 64;
const WINDOWS_AT: usize = HEADER + WORKSPACES * size_of::<Workspace>();
const WINDOWS: usize = (SIZE - WINDOWS_AT) / size_of::<Window>();

/// A slot of the file, whose first field says whether it is taken.
trait Slot: Copy + Default + PartialEq {
    fn freed(self) -> Self;
}

impl Slot for Workspace {
    fn freed(self) -> Self {
        Workspace { name: 0, ..self }
    }
}

impl Slot for Window {
    fn freed(self) -> Self {
        Window { hwnd: 0, ..self }
    }
}

/// The mapped file and a copy of what is in it.
struct Mapped {
    mapping: Mapping,
    workspaces: Vec<Workspace>,
    windows: Vec<Window>,
    /// The slot of each window.
    slots: HashMap<u32, usize>,
    /// Which window slots the snapshot being written still has.
    kept: Vec<bool>,
}

impl Mapped {
    /// `offset` is that of a slot of type `T`, so it is in the view and aligned.
    fn at<T: Slot>(&self, offset: usize) -> *mut T {
        assert!(offset + size_of::<T>() <= SIZE);
        // SAFETY: in bounds, checked above.
        unsafe { self.mapping.view.Value.cast::<u8>().add(offset).cast::<T>() }
    }

    fn read<T: Slot>(&self, offset: usize) -> T {
        // SAFETY: an aligned slot in the view; every bit pattern is valid.
        unsafe { self.at::<T>(offset).read_volatile() }
    }

    /// Frees the slot, writes it, then takes it, so that a kill part way never
    /// leaves a half entry that counts.
    fn store<T: Slot>(&self, offset: usize, value: T) {
        let slot = self.at::<T>(offset);
        // SAFETY: an aligned slot in the view.
        unsafe {
            slot.write_volatile(slot.read_volatile().freed());
            fence(Ordering::SeqCst);
            slot.write_volatile(value.freed());
            fence(Ordering::SeqCst);
            slot.write_volatile(value);
        }
    }

    fn set_workspace(&mut self, index: usize, value: Workspace) {
        if self.workspaces[index] != value {
            self.store(HEADER + index * size_of::<Workspace>(), value);
            self.workspaces[index] = value;
        }
    }

    fn set_window(&mut self, index: usize, value: Window) {
        if self.windows[index] != value {
            self.store(WINDOWS_AT + index * size_of::<Window>(), value);
            self.windows[index] = value;
        }
    }
}

/// `%LOCALAPPDATA%\wyndow\session.bin`.
pub fn default_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|folder| PathBuf::from(folder).join("wyndow").join("session.bin"))
}

/// The record at a path, mapped when first used.
pub struct Record {
    path: PathBuf,
    mapped: Option<Mapped>,
    /// Nothing to clear.
    empty: bool,
    /// Said once each.
    full: bool,
    failed: bool,
}

impl Record {
    pub fn new(path: PathBuf) -> Record {
        Record {
            path,
            mapped: None,
            empty: false,
            full: false,
            failed: false,
        }
    }

    fn open(&self) -> io::Result<Mapped> {
        let mapping = Mapping::open(&self.path, SIZE, MAGIC)?;
        let mut mapped = Mapped {
            mapping,
            workspaces: Vec::new(),
            windows: Vec::new(),
            slots: HashMap::with_capacity(2 * WINDOWS),
            kept: vec![false; WINDOWS],
        };
        mapped.workspaces = (0..WORKSPACES)
            .map(|index| mapped.read(HEADER + index * size_of::<Workspace>()))
            .collect();
        mapped.windows = (0..WINDOWS)
            .map(|index| mapped.read(WINDOWS_AT + index * size_of::<Window>()))
            .collect();
        for (index, window) in mapped.windows.iter().enumerate() {
            if window.hwnd != 0 {
                mapped.slots.insert(window.hwnd, index);
            }
        }
        Ok(mapped)
    }

    fn mapped(&mut self) -> Option<&mut Mapped> {
        if self.mapped.is_none() && !self.failed {
            match self.open() {
                Ok(mapped) => self.mapped = Some(mapped),
                Err(error) => {
                    self.failed = true;
                    log::warn!("{}: {error}", self.path.display());
                }
            }
        }
        self.mapped.as_mut()
    }

    pub fn read(&mut self) -> Session {
        let mut session = Session::default();
        let Some(mapped) = self.mapped() else {
            return session;
        };
        for slot in mapped.workspaces.iter().filter(|slot| slot.name != 0) {
            session.workspaces.push(SavedWorkspace {
                name: slot.name,
                monitor: slot.monitor,
                displayed: slot.flags & DISPLAYED != 0,
                focused: slot.flags & FOCUSED != 0,
                scroll: slot.flags & SCROLL != 0,
                toggled: slot.flags & TOGGLED != 0,
                scratchpad: slot.flags & SCRATCHPAD != 0,
            });
        }
        for slot in mapped.windows.iter().filter(|slot| slot.hwnd != 0) {
            session.windows.push(SavedWindow {
                // Handles are sign-extended 32-bit values.
                hwnd: Hwnd(slot.hwnd as i32 as isize),
                pid: slot.pid,
                started: slot.started,
                workspace: slot.workspace,
                order: slot.order,
                floating: slot.flags & FLOATING != 0,
                sticky: slot.flags & STICKY != 0,
            });
        }
        session
    }

    /// Makes the record say what `session` does. Windows without a process id
    /// are left out. Does not allocate once the file is mapped.
    pub fn write(&mut self, session: &Session) {
        self.empty = false;
        let mut full = false;
        let Some(mapped) = self.mapped() else {
            return;
        };
        for index in 0..WORKSPACES {
            let value = session
                .workspaces
                .get(index)
                .map(|ws| Workspace {
                    name: ws.name,
                    monitor: ws.monitor,
                    flags: [
                        (ws.displayed, DISPLAYED),
                        (ws.focused, FOCUSED),
                        (ws.scroll, SCROLL),
                        (ws.toggled, TOGGLED),
                        (ws.scratchpad, SCRATCHPAD),
                    ]
                    .into_iter()
                    .filter(|(set, _)| *set)
                    .fold(0, |flags, (_, flag)| flags | flag),
                    reserved: 0,
                })
                .unwrap_or_default();
            mapped.set_workspace(index, value);
        }

        let wanted = || session.windows.iter().filter(|window| window.pid != 0);
        // Free the slots of windows that have gone before taking new ones.
        mapped.kept.fill(false);
        for window in wanted() {
            if let Some(index) = mapped.slots.get(&(window.hwnd.0 as u32)) {
                mapped.kept[*index] = true;
            }
        }
        for index in 0..WINDOWS {
            let hwnd = mapped.windows[index].hwnd;
            if hwnd != 0 && !mapped.kept[index] {
                mapped.slots.remove(&hwnd);
                mapped.set_window(index, Window::default());
            }
        }
        for window in wanted() {
            let hwnd = window.hwnd.0 as u32;
            let index = match mapped.slots.get(&hwnd) {
                Some(index) => *index,
                None => {
                    let Some(index) = mapped.windows.iter().position(|slot| slot.hwnd == 0) else {
                        full = true;
                        continue;
                    };
                    mapped.slots.insert(hwnd, index);
                    index
                }
            };
            mapped.set_window(
                index,
                Window {
                    hwnd,
                    pid: window.pid,
                    started: window.started,
                    workspace: window.workspace,
                    order: window.order,
                    flags: if window.floating { FLOATING } else { 0 }
                        | if window.sticky { STICKY } else { 0 },
                    reserved: 0,
                },
            );
        }
        if full && !std::mem::replace(&mut self.full, true) {
            log::warn!("the session record is full: some windows are not in it");
        }
    }

    /// Empties an existing record. Does not create one.
    pub fn clear(&mut self) {
        if self.empty {
            return;
        }
        if self.mapped.is_some() || self.path.exists() {
            self.write(&Session::default());
        }
        self.empty = true;
    }
}
