//! Touchpad swipes (T52): frames in, what the swipe is doing out. No clock of
//! its own: time is the frames' scan time. Nothing here allocates.

mod recogniser;

#[cfg(test)]
pub(crate) mod synthetic;

pub use recogniser::{Recogniser, Tuning, finishes};

/// The most contacts a precision touchpad reports.
pub const MOST_CONTACTS: usize = 5;

/// One finger in a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Contact {
    pub id: u32,
    /// In the touchpad's logical units.
    pub x: i32,
    pub y: i32,
    /// Touching the surface.
    pub tip: bool,
    /// Not taken for a palm.
    pub confidence: bool,
}

/// All contacts of one scan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// In units of 100 µs, wrapping at 16 bits.
    pub scan_time: u32,
    contacts: [Contact; MOST_CONTACTS],
    len: usize,
}

impl Frame {
    pub fn new(scan_time: u32) -> Frame {
        Frame {
            scan_time,
            ..Frame::default()
        }
    }

    /// Ignored when the frame is full.
    pub fn push(&mut self, contact: Contact) {
        if let Some(slot) = self.contacts.get_mut(self.len) {
            *slot = contact;
            self.len += 1;
        }
    }

    pub fn contacts(&self) -> &[Contact] {
        &self.contacts[..self.len]
    }

    /// The fingers on the surface.
    pub fn fingers(&self) -> impl Iterator<Item = &Contact> {
        self.contacts().iter().filter(|c| c.tip && c.confidence)
    }
}

/// Joins the reports of "hybrid mode", where a frame with more contacts than a
/// report holds is spread over several: the first carries the contact count,
/// the others zero.
#[derive(Clone, Copy, Debug, Default)]
pub struct Assembler {
    frame: Frame,
    expected: usize,
}

impl Assembler {
    /// Whether a frame is still short of contacts.
    pub fn pending(&self) -> bool {
        self.expected > 0
    }

    /// One report: its contact count and the contacts in all of its slots.
    pub fn push(
        &mut self,
        count: usize,
        scan_time: u32,
        slots: impl IntoIterator<Item = Contact>,
    ) -> Option<Frame> {
        if count > 0 {
            self.frame = Frame::new(scan_time);
            self.expected = count.min(MOST_CONTACTS);
        } else if self.expected == 0 {
            return Some(Frame::new(scan_time));
        }
        let left = self.expected - self.frame.len;
        for contact in slots.into_iter().take(left) {
            self.frame.push(contact);
        }
        if self.frame.len < self.expected {
            return None;
        }
        self.expected = 0;
        Some(self.frame)
    }
}

/// Which gestures are read, and with how many fingers. Nothing at all by
/// default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Setup {
    /// Up and down.
    pub workspace: Option<u8>,
    /// Left and right.
    pub scroll: Option<u8>,
    /// Up and down.
    pub overview: Option<u8>,
}

impl Setup {
    pub fn any(self) -> bool {
        self.workspace.is_some() || self.scroll.is_some() || self.overview.is_some()
    }

    fn wants(self, fingers: usize) -> bool {
        [self.workspace, self.scroll, self.overview]
            .into_iter()
            .flatten()
            .any(|of| usize::from(of) == fingers)
    }

    fn find(self, fingers: usize, axis: Axis) -> Option<Gesture> {
        let has = |of: Option<u8>| of.is_some_and(|of| usize::from(of) == fingers);
        match axis {
            Axis::Horizontal => has(self.scroll).then_some(Gesture::Scroll),
            Axis::Vertical if has(self.workspace) => Some(Gesture::Workspace),
            Axis::Vertical => has(self.overview).then_some(Gesture::Overview),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    Workspace,
    Scroll,
    Overview,
}

/// What a swipe is doing. `progress` is in steps, one step being one whole
/// workspace: positive where the fingers moved right or down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Swipe {
    /// The axis is chosen.
    Begin { gesture: Gesture, progress: f32 },
    /// `turned` when it has crossed to the other side of the start.
    Move { progress: f32, turned: bool },
    /// The fingers let go. `speed` is in steps a second.
    End { progress: f32, speed: f32 },
    /// The reports stopped with the fingers down.
    Lost,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(id: u32) -> Contact {
        Contact {
            id,
            tip: true,
            confidence: true,
            ..Contact::default()
        }
    }

    #[test]
    fn a_whole_frame_in_one_report_ignores_unused_slots() {
        let mut assembler = Assembler::default();
        let frame = assembler.push(2, 7, [0, 1, 9, 9, 9].map(contact)).unwrap();
        assert_eq!(frame.contacts(), [0, 1].map(contact));
        assert!(!assembler.pending());
    }

    #[test]
    fn hybrid_reports_join_into_one_frame() {
        let mut assembler = Assembler::default();
        assert_eq!(assembler.push(3, 7, [0, 1].map(contact)), None);
        assert!(assembler.pending());
        let frame = assembler.push(0, 7, [2, 9].map(contact)).unwrap();
        assert_eq!(frame.contacts(), [0, 1, 2].map(contact));
    }
}
