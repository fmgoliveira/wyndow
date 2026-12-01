//! Operations that fix a layout without changing modes (T21): presel, rotate
//! and moving a tiled window onto the next monitor.

use super::{Model, ModelEvent, StateKind, WorkspaceId};
use crate::geom::{Axis, Direction, Rect};
use crate::layout::{Tiling, WindowId};
use smallvec::SmallVec;

/// Where the next window goes: on `side` of `target`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presel {
    pub target: WindowId,
    pub side: Direction,
}

impl Model {
    pub fn presel(&self) -> Option<Presel> {
        self.presel
    }

    /// `presel --direction`. False unless a tiled window is focused.
    pub fn preselect(&mut self, side: Direction) -> bool {
        let Some(target) = self
            .focused_window()
            .filter(|id| self.windows[*id].state.kind() == StateKind::Tiling)
        else {
            return false;
        };
        self.presel = Some(Presel { target, side });
        true
    }

    /// The `presel --direction` command: [`Self::preselect`], except that with
    /// `layout.presel_repeat_cancels` asking again for the side already chosen
    /// on the focused window takes the presel back.
    pub fn presel_command(&mut self, side: Direction) -> bool {
        let repeated = self.config.layout.presel_repeat_cancels
            && self
                .focused_window()
                .is_some_and(|target| self.presel == Some(Presel { target, side }));
        if repeated {
            self.cancel_presel();
            return true;
        }
        self.preselect(side)
    }

    /// The part of the screen the next window would take, for the presel
    /// indicator (T32).
    pub fn presel_rect(&self) -> Option<Rect> {
        let presel = self.presel?;
        let workspace = self.windows.get(presel.target)?.workspace;
        if !self.is_displayed(workspace) {
            return None;
        }
        let rect = self.rect_of(workspace, presel.target)?;
        let ratio = self.config.layout.default_split_ratio;
        // The ratio is the left or top half's share.
        let first = |extent: i32| (extent as f32 * ratio).round() as i32;
        Some(match presel.side {
            Direction::Left => Rect::new(rect.x, rect.y, first(rect.w), rect.h),
            Direction::Up => Rect::new(rect.x, rect.y, rect.w, first(rect.h)),
            Direction::Right => {
                let left = first(rect.w);
                Rect::new(rect.x + left, rect.y, rect.w - left, rect.h)
            }
            Direction::Down => {
                let top = first(rect.h);
                Rect::new(rect.x, rect.y + top, rect.w, rect.h - top)
            }
        })
    }

    /// The borders that resizing the focused window would move, one for width
    /// and one for height, as lines of no width with the first side's share.
    pub fn resize_borders(&self) -> SmallVec<[(Rect, f32); 2]> {
        let mut borders = SmallVec::new();
        let Some(window) = self
            .focused_window()
            .filter(|id| self.windows[*id].state.kind() == StateKind::Tiling)
        else {
            return borders;
        };
        let workspace = self.windows[window].workspace;
        let ws = &self.workspaces[workspace];
        let area = self.area(workspace);
        let gaps = self.gaps(ws.monitor);
        for axis in [Axis::Horizontal, Axis::Vertical] {
            borders.extend(ws.tiling.resize_border(window, axis, area, &gaps));
        }
        borders
    }

    pub fn cancel_presel(&mut self) {
        self.presel = None;
    }

    /// A presel ends when the focus moves to another window.
    pub(super) fn expire_presel(&mut self) {
        if self
            .presel
            .is_some_and(|presel| self.focused_window() != Some(presel.target))
        {
            self.presel = None;
        }
    }

    /// The workspace a presel sends the next window to.
    pub(super) fn presel_workspace(&self) -> Option<WorkspaceId> {
        let target = self.presel?.target;
        let workspace = self.windows.get(target)?.workspace;
        self.workspaces[workspace]
            .tiling
            .tree()
            .is_some_and(|tree| tree.contains(target))
            .then_some(workspace)
    }

