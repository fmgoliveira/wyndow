//! Value syntaxes: colours, durations, curves and ratios.

use std::time::Duration;

/// sRGB with straight alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    /// `#rrggbb` or `#rrggbbaa`.
    pub fn from_hex(value: &str) -> Option<Color> {
        let hex = value.strip_prefix('#')?;
        if !matches!(hex.len(), 6 | 8) || !hex.is_ascii() {
            return None;
        }
        let byte = |index: usize| u8::from_str_radix(&hex[index..index + 2], 16).ok();
        Some(Color {
            r: byte(0)?,
            g: byte(2)?,
            b: byte(4)?,
            a: if hex.len() == 8 { byte(6)? } else { 255 },
        })
    }

    /// Scales the alpha by `percent` (0..=100).
    pub fn with_alpha_percent(self, percent: f32) -> Color {
        Color {
            a: (f32::from(self.a) * percent.clamp(0.0, 100.0) / 100.0).round() as u8,
            ..self
        }
    }
}

/// `180ms`, `30s`, or a bare number of milliseconds.
pub fn parse_duration(value: &str) -> Option<Duration> {
    let value = value.trim();
    let (number, millis_per_unit) = if let Some(number) = value.strip_suffix("ms") {
        (number, 1.0)
    } else if let Some(number) = value.strip_suffix('s') {
        (number, 1000.0)
    } else {
        (value, 1.0)
    };
    let number: f64 = number.trim().parse().ok()?;
    let millis = number * millis_per_unit;
    // An hour is far beyond any animation or release delay.
    (millis.is_finite() && (0.0..=3_600_000.0).contains(&millis))
        .then(|| Duration::from_secs_f64(millis / 1000.0))
}

/// `95%` or `0.95`, as a fraction in 0..=1.
pub fn parse_fraction(value: &str) -> Option<f32> {
    let value = value.trim();
    let fraction = match value.strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f32>().ok()? / 100.0,
        None => value.parse::<f32>().ok()?,
    };
    (0.0..=1.0).contains(&fraction).then_some(fraction)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    Bezier([f32; 4]),
    /// `damping` is the damping ratio.
    Spring {
        stiffness: f32,
        damping: f32,
    },
}

impl Curve {
    pub fn bezier(points: &[f64]) -> Result<Curve, String> {
        let [x1, y1, x2, y2] = points else {
            return Err("expected 4 numbers".into());
        };
        if !(0.0..=1.0).contains(x1) || !(0.0..=1.0).contains(x2) {
            return Err("the x coordinates of a bezier must be within 0..1".into());
        }
        if !y1.is_finite() || !y2.is_finite() {
            return Err("expected finite numbers".into());
        }
        Ok(Curve::Bezier([
            *x1 as f32, *y1 as f32, *x2 as f32, *y2 as f32,
        ]))
    }

    pub fn spring(stiffness: f64, damping: f64) -> Result<Curve, String> {
        if !(stiffness > 0.0 && stiffness.is_finite()) {
            return Err("spring stiffness must be above 0".into());
        }
        if !(damping > 0.0 && damping.is_finite()) {
            return Err("spring damping must be above 0".into());
        }
        Ok(Curve::Spring {
            stiffness: stiffness as f32,
            damping: damping as f32,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(
            Color::from_hex("#8dbcff"),
            Some(Color {
                r: 0x8d,
                g: 0xbc,
                b: 0xff,
                a: 255
            })
        );
        assert_eq!(Color::from_hex("#00000080").map(|c| c.a), Some(0x80));
        for bad in ["8dbcff", "#8dbc", "#gggggg", "#ééé", ""] {
            assert_eq!(Color::from_hex(bad), None, "{bad}");
        }
        let half = Color::from_hex("#ffffff").unwrap().with_alpha_percent(60.0);
        assert_eq!(half.a, 153);
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("180ms"), Some(Duration::from_millis(180)));
        assert_eq!(parse_duration("30s"), Some(Duration::from_secs(30)));
        assert_eq!(parse_duration("120"), Some(Duration::from_millis(120)));
        for bad in ["fast", "-1ms", "1e20s", "NaNms", ""] {
            assert_eq!(parse_duration(bad), None, "{bad}");
        }
    }

    #[test]
    fn fractions_and_curves() {
        assert_eq!(parse_fraction("95%"), Some(0.95));
        assert_eq!(parse_fraction("0.5"), Some(0.5));
        assert_eq!(parse_fraction("150%"), None);
        assert_eq!(
            Curve::bezier(&[0.0, 0.0, 1.0]),
            Err("expected 4 numbers".into())
        );
        assert!(Curve::bezier(&[2.0, 0.0, 1.0, 1.0]).is_err());
        assert!(Curve::spring(0.0, 1.0).is_err());
    }
}
