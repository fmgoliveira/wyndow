use std::sync::Arc;

use super::*;
use crate::command::{LayoutKind, WorkspaceTarget};
use crate::geom::{Point, Rect};
use crate::model::{MonitorInfo, Neighbourhood, NewWindow};

const CONFIG: &str = "
workspaces: [{name: '1'}, {name: '2'}, {name: '3'}, {name: '4'}]
scratchpads: [{name: term}]
";

fn monitor(index: i32) -> MonitorInfo {
    let rect = Rect::new(index * 1920, 0, 1920, 1080);
    MonitorInfo {
        device: format!("\\\\.\\DISPLAY{}", index + 1),
        name: String::new(),
        id: String::new(),
        internal: false,
        rect,
        work_area: Rect::new(rect.x, 0, 1920, 1040),
        dpi: 96,
        primary: index == 0,
    }
}

fn model(yaml: &str, monitors: i32) -> Model {
    let config = Arc::new(crate::config::load(yaml).unwrap().config);
    Model::new(config, (0..monitors).map(monitor).collect())
}

fn new_window(hwnd: isize) -> NewWindow {
    NewWindow {
        hwnd: Hwnd(hwnd),
        process: "app".into(),
        class: "Class".into(),
        title: "title".into(),
        rect: Rect::new(100, 100, 800, 600),
        resizable: true,
        maximizable: true,
        minimized: false,
        maximized: false,
    }
}

fn open(model: &mut Model, hwnd: isize) -> WindowId {
    model.cursor = Point { x: 1900, y: 500 };
    let id = model
        .manage(new_window(hwnd), Neighbourhood::Cursor)
        .unwrap();
    model.commit();
    id
}

fn to(model: &mut Model, name: &str) {
    model.focus_workspace(&WorkspaceTarget::Name(name.into()));
    model.commit();
}

fn identity(hwnd: Hwnd) -> (u32, u64) {
    (100 + hwnd.0 as u32, 1000 + hwnd.0 as u64)
}

/// A snapshot with the identities Core would fill in.
fn record(model: &Model) -> Session {
    let mut session = Session::default();
    snapshot(model, &mut session);
    for window in &mut session.windows {
        (window.pid, window.started) = identity(window.hwnd);
    }
    session
}

/// A restart: a new model that adopts what the record says, then the rest.
fn restart(saved: &Session, yaml: &str, monitors: i32, hwnds: &[isize]) -> (Model, bool) {
    let mut model = model(yaml, monitors);
    let focused = model.restore_workspaces(saved);
    let found = adoptions(&model, saved, |hwnd| {
        hwnds.contains(&hwnd.0).then(|| identity(hwnd))
    });
    for window in &found {
        model.manage(
            new_window(window.hwnd.0),
            Neighbourhood::Restored {
                workspace: window.workspace,
                floating: window.floating,
            },
        );
    }
    for hwnd in hwnds {
        model.manage(new_window(*hwnd), Neighbourhood::Startup);
    }
    model.finish_restore();
    model.commit();
    (model, focused)
}

fn workspace_of(model: &Model, hwnd: isize) -> &str {
    let window = model.window_by_hwnd(Hwnd(hwnd)).unwrap();
    &model.workspaces[model.windows[window].workspace].name
}

fn tiles(model: &Model, name: &str) -> Vec<isize> {
    let workspace = model.workspace_by_name(name).unwrap();
    super::tiles(&model.workspaces[workspace].tiling)
        .iter()
        .map(|id| model.windows[*id].hwnd.0)
        .collect()
}

fn displayed(model: &Model, monitor: usize) -> &str {
    let id = model.displayed(model.monitor_order[monitor]).unwrap();
    &model.workspaces[id].name
}

fn focused(model: &Model) -> &str {
    &model.workspaces[model.focused_workspace()].name
}

