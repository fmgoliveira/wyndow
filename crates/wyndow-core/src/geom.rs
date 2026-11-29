//! Screen geometry shared by every layer: integer physical pixels.

use std::str::FromStr;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub const fn center(self) -> Point {
        Point {
            x: self.x + self.w / 2,
            y: self.y + self.h / 2,
        }
    }

    pub const fn contains(self, point: Point) -> bool {
        point.x >= self.x && point.x < self.right() && point.y >= self.y && point.y < self.bottom()
    }

    /// Area shared with `other`.
    pub fn overlap(self, other: Rect) -> i64 {
        let w = self.right().min(other.right()) - self.x.max(other.x);
        let h = self.bottom().min(other.bottom()) - self.y.max(other.y);
        i64::from(w.max(0)) * i64::from(h.max(0))
    }

    /// A rect of `w`×`h` centred in `self`.
    pub const fn centered(self, w: i32, h: i32) -> Rect {
        Rect::new(self.x + (self.w - w) / 2, self.y + (self.h - h) / 2, w, h)
    }

    /// Distance between the closest points of two rects along `direction`, or
    /// `None` if `other` does not lie that way.
    pub fn gap_towards(self, other: Rect, direction: Direction) -> Option<i32> {
        let (from, to) = (self.center(), other.center());
        let (ahead, gap) = match direction {
            Direction::Left => (to.x < from.x, self.x - other.right()),
            Direction::Right => (to.x > from.x, other.x - self.right()),
            Direction::Up => (to.y < from.y, self.y - other.bottom()),
            Direction::Down => (to.y > from.y, other.y - self.bottom()),
        };
        ahead.then(|| gap.max(0))
    }

    /// Length shared on the axis perpendicular to `direction`.
    pub fn shared_edge(self, other: Rect, direction: Direction) -> i32 {
        let length = match direction.axis() {
            Axis::Horizontal => self.bottom().min(other.bottom()) - self.y.max(other.y),
            Axis::Vertical => self.right().min(other.right()) - self.x.max(other.x),
        };
        length.max(0)
    }
}

/// The axis along which two children of a split sit: `Horizontal` is side by side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    pub const fn axis(self) -> Axis {
        match self {
            Direction::Left | Direction::Right => Axis::Horizontal,
            Direction::Up | Direction::Down => Axis::Vertical,
        }
    }

    pub const fn inverse(self) -> Direction {
        match self {
            Direction::Left => Direction::Right,
            Direction::Right => Direction::Left,
            Direction::Up => Direction::Down,
            Direction::Down => Direction::Up,
        }
    }

    /// True for the directions that point towards the end of the axis.
    pub const fn is_forward(self) -> bool {
        matches!(self, Direction::Right | Direction::Down)
    }
}

impl FromStr for Direction {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, ()> {
        match value {
            "left" => Ok(Direction::Left),
            "right" => Ok(Direction::Right),
            "up" => Ok(Direction::Up),
            "down" => Ok(Direction::Down),
            _ => Err(()),
        }
    }
}

/// `4px`, `2%` or a bare number of pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Px(f32),
    Percent(f32),
}

impl Length {
    /// Pixels, with percentages taken of `whole` and `px` multiplied by `scale`.
    pub fn to_px(self, whole: i32, scale: f32) -> i32 {
        match self {
            Length::Px(px) => (px * scale).round() as i32,
            Length::Percent(percent) => (percent / 100.0 * whole as f32).round() as i32,
        }
    }
}

impl FromStr for Length {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, ()> {
        let value = value.trim();
        let (number, percent) = match value.strip_suffix('%') {
            Some(number) => (number, true),
            None => (value.strip_suffix("px").unwrap_or(value), false),
        };
        let number: f32 = number.trim().parse().map_err(|_| ())?;
        if !number.is_finite() {
            return Err(());
        }
        Ok(if percent {
            Length::Percent(number)
        } else {
            Length::Px(number)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths() {
        assert_eq!("4px".parse(), Ok(Length::Px(4.0)));
        assert_eq!("2%".parse(), Ok(Length::Percent(2.0)));
        assert_eq!("7".parse(), Ok(Length::Px(7.0)));
        assert!("wide".parse::<Length>().is_err());
        assert!("inf%".parse::<Length>().is_err());
        assert_eq!(Length::Percent(50.0).to_px(801, 2.0), 401);
        assert_eq!(Length::Px(4.0).to_px(801, 1.5), 6);
    }
}
