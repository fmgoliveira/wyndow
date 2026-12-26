//! CPU counters, all in cycles of the invariant timestamp counter, so that
//! they are exact and need no elevation.

use spike_hooks::sys;
use windows::Win32::System::WindowsProgramming::QueryIdleProcessorCycleTime;

pub struct Sample {
    qpc: i64,
    tsc: u64,
    idle: u64,
    processors: usize,
    helpers: Vec<u64>,
    csrss: u64,
    system: u64,
    dwm: u64,
}

fn tsc() -> u64 {
    // SAFETY: the instruction exists on every x64 processor.
    unsafe { std::arch::x86_64::_rdtsc() }
}

pub fn sample(helpers: &[u32]) -> Sample {
    let processes = sys::processes();
    let total = |name: &str| {
        processes
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case(name))
            .map(|p| p.cycles)
            .sum::<u64>()
    };
    let mut idle = [0u64; 256];
    let mut bytes = size_of_val(&idle) as u32;
    // SAFETY: the buffer holds `bytes` bytes. A laptop has one processor group.
    let _ = unsafe { QueryIdleProcessorCycleTime(&mut bytes, Some(idle.as_mut_ptr())) };
    let processors = bytes as usize / 8;
    Sample {
        qpc: sys::qpc(),
        tsc: tsc(),
        idle: idle[..processors.min(idle.len())].iter().sum(),
        processors,
        helpers: helpers
            .iter()
            .map(|pid| {
                processes
                    .iter()
                    .find(|p| p.pid == *pid)
                    .map_or(0, |p| p.cycles)
            })
            .collect(),
        csrss: total("csrss.exe"),
        system: processes
            .iter()
            .find(|p| p.pid == 4)
            .map_or(0, |p| p.cycles),
        dwm: total("dwm.exe"),
    }
}

/// What happened between two samples, each figure in percent of one core.
#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    pub seconds: f64,
    pub tsc_mhz: f64,
    /// Everything but idle, on all processors.
    pub busy: f64,
    /// The first helper's own process.
    pub helper: f64,
    pub csrss: f64,
    pub system: f64,
    pub dwm: f64,
}

pub fn usage(from: &Sample, to: &Sample) -> Usage {
    let seconds = (to.qpc - from.qpc) as f64 / sys::qpc_frequency() as f64;
    let elapsed = to.tsc.saturating_sub(from.tsc) as f64;
    let percent = |a: u64, b: u64| b.saturating_sub(a) as f64 / elapsed * 100.0;
    Usage {
        seconds,
        tsc_mhz: elapsed / seconds / 1e6,
        busy: to.processors as f64 * 100.0 - percent(from.idle, to.idle),
        helper: match (from.helpers.first(), to.helpers.first()) {
            (Some(&a), Some(&b)) => percent(a, b),
            _ => 0.0,
        },
        csrss: percent(from.csrss, to.csrss),
        system: percent(from.system, to.system),
        dwm: percent(from.dwm, to.dwm),
    }
}
