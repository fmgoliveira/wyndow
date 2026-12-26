//! Sticky windows (T49): floating windows shown on whichever workspace their
//! monitor displays. One belongs to that workspace like any other window, and
//! is carried along when another is displayed.

use smallvec::SmallVec;

use super::{Model, ModelEvent, MonitorId, StateKind, WorkspaceId};
use crate::layout::WindowId;

/// Each sticky window and the monitor it is on.
pub(super) type StickyMonitors = SmallVec<[(WindowId, MonitorId); 4]>;

impl Model {
    /// Whether it follows the displayed workspace now. A window made sticky
    /// while fullscreen or minimized does once it floats.
    pub fn is_sticky(&self, window: WindowId) -> bool {
        self.windows
            .get(window)
            .is_some_and(|w| w.sticky && w.state.kind() == StateKind::Floating)
    }

    /// A workspace's windows without the sticky ones, which are only passing
    /// through: with none of these it counts as empty.
    pub fn own_windows(&self, workspace: WorkspaceId) -> impl Iterator<Item = WindowId> + '_ {
        self.workspaces
            .get(workspace)
            .into_iter()
            .flat_map(|ws| ws.windows.iter().copied())
            .filter(|id| !self.is_sticky(*id))
    }

    /// Makes a window sticky, or no longer. A tiled window must be floated
    /// first. A scratchpad window cannot be.
    pub fn set_sticky(&mut self, window: WindowId, sticky: bool) -> bool {
        let workspace = self.windows[window].workspace;
        if sticky && self.is_scratchpad(workspace) {
            return false;
        }
        if self.windows[window].sticky != sticky {
            self.windows[window].sticky = sticky;
            self.events.push(ModelEvent::LayoutChanged(workspace));
            self.follow_sticky();
        }
        true
    }

    pub(super) fn sticky_monitors(&self) -> StickyMonitors {
        self.windows
            .iter()
            .filter(|(id, _)| self.is_sticky(*id))
            .filter_map(|(id, w)| {
                let ws = self.workspaces.get(w.workspace)?;
                (!ws.scratchpad).then_some((id, ws.monitor))
            })
            .collect()
    }

    /// Carries the sticky windows to what their monitors display.
    pub(super) fn follow_sticky(&mut self) {
        let sticky = self.sticky_monitors();
        self.keep_sticky_on(&sticky);
    }

    /// Carries each to the displayed workspace of the monitor it was on, or, if
    /// that one is gone, of the one its workspace is on now.
    pub(super) fn keep_sticky_on(&mut self, sticky: &StickyMonitors) {
        for &(window, monitor) in sticky {
            let now = self.workspaces[self.windows[window].workspace].monitor;
            let monitor = if self.monitors.contains_key(monitor) {
                monitor
            } else {
                now
            };
            let Some(shown) = self.displayed(monitor) else {
                continue;
            };
            if shown == self.windows[window].workspace {
                continue;
            }
            // It stayed while its workspace left for another monitor.
            if monitor != now {
                let area = self.monitors[monitor].work_area;
                let size = self.windows[window].floating_rect;
                if area.overlap(size) == 0 {
                    self.windows[window].floating_rect = area.centered(size.w, size.h);
                }
            }
            self.carry(window, shown);
        }
    }

    /// Changes a window's workspace and nothing else about it. It keeps its
    /// place in the focus order, but behind the most recent window there.
    fn carry(&mut self, window: WindowId, to: WorkspaceId) {
        let from = self.windows[window].workspace;
        let list = &mut self.workspaces[from].windows;
        let Some(at) = list.iter().position(|id| *id == window) else {
            return;
        };
        list.remove(at);
        let present = self.workspaces[to]
            .windows
            .iter()
            .take_while(|id| self.windows[**id].state.kind() != StateKind::Minimized)
            .count();
        self.workspaces[to]
            .windows
            .insert(at.max(1).min(present), window);
        let entry = &mut self.windows[window];
        entry.workspace = to;
        entry.position = None;
        self.events.push(ModelEvent::LayoutChanged(from));
        self.events.push(ModelEvent::LayoutChanged(to));
    }
}

#[cfg(test)]
#[path = "sticky_tests.rs"]
mod tests;
