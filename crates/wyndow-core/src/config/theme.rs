//! Tokens: `docs/design/tokens.yaml`, then the values derived from the GlazeWM
//! keys, then the `theme:` overrides, with `$token` references resolved.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::Value;

use super::value::{Color, Curve, parse_duration, parse_fraction};
use super::{Errors, raw};
use crate::geom::Length;

const TOKENS: &str = include_str!("../../../../docs/design/tokens.yaml");

/// Event names of the `events` section, in a fixed order.
pub const EVENTS: [&str; 12] = [
    "window_open",
    "window_close",
    "window_move",
    "window_resize",
    "workspace_switch",
    "scroll",
    "scratchpad_in",
    "scratchpad_out",
    "focus_border",
    "overview_open",
    "overview_close",
    "gesture_settle",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EventAnim {
    pub style: Option<raw::SwitchStyle>,
    pub axis: Option<raw::SwitchAxis>,
    /// 0..=1, `workspace_switch` with `depth`.
    pub shade: f32,
    pub curve: Curve,
    /// `None` for springs, which run until they rest.
    pub duration: Option<Duration>,
    /// Scale and opacity at the start (open) or end (close).
    pub from: Option<(f32, f32)>,
    pub to: Option<(f32, f32)>,
}

/// The `gesture.*` tokens. Shares are 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GestureTokens {
    pub lock: f32,
    pub step: f32,
    pub commit: f32,
    /// Steps a second.
    pub flick: f32,
    pub speed_window: Duration,
    pub give: f32,
    pub catch_up: Duration,
    pub lost: Duration,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Colors {
    pub accent: Color,
    pub inactive: Color,
    pub urgent: Color,
    pub floating: Color,
    pub backdrop: Color,
    pub surface: Color,
    pub on_surface: Color,
    pub error: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub color: Colors,
    /// `None` is the native DWM border.
    pub border_width: Option<Length>,
    pub border_fade: Duration,
    pub corner_style: raw::CornerStyle,
    pub radius_overlay: Length,
    pub gap_inner: Length,
    /// Top, right, bottom, left.
    pub gap_outer: [Length; 4],
    pub gap_smart: bool,
    pub opacity_focused: f32,
    pub opacity_unfocused: f32,
    pub scroll_column_width: Length,
    pub scratchpad_size: [Length; 2],
    pub scratchpad_edge: raw::Edge,
    pub presel_fill: Color,
    pub presel_edge: Length,
    pub resize_guide: Length,
    pub pill_height: Length,
    pub toast_timeout: Duration,
    pub scroll_preview_scrim: Color,
    pub preview_backdrop: Color,
    /// The most of the work area's height a workspace takes in the preview.
    pub preview_row: Length,
    pub preview_gap: Length,
    pub preview_edge: Length,
    /// Between the previewed windows.
    pub preview_spacing: Length,
    pub preview_corners: raw::CornerStyle,
    pub gesture: GestureTokens,
    pub text_family: String,
    pub text_size: Length,
    pub spring_rest_px: f32,
    /// Indexed as [`EVENTS`].
    pub events: Vec<EventAnim>,
}

impl Theme {
    pub fn event(&self, name: &str) -> Option<&EventAnim> {
        let index = EVENTS.iter().position(|event| *event == name)?;
        self.events.get(index)
    }
}

/// The flat `group.name` token table.
struct Tokens {
    values: BTreeMap<String, Value>,
    events: BTreeMap<String, raw::EventAnimation>,
}

impl Tokens {
    fn embedded() -> Tokens {
        // The file is part of the binary; a test parses it.
        let document: BTreeMap<String, Value> =
            serde_yaml_ng::from_str(TOKENS).expect("embedded tokens.yaml is valid YAML");
        let mut values = BTreeMap::new();
        let mut events = BTreeMap::new();
        for (group, entries) in document {
            let Value::Object(entries) = entries else {
                continue;
            };
            for (name, value) in entries {
                if group == "events" {
                    let event = serde_json::from_value(value)
                        .expect("embedded tokens.yaml events are valid");
                    events.insert(name, event);
                } else {
                    values.insert(format!("{group}.{name}"), value);
                }
            }
        }
        Tokens { values, events }
    }

    /// The value of `name` with references followed. `<colour>@<percent>` keeps
    /// its suffix, applied by [`Tokens::color`].
    fn resolve(&self, name: &str, trail: &mut Vec<String>) -> Result<Value, String> {
        if trail.iter().any(|seen| seen == name) {
            trail.push(name.to_owned());
            return Err(format!("token cycle: {}", trail.join(" -> ")));
        }
        trail.push(name.to_owned());
        let value = self
            .values
            .get(name)
            .ok_or_else(|| format!("unknown token `{name}`"))?;
        let result = self.deref(value, trail);
        trail.pop();
        result
    }

    fn deref(&self, value: &Value, trail: &mut Vec<String>) -> Result<Value, String> {
        match value {
            Value::String(text) if text.starts_with('$') => {
                let (name, alpha) = match text[1..].split_once('@') {
                    Some((name, alpha)) => (name, Some(alpha)),
                    None => (&text[1..], None),
                };
                let target = self.resolve(name, trail)?;
                match alpha {
                    None => Ok(target),
                    Some(alpha) => match target {
                        Value::String(base) => Ok(Value::String(format!("{base}@{alpha}"))),
                        _ => Err(format!("`${name}` is not a colour")),
                    },
                }
            }
            Value::Array(items) => items
                .iter()
                .map(|item| self.deref(item, trail))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array),
            other => Ok(other.clone()),
        }
    }

    fn get(&self, name: &str) -> Result<Value, String> {
        self.resolve(name, &mut Vec::new())
    }
}

