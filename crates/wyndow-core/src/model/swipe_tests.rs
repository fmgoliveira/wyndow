use std::sync::Arc;

use crate::geom::{Point, Rect};
use crate::layout::WindowId;
use crate::model::{Hwnd, Model, ModelEvent, MonitorId, MonitorInfo, Neighbourhood, NewWindow};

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

/// Four columns of half the width on a scrolling workspace, the first focused
/// and in view.
fn strip(center: &str) -> (Model, MonitorId, Vec<WindowId>) {
    let yaml = format!(
        "gaps: {{ inner_gap: 0px, outer_gap: {{}} }}\n\
         workspaces: [{{name: '1', layout: scroll, scroll: {{center_focused: {center}}}}}]"
    );
    let mut model = model(&yaml, 1);
    let ids: Vec<WindowId> = (1..=4).map(|n| open(&mut model, n)).collect();
    model.focus_window(ids[0]);
    model.commit();
    let monitor = model.monitor_order[0];
    (model, monitor, ids)
}

fn new_window(hwnd: isize) -> NewWindow {
    NewWindow {
        hwnd: Hwnd(hwnd),
        process: "app".into(),
        class: "Class".into(),
        title: format!("window {hwnd}"),
        rect: Rect::new(100, 100, 800, 600),
        resizable: true,
        maximizable: true,
        minimized: false,
        maximized: false,
    }
}

fn open(model: &mut Model, hwnd: isize) -> WindowId {
    model.cursor = Point { x: 999, y: 500 };
    let id = model
        .manage(new_window(hwnd), Neighbourhood::Cursor)
        .expect("managed");
    model.commit();
    id
}

#[test]
fn a_slow_swipe_lands_on_the_nearest_column() {
    let (mut model, monitor, ids) = strip("never");
    let found = model.swipe_strip(monitor).unwrap();
    assert_eq!((found.offset, found.range), (0, (0, 1000)));
    let ws = found.workspace;
    // A little way: back, and nothing changes.
    assert_eq!(model.swipe_landing(ws, 0, 100, None), None);
    // Past half a column: the next one comes wholly into view.
    let landing = model.swipe_landing(ws, 0, 300, None).unwrap();
    assert_eq!((landing.window, landing.offset), (ids[2], 500));
    model.swipe_scroll_to(landing);
    model.commit();
    assert_eq!(model.focused_window(), Some(ids[2]));
    assert_eq!(model.swipe_strip(monitor).unwrap().offset, 500);
}

#[test]
fn a_flick_goes_on_to_the_next_column_that_way() {
    let (model, monitor, ids) = strip("never");
    let ws = model.swipe_strip(monitor).unwrap().workspace;
    let landing = model.swipe_landing(ws, 0, 100, Some(1)).unwrap();
    assert_eq!((landing.window, landing.offset), (ids[2], 500));
    // Past the last one there is none further.
    let landing = model.swipe_landing(ws, 0, 1200, Some(1)).unwrap();
    assert_eq!((landing.window, landing.offset), (ids[3], 1000));
}

#[test]
fn centred_columns_land_centred() {
    let (model, monitor, ids) = strip("always");
    let found = model.swipe_strip(monitor).unwrap();
    assert_eq!(found.range, (-250, 1250));
    let landing = model
        .swipe_landing(found.workspace, found.offset, 700, None)
        .unwrap();
    assert_eq!((landing.window, landing.offset), (ids[2], 750));
}

#[test]
fn a_tree_has_no_strip_to_swipe() {
    let model = model(FOUR, 1);
    assert!(model.swipe_strip(model.monitor_order[0]).is_none());
}
