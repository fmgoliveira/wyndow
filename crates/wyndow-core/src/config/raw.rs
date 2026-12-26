//! The config file as written: every key of `docs/CONFIG.md`.
//!
//! These types drive both parsing and `docs/config.schema.json`. Value syntaxes
//! stay strings here so that compiling them can report every bad value with its
//! key path.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Deserialize;

/// A value written as a string or as a bare number.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Scalar {
    Text(String),
    Number(f64),
}

impl Scalar {
    pub fn text(&self) -> String {
        match self {
            Scalar::Text(text) => text.clone(),
            Scalar::Number(number) => number.to_string(),
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub gaps: Gaps,
    pub window_effects: WindowEffects,
    pub window_behavior: WindowBehavior,
    pub workspaces: Vec<Workspace>,
    pub window_rules: Vec<WindowRule>,
    pub binding_modes: Vec<BindingMode>,
    pub keybindings: Vec<Keybinding>,
    /// Token overrides, e.g. `color.accent: "#ff9900"` (`docs/design/tokens.yaml`).
    pub theme: BTreeMap<String, serde_json::Value>,
    pub layout: Layout,
    pub animations: Animations,
    pub scratchpads: Vec<Scratchpad>,
    pub overlays: Overlays,
    pub gestures: Gestures,
    pub ipc: Ipc,
    pub perf: Perf,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(default)]
pub struct General {
    pub startup_commands: Vec<String>,
    pub shutdown_commands: Vec<String>,
    pub config_reload_commands: Vec<String>,
    pub focus_follows_cursor: bool,
    pub toggle_workspace_on_refocus: bool,
    pub cursor_jump: CursorJump,
    pub hide_method: HideMethod,
    pub show_all_in_taskbar: bool,
    /// How long a `..` binding is held when it names no duration.
    pub hold_duration_ms: u32,
    /// Windows go back to their workspaces after a restart (D52).
    pub restore_workspaces: bool,
    /// `false` ignores every `bind_to_monitor` (D60).
    pub bind_workspaces: bool,
}

// The defaults of an absent key are GlazeWM's.
impl Default for General {
    fn default() -> Self {
        Self {
            startup_commands: Vec::new(),
            shutdown_commands: Vec::new(),
            config_reload_commands: Vec::new(),
            focus_follows_cursor: false,
            toggle_workspace_on_refocus: true,
            cursor_jump: CursorJump::default(),
            hide_method: HideMethod::Cloak,
            show_all_in_taskbar: false,
            hold_duration_ms: 300,
            restore_workspaces: true,
            bind_workspaces: true,
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CursorJump {
    pub enabled: bool,
    pub trigger: CursorJumpTrigger,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CursorJumpTrigger {
    #[default]
    MonitorFocus,
    WindowFocus,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HideMethod {
    #[default]
    Cloak,
    Hide,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Gaps {
    pub scale_with_dpi: bool,
    pub inner_gap: Option<Scalar>,
    pub outer_gap: Option<OuterGap>,
}

impl Default for Gaps {
    fn default() -> Self {
        Self {
            scale_with_dpi: true,
            inner_gap: None,
            outer_gap: None,
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OuterGap {
    pub top: Option<Scalar>,
    pub right: Option<Scalar>,
    pub bottom: Option<Scalar>,
    pub left: Option<Scalar>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WindowEffects {
    pub focused_window: WindowEffect,
    pub other_windows: WindowEffect,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WindowEffect {
    pub border: BorderEffect,
    pub hide_title_bar: HideTitleBar,
    pub corner_style: CornerEffect,
    pub transparency: Transparency,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct BorderEffect {
    pub enabled: bool,
    pub color: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct HideTitleBar {
    pub enabled: bool,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CornerEffect {
    pub enabled: bool,
    pub style: Option<CornerStyle>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CornerStyle {
    Square,
    Rounded,
    SmallRounded,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Transparency {
    pub enabled: bool,
    pub opacity: Option<Scalar>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WindowBehavior {
    pub initial_state: InitialState,
    pub state_defaults: StateDefaults,
    pub settle: Settle,
}

/// How long new windows are hidden while their size settles, in milliseconds.
#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Settle {
    /// Settled once the size has not changed for this long. Default 150.
    pub ms: Option<u32>,
    /// Shown after this long however it behaves. Default 800.
    pub max_ms: Option<u32>,
    /// For this long after placing, a window that moves itself is put back.
    /// Default 2000.
    pub enforce_ms: Option<u32>,
    /// How many times it is put back. Default 3.
    pub enforce_retries: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InitialState {
    #[default]
    Tiling,
    Floating,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct StateDefaults {
    pub floating: FloatingDefaults,
    pub fullscreen: FullscreenDefaults,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(default)]
pub struct FloatingDefaults {
    pub centered: bool,
    pub shown_on_top: bool,
}

impl Default for FloatingDefaults {
    fn default() -> Self {
        Self {
            centered: true,
            shown_on_top: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(default)]
pub struct FullscreenDefaults {
    pub maximized: bool,
    pub shown_on_top: bool,
}

impl Default for FullscreenDefaults {
    fn default() -> Self {
        Self {
            maximized: true,
            shown_on_top: false,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Workspace {
    pub name: String,
    #[serde(default)]
    pub display_name: Option<String>,
    /// A position counted from 0, left to right; a monitor's name (`NAME#2` is
    /// the second of two), `id:<part of its device path>`, `internal` or
    /// `primary`; or a list of these, the first one connected winning.
    #[serde(default)]
    pub bind_to_monitor: Option<MonitorBinding>,
    #[serde(default)]
    pub keep_alive: bool,
    #[serde(default)]
    pub layout: WorkspaceLayout,
    #[serde(default)]
    pub scroll: Scroll,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(
    untagged,
    expecting = "bind_to_monitor takes a monitor number from 0, a name, `id:<text>`, `internal`, `primary` or a list of these"
)]
pub enum MonitorBinding {
    One(MonitorKey),
    Preference(Vec<MonitorKey>),
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum MonitorKey {
    Position(u32),
    Name(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceLayout {
    #[default]
    Tree,
    Scroll,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Scroll {
    pub column_width: Option<Scalar>,
    pub center_focused: CenterFocused,
    /// A window alone on the strip takes the whole width. Default true.
    pub expand_lone_window: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CenterFocused {
    Never,
    Always,
    #[default]
    OnOverflow,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WindowRule {
    #[serde(default)]
    pub commands: Vec<String>,
    #[serde(rename = "match", default)]
    pub matches: Vec<WindowMatch>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WindowMatch {
    pub window_process: Option<MatchValue>,
    pub window_class: Option<MatchValue>,
    pub window_title: Option<MatchValue>,
}

/// Exactly one of the keys must be set.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MatchValue {
    pub equals: Option<String>,
    pub includes: Option<String>,
    pub regex: Option<String>,
    pub not_equals: Option<String>,
    pub not_regex: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BindingMode {
    pub name: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub keybindings: Vec<Keybinding>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Keybinding {
    pub commands: Vec<String>,
    pub bindings: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Layout {
    pub split: SplitMode,
    pub default_split_ratio: Option<f64>,
    /// `presel --direction` towards the side already chosen cancels it.
    pub presel_repeat_cancels: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            split: SplitMode::default(),
            default_split_ratio: None,
            presel_repeat_cancels: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SplitMode {
    /// Wide tiles split side by side and tall ones stacked; the half under the
    /// cursor takes the new window.
    #[default]
    Dwindle,
    /// The edge nearest the cursor, relative to the tile's size.
    Proportional,
    Longest,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Animations {
    /// Absent: off when Windows' animation effects are off.
    pub enabled: Option<bool>,
    /// Per-event overrides of the `events` section of `tokens.yaml`.
    pub events: BTreeMap<String, EventAnimation>,
}

#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct EventAnimation {
    pub style: Option<SwitchStyle>,
    /// `workspace_switch` only: the way a slide goes.
    pub axis: Option<SwitchAxis>,
    /// `workspace_switch` with `depth` only: how dark the one behind gets,
    /// 0 to 1.
    pub shade: Option<f64>,
    /// 4 numbers, a `curve.*` or `spring.*` token name, or `{stiffness, damping}`.
    pub curve: Option<serde_json::Value>,
    /// A `duration.*` token name, `$token` or a duration such as `180ms`.
    pub duration: Option<Scalar>,
    pub from: Option<Keyframe>,
    pub to: Option<Keyframe>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwitchStyle {
    /// The earlier workspace sinks back, shrunk and darkened, behind the
    /// later one.
    Depth,
    Slide,
    Fade,
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwitchAxis {
    #[default]
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Keyframe {
    pub scale: Option<f64>,
    pub opacity: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Scratchpad {
    pub name: String,
    #[serde(default)]
    pub edge: Option<Edge>,
    #[serde(default)]
    pub size: Option<Vec<Scalar>>,
    #[serde(default = "yes")]
    pub hide_on_focus_loss: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
    Center,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Overlays {
    pub presel: bool,
    pub resize_guide: bool,
    pub binding_mode_pill: bool,
    pub scroll_previews: bool,
    pub toasts: Toasts,
    pub workspace_preview: WorkspacePreview,
}

/// The workspaces of a monitor, shown by `toggle-overview`.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WorkspacePreview {
    /// What is behind shows through the backdrop, blurred.
    pub blur: bool,
    /// A click on a workspace or a window goes there, and a window can be
    /// dragged to another workspace.
    pub interactive: bool,
}

impl Default for WorkspacePreview {
    fn default() -> Self {
        Self {
            blur: true,
            interactive: true,
        }
    }
}

impl Default for Overlays {
    fn default() -> Self {
        Self {
            presel: true,
            resize_guide: true,
            binding_mode_pill: true,
            scroll_previews: true,
            workspace_preview: WorkspacePreview::default(),
            toasts: Toasts::Errors,
        }
    }
}

/// Touchpad swipes that the content follows (T52). Off by default.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Gestures {
    pub enabled: bool,
    /// Up and down.
    pub workspace_switch: Gesture,
    /// Left and right, on a scrolling workspace.
    pub scroll: Gesture,
    /// Up opens the overview, down closes it.
    pub overview: Gesture,
    /// The content moves with the fingers. `false` reverses `workspace_switch`
    /// and `scroll`.
    pub natural: bool,
}

impl Default for Gestures {
    fn default() -> Self {
        Self {
            enabled: false,
            workspace_switch: Gesture::default(),
            scroll: Gesture::default(),
            overview: Gesture::default(),
            natural: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Gesture {
    /// Default `true`.
    pub enabled: Option<bool>,
    /// 3 or 4. Default 3, and 4 for the overview.
    pub fingers: Option<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Toasts {
    #[default]
    Errors,
    All,
    None,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Ipc {
    pub pipe: bool,
    pub glazewm_compat: bool,
}

impl Default for Ipc {
    fn default() -> Self {
        Self {
            pipe: true,
            glazewm_compat: true,
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Perf {
    pub device_idle_release: Option<Scalar>,
    pub keep_device_warm: bool,
}

fn yes() -> bool {
    true
}
