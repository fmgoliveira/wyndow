//! A set of values moving together along one curve, retargetable on the way.
//! Time is whatever seconds the caller counts. Nothing here allocates.

use std::time::Duration;

use super::curve::Bezier;
use super::spring::Spring;
use crate::config::theme::EventAnim;
use crate::config::value::Curve;

/// No spring runs longer, however it is configured.
const LONGEST_SPRING: f64 = 5.0;

/// A resting spring moves less than this many units in one frame.
const REST_SPEED: f64 = 0.5;

/// How an animation moves: what an event of `tokens.yaml` resolves to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    Bezier {
        points: [f32; 4],
        duration: Duration,
    },
    Spring {
        stiffness: f32,
        damping: f32,
    },
}

impl Motion {
    /// `None` if the event is turned off with a duration of 0.
    pub fn of(event: &EventAnim) -> Option<Motion> {
        match event.curve {
            Curve::Spring { stiffness, damping } => Some(Motion::Spring { stiffness, damping }),
            Curve::Bezier(points) => {
                let duration = event.duration.filter(|duration| !duration.is_zero())?;
                Some(Motion::Bezier { points, duration })
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
// The table stays inline: sampling and retargeting must not allocate.
#[allow(clippy::large_enum_variant)]
enum Kind {
    Bezier {
        curve: Bezier,
        duration: f64,
        started: f64,
    },
    Spring {
        spring: Spring,
        started: f64,
        /// As of `at`.
        at: f64,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct Timeline<const N: usize> {
    kind: Kind,
    from: [f64; N],
    to: [f64; N],
    value: [f64; N],
    velocity: [f64; N],
    rest: f64,
    done: bool,
}

impl<const N: usize> Timeline<N> {
    /// `rest` is `spring.rest_px`, in the units of the values.
    pub fn new(motion: Motion, from: [f64; N], to: [f64; N], rest: f64, now: f64) -> Timeline<N> {
        Timeline {
            kind: Self::kind(motion, now),
            from,
            to,
            value: from,
            velocity: [0.0; N],
            rest,
            done: false,
        }
    }

    fn kind(motion: Motion, now: f64) -> Kind {
        match motion {
            Motion::Bezier { points, duration } => Kind::Bezier {
                curve: Bezier::new(points),
                duration: duration.as_secs_f64(),
                started: now,
            },
            Motion::Spring { stiffness, damping } => Kind::Spring {
                spring: Spring::new(stiffness, damping),
                started: now,
                at: now,
            },
        }
    }

    pub fn value(&self) -> [f64; N] {
        self.value
    }

    pub fn target(&self) -> [f64; N] {
        self.to
    }

    pub fn done(&self) -> bool {
        self.done
    }

    /// Moves to `now`. `frame` is the length of one frame in seconds, by which
    /// a spring judges whether it still moves.
    pub fn sample(&mut self, now: f64, frame: f64) -> [f64; N] {
        if self.done {
            return self.value;
        }
        match &mut self.kind {
            Kind::Bezier {
                curve,
                duration,
                started,
            } => {
                let x = if *duration > 0.0 {
                    (now - *started) / *duration
                } else {
                    1.0
                };
                let y = curve.sample(x);
                for index in 0..N {
                    self.value[index] = self.from[index] + (self.to[index] - self.from[index]) * y;
                }
                self.done = x >= 1.0;
            }
            Kind::Spring {
                spring,
                started,
                at,
            } => {
                let step = (now - *at).max(0.0);
                *at = now.max(*at);
                let mut resting = true;
                for index in 0..N {
                    let (x, v) = spring.advance(
                        self.value[index] - self.to[index],
                        self.velocity[index],
                        step,
                    );
                    self.value[index] = self.to[index] + x;
                    self.velocity[index] = v;
                    resting &= x.abs() < self.rest && v.abs() * frame < REST_SPEED;
                }
                self.done = resting || now - *started >= LONGEST_SPRING;
            }
        }
        if self.done {
            self.value = self.to;
            self.velocity = [0.0; N];
        }
        self.value
    }

    /// Heads for `to` from where it is at `now`: a spring keeps its speed, a
    /// bezier starts again from the current value.
    pub fn retarget(&mut self, motion: Motion, to: [f64; N], now: f64, frame: f64) {
        self.sample(now, frame);
        let velocity = match motion {
            Motion::Spring { .. } => self.velocity,
            Motion::Bezier { .. } => [0.0; N],
        };
        self.kind = Self::kind(motion, now);
        self.from = self.value;
        self.to = to;
        self.velocity = velocity;
        self.done = false;
    }

    /// Puts it at `value`, set from outside: nothing moves it until
    /// [`Timeline::release`], and it is not to be sampled.
    pub fn set(&mut self, value: [f64; N]) {
        self.value = value;
        self.velocity = [0.0; N];
        self.done = false;
    }

    /// Lets go of a value set from outside: heads for `to`, a spring starting
    /// with `velocity`, in units a second.
    pub fn release(&mut self, motion: Motion, to: [f64; N], velocity: [f64; N], now: f64) {
        self.kind = Self::kind(motion, now);
        self.from = self.value;
        self.to = to;
        self.velocity = match motion {
            Motion::Spring { .. } => velocity,
            Motion::Bezier { .. } => [0.0; N],
        };
        self.done = false;
    }

    /// Starts the clock at `now`, for a timeline prepared earlier.
    pub fn restart(&mut self, now: f64) {
        match &mut self.kind {
            Kind::Bezier { started, .. } => *started = now,
            Kind::Spring { started, at, .. } => {
                *started = now;
                *at = now;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SNAPPY: Motion = Motion::Spring {
        stiffness: 700.0,
        damping: 1.0,
    };

    /// When the spring first rests, stepping at `rate` frames a second.
    fn settles(rate: f64, distance: f64) -> f64 {
        let mut timeline = Timeline::new(SNAPPY, [0.0], [distance], 0.5, 0.0);
        let mut frames = 0.0;
        while !timeline.done() {
            frames += 1.0;
            timeline.sample(frames / rate, 1.0 / rate);
        }
        frames / rate
    }

    /// The same moment from the closed form, searched finely.
    fn analytic(rate: f64, distance: f64) -> f64 {
        let spring = Spring::new(700.0, 1.0);
        let mut t = 0.0;
        loop {
            t += 1e-5;
            let (x, v) = spring.advance(-distance, 0.0, t);
            if x.abs() < 0.5 && v.abs() / rate < 0.5 {
                return t;
            }
        }
    }

    #[test]
    fn a_spring_settles_when_the_analytic_one_does() {
        for rate in [60.0, 144.0, 240.0] {
            for distance in [100.0, 1920.0] {
                let (stepped, exact) = (settles(rate, distance), analytic(rate, distance));
                // The first frame at or after the exact moment, within 1 %.
                assert!(
                    stepped >= exact - 0.01 * exact && stepped <= exact * 1.01 + 1.0 / rate,
                    "{rate} Hz, {distance} px: {stepped} vs {exact}"
                );
            }
        }
    }

    #[test]
    fn the_same_motion_at_any_rate() {
        let at = |rate: f64| {
            let mut timeline = Timeline::new(SNAPPY, [0.0], [1000.0], 0.5, 0.0);
            for frame in 1..=(rate / 10.0) as u32 {
                timeline.sample(f64::from(frame) / rate, 1.0 / rate);
            }
            timeline.value()[0]
        };
        assert!((at(60.0) - at(240.0)).abs() < 1e-6);
    }

    #[test]
    fn a_value_set_from_outside_is_let_go_with_its_speed() {
        let mut timeline = Timeline::new(SNAPPY, [0.0], [1000.0], 0.5, 0.0);
        timeline.set([400.0]);
        let frame = 1.0 / 144.0;
        // Going on up as it is let go, though it is to return to 0.
        timeline.release(SNAPPY, [0.0], [3000.0], 5.0);
        assert!(timeline.sample(5.0 + frame, frame)[0] > 400.0);
        let mut at = 5.0 + frame;
        while !timeline.done() {
            at += frame;
            timeline.sample(at, frame);
        }
        assert_eq!(timeline.value(), [0.0]);
    }

    #[test]
    fn retargeting_a_spring_keeps_value_and_speed() {
        let mut timeline = Timeline::new(SNAPPY, [0.0], [500.0], 0.5, 0.0);
        let frame = 1.0 / 144.0;
        let before = timeline.sample(0.05, frame)[0];
        let speed = timeline.velocity[0];
        timeline.retarget(SNAPPY, [-500.0], 0.05, frame);
        assert_eq!(timeline.value()[0], before);
        assert_eq!(timeline.velocity[0], speed);
        // Still going the old way for an instant.
        assert!(timeline.sample(0.051, frame)[0] > before);
    }

    #[test]
    fn retargeting_a_bezier_starts_from_the_current_value() {
        let motion = Motion::Bezier {
            points: [0.0, 0.0, 1.0, 1.0],
            duration: Duration::from_millis(100),
        };
        let mut timeline = Timeline::new(motion, [0.0], [100.0], 0.5, 0.0);
        timeline.retarget(motion, [0.0], 0.05, 0.01);
        assert!((timeline.value()[0] - 50.0).abs() < 0.1);
        assert!((timeline.sample(0.1, 0.01)[0] - 25.0).abs() < 0.1);
        assert_eq!(timeline.sample(0.151, 0.01)[0], 0.0);
        assert!(timeline.done());
    }

    #[test]
    fn the_token_events_resolve_to_motions() {
        let theme = crate::config::load("").unwrap().config.theme;
        assert_eq!(
            Motion::of(theme.event("window_move").unwrap()),
            Some(SNAPPY)
        );
        assert!(matches!(
            Motion::of(theme.event("window_open").unwrap()),
            Some(Motion::Bezier { duration, .. }) if duration == Duration::from_millis(120)
        ));
        let off = crate::config::load("theme: {border.fade_ms: 0}")
            .unwrap()
            .config
            .theme;
        assert_eq!(Motion::of(off.event("focus_border").unwrap()), None);
    }
}
