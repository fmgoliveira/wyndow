//! The workspace overview of a monitor as something to act on (T48): what is
//! where in it, going there by a click, and moving windows by dragging them.

use super::{
    Hwnd, Model, ModelEvent, MonitorId, Placement, Presel, StateKind, WindowState, WorkspaceId,
};
use crate::command::WorkspaceTarget;
use crate::geom::{Point, Rect};
use crate::layout::WindowId;
use crate::model::DropPlan;
use crate::preview::{Arranged, Hit, arrange, card};

/// The overview as laid out.
#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    /// Its workspaces, top to bottom.
    pub workspaces: Vec<WorkspaceId>,
    /// Each one's windows where its screen would have them, bottom first.
    pub rows: Vec<Vec<(Hwnd, Rect)>>,
    pub arranged: Arranged,
    /// How far a card reaches beyond its screen.
    pub margin: i32,
}

/// What a dragged window would do over one part of the overview. All rects are
/// relative to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Zone {
    pub hit: Rect,
    /// The card to highlight.
    pub card: Option<Rect>,
    /// Where the window would land.
    pub preview: Option<Rect>,
}

/// The four quarters of a rect, each with its centre: which side of a tile a
/// drop splits is decided by the halves the cursor is in.
fn quarters(rect: Rect) -> [Rect; 4] {
    let (w, h) = (rect.w / 2, rect.h / 2);
    let (x, y) = (rect.x + w, rect.y + h);
    [
        Rect::new(rect.x, rect.y, w, h),
        Rect::new(x, rect.y, rect.w - w, h),
        Rect::new(rect.x, y, w, rect.h - h),
        Rect::new(x, y, rect.w - w, rect.h - h),
    ]
}

impl Model {
    /// A workspace's windows where its screen would have them: the tiled ones
    /// first, then those over them.
    fn overview_row(&self, workspace: WorkspaceId) -> Vec<(Hwnd, Rect)> {
        let ws = &self.workspaces[workspace];
        let monitor = &self.monitors[ws.monitor];
        let mut all: Vec<_> = self
            .tiled_rects(workspace)
            .iter()
            .map(|&(id, rect)| (self.windows[id].hwnd, rect))
            .collect();
        // Most recently focused is first, and is drawn last.
        for &id in ws.windows.iter().rev() {
            let window = &self.windows[id];
            let rect = match window.state {
                _ if self.is_pending(id) => continue,
                WindowState::Floating { .. } => match self.applied(id) {
                    Some(Placement::Rect(rect)) => rect,
                    _ => continue,
                },
                WindowState::Fullscreen { .. } => monitor.work_area,
                _ => continue,
            };
            all.push((window.hwnd, rect));
        }
        all
    }

    /// The overview of a monitor's workspaces. `height`, `gap` and `margin`
    /// are those of [`arrange`] and [`card`].
    pub fn overview_board(
        &self,
        monitor: MonitorId,
        height: f32,
        gap: i32,
        margin: i32,
    ) -> Option<Board> {
        let area = self.monitors.get(monitor)?.work_area;
        let workspaces: Vec<WorkspaceId> = self
            .sorted_workspaces()
            .into_iter()
            .filter(|id| self.workspaces[*id].monitor == monitor)
            .collect();
        let rows: Vec<_> = workspaces.iter().map(|&id| self.overview_row(id)).collect();
        let arranged = arrange(area, &rows, height, gap);
        Some(Board {
            workspaces,
            rows,
            arranged,
            margin,
        })
    }

    /// A click at `point` of the overview: the workspace or window there gets
    /// the focus.
    pub fn overview_click(&mut self, board: &Board, point: Point) {
        match board.arranged.hit(point, board.margin) {
            Hit::Window { window, .. } => {
                if let Some(id) = self.window_by_hwnd(window) {
                    self.focus_window(id);
                }
            }
            Hit::Workspace(row) => {
                let id = board.workspaces[row];
                if id != self.focused_workspace
                    && let Some(ws) = self.workspaces.get(id)
                {
                    let target = WorkspaceTarget::Name(ws.name.to_string());
                    self.focus_workspace(&target);
                }
            }
            Hit::Backdrop => {}
        }
    }

