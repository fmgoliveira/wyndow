//! T52: swipes made of synthetic frames, on real windows. None is left hidden,
//! after a switch, a cancel, silence or a kill in the middle of one.

use std::time::Duration;

use wyndow_platform::trace::Kind;
use wyndow_platform::window::{self, Hwnd};

use crate::anim::measure;
use crate::restart::{Picture, picture};
use crate::windows::TestWindows;
use crate::{CONFIG, Check, Wm, milliseconds, open_windows};

/// On each of the two workspaces.
const WINDOWS: usize = 15;

// Three fingers on a touchpad of 1200 by 800 units, a frame every 8 ms; a whole
// step is 200 units.
/// Fast enough and far enough: fingers up, to the next workspace.
const THROUGH: &str = "debug-swipe 3 0 -10 20 lift";
/// Slow and short, down: springs back.
const CANCEL: &str = "debug-swipe 3 0 1 60 lift";
/// The same without lifting, and no more reports: springs back by itself.
const SILENT: &str = "debug-swipe 3 0 1 60";
/// Still under way.
const HELD: &str = "debug-swipe 3 0 1 100";
/// Would go through, but the fingers are still down.
const OPEN: &str = "debug-swipe 3 0 -10 20";
/// Fingers down the pad, fast and far.
const DOWN: &str = "debug-swipe 3 0 10 20 lift";

/// The spring a swipe ends with, turned off.
const NO_SETTLE: &str = ", events: { gesture_settle: { curve: standard, duration: 0ms } }";

fn config_with(animations: &str, gestures: &str) -> String {
    CONFIG.replace(
        "animations: { enabled: false }",
        &format!(
            "animations: {{ enabled: true{animations} }}\n\
             perf: {{ device_idle_release: 1s }}\n\
             gestures: {{ enabled: true, workspace_switch: {{ fingers: 3 }}{gestures} }}"
        ),
    )
}

fn config() -> String {
    config_with("", "")
}

fn pause() {
    std::thread::sleep(Duration::from_millis(1000));
}

fn displayed(picture: &Picture) -> String {
    picture
        .iter()
        .find(|(_, displayed, ..)| *displayed)
        .map_or_else(String::new, |(name, ..)| name.clone())
}

fn handles(picture: &Picture, shown: bool) -> impl Iterator<Item = Hwnd> + '_ {
    picture
        .iter()
        .filter(move |(_, displayed, ..)| *displayed == shown)
        .flat_map(|(.., windows)| windows)
        .map(|(handle, _)| Hwnd(*handle as isize))
}

/// The shown workspace's windows can all be seen, and no other window can.
fn settled(picture: &Picture) -> bool {
    handles(picture, true).all(|hwnd| !window::is_cloaked(hwnd))
        && handles(picture, false).all(window::is_cloaked)
}