/// `#rrggbb[aa]`, `black`, optionally followed by `@<percent>` once or more.
pub fn parse_color(text: &str) -> Option<Color> {
    let mut parts = text.trim().split('@');
    let base = parts.next()?.trim();
    // `tokens.yaml` writes colours as hex; DESIGN.md describes some as black.
    let mut color = Color::from_hex(base)?;
    for part in parts {
        let percent: f32 = part.trim().strip_suffix('%')?.trim().parse().ok()?;
        if !(0.0..=100.0).contains(&percent) {
            return None;
        }
        color = color.with_alpha_percent(percent);
    }
    Some(color)
}

fn as_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

struct Reader<'a> {
    tokens: &'a Tokens,
    errors: &'a mut Errors,
}

impl Reader<'_> {
    fn read<T>(
        &mut self,
        name: &str,
        expected: &str,
        fallback: T,
        parse: impl FnOnce(&Value) -> Option<T>,
    ) -> T {
        match self.tokens.get(name) {
            Ok(value) => parse(&value).unwrap_or_else(|| {
                self.errors
                    .push(format!("theme.{name}"), format!("expected {expected}"));
                fallback
            }),
            Err(message) => {
                self.errors.push(format!("theme.{name}"), message);
                fallback
            }
        }
    }

    fn color(&mut self, name: &str) -> Color {
        let fallback = Color {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        };
        self.read(name, "a colour", fallback, |value| {
            parse_color(value.as_str()?)
        })
    }

    fn length(&mut self, name: &str) -> Length {
        self.read(name, "a length", Length::Px(0.0), |value| {
            as_text(value)?.parse().ok()
        })
    }

    fn duration(&mut self, name: &str) -> Duration {
        self.read(name, "a duration", Duration::ZERO, |value| {
            parse_duration(&as_text(value)?)
        })
    }

    fn fraction(&mut self, name: &str) -> f32 {
        self.read(name, "a percentage", 1.0, |value| {
            parse_fraction(&as_text(value)?)
        })
    }

    fn curve_value(&mut self, path: &str, value: &Value) -> Option<Curve> {
        let result = match value {
            Value::Array(items) => {
                let numbers: Vec<f64> = items.iter().filter_map(Value::as_f64).collect();
                if numbers.len() == items.len() {
                    Curve::bezier(&numbers)
                } else {
                    Err("expected 4 numbers".into())
                }
            }
            Value::Object(map) => {
                let stiffness = map.get("stiffness").and_then(Value::as_f64);
                let damping = map.get("damping").and_then(Value::as_f64);
                match (stiffness, damping) {
                    (Some(stiffness), Some(damping)) => Curve::spring(stiffness, damping),
                    _ => Err("a spring needs `stiffness` and `damping`".into()),
                }
            }
            Value::String(name) => {
                let name = name.strip_prefix('$').unwrap_or(name);
                let token = if name.contains('.') {
                    name.to_owned()
                } else {
                    format!("curve.{name}")
                };
                match self.tokens.get(&token) {
                    // A curve token must hold a value, not another name.
                    Ok(Value::String(_)) => Err(format!("`{token}` is not a curve")),
                    Ok(target) => return self.curve_value(path, &target),
                    Err(message) => Err(message),
                }
            }
            _ => Err("expected 4 numbers".into()),
        };
        match result {
            Ok(curve) => Some(curve),
            Err(message) => {
                self.errors.push(path.to_owned(), message);
                None
            }
        }
    }

    fn event_duration(&mut self, path: &str, text: &str) -> Option<Duration> {
        if let Some(duration) = parse_duration(text) {
            return Some(duration);
        }
        let token = match text.strip_prefix('$') {
            Some(name) => name.to_owned(),
            None => format!("duration.{text}"),
        };
        let parsed = self
            .tokens
            .get(&token)
            .ok()
            .and_then(|value| parse_duration(&as_text(&value)?));
        if parsed.is_none() {
            self.errors
                .push(path.to_owned(), format!("`{text}` is not a duration"));
        }
        parsed
    }
}

