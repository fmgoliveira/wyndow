//! T52: swipes made of synthetic frames, on real windows. None is left hidden,
//! after a switch, a cancel, silence or a kill in the middle of one.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::Value;

use wyndow_platform::trace::{self, Kind};
use wyndow_platform::window::{self, Hwnd};

use crate::anim::measure;
use crate::restart::{Picture, picture};
use crate::windows::TestWindows;
use crate::{
    ALT, CONFIG, CTRL, Check, F9, F10, Pipe, SHIFT, Wm, milliseconds, open_windows, percentile,
    system,
};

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

fn focused(wm: &Wm) -> Result<Hwnd, String> {
    let output = Command::new(&wm.exe)
        .args(["query", "focused"])
        .output()
        .map_err(|error| error.to_string())?;
    let reply: Value = serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let handle = reply["data"]["focused"]["handle"].as_i64();
    handle
        .map(|handle| Hwnd(handle as isize))
        .ok_or_else(|| "nothing is focused".into())
}

/// The p99, in ms, from a key press to its binding firing, just after a
/// one-finger report has left the Input thread resting (`armed`), or well after.
fn key_delay(wm: &mut Wm, armed: bool) -> Result<f64, String> {
    let mut pipe = Pipe::open()?;
    let start = wm.start;
    let mut samples = Vec::with_capacity(200);
    for press in 0..200 {
        // Longer than a rest.
        std::thread::sleep(Duration::from_millis(60));
        if armed {
            pipe.round_trip(r#"{"command":"debug-swipe 1 1 0 1"}"#)?;
        }
        wm.start = wm.ring.count();
        let sent = trace::ticks();
        let key = if press % 2 == 0 { F9 } else { F10 };
        system::chord(&[CTRL, ALT, SHIFT, key])?;
        let fired = wm.wait_for(|records| records.iter().any(|r| r.kind == Kind::Hotkey as u64));
        let records = wm.records();
        wm.start = start;
        fired.map_err(|_| format!("press {press} fired nothing"))?;
        let hotkey = records.iter().find(|r| r.kind == Kind::Hotkey as u64);
        samples.extend(hotkey.map(|r| milliseconds(r.ticks - sent)));
    }
    let p99 = percentile(&mut samples, 99.0);
    println!(
        "  key delay {}: median {:.3} ms, p99 {p99:.3} ms",
        if armed { "while resting" } else { "idle" },
        percentile(&mut samples, 50.0)
    );
    Ok(p99)
}

/// The windows of `query windows` that are cloaked though wholly inside the
/// work area, or shown though not; empty when there are none.
fn shown_wrongly(wm: &Wm) -> Result<String, String> {
    let output = Command::new(&wm.exe)
        .args(["query", "windows"])
        .output()
        .map_err(|error| error.to_string())?;
    let reply: Value = serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let area = crate::screen::work_area()?;
    let windows = reply["data"]["windows"].as_array().ok_or("no windows")?;
    let wrong = windows.iter().filter(|w| {
        let number = |key: &str| w[key].as_i64().unwrap_or(i64::MIN / 2);
        let (x, width) = (number("x"), number("width"));
        let whole = x >= i64::from(area.x) && x + width <= i64::from(area.x + area.w);
        window::is_cloaked(Hwnd(number("handle") as isize)) == whole
    });
    Ok(wrong.map(|w| w.to_string()).collect::<Vec<_>>().join(" "))
}

/// Whether the overview's windows are up.
fn overview_shown(wm: &Wm) -> bool {
    window::enum_top_level().into_iter().any(|hwnd| {
        window::process_id(hwnd) == wm.child.id()
            && window::is_visible(hwnd)
            && window::class_name(hwnd) == "wyndow.overview"
    })
}

/// `wyndow subscribe`, to everything a swipe could stir.
struct Events {
    child: Child,
    lines: Receiver<String>,
}

impl Events {
    fn subscribe(wm: &Wm) -> Result<Events, String> {
        let mut child = Command::new(&wm.exe)
            .args([
                "subscribe",
                "focus_changed",
                "workspace_activated",
                "workspace_deactivated",
                "workspace_updated",
                "window_managed",
                "window_unmanaged",
                "layout_changed",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| error.to_string())?;
        let output = child.stdout.take().ok_or("no output to read")?;
        let (sender, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        pause();
        let events = Events { child, lines };
        // The reply to the request itself.
        events.take();
        Ok(events)
    }

    /// The events since the last call.
    fn take(&self) -> Vec<String> {
        self.lines.try_iter().collect()
    }

    /// Nothing was sent.
    fn silent(&self) -> bool {
        let lines = self.take();
        for line in &lines {
            println!("  event: {line}");
        }
        lines.is_empty()
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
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

    let events = Events::subscribe(&wm)?;
    for (name, swipe) in [("cancel", CANCEL), ("silence", SILENT)] {
        wm.command(swipe)?;
        pause();
        let after = picture(&wm)?;
        check(
            &format!("{name}: the same workspace"),
            displayed(&after) == "2",
        );
        check(&format!("{name}: settled"), settled(&after));
        check(&format!("{name}: no IPC event"), events.silent());
    }

    // Past the last workspace: the rubber band, and back.
    wm.command(THROUGH)?;
    pause();
    check("end of the list: no IPC event", events.silent());
    let after = picture(&wm)?;
    check("no workspace past the last", displayed(&after) == "2");
    check("settled at the end of the list", settled(&after));
    // The subscription does hear a swipe that goes through.
    wm.command(DOWN)?;
    pause();
    check("a switch sends IPC events", !events.take().is_empty());
    wm.command(THROUGH)?;
    pause();
    drop(events);
    let after = picture(&wm)?;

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

    // Four fingers: the overview.
    let mut wm = Wm::start_with(&config())?;
    pause();
    let first = displayed(&picture(&wm)?);
    let steps: [(&str, &str, bool); 6] = [
        (
            "overview: a short swipe up springs back",
            "debug-swipe 4 0 -1 60 lift",
            false,
        ),
        (
            "overview: silence springs back",
            "debug-swipe 4 0 -10 20",
            false,
        ),
        (
            "overview: a swipe up opens",
            "debug-swipe 4 0 -10 20 lift",
            true,
        ),
        (
            "overview: a short swipe down keeps it",
            "debug-swipe 4 0 1 60 lift",
            true,
        ),
        (
            "overview: a swipe down closes",
            "debug-swipe 4 0 10 20 lift",
            false,
        ),
        (
            "overview: and up opens again",
            "debug-swipe 4 0 -10 20 lift",
            true,
        ),
    ];
    for (name, swipe, open) in steps {
        wm.command(swipe)?;
        pause();
        check(name, overview_shown(&wm) == open);
    }
    // Core knows it is open: the command closes it.
    wm.command("toggle-overview")?;
    pause();
    check(
        "overview: toggled closed after a swipe",
        !overview_shown(&wm),
    );
    // A window opening drops the swipe, well before the 300 ms of silence
    // would.
    for (name, held, was_open) in [
        ("opening", "debug-swipe 4 0 -10 20", false),
        ("closing", "debug-swipe 4 0 10 20", true),
    ] {
        if was_open {
            wm.command("debug-swipe 4 0 -10 20 lift")?;
            pause();
        }
        wm.command(held)?;
        let began = Instant::now();
        open_windows(&test, &mut wm, 1)?;
        wm.command("debug-lift")?;
        println!(
            "  overview {name}: lifted {} ms after the fingers moved",
            began.elapsed().as_millis()
        );
        pause();
        check(
            &format!("a window opens as the overview is {name}: as it was"),
            overview_shown(&wm) == was_open,
        );
        if was_open {
            wm.command("toggle-overview")?;
            pause();
        }
        check(
            &format!("a window opens as the overview is {name}: settled"),
            settled(&picture(&wm)?),
        );
    }
    // A command in the middle drops the swipe and then runs.
    wm.command("debug-swipe 4 0 -10 20")?;
    wm.command("focus --workspace 2")?;
    wm.command("debug-lift")?;
    pause();
    let after = picture(&wm)?;
    check("overview: a command drops the swipe", !overview_shown(&wm));
    check("overview: and then runs", displayed(&after) != first);
    check("overview: settled", settled(&after));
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

    // Along a strip: six columns of 40 %, more than fit.
    test.close_all()?;
    let scrolling = config().replace(
        "{ name: \"1\" }",
        "{ name: \"1\", layout: scroll, scroll: { column_width: 40% } }",
    );
    let mut wm = Wm::start_with(&scrolling)?;
    open_windows(&test, &mut wm, 6)?;
    pause();
    let all: Vec<Hwnd> = handles(&picture(&wm)?, true).collect();
    let hidden = || -> Vec<bool> { all.iter().map(|hwnd| window::is_cloaked(*hwnd)).collect() };
    let in_view = |wm: &Wm| -> Result<bool, String> {
        let at = focused(wm)?;
        Ok(!window::is_cloaked(at))
    };
    // Where the columns went depends on the cursor: go to one end first.
    wm.command("debug-swipe 3 40 0 20 lift")?;
    pause();
    let (cloaks, at) = (hidden(), focused(&wm)?);
    check("some columns are out of view", cloaks.contains(&true));
    // Exactly the columns wholly in view are shown, wherever the strip landed.
    let wrong = shown_wrongly(&wm)?;
    check(
        "only the columns wholly in view are shown",
        wrong.is_empty(),
    );
    if !wrong.is_empty() {
        for (hwnd, cloaked) in all.iter().zip(&cloaks) {
            println!(
                "  {hwnd:?} cloaked {cloaked} visible {} rect {:?}",
                window::is_visible(*hwnd),
                window::window_rect(*hwnd)
            );
        }
        println!("  {wrong}");
    }
    check("at one end, the focused column is in view", in_view(&wm)?);
    let events = Events::subscribe(&wm)?;
    for (name, swipe) in [
        ("strip cancel", "debug-swipe 3 1 0 30 lift"),
        ("strip silence", "debug-swipe 3 1 0 30"),
    ] {
        wm.command(swipe)?;
        pause();
        check(&format!("{name}: the same focus"), focused(&wm)? == at);
        check(
            &format!("{name}: the same windows in view"),
            hidden() == cloaks,
        );
        check(&format!("{name}: no IPC event"), events.silent());
    }
    drop(events);
    // Fingers left, far: the content follows, to the other end.
    wm.command("debug-swipe 3 -40 0 20 lift")?;
    pause();
    check(
        "a swipe along the strip focuses another column",
        focused(&wm)? != at,
    );
    check("the focused column is in view", in_view(&wm)?);
    check("the strip moved", hidden() != cloaks);

    wm.command("debug-swipe 3 40 0 20")?;
    wm.child.kill().map_err(|error| error.to_string())?;
    wm.child.wait().map_err(|error| error.to_string())?;
    drop(wm);
    let wm = Wm::resume_with(&scrolling)?;
    pause();
    check(
        "strip killed mid-swipe: the focused column is in view",
        in_view(&wm)?,
    );
    drop(wm);
    check(
        "strip: none left cloaked after wm-exit",
        !all.iter().any(|hwnd| window::is_cloaked(*hwnd)),
    );

    // A one-finger report leaves the Input thread resting: keys must not wait.
    test.close_all()?;
    let mut wm = Wm::start_with(&config())?;
    open_windows(&test, &mut wm, 2)?;
    key_delay(&mut wm, false)?;
    let resting = key_delay(&mut wm, true)?;
    drop(wm);

    test.close_all()?;
    Ok(vec![
        Check {
            name: "swipes that left a window or workspace wrong",
            value: f64::from(failures),
            budget: 0.0,
            unit: "",
        },
        // A key left to queue would take up to a rest, 30 ms or more.
        Check {
            name: "key delay p99 while the Input thread rests",
            value: resting,
            budget: 10.0,
            unit: "ms",
        },
    ])
}
