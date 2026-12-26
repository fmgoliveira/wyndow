//! Monitors appearing, going and changing size (T18). A workspace whose monitor
//! goes away moves to the primary one and remembers where it belongs.

use smallvec::SmallVec;

use super::{Model, ModelEvent, Monitor, MonitorId, MonitorInfo, WorkspaceId};

type Matches<'a> = SmallVec<[(Option<MonitorId>, &'a MonitorInfo); 4]>;

impl Model {
    /// Which monitor each of `infos` already is: by device name, then by rect.
    fn match_monitors<'a>(&self, infos: &'a [MonitorInfo]) -> Matches<'a> {
        let mut matches: Matches<'a> = infos
            .iter()
            .map(|info| {
                let found = self
                    .monitor_order
                    .iter()
                    .copied()
                    .find(|id| self.monitors[*id].device == info.device);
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

        // Windows whose monitor changes under them.
        let before: SmallVec<[(WorkspaceId, MonitorId, u32); 16]> = self
            .workspaces
            .iter()
            .map(|(id, ws)| (id, ws.monitor, self.monitors[ws.monitor].dpi))
            .collect();

        let mut new: SmallVec<[MonitorId; 4]> = SmallVec::new();
        for (id, info) in matches {
            match id {
                Some(id) => {
                    let monitor = &mut self.monitors[id];
                    if monitor.device != info.device {
                        for ws in self.workspaces.values_mut() {
                            if ws.home.as_deref() == Some(&monitor.device) {
                                ws.home = Some(info.device.clone());
                            }
                        }
                        monitor.device.clone_from(&info.device);
                    }
                    monitor.rect = info.rect;
                    monitor.work_area = info.work_area;
                    monitor.dpi = info.dpi;
                    monitor.primary = info.primary;
                }
                None => {
                    let id = self.monitors.insert(Monitor {
                        device: info.device.clone(),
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

        if let Some(primary) = self.primary_monitor() {
            for ws in self.workspaces.values_mut() {
                if ws.scratchpad && removed.contains(&ws.monitor) {
                    ws.monitor = primary;
                }
            }
            for gone in removed {
                let Some(monitor) = self.monitors.remove(gone) else {
                    continue;
                };
                for id in monitor.workspaces {
                    let ws = &mut self.workspaces[id];
                    ws.monitor = primary;
                    ws.home.get_or_insert_with(|| monitor.device.clone());
                    // Behind what is on screen there.
                    self.monitors[primary].workspaces.push(id);
                }
            }
        }
        for monitor in new {
            self.bring_home(monitor);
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

        if !self.is_displayed(self.focused_workspace) {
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
        let device = self.monitors[monitor].device.clone();
        let hosts = self.monitor_order.clone();
        for host in hosts {
            let returning: SmallVec<[WorkspaceId; 16]> = self.monitors[host]
                .workspaces
                .iter()
                .copied()
                .filter(|id| self.workspaces[*id].home.as_deref() == Some(&device))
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
}
