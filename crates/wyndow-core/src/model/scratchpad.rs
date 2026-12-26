//! Scratchpads (T33, D15): hidden workspaces that are shown over a monitor, one
//! at a time, and are not among the numbered ones.

use std::sync::Arc;

use smallvec::SmallVec;

use super::{Model, ModelEvent, MonitorId, Workspace, WorkspaceId};
use crate::config::Scratchpad;
use crate::config::raw::WorkspaceLayout;
use crate::geom::Rect;
use crate::layout::{Tiling, WindowId};

impl Model {
    pub fn is_scratchpad(&self, workspace: WorkspaceId) -> bool {
        self.workspaces
            .get(workspace)
            .is_some_and(|ws| ws.scratchpad)
    }

    /// The scratchpad on screen.
    pub fn shown_scratchpad(&self) -> Option<WorkspaceId> {
        self.scratchpad
    }

    fn scratchpad_by_name(&self, name: &str) -> Option<WorkspaceId> {
        self.workspaces
            .iter()
            .find(|(_, ws)| ws.scratchpad && *ws.name == *name)
            .map(|(id, _)| id)
    }

    /// What the config says of a scratchpad's workspace.
    pub fn scratchpad_config(&self, workspace: WorkspaceId) -> Option<&Scratchpad> {
        let ws = self.workspaces.get(workspace).filter(|ws| ws.scratchpad)?;
        self.config
            .scratchpads
            .iter()
            .find(|pad| *pad.name == *ws.name)
    }

    /// Remembers the workspace being left, unless it is a scratchpad.
    pub(super) fn remember(&mut self, left: WorkspaceId) {
        if let Some(ws) = self.workspaces.get(left)
            && !ws.scratchpad
        {
            self.recent_workspace = Some(ws.name.clone());
        }
    }

    /// The numbered workspace behind `workspace`: itself, unless it is a
    /// scratchpad shown over one.
    pub fn underlying(&self, workspace: WorkspaceId) -> WorkspaceId {
        if !self.is_scratchpad(workspace) {
            return workspace;
        }
        let monitor = self.workspaces[workspace].monitor;
        self.displayed(monitor).unwrap_or(workspace)
    }

    /// The part of the screen a workspace's windows are laid out in.
    pub fn area(&self, workspace: WorkspaceId) -> Rect {
        let work = self.monitors[self.workspaces[workspace].monitor].work_area;
        let Some(pad) = self.scratchpad_config(workspace) else {
            return work;
        };
        let [width, height] = pad.size;
        let w = width.to_px(work.w, 1.0).clamp(1, work.w.max(1));
        let h = height.to_px(work.h, 1.0).clamp(1, work.h.max(1));
        work.centered(w, h)
    }

    /// The workspace of the scratchpad `name`, created on first use. `None` if
    /// the config has no such scratchpad.
    pub(super) fn ensure_scratchpad(&mut self, name: &str) -> Option<WorkspaceId> {
        if let Some(id) = self.scratchpad_by_name(name) {
            return Some(id);
        }
        if !self.config.scratchpads.iter().any(|pad| pad.name == name) {
            return None;
        }
        let monitor = self.workspaces[self.focused_workspace].monitor;
        Some(self.workspaces.insert(Workspace {
            name: Arc::from(name),
            display_name: None,
            monitor,
            home: None,
            tiling: Tiling::new(WorkspaceLayout::Tree),
            column_width: self.default_column_width(),
            center_focused: Default::default(),
            expand_lone_window: true,
            windows: Vec::new(),
            order: usize::MAX,
            keep_alive: true,
            scratchpad: true,
        }))
    }

    /// `toggle-scratchpad`. False if the config has no scratchpad `name`.
    pub fn toggle_scratchpad(&mut self, name: &str) -> bool {
        if !self.config.scratchpads.iter().any(|pad| pad.name == name) {
            return false;
        }
        let existing = self.scratchpad_by_name(name);
        if existing.is_some() && existing == self.scratchpad {
            self.hide_scratchpad();
            return true;
        }
        // An empty one has nothing to show.
        let Some(target) = existing.filter(|id| !self.workspaces[*id].windows.is_empty()) else {
            return true;
        };
        self.show_scratchpad(target);
        self.focus_requested = true;
        self.events.push(ModelEvent::FocusChanged);
        true
    }