#[test]
fn windows_return_to_their_workspaces_in_order() {
    let mut before = model(CONFIG, 1);
    for hwnd in 1..=4 {
        open(&mut before, hwnd);
    }
    to(&mut before, "2");
    open(&mut before, 5);
    to(&mut before, "3");
    open(&mut before, 6);
    to(&mut before, "2");

    let (after, restored_focus) = restart(&record(&before), CONFIG, 1, &[1, 2, 3, 4, 5, 6]);

    assert!(restored_focus);
    assert_eq!(focused(&after), "2");
    assert_eq!(displayed(&after, 0), "2");
    for name in ["1", "2", "3"] {
        assert_eq!(tiles(&after, name), tiles(&before, name), "{name}");
    }
}

#[test]
fn each_monitor_shows_what_it_showed_and_layouts_return() {
    let mut before = model(CONFIG, 2);
    before.move_workspace(crate::geom::Direction::Right);
    before.commit();
    to(&mut before, "3");
    before.toggle_layout(LayoutKind::Scroll);
    for hwnd in 1..=3 {
        open(&mut before, hwnd);
    }
    let saved = record(&before);

    let (after, _) = restart(&saved, CONFIG, 2, &[1, 2, 3]);

    assert_eq!(displayed(&after, 0), displayed(&before, 0));
    assert_eq!(displayed(&after, 1), displayed(&before, 1));
    assert_eq!(focused(&after), focused(&before));
    let three = after.workspace_by_name("3").unwrap();
    assert!(after.workspaces[three].tiling.strip().is_some());
    assert_eq!(tiles(&after, "3"), tiles(&before, "3"));
}

#[test]
fn a_layout_edited_in_between_counts_unless_it_was_toggled() {
    let scrolling = CONFIG.replace("{name: '3'}", "{name: '3', layout: scroll}");
    let mut before = model(CONFIG, 1);
    to(&mut before, "3");
    open(&mut before, 1);
    let strip = |model: &Model| {
        let three = model.workspace_by_name("3").unwrap();
        model.workspaces[three].tiling.strip().is_some()
    };
    let (after, _) = restart(&record(&before), &scrolling, 1, &[1]);
    assert!(strip(&after));

    let mut before = model(&scrolling, 1);
    to(&mut before, "3");
    before.toggle_layout(LayoutKind::Tree);
    open(&mut before, 1);
    let (after, _) = restart(&record(&before), &scrolling, 1, &[1]);
    assert!(!strip(&after));
}

#[test]
fn floating_and_minimized_windows_keep_their_state() {
    let mut before = model(CONFIG, 1);
    let floating = open(&mut before, 1);
    let state = before.toggled(
        floating,
        Restored::Floating {
            centered: true,
            on_top: false,
        },
    );
    before.set_state(floating, state);
    let minimized = open(&mut before, 2);
    before.minimized(minimized);
    before.commit();
    let saved = record(&before);

    let mut after = model(CONFIG, 1);
    after.restore_workspaces(&saved);
    for window in adoptions(&after, &saved, |hwnd| Some(identity(hwnd))) {
        let mut new = new_window(window.hwnd.0);
        new.minimized = window.hwnd.0 == 2;
        new.rect = Rect::new(37, 41, 300, 200);
        after.manage(
            new,
            Neighbourhood::Restored {
                workspace: window.workspace,
                floating: window.floating,
            },
        );
    }

    let one = &after.windows[after.window_by_hwnd(Hwnd(1)).unwrap()];
    assert!(matches!(one.state, WindowState::Floating { .. }));
    // Not centred, not clamped: where it is on screen.
    assert_eq!(one.floating_rect, Rect::new(37, 41, 300, 200));
    let two = &after.windows[after.window_by_hwnd(Hwnd(2)).unwrap()];
    assert_eq!(
        two.state,
        WindowState::Minimized {
            prev: Restored::Tiling
        }
    );
}

#[test]
fn scratchpad_windows_go_back_hidden() {
    let mut before = model(CONFIG, 1);
    open(&mut before, 1);
    let second = open(&mut before, 2);
    assert!(before.move_to_scratchpad(second, "term"));
    before.commit();
    assert!(before.toggle_scratchpad("term"));
    before.commit();

    let (after, _) = restart(&record(&before), CONFIG, 1, &[1, 2]);

    assert_eq!(workspace_of(&after, 2), "term");
    assert_eq!(after.shown_scratchpad(), None);
    assert_eq!(focused(&after), "1");
    assert!(after.is_cloaked(after.window_by_hwnd(Hwnd(2)).unwrap()));
}

