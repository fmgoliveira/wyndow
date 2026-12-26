//! Loading `config.yaml`: parse the whole file, validate it, and only then hand
//! out a [`Config`] (D12). The raw key types are in [`raw`].

pub mod fallback;
pub mod path;
pub mod raw;
pub mod schema;
pub mod theme;
pub mod value;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::command::{Command, ParseError};
use crate::gesture::Setup;
use crate::rules::{Matcher, Pattern, WindowRule};
pub use theme::Theme;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// Key path such as `workspaces[2].name`; empty for a syntax error.
    pub path: String,
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            f.write_str(&self.message)
        } else {
            write!(f, "{}: {}", self.path, self.message)
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Errors(Vec<Error>);

impl Errors {
    fn push(&mut self, path: impl Into<String>, message: impl Into<String>) {
        let error = Error {
            path: path.into(),
            message: message.into(),
        };
        // A bad token is reported once even when several readers use it.
        if !self.0.contains(&error) {
            self.0.push(error);
        }
    }
}

pub type Commands = Arc<[Command]>;

#[derive(Debug)]
pub struct General {
    pub startup_commands: Commands,
    pub shutdown_commands: Commands,
    pub config_reload_commands: Commands,
    pub focus_follows_cursor: bool,
    pub toggle_workspace_on_refocus: bool,
    pub cursor_jump: bool,
    pub cursor_jump_trigger: raw::CursorJumpTrigger,
    pub show_all_in_taskbar: bool,
    pub hold_duration_ms: u32,
    pub restore_workspaces: bool,
    pub bind_workspaces: bool,
}

/// One monitor a workspace may be bound to (T50). Text is in lower case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MonitorRef {
    /// Counted from 0, left to right then top to bottom.
    Position(u32),
    Primary,
    Internal,
    /// A part of the device path.
    Id(String),
    /// `nth` counts from 1 among monitors of that name.
    Name {
        name: String,
        nth: u32,
    },
}

impl MonitorRef {
    fn parse(text: &str) -> Option<MonitorRef> {
        let text = text.trim().to_lowercase();
        if let Some(id) = text.strip_prefix("id:") {
            return (!id.is_empty()).then(|| MonitorRef::Id(id.to_owned()));
        }
        match text.as_str() {
            "" => None,
            "primary" => Some(MonitorRef::Primary),
            "internal" => Some(MonitorRef::Internal),
            _ => {
                let (name, nth) = match text.rsplit_once('#') {
                    Some((name, nth)) if nth.parse::<u32>().is_ok() => {
                        (name.trim_end(), nth.parse().unwrap_or(0))
                    }
                    _ => (text.as_str(), 1),
                };
                (!name.is_empty() && nth > 0).then(|| MonitorRef::Name {
                    name: name.to_owned(),
                    nth,
                })
            }
        }
    }
}

#[derive(Debug)]
pub struct WorkspaceConfig {
    pub name: String,
    pub display_name: Option<String>,
    /// In order of preference; empty when unbound.
    pub bind_to_monitor: Vec<MonitorRef>,
    pub keep_alive: bool,
    pub layout: raw::WorkspaceLayout,
    pub column_width: f32,
    pub center_focused: raw::CenterFocused,
    pub expand_lone_window: bool,
}

#[derive(Debug)]
pub struct Keybinding {
    /// Key strings as written, e.g. `lwin+shift+left`.
    pub bindings: Vec<String>,
    pub commands: Commands,
}

#[derive(Debug)]
pub struct BindingMode {
    pub name: String,
    pub display_name: Option<String>,
    pub keybindings: Vec<Keybinding>,
}

/// `window_behavior.settle`, or a rule's `settle` command over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settle {
    pub ms: u32,
    pub max_ms: u32,
    pub enforce_ms: u32,
    pub enforce_retries: u32,
}

impl Settle {
    pub fn with(self, args: crate::command::SettleArgs) -> Settle {
        Settle {
            ms: args.ms,
            max_ms: args.max.unwrap_or(self.max_ms),
            enforce_ms: args.enforce.unwrap_or(self.enforce_ms),
            enforce_retries: args.retries.unwrap_or(self.enforce_retries),
        }
    }

