//! `spring.snappy` from `docs/design/tokens.yaml` (stiffness 700, damping
//! ratio 1.0, rest 0.5 px), and the rect legs built from it.

const STIFFNESS: f64 = 700.0;
const REST_PX: f64 = 0.5;

/// x, y, width, height.
pub type Rect = [f64; 4];

/// Progress (0 → 1) and speed of the critically damped spring at `t` seconds.
fn spring(t: f64) -> (f64, f64) {
    let w = STIFFNESS.sqrt();
    let decay = (-w * t).exp();
    (1.0 - (1.0 + w * t) * decay, w * w * t * decay)
}

/// One move from `from` to `to`.
#[derive(Clone, Copy)]
pub struct Leg {
    pub from: Rect,
    pub to: Rect,
    pub duration: f64,
}

impl Leg {
    pub fn new(from: Rect, to: Rect) -> Self {
        let distance = (0..4).map(|i| (to[i] - from[i]).abs()).fold(1.0, f64::max);
        let mut duration = 0.01;
        while (1.0 - spring(duration).0) * distance > REST_PX {
            duration += 0.001;
        }
        Self { from, to, duration }
    }

    /// Value and velocity per second of component `i` at `t` into the leg.
    pub fn at(&self, i: usize, t: f64) -> (f64, f64) {
        let delta = self.to[i] - self.from[i];
        if t >= self.duration {
            return (self.to[i], 0.0);
        }
        let (progress, speed) = spring(t);
        (self.from[i] + delta * progress, delta * speed)
    }
}

/// Legs back and forth for about `seconds`, always an odd number so the last
/// one ends at `to`.
pub fn legs(from: Rect, to: Rect, seconds: f64) -> Vec<Leg> {
    let there = Leg::new(from, to);
    let back = Leg::new(to, from);
    let mut count = (seconds / there.duration).ceil().max(1.0) as usize;
    if count.is_multiple_of(2) {
        count += 1;
    }
    (0..count)
        .map(|i| if i % 2 == 0 { there } else { back })
        .collect()
}

pub fn total(legs: &[Leg]) -> f64 {
    legs.iter().map(|l| l.duration).sum()
}

/// The rect `t` seconds into the sequence.
pub fn sample(legs: &[Leg], mut t: f64) -> Rect {
    for leg in legs {
        if t < leg.duration {
            return std::array::from_fn(|i| leg.at(i, t).0);
        }
        t -= leg.duration;
    }
    legs.last().map_or([0.0; 4], |l| l.to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_starts_at_from_and_ends_at_to() {
        let (from, to) = ([0.0, 0.0, 800.0, 600.0], [960.0, 0.0, 960.0, 1040.0]);
        let legs = legs(from, to, 10.0);
        assert_eq!(legs.len() % 2, 1);
        assert!(total(&legs) >= 10.0);
        assert_eq!(sample(&legs, 0.0), from);
        assert_eq!(sample(&legs, total(&legs) + 1.0), to);
    }

    #[test]
    fn a_leg_ends_within_the_rest_distance() {
        let leg = Leg::new([0.0; 4], [1000.0, 0.0, 0.0, 0.0]);
        assert!(1000.0 - leg.at(0, leg.duration - 1e-9).0 <= REST_PX);
    }
}
