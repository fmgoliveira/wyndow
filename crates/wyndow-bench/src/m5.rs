//! Behaviour of milestone M5 on real windows: the scrolling strip and its edge
//! previews, scratchpads, overlays, thick borders and `debug window`. Pictures
//! of the primary monitor go to `target/bench/shots`.

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::Value;
use wyndow_core::geom::{Point, Rect};
use wyndow_platform::shell;
use wyndow_platform::trace::{Kind, ticks};
use wyndow_platform::window::{self, Hwnd};

use crate::restart::picture;
use crate::screen::{Curtain, Picture, click, drag, point_at, raise, work_area};
use crate::windows::TestWindows;
use crate::{CONFIG, Check, Pipe, Wm, milliseconds, open_windows, system};

const ACCENT: u32 = 0x008d_bcff;

fn pause(milliseconds: u64) {
    std::thread::sleep(Duration::from_millis(milliseconds));
}

fn within(milliseconds: u64, mut ready: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(milliseconds) {
        if ready() {
            return true;
        }
        pause(5);
    }
    ready()
}

#[derive(Default)]
struct Failures(Vec<String>);

impl Failures {
    fn check(&mut self, what: &str, passed: bool) {
        if !passed {
            println!("  failed: {what}");
            self.0.push(what.to_owned());
        }
    }
}

fn shot(name: &str) -> Result<Picture, String> {
    let folder: PathBuf = crate::exe_dir()?
        .parent()
        .map(|target| target.join("bench").join("shots"))
        .ok_or("no target folder")?;
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let picture = Picture::of(work_area()?)?;
    picture.save(&folder.join(format!("{name}.bmp")))?;
    Ok(picture)
}

/// Wyndow's own visible windows of a class.
fn own(wm: &Wm, class: &str) -> Vec<(Hwnd, Rect)> {
    window::enum_top_level()
        .into_iter()
        .filter(|hwnd| {
            window::process_id(*hwnd) == wm.child.id()
                && window::is_visible(*hwnd)
                && window::class_name(*hwnd) == class
        })
        .filter_map(|hwnd| Some((hwnd, window::window_rect(hwnd)?)))
        .collect()
}

fn visual(hwnd: Hwnd) -> Rect {
    window::frame_bounds(hwnd).map_or_else(Rect::default, |frame| frame.visual)
}

fn inside(rect: Rect, area: Rect) -> bool {
    rect.x >= area.x && rect.right() <= area.right()
}

fn opened(test: &TestWindows, wm: &mut Wm, count: usize) -> Result<Vec<Hwnd>, String> {
    let mut windows = Vec::with_capacity(count);
    for _ in 0..count {
        let before = wm.ring.count();
        open_windows(test, wm, 1)?;
        windows.extend(
            wm.ring
                .since(before)
                .iter()
                .rev()
                .find(|record| record.kind == Kind::Place as u64)
                .map(|record| Hwnd(record.argument as isize)),
        );
        pause(300);
    }
    // Whatever was placed last for each open may be a neighbour: the test
    // windows themselves are what matter.
    let mut all: Vec<Hwnd> = window::enum_top_level()
        .into_iter()
        .filter(|hwnd| window::class_name(*hwnd) == "wyndow-bench" && window::is_visible(*hwnd))
        .collect();
    // Oldest first.
    all.sort_by_key(|hwnd| window::title(*hwnd).rsplit(' ').next().map(str::to_owned));
    Ok(all)
}

/// The windows of `query windows` that are cloaked though wholly inside the
/// work area, or shown though not; empty when there are none.
fn shown_wrongly(wm: &Wm) -> Result<String, String> {
    let output = Command::new(&wm.exe)
        .args(["query", "windows"])
        .output()
        .map_err(|error| error.to_string())?;
    let reply: Value = serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let area = work_area()?;
    let windows = reply["data"]["windows"].as_array().ok_or("no windows")?;
    let wrong = windows.iter().filter(|w| {
        let number = |key: &str| w[key].as_i64().unwrap_or(i64::MIN / 2);
        let (x, width) = (number("x"), number("width"));
        let whole = x >= i64::from(area.x) && x + width <= i64::from(area.x + area.w);
        window::is_cloaked(Hwnd(number("handle") as isize)) == whole
    });
    Ok(wrong.map(|w| w.to_string()).collect::<Vec<_>>().join(" "))
}

