use std::collections::HashMap;
use std::sync::Arc;

use super::*;
use crate::command::WorkspaceTarget;
use crate::geom::Point;
use crate::model::{MonitorInfo, Neighbourhood, NewWindow};

const AREA: Rect = Rect::new(0, 0, 1920, 1040);

fn model_on(yaml: &str, width: i32, height: i32) -> Model {
    let yaml =
        format!("workspaces: [{{name: '1'}}, {{name: '2'}}]\ngaps: {{inner_gap: 0px}}\n{yaml}");
    let config = Arc::new(crate::config::load(&yaml).unwrap().config);
    let monitor = MonitorInfo {
        device: "\\\\.\\DISPLAY1".into(),
        name: String::new(),
        id: String::new(),
        internal: false,
        rect: Rect::new(0, 0, width, height),
        work_area: Rect::new(0, 0, width, height - 40),
        dpi: 96,
        primary: true,
    };
    Model::new(config, vec![monitor])
}

fn model(yaml: &str) -> Model {
    model_on(yaml, 1920, 1080)
}

/// The model with what a window manager would see on screen.
struct World {
    model: Model,
    screen: HashMap<Hwnd, Rect>,
}

impl World {
    fn new(model: Model) -> World {
        World {
            model,
            screen: HashMap::new(),
        }
    }

    fn manage(&mut self, hwnd: isize, class: &str) {
        self.model.cursor = Point { x: 1900, y: 500 };
        let rect = Rect::new(100, 100, 800, 600);
        self.screen.insert(Hwnd(hwnd), rect);
        self.model.manage(
            NewWindow {
                hwnd: Hwnd(hwnd),
                process: "app".into(),
                class: class.into(),
                title: String::new(),
                rect,
                resizable: true,
                maximizable: true,
                minimized: false,
                maximized: false,
            },
            Neighbourhood::Cursor,
        );
    }

    /// Commits and returns the jobs, putting the windows where asked.
    fn step(&mut self, before: &[Shown], opening: &[isize]) -> Vec<AnimJob> {
        let effects = self.model.commit();
        let screen = &self.screen;
        let jobs = plan(
            &Scene {
                model: &self.model,
                before,
                opening: &|hwnd| opening.contains(&hwnd.0),
                running: &|_| None,
                visual: &|hwnd| screen.get(&hwnd).copied(),
                desktop: DESKTOP,
            },
            &effects,
        );
        for effect in effects {
            if let Effect::Place(hwnd, Placement::Rect(rect)) = effect {
                self.screen.insert(hwnd, rect);
            }
        }
        jobs
    }

    fn open(&mut self, hwnd: isize) {
        self.manage(hwnd, "Class");
        let before = shown(&self.model);
        self.step(&before, &[]);
    }

    fn switch(&mut self, name: &str) -> Vec<AnimJob> {
        let before = shown(&self.model);
        self.model
            .focus_workspace(&WorkspaceTarget::Name(name.into()));
        let mut jobs = self.step(&before, &[]);
        jobs.retain(|job| job.desktop.is_none());
        jobs
    }
}

const DESKTOP: Hwnd = Hwnd(999);

#[test]
fn a_neighbour_that_makes_room_resizes_on_a_spring() {
    let mut world = World::new(model(""));
    world.open(1);
    world.manage(2, "Class");
    let before = shown(&world.model);
    let jobs = world.step(&before, &[]);
    let first = jobs.iter().find(|job| job.hwnd == Hwnd(1)).unwrap();
    assert_eq!(first.kind, Kind::Move);
    assert_eq!(first.from.rect, AREA);
    assert_eq!(first.to.rect, Rect::new(0, 0, 960, 1040));
    assert!(matches!(first.motion, Motion::Spring { .. }));
}

#[test]
fn a_settled_newcomer_grows_in() {
    let mut world = World::new(model(""));
    world.manage(1, "Class");
    let id = world.model.window_by_hwnd(Hwnd(1)).unwrap();
    world.model.begin_settle(id, 0);
    let before = shown(&world.model);
    assert!(world.step(&before, &[1]).is_empty(), "still hidden");
    world.model.release(id, 200);
    let jobs = world.step(&before, &[1]);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].kind, Kind::Open);
    assert_eq!((jobs[0].from.scale, jobs[0].from.opacity), (0.92, 0.0));
    assert_eq!(jobs[0].to, Pose::at(AREA));
}

