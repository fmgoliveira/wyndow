//! Scrolling workspaces (D7, D8): the strip's insert rule, its viewport, and
//! `toggle-layout` and `scroll`.

use smallvec::SmallVec;

use super::{Model, ModelEvent, Neighbourhood, StateKind, WorkspaceId};
use crate::command::{LayoutKind, ScrollTarget};
use crate::config::Config;
use crate::config::raw::WorkspaceLayout;
use crate::geom::{Direction, Rect};
use crate::layout::strip::{self, Visibility};
use crate::layout::{Rects, Strip, Tiling, Tree, WindowId};

impl Model {
    pub(super) fn default_column_width(&self) -> f32 {
        let per_mille = self.config.theme.scroll_column_width.to_px(1000, 1.0);
        (per_mille as f32 / 1000.0).clamp(strip::MIN_WIDTH, strip::MAX_WIDTH)
    }

    fn work_area(&self, workspace: WorkspaceId) -> Rect {
        self.monitors[self.workspaces[workspace].monitor].work_area
    }

    /// The tiled windows that can be seen, at least in part.
    pub(super) fn visible_rects(&self, workspace: WorkspaceId) -> Rects {
        let mut rects = self.tiled_rects(workspace);
        if self.workspaces[workspace].tiling.strip().is_some() {
            let area = self.work_area(workspace);
            rects.retain(|(_, rect)| strip::visibility(*rect, area) != Visibility::Hidden);
        }
        rects
    }

    /// The windows of a strip cut by the viewport's edge, with their logical
    /// rects (D8). Empty for a tree and for a workspace not on screen.
    pub fn partly_visible(&self, workspace: WorkspaceId) -> SmallVec<[(WindowId, Rect); 4]> {
        if !self.is_displayed(workspace) || self.workspaces[workspace].tiling.strip().is_none() {
            return SmallVec::new();
        }
        let area = self.work_area(workspace);
        self.tiled_rects(workspace)
            .into_iter()
            .filter(|(_, rect)| strip::visibility(*rect, area) == Visibility::Partial)
            .collect()
    }

    /// Inserts a new window into a strip as its own column.
    pub(super) fn tile_in_strip(&mut self, window: WindowId, at: Neighbourhood) {
        let workspace = self.windows[window].workspace;
        let area = self.work_area(workspace);
        let rects = self.visible_rects(workspace);
        let cursor = (at == Neighbourhood::Cursor
            && self.is_displayed(workspace)
            && area.contains(self.cursor))
        .then_some(self.cursor);
        let ws = &mut self.workspaces[workspace];
        let width = ws.column_width;
        let Tiling::Strip(strip) = &mut ws.tiling else {
            return;
        };
        let focused = ws
            .windows
            .iter()
            .copied()
            .find(|id| *id != window && strip.contains(*id));
        let column = strip.insertion(&rects, cursor, focused);
        strip.insert_column(column, window, width);
    }

    /// Scrolls every displayed strip so its focused column can be seen.
    pub(super) fn reveal_focused(&mut self) {
        for index in 0..self.monitor_order.len() {
            let monitor = self.monitor_order[index];
            let Some(workspace) = self.displayed(monitor) else {
                continue;
            };
            let area = self.monitors[monitor].work_area;
            let gaps = self.gaps(monitor);
            let ws = &mut self.workspaces[workspace];
            let mode = ws.center_focused;
            let Tiling::Strip(strip) = &mut ws.tiling else {
                continue;
            };
            let before = strip.offset();
            if let Some(focused) = ws.windows.iter().find(|id| strip.contains(**id)) {
                strip.reveal(*focused, mode, area, &gaps);
            }
            if strip.offset() != before {
                self.events.push(ModelEvent::LayoutChanged(workspace));
            }
        }
    }

    /// The viewports are brought to the focus again on the next commit, as
    /// after the monitors or gaps change.
    pub(super) fn forget_reveals(&mut self) {
        for workspace in self.workspaces.values_mut() {
            if let Some(strip) = workspace.tiling.strip_mut() {
                strip.forget_reveal();
            }
        }
    }

    /// `scroll`. False unless the focused workspace is a strip.
    pub fn scroll(&mut self, target: ScrollTarget) -> bool {
        let workspace = self.focused_workspace;
        let monitor = self.workspaces[workspace].monitor;
        let area = self.monitors[monitor].work_area;
        let gaps = self.gaps(monitor);
        let focused = self.focused_window();
        let ws = &mut self.workspaces[workspace];
        let Tiling::Strip(strip) = &mut ws.tiling else {
            return false;
        };
        // From a floating window, the strip's own most recent one.
        let from = focused
            .filter(|id| strip.contains(*id))
            .or_else(|| ws.windows.iter().copied().find(|id| strip.contains(*id)));
        let Some(from) = from else { return true };
        match target {
            ScrollTarget::ToFocused => {
                strip.forget_reveal();
                self.events.push(ModelEvent::LayoutChanged(workspace));
            }
            ScrollTarget::Direction(direction) => {
                if matches!(direction, Direction::Up | Direction::Down) {
                    return true;
                }
                if let Some(next) = strip.neighbour(from, direction, &ws.windows) {
                    strip.scroll_between(from, next, area, &gaps);
                    self.events.push(ModelEvent::LayoutChanged(workspace));
                    self.focus_window(next);
                }
            }
        }
        true
    }

