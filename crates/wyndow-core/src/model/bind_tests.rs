//! Binding workspaces to monitors (T50, D60).

use std::sync::Arc;

use crate::command::WorkspaceTarget;
use crate::geom::{Direction, Rect};
use crate::model::{Model, MonitorInfo};

/// Monitor `n` of a desk, at column `column`. The laptop's own screen is 0.
fn screen(n: u32, column: i32) -> MonitorInfo {
    let rect = Rect::new(column * 1000, 0, 1000, 1000);
    MonitorInfo {
        device: format!("DISPLAY{}", column + 1),
        name: match n {
            0 => String::new(),
            1 | 2 => "DELL U2723QE".into(),
            _ => "LG HDR 4K".into(),
        },
        id: format!(r"\\?\DISPLAY#MOD{n}#UID{n}"),
        internal: n == 0,
        rect,
        work_area: rect,
        dpi: 96,
        primary: column == 0,
    }
}

/// The monitors `of`, left to right.
fn desk(of: &[u32]) -> Vec<MonitorInfo> {
    of.iter().zip(0..).map(|(n, at)| screen(*n, at)).collect()
}

fn model(bindings: &[&str], monitors: &[u32]) -> Model {
    let workspaces: Vec<String> = bindings
        .iter()
        .zip(1..)
        .map(|(binding, n)| match *binding {
            "" => format!("{{name: '{n}'}}"),
            binding => format!("{{name: '{n}', keep_alive: true, bind_to_monitor: {binding}}}"),
        })
        .collect();
    let yaml = format!("workspaces: [{}]", workspaces.join(", "));
    let config = crate::config::load(&yaml).unwrap().config;
    Model::new(Arc::new(config), desk(monitors))
}

/// The number in the id of the monitor the workspace `name` is on.
fn on(model: &Model, name: &str) -> u32 {
    let id = model.workspace_by_name(name).unwrap();
    let path = &model.monitors[model.workspaces[id].monitor].id;
    path.rsplit("UID").next().unwrap().parse().unwrap()
}

/// What every monitor shows, left to right, and the focused workspace.
fn seen(model: &Model) -> (Vec<String>, String) {
    let name = |id| model.workspaces[id].name.to_string();
    let shown = model
        .monitor_order
        .iter()
        .map(|id| name(model.displayed(*id).unwrap()))
        .collect();
    (shown, name(model.focused_workspace()))
}

fn places(model: &Model) -> Vec<(String, u32)> {
    model
        .sorted_workspaces()
        .into_iter()
        .map(|id| model.workspaces[id].name.to_string())
        .map(|name| (name.clone(), on(model, &name)))
        .collect()
}

fn focus(model: &mut Model, name: &str) {
    model.focus_workspace(&WorkspaceTarget::Name(name.into()));
}

#[test]
fn every_way_of_naming_a_monitor() {
    let bindings = [
        "2",
        "'dell u2723qe'",
        "'DELL U2723QE#2'",
        "'id:mod3#'",
        "internal",
        "primary",
        "['Nothing', 'id:nothing', 9, 'LG HDR 4K']",
    ];
    let model = model(&bindings, &[1, 0, 2, 3]);
    let found: Vec<u32> = (1..=7).map(|n| on(&model, &n.to_string())).collect();
    assert_eq!(found, [2, 1, 2, 3, 0, 1, 3]);
}

#[test]
fn nothing_connected_matches_as_without_a_binding() {
    let mut model = model(&["'DELL U2723QE#2'", "[]", ""], &[1]);
    assert_eq!(seen(&model).0, ["1"]);
    focus(&mut model, "2");
    assert_eq!(on(&model, "2"), 1);
}

#[test]
fn the_switch_turns_every_binding_off() {
    let yaml = "general: {bind_workspaces: false}\n\
                workspaces: [{name: a, bind_to_monitor: 1}, {name: b, bind_to_monitor: internal}]";
    let config = Arc::new(crate::config::load(yaml).unwrap().config);
    let mut model = Model::new(config, desk(&[0, 1]));
    assert_eq!(places(&model), [("a".into(), 0), ("b".into(), 1)]);
    model.update_monitors(&desk(&[0]));
    model.update_monitors(&desk(&[0, 1]));
    assert_eq!(places(&model), [("a".into(), 0), ("b".into(), 1)]);
}

#[test]
fn a_reload_moves_nothing_that_is_open() {
    let mut model = model(&["0", "1"], &[1, 2]);
    let yaml = "workspaces: [{name: '1', bind_to_monitor: 1}, {name: '2', bind_to_monitor: 0}]";
    model.set_config(Arc::new(crate::config::load(yaml).unwrap().config));
    assert_eq!(places(&model), [("1".into(), 1), ("2".into(), 2)]);
}

#[test]
fn connecting_moves_open_workspaces_to_their_monitor() {
    let mut model = model(&["internal", "'LG HDR 4K'", ""], &[0]);
    focus(&mut model, "2");
    model.update_monitors(&desk(&[0, 3]));
    assert_eq!(places(&model), [("1".into(), 0), ("2".into(), 3)]);
    // It had the focus and keeps it.
    assert_eq!(seen(&model), (vec!["1".into(), "2".into()], "2".into()));
}

