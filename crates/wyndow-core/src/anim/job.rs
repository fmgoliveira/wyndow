//! One window's animation, as Core hands it to the Animator thread.

use super::Motion;
use crate::geom::Rect;
use crate::model::Hwnd;

/// How a proxy looks at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// The visual rect in screen pixels, before `scale`.
    pub rect: Rect,
    /// 0..=1.
    pub opacity: f32,
    /// About the centre of `rect`.
    pub scale: f32,
}

/// Opacity and scale are animated as thousandths, so that a spring's rest
/// threshold, in pixels, suits them too.
const MILLI: f64 = 1000.0;

impl Pose {
    pub fn at(rect: Rect) -> Pose {
        Pose {
            rect,
            opacity: 1.0,
            scale: 1.0,
        }
    }

    pub fn values(self) -> [f64; 6] {
        [
            f64::from(self.rect.x),
            f64::from(self.rect.y),
            f64::from(self.rect.w),
            f64::from(self.rect.h),
            f64::from(self.opacity) * MILLI,
            f64::from(self.scale) * MILLI,
        ]
    }

    pub fn from_values([x, y, w, h, opacity, scale]: [f64; 6]) -> Pose {
        Pose {
            rect: Rect::new(
                x.round() as i32,
                y.round() as i32,
                w.round() as i32,
                h.round() as i32,
            ),
            opacity: (opacity / MILLI).clamp(0.0, 1.0) as f32,
            scale: (scale / MILLI).max(0.0) as f32,
        }
    }

    /// The rect on screen, scale applied.
    pub fn visible(self) -> Rect {
        let w = (f64::from(self.rect.w) * f64::from(self.scale)).round() as i32;
        let h = (f64::from(self.rect.h) * f64::from(self.scale)).round() as i32;
        self.rect.centered(w, h)
    }
}

/// What the animation is for. It decides what happens to the real window when
/// the job begins and ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Move, resize, swap. Begins: cloak, place. Ends: uncloak.
    Move,
    /// A new window. Begins: cloak, place. Ends: uncloak.
    Open,
    /// `close`. Begins: cloak. Ends: ask the window to close.
    Close,
    /// Leaving with its workspace, or scrolling out of view. Begins: cloak.
    /// Ends: stays cloaked.
    SwitchOut,
    /// Arriving with its workspace, or scrolling into view, hidden already.
    /// Ends: uncloak.
    SwitchIn,
    /// A sticky window during a switch: its proxy stands where it is, above the
    /// others, until they are done. The window itself is not touched.
    Stay,
}

impl Kind {
    /// Whether the real window is shown again when the job ends.
    pub fn ends_shown(self) -> bool {
        matches!(self, Kind::Move | Kind::Open | Kind::SwitchIn)
    }
}

/// Where a proxy sits in a `depth` workspace switch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Depth {
    /// Under the other workspace and the shade.
    pub behind: bool,
    /// How dark the shade between the two gets, 0..=1.
    pub shade: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimJob {
    /// Also the job's id: a second job for the same window retargets the first,
    /// and `from` is then ignored.
    pub hwnd: Hwnd,
    pub kind: Kind,
    pub from: Pose,
    pub to: Pose,
    pub motion: Motion,
    /// Move the real window each frame instead of a proxy (`set-animation
    /// direct`).
    pub direct: bool,
    /// The work area the proxy must not be drawn outside of: a column that
    /// slides off its monitor does not show on the next one (D7).
    pub clip: Option<Rect>,
    /// A thick border to draw around the proxy: its colour and width in
    /// pixels (T35). Set by Core.
    pub border: Option<((u8, u8, u8), i32)>,
    pub depth: Option<Depth>,
    /// `hwnd` is the desktop, and the proxy stands for this part of the screen:
    /// an empty workspace on its way. The window itself is never touched.
    pub desktop: Option<Rect>,
}
