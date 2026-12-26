//! Paired differences and what they say about the limit (D61).

/// D61: percent of one core that one finger moving may cost on top.
pub const LIMIT: f64 = 0.5;

#[derive(Clone, Copy, Debug, Default)]
pub struct Estimate {
    pub n: usize,
    pub mean: f64,
    /// Half width of the 95 % confidence interval; infinite below two samples.
    pub half: f64,
}

impl Estimate {
    pub fn of(samples: &[f64]) -> Estimate {
        // Student's t, two-sided 95 %, by degrees of freedom from 1.
        const T: [f64; 20] = [
            12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228, 2.201, 2.179,
            2.160, 2.145, 2.131, 2.120, 2.110, 2.101, 2.093, 2.086,
        ];
        let n = samples.len();
        let mean = samples.iter().sum::<f64>() / n.max(1) as f64;
        if n < 2 {
            return Estimate {
                n,
                mean,
                half: f64::INFINITY,
            };
        }
        let variance = samples.iter().map(|s| (s - mean).powi(2)).sum::<f64>() / (n - 1) as f64;
        let t = T.get(n - 2).copied().unwrap_or(2.0);
        Estimate {
            n,
            mean,
            half: t * (variance / n as f64).sqrt(),
        }
    }

    pub fn low(&self) -> f64 {
        self.mean - self.half
    }

    pub fn high(&self) -> f64 {
        self.mean + self.half
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Go,
    NoGo,
    Inconclusive,
}

/// `direct` is what one receiver visibly costs (its own process and the growth
/// of csrss); `amplified` is the growth of the whole machine's busy time with
/// many receivers, divided by their number.
///
/// Over the limit for certain on either is a no-go. A go needs `direct` under
/// it for certain, and `amplified`, which is noisier but misses nothing, under
/// it on average.
pub fn verdict(direct: Estimate, amplified: Estimate) -> Verdict {
    if direct.low() > LIMIT || amplified.low() > LIMIT {
        Verdict::NoGo
    } else if direct.high() <= LIMIT && amplified.mean <= LIMIT {
        Verdict::Go
    } else {
        Verdict::Inconclusive
    }
}

/// The nearest-rank percentile; sorts the samples.
pub fn percentile(samples: &mut [f64], p: f64) -> Option<f64> {
    samples.sort_by(f64::total_cmp);
    let rank = (p / 100.0 * samples.len() as f64).ceil() as usize;
    samples.get(rank.max(1) - 1).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn estimate(mean: f64, half: f64) -> Estimate {
        Estimate { n: 12, mean, half }
    }

    #[test]
    fn interval() {
        let e = Estimate::of(&[1.0, 2.0, 3.0]);
        assert!((e.mean - 2.0).abs() < 1e-9);
        assert!((e.half - 4.303 / 3f64.sqrt()).abs() < 1e-9);
        assert!(Estimate::of(&[1.0]).half.is_infinite());
    }

    #[test]
    fn verdicts() {
        let under = estimate(0.2, 0.1);
        let over = estimate(0.9, 0.1);
        let unsure = estimate(0.45, 0.2);
        assert_eq!(verdict(under, under), Verdict::Go);
        assert_eq!(verdict(under, estimate(0.3, 2.0)), Verdict::Go);
        assert_eq!(verdict(over, under), Verdict::NoGo);
        assert_eq!(verdict(under, over), Verdict::NoGo);
        assert_eq!(verdict(unsure, under), Verdict::Inconclusive);
        assert_eq!(verdict(under, unsure), Verdict::Go);
        assert_eq!(verdict(under, estimate(0.7, 0.5)), Verdict::Inconclusive);
    }

    #[test]
    fn percentiles() {
        let mut samples: Vec<f64> = (1..=200).map(f64::from).rev().collect();
        assert_eq!(percentile(&mut samples, 99.0), Some(198.0));
        assert_eq!(percentile(&mut [], 99.0), None);
    }
}
