//! Which workspace a swipe leads to, and the switch when it goes through (T52).

use super::{Model, ModelEvent, MonitorId, WorkspaceId};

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
