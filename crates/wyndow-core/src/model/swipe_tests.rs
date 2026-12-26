use std::sync::Arc;

use crate::geom::Rect;
use crate::model::{Model, ModelEvent, MonitorInfo};

fn monitor(index: i32) -> MonitorInfo {
    let rect = Rect::new(index * 1000, 0, 1000, 1000);
    MonitorInfo {
        device: format!("DISPLAY{}", index + 1),
        name: String::new(),
        id: String::new(),
        internal: false,
        rect,
        work_area: rect,
        dpi: 96,
        primary: index == 0,
    }
}

fn model(yaml: &str, monitors: i32) -> Model {
    let config = Arc::new(crate::config::load(yaml).unwrap().config);
    let mut model = Model::new(config, (0..monitors).map(monitor).collect());
    model.commit();
    model
}

const FOUR: &str = "workspaces: [{name: '1'}, {name: '2'}, {name: '3'}, {name: '4'}]";

fn shown(model: &Model, at: usize) -> String {
    let id = model.displayed(model.monitor_order[at]).unwrap();
    model.workspaces[id].name.to_string()
}

fn name(model: &Model, index: Option<usize>) -> Option<String> {
    index.map(|at| model.config().workspaces[at].name.clone())
}

#[test]
fn config_order_without_wrapping() {
    let mut model = model(FOUR, 1);
    let first = model.monitor_order[0];
    assert_eq!(model.swipe_neighbour(first, false), None);
    let next = model.swipe_neighbour(first, true);
    assert_eq!(name(&model, next).as_deref(), Some("2"));
    model.swipe_to(first, 3);
    assert_eq!(model.swipe_neighbour(first, true), None);
    let back = model.swipe_neighbour(first, false);
    assert_eq!(name(&model, back).as_deref(), Some("3"));
}

#[test]
fn workspaces_on_another_monitor_are_skipped() {
    // The second monitor opens with workspace 2.
    let model = model(FOUR, 2);
    assert_eq!(shown(&model, 1), "2");
    let next = model.swipe_neighbour(model.monitor_order[0], true);
    assert_eq!(name(&model, next).as_deref(), Some("3"));
    let back = model.swipe_neighbour(model.monitor_order[1], false);
    assert_eq!(back, None, "1 is on the first monitor");
}

#[test]
fn a_binding_to_another_monitor_skips_unless_bindings_are_off() {
    // 4 is not open, and bound to the second monitor.
    let yaml = "workspaces: [{name: '1'}, {name: '2'}, {name: '3', bind_to_monitor: 1}, \
                {name: '4', bind_to_monitor: 1}, {name: '5'}]";
    let mut bound = model(yaml, 2);
    assert_eq!(shown(&bound, 1), "3");
    let first = bound.monitor_order[0];
    bound.swipe_to(first, 1);
    let next = bound.swipe_neighbour(first, true);
    assert_eq!(name(&bound, next).as_deref(), Some("5"));
    let mut off = model(&format!("general: {{bind_workspaces: false}}\n{yaml}"), 2);
    let first = off.monitor_order[0];
    assert_eq!(shown(&off, 1), "2");
    off.swipe_to(first, 2);
    let next = off.swipe_neighbour(first, true);
    assert_eq!(name(&off, next).as_deref(), Some("4"));
}

#[test]
fn a_clone_leaves_the_model_and_its_events_alone() {
    let model = model(FOUR, 1);
    let first = model.monitor_order[0];
    let mut preview = model.clone();
    preview.swipe_to(first, 1);
    let effects = preview.commit();
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, crate::model::Effect::Event(ModelEvent::FocusChanged)))
    );
    assert_eq!(shown(&preview, 0), "2");
    assert_eq!(shown(&model, 0), "1");
}
