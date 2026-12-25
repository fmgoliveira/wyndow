//! Trace spans for the perf harness: timestamps in a shared-memory ring. Wyndow
//! writes them only when built with its `bench` feature; the harness, a separate
//! process, reads them.

#![allow(unsafe_code)]

use std::io;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::core::w;

const RECORDS: usize = 1 << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum Kind {
    /// The window manager entered `main`.
    Main = 1,
    /// The existing windows are laid out.
    LaidOut = 2,
    /// The hook matched a binding.
    Hotkey = 3,
    /// A window was reported shown; the argument is its handle.
    Shown = 4,
    /// A placement is about to be issued; the argument is the handle.
    Place = 5,
    /// Any event reached the Events thread's sink.
    Event = 6,
    /// The proxies of a commit are told to move.
    Go = 7,
    /// Core took a show, uncloak or focus event; the argument is the handle.
    Received = 8,
    /// Core is done deciding whether to manage a window; the argument is the
    /// handle.
    Managed = 9,
}

#[repr(C)]
struct Slot {
    /// `index + 1` once the rest is written.
    sequence: AtomicU64,
    kind: AtomicU64,
    argument: AtomicU64,
    ticks: AtomicI64,
}

#[repr(C)]
struct Layout {
    count: AtomicU64,
    slots: [Slot; RECORDS],
}

#[derive(Clone, Copy, Debug)]
pub struct Record {
    pub kind: u64,
    pub argument: u64,
    pub ticks: i64,
}

pub fn ticks() -> i64 {
    let mut now = 0;
    // SAFETY: writes one i64.
    let _ = unsafe { QueryPerformanceCounter(&mut now) };
    now
}

pub fn ticks_per_second() -> i64 {
    let mut frequency = 0;
    // SAFETY: writes one i64.
    let _ = unsafe { QueryPerformanceFrequency(&mut frequency) };
    frequency.max(1)
}

pub struct Ring {
    mapping: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

// SAFETY: the view is only accessed through atomics.
unsafe impl Send for Ring {}
// SAFETY: as above.
unsafe impl Sync for Ring {}

impl Ring {
    /// Creates the ring, or opens it if the other side already did.
    pub fn open() -> io::Result<Ring> {
        let size = size_of::<Layout>();
        // SAFETY: a pagefile-backed mapping, zeroed when created.
        unsafe {
            let mapping = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                size as u32,
                w!("Local\\wyndow-trace"),
            )?;
            let view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, size);
            if view.Value.is_null() {
                let error = io::Error::last_os_error();
                let _ = CloseHandle(mapping);
                return Err(error);
            }
            Ok(Ring { mapping, view })
        }
    }

    fn layout(&self) -> &Layout {
        // SAFETY: the view is `size_of::<Layout>()` bytes, page aligned, and
        // all of its fields are atomics, valid for any bit pattern.
        unsafe { &*self.view.Value.cast::<Layout>() }
    }

    /// Does not allocate or block.
    pub fn record(&self, kind: Kind, argument: u64) {
        let ticks = ticks();
        let layout = self.layout();
        let index = layout.count.fetch_add(1, Ordering::AcqRel);
        let slot = &layout.slots[(index % RECORDS as u64) as usize];
        slot.kind.store(kind as u64, Ordering::Relaxed);
        slot.argument.store(argument, Ordering::Relaxed);
        slot.ticks.store(ticks, Ordering::Relaxed);
        slot.sequence.store(index + 1, Ordering::Release);
    }

    pub fn count(&self) -> u64 {
        self.layout().count.load(Ordering::Acquire)
    }

    /// The records from `start` on that are still in the ring and complete.
    pub fn since(&self, start: u64) -> Vec<Record> {
        let end = self.count();
        let start = start.max(end.saturating_sub(RECORDS as u64));
        (start..end)
            .filter_map(|index| {
                let slot = &self.layout().slots[(index % RECORDS as u64) as usize];
                (slot.sequence.load(Ordering::Acquire) == index + 1).then(|| Record {
                    kind: slot.kind.load(Ordering::Relaxed),
                    argument: slot.argument.load(Ordering::Relaxed),
                    ticks: slot.ticks.load(Ordering::Relaxed),
                })
            })
            .collect()
    }
}

impl Drop for Ring {
    fn drop(&mut self) {
        // SAFETY: from `open`, released once.
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.mapping);
        }
    }
}

/// TEMPORARY: wall and thread CPU time of each step on one thread.
pub mod steps {
    use std::cell::RefCell;
    use std::fmt::Write as _;
    use std::io::Write as _;
    use std::sync::OnceLock;

    use windows::Win32::System::Threading::GetCurrentThread;
    use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;

    thread_local!(static MARKS: RefCell<Vec<(&'static str, i64, u64)>> = const { RefCell::new(Vec::new()) });

    fn cycles() -> u64 {
        let mut value = 0;
        // SAFETY: writes one u64 for the current thread's pseudo handle.
        let _ = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut value) };
        value
    }

    fn per_ms() -> f64 {
        static RATE: OnceLock<f64> = OnceLock::new();
        *RATE.get_or_init(|| {
            // The best of a few short spins: one without preemption.
            (0..5)
                .map(|_| {
                    let (start, from) = (super::ticks(), cycles());
                    while super::ticks() - start < super::ticks_per_second() / 500 {}
                    (cycles() - from) as f64 / 2.0
                })
                .fold(1.0, f64::max)
        })
    }

    pub fn begin() {
        per_ms();
        MARKS.with_borrow_mut(|marks| {
            marks.clear();
            marks.reserve(32);
            marks.push(("", super::ticks(), cycles()));
        });
    }

    /// Ends the step called `name`. Nothing without `begin`.
    pub fn mark(name: &'static str) {
        MARKS.with_borrow_mut(|marks| {
            if !marks.is_empty() {
                marks.push((name, super::ticks(), cycles()));
            }
        });
    }

    /// Writes the steps down if they took over 2 ms in all.
    pub fn end(what: &str, argument: u64) {
        let marks = MARKS.with_borrow_mut(std::mem::take);
        let (Some(first), Some(last)) = (marks.first(), marks.last()) else {
            return;
        };
        let ms = |ticks: i64| ticks as f64 * 1000.0 / super::ticks_per_second() as f64;
        let total = ms(last.1 - first.1);
        if total < 2.0 {
            return;
        }
        let mut line = format!(
            "{what} {argument:#x}: wall {total:.3} cpu {:.3} |",
            (last.2 - first.2) as f64 / per_ms()
        );
        for pair in marks.windows(2) {
            let wall = ms(pair[1].1 - pair[0].1);
            if wall >= 0.2 {
                let cpu = (pair[1].2 - pair[0].2) as f64 / per_ms();
                let _ = write!(line, " {} {wall:.3}/{cpu:.3};", pair[1].0);
            }
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(std::env::temp_dir().join("wyndow-steps.log"))
        {
            let _ = writeln!(file, "{line}");
        }
    }
}
