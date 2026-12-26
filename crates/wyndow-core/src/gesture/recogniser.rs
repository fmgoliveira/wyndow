//! Finds the swipes in a stream of frames.

use super::{Axis, Frame, MOST_CONTACTS, Setup, Swipe};

/// The `gesture.*` tokens, and the touchpad's size in its own units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    pub width: i32,
    pub height: i32,
    /// Travel before the axis is chosen, as a share of the touchpad's side.
    pub lock: f32,
    /// Travel for one whole step, as a share of the touchpad's side.
    pub step: f32,
    /// Over how long the speed at letting go is measured, in seconds.
    pub speed_window: f32,
}

/// Whether a swipe let go at `progress` steps and `speed` steps a second goes
/// through: fast enough in its own direction, or else far enough. A flick back
/// towards the start cancels.
pub fn finishes(progress: f32, speed: f32, commit: f32, flick: f32) -> bool {
    if progress == 0.0 {
        false
    } else if speed.abs() >= flick {
        speed.signum() == progress.signum()
    } else {
        progress.abs() >= commit
    }
}

/// Samples the speed is measured over.
const SAMPLES: usize = 32;

#[derive(Clone, Copy, Debug, Default)]
struct Sample {
    /// Seconds since the swipe began.
    at: f32,
    progress: f32,
}

#[derive(Clone, Copy, Debug)]
struct Track {
    /// The contacts that make the gesture: others do not count.
    ids: [u32; MOST_CONTACTS],
    fingers: usize,
    start: (f32, f32),
}

#[derive(Clone, Copy, Debug)]
struct Drive {
    track: Track,
    axis: Axis,
    /// The centroid along the axis when it was chosen, where progress is 0.
    origin: f32,
    progress: f32,
    side: i8,
    scan: u32,
    at: f32,
    samples: [Sample; SAMPLES],
    taken: usize,
}

#[derive(Clone, Copy, Debug, Default)]
// The samples stay inline: nothing is allocated per frame.
#[allow(clippy::large_enum_variant)]
enum State {
    #[default]
    Idle,
    /// Fingers down, the axis not chosen yet.
    Landing(Track),
    Driving(Drive),
    /// Nothing more until every finger has lifted.
    Spent,
}

#[derive(Debug, Default)]
pub struct Recogniser {
    setup: Setup,
    state: State,
}

/// Between two scan times: units of 100 µs that wrap at 16 bits.
fn seconds(from: u32, to: u32) -> f32 {
    (to.wrapping_sub(from) & 0xFFFF) as f32 / 10_000.0
}

fn centroid(frame: &Frame, ids: &[u32]) -> Option<(f32, f32)> {
    let (mut x, mut y) = (0.0, 0.0);
    for id in ids {
        let finger = frame.fingers().find(|c| c.id == *id)?;
        x += finger.x as f32;
        y += finger.y as f32;
    }
    let count = ids.len().max(1) as f32;
    Some((x / count, y / count))
}

fn track(frame: &Frame) -> Option<Track> {
    let mut ids = [0; MOST_CONTACTS];
    let mut fingers = 0;
    for (slot, finger) in ids.iter_mut().zip(frame.fingers()) {
        *slot = finger.id;
        fingers += 1;
    }
    let start = centroid(frame, &ids[..fingers])?;
    Some(Track {
        ids,
        fingers,
        start,
    })
}

impl Recogniser {
    pub fn new(setup: Setup) -> Recogniser {
        Recogniser {
            setup,
            state: State::Idle,
        }
    }

    /// Whether frames with few contacts still matter.
    pub fn busy(&self) -> bool {
        !matches!(self.state, State::Idle)
    }

    /// Whether the content is following fingers, so that silence loses it.
    pub fn driving(&self) -> bool {
        matches!(self.state, State::Driving(_))
    }

    /// No frame for too long.
    pub fn lost(&mut self) -> Option<Swipe> {
        let driving = self.driving();
        self.state = State::Idle;
        driving.then_some(Swipe::Lost)
    }

