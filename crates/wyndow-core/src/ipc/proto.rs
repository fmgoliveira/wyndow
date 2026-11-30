//! Requests, replies, events and the snapshots they carry.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::layout::WindowId;
use crate::model::{Hwnd, Model, ModelEvent, MonitorId, StateKind, WindowState, WorkspaceId};

/// One line from a client: exactly one of the keys.
#[derive(Debug, PartialEq)]
pub enum Request {
    Command(String),
    Query(Query),
    /// `{"query": "debug_window"}`: the window `handle` names, else the one
    /// under the cursor.
    DebugWindow(Option<isize>),
    Subscribe(Vec<EventName>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Query {
    Monitors,
    Workspaces,
    Windows,
    Focused,
    BindingModes,
    ConfigPath,
    DebugWindow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventName {
    FocusChanged,
    WorkspaceActivated,
    WorkspaceDeactivated,
    WorkspaceUpdated,
    WindowManaged,
    WindowUnmanaged,
    LayoutChanged,
    BindingModeChanged,
    ConfigReloaded,
    PausedChanged,
    ScratchpadToggled,
}

impl EventName {
    pub const ALL: [EventName; 11] = [
        EventName::FocusChanged,
        EventName::WorkspaceActivated,
        EventName::WorkspaceDeactivated,
        EventName::WorkspaceUpdated,
        EventName::WindowManaged,
        EventName::WindowUnmanaged,
        EventName::LayoutChanged,
        EventName::BindingModeChanged,
        EventName::ConfigReloaded,
        EventName::PausedChanged,
        EventName::ScratchpadToggled,
    ];

    pub fn name(self) -> &'static str {
        match self {
            EventName::FocusChanged => "focus_changed",
            EventName::WorkspaceActivated => "workspace_activated",
            EventName::WorkspaceDeactivated => "workspace_deactivated",
            EventName::WorkspaceUpdated => "workspace_updated",
            EventName::WindowManaged => "window_managed",
            EventName::WindowUnmanaged => "window_unmanaged",
            EventName::LayoutChanged => "layout_changed",
            EventName::BindingModeChanged => "binding_mode_changed",
            EventName::ConfigReloaded => "config_reloaded",
            EventName::PausedChanged => "paused_changed",
            EventName::ScratchpadToggled => "scratchpad_toggled",
        }
    }

    /// A bit per event, for a client's subscriptions.
    pub fn bit(self) -> u32 {
        1 << self as u32
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    command: Option<String>,
    query: Option<Query>,
    subscribe: Option<Vec<EventName>>,
    /// With `debug_window` only.
    handle: Option<isize>,
}

pub fn parse_request(line: &str) -> Result<Request, String> {
    let wire: Wire = serde_json::from_str(line).map_err(|error| error.to_string())?;
    if wire.handle.is_some() && wire.query != Some(Query::DebugWindow) {
        return Err("`handle` goes with the `debug_window` query only".into());
    }
    match (wire.command, wire.query, wire.subscribe) {
        (Some(command), None, None) => Ok(Request::Command(command)),
        (None, Some(Query::DebugWindow), None) => Ok(Request::DebugWindow(wire.handle)),
        (None, Some(query), None) => Ok(Request::Query(query)),
        (None, None, Some(events)) => Ok(Request::Subscribe(events)),
        _ => Err("expected exactly one of `command`, `query` or `subscribe`".into()),
    }
}

fn line(value: &Value) -> Vec<u8> {
    value.to_string().into_bytes()
}

pub fn ok() -> Vec<u8> {
    line(&json!({ "ok": true }))
}

pub fn data(data: Value) -> Vec<u8> {
    line(&json!({ "ok": true, "data": data }))
}

pub fn error(message: &str) -> Vec<u8> {
    line(&json!({ "ok": false, "error": message }))
}

pub fn event(name: EventName, data: Value) -> Vec<u8> {
    line(&json!({ "event": name.name(), "data": data }))
}

fn state(window: WindowState) -> Value {
    match window {
        WindowState::Tiling => json!({ "type": "tiling" }),
        WindowState::Floating { centered, on_top } => {
            json!({ "type": "floating", "centered": centered, "shownOnTop": on_top })
        }
        WindowState::Fullscreen { maximized, on_top } => {
            json!({ "type": "fullscreen", "maximized": maximized, "shownOnTop": on_top })
        }
        WindowState::Minimized { .. } => json!({ "type": "minimized" }),

        WindowState::Ignored => json!({ "type": "ignored" }),
    }
}

pub fn window(model: &Model, id: WindowId) -> Value {
    let window = &model.windows[id];
    let workspace = &model.workspaces[window.workspace];
    let focused = model.focused_window() == Some(id);
    let screen = &model.monitors[workspace.monitor];
    let rect = match window.state {
        WindowState::Fullscreen { maximized, .. } if maximized && window.maximizable => {
            screen.work_area
        }
        WindowState::Fullscreen { .. } => screen.rect,
        _ => model
            .tiled_rects(window.workspace)
            .iter()
            .find(|(tiled, _)| *tiled == id)
            .map_or(window.floating_rect, |(_, rect)| *rect),
    };
    let display = if window.state.kind() == StateKind::Minimized {
        "minimized"
    } else if model.is_displayed(window.workspace) {
        "shown"
    } else {
        "hidden"
    };
    json!({
        "type": "window",
        "handle": window.hwnd.0,
        "title": &*window.title,
        "className": &*window.class,
        "processName": &*window.process,
        "workspace": &*workspace.name,
        "state": state(window.state),
        "displayState": display,
        "hasFocus": focused,
        "x": rect.x,
        "y": rect.y,
        "width": rect.w,
        "height": rect.h,
    })
}

pub fn workspace(model: &Model, id: WorkspaceId) -> Value {
    let workspace = &model.workspaces[id];
    let rect = model.monitors[workspace.monitor].work_area;
    json!({
        "type": "workspace",
        "name": &*workspace.name,
        "displayName": workspace.display_name.as_deref(),
        "monitor": &*model.monitors[workspace.monitor].device,
        "isDisplayed": model.is_displayed(id),
        "hasFocus": model.focused_workspace() == id,
        "children": workspace
            .windows
            .iter()
            .map(|id| window(model, *id))
            .collect::<Vec<_>>(),
        "x": rect.x,
        "y": rect.y,
        "width": rect.w,
        "height": rect.h,
    })
}

fn monitor(model: &Model, id: MonitorId) -> Value {
    let monitor = &model.monitors[id];
    let focused = model.workspaces[model.focused_workspace()].monitor == id;
    let mut workspaces = monitor.workspaces.clone();
    workspaces.sort_by_key(|id| model.workspaces[*id].order);
    json!({
        "type": "monitor",
        "deviceName": &*monitor.device,
        "dpi": monitor.dpi,
        "primary": monitor.primary,
        "hasFocus": focused,
        "x": monitor.rect.x,
        "y": monitor.rect.y,
        "width": monitor.rect.w,
        "height": monitor.rect.h,
        "children": workspaces
            .iter()
            .map(|id| workspace(model, *id))
            .collect::<Vec<_>>(),
    })
}

pub fn monitors(model: &Model) -> Value {
    json!({
        "monitors": model
            .monitor_order
            .iter()
            .map(|id| monitor(model, *id))
            .collect::<Vec<_>>()
    })
}

pub fn workspaces(model: &Model) -> Value {
    json!({
        "workspaces": model
            .sorted_workspaces()
            .into_iter()
            .map(|id| workspace(model, id))
            .collect::<Vec<_>>()
    })
}

pub fn windows(model: &Model) -> Value {
    json!({
        "windows": model
            .sorted_workspaces()
            .into_iter()
            // And those put away in scratchpads.
            .chain(model.workspaces.keys().filter(|id| model.is_scratchpad(*id)))

            .flat_map(|id| model.workspaces[id].windows.iter())
            .map(|id| window(model, *id))
            .collect::<Vec<_>>()
    })
}

/// The focused window, or the focused workspace when it has none.
pub fn focused(model: &Model) -> Value {
    let container = match model.focused_window() {
        Some(id) => window(model, id),
        None => workspace(model, model.focused_workspace()),
    };
    json!({ "focused": container })
}

fn window_by_handle(model: &Model, hwnd: Hwnd) -> Value {
    model
        .window_by_hwnd(hwnd)
        .map_or_else(|| json!({ "handle": hwnd.0 }), |id| window(model, id))
}

/// The IPC form of a model change, as of the model now.
pub fn model_event(model: &Model, change: &ModelEvent) -> Option<(EventName, Value)> {
    let alive = |id: &WorkspaceId| model.workspaces.contains_key(*id);
    Some(match change {
        ModelEvent::FocusChanged => (
            EventName::FocusChanged,
            json!({ "focusedContainer": focused(model)["focused"] }),
        ),
        ModelEvent::WorkspaceActivated(id) if alive(id) => (
            EventName::WorkspaceActivated,
            json!({ "activatedWorkspace": workspace(model, *id) }),
        ),
        ModelEvent::WorkspaceDeactivated(name) => (
            EventName::WorkspaceDeactivated,
            json!({ "deactivatedName": &**name }),
        ),
        ModelEvent::WorkspaceUpdated(id) if alive(id) => (
            EventName::WorkspaceUpdated,
            json!({ "updatedWorkspace": workspace(model, *id) }),
        ),
        ModelEvent::WindowManaged(hwnd) => (
            EventName::WindowManaged,
            json!({ "managedWindow": window_by_handle(model, *hwnd) }),
        ),
        ModelEvent::WindowUnmanaged(hwnd) => (
            EventName::WindowUnmanaged,
            json!({ "unmanagedHandle": hwnd.0 }),
        ),
        ModelEvent::LayoutChanged(id) if alive(id) => (
            EventName::LayoutChanged,
            json!({ "workspace": workspace(model, *id) }),
        ),
        ModelEvent::PausedChanged => (
            EventName::PausedChanged,
            json!({ "isPaused": model.paused }),
        ),
        ModelEvent::ScratchpadToggled(name, shown) => (
            EventName::ScratchpadToggled,
            json!({ "scratchpadName": &**name, "isShown": shown }),
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests() {
        assert_eq!(
            parse_request(r#"{"command": "focus --direction left"}"#),
            Ok(Request::Command("focus --direction left".into()))
        );
        assert_eq!(
            parse_request(r#"{"query": "binding_modes"}"#),
            Ok(Request::Query(Query::BindingModes))
        );
        assert_eq!(
            parse_request(r#"{"subscribe": ["focus_changed", "paused_changed"]}"#),
            Ok(Request::Subscribe(vec![
                EventName::FocusChanged,
                EventName::PausedChanged
            ]))
        );
        for bad in [
            "{}",
            "[]",
            r#"{"query": "nope"}"#,
            r#"{"command": "close", "query": "windows"}"#,
            r#"{"cmd": "close"}"#,
        ] {
            assert!(parse_request(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn event_names_round_trip() {
        for event in EventName::ALL {
            let parsed: EventName =
                serde_json::from_value(Value::String(event.name().into())).unwrap();
            assert_eq!(parsed, event);
        }
        let bits = EventName::ALL.iter().fold(0, |all, e| all | e.bit());
        assert_eq!(bits.count_ones(), 11);
    }
}
