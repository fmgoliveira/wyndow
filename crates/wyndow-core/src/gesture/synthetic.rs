//! Made-up frames for tests: a touchpad of 1200 by 800 units at 125 Hz.

use super::{Contact, Frame, Tuning};

pub const TUNING: Tuning = Tuning {
    width: 1200,
    height: 800,
    lock: 0.03,
    step: 0.25,
    speed_window: 0.08,
};

/// Fingers down, `x`, `y` from where they landed.
pub fn frame(fingers: usize, index: u32, x: i32, y: i32) -> Frame {
    // 8 ms apart, in the scan time's units.
    let mut frame = Frame::new((index * 80) & 0xFFFF);
    for finger in 0..fingers as u32 {
        frame.push(Contact {
            id: finger,
            x: 400 + finger as i32 * 100 + x,
            y: 400 + y,
            tip: true,
            confidence: true,
        });
    }
    frame
}

/// `steps` frames moving `dx`, `dy` each, then every finger lifting.
pub fn swipe(fingers: usize, dx: i32, dy: i32, steps: u32) -> impl Iterator<Item = Frame> {
    (0..=steps)
        .map(move |i| frame(fingers, i, dx * i as i32, dy * i as i32))
        .chain(std::iter::once(Frame::new(((steps + 1) * 80) & 0xFFFF)))
}