#[test]
fn a_reused_handle_is_not_the_same_window() {
    let mut before = model(CONFIG, 1);
    to(&mut before, "2");
    open(&mut before, 1);
    let saved = record(&before);
    let after = {
        let mut after = model(CONFIG, 1);
        after.restore_workspaces(&saved);
        after
    };

    let (pid, started) = identity(Hwnd(1));
    assert_eq!(adoptions(&after, &saved, |_| Some((pid, started))).len(), 1);
    assert!(adoptions(&after, &saved, |_| Some((pid + 1, started))).is_empty());
    assert!(adoptions(&after, &saved, |_| Some((pid, started + 1))).is_empty());
    assert!(adoptions(&after, &saved, |_| None).is_empty());
}

#[test]
fn a_workspace_gone_from_the_config_is_skipped() {
    let mut before = model(CONFIG, 1);
    to(&mut before, "4");
    open(&mut before, 1);

    let fewer = "workspaces: [{name: '1'}, {name: 'four'}]";
    let (after, restored_focus) = restart(&record(&before), fewer, 1, &[1]);

    assert!(!restored_focus);
    assert_eq!(workspace_of(&after, 1), "1");
}

#[test]
fn a_missing_monitor_gives_its_workspaces_to_the_primary() {
    let mut before = model(CONFIG, 2);
    // Monitor 2 shows workspace 2; focus stays on monitor 1.
    open(&mut before, 1);
    before.focus_workspace(&WorkspaceTarget::Name("2".into()));
    before.commit();
    // The cursor is on monitor 2.
    before.cursor = Point { x: 3000, y: 500 };
    before.manage(new_window(2), Neighbourhood::Cursor).unwrap();
    before.commit();
    to(&mut before, "1");

    let (after, _) = restart(&record(&before), CONFIG, 1, &[1, 2]);

    assert_eq!(displayed(&after, 0), "1");
    assert_eq!(workspace_of(&after, 2), "2");
}

#[test]
fn more_monitors_than_workspaces_still_gets_one_each() {
    let one = "workspaces: [{name: '1'}]";
    let mut before = model(one, 2);
    open(&mut before, 1);

    let (after, _) = restart(&record(&before), one, 3, &[1]);

    for monitor in 0..3 {
        assert!(after.displayed(after.monitor_order[monitor]).is_some());
    }
    assert_eq!(workspace_of(&after, 1), "1");
}

#[test]
fn a_window_opened_in_between_joins_what_is_shown() {
    let mut before = model(CONFIG, 1);
    to(&mut before, "2");
    open(&mut before, 1);

    let (after, _) = restart(&record(&before), CONFIG, 1, &[9, 1]);

    assert_eq!(workspace_of(&after, 9), "2");
    assert_eq!(tiles(&after, "2"), [1, 9]);
}

#[test]
fn an_empty_record_changes_nothing() {
    let (after, restored_focus) = restart(&Session::default(), CONFIG, 1, &[1]);
    assert!(!restored_focus);
    assert_eq!(workspace_of(&after, 1), "1");
}

#[test]
fn focus_order_follows_the_z_order_with_minimized_last() {
    let mut model = model(CONFIG, 1);
    for hwnd in 1..=3 {
        open(&mut model, hwnd);
    }
    let first = model.window_by_hwnd(Hwnd(1)).unwrap();
    model.minimized(first);
    model.order_focus(&[Hwnd(1), Hwnd(2), Hwnd(3)]);
    let order: Vec<isize> = model.workspaces[model.focused_workspace()]
        .windows
        .iter()
        .map(|id| model.windows[*id].hwnd.0)
        .collect();
    assert_eq!(order, [2, 3, 1]);
}

#[test]
fn hashes_are_fnv1a_and_scratchpads_differ() {
    assert_eq!(hash("a"), 0xaf63_dc4c_8601_ec8c);
    assert_ne!(workspace_hash("term"), scratchpad_hash("term"));
}
