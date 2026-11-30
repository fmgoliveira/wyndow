//! A damped spring of unit mass, solved exactly, so a step of any size at any
//! refresh rate lands on the same motion.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    /// `sqrt(stiffness)`.
    omega: f64,
    /// The damping ratio; 1 is critically damped.
    zeta: f64,
}

impl Spring {
    pub fn new(stiffness: f32, damping: f32) -> Spring {
        Spring {
            omega: f64::from(stiffness).sqrt(),
            zeta: f64::from(damping),
        }
    }

    /// Displacement from the target and speed, `t` seconds after they were
    /// `x` and `v`.
    pub fn advance(&self, x: f64, v: f64, t: f64) -> (f64, f64) {
        let Spring { omega, zeta } = *self;
        if (zeta - 1.0).abs() < 1e-4 {
            let b = v + omega * x;
            let decay = (-omega * t).exp();
            ((x + b * t) * decay, (v - omega * t * b) * decay)
        } else if zeta < 1.0 {
            let damped = omega * (1.0 - zeta * zeta).sqrt();
            let b = (v + zeta * omega * x) / damped;
            let decay = (-zeta * omega * t).exp();
            let (sin, cos) = (damped * t).sin_cos();
            (
                decay * (x * cos + b * sin),
                decay
                    * ((b * damped - zeta * omega * x) * cos
                        - (x * damped + zeta * omega * b) * sin),
            )
        } else {
            let root = omega * (zeta * zeta - 1.0).sqrt();
            let (r1, r2) = (-zeta * omega + root, -zeta * omega - root);
            let c2 = (v - r1 * x) / (r2 - r1);
            let c1 = x - c2;
            let (e1, e2) = (c1 * (r1 * t).exp(), c2 * (r2 * t).exp());
            (e1 + e2, r1 * e1 + r2 * e2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The closed form against a very fine numeric integration.
    #[test]
    fn matches_a_numeric_integration() {
        for damping in [0.3_f32, 0.75, 1.0, 1.8] {
            let spring = Spring::new(700.0, damping);
            let (mut x, mut v) = (100.0_f64, -40.0_f64);
            let h = 1e-6;
            for _ in 0..200_000 {
                v += (-700.0 * x - 2.0 * f64::from(damping) * 700.0_f64.sqrt() * v) * h;
                x += v * h;
            }
            let (exact_x, exact_v) = spring.advance(100.0, -40.0, 0.2);
            assert!((exact_x - x).abs() < 0.01, "{damping}: {exact_x} vs {x}");
            assert!((exact_v - v).abs() < 0.2, "{damping}: {exact_v} vs {v}");
        }
    }

    #[test]
    fn two_half_steps_equal_one_step() {
        let spring = Spring::new(500.0, 0.75);
        let (x, v) = spring.advance(300.0, 0.0, 0.01);
        let halves = spring.advance(x, v, 0.01);
        let whole = spring.advance(300.0, 0.0, 0.02);
        assert!((halves.0 - whole.0).abs() < 1e-9);
        assert!((halves.1 - whole.1).abs() < 1e-9);
    }
}
