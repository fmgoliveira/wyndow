//! Window lifecycle, states, focus and movement.

use super::{
    Hwnd, Model, ModelEvent, MonitorId, Presel, Restored, StateKind, Window, WindowState,
    WorkspaceId,
};
use crate::command::Delta;
use crate::config::raw;
use crate::geom::{Axis, Direction, Rect};
use crate::layout::Tiling;
use crate::layout::{Tree, WindowId, neighbour};

/// What the platform knows about a window that appeared.
#[derive(Clone, Debug)]
pub struct NewWindow {
    pub hwnd: Hwnd,
    pub process: String,
    pub class: String,
    pub title: String,
    /// Visual rect on screen.
    pub rect: Rect,
    pub resizable: bool,
    pub maximizable: bool,
    pub minimized: bool,
    pub maximized: bool,
}

/// Where a new window goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Neighbourhood {
    /// On the cursor's monitor, splitting the window under the cursor (D5).
    Cursor,
    /// At startup: on its own monitor, splitting the longer side.
    Startup,
    /// At startup, a window of an earlier run (T42): back on its workspace,
    /// after the last tile, and not moved if it floats.
    Restored {
        workspace: WorkspaceId,
        floating: bool,
    },
}

impl Model {
    /// Starts managing a window. Rules run afterwards, with it focused.
    pub fn manage(&mut self, new: NewWindow, at: Neighbourhood) -> Option<WindowId> {
        if self.by_hwnd.contains_key(&new.hwnd) {
            return None;
        }
        let own_monitor = self.monitor_for_rect(new.rect)?;
        self.expire_presel();
        // A borderless fullscreen window stays on the monitor it fills.
        let fills = !new.resizable && new.rect == self.monitors[own_monitor].rect;
        let workspace = match at {
            // A borderless window stays on its monitor (D41).
            Neighbourhood::Restored { workspace, .. }
                if !fills || self.workspaces[workspace].monitor == own_monitor =>
            {
                workspace
            }
            Neighbourhood::Restored { .. } => self.displayed(own_monitor)?,
            _ if fills => self.displayed(own_monitor)?,
            Neighbourhood::Startup => self.displayed(own_monitor)?,
            // A presel wins over the cursor, and so does a focused scratchpad.
            Neighbourhood::Cursor => self
                .presel_workspace()
                .or_else(|| {
                    self.shown_scratchpad()
                        .filter(|shown| *shown == self.focused_workspace)
                })
                .or_else(|| {
                    self.monitor_at(self.cursor)
                        .and_then(|monitor| self.displayed(monitor))
                })
                .unwrap_or(self.focused_workspace),
        };
        let monitor = self.workspaces[workspace].monitor;
        let floats = matches!(at, Neighbourhood::Restored { floating: true, .. });
        let state = match at {
            Neighbourhood::Restored { floating, .. } => {
                self.restored_state(&new, own_monitor, floating)
            }
            _ => self.initial_state(&new, own_monitor),
        };

        let area = self.gaps(monitor).inside(self.area(workspace));
        // A window that was floating stays where it is, if that is on screen.
        let stays = floats && !new.minimized && area.overlap(new.rect) > 0;
        let mut floating = new.rect;
        if !stays {
            if floats || monitor != own_monitor || self.config.floating.centered {
                floating = area.centered(floating.w, floating.h);
            }
            // Clamped inside the outer gaps, a little smaller than a tile.
            let (width, height) = (floating.w.min(area.w - 10), floating.h.min(area.h - 10));
            if (width, height) != (floating.w, floating.h) {
                floating = area.centered(width.max(1), height.max(1));
            }
        }

        self.serial += 1;
        let serial = self.serial;
        let id = self.windows.insert(Window {
            hwnd: new.hwnd,
            process: new.process.into(),
            class: new.class.into(),
            title: new.title.into(),
            state,
            prev_state: None,
            floating_rect: floating,
            min_size: (0, 0),
            serial,
            settle: None,
            animation: crate::command::AnimationMode::Proxy,
            pending: false,
            passed_over: false,
            maximizable: new.maximizable,
            sticky: false,
            workspace,
            done_rules: Vec::new(),
            position: None,
            applied: None,
            cloaked: false,
            offscreen: false,
            on_top: false,
        });
        self.by_hwnd.insert(new.hwnd, id);
        self.workspaces[workspace].windows.insert(0, id);
        match state {
            WindowState::Tiling => self.tile(id, at),
            WindowState::Minimized { .. } => self.sink(id),
            _ => {}
        }
        self.events.push(ModelEvent::WindowManaged(new.hwnd));
        self.events.push(ModelEvent::LayoutChanged(workspace));

        // A window shown on a hidden workspace (startup only) must not steal focus.
        if self.is_displayed(workspace)
            && at == Neighbourhood::Cursor
            && state.kind() != StateKind::Minimized
        {
            let from = self.focused_workspace;
            self.focused_workspace = workspace;
            self.note_focus_move(from, workspace);
            self.focus_requested = true;
            self.events.push(ModelEvent::FocusChanged);
        }
        Some(id)
    }

