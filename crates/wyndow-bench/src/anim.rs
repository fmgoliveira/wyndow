//! Behaviour of milestone M4 on real windows: the Animator thread's life, one
//! placement per layout change, and no window left hidden by an animation.

use std::time::{Duration, Instant};

use wyndow_platform::trace::Kind;
use wyndow_platform::window::{self, Hwnd};

use crate::screen::{Curtain, Picture, work_area};
use crate::windows::{MARKER, TestWindows};
use crate::{CONFIG, Check, Wm, open_windows, system};

const MB: f64 = 1024.0 * 1024.0;

/// The harness's config with animations on and the device released quickly.
fn config(extra: &str) -> String {
    CONFIG.replace(
        "animations: { enabled: false }",
        &format!("animations: {{ enabled: true{extra} }}\nperf: {{ device_idle_release: 1s }}"),
    )
}

fn pause(milliseconds: u64) {
    std::thread::sleep(Duration::from_millis(milliseconds));
}

/// The threads Wyndow named, and its private working set in MB.
pub(crate) fn measure(wm: &Wm) -> Result<(usize, f64), String> {
    let process = system::process(wm.child.id()).ok_or("wyndow is gone")?;
    let named = process
        .threads
        .iter()
        .filter(|thread| !system::thread_name(thread.id).is_empty())
        .count();
    Ok((named, process.private_working_set as f64 / MB))
}

fn cloaked(windows: &[Hwnd]) -> usize {
    windows
        .iter()
        .filter(|hwnd| window::exists(**hwnd) && window::is_cloaked(**hwnd))
        .count()
}

fn check(name: &'static str, value: f64, budget: f64, unit: &'static str) -> Check {
    Check {
        name,
        value,
        budget,
        unit,
    }
}

/// 0 when true, so that it fits "at most the budget".
fn failed(passed: bool, what: &str) -> f64 {
    if passed {
        0.0
    } else {
        println!("  failed: {what}");
        1.0
    }
}

fn opened(test: &TestWindows, wm: &mut Wm, count: usize) -> Result<Vec<Hwnd>, String> {
    let before = wm.ring.count();
    open_windows(test, wm, count)?;
    let mut windows: Vec<Hwnd> = wm
        .ring
        .since(before)
        .iter()
        .filter(|record| record.kind == Kind::Place as u64)
        .map(|record| Hwnd(record.argument as isize))
        .collect();
    windows.sort_by_key(|hwnd| hwnd.0);
    windows.dedup();
    Ok(windows)
}

fn lifecycle(checks: &mut Vec<Check>) -> Result<(), String> {
    let test = TestWindows::new()?;
    let mut wm = Wm::start_with(&config(""))?;
    let windows = opened(&test, &mut wm, 3)?;
    pause(3000);
    let (idle_threads, idle_memory) = measure(&wm)?;

    // One resize: each window that changes is placed exactly once.
    let before = wm.ring.count();
    wm.command("resize --width +5%")?;
    let (busy_threads, busy_memory) = measure(&wm)?;
    pause(800);
    let places: Vec<u64> = wm
        .ring
        .since(before)
        .iter()
        .filter(|record| record.kind == Kind::Place as u64)
        .map(|record| record.argument)
        .collect();
    let most = places
        .iter()
        .map(|of| places.iter().filter(|other| *other == of).count())
        .max()
        .unwrap_or(0);

    // A burst that keeps retargeting.
    let mut peak = busy_memory;
    for turn in 0..20 {
        let step = if turn % 2 == 0 { "-5%" } else { "+5%" };
        wm.command(&format!("resize --width {step}"))?;
        peak = peak.max(measure(&wm)?.1);
        pause(30);
    }
    pause(800);
    let hidden = cloaked(&windows);
    pause(3000);
    let (released_threads, released_memory) = measure(&wm)?;
    println!(
        "  threads {idle_threads} -> {busy_threads} -> {released_threads}; private MB \
         {idle_memory:.2} -> {peak:.2} -> {released_memory:.2}"
    );

    checks.push(check(
        "threads while animating",
        busy_threads as f64,
        4.0,
        "",
    ));
    checks.push(check(
        "animator thread missing while animating",
        failed(busy_threads == idle_threads + 1, "no fourth thread"),
        0.0,
        "",
    ));
    checks.push(check(
        "threads after the release",
        released_threads as f64,
        idle_threads as f64,
        "",
    ));
    checks.push(check(
        "private memory while animating, over idle",
        peak - idle_memory,
        25.0,
        "MB",
    ));
    checks.push(check(
        "SetWindowPos per window per layout change, most",
        most as f64,
        1.0,
        "",
    ));
    checks.push(check(
        "windows left cloaked after a burst",
        hidden as f64,
        0.0,
        "",
    ));
    Ok(())
}