#[test]
fn switching_slides_the_way_the_config_orders_the_workspaces() {
    let slide = "animations: {events: {workspace_switch: {style: slide}}}";
    let mut world = World::new(model(slide));
    world.open(1);
    world.switch("2");
    world.open(2);

    let jobs = world.switch("1");
    let job = |hwnd| *jobs.iter().find(|job| job.hwnd == Hwnd(hwnd)).unwrap();
    // Back to an earlier workspace: everything travels down.
    assert_eq!(job(2).kind, Kind::SwitchOut);
    assert_eq!(job(2).to.rect.y, 1080);
    assert_eq!(job(1).kind, Kind::SwitchIn);
    assert_eq!(job(1).from.rect.y, -1080);
    assert_eq!(job(1).to.rect, AREA);

    let jobs = world.switch("2");
    let job = |hwnd| *jobs.iter().find(|job| job.hwnd == Hwnd(hwnd)).unwrap();
    assert_eq!(job(1).to.rect.y, -1080);
    assert_eq!(job(2).from.rect.y, 1080);
}

#[test]
fn the_axis_can_be_horizontal_and_fade_stays_put() {
    let horizontal = "animations: {events: {workspace_switch: {style: slide, axis: horizontal}}}";
    let mut world = World::new(model_on(horizontal, 1080, 1920));
    world.open(1);
    let jobs = world.switch("2");
    assert_eq!(jobs[0].to.rect.x, -1080);
    assert_eq!(jobs[0].to.rect.y, 0);

    let fade = "animations: {events: {workspace_switch: {style: fade}}}";
    let mut world = World::new(model(fade));
    world.open(1);
    let jobs = world.switch("2");
    assert_eq!(jobs[0].to.opacity, 0.0);
    assert_eq!(jobs[0].to.rect, AREA);

    let none = "animations: {events: {workspace_switch: {style: none}}}";
    let mut world = World::new(model(none));
    world.open(1);
    assert!(world.switch("2").is_empty());
}

#[test]
fn depth_keeps_the_earlier_workspace_behind() {
    let mut world = World::new(model(""));
    world.open(1);
    world.switch("2");
    world.open(2);

    // Back: the later one slides down and off, in front.
    let jobs = world.switch("1");
    let job = |hwnd| *jobs.iter().find(|job| job.hwnd == Hwnd(hwnd)).unwrap();
    assert!(!job(2).depth.unwrap().behind);
    assert_eq!(job(2).to.rect.y, 1080);
    assert!(job(1).depth.unwrap().behind);
    assert!(job(1).from.rect.w < job(1).to.rect.w);
    assert_eq!(job(1).to.rect, AREA);

    // Forward: the earlier one sinks, the later one covers it.
    let jobs = world.switch("2");
    let job = |hwnd| *jobs.iter().find(|job| job.hwnd == Hwnd(hwnd)).unwrap();
    assert!(job(1).depth.unwrap().behind);
    assert_eq!(job(1).from.rect, AREA);
    assert!(job(1).to.rect.w < AREA.w);
    assert!(!job(2).depth.unwrap().behind);
    assert_eq!(job(2).from.rect.y, 1080);
}

#[test]
fn the_desktop_stands_for_an_empty_workspace() {
    let mut world = World::new(model(""));
    world.open(1);
    let switch = |world: &mut World, name: &str| {
        let before = shown(&world.model);
        world
            .model
            .focus_workspace(&WorkspaceTarget::Name(name.into()));
        let jobs = world.step(&before, &[]);
        jobs.into_iter().find(|job| job.desktop.is_some())
    };
    // To an empty one: it comes over the one that sinks.
    let job = switch(&mut world, "2").unwrap();
    assert_eq!((job.hwnd, job.kind), (DESKTOP, Kind::SwitchIn));
    assert!(!job.depth.unwrap().behind);
    assert_eq!(job.to.rect, AREA);
    // And back: it leaves, in front.
    let job = switch(&mut world, "1").unwrap();
    assert_eq!(job.kind, Kind::SwitchOut);
    assert!(!job.depth.unwrap().behind);
    assert_eq!(job.to.rect.y, 1080);
}

#[test]
fn some_windows_never_animate() {
    // UWP.
    let mut world = World::new(model(""));
    world.manage(1, UWP_CLASS);
    let before = shown(&world.model);
    world.step(&before, &[]);
    assert!(world.switch("2").is_empty());

    // `set-animation none`, for that window only.
    let mut world = World::new(model(""));
    world.open(1);
    world.open(2);
    let id = world.model.window_by_hwnd(Hwnd(1)).unwrap();
    world.model.windows[id].animation = AnimationMode::None;
    let jobs = world.switch("2");
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].hwnd, Hwnd(2));

    // Beside a fullscreen window nothing does.
    let mut world = World::new(model(""));
    world.open(1);
    world.open(2);
    let id = world.model.window_by_hwnd(Hwnd(2)).unwrap();
    let fullscreen = WindowState::Fullscreen {
        maximized: false,
        on_top: false,
    };
    world.model.set_state(id, fullscreen);
    let before = shown(&world.model);
    assert!(world.step(&before, &[]).is_empty());
}

