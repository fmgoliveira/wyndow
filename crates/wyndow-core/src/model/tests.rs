use std::sync::Arc;

use super::*;
use crate::command::{Delta, LayoutKind, WorkspaceTarget};
use crate::geom::{Direction, Length};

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
    let yaml = if yaml.contains("workspaces:") {
        yaml.to_owned()
    } else {
        format!(
            "workspaces: [{{name: '1'}}, {{name: '2'}}, {{name: '3'}}, {{name: '4'}}]\n\
             gaps: {{inner_gap: 0px}}\n{yaml}"
        )
    };
    let config = Arc::new(crate::config::load(&yaml).unwrap().config);
    Model::new(config, (0..monitors).map(monitor).collect())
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

/// Opens a window with the cursor near the right edge of the first monitor.
fn open(model: &mut Model, hwnd: isize) -> WindowId {
    model.cursor = Point { x: 1900, y: 500 };
    let id = model
        .manage(new_window(hwnd), Neighbourhood::Cursor)
        .unwrap();
    model.commit();
    id
}

fn name_of(model: &Model, workspace: WorkspaceId) -> &str {
    &model.workspaces[workspace].name
}

fn focused_name(model: &Model) -> &str {
    name_of(model, model.focused_workspace())
}

fn to(model: &mut Model, name: &str) -> Vec<Effect> {
    model.focus_workspace(&WorkspaceTarget::Name(name.into()));
    model.commit()
}

fn names(model: &Model) -> Vec<&str> {
    model
        .sorted_workspaces()
        .into_iter()
        .map(|id| name_of(model, id))
        .collect()
}

fn places(effects: &[Effect]) -> Vec<(isize, Placement)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Place(hwnd, placement) => Some((hwnd.0, *placement)),
            _ => None,
        })
        .collect()
}

#[test]
fn commit_returns_only_changes() {
    let mut model = model("", 1);
    model.cursor = Point { x: 5, y: 5 };
    model.manage(new_window(1), Neighbourhood::Cursor);
    let effects = model.commit();
    assert_eq!(
        places(&effects),
        vec![(1, Placement::Rect(Rect::new(0, 0, 1920, 1040)))]
    );
    assert!(effects.contains(&Effect::Focus(Some(Hwnd(1)))));
    assert!(model.commit().is_empty());
    model.cursor = Point { x: 1900, y: 500 };
    model.manage(new_window(2), Neighbourhood::Cursor);
    assert_eq!(
        places(&model.commit()),
        vec![
            (2, Placement::Rect(Rect::new(960, 0, 960, 1040))),
            (1, Placement::Rect(Rect::new(0, 0, 960, 1040))),
        ]
    );
}

#[test]
fn state_transitions() {
    let mut model = model("", 1);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    let floating = model.default_state(StateKind::Floating);

    let next = model.toggled(b, floating);
    model.set_state(b, next);
    assert_eq!(model.windows[b].state.kind(), StateKind::Floating);
    // The sibling takes the whole area, and the floating window keeps its size.
    let effects = model.commit();
    assert!(places(&effects).contains(&(1, Placement::Rect(Rect::new(0, 0, 1920, 1040)))));
    assert!(places(&effects).contains(&(2, Placement::Rect(Rect::new(560, 220, 800, 600)))));

    // Toggling again goes back to the same tile.
    let next = model.toggled(b, floating);
    model.set_state(b, next);
    assert_eq!(model.windows[b].state, WindowState::Tiling);
    assert!(places(&model.commit()).contains(&(2, Placement::Rect(Rect::new(960, 0, 960, 1040)))));

    // Fullscreen (maximized by default), then minimized, then back to it.
    let full = model.default_state(StateKind::Fullscreen);
    let next = model.toggled(b, full);
    model.set_state(b, next);
    assert!(places(&model.commit()).contains(&(2, Placement::Maximized)));
    model.minimized(b);
    assert_eq!(model.focused_window(), Some(a));
    model.commit();
    model.unminimized(b);
    assert_eq!(
        model.windows[b].state,
        WindowState::Fullscreen {
            maximized: true,
            on_top: false
        }
    );
    // Toggling fullscreen off returns to the state before it.
    let next = model.toggled(b, full);
    assert_eq!(next, WindowState::Tiling);
}

#[test]
fn initial_states() {
    let mut model = model("", 1);
    let mut dialog = new_window(1);
    dialog.resizable = false;
    let id = model.manage(dialog, Neighbourhood::Cursor).unwrap();
    assert_eq!(model.windows[id].state.kind(), StateKind::Floating);

    let mut game = new_window(2);
    game.rect = Rect::new(-1, -1, 1922, 1082);
    let id = model.manage(game, Neighbourhood::Cursor).unwrap();
    assert_eq!(model.windows[id].state.kind(), StateKind::Fullscreen);

    let mut hidden = new_window(3);
    hidden.minimized = true;
    let id = model.manage(hidden, Neighbourhood::Cursor).unwrap();
    assert_eq!(model.windows[id].state.kind(), StateKind::Minimized);
    assert_ne!(model.focused_window(), Some(id));
    assert!(model.manage(new_window(3), Neighbourhood::Cursor).is_none());
}

#[test]
fn workspaces_are_created_bound_and_destroyed() {
    let yaml = "workspaces: [{name: a}, {name: b, bind_to_monitor: 1}, \
                {name: c, keep_alive: true}, {name: d}]";
    let mut model = model(yaml, 2);
    // Monitor 0 takes the first unbound one, monitor 1 the one bound to it.
    assert_eq!(names(&model), vec!["a", "b"]);

    // Empty and hidden workspaces are destroyed, unless `keep_alive`.
    to(&mut model, "c");
    assert_eq!(names(&model), vec!["b", "c"]);
    to(&mut model, "d");
    assert_eq!(names(&model), vec!["b", "c", "d"]);

    // A workspace binds to the monitor where it is first shown.
    to(&mut model, "b");
    to(&mut model, "a");
    let a = model.workspace_by_name("a").unwrap();
    assert_eq!(model.workspaces[a].monitor, model.monitor_order[1]);
    // One with a window survives being hidden.
    model.cursor = Point { x: 2000, y: 5 };
    model.manage(new_window(1), Neighbourhood::Cursor);
    to(&mut model, "b");
    assert!(model.workspace_by_name("a").is_some());
}

