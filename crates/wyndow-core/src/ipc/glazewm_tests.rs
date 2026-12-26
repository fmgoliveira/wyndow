//! Nutch's own request strings and the shapes its tests read
//! (`crates/nutch-providers/src/glazewm.rs`).

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::*;
use crate::command::WorkspaceTarget;
use crate::geom::{Point, Rect};
use crate::model::{Effect, Hwnd, MonitorInfo, Neighbourhood, NewWindow};

/// Exactly as Nutch has it, long run of spaces included.
const SUBSCRIBE: &str = "sub -e workspace_activated workspace_deactivated workspace_updated                          focus_changed";
const QUERY: &str = "query monitors";

fn model() -> Model {
    let yaml = "workspaces: [{name: '1', keep_alive: true}, {name: '3', keep_alive: true}]";
    let config = Arc::new(crate::config::load(yaml).unwrap().config);
    let monitor = MonitorInfo {
        device: r"\\.\DISPLAY1".into(),
        name: String::new(),
        id: String::new(),
        internal: false,
        rect: Rect::new(0, 0, 1920, 1080),
        work_area: Rect::new(0, 0, 1920, 1040),
        dpi: 96,
        primary: true,
    };
    let mut model = Model::new(config, vec![monitor]);
    // Activate "3" too.
    switch(&mut model, "3");
    switch(&mut model, "1");
    model
}

fn changes(model: &mut Model) -> Vec<ModelEvent> {
    model
        .commit()
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Event(change) => Some(change),
            _ => None,
        })
        .collect()
}

fn switch(model: &mut Model, name: &str) -> Vec<ModelEvent> {
    model.focus_workspace(&WorkspaceTarget::Name(name.into()));
    changes(model)
}

fn open(model: &mut Model, hwnd: isize) -> Vec<ModelEvent> {
    model.cursor = Point { x: 900, y: 500 };
    let window = NewWindow {
        hwnd: Hwnd(hwnd),
        process: "app".into(),
        class: "Class".into(),
        title: "a secret title".into(),
        rect: Rect::new(100, 100, 800, 600),
        resizable: true,
        maximizable: true,
        minimized: false,
        maximized: false,
    };
    model.manage(window, Neighbourhood::Cursor).unwrap();
    changes(model)
}

#[test]
fn reads_nutchs_messages() {
    let all = EVENTS.iter().fold(0, |bits, event| bits | event.bit());
    assert_eq!(parse(SUBSCRIBE), Ok(Request::Subscribe(all)));
    assert_eq!(parse(QUERY), Ok(Request::Monitors));
    assert_eq!(
        parse("command focus --workspace 3"),
        Ok(Request::Command("focus --workspace 3"))
    );
    for bad in [
        "",
        "query",
        "query windows",
        "command",
        "command   ",
        "sub",
        "sub -e",
        "sub -e window_managed",
        "unsub x",
        r#"{"query":"monitors"}"#,
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope {
    message_type: String,
    client_message: Option<String>,
    data: Value,
    error: Option<String>,
    success: bool,
}

fn envelope(text: &str) -> Envelope {
    serde_json::from_str(text).unwrap()
}

#[test]
fn the_monitors_reply_is_what_nutch_reads() {
    let mut model = model();
    open(&mut model, 1);
    open(&mut model, 2);
    let reply = envelope(&response(QUERY, Ok(monitors(&model))));
    assert_eq!(reply.message_type, "client_response");
    assert_eq!(reply.client_message.as_deref(), Some(QUERY));
    assert_eq!(reply.error, None);
    assert!(reply.success);
    let window = json!({ "type": "window" });
    assert_eq!(
        reply.data,
        json!({ "monitors": [{
            "type": "monitor",
            "deviceName": r"\\.\DISPLAY1",
            "children": [
                { "type": "workspace", "name": "1", "isDisplayed": true, "hasFocus": true,
                  "children": [window, window] },
                { "type": "workspace", "name": "3", "isDisplayed": false, "hasFocus": false,
                  "children": [] },
            ],
        }] })
    );
}

#[test]
fn errors_and_events_have_the_envelope() {
    let reply = envelope(&response("hello", Err("unsupported message `hello`")));
    assert_eq!(reply.client_message.as_deref(), Some("hello"));
    assert_eq!(reply.data, Value::Null);
    let subscribed = envelope(&response("sub -e focus_changed", Ok(Data::Empty {})));
    assert_eq!(subscribed.data, json!({}));
    let ran = envelope(&response("command close", Ok(Data::None)));
    assert_eq!((ran.data, ran.success), (Value::Null, true));
    assert_eq!(reply.error.as_deref(), Some("unsupported message `hello`"));
    assert!(!reply.success);

    let pushed: Value = serde_json::from_str(&event(EventName::FocusChanged)).unwrap();
    assert_eq!(
        pushed,
        json!({ "messageType": "event_subscription",
                "data": { "eventType": "focus_changed" },
                "error": null, "success": true })
    );
}

#[test]
fn switching_and_windows_are_reported_once_each() {
    let mut model = model();
    let reported = |changes: Vec<ModelEvent>| events(&changes).collect::<Vec<_>>();
    let both = [EventName::FocusChanged, EventName::WorkspaceUpdated];
    assert_eq!(reported(open(&mut model, 1)), both);
    assert_eq!(reported(switch(&mut model, "3")), both);
    // A window going from a hidden workspace updates it, with no focus change.
    let id = model.window_by_hwnd(Hwnd(1)).unwrap();
    model.unmanage(id);
    assert_eq!(reported(changes(&mut model)), [EventName::WorkspaceUpdated]);
}
