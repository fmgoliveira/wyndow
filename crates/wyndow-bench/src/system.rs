//! Synthetic key presses, and counters of the measured process read from
//! outside it through `NtQuerySystemInformation`.

#![allow(unsafe_code)]

use std::os::windows::io::AsRawHandle;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{
    GetThreadDescription, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::WindowsProgramming::QueryProcessCycleTime;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY,
};

/// Presses the keys in order and releases them in reverse.
pub fn chord(keys: &[u16]) -> Result<(), String> {
    let input = |key: u16, flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(key),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs: Vec<INPUT> = keys
        .iter()
        .map(|key| input(*key, KEYBD_EVENT_FLAGS(0)))
        .chain(keys.iter().rev().map(|key| input(*key, KEYEVENTF_KEYUP)))
        .collect();
    // SAFETY: the slice and element size match.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err("SendInput was blocked".into())
    }
}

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

#[derive(Clone, Debug)]
pub struct Thread {
    pub id: u32,
    pub context_switches: u32,
}

#[derive(Clone, Debug)]
pub struct Process {
    pub private_working_set: u64,
    pub commit: u64,
    /// User plus kernel time in 100 ns units.
    pub cpu_100ns: u64,
    pub threads: Vec<Thread>,
}

pub fn process(pid: u32) -> Option<Process> {
    // u64s keep the records aligned.
    let mut buffer = vec![0u64; 1 << 17];
    loop {
        let mut returned = 0;
        // SAFETY: the pointer and length describe `buffer`.
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_PROCESS_INFORMATION,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 8) as u32,
                &mut returned,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            buffer.resize(buffer.len() * 2, 0);
            continue;
        }
        if status < 0 {
            return None;
        }
        break;
    }
    let mut offset = 0usize;
    loop {
        // SAFETY: the kernel wrote a chain of records, each followed by its
        // threads, all inside `buffer`; they are read unaligned.
        unsafe {
            let base = buffer.as_ptr().cast::<u8>().add(offset);
            let info = std::ptr::read_unaligned(base.cast::<ProcessInfo>());
            if info.unique_process_id as u32 == pid {
                let first = base.add(size_of::<ProcessInfo>()).cast::<ThreadInfo>();
                let threads = (0..info.number_of_threads as usize)
                    .map(|index| {
                        let thread = std::ptr::read_unaligned(first.add(index));
                        Thread {
                            id: thread.thread_id as u32,
                            context_switches: thread.context_switches,
                        }
                    })
                    .collect();
                return Some(Process {
                    private_working_set: info.working_set_private_size as u64,
                    commit: info.pagefile_usage as u64,
                    cpu_100ns: (info.user_time + info.kernel_time) as u64,
                    threads,
                });
            }
            if info.next_entry_offset == 0 {
                return None;
            }
            offset += info.next_entry_offset as usize;
        }
    }
}

/// The cycles the process has used so far, and the timestamp counter now:
/// their differences give its share of one core. Exact, where its user and
/// kernel times count whole clock ticks of 15.6 ms.
pub fn cycles(process: &impl AsRawHandle) -> Option<(u64, u64)> {
    let mut used = 0;
    // SAFETY: the handle is open for as long as `process` lives.
    unsafe { QueryProcessCycleTime(HANDLE(process.as_raw_handle()), &mut used) }.ok()?;
    // SAFETY: the instruction exists on every x64 processor.
    let now = unsafe { std::arch::x86_64::_rdtsc() };
    Some((used, now))
}

/// The thread's name, if it set one.
pub fn thread_name(id: u32) -> String {
    // SAFETY: the handle is closed here, and the string freed by the system
    // allocator that made it.
    unsafe {
        let Ok(thread) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, id) else {
            return String::new();
        };
        let name = GetThreadDescription(thread)
            .ok()
            .map(|text| {
                let name = text.to_string().unwrap_or_default();
                windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(
                    text.0.cast(),
                )));
                name
            })
            .unwrap_or_default();
        let _ = CloseHandle(thread);
        name
    }
}