#[test]
fn focusing_a_workspace_on_another_monitor_does_not_move_it() {
    let mut model = model("general: {cursor_jump: {enabled: true}}", 2);
    assert_eq!(focused_name(&model), "1");
    let effects = to(&mut model, "2");
    assert_eq!(focused_name(&model), "2");
    let two = model.workspace_by_name("2").unwrap();
    assert_eq!(model.workspaces[two].monitor, model.monitor_order[1]);
    assert!(effects.contains(&Effect::CursorTo(Point { x: 2880, y: 520 })));
    assert!(effects.contains(&Effect::Focus(None)));
}

#[test]
fn switching_cloaks_the_old_and_uncloaks_the_new() {
    let mut model = model("", 1);
    open(&mut model, 1);
    let effects = to(&mut model, "2");
    assert!(effects.contains(&Effect::Cloak(Hwnd(1))));
    assert_eq!(model.cloaked_windows().collect::<Vec<_>>(), vec![Hwnd(1)]);
    let effects = to(&mut model, "1");
    assert!(effects.contains(&Effect::Uncloak(Hwnd(1))));
    // Nothing moved, so nothing is placed again.
    assert!(places(&effects).is_empty());
    assert_eq!(model.cloaked_windows().count(), 0);
}

#[test]
fn recent_and_toggle_on_refocus() {
    let mut toggling = model("general: {toggle_workspace_on_refocus: true}", 1);
    to(&mut toggling, "2");
    to(&mut toggling, "2");
    assert_eq!(focused_name(&toggling), "1");
    toggling.focus_workspace(&WorkspaceTarget::Recent);
    assert_eq!(focused_name(&toggling), "2");

    let mut staying = model("general: {toggle_workspace_on_refocus: false}", 1);
    to(&mut staying, "2");
    assert!(to(&mut staying, "2").is_empty());
    assert_eq!(focused_name(&staying), "2");
}

#[test]
fn next_and_previous() {
    let mut model = model("", 1);
    open(&mut model, 1);
    to(&mut model, "3");
    open(&mut model, 2);
    // Active ones only: 1 and 3.
    model.focus_workspace(&WorkspaceTarget::NextActive);
    assert_eq!(focused_name(&model), "1");
    model.focus_workspace(&WorkspaceTarget::PrevActive);
    assert_eq!(focused_name(&model), "3");
    // All of them, wrapping.
    model.focus_workspace(&WorkspaceTarget::Next);
    assert_eq!(focused_name(&model), "4");
    model.focus_workspace(&WorkspaceTarget::Next);
    assert_eq!(focused_name(&model), "1");
    model.focus_workspace(&WorkspaceTarget::Prev);
    assert_eq!(focused_name(&model), "4");
}

#[test]
fn move_to_workspace_keeps_focus_here() {
    let mut model = model("", 1);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    let moved = model.focused_window().unwrap();
    model.move_to_workspace(moved, &WorkspaceTarget::Name("2".into()));
    let effects = model.commit();
    assert_eq!(focused_name(&model), "1");
    assert_eq!(model.focused_window(), Some(a));
    assert!(effects.contains(&Effect::Cloak(Hwnd(2))));
    to(&mut model, "2");
    assert_eq!(model.focused_window(), Some(b));
}

#[test]
fn move_workspace_to_another_monitor() {
    let mut model = model("", 2);
    open(&mut model, 1);
    model.move_workspace(Direction::Right);
    model.commit();
    assert_eq!(focused_name(&model), "1");
    let one = model.workspace_by_name("1").unwrap();
    assert_eq!(model.workspaces[one].monitor, model.monitor_order[1]);
    // The monitor it left shows another workspace.
    let left = model.displayed(model.monitor_order[0]).unwrap();
    assert_ne!(left, one);
    // Nothing further right.
    model.move_workspace(Direction::Right);
    assert!(model.commit().is_empty());
}

#[test]
fn focus_order_is_most_recent_first() {
    let mut model = model("", 1);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    let c = open(&mut model, 3);
    let order = |model: &Model| model.workspaces[model.focused_workspace()].windows.clone();
    assert_eq!(order(&model), vec![c, b, a]);
    model.focused(a);
    assert_eq!(order(&model), vec![a, c, b]);
    // Closing the focused window hands focus to the next most recent.
    model.unmanage(a);
    assert_eq!(model.focused_window(), Some(c));
    assert!(model.commit().contains(&Effect::Focus(Some(Hwnd(3)))));
}

#[test]
fn focusing_a_hidden_window_shows_its_workspace() {
    let mut model = model("", 1);
    let a = open(&mut model, 1);
    to(&mut model, "2");
    model.focused(a);
    assert_eq!(focused_name(&model), "1");
    assert!(model.commit().contains(&Effect::Uncloak(Hwnd(1))));
}

#[test]
fn directional_focus_move_and_resize() {
    let mut model = model("", 2);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    model.focus_direction(Direction::Left);
    assert_eq!(model.focused_window(), Some(a));
    assert!(model.move_direction(a, Direction::Right));
    assert!(places(&model.commit()).contains(&(1, Placement::Rect(Rect::new(960, 0, 960, 1040)))));
    model.resize(
        a,
        Some(Delta {
            negative: false,
            amount: Length::Percent(10.0),
        }),
        None,
    );
    assert!(places(&model.commit()).contains(&(1, Placement::Rect(Rect::new(768, 0, 1152, 1040)))));
    // Past the last window, focus crosses to the other monitor and back.
    model.focus_direction(Direction::Right);
    assert_eq!(focused_name(&model), "2");
    model.focus_direction(Direction::Left);
    assert_eq!(model.focused_window(), Some(a));
    model.focus_direction(Direction::Left);
    assert_eq!(model.focused_window(), Some(b));
}

#[test]
fn mouse_resize_changes_ratios_and_drag_snaps_back() {
    let mut model = model("", 1);
    let a = open(&mut model, 1);
    open(&mut model, 2);
    model.moved_by_user(a, Rect::new(0, 0, 1200, 1040));
    let effects = model.commit();
    assert!(places(&effects).contains(&(1, Placement::Rect(Rect::new(0, 0, 1200, 1040)))));
    assert!(places(&effects).contains(&(2, Placement::Rect(Rect::new(1200, 0, 720, 1040)))));
    model.moved_by_user(a, Rect::new(300, 200, 1200, 1040));
    assert_eq!(
        places(&model.commit()),
        vec![(1, Placement::Rect(Rect::new(0, 0, 1200, 1040)))]
    );
}

