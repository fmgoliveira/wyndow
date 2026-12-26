//! Recognises three- and four-finger swipes.

use crate::frame::Frame;

/// Travel that makes a swipe, as a part of the touchpad's width.
const THRESHOLD: f64 = 0.08;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swipe {
    pub fingers: usize,
    pub direction: Direction,
}

struct Track {
    fingers: usize,
    start: (f64, f64),
    last: (f64, f64),
}

/// Fed every frame; a swipe comes out when its fingers lift.
#[derive(Default)]
pub struct Recogniser {
    track: Option<Track>,
}

fn centroid(frame: &Frame) -> (usize, (f64, f64)) {
    let (mut n, mut x, mut y) = (0, 0.0, 0.0);
    for contact in frame.fingers() {
        n += 1;
        x += f64::from(contact.x);
        y += f64::from(contact.y);
    }
    let d = f64::from(n.max(1) as u32);
    (n, (x / d, y / d))
}

impl Recogniser {
    /// Travel of the three or four fingers now down, since they were counted.
    pub fn travel(&self) -> Option<(f64, f64)> {
        self.track
            .as_ref()
            .map(|t| (t.last.0 - t.start.0, t.last.1 - t.start.1))
    }

    /// `width` is the touchpad's, in the contacts' units.
    pub fn push(&mut self, frame: &Frame, width: i32) -> Option<Swipe> {
        let (n, at) = centroid(frame);
        match &mut self.track {
            Some(track) if n == track.fingers => {
                track.last = at;
                None
            }
            // One more finger landed: start over from here.
            Some(track) if n > track.fingers && n <= 4 => {
                *track = Track {
                    fingers: n,
                    start: at,
                    last: at,
                };
                None
            }
            Some(_) => {
                // Fingers lifting. The track ends at the first one, so that
                // the centroid's jump does not count.
                let track = self.track.take()?;
                let (x, y) = (track.last.0 - track.start.0, track.last.1 - track.start.1);
                if x.abs().max(y.abs()) < THRESHOLD * f64::from(width) {
                    return None;
                }
                let direction = match (x.abs() > y.abs(), x > 0.0, y > 0.0) {
                    (true, true, _) => Direction::Right,
                    (true, false, _) => Direction::Left,
                    (false, _, true) => Direction::Down,
                    (false, _, false) => Direction::Up,
                };
                Some(Swipe {
                    fingers: track.fingers,
                    direction,
                })
            }
            None => {
                if n == 3 || n == 4 {
                    self.track = Some(Track {
                        fingers: n,
                        start: at,
                        last: at,
                    });
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic::{WIDTH, swipe};

    fn run(frames: &[Frame]) -> Vec<Swipe> {
        let mut recogniser = Recogniser::default();
        frames
            .iter()
            .filter_map(|f| recogniser.push(f, WIDTH))
            .collect()
    }

    #[test]
    fn swipes_in_all_directions() {
        for fingers in [3, 4] {
            for direction in [
                Direction::Left,
                Direction::Right,
                Direction::Up,
                Direction::Down,
            ] {
                assert_eq!(
                    run(&swipe(fingers, direction)),
                    [Swipe { fingers, direction }]
                );
            }
        }
    }

    #[test]
    fn one_and_two_fingers_are_nothing() {
        assert_eq!(run(&swipe(1, Direction::Left)), []);
        assert_eq!(run(&swipe(2, Direction::Up)), []);
    }

    #[test]
    fn a_tap_is_not_a_swipe() {
        let mut frames = swipe(3, Direction::Left);
        frames.drain(2..frames.len() - 1);
        assert_eq!(run(&frames), []);
    }
}