#[test]
fn direct_windows_move_but_do_not_slide() {
    let mut world = World::new(model(""));
    world.open(1);
    let id = world.model.window_by_hwnd(Hwnd(1)).unwrap();
    world.model.windows[id].animation = AnimationMode::Direct;
    world.manage(2, "Class");
    let before = shown(&world.model);
    let jobs = world.step(&before, &[]);
    assert!(jobs.iter().find(|job| job.hwnd == Hwnd(1)).unwrap().direct);
    let jobs = world.switch("2");
    assert!(jobs.iter().all(|job| job.hwnd != Hwnd(1)));
}

#[test]
fn closing_shrinks_and_fades() {
    let mut world = World::new(model(""));
    world.open(1);
    let screen = world.screen.clone();
    let job = close(&world.model, Hwnd(1), &|hwnd| screen.get(&hwnd).copied()).unwrap();
    assert_eq!(job.kind, Kind::Close);
    assert_eq!((job.to.scale, job.to.opacity), (0.92, 0.0));
}

#[test]
fn a_scroll_slides_columns_out_and_in_on_their_own_monitor() {
    let yaml = "workspaces: [{name: '1', layout: scroll}]\ngaps: {inner_gap: 0px}";
    let config = Arc::new(crate::config::load(yaml).unwrap().config);
    let monitor = MonitorInfo {
        device: "\\\\.\\DISPLAY1".into(),
        name: String::new(),
        id: String::new(),
        internal: false,
        rect: Rect::new(0, 0, 1920, 1080),
        work_area: AREA,
        dpi: 96,
        primary: true,
    };
    let mut world = World::new(Model::new(config, vec![monitor]));
    world.open(1);
    world.open(2);
    // The third column pushes the first out of view.
    world.manage(3, "Class");
    let before = shown(&world.model);
    let jobs = world.step(&before, &[]);
    let job = |hwnd| *jobs.iter().find(|job| job.hwnd == Hwnd(hwnd)).unwrap();
    assert_eq!(job(1).kind, Kind::SwitchOut);
    assert_eq!(job(1).to.rect, Rect::new(-960, 0, 960, 1040));
    assert_eq!(job(1).clip, Some(AREA));
    assert_eq!(job(2).kind, Kind::Move);
    assert_eq!(job(2).to.rect, Rect::new(0, 0, 960, 1040));

    // Scrolling back brings it in from outside.
    let first = world.model.window_by_hwnd(Hwnd(1)).unwrap();
    let before = shown(&world.model);
    world.model.focus_window(first);
    let jobs = world.step(&before, &[]);
    let job = |hwnd| *jobs.iter().find(|job| job.hwnd == Hwnd(hwnd)).unwrap();
    assert_eq!(job(1).kind, Kind::SwitchIn);
    assert_eq!(job(1).from.rect, Rect::new(-960, 0, 960, 1040));
    // The first and third columns cannot be seen together, so the first is
    // centred (`on_overflow`), and both others are now cut or gone.
    assert_eq!(job(1).to.rect, Rect::new(480, 0, 960, 1040));
    assert_eq!(job(2).kind, Kind::SwitchOut);
    assert_eq!(job(3).kind, Kind::SwitchOut);
    assert_eq!(job(3).to.rect, Rect::new(2400, 0, 960, 1040));
}

#[test]
fn a_scratchpad_slides_in_from_its_edge_and_back() {
    let mut world = World::new(model("scratchpads: [{name: term, size: [50%, 50%]}]"));
    world.open(1);
    world.open(2);
    let second = world.model.window_by_hwnd(Hwnd(2)).unwrap();
    world.model.move_to_scratchpad(second, "term");
    let before = shown(&world.model);
    world.step(&before, &[]);

    let before = shown(&world.model);
    world.model.toggle_scratchpad("term");
    let jobs = world.step(&before, &[]);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].kind, Kind::SwitchIn);
    // The scratchpad is 520 high at 260: all of it starts above the screen.
    assert_eq!(jobs[0].from.rect.y, jobs[0].to.rect.y - 780);
    assert_eq!(jobs[0].clip, Some(AREA));

    let before = shown(&world.model);
    world.model.toggle_scratchpad("term");
    let jobs = world.step(&before, &[]);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].kind, Kind::SwitchOut);
    assert_eq!(jobs[0].to.rect.y, jobs[0].from.rect.y - 780);
}