    /// Remembers a window an `ignore` rule matched, without touching it.
    pub fn manage_ignored(&mut self, new: NewWindow) {
        if self.by_hwnd.contains_key(&new.hwnd) {
            return;
        }
        let workspace = self.focused_workspace;
        let id = self.windows.insert(Window {
            hwnd: new.hwnd,
            process: new.process.into(),
            class: new.class.into(),
            title: new.title.into(),
            state: WindowState::Ignored,
            prev_state: None,
            floating_rect: new.rect,
            min_size: (0, 0),
            serial: 0,
            settle: None,
            animation: crate::command::AnimationMode::Proxy,
            pending: false,
            passed_over: false,
            maximizable: new.maximizable,
            sticky: false,
            workspace,
            done_rules: Vec::new(),
            position: None,
            applied: None,
            cloaked: false,
            offscreen: false,
            on_top: false,
        });
        self.by_hwnd.insert(new.hwnd, id);
    }

    fn initial_state(&self, new: &NewWindow, monitor: MonitorId) -> WindowState {
        let restored = {
            let covers = {
                let area = self.gaps(monitor).inside(self.monitors[monitor].work_area);
                let rect = new.rect;
                rect.x < area.x
                    && rect.y < area.y
                    && rect.right() > area.right()
                    && rect.bottom() > area.bottom()
            };
            let fills = !new.resizable && new.rect == self.monitors[monitor].rect;
            if !new.maximized && (covers || fills) {
                self.default_state(StateKind::Fullscreen)
            } else if !new.resizable {
                self.default_state(StateKind::Floating)
            } else {
                match self.config.initial_state {
                    raw::InitialState::Tiling => Restored::Tiling,
                    raw::InitialState::Floating => self.default_state(StateKind::Floating),
                }
            }
        };
        if new.minimized {
            WindowState::Minimized { prev: restored }
        } else {
            restored.into()
        }
    }

    /// As [`Self::initial_state`], but floating or not as it was.
    fn restored_state(&self, new: &NewWindow, monitor: MonitorId, floating: bool) -> WindowState {
        let state = self.initial_state(new, monitor);
        let prev = match state {
            WindowState::Minimized { prev } => Some(prev),
            other => other.restored(),
        };
        let prev = match prev {
            _ if floating => self.default_state(StateKind::Floating),
            Some(Restored::Floating { .. }) | None => Restored::Tiling,
            Some(other) => other,
        };
        if new.minimized {
            WindowState::Minimized { prev }
        } else {
            prev.into()
        }
    }

    pub(crate) fn default_state(&self, kind: StateKind) -> Restored {
        match kind {
            StateKind::Floating => Restored::Floating {
                centered: self.config.floating.centered,
                on_top: self.config.floating.shown_on_top,
            },
            StateKind::Fullscreen => Restored::Fullscreen {
                maximized: self.config.fullscreen.maximized,
                on_top: self.config.fullscreen.shown_on_top,
            },
            _ => Restored::Tiling,
        }
    }

