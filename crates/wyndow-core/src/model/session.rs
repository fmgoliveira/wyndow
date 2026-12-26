//! Workspaces as an earlier run left them (T42).

use smallvec::SmallVec;

use super::{Hwnd, Model, MonitorId, StateKind, Workspace, WorkspaceId};
use crate::config::raw::WorkspaceLayout;
use crate::session::{SavedWorkspace, Session, hash, scratchpad_hash, workspace_hash};

impl Model {
    /// Puts workspaces back on their monitors, with their layouts, and shows
    /// and focuses those that were. Call before any window is managed. True if
    /// the focused workspace came from `saved`.
    pub fn restore_workspaces(&mut self, saved: &Session) -> bool {
        let mut shown: SmallVec<[(bool, WorkspaceId); 4]> = SmallVec::new();
        let mut focused = None;
        for record in &saved.workspaces {
            let layout = if record.scroll {
                WorkspaceLayout::Scroll
            } else {
                WorkspaceLayout::Tree
            };
            if record.scratchpad {
                let name = self
                    .config
                    .scratchpads
                    .iter()
                    .find(|pad| scratchpad_hash(&pad.name) == record.name)
                    .map(|pad| pad.name.clone());
                if let Some(id) = name.and_then(|name| self.ensure_scratchpad(&name))
                    && record.toggled
                {
                    self.set_layout(id, layout);
                }
                continue;
            }
            let Some((id, same_monitor)) = self.put_back(record) else {
                continue;
            };
            if record.toggled {
                self.set_layout(id, layout);
            }
            if record.displayed {
                shown.push((same_monitor, id));
            }
            if record.focused {
                focused = Some(id);
            }
        }
        // What was on a monitor that is gone must not cover what was on the one
        // it lands on: those on their own monitor are shown last.
        shown.sort_by_key(|(same_monitor, _)| *same_monitor);
        for (_, id) in shown {
            self.display(id);
        }
        for monitor in self.monitor_order.clone() {
            if self.monitors[monitor].workspaces.is_empty() {
                self.populate_monitor(monitor);
            }
        }
        if let Some(id) = focused {
            self.display(id);
            self.focused_workspace = id;
        } else if let Some(id) = self
            .workspaces
            .get(self.focused_workspace)
            .and_then(|workspace| self.displayed(workspace.monitor))
        {
            self.focused_workspace = id;
        } else if let Some(id) = self
            .primary_monitor()
            .and_then(|monitor| self.displayed(monitor))
        {
            self.focused_workspace = id;
        }
        self.events.clear();
        focused.is_some()
    }

    /// The layout the config gives a workspace; a tree for one it does not name.
    pub(crate) fn configured_layout(&self, workspace: &Workspace) -> WorkspaceLayout {
        self.config
            .workspaces
            .iter()
            .find(|config| !workspace.scratchpad && *config.name == *workspace.name)
            .map_or(WorkspaceLayout::Tree, |config| config.layout)
    }

    /// Activates a recorded workspace on its monitor, else on its bound one,
    /// else on the primary. The second value is whether it is its own.
    fn put_back(&mut self, record: &SavedWorkspace) -> Option<(WorkspaceId, bool)> {
        let index = self
            .config
            .workspaces
            .iter()
            .position(|config| workspace_hash(&config.name) == record.name)?;
        let own: Option<MonitorId> = self
            .monitor_order
            .iter()
            .copied()
            .find(|id| hash(self.monitors[*id].key()) == record.monitor)
            // A record of 1.0 names it by device.
            .or_else(|| {
                self.monitor_order
                    .iter()
                    .copied()
                    .find(|id| hash(&self.monitors[*id].device) == record.monitor)
            });
        let monitor = own
            .or_else(|| self.bound_monitor(index))
            .or_else(|| self.primary_monitor())?;
        let active = self.workspace_by_name(&self.config.workspaces[index].name);
        let id = match active {
            Some(id) => {
                let from = self.workspaces[id].monitor;
                if from != monitor {
                    self.monitors[from].workspaces.retain(|w| *w != id);
                    self.monitors[monitor].workspaces.push(id);
                    self.workspaces[id].monitor = monitor;
                }
                id
            }
            None => self.activate(index, monitor),
        };
        Some((id, own.is_some()))
    }

    /// The active workspace or scratchpad a recorded window goes to. None for
    /// one the config no longer has.
    pub fn restored_workspace(&self, name: u64) -> Option<WorkspaceId> {
        self.workspaces
            .iter()
            .find(|(_, ws)| {
                if ws.scratchpad {
                    scratchpad_hash(&ws.name) == name
                } else {
                    workspace_hash(&ws.name) == name
                        && self.config.workspaces.iter().any(|c| *c.name == *ws.name)
                }
            })
            .map(|(id, _)| id)
    }

    /// Sets each workspace's focus order from the z-order, top first, with
    /// minimized windows last.
    pub fn order_focus(&mut self, top_first: &[Hwnd]) {
        let windows = &self.windows;
        for workspace in self.workspaces.values_mut() {
            workspace.windows.sort_by_key(|id| {
                let window = &windows[*id];
                (
                    window.state.kind() == StateKind::Minimized,
                    top_first.iter().position(|hwnd| *hwnd == window.hwnd),
                )
            });
        }
    }

    /// Drops what was activated for windows that did not come back.
    pub fn finish_restore(&mut self) {
        self.destroy_empty_workspaces();
    }
}
