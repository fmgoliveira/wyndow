//! Perf harness (T15). Starts a `bench` build of `wyndow.exe` next to itself,
//! drives it with its own test windows and synthetic keys, and checks the
//! budgets of `docs/ARCHITECTURE.md#budgets`. Writes `target/bench/*.json` and
//! exits with 1 when a number is over budget.
//!
//! Wyndow runs with a config that ignores every window but the harness's.

mod anim;
mod daily;
mod m5;
mod restart;
mod screen;
mod swipe;
mod system;
mod windows;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use wyndow_platform::trace::{Kind, Record, Ring, ticks_per_second};
use wyndow_platform::window;

use crate::windows::TestWindows;

const USAGE: &str = "usage: wyndow-bench [idle|latency|open-close|settle|daily|anim|m5|restart|swipe|startup|layout|all] [--idle-seconds <n>] [--ci]";

const CONFIG: &str = r#"
general:
  cursor_jump: { enabled: false }
gaps: { inner_gap: 4px }
# The shown-to-tiled budget is for no settle wait; `settle` overrides this.
window_behavior: { settle: { ms: 0 } }
workspaces: [{ name: "1" }, { name: "2" }]
animations: { enabled: false }
window_rules:
  - commands: [ignore]
    match:
      - window_process: { not_equals: wyndow-bench }
keybindings:
  # The split's axis depends on where the cursor is: resize on both.
  - commands: ["resize --width +2% --height +2%"]
    bindings: ["ctrl+alt+shift+f9"]
  - commands: ["resize --width -2% --height -2%"]
    bindings: ["ctrl+alt+shift+f10"]
"#;

const CTRL: u16 = 0x11;
const ALT: u16 = 0x12;
const SHIFT: u16 = 0x10;
const F9: u16 = 0x78;
const F10: u16 = 0x79;

/// One measured number against its budget.
struct Check {
    name: &'static str,
    value: f64,
    budget: f64,
    unit: &'static str,
}

const SHOWN_TO_TILED_P99: &str = "window shown to tiled, p99";

/// Where going over a check's budget fails the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate {
    Always,
    /// Real hardware only: shared CI runners are too noisy for it (D55).
    LocalOnly,
}

impl Check {
    fn passed(&self) -> bool {
        self.value <= self.budget
    }

    fn gate(&self) -> Gate {
        match self.name {
            SHOWN_TO_TILED_P99 => Gate::LocalOnly,
            _ => Gate::Always,
        }
    }

    /// Whether going over the budget fails this run.
    fn gated(&self, ci: bool) -> bool {
        !ci || self.gate() == Gate::Always
    }

    fn fails(&self, ci: bool) -> bool {
        self.gated(ci) && !self.passed()
    }

    fn json(&self, ci: bool) -> Value {
        json!({
            "name": self.name,
            "value": self.value,
            "budget": self.budget,
            "unit": self.unit,
            "passed": self.passed(),
            "gated": self.gated(ci),
        })
    }
}

struct Wm {
    child: Child,
    ring: Ring,
    /// Records before this one are from earlier runs.
    start: u64,
    exe: PathBuf,
}

/// With several monitors, binds the two workspaces that are switched between
/// to the primary one, where the test windows open; the others get a third.
fn on_one_monitor(yaml: &str) -> String {
    const PAIR: &str = "workspaces: [{ name: \"1\" }, { name: \"2\" }]";
    let mut monitors = wyndow_platform::monitor::monitors();
    monitors.sort_by_key(|monitor| (monitor.rect.x, monitor.rect.y));
    let primary = monitors.iter().position(|monitor| monitor.primary);
    match primary {
        Some(at) if monitors.len() > 1 => yaml.replace(
            PAIR,
            &format!(
                "workspaces: [{{ name: \"1\", bind_to_monitor: {at} }},                  {{ name: \"2\", bind_to_monitor: {at} }}, {{ name: \"3\" }}]"
            ),
        ),
        _ => yaml.to_owned(),
    }
}

fn exe_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "no folder for the harness".into())
}