    /// Inserts a window into its workspace's tree or strip: back where it was
    /// if that still exists, else by the window under the cursor, else by the
    /// focused one.
    fn tile(&mut self, window: WindowId, at: Neighbourhood) {
        let workspace = self.windows[window].workspace;
        let position = self.windows[window].position.take();
        if at == Neighbourhood::Cursor && self.tile_preselected(window) {
            return;
        }
        if let Some(position) = position
            && self.workspaces[workspace].tiling.restore(window, position)
        {
            return;
        }
        if matches!(at, Neighbourhood::Restored { .. }) {
            return self.tile_last(window);
        }
        if self.workspaces[workspace].tiling.strip().is_some() {
            return self.tile_in_strip(window, at);
        }
        if let Some(tree) = self.workspaces[workspace].tiling.tree_mut()
            && tree.insert_root(window)
        {
            return;
        }
        let rects = self.tiled_rects(workspace);
        let displayed = self.is_displayed(workspace);
        let use_cursor = at == Neighbourhood::Cursor && displayed;
        let under_cursor = use_cursor
            .then(|| rects.iter().find(|(_, rect)| rect.contains(self.cursor)))
            .flatten()
            .copied();
        let focused = || {
            self.workspaces[workspace]
                .windows
                .iter()
                .find_map(|id| rects.iter().find(|(tiled, _)| tiled == id))
                .or_else(|| rects.first())
                .copied()
        };
        let Some((target, rect)) = under_cursor.or_else(focused) else {
            return;
        };
        let mode = if at == Neighbourhood::Startup {
            raw::SplitMode::Longest
        } else {
            self.config.layout.split
        };
        let side = Tree::side_for(rect, mode, use_cursor.then_some(self.cursor));
        let ratio = self.config.layout.default_split_ratio;
        if let Some(tree) = self.workspaces[workspace].tiling.tree_mut() {
            tree.insert_beside(target, window, side, ratio);
        }
    }

    /// Puts a window after every tile of its workspace.
    fn tile_last(&mut self, window: WindowId) {
        let workspace = self.windows[window].workspace;
        let rects = self.tiled_rects(workspace);
        let width = self.workspaces[workspace].column_width;
        let ratio = self.config.layout.default_split_ratio;
        match &mut self.workspaces[workspace].tiling {
            Tiling::Strip(strip) => strip.insert_column(strip.column_count(), window, width),
            Tiling::Tree(tree) => {
                if tree.insert_root(window) {
                    return;
                }
                let Some(last) = tree.windows().last().copied() else {
                    return;
                };
                let Some((_, rect)) = rects.iter().find(|(id, _)| *id == last) else {
                    return;
                };
                let side = Tree::side_for(*rect, raw::SplitMode::Longest, None);
                tree.insert_beside(last, window, side, ratio);
            }
        }
    }

    fn untile(&mut self, window: WindowId) {
        let workspace = self.windows[window].workspace;
        if self.workspaces[workspace].tiling.contains(window) {
            self.windows[window].position = self.workspaces[workspace].tiling.remove(window);
        }
    }

    /// Moves a window to the back of the focus order.
    fn sink(&mut self, window: WindowId) {
        let list = &mut self.workspaces[self.windows[window].workspace].windows;
        list.retain(|id| *id != window);
        list.push(window);
    }

    fn raise(&mut self, window: WindowId) {
        let list = &mut self.workspaces[self.windows[window].workspace].windows;
        if let Some(at) = list.iter().position(|id| *id == window) {
            list[..=at].rotate_right(1);
        }
    }

    /// The window that takes focus when `window` leaves its workspace: one in
    /// the same state, else any that is not minimized.
    fn focus_after(&self, window: WindowId) -> Option<WindowId> {
        let state = self.windows[window].state.kind();
        let others = || {
            self.workspaces[self.windows[window].workspace]
                .windows
                .iter()
                .copied()
                .filter(move |id| *id != window)
        };
        others()
            .find(|id| self.windows[*id].state.kind() == state && state != StateKind::Minimized)
            .or_else(|| others().find(|id| self.windows[*id].state.kind() != StateKind::Minimized))
    }

    fn hand_over_focus(&mut self, window: WindowId) {
        if self.focused_window() == Some(window) {
            if let Some(next) = self.focus_after(window) {
                self.raise(next);
            }
            self.focus_requested = true;
            self.events.push(ModelEvent::FocusChanged);
        }
    }

