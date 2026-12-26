//! Turns the model into the effects that bring the screen up to date.

use std::sync::Arc;

use super::{Hwnd, Model, StateKind, WindowState, WorkspaceId};
use crate::config::raw;
use crate::geom::{Point, Rect};
use crate::layout::{WindowId, strip};

/// How a window should sit on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// A visual rect.
    Rect(Rect),
    Maximized,
    Minimized,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Place(Hwnd, Placement),
    Uncloak(Hwnd),
    Cloak(Hwnd),
    SetOnTop(Hwnd, bool),
    /// `None` focuses the desktop.
    Focus(Option<Hwnd>),
    CursorTo(Point),
    /// Its minimum size fits no tile, so it now floats.
    TooSmallTile(Hwnd),
    Event(ModelEvent),
}

/// What changed, for IPC subscribers.
#[derive(Clone, Debug, PartialEq)]
pub enum ModelEvent {
    FocusChanged,
    WorkspaceActivated(WorkspaceId),
    WorkspaceDeactivated(Arc<str>),
    WorkspaceUpdated(WorkspaceId),
    WindowManaged(Hwnd),
    WindowUnmanaged(Hwnd),
    LayoutChanged(WorkspaceId),
    PausedChanged,
    /// A presel was armed, changed or taken away.
    PreselChanged,
    /// A scratchpad was shown (true) or hidden.
    ScratchpadToggled(Arc<str>, bool),
}

impl Model {
    /// Apply the model's focus again on the next commit.
    pub fn request_focus(&mut self) {
        self.focus_requested = true;
    }

    pub fn cancel_cursor_jump(&mut self) {
        self.jump_requested = false;
    }

    /// The effects of everything since the last commit, in the order to apply
    /// them: place, then show, then hide, so a switch never flashes the desktop.
    pub fn commit(&mut self) -> Vec<Effect> {
        self.expire_presel();
        self.expire_scratchpad();
        if !self.paused {
            self.apply_min_sizes();
        }
        let mut effects = std::mem::take(&mut self.actions);
        if !self.paused {
            self.reveal_focused();
            self.place_changed(&mut effects);
        }
        if self.focus_requested {
            self.focus_requested = false;
            let focused = self.focused_window();
            // A hidden newcomer is focused when it is shown.
            if !focused.is_some_and(|id| self.windows[id].pending) {
                let focused = focused.map(|id| self.windows[id].hwnd);
                effects.push(Effect::Focus(focused));
            }
        }
        if self.jump_requested {
            self.jump_requested = false;
            if self.config.general.cursor_jump
                && let Some(point) = self.jump_point()
            {
                self.cursor = point;
                effects.push(Effect::CursorTo(point));
            }
        }
        if self.presel != self.reported_presel {
            self.reported_presel = self.presel;
            self.events.push(ModelEvent::PreselChanged);
        }
        let mut events: Vec<_> = std::mem::take(&mut self.events);
        events.dedup();
        effects.extend(events.into_iter().map(Effect::Event));
        effects
    }

    fn jump_point(&self) -> Option<Point> {
        let workspace = self.focused_workspace;
        let monitor = &self.monitors[self.workspaces.get(workspace)?.monitor];
        let on_window = self.focused_window().and_then(|id| match self.target(id)? {
            // A column scrolled partly away: the part that is where it will be.
            Placement::Rect(rect) => Some(strip::clamped(rect, monitor.work_area).center()),
            _ => None,
        });
        Some(on_window.unwrap_or_else(|| monitor.work_area.center()))
    }

    /// Where a window should be, if its workspace is on screen.
    fn target(&self, id: WindowId) -> Option<Placement> {
        let window = &self.windows[id];
        let workspace = &self.workspaces[window.workspace];
        let monitor = &self.monitors[workspace.monitor];
        match window.state {
            WindowState::Tiling => self
                .tiled_rects(window.workspace)
                .iter()
                .find(|(tiled, _)| *tiled == id)
                .map(|(_, rect)| Placement::Rect(*rect)),
            WindowState::Floating { .. } => Some(Placement::Rect(window.floating_rect)),
            WindowState::Fullscreen { maximized, .. } => Some(if maximized && window.maximizable {
                Placement::Maximized
            } else {
                Placement::Rect(monitor.rect)
            }),
            WindowState::Minimized { .. } => Some(Placement::Minimized),
            WindowState::Ignored => None,
        }
    }

