//! Missed compositor frames, from DirectComposition's frame statistics. Runs on
//! its own thread so it can watch variant B, which has no per-frame thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread::{self, JoinHandle};

use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};

pub struct Watch {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Count>,
}

#[derive(Clone, Copy, Default)]
pub struct Count {
    pub frames: u64,
    pub missed: u64,
}

impl Count {
    pub fn missed_per_300(&self) -> f64 {
        if self.frames == 0 {
            return f64::NAN;
        }
        self.missed as f64 * 300.0 / (self.frames + self.missed) as f64
    }
}

impl Watch {
    pub fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = thread::spawn(move || {
            let mut count = Count::default();
            let mut last_target = 0u64;
            // SAFETY: frame queries with owned out values.
            unsafe {
                // Not to be starved by whatever load is being measured.
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
                let mut next = DCompositionGetFrameId(COMPOSITION_FRAME_ID_COMPLETED).unwrap_or(0);
                while !flag.load(Relaxed) {
                    DCompositionWaitForCompositorClock(None, 100);
                    let Ok(newest) = DCompositionGetFrameId(COMPOSITION_FRAME_ID_COMPLETED) else {
                        break;
                    };
                    while next <= newest {
                        let mut stats = COMPOSITION_FRAME_STATS::default();
                        if DCompositionGetStatistics(next, &mut stats, 0, None, None).is_ok()
                            && stats.framePeriod > 0
                            && stats.targetTime > last_target
                        {
                            if last_target != 0 {
                                let periods = (stats.targetTime - last_target) as f64
                                    / stats.framePeriod as f64;
                                count.missed += (periods.round() as u64).saturating_sub(1);
                            }
                            count.frames += 1;
                            last_target = stats.targetTime;
                        }
                        next += 1;
                    }
                }
            }
            count
        });
        Self { stop, thread }
    }

    pub fn stop(self) -> Count {
        self.stop.store(true, Relaxed);
        self.thread.join().unwrap_or_default()
    }
}