    /// Stops managing a window that is gone or hidden by its app.
    pub fn unmanage(&mut self, window: WindowId) {
        let Some(workspace) = self.windows.get(window).map(|w| w.workspace) else {
            return;
        };
        let listed = self.windows[window].state != WindowState::Ignored;
        if listed {
            self.hand_over_focus(window);
        }
        self.settling.remove(window);
        self.untile(window);
        self.workspaces[workspace]
            .windows
            .retain(|id| *id != window);
        let removed = self.windows.remove(window).expect("checked above");
        self.by_hwnd.remove(&removed.hwnd);
        if listed {
            self.events.push(ModelEvent::WindowUnmanaged(removed.hwnd));
            self.events.push(ModelEvent::LayoutChanged(workspace));
        }
        self.destroy_empty_workspaces();
    }

    /// An `ignore` rule: the window stays where it is and is never touched.
    pub fn ignore(&mut self, window: WindowId) {
        let workspace = self.windows[window].workspace;
        self.hand_over_focus(window);
        self.untile(window);
        self.workspaces[workspace]
            .windows
            .retain(|id| *id != window);
        self.windows[window].state = WindowState::Ignored;
        self.windows[window].sticky = false;
        self.windows[window].pending = false;
        self.windows[window].cloaked = false;
        self.windows[window].offscreen = false;
        self.settling.remove(window);
        self.events
            .push(ModelEvent::WindowUnmanaged(self.windows[window].hwnd));
        self.events.push(ModelEvent::LayoutChanged(workspace));
    }

    pub fn set_state(&mut self, window: WindowId, state: WindowState) {
        let current = self.windows[window].state;
        if current == state || current == WindowState::Ignored {
            return;
        }
        let workspace = self.windows[window].workspace;
        if current.kind() != state.kind()
            && let Some(previous) = current.restored()
        {
            self.windows[window].prev_state = Some(previous);
        }
        self.windows[window].applied = None;
        match state.kind() {
            StateKind::Tiling => {
                self.windows[window].state = state;
                if current.kind() != StateKind::Tiling {
                    self.tile(window, Neighbourhood::Cursor);
                }
            }
            kind => {
                if kind == StateKind::Minimized {
                    self.hand_over_focus(window);
                }
                self.untile(window);
                self.windows[window].state = state;
                if kind == StateKind::Minimized {
                    self.sink(window);
                }
            }
        }
        self.events.push(ModelEvent::LayoutChanged(workspace));
        // It floats again, perhaps on a workspace that is not on screen.
        if self.is_sticky(window) {
            self.follow_sticky();
        }
    }

    /// The state a `toggle-*` command leads to.
    pub fn toggled(&self, window: WindowId, target: Restored) -> WindowState {
        let current = self.windows[window].state.kind();
        let initial = match self.config.initial_state {
            raw::InitialState::Tiling => Restored::Tiling,
            raw::InitialState::Floating => self.default_state(StateKind::Floating),
        };
        [Some(target), self.windows[window].prev_state, Some(initial)]
            .into_iter()
            .flatten()
            .map(WindowState::from)
            .find(|state| state.kind() != current)
            .unwrap_or(if current == StateKind::Tiling {
                self.default_state(StateKind::Floating).into()
            } else {
                WindowState::Tiling
            })
    }

    pub fn minimized(&mut self, window: WindowId) {
        if let Some(prev) = self.windows[window].state.restored() {
            self.set_state(window, WindowState::Minimized { prev });
            // The window is already minimized: nothing to apply.
            self.windows[window].applied = Some(super::Placement::Minimized);
        }
    }

    pub fn unminimized(&mut self, window: WindowId) {
        if let WindowState::Minimized { prev } = self.windows[window].state {
            self.set_state(window, prev.into());
            self.raise(window);
        }
    }

    /// The system focused a managed window.
    pub fn focused(&mut self, window: WindowId) {
        if self.windows[window].state == WindowState::Ignored {
            return;
        }
        let workspace = self.windows[window].workspace;
        let same = self.focused_window() == Some(window);
        if !self.is_displayed(workspace) {
            // Alt-Tab and the like: show where the window lives.
            self.raise(window);
            self.switch_to(workspace);
        } else if self.focused_workspace != workspace {
            let from = self.focused_workspace;
            self.remember(from);
            self.focused_workspace = workspace;
        }
        self.raise(window);
        if !same {
            self.events.push(ModelEvent::FocusChanged);
            if self.config.general.cursor_jump_trigger == raw::CursorJumpTrigger::WindowFocus {
                // Focus came from the user's own click or Alt-Tab: do not jump.
                self.jump_requested = false;
            }
        }
    }

