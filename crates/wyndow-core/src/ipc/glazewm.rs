//! The part of GlazeWM 3.10's WebSocket IPC that Nutch uses (D17, T22):
//! `sub -e`, `query monitors` and `command`.

use serde::Serialize;
use serde_json::json;

use super::proto::EventName;
use crate::model::{Model, ModelEvent};

/// The events Nutch subscribes to; no other is served.
const EVENTS: [EventName; 4] = [
    EventName::FocusChanged,
    EventName::WorkspaceActivated,
    EventName::WorkspaceDeactivated,
    EventName::WorkspaceUpdated,
];

#[derive(Debug, PartialEq)]
pub enum Request<'a> {
    /// Bits of [`EventName::bit`].
    Subscribe(u32),
    Monitors,
    Command(&'a str),
}

/// One text message. Words may be separated by any amount of space.
pub fn parse(text: &str) -> Result<Request<'_>, String> {
    let (verb, rest) = text
        .trim()
        .split_once(char::is_whitespace)
        .unwrap_or((text.trim(), ""));
    let rest = rest.trim();
    match verb {
        "command" if !rest.is_empty() => Ok(Request::Command(rest)),
        "query" if rest == "monitors" => Ok(Request::Monitors),
        "sub" => subscription(rest),
        _ => Err(format!("unsupported message `{text}`")),
    }
}

fn subscription(arguments: &str) -> Result<Request<'_>, String> {
    const USAGE: &str = "expected `sub -e <events...>`";
    let mut words = arguments.split_whitespace();
    if !matches!(words.next(), Some("-e" | "--events")) {
        return Err(USAGE.into());
    }
    let mut bits = 0;
    for word in words {
        let event = EVENTS
            .into_iter()
            .find(|event| event.name() == word)
            .ok_or_else(|| format!("unsupported event `{word}`"))?;
        bits |= event.bit();
    }
    if bits == 0 {
        return Err(USAGE.into());
    }
    Ok(Request::Subscribe(bits))
}

/// The `data` of a successful reply.
#[derive(Serialize)]
#[serde(untagged)]
pub enum Data<'a> {
    /// Of a command.
    None,
    /// Of a subscription: `{}`.
    Empty {},
    Monitors {
        monitors: Vec<Monitor<'a>>,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Envelope<'a> {
    message_type: &'a str,
    client_message: &'a str,
    data: Data<'a>,
    error: Option<&'a str>,
    success: bool,
}

/// The reply to `message`, which is echoed as `clientMessage`.
pub fn response(message: &str, result: Result<Data<'_>, &str>) -> String {
    let (data, error) = match result {
        Ok(data) => (data, None),
        Err(error) => (Data::None, Some(error)),
    };
    let envelope = Envelope {
        message_type: "client_response",
        client_message: message,
        data,
        error,
        success: error.is_none(),
    };
    serde_json::to_string(&envelope).expect("strings, numbers and lists")
}

/// Says only what happened: Nutch queries the monitors again after any event.
pub fn event(name: EventName) -> String {
    json!({
        "messageType": "event_subscription",
        "data": { "eventType": name.name() },
        "error": null,
        "success": true,
    })
    .to_string()
}

/// The events that report these model changes, each at most once. A window
/// that comes or goes updates its workspace: Nutch draws empty ones apart.
pub fn events(changes: &[ModelEvent]) -> impl Iterator<Item = EventName> + use<> {
    let bits = changes.iter().fold(0, |bits, change| {
        bits | match change {
            ModelEvent::FocusChanged => EventName::FocusChanged.bit(),
            ModelEvent::WorkspaceActivated(_) => EventName::WorkspaceActivated.bit(),
            ModelEvent::WorkspaceDeactivated(_) => EventName::WorkspaceDeactivated.bit(),
            ModelEvent::WorkspaceUpdated(_)
            | ModelEvent::WindowManaged(_)
            | ModelEvent::WindowUnmanaged(_) => EventName::WorkspaceUpdated.bit(),
            ModelEvent::LayoutChanged(_)
            | ModelEvent::PausedChanged
            | ModelEvent::PreselChanged
            | ModelEvent::ScratchpadToggled(..) => 0,
        }
    });
    EVENTS
        .into_iter()
        .filter(move |event| bits & event.bit() != 0)
}

/// A monitor, workspace or window with only what Nutch reads.
#[derive(Serialize)]
#[serde(tag = "type", rename = "monitor", rename_all = "camelCase")]
pub struct Monitor<'a> {
    device_name: &'a str,
    children: Vec<Workspace<'a>>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename = "workspace", rename_all = "camelCase")]
struct Workspace<'a> {
    name: &'a str,
    is_displayed: bool,
    has_focus: bool,
    children: Vec<Window>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename = "window")]
struct Window {}

/// `data` of `query monitors`.
pub fn monitors(model: &Model) -> Data<'_> {
    let focused = model.underlying(model.focused_workspace());
    let monitors = model
        .monitor_order
        .iter()
        .map(|id| {
            let monitor = &model.monitors[*id];
            let mut workspaces = monitor.workspaces.clone();
            workspaces.sort_by_key(|id| model.workspaces[*id].order);
            let children = workspaces
                .into_iter()
                .map(|id| {
                    let workspace = &model.workspaces[id];
                    Workspace {
                        name: &workspace.name,
                        is_displayed: model.is_displayed(id),
                        has_focus: focused == id,
                        children: vec![Window {}; workspace.windows.len()],
                    }
                })
                .collect();
            Monitor {
                device_name: &monitor.device,
                children,
            }
        })
        .collect();
    Data::Monitors { monitors }
}

#[cfg(test)]
#[path = "glazewm_tests.rs"]
mod tests;
