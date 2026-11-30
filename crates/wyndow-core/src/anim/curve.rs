//! Cubic bezier easing, as CSS's `cubic-bezier`, from a table built once.

const STEPS: usize = 128;

/// `y` at evenly spaced `x`. Building and sampling allocate nothing.
#[derive(Clone, Copy, Debug)]
pub struct Bezier {
    table: [f32; STEPS + 1],
}

/// One coordinate of the curve from 0 to 1 with control values `a` and `b`.
fn component(a: f64, b: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
}

impl Bezier {
    /// `[x1, y1, x2, y2]`, with both `x` within 0..=1.
    pub fn new([x1, y1, x2, y2]: [f32; 4]) -> Bezier {
        let [x1, y1, x2, y2] = [x1, y1, x2, y2].map(f64::from);
        let mut table = [0.0; STEPS + 1];
        for (index, entry) in table.iter_mut().enumerate() {
            let x = index as f64 / STEPS as f64;
            // `x(t)` never decreases, so bisection finds `t`.
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..40 {
                let middle = (low + high) / 2.0;
                if component(x1, x2, middle) < x {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            *entry = component(y1, y2, (low + high) / 2.0) as f32;
        }
        table[0] = 0.0;
        table[STEPS] = 1.0;
        Bezier { table }
    }

    /// The eased progress at `x`, the fraction of the duration that has passed.
    pub fn sample(&self, x: f64) -> f64 {
        let at = x.clamp(0.0, 1.0) * STEPS as f64;
        let index = (at as usize).min(STEPS - 1);
        let (from, to) = (
            f64::from(self.table[index]),
            f64::from(self.table[index + 1]),
        );
        from + (to - from) * (at - index as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_are_exact() {
        let bezier = Bezier::new([0.3, 0.0, 1.0, 1.0]);
        assert_eq!(bezier.sample(0.0), 0.0);
        assert_eq!(bezier.sample(1.0), 1.0);
        assert_eq!(bezier.sample(-1.0), 0.0);
        assert_eq!(bezier.sample(2.0), 1.0);
    }

    #[test]
    fn the_token_curves_never_go_back() {
        for points in [
            [0.2, 0.0, 0.0, 1.0],
            [0.05, 0.7, 0.1, 1.0],
            [0.0, 0.0, 0.2, 1.0],
            [0.3, 0.0, 1.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
        ] {
            let bezier = Bezier::new(points);
            let mut last = 0.0;
            for step in 0..=1000 {
                let value = bezier.sample(f64::from(step) / 1000.0);
                assert!(value >= last - 1e-6, "{points:?} at {step}");
                last = value;
            }
        }
    }

    #[test]
    fn linear_is_the_identity() {
        let bezier = Bezier::new([0.0, 0.0, 1.0, 1.0]);
        for x in [0.1, 0.25, 0.5, 0.9] {
            assert!((bezier.sample(x) - x).abs() < 1e-4);
        }
    }
}