    /// Focus a managed window on request.
    pub fn focus_window(&mut self, window: WindowId) {
        let workspace = self.windows[window].workspace;
        let from = self.focused_workspace;
        if !self.is_displayed(workspace) {
            self.switch_to(workspace);
        } else if from != workspace {
            self.remember(from);
            self.focused_workspace = workspace;
            self.note_focus_move(from, workspace);
        }
        self.raise(window);
        self.focus_requested = true;
        if self.config.general.cursor_jump_trigger == raw::CursorJumpTrigger::WindowFocus {
            self.jump_requested = true;
        }
        self.events.push(ModelEvent::FocusChanged);
    }

    /// Focus a workspace's monitor when it has no window to take focus.
    fn focus_empty(&mut self, workspace: WorkspaceId) {
        let from = self.focused_workspace;
        self.remember(from);
        self.focused_workspace = workspace;
        self.note_focus_move(from, workspace);
        self.focus_requested = true;
        self.events.push(ModelEvent::FocusChanged);
    }

    /// `focus --direction`.
    pub fn focus_direction(&mut self, direction: Direction) {
        let Some(window) = self.focused_window() else {
            return self.focus_monitor(direction);
        };
        let workspace = self.windows[window].workspace;
        match self.windows[window].state.kind() {
            StateKind::Tiling => {
                let recency = &self.workspaces[workspace].windows;
                let next = match self.workspaces[workspace].tiling.strip() {
                    Some(strip) => strip.neighbour(window, direction, recency),
                    None => neighbour(&self.tiled_rects(workspace), window, direction, recency),
                };
                match next {
                    Some(next) => self.focus_window(next),
                    None => self.focus_monitor(direction),
                }
            }
            StateKind::Floating => {
                // Left and right cycle through the floating windows.
                let step = match direction {
                    Direction::Left => 1,
                    Direction::Right => -1,
                    _ => return,
                };
                let mut floating: Vec<WindowId> = self.workspaces[workspace]
                    .windows
                    .iter()
                    .copied()
                    .filter(|id| self.windows[*id].state.kind() == StateKind::Floating)
                    .collect();
                // A stable order: by handle, not by recency.
                floating.sort_by_key(|id| self.windows[*id].hwnd.0);
                if let Some(at) = floating.iter().position(|id| *id == window) {
                    let count = floating.len() as isize;
                    let next = floating[(at as isize + step).rem_euclid(count) as usize];
                    if next != window {
                        self.focus_window(next);
                    }
                }
            }
            _ => self.focus_monitor(direction),
        }
    }

    /// Focus the displayed workspace of the monitor in `direction`: its
    /// fullscreen window, else the window on the near side.
    fn focus_monitor(&mut self, direction: Direction) {
        let origin = self.workspaces[self.focused_workspace].monitor;
        let Some(workspace) = self
            .monitor_in_direction(origin, direction)
            .and_then(|monitor| self.displayed(monitor))
        else {
            return;
        };
        let fullscreen = self
            .focus_of(workspace)
            .filter(|id| self.windows[*id].state.kind() == StateKind::Fullscreen);
        let rects = self.visible_rects(workspace);
        let near = rects
            .iter()
            .min_by_key(|(_, rect)| match direction {
                Direction::Right => rect.x,
                Direction::Left => -rect.right(),
                Direction::Down => rect.y,
                Direction::Up => -rect.bottom(),
            })
            .map(|(id, _)| *id);
        match fullscreen.or(near).or_else(|| self.focus_of(workspace)) {
            Some(window) => self.focus_window(window),
            None => self.focus_empty(workspace),
        }
    }