    /// `toggle-layout`: the named layout, or the other one if it is in use.
    pub fn toggle_layout(&mut self, named: LayoutKind) {
        let workspace = self.focused_workspace;
        let named = match named {
            LayoutKind::Tree => WorkspaceLayout::Tree,
            LayoutKind::Scroll => WorkspaceLayout::Scroll,
        };
        let layout = if self.workspaces[workspace].tiling.kind() != named {
            named
        } else if named == WorkspaceLayout::Tree {
            WorkspaceLayout::Scroll
        } else {
            WorkspaceLayout::Tree
        };
        self.set_layout(workspace, layout);
    }

    pub(super) fn set_layout(&mut self, workspace: WorkspaceId, layout: WorkspaceLayout) {
        if self.workspaces[workspace].tiling.kind() == layout {
            return;
        }
        let converted = match &self.workspaces[workspace].tiling {
            Tiling::Tree(tree) => {
                let ws = &self.workspaces[workspace];
                let rects = tree.compute(self.work_area(workspace), &self.gaps(ws.monitor));
                let mut strip = strip_from(rects, ws.column_width);
                strip.set_expand_lone(ws.expand_lone_window);
                Tiling::Strip(strip)
            }
            Tiling::Strip(strip) => Tiling::Tree(tree_from(strip)),
        };
        self.workspaces[workspace].tiling = converted;
        // Places remembered in the old layout mean nothing in the new one.
        for index in 0..self.workspaces[workspace].windows.len() {
            let window = self.workspaces[workspace].windows[index];
            self.windows[window].position = None;
        }
        if self.presel.is_some_and(|presel| {
            self.windows
                .get(presel.target)
                .is_some_and(|window| window.workspace == workspace)
        }) {
            self.presel = None;
        }
        self.events.push(ModelEvent::LayoutChanged(workspace));
    }

    /// Whether the focused workspace scrolls.
    pub fn is_scrolling(&self) -> bool {
        self.workspaces[self.focused_workspace]
            .tiling
            .strip()
            .is_some()
    }

    /// On a reload: takes the new column settings, and switches the workspaces
    /// whose `layout` the file now says differently than before.
    pub(super) fn apply_layout_config(&mut self, old: &Config) {
        let default_width = self.default_column_width();
        let mut switched: SmallVec<[(WorkspaceId, WorkspaceLayout); 4]> = SmallVec::new();
        for (id, workspace) in &mut self.workspaces {
            let named = |config: &Config| {
                config
                    .workspaces
                    .iter()
                    .position(|w| *w.name == *workspace.name)
            };
            let Some(index) = named(&self.config) else {
                workspace.column_width = default_width;
                continue;
            };
            let new = &self.config.workspaces[index];
            workspace.column_width = new.column_width;
            workspace.center_focused = new.center_focused;
            workspace.expand_lone_window = new.expand_lone_window;
            if let Some(strip) = workspace.tiling.strip_mut() {
                strip.set_expand_lone(new.expand_lone_window);
            }
            if named(old).is_some_and(|at| old.workspaces[at].layout != new.layout) {
                switched.push((id, new.layout));
            }
        }
        for (workspace, layout) in switched {
            self.set_layout(workspace, layout);
        }
    }

    /// Whether a window is tiled in a strip.
    pub fn in_strip(&self, window: WindowId) -> bool {
        self.windows.get(window).is_some_and(|entry| {
            entry.state.kind() == StateKind::Tiling
                && self.workspaces[entry.workspace]
                    .tiling
                    .strip()
                    .is_some_and(|strip| strip.contains(window))
        })
    }
}

/// Tree to strip: the tiles read left to right, then top to bottom. Tiles one
/// above another in the same horizontal span share a column.
fn strip_from(mut rects: Rects, width: f32) -> Strip {
    rects.sort_by_key(|(_, rect)| (rect.x, rect.w, rect.y));
    let mut strip = Strip::new();
    let mut last: Option<(Rect, WindowId)> = None;
    for (window, rect) in rects {
        match last {
            Some((above, head)) if (above.x, above.w) == (rect.x, rect.w) => {
                strip.stack(head, window);
                last = Some((rect, head));
            }
            _ => {
                strip.insert_column(strip.column_count(), window, width);
                last = Some((rect, window));
            }
        }
    }
    strip
}

/// Strip to tree: each column a chain of vertical splits, the columns a chain
/// of horizontal ones, with equal shares.
fn tree_from(strip: &Strip) -> Tree {
    let columns: SmallVec<[SmallVec<[WindowId; 4]>; 8]> = strip.columns().collect();
    let mut tree = Tree::new();
    let count = columns.len();
    let heads: SmallVec<[WindowId; 8]> = columns.iter().map(|column| column[0]).collect();
    for (index, head) in heads.iter().enumerate() {
        if index == 0 {
            tree.insert_root(*head);
        } else {
            let share = 1.0 / (count - index + 1) as f32;
            tree.insert_beside(heads[index - 1], *head, Direction::Right, share);
        }
    }
    for column in &columns {
        for index in 1..column.len() {
            let share = 1.0 / (column.len() - index + 1) as f32;
            tree.insert_beside(column[index - 1], column[index], Direction::Down, share);
        }
    }
    tree
}