#[test]
fn minimized_windows_return_to_their_tile() {
    let mut model = model("", 1);
    let a = open(&mut model, 1);
    open(&mut model, 2);
    open(&mut model, 3);
    let before = model.tiled_rects(model.focused_workspace());
    model.minimized(a);
    model.commit();
    model.cursor = Point { x: 5, y: 5 };
    model.unminimized(a);
    assert_eq!(model.tiled_rects(model.focused_workspace()), before);
}

#[test]
fn pause_stops_placement() {
    let mut model = model("", 1);
    open(&mut model, 1);
    model.toggle_pause();
    model.commit();
    model.redraw();
    assert!(places(&model.commit()).is_empty());
    model.toggle_pause();
    assert_eq!(places(&model.commit()).len(), 1);
}

#[test]
fn ignored_windows_are_left_alone() {
    let mut model = model("", 1);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    model.ignore(b);
    assert_eq!(model.focused_window(), Some(a));
    assert!(places(&model.commit()).iter().all(|(hwnd, _)| *hwnd == 1));
    let effects = to(&mut model, "2");
    assert!(!effects.contains(&Effect::Cloak(Hwnd(2))));
    model.unmanage(b);
    assert!(model.window_by_hwnd(Hwnd(2)).is_none());
}

#[test]
fn cycle_focus_walks_states() {
    let mut model = model("", 1);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    model.set_state(b, model.default_state(StateKind::Floating).into());
    model.focus_window(a);
    model.cycle_focus();
    assert_eq!(model.focused_window(), Some(b));
    model.cycle_focus();
    assert_eq!(model.focused_window(), Some(a));
}

/// Budget: under 64 KB for 100 windows and 9 workspaces, summed from the sizes
/// of what the model holds (slot maps add a 4-byte version per entry).
#[test]
fn memory_of_100_windows() {
    let mut model = model(
        "workspaces: [{name: '1'}, {name: '2'}, {name: '3'}, {name: '4'}, {name: '5'}, \
         {name: '6'}, {name: '7'}, {name: '8'}, {name: '9'}]",
        2,
    );
    for hwnd in 0..100 {
        to(&mut model, &(hwnd % 9 + 1).to_string());
        model.cursor = Point { x: 900, y: 500 };
        let mut window = new_window(hwnd);
        window.process = "process-name".into();
        window.class = "SomeWindowClassName".into();
        window.title = "A fairly long window title - Application".into();
        model.manage(window, Neighbourhood::Startup);
        model.commit();
    }
    let windows: usize = model
        .windows
        .values()
        .map(|w| size_of::<Window>() + 4 + w.process.len() + w.class.len() + w.title.len())
        .sum();
    let handles = model.windows.len() * (size_of::<(Hwnd, WindowId)>() + 1) * 2;
    let workspaces: usize = model
        .workspaces
        .values()
        .map(|ws| {
            size_of::<Workspace>()
                + ws.windows.capacity() * size_of::<WindowId>()
                // A split and a leaf per window.
                + ws.tiling.tree().map_or(0, |tree| tree.len()) * 2 * 48
        })
        .sum();
    let monitors = model.monitors.len() * size_of::<Monitor>();
    let total = size_of::<Model>() + windows + handles + workspaces + monitors;
    println!("model for 100 windows: {total} bytes");
    assert!(total < 64 * 1024, "{total}");
}

#[test]
fn floating_windows_nudge_and_cross_monitors() {
    let mut model = model("", 2);
    let a = open(&mut model, 1);
    model.set_state(a, model.default_state(StateKind::Floating).into());
    let at = |model: &Model| {
        let rect = model.windows[a].floating_rect;
        (rect.x, rect.y)
    };
    // 800x600 centred on 1920x1040.
    assert_eq!(at(&model), (560, 220));
    // 800 is 0.42 of the width: a third of the free 1120 px.
    assert!(model.move_direction(a, Direction::Right));
    assert_eq!(at(&model), (933, 220));
    // Within reach of the edge: snaps to it.
    assert!(model.move_direction(a, Direction::Right));
    assert_eq!(at(&model), (1120, 220));
    // From the edge: onto the next monitor, at its near edge.
    assert!(model.move_direction(a, Direction::Right));
    assert_eq!(at(&model), (1920, 220));
    assert_eq!(focused_name(&model), "2");
    assert_eq!(model.focused_window(), Some(a));
    // 600 is 0.58 of the height: a third of the free 440 px.
    assert!(model.move_direction(a, Direction::Up));
    assert_eq!(at(&model), (1920, 74));
    assert!(model.move_direction(a, Direction::Up));
    assert_eq!(at(&model), (1920, 0));
    // Nothing above.
    assert!(!model.move_direction(a, Direction::Up));
}

fn rects(model: &Model, workspace: WorkspaceId) -> Vec<(isize, i32, i32, i32, i32)> {
    let mut all: Vec<_> = model
        .tiled_rects(workspace)
        .iter()
        .map(|(id, r)| (model.windows[*id].hwnd.0, r.x, r.y, r.w, r.h))
        .collect();
    all.sort_unstable();
    all
}

#[test]
fn presel_beats_the_cursor() {
    let mut model = model("", 2);
    let first = open(&mut model, 1);
    assert!(model.preselect(Direction::Down));
    // The cursor is on the other monitor.
    model.cursor = Point { x: 2500, y: 500 };
    let second = model.manage(new_window(2), Neighbourhood::Cursor).unwrap();
    model.commit();
    let workspace = model.windows[first].workspace;
    assert_eq!(model.windows[second].workspace, workspace);
    assert_eq!(
        rects(&model, workspace),
        [(1, 0, 0, 1920, 520), (2, 0, 520, 1920, 520)]
    );
    assert_eq!(model.presel(), None, "used up");
}

#[test]
fn presel_expires_when_focus_moves() {
    let mut model = model("", 1);
    let first = open(&mut model, 1);
    open(&mut model, 2);
    model.focused(first);
    model.commit();
    assert!(model.preselect(Direction::Up));
    model.focus_direction(Direction::Right);
    model.commit();
    assert_eq!(model.presel(), None);
}

#[test]
fn repeating_a_presel_cancels_it() {
    let mut model = model("", 1);
    assert!(!model.presel_command(Direction::Left), "no window");
    open(&mut model, 1);
    assert!(model.presel_command(Direction::Left));
    // Another side replaces the presel.
    assert!(model.presel_command(Direction::Down));
    assert_eq!(model.presel().map(|p| p.side), Some(Direction::Down));
    assert!(model.presel_command(Direction::Down));
    assert_eq!(model.presel(), None);
    // And once more chooses it again.
    assert!(model.presel_command(Direction::Down));
    assert_eq!(model.presel().map(|p| p.side), Some(Direction::Down));
}