    /// `move --direction`: swap with the neighbour, or from the workspace's edge
    /// move onto the next monitor.
    pub fn move_direction(&mut self, window: WindowId, direction: Direction) -> bool {
        match self.windows[window].state.kind() {
            StateKind::Tiling => {}
            StateKind::Floating => return self.nudge(window, direction),
            StateKind::Fullscreen => return self.send_fullscreen(window, direction),
            _ => return false,
        }
        let workspace = self.windows[window].workspace;
        let rects = self.tiled_rects(workspace);
        let ws = &mut self.workspaces[workspace];
        let moved = match &mut ws.tiling {
            Tiling::Strip(strip) => strip.move_window(window, direction),
            Tiling::Tree(tree) => neighbour(&rects, window, direction, &ws.windows)
                .is_some_and(|other| tree.swap(window, other)),
        };
        if !moved {
            return self.move_to_monitor(window, direction);
        }
        self.events.push(ModelEvent::LayoutChanged(workspace));
        true
    }

    /// `move --direction` on a fullscreen window, as GlazeWM does: on to the
    /// next monitor. A maximized one stays.
    fn send_fullscreen(&mut self, window: WindowId, direction: Direction) -> bool {
        let entry = &self.windows[window];
        let maximized = matches!(
            entry.state,
            WindowState::Fullscreen {
                maximized: true,
                ..
            }
        ) && entry.maximizable;
        let origin = entry.workspace;
        if maximized || self.is_scratchpad(origin) {
            return false;
        }
        let Some(target) = self
            .monitor_in_direction(self.workspaces[origin].monitor, direction)
            .and_then(|monitor| self.displayed(monitor))
        else {
            return false;
        };
        self.move_window_to(window, target, None);
        self.focus_window(window);
        true
    }

    /// `move --direction` on a floating window, as GlazeWM does: a step that
    /// depends on the window's share of the monitor, snapping to the edge when
    /// close, and on to the next monitor from the edge.
    /// <https://github.com/glzr-io/glazewm/blob/5709ad0a3c7c386bbc3e38166a865ffc12937515/packages/wm/src/commands/window/move_window_in_direction.rs>
    fn nudge(&mut self, window: WindowId, direction: Direction) -> bool {
        /// GlazeWM's snapping distance.
        const SNAP: i32 = 15;
        let workspace = self.windows[window].workspace;
        let monitor = self.workspaces[workspace].monitor;
        let area = self.area(workspace);
        let rect = self.windows[window].floating_rect;
        let snap = |rect: Rect, area: Rect, edge: Direction| match edge {
            Direction::Up => Rect::new(rect.x, area.y, rect.w, rect.h),
            Direction::Down => Rect::new(rect.x, area.bottom() - rect.h, rect.w, rect.h),
            Direction::Left => Rect::new(area.x, rect.y, rect.w, rect.h),
            Direction::Right => Rect::new(area.right() - rect.w, rect.y, rect.w, rect.h),
        };
        let on_edge = match direction {
            Direction::Up => rect.y == area.y,
            Direction::Down => rect.bottom() == area.bottom(),
            Direction::Left => rect.x == area.x,
            Direction::Right => rect.right() == area.right(),
        };
        if on_edge {
            if self.is_scratchpad(workspace) {
                return false;
            }
            let Some(next) = self.monitor_in_direction(monitor, direction) else {
                return false;
            };
            let Some(target) = self.displayed(next) else {
                return false;
            };
            let area = self.monitors[next].work_area;
            let snapped = snap(rect, area, direction.inverse());
            let moved = Rect::new(
                snapped.x.max(area.x),
                snapped.y.max(area.y),
                rect.w.min(area.w),
                rect.h.min(area.h),
            );
            self.move_window_to(window, target, None);
            self.windows[window].floating_rect = moved;
            self.focus_window(window);
            return true;
        }
        let (whole, length) = match direction.axis() {
            Axis::Horizontal => (area.w, rect.w),
            Axis::Vertical => (area.h, rect.h),
        };
        let share = length as f32 / whole.max(1) as f32;
        let divisor = if share < 0.2 {
            5
        } else if share < 0.4 {
            4
        } else if share < 0.6 {
            3
        } else {
            2
        };
        let step = (whole - length) / divisor;
        let close_to_edge = match direction {
            Direction::Up => rect.y - step - SNAP < area.y,
            Direction::Down => rect.bottom() + step + SNAP > area.bottom(),
            Direction::Left => rect.x - step - SNAP < area.x,
            Direction::Right => rect.right() + step + SNAP > area.right(),
        };
        let beyond_the_other_edge = match direction {
            Direction::Up => rect.bottom() > area.bottom(),
            Direction::Down => rect.y < area.y,
            Direction::Left => rect.right() > area.right(),
            Direction::Right => rect.x < area.x,
        };
        let signed = if direction.is_forward() { step } else { -step };
        self.windows[window].floating_rect = if close_to_edge {
            snap(rect, area, direction)
        } else if beyond_the_other_edge {
            snap(rect, area, direction.inverse())
        } else if direction.axis() == Axis::Horizontal {
            Rect::new(rect.x + signed, rect.y, rect.w, rect.h)
        } else {
            Rect::new(rect.x, rect.y + signed, rect.w, rect.h)
        };
        self.events.push(ModelEvent::LayoutChanged(workspace));
        true
    }