pub fn run() -> Result<Vec<Check>, String> {
    let test = TestWindows::new()?;
    let mut failures = 0;
    let mut check = |name: &str, passed: bool| {
        if !passed {
            println!("  failed: {name}");
            failures += 1;
        }
    };

    let mut wm = Wm::start_with(&config())?;
    open_windows(&test, &mut wm, WINDOWS)?;
    wm.command("focus --workspace 2")?;
    open_windows(&test, &mut wm, WINDOWS)?;
    wm.command("focus --workspace 1")?;
    pause();

    let before = wm.ring.count();
    wm.command(THROUGH)?;
    pause();
    let after = picture(&wm)?;
    check(
        "a swipe up goes to the next workspace",
        displayed(&after) == "2",
    );
    check("settled after a switch", settled(&after));
    let records = wm.ring.since(before);
    if let Some(clone) = records.iter().find(|r| r.kind == Kind::SwipeCloned as u64) {
        println!(
            "  of which the model's copy: {:.3} ms",
            clone.argument as f64 / 1000.0
        );
    }
    let ticks = |kind: Kind| {
        records
            .iter()
            .find(|r| r.kind == kind as u64)
            .map(|r| r.ticks)
    };
    match (ticks(Kind::SwipeBegin), ticks(Kind::SwipeDrawn)) {
        (Some(began), Some(drawn)) => println!(
            "  swipe to the first driven frame, {} windows: {:.1} ms",
            2 * WINDOWS,
            milliseconds(drawn - began)
        ),
        _ => check("a driven frame is drawn", false),
    }

    for (name, swipe) in [("cancel", CANCEL), ("silence", SILENT)] {
        wm.command(swipe)?;
        pause();
        let after = picture(&wm)?;
        check(
            &format!("{name}: the same workspace"),
            displayed(&after) == "2",
        );
        check(&format!("{name}: settled"), settled(&after));
    }

    // Past the last workspace: the rubber band, and back.
    wm.command(THROUGH)?;
    pause();
    let after = picture(&wm)?;
    check("no workspace past the last", displayed(&after) == "2");
    check("settled at the end of the list", settled(&after));

    let all: Vec<Hwnd> = handles(&after, true)
        .chain(handles(&after, false))
        .collect();
    check("thirty windows are managed", all.len() == 2 * WINDOWS);
    wm.command(HELD)?;
    wm.child.kill().map_err(|error| error.to_string())?;
    wm.child.wait().map_err(|error| error.to_string())?;
    drop(wm);
    let wm = Wm::resume_with(&config())?;
    pause();
    let after = picture(&wm)?;
    check("killed mid-swipe: settled on restart", settled(&after));
    drop(wm);
    check(
        "none left cloaked after wm-exit",
        !all.iter().any(|hwnd| window::is_cloaked(*hwnd)),
    );

    // A window opening under the fingers drops the swipe at once.
    let mut wm = Wm::start_with(&config())?;
    pause();
    let shown = displayed(&picture(&wm)?);
    wm.command(OPEN)?;
    open_windows(&test, &mut wm, 1)?;
    wm.command("debug-lift")?;
    pause();
    let after = picture(&wm)?;
    check(
        "a window opens mid-swipe: the same workspace",
        displayed(&after) == shown,
    );
    check("a window opens mid-swipe: settled", settled(&after));

    // A second swipe while the first one's spring still runs.
    wm.command(THROUGH)?;
    wm.command(DOWN)?;
    pause();
    let after = picture(&wm)?;
    check(
        "a second swipe at once: back again",
        displayed(&after) == shown,
    );
    check("a second swipe at once: settled", settled(&after));
    drop(wm);

    // Not natural: fingers down bring the next workspace.
    let wm = Wm::start_with(&config_with("", ", natural: false"))?;
    pause();
    let first = displayed(&picture(&wm)?);
    wm.command(DOWN)?;
    pause();
    let after = picture(&wm)?;
    check(
        "not natural, down: the next workspace",
        displayed(&after) != first,
    );
    check("not natural, down: settled", settled(&after));
    wm.command(THROUGH)?;
    pause();
    let after = picture(&wm)?;
    check("not natural, up: back", displayed(&after) == first);
    check("not natural, up: settled", settled(&after));
    drop(wm);

    // With no settle spring the jobs end at once, and the Animator leaves.
    let wm = Wm::start_with(&config_with(NO_SETTLE, ""))?;
    pause();
    let first = displayed(&picture(&wm)?);
    wm.command(CANCEL)?;
    pause();
    let after = picture(&wm)?;
    check(
        "no settle, cancel: the same workspace",
        displayed(&after) == first,
    );
    check("no settle, cancel: settled", settled(&after));
    wm.command(THROUGH)?;
    pause();
    let after = picture(&wm)?;
    check(
        "no settle, switch: the next workspace",
        displayed(&after) != first,
    );
    check("no settle, switch: settled", settled(&after));
    std::thread::sleep(Duration::from_millis(2000));
    let (threads, _) = measure(&wm)?;
    check("no settle: no animator left", threads <= 3);
    drop(wm);

    test.close_all()?;
    Ok(vec![Check {
        name: "swipes that left a window or workspace wrong",
        value: f64::from(failures),
        budget: 0.0,
        unit: "",
    }])
}
