//! Per-process and per-thread counters, readable for any process (dwm.exe
//! included) without elevation, through `NtQuerySystemInformation`.

use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::GetCurrentThread;
use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: i32, buffer: *mut u8, len: u32, returned: *mut u32) -> i32;
}

const SYSTEM_PROCESS_INFORMATION: i32 = 5;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;

#[repr(C)]
#[derive(Clone, Copy)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ProcessInfo {
    next_entry_offset: u32,
    number_of_threads: u32,
    working_set_private_size: i64,
    hard_fault_count: u32,
    threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UnicodeString,
    base_priority: i32,
    unique_process_id: usize,
    inherited_from: usize,
    handle_count: u32,
    session_id: u32,
    unique_process_key: usize,
    peak_virtual_size: usize,
    virtual_size: usize,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged: usize,
    quota_paged: usize,
    quota_peak_non_paged: usize,
    quota_non_paged: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_page_count: usize,
    io: [i64; 6],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ThreadInfo {
    kernel_time: i64,
    user_time: i64,
    create_time: i64,
    wait_time: u32,
    start_address: usize,
    process_id: usize,
    thread_id: usize,
    priority: i32,
    base_priority: i32,
    context_switches: u32,
    thread_state: u32,
    wait_reason: u32,
}

const _: () = assert!(size_of::<ProcessInfo>() == 256 && size_of::<ThreadInfo>() == 80);

#[derive(Clone, Debug, Default)]
pub struct Thread {
    pub tid: u32,
    pub context_switches: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub private_working_set: u64,
    pub commit: u64,
    pub cycles: u64,
    /// User plus kernel time in 100 ns units.
    pub cpu_100ns: u64,
    pub threads: Vec<Thread>,
}

pub fn processes() -> Vec<Process> {
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let mut returned = 0;
        // SAFETY: the buffer pointer and length describe `buffer`.
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_PROCESS_INFORMATION,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                &mut returned,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            buffer.resize(buffer.len() * 2, 0);
            continue;
        }
        if status < 0 {
            return Vec::new();
        }
        break;
    }

    let mut out = Vec::new();
    let mut offset = 0usize;
    loop {
        // SAFETY: the kernel wrote a chain of records; each is read unaligned
        // from inside `buffer`, and the name pointer points into it too.
        unsafe {
            let base = buffer.as_ptr().add(offset);
            let info = std::ptr::read_unaligned(base.cast::<ProcessInfo>());
            let name = if info.image_name.buffer.is_null() {
                String::new()
            } else {
                String::from_utf16_lossy(std::slice::from_raw_parts(
                    info.image_name.buffer,
                    info.image_name.length as usize / 2,
                ))
            };
            let first = base.add(size_of::<ProcessInfo>()).cast::<ThreadInfo>();
            let threads = (0..info.number_of_threads as usize)
                .map(|i| {
                    let t = std::ptr::read_unaligned(first.add(i));
                    Thread {
                        tid: t.thread_id as u32,
                        context_switches: t.context_switches,
                    }
                })
                .collect();
            out.push(Process {
                pid: info.unique_process_id as u32,
                name,
                private_working_set: info.working_set_private_size as u64,
                commit: info.pagefile_usage as u64,
                cycles: info.cycle_time,
                cpu_100ns: (info.user_time + info.kernel_time) as u64,
                threads,
            });
            if info.next_entry_offset == 0 {
                break;
            }
            offset += info.next_entry_offset as usize;
        }
    }
    out
}

pub fn process(pid: u32) -> Process {
    processes()
        .into_iter()
        .find(|p| p.pid == pid)
        .unwrap_or_default()
}

pub fn current() -> Process {
    process(std::process::id())
}

pub fn qpc() -> i64 {
    let mut now = 0;
    // SAFETY: writes one i64.
    let _ = unsafe { QueryPerformanceCounter(&mut now) };
    now
}

pub fn qpc_frequency() -> i64 {
    let mut frequency = 0;
    // SAFETY: writes one i64.
    let _ = unsafe { QueryPerformanceFrequency(&mut frequency) };
    frequency
}

/// Cycles used by the calling thread so far.
pub fn thread_cycles() -> u64 {
    let mut cycles = 0;
    // SAFETY: the pseudo handle is always valid for the current thread.
    let _ = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
    cycles
}

/// Thread cycle counter ticks per millisecond, measured by spinning for 100 ms.
pub fn cycles_per_ms() -> f64 {
    let frequency = qpc_frequency();
    let (start, cycles) = (qpc(), thread_cycles());
    while qpc() - start < frequency / 10 {
        std::hint::spin_loop();
    }
    (thread_cycles() - cycles) as f64 / ((qpc() - start) as f64 * 1000.0 / frequency as f64)
}
