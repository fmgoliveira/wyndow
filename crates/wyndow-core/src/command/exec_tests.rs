use std::sync::Arc;

use super::*;
use crate::geom::{Point, Rect};
use crate::model::{Effect, MonitorInfo, Neighbourhood, NewWindow, Placement};

fn model() -> Model {
    let config = crate::config::load(
        "workspaces: [{name: '1'}, {name: '2'}]\ngaps: {inner_gap: 0px}\n\
         window_behavior: {state_defaults: {fullscreen: {maximized: false}}}",
    )
    .unwrap()
    .config;
    let mut model = Model::new(
        Arc::new(config),
        vec![MonitorInfo {
            device: "DISPLAY1".into(),
            name: String::new(),
            id: String::new(),
            internal: false,
            rect: Rect::new(0, 0, 1000, 600),
            work_area: Rect::new(0, 0, 1000, 560),
            dpi: 96,
            primary: true,
        }],
    );
    for hwnd in [1, 2] {
        model.cursor = Point { x: 990, y: 280 };
        model.manage(
            NewWindow {
                hwnd: Hwnd(hwnd),
                process: "app".into(),
                class: "Class".into(),
                title: "t".into(),
                rect: Rect::new(0, 0, 400, 300),
                resizable: true,
                maximizable: true,
                minimized: false,
                maximized: false,
            },
            Neighbourhood::Cursor,
        );
        model.commit();
    }
    model
}

fn run(model: &mut Model, command: &str) -> (Option<Action>, Vec<Effect>) {
    let command: Command = command.parse().unwrap();
    let action = execute(model, &command, None).unwrap();
    (action, model.commit())
}

fn placed(effects: &[Effect], hwnd: isize) -> Option<Placement> {
    effects.iter().find_map(|effect| match effect {
        Effect::Place(found, placement) if found.0 == hwnd => Some(*placement),
        _ => None,
    })
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> Option<Placement> {
    Some(Placement::Rect(Rect::new(x, y, w, h)))
}

#[test]
fn window_commands_change_the_model() {
    let mut model = model();
    let (_, effects) = run(&mut model, "focus --direction left");
    assert!(effects.contains(&Effect::Focus(Some(Hwnd(1)))));
    let (_, effects) = run(&mut model, "move --direction right");
    assert_eq!(placed(&effects, 1), rect(500, 0, 500, 560));
    let (_, effects) = run(&mut model, "resize --width +10%");
    assert_eq!(placed(&effects, 1), rect(400, 0, 600, 560));
    let (_, effects) = run(&mut model, "toggle-floating --centered");
    assert_eq!(placed(&effects, 1), rect(300, 130, 400, 300));
    assert_eq!(placed(&effects, 2), rect(0, 0, 1000, 560));
    let (_, effects) = run(&mut model, "toggle-floating --centered");
    assert_eq!(placed(&effects, 1), rect(400, 0, 600, 560));
    let (_, effects) = run(&mut model, "set-floating --centered false");
    assert_eq!(placed(&effects, 1), rect(300, 130, 400, 300));
    let (_, effects) = run(&mut model, "set-tiling");
    assert_eq!(placed(&effects, 1), rect(400, 0, 600, 560));
    let (_, effects) = run(&mut model, "toggle-tiling");
    assert_eq!(placed(&effects, 1), rect(300, 130, 400, 300));
    run(&mut model, "toggle-tiling");
    // Not maximized by this config: the whole monitor.
    let (_, effects) = run(&mut model, "toggle-fullscreen");
    assert_eq!(placed(&effects, 1), rect(0, 0, 1000, 600));
    let (_, effects) = run(&mut model, "toggle-fullscreen");
    assert_eq!(placed(&effects, 1), rect(400, 0, 600, 560));
    let (_, effects) = run(&mut model, "wm-redraw");
    assert_eq!(placed(&effects, 2), rect(0, 0, 400, 560));
}

#[test]
fn commands_with_outside_effects() {
    let mut model = model();
    for (command, expected) in [
        ("close", Action::Close(Hwnd(2))),
        ("toggle-minimized", Action::Minimize(Hwnd(2))),
        ("wm-exit", Action::Exit),
        ("wm-reload-config", Action::ReloadConfig),
        ("shell-exec wt -d .", Action::ShellExec("wt -d .".into())),
        (
            "wm-enable-binding-mode --name resize",
            Action::EnableBindingMode("resize".into()),
        ),
    ] {
        assert_eq!(run(&mut model, command).0, Some(expected), "{command}");
    }
    assert_eq!(
        run(&mut model, "wm-toggle-pause").0,
        Some(Action::PauseChanged)
    );
    assert!(model.paused);
}

#[test]
fn workspace_commands() {
    let mut model = model();
    let (_, effects) = run(&mut model, "move --workspace 2");
    assert!(effects.contains(&Effect::Cloak(Hwnd(2))));
    let (_, effects) = run(&mut model, "focus --workspace 2");
    assert!(effects.contains(&Effect::Uncloak(Hwnd(2))));
    assert!(effects.contains(&Effect::Cloak(Hwnd(1))));
}

#[test]
fn commands_without_a_window_or_a_task_fail() {
    let mut model = model();
    run(&mut model, "focus --workspace 2");
    for command in [
        "close",
        "toggle-floating",
        "toggle-tiling-direction",
        "presel --direction left",
    ] {
        let command: Command = command.parse().unwrap();
        assert!(execute(&mut model, &command, None).is_err(), "{command:?}");
    }
}
