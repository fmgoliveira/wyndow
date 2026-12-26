//! Workspace activation, focus and movement, as GlazeWM does them (D14).

use std::sync::Arc;

use smallvec::SmallVec;

use super::{Effect, Model, ModelEvent, MonitorId, WindowState, Workspace, WorkspaceId};
use crate::command::WorkspaceTarget;
use crate::config::MonitorRef;
use crate::geom::Direction;
use crate::layout::{Tiling, WindowId};

impl Model {
    pub fn workspace_by_name(&self, name: &str) -> Option<WorkspaceId> {
        self.workspaces
            .iter()
            .find(|(_, ws)| !ws.scratchpad && *ws.name == *name)
            .map(|(id, _)| id)
    }

    /// Active workspaces in config order, scratchpads not among them.
    pub fn sorted_workspaces(&self) -> Vec<WorkspaceId> {
        let mut all: Vec<WorkspaceId> = self
            .workspaces
            .iter()
            .filter(|(_, ws)| !ws.scratchpad)
            .map(|(id, _)| id)
            .collect();
        all.sort_by_key(|id| self.workspaces[*id].order);
        all
    }

    /// Creates the workspace `name` (an index into the config) on `monitor`,
    /// without displaying it unless the monitor has nothing else.
    pub(super) fn activate(&mut self, index: usize, monitor: MonitorId) -> WorkspaceId {
        let config = &self.config.workspaces[index];
        let mut tiling = Tiling::new(config.layout);
        if let Some(strip) = tiling.strip_mut() {
            strip.set_expand_lone(config.expand_lone_window);
        }
        let id = self.workspaces.insert(Workspace {
            name: Arc::from(config.name.as_str()),
            display_name: config.display_name.as_deref().map(Arc::from),
            monitor,
            home: None,
            tiling,
            column_width: config.column_width,
            center_focused: config.center_focused,
            expand_lone_window: config.expand_lone_window,
            windows: Vec::new(),
            order: index,
            keep_alive: config.keep_alive,
            scratchpad: false,
        });
        self.monitors[monitor].workspaces.push(id);
        self.events.push(ModelEvent::WorkspaceActivated(id));
        id
    }

    fn find_monitor(&self, wanted: &MonitorRef) -> Option<MonitorId> {
        let mut all = self.monitor_order.iter().copied();
        let monitor = |id: &MonitorId| &self.monitors[*id];
        match wanted {
            MonitorRef::Position(position) => all.nth(*position as usize),
            MonitorRef::Primary => all.find(|id| monitor(id).primary),
            MonitorRef::Internal => all.find(|id| monitor(id).internal),
            MonitorRef::Id(part) => all.find(|id| {
                let path = monitor(id).id.as_bytes();
                path.windows(part.len())
                    .any(|at| at.eq_ignore_ascii_case(part.as_bytes()))
            }),
            MonitorRef::Name { name, nth } => all
                .filter(|id| {
                    let found = monitor(id).name.chars().flat_map(char::to_lowercase);
                    found.eq(name.chars())
                })
                .nth(*nth as usize - 1),
        }
    }

    /// The monitor the workspace at `index` of the config is bound to among
    /// those connected, and the entry of its list that says so (T50).
    pub(super) fn binding(&self, index: usize) -> Option<(&MonitorRef, MonitorId)> {
        if !self.config.general.bind_workspaces {
            return None;
        }
        self.config.workspaces[index]
            .bind_to_monitor
            .iter()
            .find_map(|wanted| Some((wanted, self.find_monitor(wanted)?)))
    }

    pub(super) fn bound_monitor(&self, index: usize) -> Option<MonitorId> {
        self.binding(index).map(|(_, monitor)| monitor)
    }

    fn inactive_configs(&self) -> impl Iterator<Item = (usize, Option<MonitorId>)> {
        self.config
            .workspaces
            .iter()
            .enumerate()
            .filter(|(_, config)| self.workspace_by_name(&config.name).is_none())
            .map(|(index, _)| (index, self.bound_monitor(index)))
    }

    /// The workspace to open on a monitor that has none: one bound to it, else
    /// the first unbound one, else the first one. A binding to a monitor that
    /// is not there counts as none.
    fn config_for_monitor(&self, monitor: MonitorId) -> Option<usize> {
        self.inactive_configs()
            .find(|(_, bound)| *bound == Some(monitor))
            .or_else(|| self.inactive_configs().find(|(_, bound)| bound.is_none()))
            .or_else(|| self.inactive_configs().next())
            .map(|(index, _)| index)
    }

    /// Opens the `keep_alive` workspaces bound to `monitor` that are not open.
    pub(super) fn activate_bound(&mut self, monitor: MonitorId) {
        let bound: SmallVec<[usize; 16]> = self
            .inactive_configs()
            .filter(|(at, bound)| *bound == Some(monitor) && self.config.workspaces[*at].keep_alive)
            .map(|(at, _)| at)
            .collect();
        for config in bound {
            self.activate(config, monitor);
        }
    }

