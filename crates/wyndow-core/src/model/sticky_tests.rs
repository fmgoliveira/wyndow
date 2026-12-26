use std::sync::Arc;

use crate::command::{Command, execute};
use crate::geom::{Point, Rect};
use crate::layout::WindowId;
use crate::model::{
    Effect, Hwnd, Model, MonitorInfo, Neighbourhood, NewWindow, WindowState, WorkspaceId,
};
use crate::session::{self, Session};

fn monitor(index: i32) -> MonitorInfo {
    MonitorInfo {
        device: format!("DISPLAY{index}"),
        name: String::new(),
        id: String::new(),
        internal: false,
        rect: Rect::new(index * 1000, 0, 1000, 600),
        work_area: Rect::new(index * 1000, 0, 1000, 560),
        dpi: 96,
        primary: index == 0,
    }
}

/// Workspace 1 and 3 on the first monitor, 2 on the second. `layout` is that of
/// workspace 1 and 3.
fn model_of(monitors: i32, layout: &str) -> Model {
    let yaml = format!(
        "workspaces: [{{name: '1', layout: {layout}}}, \
         {{name: '2', bind_to_monitor: 1}}, {{name: '3', layout: {layout}}}]\n\
         scratchpads: [{{name: 'term'}}]"
    );
    let config = crate::config::load(&yaml).unwrap().config;
    Model::new(Arc::new(config), (0..monitors).map(monitor).collect())
}

fn model() -> Model {
    model_of(2, "tree")
}

fn open(model: &mut Model, hwnd: isize) -> WindowId {
    model.cursor = Point { x: 500, y: 280 };
    let id = model
        .manage(
            NewWindow {
                hwnd: Hwnd(hwnd),
                process: "app".into(),
                class: "Class".into(),
                title: "t".into(),
                rect: Rect::new(100, 100, 300, 200),
                resizable: true,
                maximizable: true,
                minimized: false,
                maximized: false,
            },
            Neighbourhood::Cursor,
        )
        .unwrap();
    model.commit();
    id
}

fn run(model: &mut Model, command: &str) -> Vec<Effect> {
    let command: Command = command.parse().unwrap();
    execute(model, &command, None).unwrap();
    model.commit()
}

fn on(model: &Model, window: WindowId) -> &str {
    &model.workspaces[model.windows[window].workspace].name
}

fn named(model: &Model, name: &str) -> Option<WorkspaceId> {
    model.workspace_by_name(name)
}

/// Two windows on workspace 1, the second one sticky and focused.
fn with_sticky(model: &mut Model) -> (WindowId, WindowId) {
    let tiled = open(model, 1);
    let sticky = open(model, 2);
    run(model, "set-sticky");
    (tiled, sticky)
}

/// Whether a switch hid, showed or moved the window.
fn touched(effects: &[Effect], hwnd: isize) -> bool {
    effects.iter().any(|effect| {
        matches!(effect, Effect::Cloak(of) | Effect::Uncloak(of) | Effect::Place(of, _)
            if of.0 == hwnd)
    })
}

#[test]
fn making_a_tiled_window_sticky_floats_it() {
    let mut model = model();
    let (_, sticky) = with_sticky(&mut model);
    assert!(matches!(
        model.windows[sticky].state,
        WindowState::Floating { .. }
    ));
    assert!(model.is_sticky(sticky));
    run(&mut model, "toggle-sticky");
    assert!(!model.windows[sticky].sticky);
    assert!(matches!(
        model.windows[sticky].state,
        WindowState::Floating { .. }
    ));
    run(&mut model, "toggle-sticky");
    assert!(model.is_sticky(sticky));
    run(&mut model, "set-sticky --off");
    assert!(!model.windows[sticky].sticky);
}

