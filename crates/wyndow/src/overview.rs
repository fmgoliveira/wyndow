//! What the workspace preview shows (T40): the active workspaces of one
//! monitor, top to bottom, the displayed one framed.

use wyndow_core::config::value::Color;
use wyndow_core::geom::Rect;
use wyndow_core::model::{Model, MonitorId, Placement, WindowState, WorkspaceId};
use wyndow_core::preview::arrange;
use wyndow_platform::overview::Overview;

fn rgb(Color { r, g, b, .. }: Color) -> (u8, u8, u8) {
    (r, g, b)
}

/// A workspace's windows where its screen would have them: the tiled ones
/// first, then those over them.
fn windows(model: &Model, workspace: WorkspaceId) -> Vec<(wyndow_core::model::Hwnd, Rect)> {
    let ws = &model.workspaces[workspace];
    let monitor = &model.monitors[ws.monitor];
    let tiled = model.tiled_rects(workspace);
    let mut all: Vec<_> = tiled
        .iter()
        .map(|&(id, rect)| (model.windows[id].hwnd, rect))
        .collect();
    // Most recently focused is first, and is drawn last.
    for &id in ws.windows.iter().rev() {
        let window = &model.windows[id];
        let rect = match window.state {
            _ if model.is_pending(id) => continue,
            WindowState::Floating { .. } => match model.applied(id) {
                Some(Placement::Rect(rect)) => rect,
                _ => continue,
            },
            WindowState::Fullscreen { .. } => monitor.work_area,
            _ => continue,
        };
        all.push((window.hwnd, rect));
    }
    all
}

pub fn wanted(model: &Model, monitor: MonitorId) -> Option<Overview> {
    let area = model.monitors.get(monitor)?.work_area;
    let shown = model.displayed(monitor)?;
    let workspaces: Vec<WorkspaceId> = model
        .sorted_workspaces()
        .into_iter()
        .filter(|id| model.workspaces[*id].monitor == monitor)
        .collect();
    let rows: Vec<_> = workspaces.iter().map(|&id| windows(model, id)).collect();
    let theme = &model.config().theme;
    let scale = model.monitors[monitor].dpi as f32 / 96.0;
    let gap = theme.preview_gap.to_px(area.h, scale);
    let edge = theme.preview_edge.to_px(area.h, scale).max(1);
    let height = theme.preview_row.to_px(1000, 1.0) as f32 / 1000.0;
    let arranged = arrange(area, &rows, height, gap);
    let mut fills = vec![(Rect::new(0, 0, area.w, area.h), rgb(theme.preview_backdrop))];
    for (&screen, &id) in arranged.screens.iter().zip(&workspaces) {
        if id == shown {
            let frame = Rect::new(
                screen.x - edge,
                screen.y - edge,
                screen.w + 2 * edge,
                screen.h + 2 * edge,
            );
            fills.push((frame, rgb(theme.color.accent)));
        }
        fills.push((screen, rgb(theme.color.surface)));
    }
    Some(Overview {
        area,
        fills,
        thumbnails: arranged
            .tiles
            .iter()
            .map(|tile| (tile.window, tile.rect, tile.part))
            .collect(),
    })
}
