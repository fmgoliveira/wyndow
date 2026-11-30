//! Which windows get a thick border, and how it looks (T35).

use wyndow_core::config::Config;
use wyndow_core::config::raw::CornerStyle;
use wyndow_core::layout::WindowId;
use wyndow_core::model::{Hwnd, Model, WindowState};
use wyndow_platform::border::Border;
use wyndow_platform::window;

use crate::effects;

/// The corner radii Windows 11 draws, at 96 DPI.
const ROUNDED: f32 = 8.0;
const SMALL_ROUNDED: f32 = 4.0;

/// `border.width` in pixels on a window's monitor; `None` for the native one.
fn width(model: &Model, id: WindowId) -> Option<i32> {
    let workspace = model.windows.get(id)?.workspace;
    let monitor = &model.monitors[model.workspaces.get(workspace)?.monitor];
    let width = model.config().theme.border_width?;
    Some(width.to_px(monitor.work_area.w, monitor.dpi as f32 / 96.0)).filter(|width| *width > 0)
}

fn radius(config: &Config, focused: bool, scale: f32) -> i32 {
    let own = if focused {
        config.focused_corner
    } else {
        config.other_corner
    };
    let radius = match own.unwrap_or(config.theme.corner_style) {
        CornerStyle::Square => 0.0,
        CornerStyle::Rounded => ROUNDED,
        CornerStyle::SmallRounded => SMALL_ROUNDED,
    };
    (radius * scale).round() as i32
}

/// A window's border colour and width, for the proxy that stands in for it.
pub fn of(model: &Model, hwnd: Hwnd) -> Option<((u8, u8, u8), i32)> {
    let id = model.window_by_hwnd(hwnd)?;
    let width = width(model, id)?;
    let focused = model.focused_window() == Some(id);
    let color = effects::border_color(model.config(), model.windows[id].state, focused)?;
    Some((color, width))
}

/// One per window on screen that is tiled or floating and not `moving`.
pub fn wanted(model: &Model, moving: impl Fn(Hwnd) -> bool) -> Vec<Border> {
    let mut borders = Vec::new();
    for (id, entry) in &model.windows {
        if !matches!(
            entry.state,
            WindowState::Tiling | WindowState::Floating { .. }
        ) || !model.is_displayed(entry.workspace)
            || model.is_cloaked(id)
            || model.is_pending(id)
            || moving(entry.hwnd)
        {
            continue;
        }
        let Some((color, width)) = of(model, entry.hwnd) else {
            continue;
        };
        let Some(frame) = window::frame_bounds(entry.hwnd) else {
            continue;
        };
        let monitor = &model.monitors[model.workspaces[entry.workspace].monitor];
        let focused = model.focused_window() == Some(id);
        borders.push(Border {
            target: entry.hwnd,
            rect: frame.visual,
            color: [color.0, color.1, color.2, u8::MAX],
            width,
            radius: radius(model.config(), focused, monitor.dpi as f32 / 96.0),
        });
    }
    borders
}
