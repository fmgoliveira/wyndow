//! Counts context switches into the measured threads in a WPR trace, as a
//! cross-check of the counters `run` reads. Reading a trace needs no elevation.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;

use windows::Win32::System::Diagnostics::Etw::*;
use windows::core::{GUID, PWSTR};

/// The kernel's classic `Thread` event class; opcode 36 is `CSwitch`, whose
/// data starts with the id of the thread being switched in.
const THREAD: GUID = GUID::from_u128(0x3d6fa8d1_fe05_11d0_9dda_00c04fd7ba7c);
const CSWITCH: u8 = 36;

struct Switches {
    tids: Vec<u32>,
    /// Per thread: the times (100 ns) it was switched in.
    times: Vec<Vec<i64>>,
}

unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    // SAFETY: ETW passes a valid record, and the context set in `count`.
    unsafe {
        let record = &*record;
        if record.EventHeader.ProviderId != THREAD
            || record.EventHeader.EventDescriptor.Opcode != CSWITCH
            || record.UserDataLength < 4
        {
            return;
        }
        let new_thread = std::ptr::read_unaligned(record.UserData.cast::<u32>());
        let state = &mut *record.UserContext.cast::<Switches>();
        if let Some(i) = state.tids.iter().position(|&t| t == new_thread) {
            state.times[i].push(record.EventHeader.TimeStamp);
        }
    }
}

/// Wakeups per second of each thread over `seconds`, starting 1.5 s after the
/// first of them is first scheduled (`run` takes its first snapshot 1 s after
/// creating them).
pub fn count(path: &str, tids: Vec<u32>, seconds: f64) -> Result<Vec<(u32, f64)>, String> {
    let mut wide: Vec<u16> = std::ffi::OsStr::new(path)
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut state = Switches {
        times: vec![Vec::new(); tids.len()],
        tids,
    };
    // SAFETY: `wide` and `state` outlive the trace handle.
    unsafe {
        let mut log: EVENT_TRACE_LOGFILEW = std::mem::zeroed();
        log.LogFileName = PWSTR(wide.as_mut_ptr());
        log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_EVENT_RECORD;
        log.Anonymous2.EventRecordCallback = Some(on_event);
        log.Context = (&raw mut state).cast::<c_void>();
        let handle = OpenTraceW(&mut log);
        if handle.Value == u64::MAX {
            return Err(format!(
                "OpenTrace: {}",
                windows::core::Error::from_thread()
            ));
        }
        let status = ProcessTrace(&[handle], None, None);
        let _ = CloseTrace(handle);
        status.ok().map_err(|e| format!("ProcessTrace: {e}"))?;
    }
    let first = state
        .times
        .iter()
        .filter_map(|t| t.first())
        .min()
        .copied()
        .ok_or("none of the threads appear in the trace")?;
    let from = first + 15_000_000;
    let to = from + ((seconds - 0.5) * 1e7) as i64;
    Ok(state
        .tids
        .iter()
        .zip(&state.times)
        .map(|(&tid, times)| {
            let n = times.iter().filter(|&&t| t >= from && t < to).count();
            (tid, n as f64 / (seconds - 0.5))
        })
        .collect())
}
