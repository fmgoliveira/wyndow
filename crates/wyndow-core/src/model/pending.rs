//! New windows (T16, D11): hidden until their size settles, then kept where
//! they were put while the app tries to move itself. Time is whatever
//! monotonic milliseconds the caller counts.

use smallvec::SmallVec;

use super::{Effect, Hwnd, Model, ModelEvent, WindowState};
use crate::config::Settle;
use crate::layout::WindowId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Hidden until it has been still for a while, or too long has passed.
    Waiting { quiet_at: u64, give_up_at: u64 },
    /// Placed: put back when it moves itself, this many times more.
    Enforcing { until: u64, left: u32 },
}

#[derive(Clone, Copy, Debug)]
struct Track {
    window: WindowId,
    settle: Settle,
    phase: Phase,
}

/// What to do with a placed window that moved itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enforce {
    PutBack,
    /// Out of retries: leave it where it wants to be.
    Accept,
}

/// The windows being settled or enforced.
#[derive(Debug, Default, Clone)]
pub struct Tracker {
    tracks: SmallVec<[Track; 4]>,
}

impl Tracker {
    fn find(&mut self, window: WindowId) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|track| track.window == window)
    }

    pub fn remove(&mut self, window: WindowId) {
        self.tracks.retain(|track| track.window != window);
    }

    pub fn wait(&mut self, window: WindowId, settle: Settle, now: u64) {
        self.remove(window);
        let give_up_at = now + u64::from(settle.max_ms);
        self.tracks.push(Track {
            window,
            settle,
            phase: Phase::Waiting {
                quiet_at: (now + u64::from(settle.ms)).min(give_up_at),
                give_up_at,
            },
        });
    }

    /// Starts enforcing, the window having just been placed.
    pub fn enforce_from(&mut self, window: WindowId, settle: Settle, now: u64) {
        self.remove(window);
        if settle.enforce_ms > 0 {
            self.tracks.push(Track {
                window,
                settle,
                phase: Phase::Enforcing {
                    until: now + u64::from(settle.enforce_ms),
                    left: settle.enforce_retries,
                },
            });
        }
    }

    /// A waiting window moved or resized: the quiet period starts over. False
    /// if it is not waiting.
    pub fn stirred(&mut self, window: WindowId, now: u64) -> bool {
        let Some(track) = self.find(window) else {
            return false;
        };
        let ms = u64::from(track.settle.ms);
        match &mut track.phase {
            Phase::Waiting {
                quiet_at,
                give_up_at,
            } => {
                *quiet_at = (now + ms).min(*give_up_at);
                true
            }
            Phase::Enforcing { .. } => false,
        }
    }

    pub fn is_enforcing(&mut self, window: WindowId, now: u64) -> bool {
        // Past its time, an entry is dropped here rather than by a timer.
        self.tracks
            .retain(|track| !matches!(track.phase, Phase::Enforcing { until, .. } if now >= until));
        self.find(window)
            .is_some_and(|track| matches!(track.phase, Phase::Enforcing { .. }))
    }

    /// An enforced window is not where it was put.
    pub fn strayed(&mut self, window: WindowId, now: u64) -> Option<Enforce> {
        if !self.is_enforcing(window, now) {
            return None;
        }
        let Phase::Enforcing { left, .. } = &mut self.find(window)?.phase else {
            return None;
        };
        if *left > 0 {
            *left -= 1;
            Some(Enforce::PutBack)
        } else {
            self.remove(window);
            Some(Enforce::Accept)
        }
    }

    /// The waiting windows whose time has come.
    pub fn due(&self, now: u64) -> SmallVec<[WindowId; 4]> {
        self.tracks
            .iter()
            .filter(
                |track| matches!(track.phase, Phase::Waiting { quiet_at, .. } if now >= quiet_at),
            )
            .map(|track| track.window)
            .collect()
    }

    /// When to look again. Enforcing needs no wakeup.
    pub fn next_deadline(&self) -> Option<u64> {
        self.tracks
            .iter()
            .filter_map(|track| match track.phase {
                Phase::Waiting { quiet_at, .. } => Some(quiet_at),
                Phase::Enforcing { .. } => None,
            })
            .min()
    }

    fn settle_of(&mut self, window: WindowId) -> Option<Settle> {
        self.find(window).map(|track| track.settle)
    }
}

impl Model {
    /// Whether the window is hidden until its size settles.
    pub fn is_pending(&self, window: WindowId) -> bool {
        self.windows.get(window).is_some_and(|w| w.pending)
    }

    /// Called once the rules of a newly opened window have run. A window that
    /// will tile keeps its place in the tree but stays hidden.
    pub fn begin_settle(&mut self, window: WindowId, now: u64) {
        if self.paused {
            return;
        }
        let Some(entry) = self.windows.get(window) else {
            return;
        };
        if entry.state != WindowState::Tiling {
            return;
        }
        let settle = entry
            .settle
            .map_or(self.config.settle, |args| self.config.settle.with(args));
        if settle.ms == 0 {
            self.settling.enforce_from(window, settle, now);
            return;
        }
        self.settling.wait(window, settle, now);
        let entry = &mut self.windows[window];
        entry.pending = true;
        entry.passed_over = false;
        entry.cloaked = true;
        // Hidden before anything else moves.
        let hwnd = entry.hwnd;
        self.actions.push(Effect::Cloak(hwnd));
    }