    /// The window at `point` of the overview, if it can be dragged.
    pub fn overview_drag(&self, board: &Board, point: Point) -> Option<WindowId> {
        let Hit::Window { window, .. } = board.arranged.hit(point, board.margin) else {
            return None;
        };
        self.window_by_hwnd(window).filter(|_| !self.paused)
    }

    /// What dragging `window` would do over each part of the overview. The
    /// first zone holding the cursor counts.
    pub fn overview_zones(&self, board: &Board, window: WindowId) -> Vec<Zone> {
        let mut zones = Vec::new();
        let Some(entry) = self.windows.get(window) else {
            return zones;
        };
        let origin = entry.workspace;
        let tiled = entry.state.kind() == StateKind::Tiling;
        let arranged = &board.arranged;
        for (row, &workspace) in board.workspaces.iter().enumerate() {
            let Some(ws) = self.workspaces.get(workspace) else {
                continue;
            };
            let own = workspace == origin;
            let around = card(arranged.screens[row], board.margin);
            let highlight = (!own).then_some(around);
            if tiled {
                let mut tiling = ws.tiling.clone();
                if own {
                    // Over its own tile it stays where it is.
                    if let Some((_, rect)) = self
                        .tiled_rects(origin)
                        .into_iter()
                        .find(|(id, _)| *id == window)
                    {
                        zones.push(Zone {
                            hit: arranged.to_overlay(row, rect),
                            card: None,
                            preview: None,
                        });
                    }
                    tiling.remove(window);
                }
                for (_, rect) in tiling.compute(self.area(workspace), &self.gaps(ws.monitor)) {
                    for quarter in quarters(rect) {
                        let preview = self
                            .insertion(window, workspace, quarter.center())
                            .map(|plan| arranged.to_overlay(row, plan.preview()));
                        zones.push(Zone {
                            hit: arranged.to_overlay(row, quarter),
                            card: preview.map(|_| around).or(highlight),
                            preview,
                        });
                    }
                }
            }
            let empty = tiled && !own && self.own_windows(workspace).next().is_none();
            zones.push(Zone {
                hit: around,
                card: highlight,
                preview: empty.then(|| {
                    let inside = self.gaps(ws.monitor).inside(self.area(workspace));
                    arranged.to_overlay(row, inside)
                }),
            });
        }
        zones
    }

    /// `window`, dragged, was let go at `point` of the overview. Outside every
    /// card nothing happens. The displayed workspaces stay as they are.
    pub fn overview_drop(&mut self, board: &Board, window: WindowId, point: Point) {
        let (Hit::Workspace(row) | Hit::Window { row, .. }) =
            board.arranged.hit(point, board.margin)
        else {
            return;
        };
        let workspace = board.workspaces[row];
        let Some(entry) = self.windows.get(window) else {
            return;
        };
        if self.paused || !self.workspaces.contains_key(workspace) {
            return;
        }
        let origin = entry.workspace;
        let cursor = board.arranged.to_screen(row, point);
        let focused = self.focused_window() == Some(window);
        // As `move --workspace`, which ends stickiness.
        if workspace != origin {
            self.windows[window].sticky = false;
        }
        match self.drop_plan_on(window, workspace, cursor) {
            Some(DropPlan::Beside { target, side, .. }) => {
                self.move_window_to(window, workspace, Some(Presel { target, side }));
            }
            _ if workspace != origin => self.move_window_to(window, workspace, None),
            _ => return,
        }
        if workspace == origin {
            // Rearranged: it keeps the focus it had.
            if focused {
                self.focus_window(window);
            }
            return;
        }
        // As `move --workspace`.
        self.events.push(ModelEvent::WorkspaceUpdated(workspace));
        self.focus_requested = true;
        self.events.push(ModelEvent::FocusChanged);
        self.destroy_empty_workspaces();
    }
}