impl Wm {
    /// Starts Wyndow and waits until the existing windows are laid out.
    fn start() -> Result<Wm, String> {
        Wm::start_with(CONFIG)
    }

    /// With nothing recorded by an earlier run (T42): a scenario must not get
    /// the workspaces and layouts another one left.
    fn start_with(yaml: &str) -> Result<Wm, String> {
        if let Some(record) = wyndow_platform::session::default_path() {
            match fs::remove_file(&record) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(format!("{}: {error}", record.display())),
            }
        }
        Wm::resume_with(yaml)
    }

    /// As [`Wm::start_with`], keeping what the last run recorded.
    fn resume_with(yaml: &str) -> Result<Wm, String> {
        let exe = exe_dir()?.join("wyndow.exe");
        if !exe.is_file() {
            return Err(format!(
                "{} not found: cargo build --release -p wyndow --features bench",
                exe.display()
            ));
        }
        let config = std::env::temp_dir().join("wyndow-bench-config.yaml");
        fs::write(&config, on_one_monitor(yaml)).map_err(|error| error.to_string())?;
        let ring = Ring::open().map_err(|error| error.to_string())?;
        let start = ring.count();
        let child = Command::new(&exe)
            .arg("--config")
            .arg(&config)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| error.to_string())?;
        let mut wm = Wm {
            child,
            ring,
            start,
            exe,
        };
        wm.wait_for(|records| records.iter().any(|r| r.kind == Kind::LaidOut as u64))
            .map_err(|_| {
                "wyndow did not start (is it running already, or built without \
                 --features bench?)"
                    .to_owned()
            })?;
        Ok(wm)
    }

    fn records(&self) -> Vec<Record> {
        self.ring.since(self.start)
    }

    /// The harness may sleep while it waits; the measured process never does.
    fn wait_for(&mut self, ready: impl Fn(&[Record]) -> bool) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready(&self.records()) {
            if Instant::now() > deadline || self.child.try_wait().ok().flatten().is_some() {
                return Err("timed out".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }

    fn command(&self, command: &str) -> Result<(), String> {
        let status = Command::new(&self.exe)
            .arg("command")
            .args(command.split_whitespace())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| error.to_string())?;
        status
            .success()
            .then_some(())
            .ok_or_else(|| format!("`{command}` failed"))
    }
}

