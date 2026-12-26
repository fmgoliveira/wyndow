//! Which overlays are on screen (T32, `docs/DESIGN.md#overlays`): the presel
//! indicator, the resize guide, the binding-mode pill and toasts. All sizes and
//! colours come from the theme's tokens.

use wyndow_core::config::Config;
use wyndow_core::config::value::Color;
use wyndow_core::geom::{Length, Point, Rect};
use wyndow_core::model::{Model, MonitorId};
use wyndow_platform::sign::{Anchor, Label, Rgba, Sign};

/// The binding mode that shows the resize guide.
const RESIZE: &str = "resize";

pub struct Toast {
    pub text: String,
    pub error: bool,
}

fn rgba(Color { r, g, b, a }: Color) -> Rgba {
    [r, g, b, a]
}

/// A token's pixels on a monitor: tokens are for 96 DPI.
fn scaled(model: &Model, monitor: MonitorId, length: Length) -> i32 {
    let dpi = model.monitors[monitor].dpi;
    length.to_px(model.monitors[monitor].work_area.w, dpi as f32 / 96.0)
}

/// A filled half of a tile with an edge around it.
pub(crate) fn indicator(model: &Model, rect: Rect) -> Option<Sign> {
    let monitor = model.monitor_for_rect(rect)?;
    let theme = &model.config().theme;
    let edge = scaled(model, monitor, theme.presel_edge).max(1);
    let accent = rgba(theme.color.accent);
    let sides = [
        Rect::new(rect.x, rect.y, rect.w, edge),
        Rect::new(rect.x, rect.bottom() - edge, rect.w, edge),
        Rect::new(rect.x, rect.y, edge, rect.h),
        Rect::new(rect.right() - edge, rect.y, edge, rect.h),
    ];
    let mut fills = vec![(rect, rgba(theme.presel_fill))];
    fills.extend(sides.map(|side| (side, accent)));
    Some(Sign::Rects { area: rect, fills })
}

fn label(
    model: &Model,
    monitor: MonitorId,
    anchor: Anchor,
    text: String,
    accent: Option<Color>,
) -> Sign {
    let theme = &model.config().theme;
    let scale = model.monitors[monitor].dpi as f32 / 96.0;
    let work = model.monitors[monitor].work_area;
    Sign::Label(Label {
        anchor,
        text,
        font: theme.text_family.clone(),
        size: theme.text_size.to_px(work.h, scale) as f32,
        height: scaled(model, monitor, theme.pill_height),
        max_width: work.w / 2,
        radius: scaled(model, monitor, theme.radius_overlay) as f32,
        background: rgba(theme.color.surface),
        foreground: rgba(theme.color.on_surface),
        accent: accent.map(rgba),
    })
}

/// Accent lines on the borders a resize would move, each with the first side's
/// share in a pill.
fn guide(model: &Model, signs: &mut Vec<Sign>) {
    for (line, share) in model.resize_borders() {
        let centre: Point = line.center();
        let Some(monitor) = model.monitor_at(centre) else {
            continue;
        };
        let theme = &model.config().theme;
        let thickness = scaled(model, monitor, theme.resize_guide).max(1);
        let area = if line.w == 0 {
            Rect::new(line.x - thickness / 2, line.y, thickness, line.h)
        } else {
            Rect::new(line.x, line.y - thickness / 2, line.w, thickness)
        };
        signs.push(Sign::Rects {
            area,
            fills: vec![(area, rgba(theme.color.accent))],
        });
        let text = format!("{:.0} %", share * 100.0);
        signs.push(label(model, monitor, Anchor::Centre(centre), text, None));
    }
}

/// Everything to show, given the active binding modes, any toast, and where a
/// window being dragged would go (T36).
pub fn wanted(
    model: &Model,
    modes: &[String],
    toast: Option<&Toast>,
    insert: Option<Rect>,
) -> Vec<Sign> {
    let config: &Config = model.config();
    let mut signs = Vec::new();
    if config.overlays.presel
        && !model.paused
        && let Some(rect) = model.presel_rect()
    {
        signs.extend(indicator(model, rect));
    }
    if let Some(rect) = insert {
        signs.extend(indicator(model, rect));
    }
    if config.overlays.resize_guide && !model.paused && modes.iter().any(|m| m == RESIZE) {
        guide(model, &mut signs);
    }
    let monitor = model.workspaces[model.focused_workspace()].monitor;
    let work = model.monitors[monitor].work_area;
    // The room around the pill and a toast: their own corner radius twice.
    let margin = 2 * scaled(model, monitor, config.theme.radius_overlay);
    if config.overlays.binding_mode_pill
        && let Some(mode) = modes.last()
    {
        let name = config
            .binding_modes
            .iter()
            .find(|of| of.name == *mode)
            .and_then(|of| of.display_name.clone())
            .unwrap_or_else(|| mode.clone());
        let anchor = Anchor::TopCentre(work, margin);
        signs.push(label(model, monitor, anchor, name, None));
    }
    if let Some(toast) = toast {
        let colors = &config.theme.color;
        let accent = if toast.error {
            colors.error
        } else {
            colors.accent
        };
        let anchor = Anchor::BottomRight(work, margin);
        signs.push(label(
            model,
            monitor,
            anchor,
            toast.text.clone(),
            Some(accent),
        ));
    }
    signs
}