fn switching(checks: &mut Vec<Check>) -> Result<(), String> {
    let test = TestWindows::new()?;
    let mut wm = Wm::start_with(&config(""))?;
    let first = opened(&test, &mut wm, 5)?;
    wm.command("focus --workspace 2")?;
    pause(500);
    let second = opened(&test, &mut wm, 5)?;
    pause(500);
    for turn in 0..21 {
        let name = if turn % 2 == 0 { "1" } else { "2" };
        wm.command(&format!("focus --workspace {name}"))?;
        pause(20);
    }
    pause(1500);
    // Input goes to the incoming workspace at once, while it is still sliding.
    wm.command("focus --workspace 2")?;
    let during = window::foreground();
    pause(800);
    wm.command("focus --workspace 1")?;
    let back = window::foreground();
    pause(800);
    println!("  foreground mid-slide {during:?}, {back:?}");
    checks.push(check(
        "the focus not on the incoming workspace during a slide",
        failed(
            second.contains(&during) && first.contains(&back),
            "wrong foreground window",
        ),
        0.0,
        "",
    ));
    // The last switch went to workspace 1.
    let half_shown = cloaked(&first) + (second.len() - cloaked(&second));
    checks.push(check(
        "windows in the wrong state after rapid switching",
        half_shown as f64,
        0.0,
        "",
    ));
    Ok(())
}

fn opening_and_closing(checks: &mut Vec<Check>) -> Result<(), String> {
    let test = TestWindows::new()?;
    let settling = config("").replace("window_behavior: { settle: { ms: 0 } }", "");
    let wm = Wm::start_with(&settling)?;
    let hwnd = test.open(false)?;
    pause(1000);
    let shown = !window::is_cloaked(hwnd);
    checks.push(check(
        "a settled window left hidden after its open animation",
        failed(shown, "still cloaked"),
        0.0,
        "",
    ));

    // Alone, so it is the focused one.
    wm.command("close")?;
    let started = Instant::now();
    while window::exists(hwnd) && started.elapsed() < Duration::from_secs(2) {
        pause(10);
    }
    checks.push(check(
        "`close` did not close",
        failed(!window::exists(hwnd), "the window is still there"),
        0.0,
        "",
    ));

    let stubborn = test.open_stubborn()?;
    pause(1000);
    wm.command("close")?;
    pause(1200);
    checks.push(check(
        "a window that refused to close left hidden",
        failed(
            window::exists(stubborn) && !window::is_cloaked(stubborn),
            "gone or cloaked",
        ),
        0.0,
        "",
    ));
    Ok(())
}

fn crash(checks: &mut Vec<Check>) -> Result<(), String> {
    let test = TestWindows::new()?;
    let slow = config(", events: { window_resize: { curve: linear, duration: 5s } }");
    let mut wm = Wm::start_with(&slow)?;
    let windows = opened(&test, &mut wm, 3)?;
    pause(6000);
    wm.command("resize --width +10%")?;
    pause(500);
    let during = cloaked(&windows);
    wm.child.kill().map_err(|error| error.to_string())?;
    let _ = wm.child.wait();
    let status = std::process::Command::new(&wm.exe)
        .arg("recover")
        .status()
        .map_err(|error| error.to_string())?;
    pause(500);
    checks.push(check(
        "no window cloaked mid-animation (the crash check proved nothing)",
        failed(during > 0, "nothing was cloaked"),
        0.0,
        "",
    ));
    checks.push(check(
        "windows left cloaked by a kill mid-animation",
        cloaked(&windows) as f64 + failed(status.success(), "recover failed"),
        0.0,
        "",
    ));
    Ok(())
}