/// The harness's config with animations on and one scrolling workspace.
/// Both workspaces: the primary monitor may not be the first one.
fn scrolling() -> String {
    CONFIG
        .replace(
            "animations: { enabled: false }",
            "animations: { enabled: true }",
        )
        .replace(
            "workspaces: [{ name: \"1\" }, { name: \"2\" }]",
            "workspaces: [{ name: \"1\", layout: scroll, scroll: { column_width: 40% } }, \
             { name: \"2\", layout: scroll, scroll: { column_width: 40% } }]",
        )
}

fn scroll(failures: &mut Failures) -> Result<(), String> {
    let _curtain = Curtain::new()?;
    let test = TestWindows::new()?;
    let mut wm = Wm::start_with(&scrolling())?;
    let area = work_area()?;
    // The cursor at the right, so each new column goes to the right.
    click(Point {
        x: area.right() - 5,
        y: area.y + area.h / 2,
    })?;
    let windows = opened(&test, &mut wm, 4)?;
    pause(800);
    shot("scroll-at-rest")?;
    failures.check(
        "no scrolled window leaves the monitor",
        windows.iter().all(|hwnd| inside(visual(*hwnd), area)),
    );
    let hidden = windows
        .iter()
        .filter(|hwnd| window::is_cloaked(**hwnd))
        .count();
    println!("  4 columns of 40 %: {hidden} hidden");
    failures.check("columns out of view are hidden", hidden >= 1);
    let previews = own(&wm, "wyndow.preview");
    println!(
        "  previews: {:?}",
        previews.iter().map(|p| p.1).collect::<Vec<_>>()
    );
    failures.check(
        "a partly visible column has a preview on the monitor",
        !previews.is_empty() && previews.iter().all(|(_, rect)| inside(*rect, area)),
    );

    for &(preview, _) in &previews {
        raise(preview);
    }
    pause(300);
    shot("scroll-preview")?;
    if let Some(&(_, rect)) = previews.first() {
        let before = window::foreground();
        click(rect.center())?;
        let scrolled = within(1500, || {
            let now = window::foreground();
            now != before && windows.contains(&now) && !window::is_cloaked(now)
        });
        pause(600);
        shot("scroll-after-preview-click")?;
        failures.check("a click on a preview scrolls to its column", scrolled);
    }

    // A slow scroll, to see it mid-way.
    let slow = scrolling().replace(
        "animations: { enabled: true }",
        "animations: { enabled: true, events: { scroll: { curve: linear, duration: 2s } } }",
    );
    std::fs::write(std::env::temp_dir().join("wyndow-bench-config.yaml"), slow)
        .map_err(|error| error.to_string())?;
    pause(600);
    // `scroll`, unlike `focus`, never goes on to the next monitor.
    wm.command("scroll --direction right")?;
    wm.command("scroll --direction right")?;
    pause(900);
    shot("scroll-mid-way")?;
    pause(2000);
    failures.check(
        "the focused window is in view after scrolling",
        within(1000, || {
            let focused = window::foreground();
            windows.contains(&focused) && !window::is_cloaked(focused)
        }),
    );

    // Focus jumps between far columns, as with Alt+Tab: the columns that
    // cross from one side to the other unseen stay hidden.
    let mut all = windows.clone();
    all.extend(opened(&test, &mut wm, 4)?);
    pause(2800);
    for target in [all[0], all[7], all[0]] {
        shell::focus(target);
        pause(2800);
        let wrong = shown_wrongly(&wm)?;
        if !wrong.is_empty() {
            println!("  {wrong}");
        }
        failures.check(
            "after a jump only the columns wholly in view are shown",
            window::foreground() == target && wrong.is_empty(),
        );
    }

    wm.command("toggle-layout tree")?;
    pause(2800);
    failures.check(
        "back in the tree every window shows and no preview is left",
        windows.iter().all(|hwnd| !window::is_cloaked(*hwnd))
            && own(&wm, "wyndow.preview").is_empty(),
    );
    Ok(())
}