    pub(super) fn populate_monitor(&mut self, monitor: MonitorId) {
        self.activate_bound(monitor);
        if self.monitors[monitor].workspaces.is_empty() {
            match self.config_for_monitor(monitor) {
                Some(config) => {
                    self.activate(config, monitor);
                }
                // More monitors than configured workspaces.
                None => self.activate_unnamed(monitor),
            }
        }
    }

    fn activate_unnamed(&mut self, monitor: MonitorId) {
        let mut number = 1;
        let name = loop {
            let name = number.to_string();
            if self.workspace_by_name(&name).is_none()
                && !self.config.workspaces.iter().any(|w| w.name == name)
            {
                break name;
            }
            number += 1;
        };
        let id = self.workspaces.insert(Workspace {
            name: Arc::from(name),
            display_name: None,
            monitor,
            home: None,
            tiling: Tiling::new(Default::default()),
            column_width: self.default_column_width(),
            center_focused: Default::default(),
            expand_lone_window: true,
            windows: Vec::new(),
            order: usize::MAX,
            keep_alive: false,
            scratchpad: false,
        });
        self.monitors[monitor].workspaces.push(id);
        self.events.push(ModelEvent::WorkspaceActivated(id));
    }

    /// The workspace called `name`, activating it if needed: on its bound
    /// monitor, else on the focused one.
    fn ensure_workspace(&mut self, name: &str) -> Option<WorkspaceId> {
        if let Some(id) = self.workspace_by_name(name) {
            return Some(id);
        }
        let index = self.config.workspaces.iter().position(|w| w.name == name)?;
        let monitor = self
            .bound_monitor(index)
            .unwrap_or(self.workspaces[self.focused_workspace].monitor);
        Some(self.activate(index, monitor))
    }

    /// Resolves a target relative to `origin`. `None` means nothing to do.
    fn resolve_target(
        &mut self,
        origin: WorkspaceId,
        target: &WorkspaceTarget,
        refocus_toggles: bool,
    ) -> Option<WorkspaceId> {
        match target {
            WorkspaceTarget::Name(name) => {
                if *self.workspaces[origin].name == **name {
                    if !(refocus_toggles && self.config.general.toggle_workspace_on_refocus) {
                        return None;
                    }
                    return self.resolve_target(origin, &WorkspaceTarget::Recent, false);
                }
                self.ensure_workspace(name)
            }
            WorkspaceTarget::Recent => {
                let name = self.recent_workspace.clone()?;
                self.ensure_workspace(&name)
            }
            WorkspaceTarget::NextActive | WorkspaceTarget::PrevActive => {
                let active: Vec<WorkspaceId> = self
                    .sorted_workspaces()
                    .into_iter()
                    .filter(|id| {
                        *id == origin
                            || !self.workspaces[*id].windows.is_empty()
                            || self.is_displayed(*id)
                    })
                    .collect();
                let at = active.iter().position(|id| *id == origin)?;
                let step = if *target == WorkspaceTarget::NextActive {
                    1
                } else {
                    active.len() - 1
                };
                Some(active[(at + step) % active.len()])
            }
            WorkspaceTarget::Next | WorkspaceTarget::Prev => {
                let count = self.config.workspaces.len();
                if count == 0 {
                    return None;
                }
                let at = self.workspaces[origin].order.min(count - 1);
                let step = if *target == WorkspaceTarget::Next {
                    1
                } else {
                    count - 1
                };
                let name = self.config.workspaces[(at + step) % count].name.clone();
                self.ensure_workspace(&name)
            }
        }
    }

    /// Puts a workspace on screen on its monitor.
    pub(super) fn display(&mut self, workspace: WorkspaceId) {
        let monitor = self.workspaces[workspace].monitor;
        let list = &mut self.monitors[monitor].workspaces;
        if let Some(at) = list.iter().position(|id| *id == workspace) {
            list[..=at].rotate_right(1);
        }
        self.follow_sticky();
    }

    /// Displays and focuses a workspace.
    pub(super) fn switch_to(&mut self, target: WorkspaceId) {
        if self.is_scratchpad(target) {
            self.show_scratchpad(target);
            return;
        }
        // From a scratchpad, what counts is the workspace behind it.
        let origin = self.underlying(self.focused_workspace);
        if origin != target {
            // Gone elsewhere: a monitor that returns leaves the focus alone.
            self.forget_stand_ins();
        }
        self.display(target);
        self.focused_workspace = target;
        if origin != target {
            let from = self.workspaces.get(origin).map(|ws| ws.name.clone());
            if from.is_some() {
                self.recent_workspace = from;
            }
            self.events.push(ModelEvent::WorkspaceUpdated(target));
            self.note_focus_move(origin, target);
        }
        self.destroy_empty_workspaces();
    }

    pub fn focus_workspace(&mut self, target: &WorkspaceTarget) {
        let origin = self.underlying(self.focused_workspace);
        let behind = origin != self.focused_workspace;
        // Asked for the workspace behind a scratchpad: go back to it.
        let named = matches!(target, WorkspaceTarget::Name(name)
            if *self.workspaces[origin].name == **name);
        let target = if behind && named {
            Some(origin)
        } else {
            self.resolve_target(origin, target, true)
        };
        let Some(target) = target else {
            return;
        };
        self.switch_to(target);
        self.focus_requested = true;
        self.events.push(ModelEvent::FocusChanged);
    }