    /// Shows a scratchpad over the focused monitor and gives it the focus.
    pub(super) fn show_scratchpad(&mut self, target: WorkspaceId) {
        if self.scratchpad == Some(target) {
            self.focused_workspace = target;
            return;
        }
        if self.scratchpad.is_some() {
            self.hide_scratchpad();
        }
        let monitor = self.workspaces[self.focused_workspace].monitor;
        self.move_scratchpad_to(target, monitor);
        self.scratchpad = Some(target);
        self.focused_workspace = target;
        let name = self.workspaces[target].name.clone();
        self.events.push(ModelEvent::ScratchpadToggled(name, true));
    }

    fn move_scratchpad_to(&mut self, workspace: WorkspaceId, monitor: MonitorId) {
        let from = self.workspaces[workspace].monitor;
        if from == monitor {
            return;
        }
        self.workspaces[workspace].monitor = monitor;
        let rescaled = self
            .monitors
            .get(from)
            .is_none_or(|old| old.dpi != self.monitors[monitor].dpi);
        let area = self.area(workspace);
        for index in 0..self.workspaces[workspace].windows.len() {
            let window = self.workspaces[workspace].windows[index];
            let entry = &mut self.windows[window];
            if rescaled {
                entry.min_size = (0, 0);
            }
            let size = entry.floating_rect;
            entry.floating_rect = area.centered(size.w, size.h);
            entry.applied = None;
        }
    }

    pub(super) fn hide_scratchpad(&mut self) {
        let Some(hidden) = self.scratchpad.take() else {
            return;
        };
        let Some(ws) = self.workspaces.get(hidden) else {
            return;
        };
        let name = ws.name.clone();
        if self.focused_workspace == hidden {
            self.focused_workspace = self.underlying(hidden);
            self.focus_requested = true;
            self.events.push(ModelEvent::FocusChanged);
        }
        self.events.push(ModelEvent::ScratchpadToggled(name, false));
    }

    /// Hides the scratchpad when it has emptied, or when the focus has left one
    /// that hides then.
    pub(super) fn expire_scratchpad(&mut self) {
        let Some(shown) = self.scratchpad else {
            return;
        };
        let empty = self
            .workspaces
            .get(shown)
            .is_none_or(|ws| ws.windows.is_empty());
        let left = self.focused_workspace != shown
            && self
                .scratchpad_config(shown)
                .is_none_or(|pad| pad.hide_on_focus_loss);
        if empty || left {
            self.hide_scratchpad();
        }
    }

    /// `move --scratchpad`: into it, shown or not. False if the config has no
    /// scratchpad `name`.
    pub fn move_to_scratchpad(&mut self, window: WindowId, name: &str) -> bool {
        let Some(target) = self.ensure_scratchpad(name) else {
            return false;
        };
        if self.windows[window].workspace == target {
            return true;
        }
        self.windows[window].sticky = false;
        self.move_window_to(window, target, None);
        self.focus_requested = true;
        self.events.push(ModelEvent::FocusChanged);
        self.destroy_empty_workspaces();
        true
    }

    /// On a reload: the windows of a scratchpad the file no longer has come out
    /// onto the focused monitor's workspace.
    pub(super) fn drop_unconfigured_scratchpads(&mut self) {
        let gone: SmallVec<[WorkspaceId; 4]> = self
            .workspaces
            .iter()
            .filter(|(id, ws)| ws.scratchpad && self.scratchpad_config(*id).is_none())
            .map(|(id, _)| id)
            .collect();
        for id in gone {
            if self.scratchpad == Some(id) {
                self.hide_scratchpad();
            }
            let target = self.underlying(self.focused_workspace);
            let windows = self.workspaces[id].windows.clone();
            for window in windows.into_iter().rev() {
                self.move_window_to(window, target, None);
            }
            self.workspaces.remove(id);
            if self.focused_workspace == id {
                self.focused_workspace = target;
            }
        }
    }
}