    /// `resize --width/--height`.
    pub fn resize(&mut self, window: WindowId, width: Option<Delta>, height: Option<Delta>) {
        let workspace = self.windows[window].workspace;
        let monitor = self.workspaces[workspace].monitor;
        let area = self.area(workspace);
        let gaps = self.gaps(monitor);
        let pixels = |delta: Delta, whole: i32| {
            let amount = delta.amount.to_px(whole, 1.0);
            if delta.negative { -amount } else { amount }
        };
        let width = width.map(|delta| pixels(delta, area.w));
        let height = height.map(|delta| pixels(delta, area.h));
        match self.windows[window].state.kind() {
            StateKind::Tiling => {
                self.forget_min(
                    window,
                    width.is_some_and(|pixels| pixels < 0),
                    height.is_some_and(|pixels| pixels < 0),
                );
                let tiling = &mut self.workspaces[workspace].tiling;
                for (axis, amount) in [(Axis::Horizontal, width), (Axis::Vertical, height)] {
                    if let Some(amount) = amount {
                        tiling.resize(window, axis, amount, area, &gaps);
                    }
                }
            }
            StateKind::Floating => {
                let rect = &mut self.windows[window].floating_rect;
                rect.w = (rect.w + width.unwrap_or(0)).clamp(1, area.w.max(1));
                rect.h = (rect.h + height.unwrap_or(0)).clamp(1, area.h.max(1));
            }
            _ => return,
        }
        self.events.push(ModelEvent::LayoutChanged(workspace));
    }

    /// The user finished moving or resizing a window with the mouse; `rect` is
    /// its new visual rect.
    pub fn moved_by_user(&mut self, window: WindowId, rect: Rect) {
        let workspace = self.windows[window].workspace;
        match self.windows[window].state.kind() {
            StateKind::Tiling => {
                let old = self
                    .tiled_rects(workspace)
                    .iter()
                    .find(|(id, _)| *id == window)
                    .map(|(_, rect)| *rect);
                let Some(old) = old else { return };
                // Made smaller than the recorded minimum: it was wrong.
                let min = self.windows[window].min_size;
                self.forget_min(window, rect.w < min.0, rect.h < min.1);
                // A drag keeps the size: it snaps back (re-insert is P4).
                if (old.w, old.h) != (rect.w, rect.h) {
                    let monitor = self.workspaces[workspace].monitor;
                    let area = self.area(workspace);
                    let gaps = self.gaps(monitor);
                    let tiling = &mut self.workspaces[workspace].tiling;
                    for (edge, from, to) in [
                        (Direction::Left, old.x, rect.x),
                        (Direction::Right, old.right(), rect.right()),
                        (Direction::Up, old.y, rect.y),
                        (Direction::Down, old.bottom(), rect.bottom()),
                    ] {
                        if from != to {
                            tiling.move_edge(window, edge, to - from, area, &gaps);
                        }
                    }
                }
                self.windows[window].applied = None;
                self.events.push(ModelEvent::LayoutChanged(workspace));
            }
            StateKind::Floating => {
                self.windows[window].floating_rect = rect;
                self.windows[window].applied = Some(super::Placement::Rect(rect));
                // A floating window dragged to another monitor joins it.
                let target = self
                    .monitor_for_rect(rect)
                    .and_then(|monitor| self.displayed(monitor));
                if let Some(target) = target
                    && target != workspace
                    && !self.is_scratchpad(workspace)
                {
                    self.move_window_to(window, target, None);
                    self.focused(window);
                }
            }
            _ => {}
        }
    }