    /// Removes empty workspaces that are not displayed and not `keep_alive`.
    pub(super) fn destroy_empty_workspaces(&mut self) {
        let empty: Vec<WorkspaceId> = self
            .workspaces
            .iter()
            .filter(|(id, ws)| {
                !ws.keep_alive
                    && !ws.scratchpad
                    && ws.windows.is_empty()
                    && !self.is_displayed(*id)
                    && *id != self.focused_workspace
                    && !self
                        .windows
                        .values()
                        .any(|w| w.workspace == *id && w.state != WindowState::Ignored)
            })
            .map(|(id, _)| id)
            .collect();
        for id in empty {
            if let Some(ws) = self.workspaces.remove(id) {
                self.monitors[ws.monitor].workspaces.retain(|w| *w != id);
                self.events.push(ModelEvent::WorkspaceDeactivated(ws.name));
            }
        }
    }

    /// `move --workspace`: the focus stays where it was.
    pub fn move_to_workspace(&mut self, window: WindowId, target: &WorkspaceTarget) {
        let origin = self.windows[window].workspace;
        // Out of a scratchpad, targets are relative to the workspace behind it.
        let from = self.underlying(origin);
        let named = matches!(target, WorkspaceTarget::Name(name)
            if *self.workspaces[from].name == **name);
        let target = if origin != from && named {
            Some(from)
        } else {
            self.resolve_target(from, target, false)
        };
        let Some(target) = target else {
            return;
        };
        if target == origin {
            return;
        }
        self.windows[window].sticky = false;
        self.move_window_to(window, target, None);
        self.events.push(ModelEvent::WorkspaceUpdated(target));
        self.focus_requested = true;
        self.events.push(ModelEvent::FocusChanged);
        self.destroy_empty_workspaces();
    }

    pub fn monitor_in_direction(
        &self,
        origin: MonitorId,
        direction: Direction,
    ) -> Option<MonitorId> {
        let from = self.monitors[origin].rect;
        self.monitor_order
            .iter()
            .copied()
            .filter(|id| *id != origin)
            .filter_map(|id| {
                let to = self.monitors[id].rect;
                if from.shared_edge(to, direction) == 0 {
                    return None;
                }
                let distance = match direction {
                    Direction::Left => from.x - to.x,
                    Direction::Right => to.x - from.x,
                    Direction::Up => from.y - to.y,
                    Direction::Down => to.y - from.y,
                };
                (distance > 0).then_some((distance, id))
            })
            .min_by_key(|(distance, _)| *distance)
            .map(|(_, id)| id)
    }

    /// `move-workspace --direction`.
    pub fn move_workspace(&mut self, direction: Direction) {
        let workspace = self.underlying(self.focused_workspace);
        let origin = self.workspaces[workspace].monitor;
        let Some(target) = self.monitor_in_direction(origin, direction) else {
            return;
        };
        // Sticky windows stay on their monitors.
        let sticky = self.sticky_monitors();
        self.monitors[origin].workspaces.retain(|w| *w != workspace);
        self.monitors[target].workspaces.insert(0, workspace);
        self.workspaces[workspace].monitor = target;
        if self.monitors[origin].workspaces.is_empty() {
            self.populate_monitor(origin);
        }
        self.keep_sticky_on(&sticky);
        let area = self.monitors[target].work_area;
        let windows = self.workspaces[workspace].windows.clone();
        for id in windows {
            let window = &mut self.windows[id];
            let size = window.floating_rect;
            window.floating_rect = area.centered(size.w, size.h);
            window.applied = None;
        }
        self.destroy_empty_workspaces();
        self.events.push(ModelEvent::WorkspaceUpdated(workspace));
        self.focus_requested = true;
        // The cursor follows the workspace across monitors.
        self.jump_requested = true;
    }

    /// Applies `cursor_jump` when focus goes from one workspace to another.
    pub(super) fn note_focus_move(&mut self, from: WorkspaceId, to: WorkspaceId) {
        let monitor = |id: WorkspaceId| self.workspaces.get(id).map(|ws| ws.monitor);
        if monitor(from) != monitor(to) {
            self.jump_requested = true;
        }
    }

    /// `wm-toggle-pause`.
    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        if self.paused {
            self.abandon_settling();
        } else {
            self.redraw();
        }
        self.events.push(ModelEvent::PausedChanged);
    }

    /// `wm-redraw`: forget what was applied, so everything is applied again.
    pub fn redraw(&mut self) {
        for window in self.windows.values_mut() {
            window.applied = None;
        }
        self.forget_reveals();
        let shown: Vec<Effect> = self
            .windows
            .iter()
            .filter(|(_, w)| {
                w.state != WindowState::Ignored
                    && !w.pending
                    && !w.offscreen
                    && self.is_displayed(w.workspace)
            })
            .map(|(_, w)| Effect::Uncloak(w.hwnd))
            .collect();
        self.actions.extend(shown);
    }
}