    /// The size of a pending window changed. False if it is not pending.
    pub fn settle_stirred(&mut self, window: WindowId, now: u64) -> bool {
        self.settling.stirred(window, now)
    }

    pub fn settle_due(&self, now: u64) -> SmallVec<[WindowId; 4]> {
        self.settling.due(now)
    }

    pub fn next_settle_deadline(&self) -> Option<u64> {
        self.settling.next_deadline()
    }

    /// The system gave `hwnd` the focus. A settling window that someone has
    /// moved on from is shown without taking it back.
    pub fn foreground_moved(&mut self, hwnd: Hwnd) {
        for window in self.windows.values_mut().filter(|w| w.pending) {
            window.passed_over = window.hwnd != hwnd;
        }
    }

    /// Places and shows a window that has settled, and focuses it unless the
    /// focus has gone elsewhere since it opened.
    pub fn release(&mut self, window: WindowId, now: u64) {
        let Some(settle) = self.settling.settle_of(window) else {
            return;
        };
        self.settling.enforce_from(window, settle, now);
        let Some(entry) = self.windows.get_mut(window) else {
            return;
        };
        entry.pending = false;
        entry.applied = None;
        let (workspace, passed_over) = (entry.workspace, entry.passed_over);
        self.events.push(ModelEvent::LayoutChanged(workspace));
        if !passed_over
            && self.is_displayed(workspace)
            && self.windows[window].state.kind().takes_focus()
        {
            self.focus_window(window);
        }
    }

    pub fn is_enforced(&mut self, window: WindowId, now: u64) -> bool {
        self.settling.is_enforcing(window, now)
    }

    /// An enforced window moved itself.
    pub fn strayed(&mut self, window: WindowId, now: u64) -> Option<Enforce> {
        self.settling.strayed(window, now)
    }

    /// Places the window again on the next commit.
    pub fn reapply(&mut self, window: WindowId) {
        if let Some(entry) = self.windows.get_mut(window) {
            entry.applied = None;
        }
    }

    /// The user took hold of the window: do not fight.
    pub fn stop_enforcing(&mut self, window: WindowId) {
        if !self.is_pending(window) {
            self.settling.remove(window);
        }
    }

    /// Shows every hidden newcomer where it is, e.g. on pause.
    pub(super) fn abandon_settling(&mut self) {
        for window in self.windows.values_mut() {
            if std::mem::take(&mut window.pending) {
                window.cloaked = false;
                self.actions.push(Effect::Uncloak(window.hwnd));
            }
        }
        self.settling = Tracker::default();
    }
}

#[cfg(test)]
mod tests {
    use slotmap::SlotMap;

    use super::*;

    const SETTLE: Settle = Settle {
        ms: 150,
        max_ms: 800,
        enforce_ms: 2000,
        enforce_retries: 3,
    };

    fn window() -> WindowId {
        let mut ids: SlotMap<WindowId, ()> = SlotMap::with_key();
        ids.insert(())
    }

    #[test]
    fn settles_after_a_quiet_period() {
        let (mut tracker, id) = (Tracker::default(), window());
        tracker.wait(id, SETTLE, 1000);
        assert_eq!(tracker.next_deadline(), Some(1150));
        assert!(tracker.due(1149).is_empty());
        assert!(tracker.stirred(id, 1100));
        assert!(tracker.due(1150).is_empty());
        assert_eq!(tracker.due(1250).as_slice(), [id]);
    }

    #[test]
    fn gives_up_waiting_at_the_cap() {
        let (mut tracker, id) = (Tracker::default(), window());
        tracker.wait(id, SETTLE, 0);
        for now in (100..800).step_by(100) {
            tracker.stirred(id, now);
        }
        assert_eq!(tracker.next_deadline(), Some(800));
        assert_eq!(tracker.due(800).as_slice(), [id]);
    }

    #[test]
    fn puts_back_a_few_times_then_accepts() {
        let (mut tracker, id) = (Tracker::default(), window());
        tracker.enforce_from(id, SETTLE, 0);
        assert!(!tracker.stirred(id, 10));
        assert_eq!(tracker.next_deadline(), None, "no wakeups while enforcing");
        for now in [100, 200, 300] {
            assert_eq!(tracker.strayed(id, now), Some(Enforce::PutBack));
        }
        assert_eq!(tracker.strayed(id, 400), Some(Enforce::Accept));
        assert_eq!(tracker.strayed(id, 500), None);
    }

    #[test]
    fn enforcing_ends_on_time() {
        let (mut tracker, id) = (Tracker::default(), window());
        tracker.enforce_from(id, SETTLE, 0);
        assert!(tracker.is_enforcing(id, 1999));
        assert_eq!(tracker.strayed(id, 2000), None);
    }
}