    fn compile(raw: raw::Settle) -> Settle {
        Settle {
            ms: raw.ms.unwrap_or(150),
            max_ms: raw.max_ms.unwrap_or(800),
            enforce_ms: raw.enforce_ms.unwrap_or(2000),
            enforce_retries: raw.enforce_retries.unwrap_or(3),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub split: raw::SplitMode,
    pub default_split_ratio: f32,
    pub presel_repeat_cancels: bool,
}

#[derive(Debug)]
pub struct Scratchpad {
    pub name: String,
    pub edge: raw::Edge,
    pub size: [crate::geom::Length; 2],
    pub hide_on_focus_loss: bool,
}

#[derive(Debug)]
pub struct Perf {
    pub device_idle_release: Duration,
    pub keep_device_warm: bool,
}

#[derive(Debug)]
pub struct Config {
    pub general: General,
    pub gaps_scale_with_dpi: bool,
    pub focused_border: bool,
    pub other_border: bool,
    pub focused_hide_title_bar: bool,
    pub other_hide_title_bar: bool,
    /// `None` leaves the corners to the system.
    pub focused_corner: Option<raw::CornerStyle>,
    pub other_corner: Option<raw::CornerStyle>,
    pub initial_state: raw::InitialState,
    pub floating: raw::FloatingDefaults,
    pub fullscreen: raw::FullscreenDefaults,
    pub settle: Settle,
    pub workspaces: Vec<WorkspaceConfig>,
    pub window_rules: Vec<WindowRule>,
    pub keybindings: Vec<Keybinding>,
    pub binding_modes: Vec<BindingMode>,
    pub theme: Theme,
    pub layout: Layout,
    /// `None`: follow Windows' animation setting.
    pub animations_enabled: Option<bool>,
    pub scratchpads: Vec<Scratchpad>,
    pub overlays: raw::Overlays,
    /// What the touchpad is read for: nothing when off (T52).
    pub gestures: Setup,
    /// The content moves with the fingers.
    pub natural_swipes: bool,
    pub ipc: raw::Ipc,
    pub perf: Perf,
}

#[derive(Debug)]
pub struct Loaded {
    pub config: Config,
    pub warnings: Vec<String>,
}

#[derive(Debug)]
pub struct LoadError {
    pub errors: Vec<Error>,
    pub warnings: Vec<String>,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, error) in self.errors.iter().enumerate() {
            if index > 0 {
                f.write_str("\n")?;
            }
            error.fmt(f)?;
        }
        Ok(())
    }
}

impl std::error::Error for LoadError {}

/// Parses and validates a whole config file. An empty file is all defaults.
pub fn load(text: &str) -> Result<Loaded, LoadError> {
    let syntax = |error: serde_yaml_ng::Error| LoadError {
        errors: vec![Error {
            path: String::new(),
            message: error.to_string(),
        }],
        warnings: Vec::new(),
    };
    let document: serde_yaml_ng::Value = serde_yaml_ng::from_str(text).map_err(syntax)?;
    let (raw, mut warnings) = if document.is_null() {
        (raw::Config::default(), Vec::new())
    } else {
        // Deserializing from the text, not the value, keeps paths and line numbers.
        let raw: raw::Config = serde_yaml_ng::from_str(text).map_err(syntax)?;
        (raw, schema::unknown_keys(&document))
    };

    let mut errors = Errors::default();
    let config = compile(raw, &mut errors, &mut warnings);
    if errors.0.is_empty() {
        Ok(Loaded { config, warnings })
    } else {
        Err(LoadError {
            errors: errors.0,
            warnings,
        })
    }
}

struct Compiler<'a> {
    errors: &'a mut Errors,
    warnings: &'a mut Vec<String>,
}