#[test]
fn repeating_a_presel_keeps_it_when_turned_off() {
    let mut model = model("layout: {presel_repeat_cancels: false}", 1);
    open(&mut model, 1);
    assert!(model.presel_command(Direction::Left));
    assert!(model.presel_command(Direction::Left));
    assert_eq!(model.presel().map(|p| p.side), Some(Direction::Left));
}

#[test]
fn presel_can_be_cancelled_and_needs_a_tile() {
    let mut model = model("", 1);
    assert!(!model.preselect(Direction::Left), "no window");
    open(&mut model, 1);
    assert!(model.preselect(Direction::Left));
    model.cancel_presel();
    open(&mut model, 2);
    assert_eq!(
        rects(&model, model.focused_workspace()),
        [(1, 0, 0, 960, 1040), (2, 960, 0, 960, 1040)]
    );
}

#[test]
fn rotate_flips_the_parent_split() {
    let mut model = model("", 1);
    open(&mut model, 1);
    let second = open(&mut model, 2);
    model.rotate(second);
    assert_eq!(
        rects(&model, model.focused_workspace()),
        [(1, 0, 0, 1920, 520), (2, 0, 520, 1920, 520)]
    );
}

#[test]
fn moving_off_the_edge_enters_the_next_monitor() {
    let mut model = model("", 2);
    open(&mut model, 1);
    let moving = open(&mut model, 2);
    // Two tiles stacked on the second monitor.
    for (hwnd, y) in [(3, 100), (4, 1000)] {
        model.cursor = Point { x: 2880, y };
        model
            .manage(new_window(hwnd), Neighbourhood::Cursor)
            .unwrap();
        model.commit();
    }
    model.focus_window(moving);
    model.commit();
    let target = model.displayed(model.monitor_order[1]).unwrap();
    assert!(model.move_direction(moving, Direction::Right));
    model.commit();
    assert_eq!(model.windows[moving].workspace, target);
    assert_eq!(model.focused_window(), Some(moving));
    // It takes the left half of one of the tiles on the near edge.
    insta::assert_compact_debug_snapshot!(
        rects(&model, target),
        @"[(2, 1920, 0, 480, 1040), (3, 2400, 0, 480, 1040), (4, 2880, 0, 960, 1040)]"
    );
    // The origin collapses onto its remaining window.
    let origin = model.displayed(model.monitor_order[0]).unwrap();
    assert_eq!(rects(&model, origin), [(1, 0, 0, 1920, 1040)]);
}

#[test]
fn moving_off_the_last_edge_does_nothing() {
    let mut model = model("", 1);
    let only = open(&mut model, 1);
    assert!(!model.move_direction(only, Direction::Left));
}

#[test]
fn a_minimum_size_pushes_the_split() {
    let mut model = model("", 1);
    open(&mut model, 1);
    open(&mut model, 2);
    assert!(model.placed_larger(Hwnd(1), (960, 1040), (1200, 1040)));
    let effects = model.commit();
    assert_eq!(
        places(&effects),
        [
            (2, Placement::Rect(Rect::new(1200, 0, 720, 1040))),
            (1, Placement::Rect(Rect::new(0, 0, 1200, 1040))),
        ]
    );
    // Told again, there is nothing new to do.
    assert!(!model.placed_larger(Hwnd(1), (960, 1040), (1200, 1040)));
}

#[test]
fn minimums_that_cannot_both_fit_float_the_newer() {
    let mut model = model("", 1);
    let older = open(&mut model, 1);
    let newer = open(&mut model, 2);
    model.placed_larger(Hwnd(2), (960, 1040), (1100, 1040));
    model.commit();
    model.placed_larger(Hwnd(1), (820, 1040), (1100, 1040));
    let effects = model.commit();
    assert!(effects.contains(&Effect::TooSmallTile(Hwnd(2))));
    assert_eq!(model.windows[older].state, WindowState::Tiling);
    assert_eq!(model.windows[newer].state.kind(), StateKind::Floating);
    assert!(places(&effects).contains(&(1, Placement::Rect(Rect::new(0, 0, 1920, 1040)))));
}

#[test]
fn shrinking_by_hand_forgets_the_minimum() {
    let mut model = model("", 1);
    let first = open(&mut model, 1);
    open(&mut model, 2);
    model.placed_larger(Hwnd(1), (960, 1040), (1200, 1040));
    model.commit();
    // Dragging its right edge in proves the minimum wrong.
    model.moved_by_user(first, Rect::new(0, 0, 700, 1040));
    assert_eq!(model.windows[first].min_size, (0, 0));
    assert!(places(&model.commit()).contains(&(1, Placement::Rect(Rect::new(0, 0, 700, 1040)))));
}

fn shown(model: &Model, monitor: usize) -> &str {
    name_of(
        model,
        model.displayed(model.monitor_order[monitor]).unwrap(),
    )
}

#[test]
fn an_unplugged_monitor_gives_its_workspaces_back() {
    let mut model = model("", 2);
    open(&mut model, 1);
    model.cursor = Point { x: 2880, y: 500 };
    let right = model.manage(new_window(2), Neighbourhood::Cursor).unwrap();
    model.commit();
    model.focus_window(model.window_by_hwnd(Hwnd(1)).unwrap());
    model.commit();
    let away = model.windows[right].workspace;
    assert_eq!((shown(&model, 0), shown(&model, 1)), ("1", "2"));

    assert!(model.update_monitors(&[monitor(0)]));
    let effects = model.commit();
    assert_eq!(model.monitor_order.len(), 1);
    assert_eq!(model.windows[right].workspace, away);
    assert_eq!(model.workspaces[away].monitor, model.monitor_order[0]);
    // What was on screen stays; the arriving workspace waits behind it.
    assert_eq!(focused_name(&model), "1");
    assert!(effects.contains(&Effect::Cloak(Hwnd(2))));

    assert!(model.update_monitors(&[monitor(0), monitor(1)]));
    let effects = model.commit();
    assert_eq!((shown(&model, 0), shown(&model, 1)), ("1", "2"));
    assert_eq!(model.workspaces[away].monitor, model.monitor_order[1]);
    assert!(effects.contains(&Effect::Uncloak(Hwnd(2))));
    assert!(places(&effects).contains(&(2, Placement::Rect(Rect::new(1920, 0, 1920, 1040)))));
}

