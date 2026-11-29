//! Gaps, resolved to physical pixels for one monitor.

use crate::config::Theme;
use crate::geom::Rect;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gaps {
    /// Between two tiled windows.
    pub inner: i32,
    /// To the work area's edges: top, right, bottom, left.
    pub outer: [i32; 4],
    /// One window on a workspace gets no gaps.
    pub smart: bool,
}

impl Gaps {
    pub fn resolve(theme: &Theme, work_area: Rect, dpi: u32, scale_with_dpi: bool) -> Gaps {
        let scale = if scale_with_dpi {
            dpi as f32 / 96.0
        } else {
            1.0
        };
        let [top, right, bottom, left] = theme.gap_outer;
        Gaps {
            inner: theme.gap_inner.to_px(work_area.w, scale).max(0),
            outer: [
                top.to_px(work_area.h, scale),
                right.to_px(work_area.w, scale),
                bottom.to_px(work_area.h, scale),
                left.to_px(work_area.w, scale),
            ],
            smart: theme.gap_smart,
        }
    }

    /// The area left for windows inside the outer gaps.
    pub fn inside(&self, work_area: Rect) -> Rect {
        let [top, right, bottom, left] = self.outer;
        Rect::new(
            work_area.x + left,
            work_area.y + top,
            (work_area.w - left - right).max(1),
            (work_area.h - top - bottom).max(1),
        )
    }
}