impl Compiler<'_> {
    /// `None` when a command is unknown: the binding or rule is then skipped.
    fn commands(&mut self, path: &str, commands: &[String]) -> Option<Commands> {
        let mut parsed = Vec::with_capacity(commands.len());
        let mut known = true;
        for (index, text) in commands.iter().enumerate() {
            let path = format!("{path}[{index}]");
            match text.parse::<Command>() {
                Ok(command) => parsed.push(command),
                Err(ParseError::Unknown(name)) => {
                    self.warnings
                        .push(format!("{path}: unknown command `{name}`, skipped"));
                    known = false;
                }
                Err(error) => self.errors.push(path, error.to_string()),
            }
        }
        known.then(|| parsed.into())
    }

    /// Lists such as `startup_commands` drop only the unknown commands.
    fn command_list(&mut self, path: &str, commands: &[String]) -> Commands {
        let mut parsed = Vec::with_capacity(commands.len());
        for (index, text) in commands.iter().enumerate() {
            if let Some(one) =
                self.commands(&format!("{path}[{index}]"), std::slice::from_ref(text))
            {
                parsed.extend(one.iter().cloned());
            }
        }
        parsed.into()
    }

    fn binding(&mut self, index: usize, raw: Option<raw::MonitorBinding>) -> Vec<MonitorRef> {
        let keys = match raw {
            None => return Vec::new(),
            Some(raw::MonitorBinding::One(key)) => vec![key],
            Some(raw::MonitorBinding::Preference(keys)) => keys,
        };
        keys.into_iter()
            .filter_map(|key| match key {
                raw::MonitorKey::Position(position) => Some(MonitorRef::Position(position)),
                raw::MonitorKey::Name(name) => {
                    let parsed = MonitorRef::parse(&name);
                    if parsed.is_none() {
                        self.errors.push(
                            format!("workspaces[{index}].bind_to_monitor"),
                            "expected a monitor number, name, `id:<text>`, `internal` or `primary`",
                        );
                    }
                    parsed
                }
            })
            .collect()
    }

    fn keybindings(&mut self, path: &str, bindings: Vec<raw::Keybinding>) -> Vec<Keybinding> {
        let mut compiled = Vec::with_capacity(bindings.len());
        for (index, binding) in bindings.into_iter().enumerate() {
            let path = format!("{path}[{index}]");
            for (at, chord) in binding.bindings.iter().enumerate() {
                if let Err(message) = crate::keys::parse_trigger(chord) {
                    self.errors.push(format!("{path}.bindings[{at}]"), message);
                }
            }
            if let Some(commands) = self.commands(&format!("{path}.commands"), &binding.commands) {
                compiled.push(Keybinding {
                    bindings: binding.bindings,
                    commands,
                });
            }
        }
        compiled
    }

    fn pattern(&mut self, path: &str, value: Option<raw::MatchValue>) -> Option<Pattern> {
        let value = value?;
        let mut patterns = Vec::new();
        if let Some(text) = value.equals {
            patterns.push(Pattern::Equals(text));
        }
        if let Some(text) = value.includes {
            patterns.push(Pattern::Includes(text));
        }
        if let Some(text) = value.not_equals {
            patterns.push(Pattern::NotEquals(text));
        }
        for (key, source, negated) in [
            ("regex", value.regex, false),
            ("not_regex", value.not_regex, true),
        ] {
            let Some(source) = source else { continue };
            let (pattern, problem) = Pattern::regex(&source, negated);
            if let Some(problem) = problem {
                // D24: warn, and never match.
                self.warnings.push(format!(
                    "{path}.{key}: `{source}` is not a valid regex and never matches ({problem})"
                ));
            }
            patterns.push(pattern);
        }
        if patterns.len() != 1 {
            self.errors.push(
                path,
                "expected exactly one of equals, includes, regex, not_equals, not_regex",
            );
        }
        patterns.pop()
    }

    fn rules(&mut self, rules: Vec<raw::WindowRule>) -> Vec<WindowRule> {
        let mut compiled = Vec::with_capacity(rules.len());
        for (index, rule) in rules.into_iter().enumerate() {
            let path = format!("window_rules[{index}]");
            let commands = self.commands(&format!("{path}.commands"), &rule.commands);
            let matchers = rule
                .matches
                .into_iter()
                .enumerate()
                .map(|(at, matcher)| {
                    let path = format!("{path}.match[{at}]");
                    let matcher = Matcher {
                        process: self
                            .pattern(&format!("{path}.window_process"), matcher.window_process),
                        class: self.pattern(&format!("{path}.window_class"), matcher.window_class),
                        title: self.pattern(&format!("{path}.window_title"), matcher.window_title),
                    };
                    if matcher.is_empty() {
                        self.warnings.push(format!(
                            "{path}: no window_process, window_class or window_title; never matches"
                        ));
                    }
                    matcher
                })
                .collect();
            if let Some(commands) = commands {
                compiled.push(WindowRule { commands, matchers });
            }
        }
        compiled
    }

    fn gestures(&mut self, raw: &raw::Gestures) -> Setup {
        let mut fingers = |name: &str, gesture: raw::Gesture, default: u8| {
            let fingers = gesture.fingers.unwrap_or(default);
            if !matches!(fingers, 3 | 4) {
                self.errors
                    .push(format!("gestures.{name}.fingers"), "expected 3 or 4");
            }
            gesture.enabled.unwrap_or(true).then_some(fingers)
        };
        let setup = Setup {
            workspace: fingers("workspace_switch", raw.workspace_switch, 3),
            scroll: fingers("scroll", raw.scroll, 3),
            overview: fingers("overview", raw.overview, 4),
        };
        // Both are up and down.
        if setup.workspace.is_some() && setup.workspace == setup.overview {
            self.errors.push(
                "gestures.overview.fingers",
                "workspace_switch already swipes up and down with as many fingers",
            );
        }
        if raw.enabled { setup } else { Setup::default() }
    }

    fn unique<'n>(&mut self, path: &str, names: impl Iterator<Item = &'n str>) {
        let mut seen: Vec<&str> = Vec::new();
        for (index, name) in names.enumerate() {
            let path = format!("{path}[{index}].name");
            if name.is_empty() {
                self.errors.push(path, "must not be empty");
            } else if seen.contains(&name) {
                self.errors.push(path, format!("`{name}` is used twice"));
            }
            seen.push(name);
        }
    }
}