#[test]
fn a_display_change_with_nothing_new_does_nothing() {
    let mut model = model("", 2);
    assert!(!model.update_monitors(&[monitor(1), monitor(0)]));
    assert!(!model.update_monitors(&[]), "asleep");
    assert_eq!(model.monitor_order.len(), 2);
}

#[test]
fn a_renamed_monitor_is_matched_by_its_rect() {
    let mut model = model("", 2);
    let second = model.monitor_order[1];
    let mut renamed = monitor(1);
    renamed.device = "\\\\.\\DISPLAY7".into();
    assert!(model.update_monitors(&[monitor(0), renamed]));
    assert_eq!(model.monitor_order[1], second);
    assert_eq!(model.monitors[second].device, "\\\\.\\DISPLAY7");
}

#[test]
fn a_new_dpi_scales_the_gaps() {
    let mut model = model("workspaces: [{name: '1'}]\ngaps: {inner_gap: 4px}", 1);
    open(&mut model, 1);
    open(&mut model, 2);
    let mut scaled = monitor(0);
    scaled.dpi = 144;
    assert!(model.update_monitors(&[scaled]));
    let rects = rects(&model, model.focused_workspace());
    assert_eq!(rects[1].1 - (rects[0].1 + rects[0].3), 6);
}

/// Opens a window that has to settle, as Core does.
fn open_unsettled(model: &mut Model, hwnd: isize) -> (WindowId, Vec<Effect>) {
    model.cursor = Point { x: 1900, y: 500 };
    let id = model
        .manage(new_window(hwnd), Neighbourhood::Cursor)
        .unwrap();
    model.begin_settle(id, 0);
    let effects = model.commit();
    (id, effects)
}

fn focuses(effects: &[Effect]) -> Vec<Option<Hwnd>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Focus(hwnd) => Some(*hwnd),
            _ => None,
        })
        .collect()
}

#[test]
fn a_new_window_holds_its_place_hidden_until_settled() {
    let mut model = model("", 1);
    open(&mut model, 1);
    let (new, effects) = open_unsettled(&mut model, 2);
    assert!(model.is_pending(new));
    // Hidden first, then the neighbour makes room; it is not placed or focused.
    assert_eq!(effects[0], Effect::Cloak(Hwnd(2)));
    assert_eq!(
        places(&effects),
        [(1, Placement::Rect(Rect::new(0, 0, 960, 1040)))]
    );
    assert!(focuses(&effects).is_empty());
    model.redraw();
    assert!(!model.commit().contains(&Effect::Uncloak(Hwnd(2))));

    model.release(new, 150);
    let effects = model.commit();
    assert!(places(&effects).contains(&(2, Placement::Rect(Rect::new(960, 0, 960, 1040)))));
    assert!(effects.contains(&Effect::Uncloak(Hwnd(2))));
    assert_eq!(focuses(&effects), [Some(Hwnd(2))]);
    assert_eq!(model.next_settle_deadline(), None);
}

#[test]
fn floating_windows_are_not_hidden() {
    let mut model = model("window_behavior: {initial_state: floating}", 1);
    let (new, effects) = open_unsettled(&mut model, 1);
    assert!(!model.is_pending(new));
    assert!(!effects.contains(&Effect::Cloak(Hwnd(1))));
}

#[test]
fn a_rule_can_skip_the_wait() {
    let mut model = model("", 1);
    let id = model.manage(new_window(1), Neighbourhood::Cursor).unwrap();
    let command = "settle --ms 0".parse().unwrap();
    crate::command::execute(&mut model, &command, Some(id)).unwrap();
    model.begin_settle(id, 0);
    assert!(!model.is_pending(id));
    assert!(model.is_enforced(id, 100), "still enforced");
}

#[test]
fn pausing_shows_the_unsettled() {
    let mut model = model("", 1);
    let (new, _) = open_unsettled(&mut model, 1);
    model.toggle_pause();
    assert!(model.commit().contains(&Effect::Uncloak(Hwnd(1))));
    assert!(!model.is_pending(new));
}

#[test]
fn a_pending_window_that_closes_is_forgotten() {
    let mut model = model("", 1);
    let (new, _) = open_unsettled(&mut model, 1);
    model.unmanage(new);
    assert_eq!(model.next_settle_deadline(), None);
}

#[test]
fn settling_does_not_take_the_focus_back() {
    let mut model = model("", 1);
    open(&mut model, 1);
    let (new, _) = open_unsettled(&mut model, 2);
    // A click on the other window.
    model.foreground_moved(Hwnd(1));
    model.focused(model.window_by_hwnd(Hwnd(1)).unwrap());
    model.commit();
    model.release(new, 150);
    let effects = model.commit();
    assert!(effects.contains(&Effect::Uncloak(Hwnd(2))));
    assert!(focuses(&effects).is_empty());
}

#[test]
fn equalize_shares_the_workspace_evenly() {
    let mut model = model("", 1);
    // A half and two quarters become three thirds.
    for hwnd in 1..=3 {
        open(&mut model, hwnd);
    }
    model.equalize();
    insta::assert_compact_debug_snapshot!(
        rects(&model, model.focused_workspace()),
        @"[(1, 0, 0, 640, 1040), (2, 640, 520, 1280, 520), (3, 640, 0, 1280, 520)]"
    );
}

#[test]
fn toggling_the_direction_presels_across_and_back() {
    let mut model = model("", 1);
    let lone = open(&mut model, 1);
    assert!(model.toggle_tiling_direction());
    assert_eq!(
        model.presel(),
        Some(Presel {
            target: lone,
            side: Direction::Down
        })
    );
    assert!(model.toggle_tiling_direction());
    assert_eq!(model.presel(), None);
    // Side by side, so the next goes below; stacked, so it goes right.
    let second = open(&mut model, 2);
    model.toggle_tiling_direction();
    assert_eq!(model.presel().map(|p| p.side), Some(Direction::Down));
    model.cancel_presel();
    model.rotate(second);
    model.toggle_tiling_direction();
    assert_eq!(model.presel().map(|p| p.side), Some(Direction::Right));
}

const SCROLLING: &str = "workspaces: [{name: '1', layout: scroll}]
gaps: {inner_gap: 0px}";