/// The GlazeWM keys that feed tokens.
fn derived(config: &raw::Config) -> Vec<(&'static str, Value)> {
    let mut values = Vec::new();
    let focused = &config.window_effects.focused_window;
    let other = &config.window_effects.other_windows;
    if let Some(color) = &focused.border.color {
        values.push(("color.accent", Value::String(color.clone())));
    }
    if let Some(color) = &other.border.color {
        values.push(("color.inactive", Value::String(color.clone())));
    }
    if let Some(gap) = &config.gaps.inner_gap {
        values.push(("gap.inner", Value::String(gap.text())));
    }
    if focused.corner_style.enabled
        && let Some(style) = focused.corner_style.style
    {
        let name = match style {
            raw::CornerStyle::Square => "square",
            raw::CornerStyle::Rounded => "rounded",
            raw::CornerStyle::SmallRounded => "small_rounded",
        };
        values.push(("corner.style", Value::String(name.into())));
    }
    for (token, effect) in [("opacity.focused", focused), ("opacity.unfocused", other)] {
        if effect.transparency.enabled
            && let Some(opacity) = &effect.transparency.opacity
        {
            values.push((token, Value::String(opacity.text())));
        }
    }
    values
}

pub(super) fn build(
    config: &raw::Config,
    errors: &mut Errors,
    warnings: &mut Vec<String>,
) -> Theme {
    let mut tokens = Tokens::embedded();
    for (name, value) in derived(config) {
        tokens.values.insert(name.to_owned(), value);
    }
    for (name, value) in &config.theme {
        if tokens.values.contains_key(name) {
            tokens.values.insert(name.clone(), value.clone());
        } else {
            warnings.push(format!("theme.{name}: unknown token, ignored"));
        }
    }

    // `gaps.outer_gap` is per side; the token is one value for all sides.
    let outer_from_gaps = config
        .gaps
        .outer_gap
        .as_ref()
        .filter(|_| !config.theme.contains_key("gap.outer"));

    // Check every token, including ones no field below reads, for cycles.
    let names: Vec<String> = tokens.values.keys().cloned().collect();
    for name in &names {
        if let Err(message) = tokens.get(name) {
            errors.push(format!("theme.{name}"), message);
        }
    }
    let events_defaults = std::mem::take(&mut tokens.events);

    let mut read = Reader {
        tokens: &tokens,
        errors,
    };

    let color = Colors {
        accent: read.color("color.accent"),
        inactive: read.color("color.inactive"),
        urgent: read.color("color.urgent"),
        floating: read.color("color.floating"),
        backdrop: read.color("color.backdrop"),
        surface: read.color("color.surface"),
        on_surface: read.color("color.on_surface"),
        error: read.color("color.error"),
    };

    let border_width =
        read.read(
            "border.width",
            "`native` or a length",
            None,
            |value| match as_text(value)?.as_str() {
                "native" => Some(None),
                text => text.parse().ok().map(Some),
            },
        );

    let gap_outer = match outer_from_gaps {
        Some(outer) => {
            let default = read.length("gap.outer");
            [
                ("top", &outer.top),
                ("right", &outer.right),
                ("bottom", &outer.bottom),
                ("left", &outer.left),
            ]
            .map(|(side, value)| match value {
                None => default,
                Some(value) => value.text().parse().unwrap_or_else(|()| {
                    read.errors
                        .push(format!("gaps.outer_gap.{side}"), "expected a length");
                    default
                }),
            })
        }
        None => [read.length("gap.outer"); 4],
    };

    let scratchpad_size = read.read(
        "scratchpad.size",
        "[width, height]",
        [Length::Percent(70.0); 2],
        |value| {
            let items = value.as_array()?;
            let [width, height] = items.as_slice() else {
                return None;
            };
            Some([
                as_text(width)?.parse().ok()?,
                as_text(height)?.parse().ok()?,
            ])
        },
    );

    let mut events = Vec::with_capacity(EVENTS.len());
    for name in EVENTS {
        let mut spec = events_defaults.get(name).cloned().unwrap_or_default();
        if let Some(user) = config.animations.events.get(name) {
            // A user curve replaces the default duration too: a spring has none.
            spec.style = user.style.or(spec.style);
            spec.axis = user.axis.or(spec.axis);
            spec.shade = user.shade.or(spec.shade);
            spec.curve = user.curve.clone().or(spec.curve);
            spec.duration = user.duration.clone().or(spec.duration);
            spec.from = user.from.or(spec.from);
            spec.to = user.to.or(spec.to);
        }
        let path = |field: &str| format!("animations.events.{name}.{field}");
        let curve = spec
            .curve
            .as_ref()
            .and_then(|value| read.curve_value(&path("curve"), value))
            .unwrap_or(Curve::Bezier([0.0, 0.0, 1.0, 1.0]));
        let duration = match (&curve, &spec.duration) {
            (Curve::Spring { .. }, _) | (_, None) => None,
            (Curve::Bezier(_), Some(text)) => read.event_duration(&path("duration"), &text.text()),
        };
        if matches!(curve, Curve::Bezier(_)) && duration.is_none() && spec.duration.is_none() {
            read.errors
                .push(path("duration"), "a bezier curve needs a duration");
        }
        let keyframe = |frame: Option<raw::Keyframe>| {
            frame.map(|frame| {
                (
                    frame.scale.unwrap_or(1.0) as f32,
                    frame.opacity.unwrap_or(1.0) as f32,
                )
            })
        };
        events.push(EventAnim {
            style: spec.style,
            axis: spec.axis,
            shade: spec.shade.unwrap_or(0.0).clamp(0.0, 1.0) as f32,
            curve,
            duration,
            from: keyframe(spec.from),
            to: keyframe(spec.to),
        });
    }
    for name in config.animations.events.keys() {
        if !EVENTS.contains(&name.as_str()) {
            warnings.push(format!("animations.events.{name}: unknown event, ignored"));
        }
    }

    Theme {
        color,
        border_width,
        border_fade: read.duration("border.fade_ms"),
        corner_style: read.read(
            "corner.style",
            "square, rounded or small_rounded",
            raw::CornerStyle::Rounded,
            |value| serde_json::from_value(value.clone()).ok(),
        ),
        radius_overlay: read.length("radius.overlay"),
        gap_inner: read.length("gap.inner"),
        gap_outer,
        gap_smart: read.read("gap.smart", "true or false", false, Value::as_bool),
        opacity_focused: read.fraction("opacity.focused"),
        opacity_unfocused: read.fraction("opacity.unfocused"),
        scroll_column_width: read.length("scroll.column_width"),
        scratchpad_size,
        scratchpad_edge: read.read(
            "scratchpad.edge",
            "top, bottom, left, right or center",
            raw::Edge::Top,
            |value| serde_json::from_value(value.clone()).ok(),
        ),
        presel_fill: read.color("overlay.presel_fill"),
        presel_edge: read.length("overlay.presel_edge"),
        resize_guide: read.length("overlay.resize_guide"),
        pill_height: read.length("overlay.pill_height"),
        toast_timeout: read.duration("overlay.toast_timeout"),
        gesture: GestureTokens {
            lock: read.fraction("gesture.lock"),
            step: read.fraction("gesture.step"),
            commit: read.fraction("gesture.commit"),
            flick: read.read("gesture.flick", "a number above 0", 1.0, |value| {
                value.as_f64().filter(|n| *n > 0.0).map(|n| n as f32)
            }),
            speed_window: read.duration("gesture.speed_window"),
            give: read.fraction("gesture.give"),
            catch_up: read.duration("gesture.catch_up"),
            lost: read.duration("gesture.lost"),
        },
        scroll_preview_scrim: read.color("overlay.scroll_preview_scrim"),
        preview_backdrop: read.color("overlay.preview_backdrop"),
        preview_row: read.length("overlay.preview_row"),
        preview_gap: read.length("overlay.preview_gap"),
        preview_edge: read.length("overlay.preview_edge"),
        preview_spacing: read.length("overlay.preview_spacing"),
        preview_corners: read.read(
            "overlay.preview_corners",
            "square, rounded or small_rounded",
            raw::CornerStyle::Rounded,
            |value| serde_json::from_value(value.clone()).ok(),
        ),
        text_family: read.read("text.family", "a font name", String::new(), as_text),
        text_size: read.length("text.size"),
        spring_rest_px: read.read("spring.rest_px", "a number", 0.5, |value| {
            value.as_f64().map(|number| number as f32)
        }),
        events,
    }
}
