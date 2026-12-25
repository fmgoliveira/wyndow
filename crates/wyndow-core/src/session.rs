//! Which window is on which workspace, so that a restart puts each one back
//! (T42). The platform keeps this in a memory-mapped file.

use smallvec::SmallVec;

use crate::layout::{Tiling, WindowId};
use crate::model::{Hwnd, Model, Restored, WindowState, Workspace, WorkspaceId};

/// The order of a window that holds no tile.
pub const NO_ORDER: u16 = u16::MAX;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SavedWorkspace {
    /// [`workspace_hash`] or [`scratchpad_hash`] of its name.
    pub name: u64,
    /// [`hash`] of its monitor's device name.
    pub monitor: u64,
    pub displayed: bool,
    pub focused: bool,
    pub scroll: bool,
    pub scratchpad: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SavedWindow {
    pub hwnd: Hwnd,
    /// With `started`, tells this window from a later one with its handle.
    /// Zero until the caller fills them in.
    pub pid: u32,
    pub started: u64,
    pub workspace: u64,
    /// Its place among the tiles of its workspace.
    pub order: u16,
    pub floating: bool,
}

#[derive(Debug, Default)]
pub struct Session {
    pub workspaces: Vec<SavedWorkspace>,
    pub windows: Vec<SavedWindow>,
}

impl Session {
    pub fn is_empty(&self) -> bool {
        self.workspaces.is_empty() && self.windows.is_empty()
    }
}

/// 64-bit FNV-1a. Never zero, which marks a free slot.
fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes
        .into_iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
        .max(1)
}

pub fn hash(text: &str) -> u64 {
    fnv(text.bytes())
}

pub fn workspace_hash(name: &str) -> u64 {
    hash(name)
}

/// A scratchpad may have the name of a workspace: 0xff is in no UTF-8 text.
pub fn scratchpad_hash(name: &str) -> u64 {
    fnv(std::iter::once(0xff).chain(name.bytes()))
}

fn name_hash(workspace: &Workspace) -> u64 {
    if workspace.scratchpad {
        scratchpad_hash(&workspace.name)
    } else {
        workspace_hash(&workspace.name)
    }
}

/// Fills `out` from the model. It reuses the buffers of `out`.
pub fn snapshot(model: &Model, out: &mut Session) {
    out.workspaces.clear();
    out.windows.clear();
    // A scratchpad is not shown again, so what counts is what is behind it.
    let focused = model.underlying(model.focused_workspace());
    for (id, workspace) in &model.workspaces {
        let name = name_hash(workspace);
        let Some(monitor) = model.monitors.get(workspace.monitor) else {
            continue;
        };
        out.workspaces.push(SavedWorkspace {
            name,
            monitor: hash(&monitor.device),
            displayed: !workspace.scratchpad && model.displayed(workspace.monitor) == Some(id),
            focused: id == focused,
            scroll: workspace.tiling.strip().is_some(),
            scratchpad: workspace.scratchpad,
        });
        let tiles = tiles(&workspace.tiling);
        for window in &workspace.windows {
            let entry = &model.windows[*window];
            if entry.state == WindowState::Ignored {
                continue;
            }
            out.windows.push(SavedWindow {
                hwnd: entry.hwnd,
                pid: 0,
                started: 0,
                workspace: name,
                order: order(&tiles, *window),
                floating: matches!(
                    entry.state,
                    WindowState::Floating { .. }
                        | WindowState::Minimized {
                            prev: Restored::Floating { .. }
                        }
                ),
            });
        }
    }
}

/// The tiled windows, in order. Allocates past 32 of them.
fn tiles(tiling: &Tiling) -> SmallVec<[WindowId; 32]> {
    match tiling {
        Tiling::Tree(tree) => tree.windows(),
        Tiling::Strip(strip) => strip.windows(),
    }
}

fn order(tiles: &[WindowId], window: WindowId) -> u16 {
    tiles
        .iter()
        .position(|id| *id == window)
        .and_then(|at| u16::try_from(at).ok())
        .unwrap_or(NO_ORDER)
}

/// A recorded window that is still open, and where it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Adoption {
    pub hwnd: Hwnd,
    pub workspace: WorkspaceId,
    pub floating: bool,
}

/// The recorded windows that are still the same ones, in the order to manage
/// them. `identity` is the process id and start time of a window that exists.
/// Call after [`Model::restore_workspaces`].
pub fn adoptions(
    model: &Model,
    saved: &Session,
    mut identity: impl FnMut(Hwnd) -> Option<(u32, u64)>,
) -> Vec<Adoption> {
    let mut found: Vec<(u64, u16, Adoption)> = saved
        .windows
        .iter()
        .filter(|window| identity(window.hwnd) == Some((window.pid, window.started)))
        .filter_map(|window| {
            let adoption = Adoption {
                hwnd: window.hwnd,
                workspace: model.restored_workspace(window.workspace)?,
                floating: window.floating,
            };
            Some((window.workspace, window.order, adoption))
        })
        .collect();
    found.sort_by_key(|(workspace, order, _)| (*workspace, *order));
    found.into_iter().map(|(_, _, adoption)| adoption).collect()
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
