//! What the workspace preview shows (T40): the active workspaces of one
//! monitor, top to bottom, the displayed one framed.

use wyndow_core::anim::Motion;
use wyndow_core::config::raw::CornerStyle;
use wyndow_core::config::value::Color;
use wyndow_core::geom::{Length, Rect};
use wyndow_core::model::{Model, MonitorId, Placement, WindowState, WorkspaceId};
use wyndow_core::preview::{arrange, zoomed};
use wyndow_platform::composition;
use wyndow_platform::dwm::Corner;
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

/// `None` appears or goes at once.
fn motion(model: &Model, event: &str) -> Option<Motion> {
    let config = model.config();
    config
        .animations_enabled
        .unwrap_or_else(composition::system_animations_enabled)
        .then(|| config.theme.event(event))
        .flatten()
        .and_then(Motion::of)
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
    let config = model.config();
    let theme = &config.theme;
    let scale = model.monitors[monitor].dpi as f32 / 96.0;
    let pixels = |length: Length| length.to_px(area.h, scale);
    let edge = pixels(theme.preview_edge).max(0);
    // Between windows, and around them inside their card.
    let spacing = pixels(theme.preview_spacing).max(0);
    let height = theme.preview_row.to_px(1000, 1.0) as f32 / 1000.0;
    let arranged = arrange(area, &rows, height, pixels(theme.preview_gap));
    let grown =
        |rect: Rect, by: i32| Rect::new(rect.x - by, rect.y - by, rect.w + 2 * by, rect.h + 2 * by);
    let mut cards = Vec::new();
    let mut current = Rect::new(0, 0, area.w, area.h);
    for (&screen, &id) in arranged.screens.iter().zip(&workspaces) {
        let card = grown(screen, spacing / 2);
        if id == shown {
            current = screen;
        }
        // A ring in the accent colour behind the displayed one.
        if id == shown && edge > 0 {
            cards.push((grown(card, edge), rgb(theme.color.accent)));
        }
        cards.push((card, rgb(theme.color.surface)));
    }
    let tint = theme.preview_backdrop;
    Some(Overview {
        area,
        tint: (rgb(tint), tint.a),
        blur: config.overlays.workspace_preview.blur,
        corner: match theme.preview_corners {
            CornerStyle::Square => Corner::Square,
            CornerStyle::Rounded => Corner::Rounded,
            CornerStyle::SmallRounded => Corner::SmallRounded,
        },
        cards,
        screen: current,
        starts: arranged
            .tiles
            .iter()
            .map(|tile| {
                // A window on screen starts where it is, whole pixels and all.
                let own = rows
                    .iter()
                    .zip(&workspaces)
                    .filter(|(_, id)| **id == shown)
                    .flat_map(|(row, _)| row)
                    .find(|(hwnd, _)| *hwnd == tile.window)
                    .map(|(_, rect)| {
                        let part = tile.part.shown;
                        Rect::new(
                            rect.x - area.x + part.x,
                            rect.y - area.y + part.y,
                            part.w,
                            part.h,
                        )
                    });
                own.unwrap_or_else(|| zoomed(tile.rect, current, (area.w, area.h)))
            })
            .collect(),
        opening: motion(model, "overview_open"),
        closing: motion(model, "overview_close"),
        thumbnails: arranged
            .tiles
            .iter()
            .map(|tile| {
                // Never inset to nothing.
                let by = (spacing / 2).min(tile.rect.w.min(tile.rect.h) / 4);
                (tile.window, grown(tile.rect, -by), tile.part)
            })
            .collect(),
    })
}
