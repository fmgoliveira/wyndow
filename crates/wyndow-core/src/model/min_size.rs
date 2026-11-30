//! Windows that refuse to be as small as their tile (T17). The platform reports
//! what a window really became; the layout then works around it.

use smallvec::SmallVec;

use super::{Effect, Hwnd, Model, ModelEvent, StateKind, WindowState, Workspace, WorkspaceId};
use crate::geom::Rect;
use crate::layout::WindowId;

impl Model {
    /// A tiled window ended up `actual` when asked to be `asked`. True if that
    /// taught the layout something, so it must be applied again.
    pub fn placed_larger(&mut self, hwnd: Hwnd, asked: (i32, i32), actual: (i32, i32)) -> bool {
        let Some(id) = self.window_by_hwnd(hwnd) else {
            return false;
        };
        let entry = &mut self.windows[id];
        if entry.state != WindowState::Tiling {
            return false;
        }
        let mut min = entry.min_size;
        if actual.0 > asked.0 {
            min.0 = min.0.max(actual.0);
        }
        if actual.1 > asked.1 {
            min.1 = min.1.max(actual.1);
        }
        if min == entry.min_size {
            return false;
        }
        entry.min_size = min;
        let workspace = entry.workspace;
        self.events.push(ModelEvent::LayoutChanged(workspace));
        true
    }

    pub(super) fn forget_min(&mut self, window: WindowId, width: bool, height: bool) {
        let min = &mut self.windows[window].min_size;
        if width {
            min.0 = 0;
        }
        if height {
            min.1 = 0;
        }
    }

    /// Tells each tree its windows' minimums. Where two sides of a split cannot
    /// both have theirs, the newest window involved floats.
    pub(super) fn apply_min_sizes(&mut self) {
        let workspaces: SmallVec<[WorkspaceId; 16]> = self.workspaces.keys().collect();
        for workspace in workspaces {
            let Workspace {
                tiling, windows, ..
            } = &mut self.workspaces[workspace];
            for id in windows {
                tiling.set_min(*id, self.windows[*id].min_size);
            }
            if !self.is_displayed(workspace) {
                continue;
            }
            let monitor = self.workspaces[workspace].monitor;
            let area = self.monitors[monitor].work_area;
            let gaps = self.gaps(monitor);
            loop {
                let newest = self.workspaces[workspace]
                    .tiling
                    .conflict(area, &gaps)
                    .into_iter()
                    .max_by_key(|id| self.windows[*id].serial);
                let Some(newest) = newest else { break };
                self.float_too_large(newest, gaps.inside(area));
            }
        }
    }

    fn float_too_large(&mut self, window: WindowId, area: Rect) {
        let (min_w, min_h) = self.windows[window].min_size;
        let entry = &self.windows[window];
        let (w, h) = (
            entry.floating_rect.w.max(min_w),
            entry.floating_rect.h.max(min_h),
        );
        self.windows[window].floating_rect = area.centered(w, h);
        let on_top = self.config.floating.shown_on_top;
        let hwnd = self.windows[window].hwnd;
        self.set_state(
            window,
            WindowState::Floating {
                centered: true,
                on_top,
            },
        );
        debug_assert_eq!(self.windows[window].state.kind(), StateKind::Floating);
        self.actions.push(Effect::TooSmallTile(hwnd));
    }
}
