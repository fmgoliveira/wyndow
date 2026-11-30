//! The last few things that happened to each window while it settled and was
//! held in place, for `wyndow debug window` (T34). A fixed ring per window.

use std::collections::HashMap;

use wyndow_core::model::Hwnd;

const KEPT: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// Taken on, at the size it opened with.
    Managed,
    /// Hidden until its size holds still.
    Settling,
    /// It changed size while settling.
    Resized,
    /// Its size held, or the wait ran out: placed and shown.
    Settled,
    /// It moved itself and was put back.
    PutBack,
    /// It kept moving itself and was left where it wants to be.
    Accepted,
    /// It stayed larger than the tile it was given.
    TooLarge,
}

impl What {
    pub fn name(self) -> &'static str {
        match self {
            What::Managed => "managed",
            What::Settling => "settling",
            What::Resized => "resized",
            What::Settled => "settled",
            What::PutBack => "put_back",
            What::Accepted => "accepted",
            What::TooLarge => "too_large",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// Milliseconds on Core's clock.
    pub at: u64,
    pub what: What,
    pub size: (i32, i32),
}

#[derive(Clone, Copy, Default)]
struct Ring {
    entries: [Option<Entry>; KEPT],
    next: usize,
}

#[derive(Default)]
pub struct History {
    windows: HashMap<Hwnd, Ring>,
}

impl History {
    pub fn record(&mut self, hwnd: Hwnd, at: u64, what: What, size: (i32, i32)) {
        let ring = self.windows.entry(hwnd).or_default();
        ring.entries[ring.next] = Some(Entry { at, what, size });
        ring.next = (ring.next + 1) % KEPT;
    }

    /// Oldest first.
    pub fn of(&self, hwnd: Hwnd) -> impl Iterator<Item = Entry> {
        let ring = self.windows.get(&hwnd).copied().unwrap_or_default();
        (0..KEPT).filter_map(move |index| ring.entries[(ring.next + index) % KEPT])
    }

    pub fn forget(&mut self, hwnd: Hwnd) {
        self.windows.remove(&hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_last_ten_within_its_budget() {
        assert!(size_of::<Ring>() <= 1024);
        let mut history = History::default();
        for at in 0..13 {
            history.record(Hwnd(1), at, What::Resized, (1, 1));
        }
        let times: Vec<u64> = history.of(Hwnd(1)).map(|entry| entry.at).collect();
        assert_eq!(times, (3..13).collect::<Vec<_>>());
        history.forget(Hwnd(1));
        assert_eq!(history.of(Hwnd(1)).count(), 0);
    }
}
