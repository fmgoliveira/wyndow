//! Made-up touchpad frames, for tests and `--synthetic`.

use crate::frame::{Contact, Frame};
use crate::gesture::Direction;

pub const WIDTH: i32 = 1200;
pub const HEIGHT: i32 = 800;
/// Frames with fingers down in one swipe.
const STEPS: i32 = 30;

/// A swipe of a quarter of the width, then the fingers lifting.
pub fn swipe(fingers: usize, direction: Direction) -> Vec<Frame> {
    let (dx, dy) = match direction {
        Direction::Left => (-10, 0),
        Direction::Right => (10, 0),
        Direction::Up => (0, -10),
        Direction::Down => (0, 10),
    };
    (0..=STEPS)
        .map(|step| Frame {
            scan_time: step as u32 * 100,
            contacts: (0..fingers as i32)
                .map(|finger| Contact {
                    id: finger as u32,
                    x: 400 + finger * 100 + dx * step,
                    y: 400 + dy * step,
                    tip: step < STEPS,
                    confidence: true,
                })
                .collect(),
        })
        .collect()
}