fn rect_of(model: &Model, window: WindowId) -> Rect {
    match model.applied(window) {
        Some(Placement::Rect(rect)) => rect,
        other => panic!("not placed at a rect: {other:?}"),
    }
}

#[test]
fn a_column_scrolled_away_is_hidden_and_stays_on_its_monitor() {
    let mut model = model(SCROLLING, 1);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    assert_eq!(rect_of(&model, a), Rect::new(0, 0, 960, 1040));
    assert_eq!(rect_of(&model, b), Rect::new(960, 0, 960, 1040));

    model.cursor = Point { x: 1900, y: 500 };
    model.manage(new_window(3), Neighbourhood::Cursor).unwrap();
    let effects = model.commit();
    let c = model.window_by_hwnd(Hwnd(3)).unwrap();
    // The first column scrolled out: hidden before anything is placed over it.
    assert_eq!(effects.first(), Some(&Effect::Cloak(Hwnd(1))));
    assert!(model.is_cloaked(a));
    assert_eq!(rect_of(&model, c), Rect::new(960, 0, 960, 1040));
    assert_eq!(rect_of(&model, b), Rect::new(0, 0, 960, 1040));
    assert_eq!(rect_of(&model, a), Rect::new(0, 0, 960, 1040));

    // Focusing it scrolls back, and the other end hides.
    model.focus_direction(Direction::Left);
    model.commit();
    model.focus_direction(Direction::Left);
    let effects = model.commit();
    assert!(effects.contains(&Effect::Uncloak(Hwnd(1))));
    assert!(model.is_cloaked(c) && !model.is_cloaked(a));
    // A redraw does not show what is out of view.
    model.redraw();
    assert!(!model.commit().contains(&Effect::Uncloak(Hwnd(3))));
}

#[test]
fn toggle_layout_converts_both_ways() {
    let mut model = model("", 1);
    model.cursor = Point { x: 5, y: 5 };
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    // Over the right half: it splits that one top and bottom.
    model.cursor = Point { x: 1900, y: 900 };
    let c = model.manage(new_window(3), Neighbourhood::Cursor).unwrap();
    model.commit();
    let tree = [a, b, c].map(|id| rect_of(&model, id));

    model.toggle_layout(LayoutKind::Scroll);
    model.commit();
    assert!(model.is_scrolling());
    // Two columns: the left window, and the stacked pair.
    assert_eq!(rect_of(&model, a), Rect::new(0, 0, 960, 1040));
    assert_eq!(rect_of(&model, b), Rect::new(960, 0, 960, 520));
    assert_eq!(rect_of(&model, c), Rect::new(960, 520, 960, 520));

    // Naming the layout in use switches back.
    model.toggle_layout(LayoutKind::Scroll);
    model.commit();
    assert!(!model.is_scrolling());
    assert_eq!([a, b, c].map(|id| rect_of(&model, id)), tree);
}

#[test]
fn moving_a_window_between_a_strip_and_the_next_monitor() {
    let yaml = "workspaces: [{name: '1', layout: scroll}, {name: '2', layout: scroll}]
gaps: {inner_gap: 0px}";
    let mut model = model(yaml, 2);
    let a = open(&mut model, 1);
    // Alone in its column and at the strip's end: on to the next monitor.
    assert!(model.move_direction(a, Direction::Right));
    model.commit();
    // The only window of that strip fills it.
    assert_eq!(rect_of(&model, a), Rect::new(1920, 0, 1920, 1040));
}

#[test]
fn a_minimized_window_returns_to_its_column() {
    let mut model = model(SCROLLING, 1);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    model.move_direction(b, Direction::Left);
    model.commit();
    model.minimized(b);
    model.commit();
    assert_eq!(rect_of(&model, a), Rect::new(0, 0, 1920, 1040));
    model.unminimized(b);
    model.commit();
    assert_eq!(rect_of(&model, b), Rect::new(0, 520, 960, 520));
}

const PADS: &str = "workspaces: [{name: '1'}, {name: '2'}]
gaps: {inner_gap: 0px}
scratchpads: [{name: term, size: [50%, 50%]}, {name: notes, hide_on_focus_loss: false}]";

fn toggled(model: &mut Model, name: &str) -> Vec<Effect> {
    assert!(model.toggle_scratchpad(name));
    model.commit()
}

#[test]
fn a_scratchpad_is_shown_over_the_workspace_and_hidden_again() {
    let mut model = model(PADS, 1);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    // Toggling an empty one does nothing.
    assert!(toggled(&mut model, "term").is_empty());
    assert!(model.move_to_scratchpad(b, "term"));
    model.commit();
    assert!(model.is_cloaked(b) && !model.is_cloaked(a));
    assert_eq!(model.focused_window(), Some(a));
    assert_eq!(rect_of(&model, a), Rect::new(0, 0, 1920, 1040));

    let effects = toggled(&mut model, "term");
    assert!(effects.contains(&Effect::Uncloak(Hwnd(2))));
    assert!(effects.contains(&Effect::SetOnTop(Hwnd(2), true)));
    assert_eq!(rect_of(&model, b), Rect::new(480, 260, 960, 520));
    assert_eq!(model.focused_window(), Some(b));
    assert!(!model.is_cloaked(a), "the workspace stays behind it");
    // It is not one of the workspaces.
    assert_eq!(names(&model), ["1"]);

    let effects = toggled(&mut model, "term");
    assert!(effects.contains(&Effect::Cloak(Hwnd(2))));
    assert!(effects.contains(&Effect::SetOnTop(Hwnd(2), false)));
    assert_eq!(model.focused_window(), Some(a));
    assert!(!model.toggle_scratchpad("nothing"));
}

#[test]
fn focus_leaving_hides_a_scratchpad_unless_told_not_to() {
    let mut model = model(PADS, 1);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    let c = open(&mut model, 3);
    model.move_to_scratchpad(b, "term");
    model.move_to_scratchpad(c, "notes");
    model.commit();

    toggled(&mut model, "term");
    model.focused(a);
    model.commit();
    assert_eq!(model.shown_scratchpad(), None);
    assert!(model.is_cloaked(b));

    toggled(&mut model, "notes");
    model.focused(a);
    model.commit();
    assert!(model.shown_scratchpad().is_some());
    // Another takes its place.
    toggled(&mut model, "term");
    assert!(model.is_cloaked(c) && !model.is_cloaked(b));
}

