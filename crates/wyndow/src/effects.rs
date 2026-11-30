//! Which border, corners, transparency and title bar each managed window gets
//! (T19), applied only where they differ from what it has.

use std::collections::HashMap;

use wyndow_core::config::Config;
use wyndow_core::config::raw::CornerStyle;
use wyndow_core::config::value::Color;
use wyndow_core::layout::WindowId;
use wyndow_core::model::{Hwnd, Model, WindowState};
use wyndow_platform::dwm::Corner;
use wyndow_platform::restore::Guard;

use crate::motion::Motions;

/// How a window is dressed. `None` is the system's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Look {
    border: Option<(u8, u8, u8)>,
    corner: Option<Corner>,
    alpha: Option<u8>,
    hide_title_bar: bool,
}

fn rgb(color: Color) -> (u8, u8, u8) {
    (color.r, color.g, color.b)
}

/// Windows borders have no alpha: a translucent colour is mixed over `under`.
fn mixed(color: Color, under: Color) -> Color {
    let share = u32::from(color.a);
    let mix = |over: u8, under: u8| {
        ((u32::from(over) * share + u32::from(under) * (255 - share) + 127) / 255) as u8
    };
    Color {
        r: mix(color.r, under.r),
        g: mix(color.g, under.g),
        b: mix(color.b, under.b),
        a: u8::MAX,
    }
}

/// The border colour a window in `state` has, if it has one of ours.
pub fn border_color(config: &Config, state: WindowState, focused: bool) -> Option<(u8, u8, u8)> {
    look(config, state, focused).border
}

fn look(config: &Config, state: WindowState, focused: bool) -> Look {
    let theme = &config.theme;
    let (border, hide_title_bar, opacity) = if focused {
        let color = if matches!(state, WindowState::Floating { .. }) {
            mixed(theme.color.floating, theme.color.inactive)
        } else {
            theme.color.accent
        };
        (
            config.focused_border.then_some(rgb(color)),
            config.focused_hide_title_bar,
            theme.opacity_focused,
        )
    } else {
        (
            config.other_border.then_some(rgb(theme.color.inactive)),
            config.other_hide_title_bar,
            theme.opacity_unfocused,
        )
    };
    let corner = if focused {
        config.focused_corner
    } else {
        config.other_corner
    }
    .map(|style| match style {
        CornerStyle::Square => Corner::Square,
        CornerStyle::Rounded => Corner::Rounded,
        CornerStyle::SmallRounded => Corner::SmallRounded,
    });
    let alpha = (opacity < 1.0).then(|| (opacity.clamp(0.0, 1.0) * 255.0).round() as u8);
    Look {
        border,
        corner,
        alpha,
        hide_title_bar,
    }
}

#[derive(Default)]
pub struct Effects {
    applied: HashMap<Hwnd, Look>,
}

impl Effects {
    /// The window is gone or no longer ours; the guard has put it back.
    pub fn forget(&mut self, hwnd: Hwnd) {
        self.applied.remove(&hwnd);
    }

    /// Brings every managed window up to date. Returns those whose frame
    /// changed, which must be placed again.
    pub fn sync(
        &mut self,
        model: &Model,
        guard: &mut Guard,
        motion: &mut Motions,
    ) -> Vec<WindowId> {
        let focused = model.focused_window();
        let config = model.config();
        let mut reframed = Vec::new();
        for (id, window) in &model.windows {
            if window.state == WindowState::Ignored {
                continue;
            }
            let wanted = look(config, window.state, focused == Some(id));
            let had = self.applied.get(&window.hwnd).copied().unwrap_or_default();
            if wanted == had {
                continue;
            }
            let hwnd = window.hwnd;
            if wanted.border != had.border {
                // Only between two colours of ours is there something to fade.
                let faded = match (had.border, wanted.border) {
                    (Some(from), Some(to)) => motion.fade(config, hwnd, from, to),
                    _ => false,
                };
                if !faded {
                    motion.cancel_fade(hwnd);
                    guard.set_border(hwnd, wanted.border);
                }
            }
            if wanted.corner != had.corner {
                guard.set_corner(hwnd, wanted.corner);
            }
            if wanted.alpha != had.alpha {
                guard.set_opacity(hwnd, wanted.alpha);
            }
            if wanted.hide_title_bar != had.hide_title_bar
                && guard.set_title_bar(hwnd, !wanted.hide_title_bar)
            {
                reframed.push(id);
            }
            self.applied.insert(hwnd, wanted);
        }
        reframed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reference_config_dresses_focused_and_other_windows() {
        let text = include_str!("../../../docs/reference/glazewm-config.yaml");
        let config = wyndow_core::config::load(text).unwrap().config;
        let focused = look(&config, WindowState::Tiling, true);
        assert_eq!(focused.border, Some((0x8d, 0xbc, 0xff)));
        assert_eq!(
            look(&config, WindowState::Tiling, false).border,
            Some((0xa1, 0xa1, 0xa1))
        );
        // Corners off, 100 % opacity: nothing else is touched.
        assert_eq!(
            (focused.corner, focused.alpha, focused.hide_title_bar),
            (None, None, false)
        );
    }

    #[test]
    fn a_floating_border_mixes_accent_with_inactive() {
        let text = include_str!("../../../docs/reference/glazewm-config.yaml");
        let config = wyndow_core::config::load(text).unwrap().config;
        let floating = WindowState::Floating {
            centered: true,
            on_top: false,
        };
        // 60 % #8dbcff over #a1a1a1.
        assert_eq!(
            look(&config, floating, true).border,
            Some((0x95, 0xb1, 0xd9))
        );
    }

    #[test]
    fn corners_follow_each_focus_state() {
        let yaml = "window_effects:
  focused_window: {corner_style: {enabled: true, style: square}}
  other_windows: {corner_style: {enabled: true, style: small_rounded}}";
        let config = wyndow_core::config::load(yaml).unwrap().config;
        let corner = |focused| look(&config, WindowState::Tiling, focused).corner;
        assert_eq!(corner(true), Some(Corner::Square));
        assert_eq!(corner(false), Some(Corner::SmallRounded));
    }

    #[test]
    fn nothing_enabled_touches_nothing() {
        let config = wyndow_core::config::load("").unwrap().config;
        assert_eq!(look(&config, WindowState::Tiling, true), Look::default());
    }
}
