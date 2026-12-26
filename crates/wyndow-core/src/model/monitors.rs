//! Monitors appearing, going and changing size (T18). A workspace whose monitor
//! goes away moves to the primary one and remembers where it belongs.

use std::sync::Arc;

use smallvec::SmallVec;

use super::{Model, ModelEvent, Monitor, MonitorId, MonitorInfo, WorkspaceId};
use crate::config::MonitorRef;

type Matches<'a> = SmallVec<[(Option<MonitorId>, &'a MonitorInfo); 4]>;

/// A monitor that went, as it was: a dock or a wake from sleep often drops
/// monitors and adds them again within a second, and all must be as before.
#[derive(Clone)]
pub(super) struct Away {
    key: String,
    shown: Arc<str>,
    /// What got the focus instead, if the monitor had it.
    stand_in: Option<WorkspaceId>,
}

impl Model {
    /// Which monitor each of `infos` already is: by device path, then by device
    /// name where a path is unknown, then by rect.
    fn match_monitors<'a>(&self, infos: &'a [MonitorInfo]) -> Matches<'a> {
        let mut matches: Matches<'a> = infos
            .iter()
            .map(|info| {
                let found = self.monitor_order.iter().copied().find(|id| {
                    let monitor = &self.monitors[*id];
                    if info.id.is_empty() || monitor.id.is_empty() {
                        monitor.device == info.device
                    } else {
                        monitor.id == info.id
                    }
                });
                (found, info)
            })
            .collect();
        for index in 0..matches.len() {
            if matches[index].0.is_some() {
                continue;
            }
            let rect = matches[index].1.rect;
            let found = self.monitor_order.iter().copied().find(|id| {
                self.monitors[*id].rect == rect && !matches.iter().any(|(m, _)| *m == Some(*id))
            });
            matches[index].0 = found;
        }
        matches
    }

    /// Whether `infos` are the monitors the model has, whatever their sizes.
    pub fn has_monitors(&self, infos: &[MonitorInfo]) -> bool {
        infos.len() == self.monitors.len()
            && self
                .match_monitors(infos)
                .iter()
                .all(|(id, _)| id.is_some())
    }

    /// Takes the monitors as they are now. True if anything differs. No
    /// monitors at all (as while sleeping) changes nothing.
    pub fn update_monitors(&mut self, infos: &[MonitorInfo]) -> bool {
        if infos.is_empty() {
            return false;
        }
        let matches = self.match_monitors(infos);
        let removed: SmallVec<[MonitorId; 4]> = self
            .monitor_order
            .iter()
            .copied()
            .filter(|id| !matches.iter().any(|(m, _)| *m == Some(*id)))
            .collect();
        let differs = |id: MonitorId, info: &MonitorInfo| {
            let monitor = &self.monitors[id];
            monitor.device != info.device
                || monitor.rect != info.rect
                || monitor.work_area != info.work_area
                || monitor.dpi != info.dpi
                || monitor.primary != info.primary
                || (!info.id.is_empty()
                    && (monitor.id != info.id
                        || monitor.name != info.name
                        || monitor.internal != info.internal))
        };
        let added = matches.iter().any(|(id, _)| id.is_none());
        let unchanged = removed.is_empty()
            && !added
            && !matches
                .iter()
                .any(|(id, info)| id.is_some_and(|id| differs(id, info)));
        if unchanged {
            return false;
        }

        let sticky = self.sticky_monitors();
        let focused = self.underlying(self.focused_workspace);

        // Windows whose monitor changes under them.
        let before: SmallVec<[(WorkspaceId, MonitorId, u32); 16]> = self
            .workspaces
            .iter()
            .map(|(id, ws)| (id, ws.monitor, self.monitors[ws.monitor].dpi))
            .collect();

        // Monitors that were not there, and whether any that were are gone. One
        // found by its place but with another path is both.
        let mut new: SmallVec<[MonitorId; 4]> = SmallVec::new();
        let mut gone = !removed.is_empty();
        for (id, info) in matches {
            match id {
                Some(id) => {
                    let monitor = &mut self.monitors[id];
                    if !info.id.is_empty() && !monitor.id.is_empty() && monitor.id != info.id {
                        new.push(id);
                        gone = true;
                    }
                    let old = monitor.key().to_owned();
                    monitor.device.clone_from(&info.device);
                    if !info.id.is_empty() {
                        monitor.name.clone_from(&info.name);
                        monitor.id.clone_from(&info.id);
                        monitor.internal = info.internal;
                    }
                    monitor.rect = info.rect;
                    monitor.work_area = info.work_area;
                    monitor.dpi = info.dpi;
                    monitor.primary = info.primary;
                    let key = monitor.key();
                    if old != key {
                        for ws in self.workspaces.values_mut() {
                            if ws.home.as_deref() == Some(&old) {
                                ws.home = Some(key.to_owned());
                            }
                        }
                        for away in &mut self.away {
                            if away.key == old {
                                key.clone_into(&mut away.key);
                            }
                        }
                    }
                }
                None => {
                    let id = self.monitors.insert(Monitor {
                        device: info.device.clone(),
                        name: info.name.clone(),
                        id: info.id.clone(),
                        internal: info.internal,
                        rect: info.rect,
                        work_area: info.work_area,
                        dpi: info.dpi,
                        primary: info.primary,
                        workspaces: Vec::new(),
                    });
                    self.monitor_order.push(id);
                    new.push(id);
                }
            }
        }
        // A scratchpad is laid out again where it is next shown.
        self.hide_scratchpad();
        self.monitor_order.retain(|id| !removed.contains(id));
        let monitors = &self.monitors;
        self.monitor_order
            .sort_by_key(|id| (monitors[*id].rect.x, monitors[*id].rect.y));

        // Workspaces whose own monitor went.
        let mut orphans: SmallVec<[WorkspaceId; 16]> = SmallVec::new();
        // The one of those that had the focus.
        let mut had_focus = None;
        if let Some(primary) = self.primary_monitor() {
            for ws in self.workspaces.values_mut() {
                if ws.scratchpad && removed.contains(&ws.monitor) {
                    ws.monitor = primary;
                }
            }
            for lost in removed {
                let Some(monitor) = self.monitors.remove(lost) else {
                    continue;
                };
                if let Some(shown) = monitor.workspaces.first() {
                    let key = monitor.key();
                    self.away.retain(|away| away.key != key);
                    if *shown == focused {
                        had_focus = Some(key.to_owned());
                    }
                    self.away.push(Away {
                        key: key.to_owned(),
                        shown: self.workspaces[*shown].name.clone(),
                        stand_in: None,
                    });
                }
                for &id in &monitor.workspaces {
                    orphans.push(id);
                    let ws = &mut self.workspaces[id];
                    ws.monitor = primary;
                    ws.home.get_or_insert_with(|| monitor.key().to_owned());
                    // Behind what is on screen there.
                    self.monitors[primary].workspaces.push(id);
                }
            }
        }
        for monitor in &new {
            self.bring_home(*monitor);
        }
        if gone || !new.is_empty() {
            self.apply_bindings(!new.is_empty(), &orphans, focused);
        }
        for monitor in &new {
            self.activate_bound(*monitor);
        }
        let mut returned_focus = None;
        if !new.is_empty() {
            for monitor in self.monitor_order.clone() {
                returned_focus = self.show_again(monitor).or(returned_focus);
            }
        }
        for monitor in self.monitor_order.clone() {
            if self.monitors[monitor].workspaces.is_empty() {
                self.populate_monitor(monitor);
            }
        }

        for (id, monitor, dpi) in before {
            let Some(ws) = self.workspaces.get(id) else {
                continue;
            };
            let now = &self.monitors[ws.monitor];
            let (moved, rescaled) = (ws.monitor != monitor, now.dpi != dpi);
            let area = now.work_area;
            for window in &ws.windows {
                let window = &mut self.windows[*window];
                if rescaled {
                    window.min_size = (0, 0);
                }
                // Keep floating windows on the screen they now belong to.
                if moved || area.overlap(window.floating_rect) == 0 {
                    let size = window.floating_rect;
                    window.floating_rect = area.centered(size.w, size.h);
                }
            }
            if moved {
                self.events.push(ModelEvent::WorkspaceUpdated(id));
            }
        }

        if let Some(id) = returned_focus {
            self.display(id);
            self.focused_workspace = id;
            self.focus_requested = true;
            self.events.push(ModelEvent::FocusChanged);
        } else if !self.is_displayed(self.focused_workspace) {
            let monitor = self
                .workspaces
                .get(self.focused_workspace)
                .map(|ws| ws.monitor);
            if let Some(shown) = monitor.and_then(|monitor| self.displayed(monitor)) {
                self.focused_workspace = shown;
                self.focus_requested = true;
                self.events.push(ModelEvent::FocusChanged);
            }
        }
        if let Some(away) = self
            .away
            .iter_mut()
            .find(|away| Some(&away.key) == had_focus.as_ref())
        {
            away.stand_in = Some(self.focused_workspace);
        }
        self.keep_sticky_on(&sticky);
        self.destroy_empty_workspaces();
        self.redraw();
        true
    }

    pub(super) fn primary_monitor(&self) -> Option<MonitorId> {
        self.monitor_order
            .iter()
            .copied()
            .find(|id| self.monitors[*id].primary)
            .or_else(|| self.monitor_order.first().copied())
    }

    /// Gives a returning monitor its workspaces back, the one most recently on
    /// screen first.
    fn bring_home(&mut self, monitor: MonitorId) {
        let key = self.monitors[monitor].key().to_owned();
        let hosts = self.monitor_order.clone();
        for host in hosts {
            let returning: SmallVec<[WorkspaceId; 16]> = self.monitors[host]
                .workspaces
                .iter()
                .copied()
                .filter(|id| self.workspaces[*id].home.as_deref() == Some(&key))
                .collect();
            self.monitors[host]
                .workspaces
                .retain(|id| !returning.contains(id));
            for id in returning {
                self.workspaces[id].monitor = monitor;
                self.workspaces[id].home = None;
                self.monitors[monitor].workspaces.push(id);
            }
        }
    }

    /// Moves open workspaces to the monitors they are bound to (D60). When a
    /// monitor connected, all of them go. When one only went, those that lost
    /// theirs go, and those a name, `id:`, `internal` or `primary` points
    /// elsewhere: a number that just counts differently now moves nothing.
    fn apply_bindings(&mut self, connected: bool, orphans: &[WorkspaceId], focused: WorkspaceId) {
        let open: SmallVec<[WorkspaceId; 16]> = self
            .monitor_order
            .iter()
            .flat_map(|id| self.monitors[*id].workspaces.iter().copied())
            .collect();
        for id in open {
            let workspace = &self.workspaces[id];
            let Some(index) = self
                .config
                .workspaces
                .iter()
                .position(|config| *config.name == *workspace.name)
            else {
                continue;
            };
            let Some((wanted, target)) = self.binding(index) else {
                continue;
            };
            let from = workspace.monitor;
            let counted = matches!(wanted, MonitorRef::Position(_));
            let orphan = orphans.contains(&id);
            if from == target || !(connected || orphan || !counted) {
                continue;
            }
            // In front if the user is on it, or if what is there is idle; else
            // behind what is on screen.
            let idle = self.displayed(target).is_none_or(|shown| {
                let shown = &self.workspaces[shown];
                shown.windows.is_empty() && !shown.keep_alive
            });
            let at = if idle || (id == focused && !orphan) {
                0
            } else {
                self.monitors[target].workspaces.len()
            };
            self.monitors[from].workspaces.retain(|w| *w != id);
            self.monitors[target].workspaces.insert(at, id);
            self.workspaces[id].monitor = target;
        }
    }

    /// Puts what a returned monitor was showing back on it, opening it again if
    /// it closed for being empty. The workspace to focus, if it had the focus
    /// and nothing else was focused since.
    fn show_again(&mut self, monitor: MonitorId) -> Option<WorkspaceId> {
        let key = self.monitors[monitor].key();
        let at = self.away.iter().position(|away| away.key == key)?;
        let away = &self.away[at];
        let id = match self.workspace_by_name(&away.shown) {
            Some(id) => id,
            None => {
                let index = self
                    .config
                    .workspaces
                    .iter()
                    .position(|config| *config.name == *away.shown)?;
                self.activate(index, monitor)
            }
        };
        // Not back yet: monitors still to come may bring it.
        if self.workspaces[id].monitor != monitor {
            return None;
        }
        let returns_focus = self.away.swap_remove(at).stand_in == Some(self.focused_workspace);
        let list = &mut self.monitors[monitor].workspaces;
        let at = list.iter().position(|w| *w == id)?;
        // Not over the workspace the user is on, if that came here meanwhile.
        let front = usize::from(!returns_focus && list[0] == self.focused_workspace);
        if at >= front {
            list[front..=at].rotate_right(1);
        }
        returns_focus.then_some(id)
    }

    pub(super) fn forget_stand_ins(&mut self) {
        for away in &mut self.away {
            away.stand_in = None;
        }
    }
}