#[test]
fn windows_join_a_focused_scratchpad_and_leave_it_by_a_move() {
    let mut model = model(PADS, 1);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    model.move_to_scratchpad(b, "term");
    model.commit();
    toggled(&mut model, "term");
    let c = open(&mut model, 3);
    assert_eq!(model.windows[c].workspace, model.windows[b].workspace);
    // At the edge it stays in: only `move --workspace` takes it out.
    assert!(
        !model.move_direction(c, Direction::Right)
            || model.is_scratchpad(model.windows[c].workspace)
    );

    model.move_to_workspace(c, &WorkspaceTarget::Name("1".into()));
    model.commit();
    assert_eq!(model.windows[c].workspace, model.windows[a].workspace);
    // The focus stays in the scratchpad, which still shows.
    assert_eq!(model.focused_window(), Some(b));

    // Asking for the workspace behind goes back to it.
    to(&mut model, "1");
    assert_eq!(model.shown_scratchpad(), None);
    assert!(matches!(model.focused_window(), Some(id) if id == a || id == c));

    toggled(&mut model, "term");
    model.unmanage(b);
    model.commit();
    assert_eq!(model.shown_scratchpad(), None);
}

#[test]
fn presel_and_resize_overlays_know_their_places() {
    let mut model = model("", 1);
    let a = open(&mut model, 1);
    assert!(
        model.resize_borders().is_empty(),
        "a lone window has no split"
    );
    model.preselect(Direction::Down);
    assert_eq!(model.presel_rect(), Some(Rect::new(0, 520, 1920, 520)));
    model.cancel_presel();
    assert_eq!(model.presel_rect(), None);
    open(&mut model, 2);
    model.focus_window(a);
    model.commit();
    let borders = model.resize_borders();
    assert_eq!(borders.as_slice(), [(Rect::new(960, 0, 0, 1040), 0.5)]);
}

#[test]
fn a_dragged_window_splits_the_one_it_is_dropped_on() {
    let mut model = model("", 1);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    // Over its own slot, or off every tile: back it goes.
    assert_eq!(model.drop_plan(b, Point { x: 1500, y: 500 }), None);
    // Without it the other fills the screen: wider than tall, left half.
    let cursor = Point { x: 100, y: 500 };
    let plan = model.drop_plan(b, cursor).unwrap();
    assert_eq!(plan.preview(), Rect::new(0, 0, 960, 1040));
    model.dropped(b, cursor);
    model.commit();
    assert_eq!(rect_of(&model, b), Rect::new(0, 0, 960, 1040));
    assert_eq!(rect_of(&model, a), Rect::new(960, 0, 960, 1040));
    assert_eq!(model.focused_window(), Some(b));
    // A drop that does nothing places it again where it was.
    model.dropped(b, Point { x: 100, y: 500 });
    assert!(
        model
            .commit()
            .iter()
            .any(|effect| matches!(effect, Effect::Place(Hwnd(2), _)))
    );
}

#[test]
fn a_dragged_window_moves_to_an_empty_monitor_and_splits_a_full_one() {
    let mut model = model("", 2);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    // The second monitor shows an empty workspace.
    let over = Point { x: 2500, y: 500 };
    assert!(matches!(
        model.drop_plan(b, over),
        Some(DropPlan::Onto { .. })
    ));
    model.dropped(b, over);
    model.commit();
    assert_eq!(rect_of(&model, b), Rect::new(1920, 0, 1920, 1040));
    assert_eq!(rect_of(&model, a), Rect::new(0, 0, 1920, 1040));
    // And back beside the first, on its right half.
    model.dropped(b, Point { x: 1500, y: 500 });
    model.commit();
    assert_eq!(rect_of(&model, b), Rect::new(960, 0, 960, 1040));
}

#[test]
fn a_rule_sends_a_settling_newcomer_to_a_scratchpad() {
    let mut model = model(PADS, 1);
    let a = open(&mut model, 1);
    model.cursor = Point { x: 1900, y: 500 };
    let b = model.manage(new_window(2), Neighbourhood::Cursor).unwrap();
    // As Core does: the window's rules run, then its settle begins.
    assert!(model.move_to_scratchpad(b, "term"));
    model.begin_settle(b, 0);
    model.commit();
    model.release(b, 200);
    model.commit();
    assert!(
        model.is_cloaked(b),
        "hidden until the scratchpad is asked for"
    );
    assert_eq!(model.focused_window(), Some(a));
    toggled(&mut model, "term");
    assert!(!model.is_cloaked(b));
    assert_eq!(rect_of(&model, b), Rect::new(480, 260, 960, 520));
}

#[test]
fn borderless_fullscreen_stays_on_its_monitor_and_moves_whole() {
    let mut model = model(
        "window_behavior: {state_defaults: {fullscreen: {maximized: false}}}",
        2,
    );
    let first = model.monitor_order[0];
    let second = model.monitor_order[1];
    // The cursor is on the other monitor than the one the game fills.
    model.cursor = model.monitors[second].rect.center();
    let mut game = new_window(1);
    game.resizable = false;
    game.maximizable = false;
    game.rect = model.monitors[first].rect;
    let id = model.manage(game, Neighbourhood::Cursor).unwrap();
    assert_eq!(model.windows[id].state.kind(), StateKind::Fullscreen);
    let on = |model: &Model| model.workspaces[model.windows[id].workspace].monitor;
    assert_eq!(on(&model), first);
    model.commit();

    model.resize(
        id,
        Some(Delta {
            negative: false,
            amount: Length::Percent(10.0),
        }),
        None,
    );
    assert!(places(&model.commit()).is_empty());

    assert!(model.move_direction(id, Direction::Right));
    assert_eq!(on(&model), second);
    let there = model.monitors[second].rect;
    assert!(places(&model.commit()).contains(&(1, Placement::Rect(there))));
}

fn board(model: &Model) -> Board {
    model
        .overview_board(model.monitor_order[0], 0.25, 20, 4)
        .unwrap()
}

/// The middle of a window's tile in the overview.
fn in_overview(board: &Board, hwnd: isize) -> Point {
    let tile = board
        .arranged
        .tiles
        .iter()
        .find(|tile| tile.window == Hwnd(hwnd))
        .unwrap();
    tile.rect.center()
}

fn workspace_of(model: &Model, window: WindowId) -> &str {
    name_of(model, model.windows[window].workspace)
}