#[test]
fn a_switch_beside_another_monitor_stays_on_its_own() {
    let config = Arc::new(
        crate::config::load("workspaces: [{name: '1', bind_to_monitor: 1}, {name: '2', bind_to_monitor: 1}, {name: '3'}]
animations: {events: {workspace_switch: {style: slide, axis: horizontal}}}")
            .unwrap()
            .config,
    );
    let monitor = |index: i32| MonitorInfo {
        device: format!("\\\\.\\DISPLAY{}", index + 1),
        name: String::new(),
        id: String::new(),
        internal: false,
        rect: Rect::new(index * 1920, 0, 1920, 1080),
        work_area: Rect::new(index * 1920, 0, 1920, 1040),
        dpi: 96,
        primary: index == 0,
    };
    let mut world = World::new(Model::new(config, vec![monitor(0), monitor(1)]));
    let right = Rect::new(1920, 0, 1920, 1040);
    // Opened with the cursor on the right monitor.
    world.model.cursor = Point { x: 3000, y: 500 };
    let window = NewWindow {
        hwnd: Hwnd(1),
        process: "app".into(),
        class: "Class".into(),
        title: String::new(),
        rect: Rect::new(2000, 100, 800, 600),
        resizable: true,
        maximizable: true,
        minimized: false,
        maximized: false,
    };
    world.model.manage(window, Neighbourhood::Cursor);
    let before = shown(&world.model);
    world.step(&before, &[]);

    // The old workspace leaves to the left, towards the other monitor: its
    // proxy must not be drawn there.
    let jobs = world.switch("2");
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].kind, Kind::SwitchOut);
    assert!(jobs[0].to.rect.x < right.x);
    assert_eq!(jobs[0].clip, Some(right));
    let jobs = world.switch("1");
    assert_eq!(jobs[0].kind, Kind::SwitchIn);
    assert_eq!(jobs[0].clip, Some(right));
}

#[test]
fn a_sticky_window_stands_still_above_a_switch() {
    let mut world = World::new(model(""));
    world.open(1);
    world.open(2);
    let id = world.model.window_by_hwnd(Hwnd(2)).unwrap();
    world.model.set_state(
        id,
        WindowState::Floating {
            centered: true,
            on_top: false,
        },
    );
    world.model.set_sticky(id, true);
    let before = shown(&world.model);
    world.step(&before, &[]);
    // Onto an empty workspace and back, where only the tiled window moves.
    for name in ["2", "1"] {
        let at = world.screen[&Hwnd(2)];
        let jobs = world.switch(name);
        let still: Vec<&AnimJob> = jobs.iter().filter(|job| job.kind == Kind::Stay).collect();
        assert_eq!(still.len(), 1, "{jobs:?}");
        assert_eq!(still[0].hwnd, Hwnd(2));
        assert_eq!((still[0].from, still[0].to), (Pose::at(at), Pose::at(at)));
        assert_eq!(jobs.last().map(|job| job.kind), Some(Kind::Stay));
        assert!(jobs.iter().filter(|job| job.hwnd == Hwnd(2)).count() == 1);
    }
}

/// A job ends by showing its window, unless it is a `SwitchOut`.
#[test]
fn a_column_that_stays_hidden_is_never_shown_by_a_job() {
    let yaml = "workspaces: [{name: '1', layout: scroll}]\ngaps: {inner_gap: 0px}";
    let config = Arc::new(crate::config::load(yaml).unwrap().config);
    let monitor = MonitorInfo {
        device: "\\\\.\\DISPLAY1".into(),
        name: String::new(),
        id: String::new(),
        internal: false,
        rect: Rect::new(0, 0, 1920, 1080),
        work_area: AREA,
        dpi: 96,
        primary: true,
    };
    let mut world = World::new(Model::new(config, vec![monitor]));
    for hwnd in 1..=6 {
        world.open(hwnd);
    }
    // From one end to the other and back: columns cross from one side of the
    // view to the other without being seen, and are placed anew.
    for hwnd in [1, 6, 1, 3, 5, 2] {
        let target = world.model.window_by_hwnd(Hwnd(hwnd)).unwrap();
        let before = shown(&world.model);
        world.model.focus_window(target);
        for job in world.step(&before, &[]) {
            let id = world.model.window_by_hwnd(job.hwnd).unwrap();
            assert!(
                !world.model.is_cloaked(id) || job.kind == Kind::SwitchOut,
                "focus {hwnd}: {job:?}"
            );
        }
    }
}