#[test]
fn it_follows_the_switch_untouched_and_the_other_window_is_focused() {
    for layout in ["tree", "scroll"] {
        let mut model = model_of(2, layout);
        let (tiled, sticky) = with_sticky(&mut model);
        run(&mut model, "focus --workspace 3");
        let other = open(&mut model, 3);
        // Back and forth: it is neither hidden, shown nor placed.
        for name in ["1", "3", "1", "3"] {
            let effects = run(&mut model, &format!("focus --workspace {name}"));
            assert!(!touched(&effects, 2), "{layout} {effects:?}");
            assert_eq!(on(&model, sticky), name);
            assert!(!model.is_cloaked(sticky));
            let expected = if name == "1" { tiled } else { other };
            assert_eq!(model.focused_window(), Some(expected), "{layout}");
        }
    }
}

#[test]
fn it_is_focused_when_nothing_else_is_there_and_that_workspace_is_empty() {
    let mut model = model();
    let (_, sticky) = with_sticky(&mut model);
    run(&mut model, "focus --workspace 3");
    assert_eq!(model.focused_window(), Some(sticky));
    let three = named(&model, "3").unwrap();
    assert_eq!(model.own_windows(three).count(), 0);
    // Left with only the sticky window: destroyed.
    run(&mut model, "focus --workspace 1");
    assert_eq!(named(&model, "3"), None);
    assert_eq!(on(&model, sticky), "1");
}

#[test]
fn it_stays_on_its_monitor() {
    let mut model = model();
    let (_, sticky) = with_sticky(&mut model);
    run(&mut model, "focus --workspace 2");
    assert_eq!(on(&model, sticky), "1");
    run(&mut model, "focus --workspace 3");
    run(&mut model, "move-workspace --direction right");
    let first = model.monitor_order[0];
    let ws = model.windows[sticky].workspace;
    assert_eq!(model.workspaces[ws].monitor, first);
    assert_eq!(model.displayed(first), Some(ws));
    assert!(model.is_sticky(sticky));
}

#[test]
fn an_unplugged_monitor_leaves_it_on_screen() {
    let mut model = model();
    open(&mut model, 1);
    run(&mut model, "focus --workspace 2");
    let sticky = open(&mut model, 2);
    run(&mut model, "set-sticky");
    model.update_monitors(&[monitor(0)]);
    model.commit();
    assert_eq!(on(&model, sticky), "1");
    assert!(!model.is_cloaked(sticky));
    let rect = model.windows[sticky].floating_rect;
    assert!(
        model.monitors[model.monitor_order[0]]
            .rect
            .contains(rect.center())
    );
    // The monitor comes back without it.
    model.update_monitors(&[monitor(0), monitor(1)]);
    model.commit();
    assert_eq!(on(&model, sticky), "1");
}

#[test]
fn tiling_it_ends_the_stickiness() {
    for command in ["set-tiling", "toggle-tiling", "toggle-floating"] {
        let mut model = model();
        let (_, sticky) = with_sticky(&mut model);
        run(&mut model, command);
        assert_eq!(
            model.windows[sticky].state,
            WindowState::Tiling,
            "{command}"
        );
        assert!(!model.windows[sticky].sticky, "{command}");
    }
}

#[test]
fn a_fullscreen_or_minimized_window_is_sticky_once_it_floats() {
    let mut model = model();
    open(&mut model, 1);
    let window = open(&mut model, 2);
    run(&mut model, "toggle-fullscreen");
    run(&mut model, "set-sticky");
    assert!(model.windows[window].sticky && !model.is_sticky(window));
    run(&mut model, "focus --workspace 3");
    assert_eq!(on(&model, window), "1");
    run(&mut model, "focus --workspace 1");
    // Back to its tile by itself: it still waits to float.
    run(&mut model, "toggle-fullscreen");
    assert!(model.windows[window].sticky && !model.is_sticky(window));
    run(&mut model, "toggle-floating");
    assert!(model.is_sticky(window));

    model.minimized(window);
    model.commit();
    run(&mut model, "focus --workspace 3");
    assert_eq!(on(&model, window), "1");
    run(&mut model, "focus --workspace 1");
    model.unminimized(window);
    model.commit();
    run(&mut model, "focus --workspace 3");
    assert_eq!(on(&model, window), "3");
}