fn direct(checks: &mut Vec<Check>) -> Result<(), String> {
    let test = TestWindows::new()?;
    let rule = "
  - commands: [\"set-animation direct\"]
    match:
      - window_process: { equals: wyndow-bench }
keybindings:";
    let yaml = config("").replace("\nkeybindings:", rule);
    let mut wm = Wm::start_with(&yaml)?;
    let windows = opened(&test, &mut wm, 2)?;
    pause(1000);
    while test.moved.try_recv().is_ok() {}
    wm.command("resize --width +10%")?;
    pause(1000);
    let mut moves = 0;
    while let Ok(hwnd) = test.moved.try_recv() {
        moves += usize::from(windows.first() == Some(&hwnd));
    }
    println!("  direct: {moves} moves of one window");
    checks.push(check(
        "direct mode did not move the window in steps",
        failed(moves > 3, "too few moves"),
        0.0,
        "",
    ));
    checks.push(check(
        "direct mode moves of one window in one resize",
        moves as f64,
        60.0,
        "",
    ));
    checks.push(check(
        "windows cloaked after direct moves",
        cloaked(&windows) as f64,
        0.0,
        "",
    ));
    Ok(())
}

/// T49: a sticky window is on screen, uncloaked and where it was before,
/// during and after a switch, onto an empty workspace and onto a tiled one.
fn sticky(checks: &mut Vec<Check>) -> Result<(), String> {
    let _curtain = Curtain::new()?;
    let test = TestWindows::new()?;
    let yaml = config(", events: { workspace_switch: { duration: 3s, curve: linear } }");
    let mut wm = Wm::start_with(&yaml)?;
    opened(&test, &mut wm, 1)?;
    let marker = test.open_marker()?;
    wm.wait_for(|records| {
        records
            .iter()
            .any(|r| r.kind == Kind::Place as u64 && r.argument == marker.0 as u64)
    })?;
    pause(1000);
    wm.command("set-sticky")?;
    pause(1500);
    let rect = window::frame_bounds(marker).ok_or("no frame")?.visual;
    let centre = rect.center();
    let mut moved = 0;
    let mut covered = 0;
    let mut hidden = 0;
    let mut look = |stage: &str| -> Result<(), String> {
        let pixel = Picture::of(work_area()?)?.at(centre);
        let now = window::frame_bounds(marker).map(|frame| frame.visual);
        moved += usize::from(now != Some(rect));
        hidden += usize::from(window::is_cloaked(marker) || !window::is_visible(marker));
        let seen = pixel == MARKER;
        println!("  sticky {stage}: pixel {pixel:06x}, rect {now:?}");
        covered += usize::from(!seen);
        Ok(())
    };
    let mut switch = |wm: &mut Wm, to: &str, case: &str| -> Result<(), String> {
        look(&format!("{case}, before"))?;
        wm.command(&format!("focus --workspace {to}"))?;
        for part in 1..=3 {
            pause(600);
            look(&format!("{case}, during {part}"))?;
        }
        pause(2000);
        look(&format!("{case}, after"))
    };
    switch(&mut wm, "2", "onto an empty workspace")?;
    opened(&test, &mut wm, 1)?;
    pause(1500);
    switch(&mut wm, "1", "onto a tiled workspace")?;
    switch(&mut wm, "2", "back")?;
    drop(switch);
    checks.push(check(
        "sticky window moved by a switch",
        moved as f64,
        0.0,
        "",
    ));
    checks.push(check(
        "sticky window hidden by a switch",
        hidden as f64,
        0.0,
        "",
    ));
    checks.push(check(
        "sticky window out of sight around a switch",
        covered as f64,
        0.0,
        "",
    ));
    Ok(())
}

/// D58: a sticky window is top-most, one that was top-most by itself stays so,
/// and neither `set-sticky --off`, an exit nor a kill leaves ours behind.
fn sticky_on_top(checks: &mut Vec<Check>) -> Result<(), String> {
    let test = TestWindows::new()?;
    let mut wrong = 0;
    for end in ["off", "exit", "kill"] {
        let mut wm = Wm::start_with(&config(""))?;
        let open = |wm: &mut Wm| -> Result<Hwnd, String> {
            let hwnd = test.open(false)?;
            wm.wait_for(|records| {
                records
                    .iter()
                    .any(|r| r.kind == Kind::Place as u64 && r.argument == hwnd.0 as u64)
            })?;
            pause(500);
            Ok(hwnd)
        };
        // The first was top-most before we came; each is focused as it opens.
        let theirs = open(&mut wm)?;
        window::set_topmost(theirs, true);
        wm.command("set-sticky")?;
        let ours = open(&mut wm)?;
        wm.command("set-sticky")?;
        let mut expect = |stage: &str, hwnd: Hwnd, wanted: bool| {
            pause(500);
            let is = window::is_topmost(hwnd);
            if is != wanted {
                println!("  failed: {end}, {stage}: top-most is {is}");
                wrong += 1;
            }
        };
        expect("sticky", ours, true);
        expect("sticky, top-most before", theirs, true);
        match end {
            "off" => {
                wm.command("set-sticky --off")?;
                // Between floating windows: on to the other one.
                wm.command("focus --direction left")?;
                pause(500);
                wm.command("set-sticky --off")?;
            }
            "exit" => drop(wm),
            _ => {
                wm.child.kill().map_err(|error| error.to_string())?;
                let _ = wm.child.wait();
                let status = std::process::Command::new(&wm.exe)
                    .arg("recover")
                    .status()
                    .map_err(|error| error.to_string())?;
                if !status.success() {
                    return Err("recover failed".into());
                }
            }
        }
        expect("after", ours, false);
        expect("after, top-most before", theirs, true);
        test.close_all()?;
        pause(500);
    }
    checks.push(check(
        "windows with the wrong top-most after being sticky",
        f64::from(wrong),
        0.0,
        "",
    ));
    Ok(())
}

pub fn run() -> Result<Vec<Check>, String> {
    let mut checks = Vec::new();
    lifecycle(&mut checks)?;
    switching(&mut checks)?;
    opening_and_closing(&mut checks)?;
    crash(&mut checks)?;
    direct(&mut checks)?;
    sticky(&mut checks)?;
    sticky_on_top(&mut checks)?;
    Ok(checks)
}