impl Drop for Wm {
    fn drop(&mut self) {
        let _ = self.command("wm-exit");
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.child.try_wait().ok().flatten().is_none() {
            if Instant::now() > deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn milliseconds(ticks: i64) -> f64 {
    ticks as f64 * 1000.0 / ticks_per_second() as f64
}

fn percentile(values: &mut [f64], percent: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    let rank = (percent / 100.0 * values.len() as f64).ceil() as usize;
    values
        .get(rank.saturating_sub(1))
        .copied()
        .unwrap_or(f64::NAN)
}

/// Whether Wyndow has hidden a window: cloaked, or by `ShowWindow` where the
/// shell does not know the window yet (D21).
fn is_hidden(hwnd: window::Hwnd) -> bool {
    window::is_cloaked(hwnd) || !window::is_visible(hwnd)
}

fn open_windows(test: &TestWindows, wm: &mut Wm, count: usize) -> Result<(), String> {
    for _ in 0..count {
        let hwnd = test.open(false)?;
        wm.wait_for(|records| {
            records
                .iter()
                .any(|r| r.kind == Kind::Place as u64 && r.argument == hwnd.0 as u64)
        })
        .map_err(|_| "a test window was not tiled".to_owned())?;
    }
    Ok(())
}

fn startup() -> Result<Vec<Check>, String> {
    let test = TestWindows::new()?;
    for _ in 0..30 {
        test.open(false)?;
    }
    let wm = Wm::start()?;
    let records = wm.records();
    let at = |kind: Kind| {
        records
            .iter()
            .find(|r| r.kind == kind as u64)
            .map(|r| r.ticks)
    };
    let (Some(main), Some(laid_out)) = (at(Kind::Main), at(Kind::LaidOut)) else {
        return Err("startup spans are missing".into());
    };
    Ok(vec![Check {
        name: "startup: main to first layout, 30 windows",
        value: milliseconds(laid_out - main),
        budget: 150.0,
        unit: "ms",
    }])
}

fn latency() -> Result<Vec<Check>, String> {
    let test = TestWindows::new()?;
    let mut wm = Wm::start()?;
    open_windows(&test, &mut wm, 2)?;
    let mut samples = Vec::with_capacity(1000);
    let start = wm.start;
    for press in 0..1000 {
        // Let the moves of the last press finish before listening again.
        while test.moved.recv_timeout(Duration::from_millis(2)).is_ok() {}
        let before = wm.ring.count();
        let key = if press % 2 == 0 { F9 } else { F10 };
        system::chord(&[CTRL, ALT, SHIFT, key])?;
        // A test window reporting its new position ends the press: Wyndow has
        // issued it, and the next press must not race it.
        test.moved
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| format!("press {press} moved nothing"))?;
        wm.start = before;
        let placed = wm.wait_for(|records| records.iter().any(|r| r.kind == Kind::Place as u64));
        wm.start = start;
        placed.map_err(|_| format!("press {press} issued no placement"))?;
        let records = wm.ring.since(before);
        let hotkey = records.iter().find(|r| r.kind == Kind::Hotkey as u64);
        let place = records.iter().find(|r| r.kind == Kind::Place as u64);
        if let (Some(hotkey), Some(place)) = (hotkey, place) {
            samples.push(milliseconds(place.ticks - hotkey.ticks));
        }
    }
    if samples.len() < 990 {
        return Err(format!(
            "only {} of 1000 presses were traced",
            samples.len()
        ));
    }

    let mut pipe = Pipe::open()?;
    let mut round_trips = Vec::new();
    for _ in 0..100 {
        round_trips.push(pipe.round_trip(r#"{"query":"focused"}"#)?);
    }
    // Ten windows on each side of the switch (T12). Reported, not gated: the
    // budget table has no row for it.
    for workspace in [1, 2] {
        wm.command(&format!("focus --workspace {workspace}"))?;
        let already = if workspace == 1 { 2 } else { 0 };
        open_windows(&test, &mut wm, 10 - already)?;
    }
    let mut switches = Vec::new();
    for turn in 0..40 {
        let name = if turn % 2 == 0 { "1" } else { "2" };
        let request = format!("{{\"command\":\"focus --workspace {name}\"}}");
        switches.push(pipe.round_trip(&request)?);
    }
    Ok(vec![
        Check {
            name: "hotkey to first SetWindowPos, p99",
            value: percentile(&mut samples, 99.0),
            budget: 2.0,
            unit: "ms",
        },
        Check {
            name: "IPC round trip, median",
            value: percentile(&mut round_trips, 50.0),
            budget: 5.0,
            unit: "ms",
        },
        Check {
            name: "workspace switch, 10 windows a side, median (not gated)",
            value: percentile(&mut switches, 50.0),
            budget: f64::INFINITY,
            unit: "ms",
        },
    ])
}

/// One connection to the manager's pipe.
struct Pipe {
    writer: fs::File,
    reader: std::io::BufReader<fs::File>,
}

impl Pipe {
    fn open() -> Result<Pipe, String> {
        let writer = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(wyndow_platform::pipe::NAME)
            .map_err(|error| error.to_string())?;
        let reader =
            std::io::BufReader::new(writer.try_clone().map_err(|error| error.to_string())?);
        Ok(Pipe { writer, reader })
    }

    /// Sends one request and returns the milliseconds until its reply.
    fn round_trip(&mut self, request: &str) -> Result<f64, String> {
        let started = Instant::now();
        self.writer
            .write_all(
                format!(
                    "{request}
"
                )
                .as_bytes(),
            )
            .map_err(|error| error.to_string())?;
        let mut reply = String::new();
        std::io::BufRead::read_line(&mut self.reader, &mut reply)
            .map_err(|error| error.to_string())?;
        if !reply.starts_with("{\"") || reply.contains("\"ok\":false") {
            return Err(format!("{request}: {reply}"));
        }
        Ok(started.elapsed().as_secs_f64() * 1000.0)
    }
}

fn open_close() -> Result<Vec<Check>, String> {
    let test = TestWindows::new()?;
    let mut wm = Wm::start()?;
    let mut samples = Vec::with_capacity(200);
    let mut slowest = Vec::with_capacity(200);
    let mut pipe = Pipe::open()?;
    for round in 0..200 {
        let before = wm.ring.count();
        let hwnd = test.open(false)?;
        let argument = hwnd.0 as u64;
        let place = move |records: &[Record]| {
            records
                .iter()
                .find(|r| r.kind == Kind::Place as u64 && r.argument == argument)
                .copied()
        };
        let start = wm.start;
        wm.start = before;
        let placed = wm.wait_for(|records| place(records).is_some());
        let records = wm.records();
        wm.start = start;
        placed.map_err(|_| format!("window {round} was not tiled"))?;
        let shown = records
            .iter()
            .find(|r| r.kind == Kind::Shown as u64 && r.argument == argument);
        if let (Some(shown), Some(place)) = (shown, place(&records)) {
            let total = milliseconds(place.ticks - shown.ticks);
            samples.push(total);
            slowest.push((
                total,
                round,
                parts(&records, argument, shown.ticks, place.ticks),
            ));
        }
        test.close_all()?;
        // Wait until the manager has heard of the close and is idle again: a
        // reply comes only once Core has finished what it was doing.
        std::thread::sleep(Duration::from_millis(50));
        pipe.round_trip(r#"{"query":"focused"}"#)?;
    }
    if samples.len() < 195 {
        return Err(format!("only {} of 200 windows were traced", samples.len()));
    }
    println!(
        "  shown to tiled: median {:.3} ms, p90 {:.3} ms, max {:.3} ms",
        percentile(&mut samples, 50.0),
        percentile(&mut samples, 90.0),
        percentile(&mut samples, 100.0)
    );
    slowest.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("  ten slowest: total = queue + manage + layout and placement");
    for (total, round, parts) in slowest.iter().take(10) {
        match parts {
            Some([queue, manage, place]) => println!(
                "    window {round:3}: {total:.3} ms = {queue:.3} + {manage:.3} + {place:.3}"
            ),
            None => println!("    window {round:3}: {total:.3} ms, tiled by an earlier event"),
        }
    }
    Ok(vec![
        Check {
            name: "window shown to tiled, median",
            value: percentile(&mut samples, 50.0),
            budget: 1.5,
            unit: "ms",
        },
        Check {
            name: SHOWN_TO_TILED_P99,
            value: percentile(&mut samples, 99.0),
            budget: 5.0,
            unit: "ms",
        },
    ])
}

/// Splits the time from shown to placed into the wait for Core, managing the
/// window, and layout and placement. None when the window was not placed by an
/// event that Core took after it was shown, such as a focus event that arrived
/// first.
fn parts(records: &[Record], argument: u64, shown: i64, placed: i64) -> Option<[f64; 3]> {
    let last = |kind: Kind, from: i64, to: i64| {
        records
            .iter()
            .filter(|r| r.kind == kind as u64 && r.argument == argument)
            .map(|r| r.ticks)
            .rfind(|ticks| (from..=to).contains(ticks))
    };
    let managed = last(Kind::Managed, shown, placed)?;
    let received = last(Kind::Received, shown, managed)?;
    Some([
        milliseconds(received - shown),
        milliseconds(managed - received),
        milliseconds(placed - managed),
    ])
}

/// A window that resizes itself right after showing must still end up in its
/// tile, which for the only window is the whole work area (T16).
fn settle() -> Result<Vec<Check>, String> {
    let test = TestWindows::new()?;
    let settling = CONFIG.replace("window_behavior: { settle: { ms: 0 } }", "");
    let _wm = Wm::start_with(&settling)?;
    let mut misses = 0;
    for _ in 0..20 {
        let hwnd = test.open(true)?;
        std::thread::sleep(Duration::from_millis(600));
        let frame = window::frame_bounds(hwnd).ok_or("a test window is gone")?;
        let area = wyndow_platform::monitor::monitors()
            .into_iter()
            .map(|monitor| monitor.work_area)
            .find(|area| area.contains(frame.visual.center()))
            .ok_or("a test window is off screen")?;
        if frame.visual != area || window::is_cloaked(hwnd) {
            println!("  {:?} instead of {area:?}", frame.visual);
            misses += 1;
        }
        test.close_all()?;
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(vec![Check {
        name: "self-resizing windows left out of their tile, of 20",
        value: f64::from(misses),
        budget: 0.0,
        unit: "",
    }])
}

fn idle(seconds: u64) -> Result<Vec<Check>, String> {
    let test = TestWindows::new()?;
    let mut wm = Wm::start()?;
    open_windows(&test, &mut wm, 30)?;
    // Let the last of the work drain before counting.
    std::thread::sleep(Duration::from_secs(5));
    let pid = wm.child.id();
    let before = system::process(pid).ok_or("wyndow is gone")?;
    let from = system::cycles(&wm.child).ok_or("wyndow is gone")?;
    let events_before = wm.ring.count();
    std::thread::sleep(Duration::from_secs(seconds));
    let to = system::cycles(&wm.child).ok_or("wyndow is gone")?;
    let after = system::process(pid).ok_or("wyndow is gone")?;
    let events = wm
        .ring
        .since(events_before)
        .iter()
        .filter(|r| r.kind == Kind::Event as u64)
        .count();

    let mut input = 0.0;
    // Wyndow names its threads; the system's pool and RPC threads have none.
    let mut own = 0;
    let mut others = 0.0;
    for thread in &after.threads {
        let earlier = before
            .threads
            .iter()
            .find(|t| t.id == thread.id)
            .map_or(0, |t| t.context_switches);
        let rate = f64::from(thread.context_switches - earlier) / seconds as f64;
        let name = system::thread_name(thread.id);
        println!("  thread {} {name:8} {rate:.3} wakeups/s", thread.id);
        own += usize::from(!name.is_empty());
        if name == "input" {
            input += rate;
        } else {
            others += rate;
        }
    }
    println!(
        "  window events from other processes during the run: {events}; {} threads in all",
        after.threads.len()
    );
    let ticks = (after.cpu_100ns - before.cpu_100ns) as f64 / 1e7 / seconds as f64 * 100.0;
    let cpu = (to.0 - from.0) as f64 / (to.1 - from.1) as f64 * 100.0;
    println!("  idle CPU by clock ticks: {ticks:.4} %, by cycles: {cpu:.4} %");
    Ok(vec![
        Check {
            name: "idle wakeups, input thread",
            value: input,
            budget: 0.0,
            unit: "/s",
        },
        // D25: other processes' window events wake the Events and Core threads.
        Check {
            name: "idle wakeups, other threads (D25 allows event wakeups)",
            value: others,
            budget: 2.0,
            unit: "/s",
        },
        Check {
            name: "idle CPU",
            value: cpu,
            budget: 0.01,
            unit: "%",
        },
        Check {
            name: "idle private working set, 30 windows",
            value: after.private_working_set as f64 / (1024.0 * 1024.0),
            budget: 12.0,
            unit: "MB",
        },
        Check {
            name: "idle commit",
            value: after.commit as f64 / (1024.0 * 1024.0),
            budget: 20.0,
            unit: "MB",
        },
        Check {
            name: "Wyndow threads at idle",
            value: own as f64,
            budget: 3.0,
            unit: "",
        },
    ])
}

fn layout() -> Vec<Check> {
    use wyndow_core::geom::{Direction, Rect};
    use wyndow_core::layout::{Gaps, Tree, WindowId};

    let mut ids: slotmap::SlotMap<WindowId, ()> = slotmap::SlotMap::with_key();
    let mut tree = Tree::new();
    let mut all = vec![ids.insert(())];
    tree.insert_root(all[0]);
    for index in 1..50 {
        let new = ids.insert(());
        let side = if index % 2 == 0 {
            Direction::Right
        } else {
            Direction::Down
        };
        tree.insert_beside(all[index / 2], new, side, 0.5);
        all.push(new);
    }
    let gaps = Gaps {
        inner: 4,
        outer: [0; 4],
        smart: false,
    };
    let area = Rect::new(0, 0, 3840, 2160);
    let started = Instant::now();
    for _ in 0..10_000 {
        std::hint::black_box(std::hint::black_box(&tree).compute(area, &gaps));
    }
    vec![Check {
        name: "layout compute, 50 windows, mean",
        value: started.elapsed().as_secs_f64() * 1e6 / 10_000.0,
        budget: 50.0,
        unit: "µs",
    }]
}

fn report(name: &str, checks: &[Check], ci: bool) -> Result<bool, String> {
    for check in checks {
        println!(
            "{} {}: {:.3} {} (budget {})",
            match (check.gated(ci), check.passed()) {
                (false, _) => "info",
                (true, true) => "ok  ",
                (true, false) => "OVER",
            },
            check.name,
            check.value,
            check.unit,
            check.budget
        );
    }
    // `target/bench`, next to the release folder the harness runs from.
    let folder = exe_dir()?
        .parent()
        .map(|target| target.join("bench"))
        .ok_or("no target folder")?;
    fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let body: Vec<Value> = checks.iter().map(|check| check.json(ci)).collect();
    fs::write(
        folder.join(format!("{name}.json")),
        format!("{}\n", Value::Array(body)),
    )
    .map_err(|error| error.to_string())?;
    Ok(!checks.iter().any(|check| check.fails(ci)))
}

fn run(arguments: &[String]) -> Result<bool, String> {
    let mut what = "all";
    let mut idle_seconds = 60;
    let mut ci = false;
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        match argument.as_str() {
            "--ci" => ci = true,
            "--idle-seconds" => {
                idle_seconds = rest
                    .next()
                    .and_then(|n| n.parse().ok())
                    .filter(|n| *n > 0)
                    .ok_or(USAGE)?;
            }
            name @ ("idle" | "latency" | "open-close" | "startup" | "layout" | "settle"
            | "daily" | "anim" | "m5" | "restart" | "swipe" | "all") => {
                what = name;
            }
            _ => return Err(USAGE.into()),
        }
    }
    wyndow_platform::monitor::set_dpi_aware();
    let mut passed = true;
    for name in [
        "layout",
        "startup",
        "latency",
        "open-close",
        "settle",
        "daily",
        "anim",
        "m5",
        "restart",
        "swipe",
        "idle",
    ] {
        if what != "all" && what != name {
            continue;
        }
        println!("# {name}");
        let checks = match name {
            "layout" => layout(),
            "startup" => startup()?,
            "latency" => latency()?,
            "open-close" => open_close()?,
            "settle" => settle()?,
            "daily" => daily::run()?,
            "anim" => anim::run()?,
            "m5" => m5::run()?,
            "restart" => restart::run()?,
            "swipe" => swipe::run()?,
            _ => idle(idle_seconds)?,
        };
        passed &= report(name, &checks, ci)?;
    }
    Ok(passed)
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match run(&arguments) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &'static str, value: f64) -> Check {
        Check {
            name,
            value,
            budget: 5.0,
            unit: "ms",
        }
    }

    #[test]
    fn every_check_gates_without_ci() {
        assert!(check(SHOWN_TO_TILED_P99, 6.0).fails(false));
        assert!(check("window shown to tiled, median", 6.0).fails(false));
        assert!(!check(SHOWN_TO_TILED_P99, 5.0).fails(false));
    }

    #[test]
    fn only_the_shown_to_tiled_p99_is_info_with_ci() {
        let p99 = check(SHOWN_TO_TILED_P99, 6.0);
        assert!(!p99.fails(true));
        assert_eq!(p99.json(true)["gated"], false);
        assert_eq!(p99.json(true)["passed"], false);
        assert_eq!(p99.json(false)["gated"], true);
    }

    #[test]
    fn a_failing_always_check_still_fails_with_ci() {
        let median = check("window shown to tiled, median", 6.0);
        assert!(median.fails(true));
        assert_eq!(median.json(true)["gated"], true);
    }
}
