//! Touchpad frames, assembled from HID reports.

/// One finger in a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    pub scan_time: u32,
    pub contacts: Vec<Contact>,
}

impl Frame {
    /// The fingers on the surface.
    pub fn fingers(&self) -> impl Iterator<Item = &Contact> {
        self.contacts.iter().filter(|c| c.tip && c.confidence)
    }
}

/// Joins the reports of "hybrid mode", where a frame with more contacts than a
/// report holds is spread over several: the first carries the contact count,
/// the others zero.
#[derive(Default)]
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
    pub fn push(&mut self, count: usize, scan_time: u32, slots: &[Contact]) -> Option<Frame> {
        if count > 0 {
            self.frame = Frame {
                scan_time,
                contacts: Vec::with_capacity(count),
            };
            self.expected = count;
        } else if self.expected == 0 {
            return Some(Frame {
                scan_time,
                contacts: Vec::new(),
            });
        }
        let left = self.expected - self.frame.contacts.len();
        self.frame.contacts.extend(slots.iter().take(left));
        if self.frame.contacts.len() < self.expected {
            return None;
        }
        self.expected = 0;
        Some(std::mem::take(&mut self.frame))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(id: u32) -> Contact {
        Contact {
            id,
            x: 0,
            y: 0,
            tip: true,
            confidence: true,
        }
    }

    #[test]
    fn a_whole_frame_in_one_report_ignores_unused_slots() {
        let mut assembler = Assembler::default();
        let slots = [contact(0), contact(1), contact(9), contact(9), contact(9)];
        let frame = assembler.push(2, 7, &slots).unwrap();
        assert_eq!(frame.contacts, [contact(0), contact(1)]);
        assert!(!assembler.pending());
    }

    #[test]
    fn hybrid_reports_join_into_one_frame() {
        let mut assembler = Assembler::default();
        assert_eq!(assembler.push(3, 7, &[contact(0), contact(1)]), None);
        assert!(assembler.pending());
        let frame = assembler.push(0, 7, &[contact(2), contact(9)]).unwrap();
        assert_eq!(frame.contacts, [contact(0), contact(1), contact(2)]);
    }

    #[test]
    fn palms_and_lifted_fingers_are_not_fingers() {
        let mut lifted = contact(1);
        lifted.tip = false;
        let mut palm = contact(2);
        palm.confidence = false;
        let frame = Frame {
            scan_time: 0,
            contacts: vec![contact(0), lifted, palm],
        };
        assert_eq!(frame.fingers().count(), 1);
    }
}