/// Two windows side by side on workspace 1, shown, and one on workspace 2.
fn overview_model() -> (Model, WindowId, WindowId, WindowId) {
    let mut model = model("", 1);
    to(&mut model, "2");
    let c = open(&mut model, 3);
    to(&mut model, "1");
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    (model, a, b, c)
}

#[test]
fn a_click_in_the_overview_goes_to_what_is_there() {
    let (mut model, a, _, c) = overview_model();
    let shown = board(&model);
    model.overview_click(&shown, in_overview(&shown, 1));
    assert_eq!(model.focused_window(), Some(a));

    model.overview_click(&shown, in_overview(&shown, 3));
    model.commit();
    assert_eq!(focused_name(&model), "2");
    assert_eq!(model.focused_window(), Some(c));

    // The empty part of the other card, and then the backdrop.
    let shown = board(&model);
    let screen = shown.arranged.screens[0];
    let card_edge = Point {
        x: screen.x - 2,
        y: screen.y + 2,
    };
    model.overview_click(&shown, card_edge);
    model.commit();
    assert_eq!(focused_name(&model), "1");
    model.overview_click(&shown, Point { x: 5, y: 5 });
    assert!(model.commit().is_empty());
    // A click on the workspace already focused does not go back to the last.
    model.overview_click(&board(&model), card_edge);
    model.commit();
    assert_eq!(focused_name(&model), "1");
}

#[test]
fn a_drop_on_a_window_splits_it_on_the_side_of_the_cursor() {
    let (mut model, a, b, c) = overview_model();
    let shown = board(&model);
    let target = shown
        .arranged
        .tiles
        .iter()
        .find(|tile| tile.window == Hwnd(3))
        .unwrap()
        .rect;
    let left = Point {
        x: target.x + target.w / 8,
        y: target.center().y,
    };
    assert_eq!(model.overview_drag(&shown, in_overview(&shown, 1)), Some(a));
    model.overview_drop(&shown, a, left);
    model.commit();
    assert_eq!(workspace_of(&model, a), "2");
    let two = model.windows[c].workspace;
    let rects = model.tiled_rects(two);
    let of = |id| rects.iter().find(|(w, _)| *w == id).unwrap().1;
    assert!(of(a).x < of(c).x);
    // What is displayed and focused stays.
    assert_eq!(focused_name(&model), "1");
    assert_eq!(model.focused_window(), Some(b));
}

#[test]
fn a_drop_on_an_empty_part_moves_and_outside_every_card_does_nothing() {
    let (mut model, a, _, _) = overview_model();
    let shown = board(&model);
    model.overview_drop(&shown, a, Point { x: 5, y: 5 });
    assert!(model.commit().is_empty());

    let screen = shown.arranged.screens[1];
    let edge = Point {
        x: screen.x - 2,
        y: screen.center().y,
    };
    model.overview_drop(&shown, a, edge);
    model.commit();
    assert_eq!(workspace_of(&model, a), "2");

    // On its own card's empty part it stays.
    let shown = board(&model);
    let screen = shown.arranged.screens[1];
    model.overview_drop(
        &shown,
        a,
        Point {
            x: screen.x - 2,
            y: screen.center().y,
        },
    );
    assert!(model.commit().is_empty());
}

#[test]
fn a_drop_rearranges_within_a_workspace() {
    let (mut model, a, b, _) = overview_model();
    let shown = board(&model);
    let target = shown
        .arranged
        .tiles
        .iter()
        .find(|tile| tile.window == Hwnd(1))
        .unwrap()
        .rect;
    let left = Point {
        x: target.x + target.w / 8,
        y: target.center().y,
    };
    model.overview_drop(&shown, b, left);
    model.commit();
    let rects = model.tiled_rects(model.windows[a].workspace);
    let of = |id| rects.iter().find(|(w, _)| *w == id).unwrap().1;
    assert!(of(b).x < of(a).x);
    assert_eq!(model.focused_window(), Some(b));
}

#[test]
fn zones_agree_with_what_a_drop_does() {
    let (model, a, _, c) = overview_model();
    let shown = board(&model);
    let zones = model.overview_zones(&shown, a);
    let at = |point| zones.iter().find(|zone| zone.hit.contains(point));
    let tile = |hwnd| {
        shown
            .arranged
            .tiles
            .iter()
            .find(|tile| tile.window == Hwnd(hwnd))
            .unwrap()
            .rect
    };
    // Over itself: nothing.
    let own = at(tile(1).center()).unwrap();
    assert_eq!((own.card, own.preview), (None, None));
    // The left of the window on the other card.
    let target = tile(3);
    let point = Point {
        x: target.x + target.w / 8,
        y: target.y + target.h / 4,
    };
    let zone = at(point).unwrap();
    assert!(zone.card.is_some_and(|card| card.contains(point)));
    let preview = zone.preview.unwrap();
    assert!(preview.x == target.x && preview.w < target.w);
    let (mut dropped, ..) = overview_model();
    dropped.overview_drop(&shown, a, point);
    dropped.commit();
    let rects = dropped.tiled_rects(dropped.windows[c].workspace);
    let landed = rects.iter().find(|(id, _)| *id == a).unwrap().1;
    assert_eq!(shown.arranged.to_overlay(1, landed), preview);
    assert_eq!(at(Point { x: 5, y: 5 }), None);
}

#[test]
fn drops_in_a_strip_reach_columns_beside_the_screen() {
    let yaml = "workspaces: [{name: '1', layout: scroll, scroll: {column_width: 60%}}, {name: '2'}]\n\
                gaps: {inner_gap: 0px}";
    let mut model = model(yaml, 1);
    let a = open(&mut model, 1);
    let b = open(&mut model, 2);
    let c = open(&mut model, 3);
    let shown = board(&model);
    let screen = shown.arranged.screens[0];
    let column = |hwnd| {
        shown
            .arranged
            .tiles
            .iter()
            .find(|tile| tile.window == Hwnd(hwnd))
            .unwrap()
            .rect
    };
    // The first column has scrolled off, beside the card.
    let off = column(1);
    assert!(off.x < screen.x);
    let point = Point {
        x: off.x + off.w / 8,
        y: off.center().y,
    };
    assert_eq!(model.overview_drag(&shown, point), Some(a));
    model.overview_drop(&shown, c, point);
    model.commit();
    let rects = model.tiled_rects(model.windows[a].workspace);
    let of = |id| rects.iter().find(|(w, _)| *w == id).unwrap().1;
    assert!(of(c).x < of(a).x && of(a).x < of(b).x);
}