#[test]
fn moving_it_to_a_workspace_or_scratchpad_ends_the_stickiness() {
    let mut model = model();
    let (_, sticky) = with_sticky(&mut model);
    run(&mut model, "move --workspace 3");
    assert!(!model.windows[sticky].sticky);
    assert_eq!(on(&model, sticky), "3");

    let mut model = self::model();
    let (_, sticky) = with_sticky(&mut model);
    run(&mut model, "move --scratchpad term");
    assert!(!model.windows[sticky].sticky);
    assert_eq!(on(&model, sticky), "term");
    // Nor can one there be made sticky.
    run(&mut model, "toggle-scratchpad --name term");
    let command: Command = "set-sticky".parse().unwrap();
    assert!(execute(&mut model, &command, Some(sticky)).is_err());
    assert!(!model.windows[sticky].sticky);
}

#[test]
fn moving_it_to_another_monitor_by_direction_keeps_it() {
    let mut model = model();
    let (_, sticky) = with_sticky(&mut model);
    for _ in 0..12 {
        if on(&model, sticky) == "2" {
            break;
        }
        run(&mut model, "move --direction right");
    }
    assert_eq!(on(&model, sticky), "2");
    assert!(model.is_sticky(sticky));
}

#[test]
fn the_overview_shows_it_once_and_a_drop_elsewhere_ends_it() {
    let mut model = model();
    let (_, sticky) = with_sticky(&mut model);
    run(&mut model, "focus --workspace 3");
    open(&mut model, 3);
    let monitor = model.monitor_order[0];
    let board = model.overview_board(monitor, 200.0, 10, 8).unwrap();
    let rows: Vec<usize> = board
        .rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.iter().any(|(hwnd, _)| hwnd.0 == 2))
        .map(|(at, _)| at)
        .collect();
    let shown = board
        .workspaces
        .iter()
        .position(|id| model.displayed(monitor) == Some(*id))
        .unwrap();
    assert_eq!(rows, [shown]);
    // Dropped on its own card, nothing changes.
    let own = board.arranged.screens[shown].center();
    model.overview_drop(&board, sticky, own);
    assert!(model.is_sticky(sticky));
    let other = board.arranged.screens[1 - shown].center();
    model.overview_drop(&board, sticky, other);
    model.commit();
    assert!(!model.windows[sticky].sticky);
    assert_eq!(model.windows[sticky].workspace, board.workspaces[1 - shown]);
}

#[test]
fn a_restart_keeps_it_sticky() {
    let mut model = model();
    let (_, sticky) = with_sticky(&mut model);
    let mut saved = Session::default();
    session::snapshot(&model, &mut saved);
    let flags: Vec<(isize, bool)> = saved
        .windows
        .iter()
        .map(|window| (window.hwnd.0, window.sticky))
        .collect();
    assert!(flags.contains(&(2, true)) && flags.contains(&(1, false)));
    let found = session::adoptions(&model, &saved, |_| Some((0, 0)));
    assert!(
        found
            .iter()
            .any(|a| a.sticky && a.floating && a.hwnd.0 == 2)
    );
    assert!(model.is_sticky(sticky));
}

fn on_top(effects: &[Effect]) -> Vec<(isize, bool)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SetOnTop(hwnd, on_top) => Some((hwnd.0, *on_top)),
            _ => None,
        })
        .collect()
}

#[test]
fn it_is_on_top_while_sticky_and_gets_its_own_place_back() {
    let mut model = model();
    open(&mut model, 1);
    let window = open(&mut model, 2);
    assert_eq!(on_top(&run(&mut model, "set-sticky")), [(2, true)]);
    assert_eq!(on_top(&run(&mut model, "focus --workspace 3")), []);
    assert_eq!(on_top(&run(&mut model, "set-sticky --off")), [(2, false)]);
    assert_eq!(on_top(&run(&mut model, "set-sticky")), [(2, true)]);
    assert_eq!(on_top(&run(&mut model, "set-tiling")), [(2, false)]);
    // One that `shown_on_top` keeps above stays there.
    model.set_state(
        window,
        WindowState::Floating {
            centered: true,
            on_top: true,
        },
    );
    model.commit();
    assert_eq!(on_top(&run(&mut model, "set-sticky")), []);
    assert_eq!(on_top(&run(&mut model, "set-sticky --off")), []);
}