    /// Inserts `window` where a presel asked for it, using the presel up.
    pub(super) fn tile_preselected(&mut self, window: WindowId) -> bool {
        let workspace = self.windows[window].workspace;
        let Some(presel) = self.presel.filter(|presel| presel.target != window) else {
            return false;
        };
        let ratio = self.config.layout.default_split_ratio;
        let inserted = self.workspaces[workspace]
            .tiling
            .tree_mut()
            .is_some_and(|tree| tree.insert_beside(presel.target, window, presel.side, ratio));
        if inserted {
            self.presel = None;
        }
        inserted
    }

    /// `toggle-tiling-direction`: a presel across the focused window's parent
    /// split, right or below. Asked again, it is taken back. A lone window
    /// counts as split side by side. False unless a tiled window is focused.
    pub fn toggle_tiling_direction(&mut self) -> bool {
        let Some(target) = self.focused_window() else {
            return false;
        };
        let workspace = self.windows[target].workspace;
        let axis = self.workspaces[workspace]
            .tiling
            .tree()
            .and_then(|tree| tree.parent_axis(target));
        let side = match axis {
            Some(Axis::Vertical) => Direction::Right,
            Some(Axis::Horizontal) | None => Direction::Down,
        };
        if self.presel == Some(Presel { target, side }) {
            self.presel = None;
            return true;
        }
        self.preselect(side)
    }

    /// `equalize`: every tile of the focused workspace the same share. In a
    /// strip, the windows of the focused column.
    pub fn equalize(&mut self) {
        let workspace = self.focused_workspace;
        let focused = self.focused_window();
        match &mut self.workspaces[workspace].tiling {
            Tiling::Tree(tree) => tree.equalize(),
            Tiling::Strip(strip) => {
                if let Some(window) = focused {
                    strip.equalize_column(window);
                }
            }
        }
        self.events.push(ModelEvent::LayoutChanged(workspace));
    }

    /// `rotate`: flips the axis of the split holding `window`.
    pub fn rotate(&mut self, window: WindowId) {
        let workspace = self.windows[window].workspace;
        if let Some(tree) = self.workspaces[workspace].tiling.tree_mut()
            && tree.rotate(window)
        {
            self.events.push(ModelEvent::LayoutChanged(workspace));
        }
    }

    /// `move --direction` from a workspace's edge: into the neighbouring
    /// monitor's displayed workspace, beside the window nearest the side it
    /// came from.
    pub(super) fn move_to_monitor(&mut self, window: WindowId, direction: Direction) -> bool {
        let origin = self.windows[window].workspace;
        if self.is_scratchpad(origin) {
            return false;
        }
        let monitor = self.workspaces[origin].monitor;
        let Some(target) = self
            .monitor_in_direction(monitor, direction)
            .and_then(|next| self.displayed(next))
        else {
            return false;
        };
        let Some(from) = self.rect_of(origin, window) else {
            return false;
        };
        let entry = direction.inverse();
        let rects = self.visible_rects(target);
        // Along the edge, the tile closest to where the window was.
        let off = |rect: Rect| match direction {
            Direction::Left | Direction::Right => (rect.center().y - from.center().y).abs(),
            Direction::Up | Direction::Down => (rect.center().x - from.center().x).abs(),
        };
        let beside = crate::layout::tree::along_edge(&rects, entry)
            .into_iter()
            .min_by_key(|(_, rect)| off(*rect))
            .map(|(id, _)| Presel {
                target: id,
                side: entry,
            });
        self.move_window_to(window, target, beside);
        self.focus_window(window);
        true
    }

    fn rect_of(&self, workspace: WorkspaceId, window: WindowId) -> Option<Rect> {
        self.tiled_rects(workspace)
            .iter()
            .find(|(id, _)| *id == window)
            .map(|(_, rect)| *rect)
    }
}