    /// The app or the user maximized or restored a window.
    pub fn maximized_changed(&mut self, window: WindowId, maximized: bool) {
        let state = self.windows[window].state;
        match state {
            WindowState::Tiling | WindowState::Floating { .. } if maximized => {
                let on_top = self.config.fullscreen.shown_on_top;
                self.set_state(
                    window,
                    WindowState::Fullscreen {
                        maximized: true,
                        on_top,
                    },
                );
                self.windows[window].applied = Some(super::Placement::Maximized);
            }
            WindowState::Fullscreen {
                maximized: true, ..
            } if !maximized => {
                let previous = self.windows[window].prev_state.unwrap_or(Restored::Tiling);
                self.set_state(window, previous.into());
            }
            _ => {}
        }
    }

    pub fn title_changed(&mut self, window: WindowId, title: String) {
        self.windows[window].title = title.into();
    }

    /// Moves a window to another workspace. A tiled one goes where `beside`
    /// says, else it splits the workspace's focused tile.
    pub(super) fn move_window_to(
        &mut self,
        window: WindowId,
        target: WorkspaceId,
        beside: Option<Presel>,
    ) {
        let origin = self.windows[window].workspace;
        let tiled = self.workspaces[origin].tiling.contains(window);
        if self.windows[window].state != WindowState::Ignored {
            self.hand_over_focus(window);
        }
        if tiled {
            self.workspaces[origin].tiling.remove(window);
        }
        self.workspaces[origin].windows.retain(|id| *id != window);

        let from = self.workspaces[origin].monitor;
        let to = self.workspaces[target].monitor;
        if self.monitors[from].dpi != self.monitors[to].dpi {
            self.windows[window].min_size = (0, 0);
        }
        if from != to || self.is_scratchpad(origin) || self.is_scratchpad(target) {
            let area = self.area(target);
            let size = self.windows[window].floating_rect;
            self.windows[window].floating_rect = area.centered(size.w, size.h);
        }
        let entry = &mut self.windows[window];
        entry.workspace = target;
        entry.position = None;
        entry.applied = None;
        if tiled {
            let ratio = self.config.layout.default_split_ratio;
            let placed = beside.is_some_and(|beside| {
                let ws = &mut self.workspaces[target];
                let width = ws.column_width;
                ws.tiling
                    .insert_beside(beside.target, window, beside.side, ratio, width)
            });
            if !placed {
                // Beside the target's most recent window, which is not under
                // any cursor yet.
                self.tile(window, Neighbourhood::Startup);
            }
        }
        // It becomes the target's most recent window.
        self.workspaces[target].windows.insert(0, window);
        if self.windows[window].state.kind() == StateKind::Minimized {
            self.sink(window);
        }
        self.events.push(ModelEvent::LayoutChanged(origin));
        self.events.push(ModelEvent::LayoutChanged(target));
    }

    /// `wm-cycle-focus`: tiling, floating, fullscreen, minimized, tiling.
    pub fn cycle_focus(&mut self) {
        let Some(window) = self.focused_window() else {
            return;
        };
        let workspace = self.windows[window].workspace;
        let current = self.windows[window].state.kind();
        let next = |kind: StateKind| match kind {
            StateKind::Tiling => StateKind::Floating,
            StateKind::Floating => StateKind::Fullscreen,
            StateKind::Fullscreen => StateKind::Minimized,
            _ => StateKind::Tiling,
        };
        let mut kind = next(current);
        while kind != current {
            // Minimized windows cannot take focus.
            if kind != StateKind::Minimized
                && let Some(found) = self.workspaces[workspace]
                    .windows
                    .iter()
                    .copied()
                    .find(|id| self.windows[*id].state.kind() == kind)
            {
                return self.focus_window(found);
            }
            kind = next(kind);
        }
    }
}
