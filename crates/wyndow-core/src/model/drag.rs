//! Re-inserting a tiled window by dragging it with the mouse (T36, P4): where
//! it would go with the cursor where it is, and putting it there.

use super::{Model, ModelEvent, Presel, StateKind, WorkspaceId};
use crate::config::raw::SplitMode;
use crate::geom::{Direction, Point, Rect};
use crate::layout::{Tree, WindowId, strip};

/// Where a dragged window would go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropPlan {
    /// Splitting `target`, on `side` of it.
    Beside {
        target: WindowId,
        side: Direction,
        preview: Rect,
    },
    /// Alone onto an empty workspace.
    Onto {
        workspace: WorkspaceId,
        preview: Rect,
    },
}

impl DropPlan {
    pub fn preview(self) -> Rect {
        match self {
            DropPlan::Beside { preview, .. } | DropPlan::Onto { preview, .. } => preview,
        }
    }
}

impl Model {
    /// The workspace on screen at a point: the scratchpad over its area, else
    /// the monitor's.
    fn workspace_at(&self, point: Point) -> Option<WorkspaceId> {
        let monitor = self.monitor_at(point)?;
        self.shown_scratchpad()
            .filter(|pad| {
                self.workspaces[*pad].monitor == monitor && self.area(*pad).contains(point)
            })
            .or_else(|| self.displayed(monitor))
    }

    /// What dropping the tiled `window` at `cursor` would do. `None` snaps it
    /// back where it was.
    pub fn drop_plan(&self, window: WindowId, cursor: Point) -> Option<DropPlan> {
        let entry = self.windows.get(window)?;
        if entry.state.kind() != StateKind::Tiling || self.paused {
            return None;
        }
        let workspace = self.workspace_at(cursor)?;
        self.drop_plan_on(window, workspace, cursor)
    }

    /// [`Model::drop_plan`] on a workspace that need not be on screen.
    pub(super) fn drop_plan_on(
        &self,
        window: WindowId,
        workspace: WorkspaceId,
        cursor: Point,
    ) -> Option<DropPlan> {
        // Over its own tile, where it came from: back it goes.
        let origin = self.windows[window].workspace;
        let own = self
            .tiled_rects(origin)
            .into_iter()
            .find(|(id, _)| *id == window)
            .map(|(_, rect)| rect);
        if workspace == origin && own.is_some_and(|rect| rect.contains(cursor)) {
            return None;
        }
        self.insertion(window, workspace, cursor)
    }

    /// Where the tiled `window` would be inserted with the cursor there,
    /// wherever it is now.
    pub(super) fn insertion(
        &self,
        window: WindowId,
        workspace: WorkspaceId,
        cursor: Point,
    ) -> Option<DropPlan> {
        let origin = self.windows[window].workspace;
        // The layout as it is without the window, which is where it goes.
        let mut tiling = self.workspaces[workspace].tiling.clone();
        if workspace == origin {
            tiling.remove(window);
        }
        let area = self.area(workspace);
        let gaps = self.gaps(self.workspaces[workspace].monitor);
        let target = tiling
            .compute(area, &gaps)
            .into_iter()
            .find(|(_, rect)| rect.contains(cursor));
        let Some((target, rect)) = target else {
            let empty = self.workspaces[workspace].windows.is_empty();
            return (empty && workspace != origin).then(|| DropPlan::Onto {
                workspace,
                preview: gaps.inside(area),
            });
        };
        let side = if tiling.strip().is_some() {
            // A strip takes a column on one side or the other.
            if cursor.x < rect.center().x {
                Direction::Left
            } else {
                Direction::Right
            }
        } else {
            let mode = match self.config.layout.split {
                SplitMode::Longest => SplitMode::Dwindle,
                mode => mode,
            };
            Tree::side_for(rect, mode, Some(cursor))
        };
        let ratio = self.config.layout.default_split_ratio;
        let width = self.workspaces[workspace].column_width;
        if !tiling.insert_beside(target, window, side, ratio, width) {
            return None;
        }
        let preview = tiling
            .compute(area, &gaps)
            .into_iter()
            .find(|(id, _)| *id == window)
            .map(|(_, rect)| strip::clamped(rect, area))?;
        Some(DropPlan::Beside {
            target,
            side,
            preview,
        })
    }

    /// The tiled `window` was let go at `cursor`: re-inserts it there, or puts
    /// it back where it was.
    pub fn dropped(&mut self, window: WindowId, cursor: Point) {
        let Some(plan) = self.drop_plan(window, cursor) else {
            let Some(entry) = self.windows.get_mut(window) else {
                return;
            };
            entry.applied = None;
            let workspace = entry.workspace;
            self.events.push(ModelEvent::LayoutChanged(workspace));
            return;
        };
        let origin = self.windows[window].workspace;
        match plan {
            DropPlan::Beside { target, side, .. } => {
                let workspace = self.windows[target].workspace;
                self.move_window_to(window, workspace, Some(Presel { target, side }));
            }
            DropPlan::Onto { workspace, .. } => self.move_window_to(window, workspace, None),
        }
        self.focus_window(window);
        if self.windows[window].workspace != origin {
            self.events
                .push(ModelEvent::WorkspaceUpdated(self.windows[window].workspace));
            self.destroy_empty_workspaces();
        }
    }
}