    /// Whether a window of `workspace` is to be kept above the others.
    fn wants_top(&self, workspace: WorkspaceId, window: WindowId) -> bool {
        // A scratchpad shown is above everything, its backdrop too. A sticky
        // window is above the tiles it passes over, or the next one to get the
        // focus would cover it (D58).
        self.shown_scratchpad() == Some(workspace)
            || self.is_sticky(window)
            || matches!(
                self.windows[window].state,
                WindowState::Floating { on_top: true, .. }
                    | WindowState::Fullscreen { on_top: true, .. }
            )
    }

    fn place_changed(&mut self, effects: &mut Vec<Effect>) {
        // Columns scrolled out are hidden before they are placed, or they would
        // be seen on top of their neighbours for a frame.
        let mut first = Vec::new();
        let mut places = Vec::new();
        let mut shows = Vec::new();
        let mut hides = Vec::new();
        let mut on_top = Vec::new();
        for id in self.workspaces.keys().collect::<Vec<_>>() {
            let displayed = self.is_displayed(id);
            let ws = &self.workspaces[id];
            // The viewport of a strip, outside of which a window is not shown.
            let viewport = ws
                .tiling
                .strip()
                .map(|_| self.monitors[ws.monitor].work_area);
            // Computed once per workspace, not once per window.
            let rects = displayed.then(|| self.tiled_rects(id));
            for index in 0..self.workspaces[id].windows.len() {
                let window = self.workspaces[id].windows[index];
                let wants_top = self.wants_top(id, window);
                let mut offscreen = false;
                let target = rects.as_ref().and_then(|rects| {
                    if self.windows[window].state == WindowState::Tiling {
                        rects
                            .iter()
                            .find(|(tiled, _)| *tiled == window)
                            .map(|(_, rect)| match viewport {
                                // Never placed outside its monitor (D7).
                                Some(area) => {
                                    offscreen =
                                        strip::visibility(*rect, area) != strip::Visibility::Full;
                                    Placement::Rect(strip::clamped(*rect, area))
                                }
                                None => Placement::Rect(*rect),
                            })
                    } else {
                        self.target(window)
                    }
                });
                let entry = &mut self.windows[window];
                // Pending: it holds its tile, hidden and untouched.
                if entry.pending {
                    continue;
                }
                if let Some(target) = target {
                    entry.offscreen = offscreen;
                    if offscreen && !entry.cloaked {
                        entry.cloaked = true;
                        first.push(Effect::Cloak(entry.hwnd));
                    }
                    // A minimized window stays as the system shows it.
                    if entry.applied != Some(target) {
                        entry.applied = Some(target);
                        places.push(Effect::Place(entry.hwnd, target));
                    }
                    if entry.cloaked && !offscreen {
                        entry.cloaked = false;
                        shows.push(Effect::Uncloak(entry.hwnd));
                    }
                } else if !displayed && !entry.cloaked && entry.state.kind() != StateKind::Minimized
                {
                    entry.cloaked = true;
                    hides.push(Effect::Cloak(entry.hwnd));
                }
                if entry.on_top != wants_top {
                    entry.on_top = wants_top;
                    on_top.push(Effect::SetOnTop(entry.hwnd, wants_top));
                }
            }
        }
        effects.append(&mut first);
        effects.append(&mut places);
        effects.append(&mut shows);
        effects.append(&mut hides);
        effects.append(&mut on_top);
    }

    /// Windows left hidden by the model, for a shutdown.
    pub fn cloaked_windows(&self) -> impl Iterator<Item = Hwnd> {
        self.windows
            .values()
            .filter(|window| window.cloaked)
            .map(|window| window.hwnd)
    }

    /// Whether `cursor_jump` is set to jump on every window focus.
    pub fn jumps_on_window_focus(&self) -> bool {
        self.config.general.cursor_jump_trigger == raw::CursorJumpTrigger::WindowFocus
    }
}
