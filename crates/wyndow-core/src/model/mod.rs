//! The state Core owns: monitors, workspaces, windows and focus.
//!
//! Operations change the model; [`Model::commit`] then returns the [`Effect`]s
//! that make the screen match it, and only those that changed.
//!
//! Workspace and window behaviour follows GlazeWM (D14), as read in its source
//! at commit `5709ad0a`:
//! <https://github.com/glzr-io/glazewm/tree/5709ad0a3c7c386bbc3e38166a865ffc12937515/packages/wm/src>

mod drag;
mod lifecycle;
mod min_size;
mod monitors;
mod overview;
mod pending;
mod scratchpad;
mod scroll;
mod session;
mod sticky;
mod swipe;
mod sync;
mod tree_ops;
mod workspaces;

use std::collections::HashMap;
use std::sync::Arc;

use slotmap::{SlotMap, new_key_type};

use crate::config::{Config, raw};
use crate::geom::{Point, Rect};
use crate::layout::{Gaps, Slot, Tiling, WindowId};

pub use drag::DropPlan;
pub use lifecycle::{Neighbourhood, NewWindow};
pub use overview::{Board, Zone};
pub use pending::{Enforce, Tracker};
pub use sync::{Effect, ModelEvent, Placement};
pub use tree_ops::Presel;

new_key_type! {
    pub struct MonitorId;
    pub struct WorkspaceId;
}

/// A top-level window handle. Windows handles fit in 32 bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Hwnd(pub isize);

/// What a window goes back to after being minimized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restored {
    Tiling,
    Floating { centered: bool, on_top: bool },
    Fullscreen { maximized: bool, on_top: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowState {
    Tiling,
    Floating {
        centered: bool,
        on_top: bool,
    },
    Fullscreen {
        maximized: bool,
        on_top: bool,
    },
    Minimized {
        prev: Restored,
    },
    /// Matched an `ignore` rule: left alone.
    Ignored,
}

/// The state without its options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateKind {
    Tiling,
    Floating,
    Fullscreen,
    Minimized,
    Other,
}

impl StateKind {
    fn takes_focus(self) -> bool {
        !matches!(self, StateKind::Minimized | StateKind::Other)
    }
}

impl WindowState {
    pub fn kind(self) -> StateKind {
        match self {
            WindowState::Tiling => StateKind::Tiling,
            WindowState::Floating { .. } => StateKind::Floating,
            WindowState::Fullscreen { .. } => StateKind::Fullscreen,
            WindowState::Minimized { .. } => StateKind::Minimized,
            WindowState::Ignored => StateKind::Other,
        }
    }

    fn restored(self) -> Option<Restored> {
        match self {
            WindowState::Tiling => Some(Restored::Tiling),
            WindowState::Floating { centered, on_top } => {
                Some(Restored::Floating { centered, on_top })
            }
            WindowState::Fullscreen { maximized, on_top } => {
                Some(Restored::Fullscreen { maximized, on_top })
            }
            _ => None,
        }
    }
}

