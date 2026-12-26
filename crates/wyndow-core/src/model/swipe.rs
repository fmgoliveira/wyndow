//! Which workspace a swipe leads to, and the switch when it goes through (T52).

use super::{Model, ModelEvent, MonitorId, WorkspaceId};
use crate::geom::Rect;
use crate::layout::strip::{self, Visibility};
use crate::layout::{Tiling, WindowId};

/// A scrolling workspace as a swipe along it finds it.
#[derive(Debug)]
pub struct Scrolled {
    pub workspace: WorkspaceId,
    /// How far the viewport is into the strip.
    pub offset: i32,
    /// How far it may be taken without giving: at least where it is.
    pub range: (i32, i32),
    /// The tiled windows' logical rects, and whether each is wholly in view.
    pub windows: Vec<(WindowId, Rect, bool)>,
}

/// Where a swipe along a strip ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Landing {
    pub window: WindowId,
    pub offset: i32,
}

impl Model {
    /// The workspace after (`forward`) or before the one `monitor` shows, by
    /// config index: config order without wrapping round, skipping workspaces
    /// open on or bound to another monitor (D63). `None` at the ends.
    pub fn swipe_neighbour(&self, monitor: MonitorId, forward: bool) -> Option<usize> {
        let shown = self.displayed(monitor)?;
        let at = self.workspaces.get(shown)?.order;
        let fits = |index: &usize| {
            let name = &self.config.workspaces[*index].name;
            let home = match self.workspace_by_name(name) {
                Some(id) => Some(self.workspaces[id].monitor),
                None => self.bound_monitor(*index),
            };
            home.is_none_or(|home| home == monitor)
        };
        let count = self.config.workspaces.len();
        if forward {
            (at + 1..count).find(fits)
        } else {
            (0..at.min(count)).rev().find(fits)
        }
    }

    /// The strip of the workspace `monitor` shows; `None` if it does not
    /// scroll or has nothing tiled.
    pub fn swipe_strip(&self, monitor: MonitorId) -> Option<Scrolled> {
        let workspace = self.displayed(monitor)?;
        let ws = &self.workspaces[workspace];
        let strip = ws.tiling.strip()?;
        let area = self.monitors[monitor].work_area;
        let gaps = self.gaps(monitor);
        let offset = strip.offset();
        let range = strip
            .landings(ws.center_focused, area, &gaps)
            .iter()
            .fold((offset, offset), |(low, high), &(_, at)| {
                (low.min(at), high.max(at))
            });
        let windows: Vec<_> = self
            .tiled_rects(workspace)
            .into_iter()
            .map(|(id, rect)| {
                let seen = strip::visibility(rect, area) == Visibility::Full;
                (id, rect, seen)
            })
            .collect();
        (!windows.is_empty()).then_some(Scrolled {
            workspace,
            offset,
            range,
            windows,
        })
    }

    /// Where a swipe that began at `start` and was let go at `released` lands:
    /// on the nearest place a column can be left, or when `flicked`, on the
    /// next one that way. `None` if nothing is to change.
    pub fn swipe_landing(
        &self,
        workspace: WorkspaceId,
        start: i32,
        released: i32,
        flicked: Option<i32>,
    ) -> Option<Landing> {
        let ws = self.workspaces.get(workspace)?;
        let strip = ws.tiling.strip()?;
        let area = self.monitors[ws.monitor].work_area;
        let landings = strip.landings(ws.center_focused, area, &self.gaps(ws.monitor));
        let towards = flicked.unwrap_or(released - start).signum();
        let beyond = |at: i32| flicked.is_none() || (at - released).signum() == towards;
        let any_beyond = landings.iter().any(|&(_, at)| beyond(at));
        // Two columns may share a place: the one the swipe was heading for.
        let (column, offset) = landings
            .into_iter()
            .filter(|&(_, at)| !any_beyond || beyond(at))
            .min_by_key(|&(column, at)| {
                let order = column as i64 * i64::from(towards);
                ((at - released).abs(), -order)
            })?;
        let mut of_column = ws
            .windows
            .iter()
            .copied()
            .filter(|id| strip.column_of(*id) == Some(column));
        let window = of_column.next()?;
        // Where it was, with the focus still in sight: as if not swiped.
        let focus_kept = self.focused_window().is_some_and(|focused| {
            let area_of = self.tiled_rects(workspace);
            area_of.iter().any(|(id, rect)| {
                *id == focused && strip::visibility(*rect, area) == Visibility::Full
            })
        });
        (offset != start || !focus_kept).then_some(Landing { window, offset })
    }

    /// Scrolls the landing's strip there and focuses its column.
    pub fn swipe_scroll_to(&mut self, landing: Landing) {
        let Some(workspace) = self.windows.get(landing.window).map(|w| w.workspace) else {
            return;
        };
        let Tiling::Strip(strip) = &mut self.workspaces[workspace].tiling else {
            return;
        };
        strip.set_offset(landing.offset);
        self.events.push(ModelEvent::LayoutChanged(workspace));
        self.focus_window(landing.window);
    }

    /// Shows the workspace at `index` of the config on `monitor` and focuses
    /// it, as `focus --workspace` would.
    pub fn swipe_to(&mut self, monitor: MonitorId, index: usize) {
        let Some(name) = self.config.workspaces.get(index).map(|ws| ws.name.clone()) else {
            return;
        };
        let target: WorkspaceId = match self.workspace_by_name(&name) {
            Some(id) => id,
            None => self.activate(index, monitor),
        };
        self.switch_to(target);
        self.focus_requested = true;
        self.events.push(ModelEvent::FocusChanged);
    }
}

#[cfg(test)]
#[path = "swipe_tests.rs"]
mod tests;