fn padded() -> String {
    CONFIG.replace(
        "animations: { enabled: false }",
        "animations: { enabled: true }\nscratchpads: [{ name: term }]",
    )
}

fn scratchpad(failures: &mut Failures) -> Result<f64, String> {
    let _curtain = Curtain::new()?;
    let test = TestWindows::new()?;
    let mut wm = Wm::start_with(&padded())?;
    let area = work_area()?;
    let windows = opened(&test, &mut wm, 3)?;
    let focused = window::foreground();
    wm.command("move --scratchpad term")?;
    pause(600);
    failures.check(
        "a window moved to a scratchpad is hidden",
        window::is_cloaked(focused),
    );

    wm.command("toggle-scratchpad --name term")?;
    pause(100);
    shot("scratchpad-sliding-in")?;
    pause(700);
    shot("scratchpad-shown")?;
    let shown = visual(focused);
    println!("  scratchpad window at {shown:?} of {area:?}");
    failures.check(
        "the scratchpad shows centred at 70 %",
        !window::is_cloaked(focused)
            && (shown.w - area.w * 7 / 10).abs() <= 8
            && (shown.center().x - area.center().x).abs() <= 8,
    );
    failures.check("it has a backdrop", own(&wm, "wyndow.preview").len() == 1);

    wm.command("toggle-scratchpad --name term")?;
    pause(800);
    failures.check(
        "toggled again it is hidden, backdrop gone",
        window::is_cloaked(focused) && own(&wm, "wyndow.preview").is_empty(),
    );

    // Warm: the Animator and its devices are already there.
    let mut pipe = Pipe::open()?;
    let mut times = Vec::new();
    for turn in 0..20 {
        let before = wm.ring.count();
        let sent = ticks();
        pipe.round_trip(r#"{"command":"toggle-scratchpad --name term"}"#)?;
        // Showing: to the moment the proxies are told to move.
        if turn % 2 == 0
            && let Some(go) = wm
                .ring
                .since(before)
                .iter()
                .find(|record| record.kind == Kind::Go as u64)
        {
            times.push(milliseconds(go.ticks - sent));
        }
        pause(400);
    }
    times.sort_by(f64::total_cmp);

    // Focus elsewhere hides it.
    wm.command("toggle-scratchpad --name term")?;
    pause(600);
    wm.command("focus --workspace 1")?;
    pause(600);
    failures.check(
        "asking for the workspace behind hides it",
        window::is_cloaked(focused),
    );

    wm.command("toggle-scratchpad --name term")?;
    pause(600);
    wm.child.kill().map_err(|error| error.to_string())?;
    let _ = wm.child.wait();
    let recovered = Command::new(&wm.exe)
        .arg("recover")
        .status()
        .map_err(|error| error.to_string())?
        .success();
    pause(500);
    failures.check(
        "a kill with a scratchpad shown leaves every window visible",
        recovered && windows.iter().all(|hwnd| !window::is_cloaked(*hwnd)),
    );
    Ok(times.get(times.len() / 2).copied().unwrap_or(f64::INFINITY))
}

fn debugged(wm: &Wm, hwnd: Hwnd) -> Result<Value, String> {
    let out = Command::new(&wm.exe)
        .args(["debug", "window", "--hwnd", &hwnd.0.to_string()])
        .output()
        .map_err(|error| error.to_string())?;
    serde_json::from_slice(&out.stdout)
        .map_err(|error| format!("debug window: {error}: {:?}", out.stderr))
}

fn debug(failures: &mut Failures) -> Result<(), String> {
    let test = TestWindows::new()?;
    let settling = CONFIG.replace("window_behavior: { settle: { ms: 0 } }", "");
    let wm = Wm::start_with(&settling)?;
    let hwnd = test.open(true)?;
    pause(1500);
    let report = debugged(&wm, hwnd)?;
    let events: Vec<&str> = report["history"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["event"].as_str())
        .collect();
    println!("  history: {events:?}");
    failures.check(
        "debug window shows a managed window's settle timeline",
        report["verdict"] == "managed" && events.contains(&"settled"),
    );
    drop(wm);

    // A second `ignore` rule, which matches the harness's windows.
    let ignoring = CONFIG.replace(
        "keybindings:",
        "  - commands: [ignore]
    match:
      - window_process: { equals: wyndow-bench }
keybindings:",
    );
    let wm = Wm::start_with(&ignoring)?;
    pause(500);
    let report = debugged(&wm, hwnd)?;
    failures.check(
        "debug window names the rule that ignored a window",
        report["verdict"] == "ignored"
            && report["reason"]
                .as_str()
                .is_some_and(|reason| reason.contains("window_rules[1]")),
    );
    Ok(())
}

fn overlays(failures: &mut Failures) -> Result<(), String> {
    let _curtain = Curtain::new()?;
    let test = TestWindows::new()?;
    let dressed = CONFIG.replace(
        "gaps:",
        "window_effects:
  focused_window: { border: { enabled: true, color: \"#8dbcff\" } }
  other_windows: { border: { enabled: true, color: \"#a1a1a1\" } }
gaps:",
    );
    let yaml = dressed.replace(
        "keybindings:",
        "binding_modes:\n  - name: resize\n    keybindings:\n      - commands: [\"wm-disable-binding-mode --name resize\"]\n        bindings: [\"ctrl+alt+shift+f8\"]\nkeybindings:",
    );
    let mut wm = Wm::start_with(&yaml)?;
    let area = work_area()?;
    let windows = opened(&test, &mut wm, 2)?;
    pause(500);

    wm.command("presel --direction down")?;
    pause(300);
    shot("presel")?;
    failures.check(
        "presel shows its indicator",
        own(&wm, "wyndow.sign").len() == 1,
    );
    wm.command("presel --cancel")?;
    pause(300);
    failures.check(
        "a cancelled presel takes it away",
        own(&wm, "wyndow.sign").is_empty(),
    );

    wm.command("wm-enable-binding-mode --name resize")?;
    pause(400);
    shot("resize-mode")?;
    let signs = own(&wm, "wyndow.sign");
    println!(
        "  resize mode: {:?}",
        signs.iter().map(|s| s.1).collect::<Vec<_>>()
    );
    failures.check(
        "the resize mode shows a pill, a guide and its ratio",
        signs.len() >= 3,
    );
    wm.command("wm-disable-binding-mode --name resize")?;
    pause(300);
    failures.check(
        "leaving the mode takes them away",
        own(&wm, "wyndow.sign").is_empty(),
    );

    let path = std::env::temp_dir().join("wyndow-bench-config.yaml");
    let write = |text: &str| std::fs::write(&path, text).map_err(|error| error.to_string());
    write("gaps: { inner_gap: wide }")?;
    let appeared = within(1000, || own(&wm, "wyndow.sign").len() == 1);
    let shown_at = Instant::now();
    pause(200);
    shot("toast")?;
    let toast = own(&wm, "wyndow.sign").first().map(|sign| sign.1);
    println!("  toast at {toast:?}");
    failures.check(
        "a bad config save shows a toast at the bottom right",
        appeared
            && toast
                .is_some_and(|rect| rect.right() <= area.right() && rect.x > area.x + area.w / 3),
    );
    let went = within(6000, || own(&wm, "wyndow.sign").is_empty());
    let lasted = shown_at.elapsed().as_secs_f64();
    println!("  the toast lasted {lasted:.1} s");
    failures.check("it goes after 4 s", went && (3.0..5.5).contains(&lasted));

    // Thick borders.
    let thick = yaml.replace(
        "gaps: { inner_gap: 4px }",
        "gaps: { inner_gap: 4px }\ntheme: { border.width: 6px }",
    );
    write(&thick)?;
    pause(1000);
    let borders = own(&wm, "wyndow.sign");
    let picture = shot("thick-borders")?;
    println!(
        "  {} border strips for {} windows",
        borders.len(),
        windows.len()
    );
    failures.check(
        "four border strips for each window",
        borders.len() == 4 * windows.len(),
    );
    let focused = window::foreground();
    let rect = visual(focused);
    let left = picture.at(Point {
        x: rect.x + 2,
        y: rect.y + rect.h / 2,
    });
    println!("  the focused window's left edge is {left:#08x}");
    failures.check("the focused border has the accent colour", left == ACCENT);

    // During an animation the sides follow the proxy.
    let slow = thick.replace(
        "animations: { enabled: false }",
        "animations: { enabled: true, events: { window_resize: { curve: linear, duration: 3s }, window_move: { curve: linear, duration: 3s } } }",
    );
    write(&slow)?;
    pause(800);
    wm.command("resize --width +20% --height +20%")?;
    pause(1500);
    let during = shot("thick-borders-animating")?;
    let accent = (area.x..area.right())
        .step_by(1)
        .filter(|x| {
            during.at(Point {
                x: *x,
                y: area.y + area.h / 2,
            }) == ACCENT
        })
        .count();
    println!("  accent pixels across the middle while animating: {accent}");
    failures.check("a moving window keeps accent sides", accent >= 6);
    pause(2500);

    write(&yaml)?;
    pause(800);
    failures.check(
        "back to native every border window goes",
        own(&wm, "wyndow.sign").is_empty(),
    );
    pause(1500);
    if let Some(process) = system::process(wm.child.id()) {
        println!(
            "  private MB after overlays and borders: {:.2}",
            process.private_working_set as f64 / (1024.0 * 1024.0)
        );
    }
    Ok(())
}

/// A tiled window dragged by its title bar to the left of the other swaps with
/// it (T36).
fn dragging(failures: &mut Failures) -> Result<(), String> {
    let _curtain = Curtain::new()?;
    let test = TestWindows::new()?;
    let mut wm = Wm::start_with(CONFIG)?;
    let area = work_area()?;
    click(Point {
        x: area.right() - 5,
        y: area.y + area.h / 2,
    })?;
    let windows = opened(&test, &mut wm, 2)?;
    pause(500);
    let right = *windows
        .iter()
        .max_by_key(|hwnd| visual(**hwnd).x)
        .ok_or("no window")?;
    let before = visual(right);
    let title = Point {
        x: before.x + before.w / 3,
        y: before.y + 12,
    };
    let target = Point {
        x: area.x + area.w / 8,
        y: area.y + area.h / 2,
    };
    let mut indicated = None;
    drag(title, target, || {
        let _ = shot("dragging");
        indicated = own(&wm, "wyndow.sign").first().map(|sign| sign.1);
    })?;
    pause(800);
    shot("dropped")?;
    let after = visual(right);
    println!("  preview {indicated:?}, dropped at {after:?} from {before:?}");
    let live = crate::screen::drags_full_windows();
    println!("  show window contents while dragging: {live}");
    let previewed = indicated
        .is_some_and(|rect| (rect.x - after.x).abs() <= 8 && (rect.w - after.w).abs() <= 16);
    failures.check(
        "a drag shows where the window would land",
        previewed || !live,
    );
    failures.check(
        "a dragged window lands where it was let go",
        after.x < area.x + 8,
    );
    failures.check(
        "the preview goes on release",
        own(&wm, "wyndow.sign").is_empty(),
    );

    // Let go over its own place: nothing changes.
    let own_title = Point {
        x: after.x + after.w / 3,
        y: after.y + 12,
    };
    drag(
        own_title,
        Point {
            x: own_title.x + 40,
            y: own_title.y + 200,
        },
        || {},
    )?;
    pause(800);
    failures.check("a drop on its own place snaps back", visual(right) == after);
    Ok(())
}

/// A workspace sliding off its monitor is never drawn on the one beside it.
/// Pixels there are counted and thrown away, never saved. Needs a monitor left
/// of the primary one; without it there is nothing to check.
fn beside(failures: &mut Failures) -> Result<(), String> {
    let area = work_area()?;
    let Some(left) = wyndow_platform::monitor::monitors()
        .into_iter()
        .map(|monitor| monitor.work_area)
        .find(|other| other.right() <= area.x)
    else {
        println!("  no monitor left of the primary one: slide not checked");
        return Ok(());
    };
    let _curtain = Curtain::new()?;
    let test = TestWindows::new()?;
    let slow = CONFIG.replace(
        "animations: { enabled: false }",
        "animations: { enabled: true, events: { workspace_switch: { curve: linear, duration: 3s } } }",
    );
    let mut wm = Wm::start_with(&slow)?;
    click(Point {
        x: area.right() - 5,
        y: area.y + area.h / 2,
    })?;
    opened(&test, &mut wm, 1)?;
    pause(500);
    // The strip of the other monitor next to the primary one.
    let strip = Rect::new(left.right() - 600, left.y, 600, left.h);
    // The test windows' grey.
    let grey = |picture: &Picture| {
        (strip.x..strip.right())
            .step_by(4)
            .flat_map(|x| {
                (strip.y..strip.bottom())
                    .step_by(40)
                    .map(move |y| Point { x, y })
            })
            .filter(|point| picture.at(*point) == 0x00c0_c0c0)
            .count()
    };
    let before = grey(&Picture::of(strip)?);
    wm.command("focus --workspace 2")?;
    pause(700);
    let during = grey(&Picture::of(strip)?);
    pause(3000);
    println!("  grey samples on the other monitor: {before} before, {during} mid-slide");
    failures.check(
        "a sliding workspace stays off the monitor beside it",
        during <= before + 20,
    );
    Ok(())
}

pub fn run() -> Result<Vec<Check>, String> {
    let mut failures = Failures::default();
    scroll(&mut failures)?;
    let toggle = scratchpad(&mut failures)?;
    debug(&mut failures)?;
    overlays(&mut failures)?;
    dragging(&mut failures)?;
    beside(&mut failures)?;
    let (drag_cpu, open_cpu) = overview(&mut failures)?;
    Ok(vec![
        Check {
            name: "M5 behaviour checks failed",
            value: failures.0.len() as f64,
            budget: 0.0,
            unit: "",
        },
        Check {
            name: "scratchpad toggle to first frame, warm, median",
            value: toggle,
            budget: 16.0,
            unit: "ms",
        },
        Check {
            name: "overview drag, CPU of one core",
            value: drag_cpu,
            budget: 3.0,
            unit: "%",
        },
        Check {
            name: "overview open and the mouse still, CPU of one core",
            value: open_cpu,
            budget: 0.5,
            unit: "%",
        },
    ])
}

/// The overview's thumbnail windows, top to bottom and left to right: those of
/// its windows that hold no other.
fn thumbnails(wm: &Wm) -> Result<Vec<Rect>, String> {
    let area = work_area()?;
    let panes: Vec<Rect> = own(wm, "wyndow.overview")
        .into_iter()
        .map(|(_, rect)| rect)
        .filter(|rect| (rect.w, rect.h) != (area.w, area.h))
        .collect();
    let holds = |outer: &Rect, inner: &Rect| {
        outer != inner
            && outer.x <= inner.x
            && outer.y <= inner.y
            && outer.right() >= inner.right()
            && outer.bottom() >= inner.bottom()
    };
    let mut leaves: Vec<Rect> = panes
        .iter()
        .filter(|pane| !panes.iter().any(|other| holds(pane, other)))
        .copied()
        .collect();
    leaves.sort_by_key(|rect| (rect.y, rect.x));
    Ok(leaves)
}

fn cpu_100ns(wm: &Wm) -> Result<u64, String> {
    Ok(system::process(wm.child.id())
        .ok_or("wyndow is gone")?
        .cpu_100ns)
}

/// Percent of one core used over `run`.
fn cpu(wm: &Wm, run: impl FnOnce()) -> Result<f64, String> {
    let (before, started) = (cpu_100ns(wm)?, Instant::now());
    let from = system::cycles(&wm.child).ok_or("wyndow is gone")?;
    run();
    let to = system::cycles(&wm.child).ok_or("wyndow is gone")?;
    let ticks = (cpu_100ns(wm)? - before) as f64 / 1e7 / started.elapsed().as_secs_f64();
    let cpu = (to.0 - from.0) as f64 / (to.1 - from.1) as f64 * 100.0;
    println!(
        "  CPU by clock ticks: {:.3} %, by cycles: {cpu:.3} %",
        ticks * 100.0
    );
    Ok(cpu)
}

/// The names of the shown and of the focused workspace, and of the one each
/// window is on.
fn places(wm: &Wm) -> Result<(String, Vec<(String, i64)>), String> {
    let picture = picture(wm)?;
    let focused = picture
        .iter()
        .find(|(_, _, focused, ..)| *focused)
        .map(|(name, ..)| name.clone())
        .unwrap_or_default();
    let windows = picture
        .iter()
        .flat_map(|(name, .., windows)| windows.iter().map(|(hwnd, _)| (name.clone(), *hwnd)))
        .collect();
    Ok((focused, windows))
}

fn on(windows: &[(String, i64)], name: &str) -> usize {
    windows.iter().filter(|(of, _)| of == name).count()
}

/// T48: a drag and clicks on the overview with the mouse, checked over the
/// pipe. Returns the CPU used while dragging and while nothing moves.
fn overview(failures: &mut Failures) -> Result<(f64, f64), String> {
    let _curtain = Curtain::new()?;
    let test = TestWindows::new()?;
    let mut wm = Wm::start_with(&CONFIG.replace(
        "animations: { enabled: false }",
        "animations: { enabled: true }",
    ))?;
    let area = work_area()?;
    let backdrop = Point {
        x: area.x + 5,
        y: area.y + 5,
    };
    click(Point {
        x: area.right() - 5,
        y: area.y + area.h / 2,
    })?;
    opened(&test, &mut wm, 3)?;
    wm.command("move --workspace 2")?;
    pause(500);
    let toggle = |wm: &Wm| -> Result<(), String> {
        wm.command("toggle-overview")?;
        pause(900);
        Ok(())
    };

    toggle(&wm)?;
    shot("overview-interactive")?;
    let tiles = thumbnails(&wm)?;
    println!("  thumbnails: {tiles:?}");
    if tiles.len() != 3 {
        failures.check("the overview shows three windows", false);
        return Ok((f64::NAN, f64::NAN));
    }
    point_at(backdrop)?;
    pause(500);
    let open_cpu = cpu(&wm, || pause(5000))?;

    // Workspace 1's first window, onto the left of the one on workspace 2.
    let from = tiles[0].center();
    let to = Point {
        x: tiles[2].x + tiles[2].w / 8,
        y: tiles[2].center().y,
    };
    let mut carried = Vec::new();
    let mut indicated = false;
    let mut drag_cpu = Ok(f64::NAN);
    drag(from, to, || {
        let _ = shot("overview-dragging");
        carried = own(&wm, "wyndow.overview");
        indicated = !own(&wm, "wyndow.sign").is_empty();
        // Five seconds of a mouse at 125 Hz over both cards.
        drag_cpu = cpu(&wm, || {
            for step in 0..625 {
                let at = if step / 100 % 2 == 0 { to } else { from };
                let _ = point_at(Point {
                    x: at.x + step % 40,
                    y: at.y + step % 10,
                });
                pause(8);
            }
        });
        let _ = point_at(to);
        pause(100);
    })?;
    pause(800);
    shot("overview-dropped")?;
    failures.check(
        "a dragged window follows the cursor",
        carried
            .iter()
            .any(|(_, rect)| rect.contains(to) && rect.w == tiles[0].w),
    );
    failures.check("a drag shows where the window would land", indicated);
    failures.check(
        "the preview goes on release",
        own(&wm, "wyndow.sign").is_empty(),
    );
    let (focused, windows) = places(&wm)?;
    println!("  after the drop: focus {focused}, {windows:?}");
    failures.check(
        "the drop moves the window and the focus stays",
        focused == "1" && on(&windows, "1") == 1 && on(&windows, "2") == 2,
    );
    failures.check(
        "the overview stays open after a drop",
        thumbnails(&wm)?.len() == 3,
    );

    // A click on a window of workspace 2 goes to it.
    let tiles = thumbnails(&wm)?;
    if let Some(&tile) = tiles.last() {
        click(tile.center())?;
        pause(900);
    }
    let (focused, _) = places(&wm)?;
    failures.check(
        "a click on a window goes to its workspace",
        focused == "2" && own(&wm, "wyndow.overview").is_empty(),
    );

    toggle(&wm)?;
    system::chord(&[0x1b])?;
    pause(900);
    failures.check("Esc closes it", own(&wm, "wyndow.overview").is_empty());

    toggle(&wm)?;
    click(backdrop)?;
    pause(900);
    failures.check(
        "a click beside every card closes it",
        own(&wm, "wyndow.overview").is_empty() && places(&wm)?.0 == "2",
    );
    Ok((drag_cpu?, open_cpu))
}