fn compile(mut raw: raw::Config, errors: &mut Errors, warnings: &mut Vec<String>) -> Config {
    let theme = theme::build(&raw, errors, warnings);
    let mut compiler = Compiler { errors, warnings };

    if raw.general.hide_method == raw::HideMethod::Hide {
        compiler
            .warnings
            .push("general.hide_method: `hide` is treated as `cloak`".into());
    }
    for (path, effect) in [
        (
            "window_effects.focused_window",
            &raw.window_effects.focused_window,
        ),
        (
            "window_effects.other_windows",
            &raw.window_effects.other_windows,
        ),
    ] {
        if let Some(color) = &effect.border.color
            && theme::parse_color(color).is_none()
        {
            compiler
                .errors
                .push(format!("{path}.border.color"), "expected a colour");
        }
        if let Some(opacity) = &effect.transparency.opacity
            && value::parse_fraction(&opacity.text()).is_none()
        {
            compiler.errors.push(
                format!("{path}.transparency.opacity"),
                "expected 0% to 100%",
            );
        }
    }
    if let Some(gap) = &raw.gaps.inner_gap
        && gap.text().parse::<crate::geom::Length>().is_err()
    {
        compiler.errors.push("gaps.inner_gap", "expected a length");
    }

    let general = General {
        startup_commands: compiler
            .command_list("general.startup_commands", &raw.general.startup_commands),
        shutdown_commands: compiler
            .command_list("general.shutdown_commands", &raw.general.shutdown_commands),
        config_reload_commands: compiler.command_list(
            "general.config_reload_commands",
            &raw.general.config_reload_commands,
        ),
        focus_follows_cursor: raw.general.focus_follows_cursor,
        toggle_workspace_on_refocus: raw.general.toggle_workspace_on_refocus,
        cursor_jump: raw.general.cursor_jump.enabled,
        cursor_jump_trigger: raw.general.cursor_jump.trigger,
        show_all_in_taskbar: raw.general.show_all_in_taskbar,
        hold_duration_ms: raw.general.hold_duration_ms,
        restore_workspaces: raw.general.restore_workspaces,
        bind_workspaces: raw.general.bind_workspaces,
    };

    compiler.unique("workspaces", raw.workspaces.iter().map(|w| w.name.as_str()));
    let workspaces = std::mem::take(&mut raw.workspaces)
        .into_iter()
        .enumerate()
        .map(|(index, workspace)| {
            let mut column_width = theme.scroll_column_width.to_px(1000, 1.0) as f32 / 1000.0;
            if let Some(width) = &workspace.scroll.column_width {
                match value::parse_fraction(&width.text()) {
                    Some(fraction) if (0.1..=1.0).contains(&fraction) => column_width = fraction,
                    _ => compiler.errors.push(
                        format!("workspaces[{index}].scroll.column_width"),
                        "expected 10% to 100%",
                    ),
                }
            }
            WorkspaceConfig {
                name: workspace.name,
                display_name: workspace.display_name,
                bind_to_monitor: compiler.binding(index, workspace.bind_to_monitor),
                keep_alive: workspace.keep_alive,
                layout: workspace.layout,
                column_width,
                center_focused: workspace.scroll.center_focused,
                expand_lone_window: workspace.scroll.expand_lone_window.unwrap_or(true),
            }
        })
        .collect::<Vec<_>>();

    let window_rules = compiler.rules(std::mem::take(&mut raw.window_rules));
    let keybindings = compiler.keybindings("keybindings", std::mem::take(&mut raw.keybindings));

    compiler.unique(
        "binding_modes",
        raw.binding_modes.iter().map(|mode| mode.name.as_str()),
    );
    let binding_modes: Vec<BindingMode> = std::mem::take(&mut raw.binding_modes)
        .into_iter()
        .enumerate()
        .map(|(index, mode)| BindingMode {
            keybindings: compiler.keybindings(
                &format!("binding_modes[{index}].keybindings"),
                mode.keybindings,
            ),
            name: mode.name,
            display_name: mode.display_name,
        })
        .collect();

    let default_split_ratio = raw.layout.default_split_ratio.unwrap_or(0.5);
    if !(0.1..=0.9).contains(&default_split_ratio) {
        compiler
            .errors
            .push("layout.default_split_ratio", "expected 0.1 to 0.9");
    }

    compiler.unique(
        "scratchpads",
        raw.scratchpads.iter().map(|pad| pad.name.as_str()),
    );
    let scratchpads = std::mem::take(&mut raw.scratchpads)
        .into_iter()
        .enumerate()
        .map(|(index, pad)| {
            let mut size = theme.scratchpad_size;
            if let Some(written) = &pad.size {
                let parsed: Option<Vec<crate::geom::Length>> = written
                    .iter()
                    .map(|side| side.text().parse().ok())
                    .collect();
                match parsed.as_deref() {
                    Some([width, height]) => size = [*width, *height],
                    _ => compiler.errors.push(
                        format!("scratchpads[{index}].size"),
                        "expected [width, height]",
                    ),
                }
            }
            Scratchpad {
                name: pad.name,
                edge: pad.edge.unwrap_or(theme.scratchpad_edge),
                size,
                hide_on_focus_loss: pad.hide_on_focus_loss,
            }
        })
        .collect();

    let gestures = compiler.gestures(&raw.gestures);

    let mut device_idle_release = Duration::from_secs(30);
    if let Some(release) = &raw.perf.device_idle_release {
        match value::parse_duration(&release.text()) {
            Some(duration) => device_idle_release = duration,
            None => compiler.errors.push(
                "perf.device_idle_release",
                "expected a duration such as 30s",
            ),
        }
    }

    // The focused style is the `corner.style` token; a `theme:` override of it
    // covers both.
    let focused_corner = raw
        .window_effects
        .focused_window
        .corner_style
        .enabled
        .then_some(theme.corner_style);
    let other = &raw.window_effects.other_windows.corner_style;
    let other_corner = other.enabled.then(|| {
        if raw.theme.contains_key("corner.style") {
            theme.corner_style
        } else {
            other.style.unwrap_or(raw::CornerStyle::Rounded)
        }
    });

    Config {
        general,
        gaps_scale_with_dpi: raw.gaps.scale_with_dpi,
        focused_border: raw.window_effects.focused_window.border.enabled,
        other_border: raw.window_effects.other_windows.border.enabled,
        focused_hide_title_bar: raw.window_effects.focused_window.hide_title_bar.enabled,
        other_hide_title_bar: raw.window_effects.other_windows.hide_title_bar.enabled,
        focused_corner,
        other_corner,
        initial_state: raw.window_behavior.initial_state,
        floating: raw.window_behavior.state_defaults.floating,
        fullscreen: raw.window_behavior.state_defaults.fullscreen,
        settle: Settle::compile(raw.window_behavior.settle),
        workspaces,
        window_rules,
        keybindings,
        binding_modes,
        theme,
        layout: Layout {
            split: raw.layout.split,
            default_split_ratio: default_split_ratio as f32,
            presel_repeat_cancels: raw.layout.presel_repeat_cancels,
        },
        animations_enabled: raw.animations.enabled,
        scratchpads,
        overlays: raw.overlays,
        gestures,
        natural_swipes: raw.gestures.natural,
        ipc: raw.ipc,
        perf: Perf {
            device_idle_release,
            keep_device_warm: raw.perf.keep_device_warm,
        },
    }
}
