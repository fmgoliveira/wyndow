//! Which edge previews the scrolling strips want (T31, D8).

use wyndow_core::config::value::Color;
use wyndow_core::geom::Rect;
use wyndow_core::model::{Hwnd, Model};
use wyndow_platform::preview::Preview;
use wyndow_platform::window;

/// One for each partly visible column's windows, on the monitors where nothing
/// is `moving`.
pub fn wanted(model: &Model, moving: impl Fn(Hwnd) -> bool) -> Vec<Preview> {
    let Color { r, g, b, a } = model.config().theme.scroll_preview_scrim;
    let mut previews = Vec::new();
    for &monitor in &model.monitor_order {
        let Some(workspace) = model.displayed(monitor) else {
            continue;
        };
        let columns = model.partly_visible(workspace);
        let busy = model.workspaces[workspace]
            .windows
            .iter()
            .any(|id| moving(model.windows[*id].hwnd));
        if columns.is_empty() || busy {
            continue;
        }
        let work = model.monitors[monitor].work_area;
        for (id, logical) in columns {
            let hwnd = model.windows[id].hwnd;
            let Some(frame) = window::frame_bounds(hwnd) else {
                continue;
            };
            let x = logical.x.max(work.x);
            let w = logical.right().min(work.right()) - x;
            if w <= 0 {
                continue;
            }
            let area = Rect::new(x, logical.y, w, logical.h);
            // The same part of the window, which may be waiting elsewhere.
            let crop = Rect::new(
                frame.visual.x - frame.window.x + (x - logical.x),
                frame.visual.y - frame.window.y,
                w,
                logical.h,
            );
            previews.push(Preview {
                source: hwnd,
                area,
                crop,
                scrim: [r, g, b, a],
            });
        }
    }
    previews
}