    pub fn push(&mut self, frame: &Frame, tuning: &Tuning) -> Option<Swipe> {
        let down = frame.fingers().count();
        match &mut self.state {
            State::Idle => {
                if down >= 3 {
                    self.state = track(frame).map_or(State::Spent, State::Landing);
                }
                None
            }
            State::Spent => {
                if down == 0 {
                    self.state = State::Idle;
                }
                None
            }
            State::Landing(landing) => {
                // One more finger: start over from here.
                if down > landing.fingers {
                    self.state = track(frame).map_or(State::Spent, State::Landing);
                    return None;
                }
                let Some(at) = centroid(frame, &landing.ids[..landing.fingers]) else {
                    self.state = if down == 0 { State::Idle } else { State::Spent };
                    return None;
                };
                if !self.setup.wants(landing.fingers) {
                    return None;
                }
                let x = (at.0 - landing.start.0) / tuning.width.max(1) as f32;
                let y = (at.1 - landing.start.1) / tuning.height.max(1) as f32;
                if x.abs().max(y.abs()) < tuning.lock {
                    return None;
                }
                let axis = if x.abs() > y.abs() {
                    Axis::Horizontal
                } else {
                    Axis::Vertical
                };
                let Some(gesture) = self.setup.find(landing.fingers, axis) else {
                    self.state = State::Spent;
                    return None;
                };
                let origin = match axis {
                    Axis::Horizontal => at.0,
                    Axis::Vertical => at.1,
                };
                // Which way it goes is known before it has moved on.
                let side = match axis {
                    Axis::Horizontal if x > 0.0 => 1,
                    Axis::Vertical if y > 0.0 => 1,
                    _ => -1,
                };
                self.state = State::Driving(Drive {
                    track: *landing,
                    axis,
                    origin,
                    progress: 0.0,
                    side,
                    scan: frame.scan_time,
                    at: 0.0,
                    samples: [Sample::default(); SAMPLES],
                    taken: 1,
                });
                Some(Swipe::Begin {
                    gesture,
                    progress: f32::from(side) * f32::MIN_POSITIVE,
                })
            }
            State::Driving(drive) => {
                let ids = &drive.track.ids[..drive.track.fingers];
                let Some(at) = centroid(frame, ids) else {
                    // Fingers held still before lifting are not a flick,
                    // also on a pad that sends nothing while they are.
                    let lifted = drive.at + seconds(drive.scan, frame.scan_time);
                    let end = Swipe::End {
                        progress: drive.progress,
                        speed: drive.speed(lifted, tuning.speed_window),
                    };
                    self.state = if down == 0 { State::Idle } else { State::Spent };
                    return Some(end);
                };
                let (value, side_length) = match drive.axis {
                    Axis::Horizontal => (at.0, tuning.width),
                    Axis::Vertical => (at.1, tuning.height),
                };
                let step = (tuning.step * side_length as f32).max(1.0);
                drive.progress = (value - drive.origin) / step;
                drive.at += seconds(drive.scan, frame.scan_time);
                drive.scan = frame.scan_time;
                drive.samples[drive.taken % SAMPLES] = Sample {
                    at: drive.at,
                    progress: drive.progress,
                };
                drive.taken += 1;
                let side = match drive.progress {
                    p if p > 0.0 => 1,
                    p if p < 0.0 => -1,
                    _ => drive.side,
                };
                let turned = side != drive.side;
                drive.side = side;
                Some(Swipe::Move {
                    progress: drive.progress,
                    turned,
                })
            }
        }
    }
}

impl Drive {
    /// Steps a second over the `window` seconds before `end`, when the swipe
    /// ended.
    fn speed(&self, end: f32, window: f32) -> f32 {
        let kept = self.taken.min(SAMPLES);
        let sample = |back: usize| self.samples[(self.taken - 1 - back) % SAMPLES];
        let last = sample(0);
        let mut first = last;
        for back in 1..kept {
            let older = sample(back);
            if end - older.at > window + 0.0005 {
                break;
            }
            first = older;
        }
        let time = end - first.at;
        if time > 0.0 && end - last.at <= window {
            (last.progress - first.progress) / time
        } else {
            0.0
        }
    }
}

#[cfg(test)]
#[path = "recogniser_tests.rs"]
mod tests;