impl From<Restored> for WindowState {
    fn from(restored: Restored) -> WindowState {
        match restored {
            Restored::Tiling => WindowState::Tiling,
            Restored::Floating { centered, on_top } => WindowState::Floating { centered, on_top },
            Restored::Fullscreen { maximized, on_top } => {
                WindowState::Fullscreen { maximized, on_top }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Window {
    pub hwnd: Hwnd,
    pub process: Box<str>,
    pub class: Box<str>,
    pub title: Box<str>,
    pub state: WindowState,
    /// The state before the current one, for toggles.
    pub prev_state: Option<Restored>,
    /// Visual rect used while floating.
    pub floating_rect: Rect,
    /// The smallest visual size it accepts, zero on an axis where unknown.
    pub min_size: (i32, i32),
    /// Counts up with each managed window: the highest is the newest.
    serial: u64,
    /// A `settle` rule's values for this window.
    pub settle: Option<crate::command::SettleArgs>,
    /// A `set-animation` rule's choice.
    pub animation: crate::command::AnimationMode,
    /// Hidden, holding its place, until its size settles.
    pending: bool,
    /// Another window took the focus while this one was settling.
    passed_over: bool,
    pub maximizable: bool,
    /// Follows what its monitor displays while it floats (T49).
    pub sticky: bool,
    pub workspace: WorkspaceId,
    /// Indices of the window rules already run on it.
    pub done_rules: Vec<u16>,
    /// Where it was in the tree or strip, while it is not tiled.
    position: Option<Slot>,
    /// What was last applied to the screen.
    applied: Option<Placement>,
    cloaked: bool,
    /// Cloaked because its column is not wholly in the viewport (D8).
    offscreen: bool,
    on_top: bool,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    pub name: Arc<str>,
    pub display_name: Option<Arc<str>>,
    pub monitor: MonitorId,
    /// The key of the monitor it was on before that one went away.
    home: Option<String>,
    /// The tree or the scrolling strip its tiled windows are in (D7).
    pub tiling: Tiling,
    /// The width of a new column, as a share of the work area.
    pub column_width: f32,
    pub center_focused: raw::CenterFocused,
    pub expand_lone_window: bool,
    /// Most recently focused first; ignored windows are not listed.
    pub windows: Vec<WindowId>,
    /// Position in `workspaces:` of the config.
    pub order: usize,
    pub keep_alive: bool,
    /// A scratchpad (D15): shown over a monitor, not one of its workspaces.
    pub scratchpad: bool,
}

#[derive(Debug, Clone)]
pub struct Monitor {
    pub device: String,
    /// What display settings calls it; often empty for a laptop's own screen.
    pub name: String,
    /// The device path: the same monitor on the same connection keeps it.
    pub id: String,
    /// A laptop's own screen.
    pub internal: bool,
    pub rect: Rect,
    pub work_area: Rect,
    pub dpi: u32,
    pub primary: bool,
    /// Most recently displayed first: the first one is on screen.
    pub workspaces: Vec<WorkspaceId>,
}

impl Monitor {
    /// What tells it from the others after they are plugged in again: its
    /// device path, else its device name, which Windows hands out anew.
    pub(crate) fn key(&self) -> &str {
        if self.id.is_empty() {
            &self.device
        } else {
            &self.id
        }
    }
}

#[derive(Clone, Debug)]
pub struct MonitorInfo {
    pub device: String,
    pub name: String,
    pub id: String,
    pub internal: bool,
    pub rect: Rect,
    pub work_area: Rect,
    pub dpi: u32,
    pub primary: bool,
}

#[derive(Clone)]
pub struct Model {
    config: Arc<Config>,
    pub monitors: SlotMap<MonitorId, Monitor>,
    /// Left to right, then top to bottom: `bind_to_monitor` indexes this.
    pub monitor_order: Vec<MonitorId>,
    pub workspaces: SlotMap<WorkspaceId, Workspace>,
    pub windows: SlotMap<WindowId, Window>,
    by_hwnd: HashMap<Hwnd, WindowId>,
    focused_workspace: WorkspaceId,
    /// The scratchpad on screen.
    scratchpad: Option<WorkspaceId>,
    recent_workspace: Option<Arc<str>>,
    pub paused: bool,
    presel: Option<Presel>,
    /// The presel as subscribers last heard of it.
    reported_presel: Option<Presel>,
    /// The cursor as of the event being handled.
    pub cursor: Point,
    events: Vec<ModelEvent>,
    /// Effects that are one-off actions rather than differences in state.
    actions: Vec<Effect>,
    focus_requested: bool,
    jump_requested: bool,
    serial: u64,
    settling: Tracker,
    /// What the monitors that went were showing.
    away: Vec<monitors::Away>,
}

impl Model {
    /// A model with one displayed workspace per monitor.
    pub fn new(config: Arc<Config>, monitors: Vec<MonitorInfo>) -> Model {
        let mut model = Model {
            config,
            monitors: SlotMap::with_key(),
            monitor_order: Vec::new(),
            workspaces: SlotMap::with_key(),
            windows: SlotMap::with_key(),
            by_hwnd: HashMap::new(),
            focused_workspace: WorkspaceId::default(),
            scratchpad: None,
            recent_workspace: None,
            paused: false,
            presel: None,
            reported_presel: None,
            cursor: Point::default(),
            events: Vec::new(),
            actions: Vec::new(),
            focus_requested: false,
            jump_requested: false,
            serial: 0,
            settling: Tracker::default(),
            away: Vec::new(),
        };
        for info in monitors {
            let id = model.monitors.insert(Monitor {
                device: info.device,
                name: info.name,
                id: info.id,
                internal: info.internal,
                rect: info.rect,
                work_area: info.work_area,
                dpi: info.dpi,
                primary: info.primary,
                workspaces: Vec::new(),
            });
            model.monitor_order.push(id);
        }
        let monitors = &model.monitors;
        model
            .monitor_order
            .sort_by_key(|id| (monitors[*id].rect.x, monitors[*id].rect.y));
        for monitor in model.monitor_order.clone() {
            model.populate_monitor(monitor);
        }
        let primary = model
            .monitor_order
            .iter()
            .copied()
            .find(|id| model.monitors[*id].primary)
            .or_else(|| model.monitor_order.first().copied());
        if let Some(workspace) = primary.and_then(|monitor| model.displayed(monitor)) {
            model.focused_workspace = workspace;
        }
        model.events.clear();
        model
    }

    pub fn config(&self) -> &Arc<Config> {
        &self.config
    }

    pub fn window_by_hwnd(&self, hwnd: Hwnd) -> Option<WindowId> {
        self.by_hwnd.get(&hwnd).copied()
    }

    pub fn focused_workspace(&self) -> WorkspaceId {
        self.focused_workspace
    }

    /// Whether the model has this window hidden.
    pub fn is_cloaked(&self, window: WindowId) -> bool {
        self.windows.get(window).is_some_and(|w| w.cloaked)
    }

    /// What was last put on screen for a window.
    pub fn applied(&self, window: WindowId) -> Option<Placement> {
        self.windows.get(window)?.applied
    }

    /// Sets the rect a window floats at.
    pub fn set_floating_rect(&mut self, window: WindowId, rect: Rect) {
        if let Some(entry) = self.windows.get_mut(window) {
            entry.floating_rect = rect;
        }
    }

    pub fn recent_workspace(&self) -> Option<&str> {
        self.recent_workspace.as_deref()
    }

    /// The most recently focused window of the focused workspace.
    pub fn focused_window(&self) -> Option<WindowId> {
        self.focus_of(self.focused_workspace)
    }

    pub fn focus_of(&self, workspace: WorkspaceId) -> Option<WindowId> {
        let first = *self.workspaces.get(workspace)?.windows.first()?;
        // Minimized windows sink to the back, so this means all are minimized.
        (self.windows[first].state.kind() != StateKind::Minimized).then_some(first)
    }

    pub fn displayed(&self, monitor: MonitorId) -> Option<WorkspaceId> {
        self.monitors.get(monitor)?.workspaces.first().copied()
    }

    /// On screen: its monitor's workspace, or the scratchpad shown.
    pub fn is_displayed(&self, workspace: WorkspaceId) -> bool {
        self.scratchpad == Some(workspace)
            || self
                .workspaces
                .get(workspace)
                .is_some_and(|ws| self.displayed(ws.monitor) == Some(workspace))
    }

    pub fn monitor_at(&self, point: Point) -> Option<MonitorId> {
        self.monitor_order
            .iter()
            .copied()
            .find(|id| self.monitors[*id].rect.contains(point))
    }

    /// The monitor sharing the most area with `rect`, else the first one.
    pub fn monitor_for_rect(&self, rect: Rect) -> Option<MonitorId> {
        self.monitor_order
            .iter()
            .copied()
            .filter(|id| self.monitors[*id].rect.overlap(rect) > 0)
            .max_by_key(|id| self.monitors[*id].rect.overlap(rect))
            .or_else(|| self.monitor_order.first().copied())
    }

    pub fn gaps(&self, monitor: MonitorId) -> Gaps {
        let monitor = &self.monitors[monitor];
        Gaps::resolve(
            &self.config.theme,
            monitor.work_area,
            monitor.dpi,
            self.config.gaps_scale_with_dpi,
        )
    }

    /// The tiled rects of a workspace. In a strip these are logical rects,
    /// some of which may be outside the monitor.
    pub fn tiled_rects(&self, workspace: WorkspaceId) -> crate::layout::Rects {
        let ws = &self.workspaces[workspace];
        ws.tiling
            .compute(self.area(workspace), &self.gaps(ws.monitor))
    }

    /// Swaps in a reloaded config, keeping workspaces and windows.
    pub fn set_config(&mut self, config: Arc<Config>) {
        let old = std::mem::replace(&mut self.config, config);
        self.apply_layout_config(&old);
        self.drop_unconfigured_scratchpads();
        for workspace in self.workspaces.values_mut().filter(|ws| !ws.scratchpad) {
            if let Some((order, found)) = self
                .config
                .workspaces
                .iter()
                .enumerate()
                .find(|(_, w)| *w.name == *workspace.name)
            {
                workspace.order = order;
                workspace.keep_alive = found.keep_alive;
                workspace.display_name = found.display_name.as_deref().map(Arc::from);
            } else {
                // Removed from the config: destroyed once empty.
                workspace.keep_alive = false;
                workspace.order = usize::MAX;
            }
        }
        self.destroy_empty_workspaces();
        self.redraw();
    }
}

#[cfg(test)]
#[path = "bind_tests.rs"]
mod bind_tests;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
