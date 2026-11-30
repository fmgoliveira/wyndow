//! What holds a workspace's tiled windows: the split tree or the scrolling
//! strip (D7). What both can do is here.

use smallvec::SmallVec;

use super::strip::{Strip, StripPosition};
use super::tree::{Position, Tree};
use super::{Gaps, Rects, WindowId};
use crate::config::raw::WorkspaceLayout;
use crate::geom::{Axis, Direction, Rect};

#[derive(Clone, Debug)]
pub enum Tiling {
    Tree(Tree),
    Strip(Strip),
}

/// Where a removed window was, so it can go back.
#[derive(Clone, Copy, Debug)]
pub enum Slot {
    Tree(Position),
    Strip(StripPosition),
}

impl Tiling {
    pub fn new(layout: WorkspaceLayout) -> Tiling {
        match layout {
            WorkspaceLayout::Tree => Tiling::Tree(Tree::new()),
            WorkspaceLayout::Scroll => Tiling::Strip(Strip::new()),
        }
    }

    pub fn kind(&self) -> WorkspaceLayout {
        match self {
            Tiling::Tree(_) => WorkspaceLayout::Tree,
            Tiling::Strip(_) => WorkspaceLayout::Scroll,
        }
    }

    pub fn tree(&self) -> Option<&Tree> {
        match self {
            Tiling::Tree(tree) => Some(tree),
            Tiling::Strip(_) => None,
        }
    }

    pub fn tree_mut(&mut self) -> Option<&mut Tree> {
        match self {
            Tiling::Tree(tree) => Some(tree),
            Tiling::Strip(_) => None,
        }
    }

    pub fn strip(&self) -> Option<&Strip> {
        match self {
            Tiling::Strip(strip) => Some(strip),
            Tiling::Tree(_) => None,
        }
    }

    pub fn strip_mut(&mut self) -> Option<&mut Strip> {
        match self {
            Tiling::Strip(strip) => Some(strip),
            Tiling::Tree(_) => None,
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Tiling::Tree(tree) => tree.is_empty(),
            Tiling::Strip(strip) => strip.is_empty(),
        }
    }

    pub fn contains(&self, window: WindowId) -> bool {
        match self {
            Tiling::Tree(tree) => tree.contains(window),
            Tiling::Strip(strip) => strip.contains(window),
        }
    }

    pub fn remove(&mut self, window: WindowId) -> Option<Slot> {
        match self {
            Tiling::Tree(tree) => tree.remove(window).map(Slot::Tree),
            Tiling::Strip(strip) => strip.remove(window).map(Slot::Strip),
        }
    }

    /// False if the place is gone, or was in the other kind of layout.
    pub fn restore(&mut self, window: WindowId, slot: Slot) -> bool {
        match (self, slot) {
            (Tiling::Tree(tree), Slot::Tree(position)) => tree.restore(window, position),
            (Tiling::Strip(strip), Slot::Strip(position)) => {
                strip.restore(window, position);
                true
            }
            _ => false,
        }
    }

    /// Puts `new` on `side` of `target`. In a strip it is a column of its own,
    /// left of the target's for [`Direction::Left`] and right of it otherwise.
    pub fn insert_beside(
        &mut self,
        target: WindowId,
        new: WindowId,
        side: Direction,
        ratio: f32,
        column_width: f32,
    ) -> bool {
        match self {
            Tiling::Tree(tree) => tree.insert_beside(target, new, side, ratio),
            Tiling::Strip(strip) => {
                let Some(column) = strip.column_of(target) else {
                    return false;
                };
                let at = column + usize::from(side != Direction::Left);
                strip.insert_column(at, new, column_width);
                true
            }
        }
    }

    pub fn set_min(&mut self, window: WindowId, min: (i32, i32)) {
        match self {
            Tiling::Tree(tree) => tree.set_min(window, min),
            Tiling::Strip(strip) => strip.set_min(window, min),
        }
    }

    pub fn compute(&self, work_area: Rect, gaps: &Gaps) -> Rects {
        match self {
            Tiling::Tree(tree) => tree.compute(work_area, gaps),
            Tiling::Strip(strip) => strip.compute(work_area, gaps),
        }
    }

    /// The windows that cannot all have their minimum sizes.
    pub fn conflict(&self, work_area: Rect, gaps: &Gaps) -> SmallVec<[WindowId; 4]> {
        match self {
            Tiling::Tree(tree) => tree.conflict(work_area, gaps),
            Tiling::Strip(strip) => strip.conflict(work_area, gaps),
        }
    }

    pub fn resize(
        &mut self,
        window: WindowId,
        axis: Axis,
        pixels: i32,
        work_area: Rect,
        gaps: &Gaps,
    ) {
        match (self, axis) {
            (Tiling::Tree(tree), _) => {
                tree.resize(window, axis, pixels, work_area, gaps);
            }
            (Tiling::Strip(strip), Axis::Horizontal) => {
                strip.resize_width(window, pixels, work_area, gaps);
            }
            (Tiling::Strip(strip), Axis::Vertical) => {
                strip.resize_height(window, pixels, work_area, gaps);
            }
        }
    }

    pub fn resize_border(
        &self,
        window: WindowId,
        axis: Axis,
        work_area: Rect,
        gaps: &Gaps,
    ) -> Option<(Rect, f32)> {
        match self {
            Tiling::Tree(tree) => tree.resize_border(window, axis, work_area, gaps),
            Tiling::Strip(strip) => strip.resize_border(window, axis, work_area, gaps),
        }
    }

    pub fn move_edge(
        &mut self,
        window: WindowId,
        edge: Direction,
        pixels: i32,
        work_area: Rect,
        gaps: &Gaps,
    ) {
        match self {
            Tiling::Tree(tree) => {
                tree.move_edge(window, edge, pixels, work_area, gaps);
            }
            Tiling::Strip(strip) => strip.move_edge(window, edge, pixels, work_area, gaps),
        }
    }
}