#[test]
fn a_list_falls_back_and_returns() {
    let mut model = model(&["['LG HDR 4K', internal]", ""], &[1, 0, 3]);
    model.update_monitors(&desk(&[1, 0]));
    assert_eq!(on(&model, "1"), 0);
    model.update_monitors(&desk(&[1, 0, 3]));
    assert_eq!(on(&model, "1"), 3);
}

#[test]
fn moved_by_hand_stays_until_the_monitors_change() {
    let mut model = model(&["'LG HDR 4K'", ""], &[1, 3]);
    focus(&mut model, "1");
    model.move_workspace(Direction::Left);
    assert_eq!(on(&model, "1"), 1);
    // A work area or arrangement change is not a change of monitors.
    let mut smaller = desk(&[1, 3]);
    smaller[0].work_area.h -= 40;
    assert!(model.update_monitors(&smaller));
    assert_eq!(on(&model, "1"), 1);
    model.update_monitors(&desk(&[1, 3, 2]));
    assert_eq!(on(&model, "1"), 3);
    focus(&mut model, "1");
    model.move_workspace(Direction::Left);
    model.update_monitors(&desk(&[1, 3]));
    assert_eq!(on(&model, "1"), 3);
}

#[test]
fn a_number_counted_differently_moves_nothing() {
    let mut model = model(&["0", "1", "2"], &[1, 2, 3]);
    model.update_monitors(&desk(&[2, 3]));
    // 1 lost its monitor and goes to the one now counted 0. The others stay.
    assert_eq!(
        places(&model),
        [("1".into(), 2), ("2".into(), 2), ("3".into(), 3)]
    );
    model.update_monitors(&desk(&[1, 2, 3]));
    assert_eq!(
        places(&model),
        [("1".into(), 1), ("2".into(), 2), ("3".into(), 3)]
    );
}

#[test]
fn a_number_connected_at_its_position_gets_its_workspace() {
    let mut model = model(&["1", ""], &[1]);
    focus(&mut model, "1");
    model.update_monitors(&desk(&[1, 2]));
    assert_eq!(on(&model, "1"), 2);
}

#[test]
fn a_monitor_is_known_again_in_another_order_and_under_another_device_name() {
    let mut model = model(&["'id:mod1#'", "'id:mod2#'", ""], &[1, 2]);
    model.update_monitors(&desk(&[2]));
    model.update_monitors(&desk(&[2, 1]));
    assert_eq!(on(&model, "1"), 1);
    assert_eq!(on(&model, "2"), 2);
}

#[test]
fn equal_names_count_from_the_left() {
    let mut model = model(&["'DELL U2723QE'", "'DELL U2723QE#2'"], &[1, 2]);
    assert_eq!([on(&model, "1"), on(&model, "2")], [1, 2]);
    // The left one alone answers to the plain name only.
    model.update_monitors(&desk(&[2]));
    assert_eq!([on(&model, "1"), on(&model, "2")], [2, 2]);
}

#[test]
fn primary_follows_the_main_monitor_when_it_goes() {
    let mut model = model(&["primary", ""], &[1, 2]);
    model.update_monitors(&desk(&[2]));
    assert_eq!(on(&model, "1"), 2);
}

/// A wake from sleep or a dock: monitors drop and come back one by one, in any
/// order, and the end is as the start.
#[test]
fn dropping_and_adding_again_changes_nothing() {
    let cases: [[&str; 4]; 3] = [
        ["", "", "", ""],
        ["0", "1", "2", ""],
        [
            "'DELL U2723QE#2'",
            "'LG HDR 4K'",
            "[internal, 0]",
            "primary",
        ],
    ];
    let all = [1, 0, 3];
    let orders = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for bindings in cases {
        for focused in ["1", "2", "3"] {
            for first in all {
                for order in orders {
                    let mut model = model(&bindings, &all);
                    focus(&mut model, focused);
                    let before = (seen(&model), places(&model));
                    // Only `first` is left, then the others come back.
                    let mut present = vec![first];
                    model.update_monitors(&desk(&present));
                    for n in order.map(|at| all[at]) {
                        if n == first {
                            continue;
                        }
                        present.push(n);
                        present.sort_by_key(|n| all.iter().position(|a| a == n));
                        model.update_monitors(&desk(&present));
                    }
                    assert_eq!(
                        (seen(&model), places(&model)),
                        before,
                        "{bindings:?}, focus {focused}, {first} left, order {order:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn an_empty_workspace_on_screen_comes_back() {
    let mut model = model(&["", "", ""], &[1, 2]);
    focus(&mut model, "2");
    assert_eq!(seen(&model).0, ["1", "2"]);
    model.update_monitors(&desk(&[1]));
    assert_eq!(model.workspace_by_name("2"), None);
    model.update_monitors(&desk(&[1, 2]));
    assert_eq!(seen(&model), (vec!["1".into(), "2".into()], "2".into()));
}

#[test]
fn a_returning_monitor_leaves_a_focus_the_user_moved() {
    let mut model = model(&["", "", ""], &[1, 2]);
    focus(&mut model, "2");
    model.update_monitors(&desk(&[1]));
    focus(&mut model, "3");
    model.update_monitors(&desk(&[1, 2]));
    assert_eq!(seen(&model), (vec!["3".into(), "2".into()], "3".into()));
}
