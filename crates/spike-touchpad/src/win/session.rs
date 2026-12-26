//! The guided session: each phase says on the screen what to do, and the
//! results file is written again after each.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use spike_hooks::sys;
use spike_touchpad::frame::Frame;
use spike_touchpad::gesture::{Direction, Recogniser, Swipe};
use spike_touchpad::stats::{Estimate, LIMIT, Verdict, percentile, verdict};
use spike_touchpad::synthetic;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SW_SHOWNORMAL};
use windows::core::w;

use super::helper::Helper;
use super::input::{self, Event};
use super::ui::{self, Thumbnail, Window};
use super::{Result, cpu, hid, pump, wait};

/// Receivers in the amplified condition.
const MANY: usize = 8;
/// Pointer moves a second below which the finger was not moving.
const MOVING: f64 = 30.0;
const SETTINGS_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad";

struct Plan {
    synthetic: bool,
    rounds: usize,
    /// One condition of one round.
    block: Duration,
    settle: Duration,
    /// Probe keys in each of the four blocks of the delay phase.
    keys: usize,
    /// How long each swipe prompt waits.
    swipe: Duration,
    pause: Duration,
}

impl Plan {
    fn new(synthetic: bool) -> Plan {
        let pick =
            |real: u64, short: u64| Duration::from_millis(if synthetic { short } else { real });
        Plan {
            synthetic,
            rounds: if synthetic { 3 } else { 12 },
            block: pick(5000, 300),
            settle: pick(500, 100),
            keys: if synthetic { 10 } else { 100 },
            swipe: pick(3500, 1500),
            pause: pick(1500, 100),
        }
    }
}

struct Aborted;

impl std::fmt::Display for Aborted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stopped with Esc")
    }
}
impl std::fmt::Debug for Aborted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for Aborted {}

fn check_abort() -> Result<()> {
    if ui::KEY.load(Ordering::Relaxed) == 0x1B {
        return Err(Box::new(Aborted));
    }
    Ok(())
}

fn rest(duration: Duration) -> Result<()> {
    wait(duration);
    check_abort()
}

/// Waits for one of `keys`.
fn key(keys: &[u32]) -> Result<u32> {
    ui::KEY.store(0, Ordering::Relaxed);
    loop {
        rest(Duration::from_millis(50))?;
        let pressed = ui::KEY.load(Ordering::Relaxed);
        if keys.contains(&pressed) {
            ui::KEY.store(0, Ordering::Relaxed);
            return Ok(pressed);
        }
    }
}

struct Report {
    path: PathBuf,
    verdict: String,
    body: String,
    /// The recording, kept apart so that the summary reads first.
    data: String,
}

impl Report {
    fn line(&mut self, text: impl AsRef<str>) {
        self.body.push_str(text.as_ref());
        self.body.push('\n');
    }

    fn save(&self) -> Result<()> {
        let text = format!("{}\n\n{}\n{}", self.verdict, self.body, self.data);
        std::fs::write(&self.path, text)?;
        Ok(())
    }
}

/// The Input thread's stand-in and what it sends.
struct Listener {
    window: HWND,
    events: Receiver<Event>,
}

impl Listener {
    fn spawn() -> Result<Listener> {
        let (events_in, events) = channel();
        let (ready_in, ready) = channel();
        std::thread::spawn(move || {
            match input::create(Some(events_in)) {
                Ok(window) => {
                    let _ = ready_in.send(Ok(window.0 as isize));
                }
                Err(error) => {
                    let _ = ready_in.send(Err(error.to_string()));
                    return;
                }
            }
            let mut message = Default::default();
            // SAFETY: standard message loop over a local MSG.
            while unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetMessageW(&mut message, None, 0, 0)
            }
            .as_bool()
            {
                // SAFETY: dispatching the message just received.
                unsafe { windows::Win32::UI::WindowsAndMessaging::DispatchMessageW(&message) };
            }
        });
        let window = HWND(ready.recv()?? as *mut _);
        Ok(Listener { window, events })
    }

    fn register(&self, on: bool) -> Result<()> {
        let message = if on {
            input::REGISTER
        } else {
            input::UNREGISTER
        };
        if !input::send(self.window, message, 0) {
            return Err("Raw Input registration failed".into());
        }
        Ok(())
    }

    fn drain(&self) {
        while self.events.try_recv().is_ok() {}
    }
}

fn mouse_move(dx: i32, dy: i32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                dwFlags: MOUSEEVENTF_MOVE,
                ..Default::default()
            },
        },
    };
    // SAFETY: one input and its size.
    unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
}

/// Moves the pointer in small circles until dropped, for `--synthetic`.
struct Mover(Arc<AtomicBool>);

impl Mover {
    fn start() -> Mover {
        let stop = Arc::new(AtomicBool::new(false));
        let seen = stop.clone();
        std::thread::spawn(move || {
            let steps = [(6, 0), (0, 6), (-6, 0), (0, -6)];
            for step in steps.iter().cycle() {
                if seen.load(Ordering::Relaxed) {
                    break;
                }
                mouse_move(step.0, step.1);
                std::thread::sleep(Duration::from_millis(8));
            }
        });
        Mover(stop)
    }
}

impl Drop for Mover {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn reg_query() -> String {
    std::process::Command::new("reg")
        .args(["query", SETTINGS_KEY])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map_or_else(
            || "  (the key could not be read)\n".into(),
            |o| String::from_utf8_lossy(&o.stdout).replace('\r', ""),
        )
}

fn power() -> String {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: writes one struct.
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return "unknown".into();
    }
    format!(
        "{} (battery {}%, saver {})",
        if status.ACLineStatus == 1 {
            "on the charger"
        } else {
            "on battery"
        },
        status.BatteryLifePercent,
        if status.SystemStatusFlag == 1 {
            "ON"
        } else {
            "off"
        }
    )
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

pub fn run(args: &[String]) -> Result<()> {
    let synthetic = args.iter().any(|a| a == "--synthetic");
    let path = args
        .iter()
        .position(|a| a == "--out")
        .and_then(|i| args.get(i + 1))
        .map_or_else(|| PathBuf::from("touchpad-results.txt"), PathBuf::from);
    // SAFETY: called before any window exists.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // The window in front now: most likely the terminal. The thumbnail shows it.
    // SAFETY: no arguments.
    let source = unsafe { GetForegroundWindow() };

    let mut report = Report {
        path,
        verdict: "VERDICT: none, the session did not finish".into(),
        body: String::new(),
        data: String::new(),
    };
    report.line(format!(
        "spike-touchpad {}{}",
        env!("CARGO_PKG_VERSION"),
        if synthetic {
            "  SYNTHETIC RUN: no touchpad, the numbers mean nothing"
        } else {
            ""
        }
    ));
    report.line(format!("power: {}", power()));
    report.line(format!(
        "processors: {}",
        std::thread::available_parallelism().map_or(0, usize::from)
    ));
    let window = Window::new()?;
    let result = session(&Plan::new(synthetic), &window, source, &mut report);
    if let Err(error) = &result {
        report.line(format!("\nSTOPPED: {error}"));
        report.verdict = format!("VERDICT: none, the session stopped: {error}");
    }
    report.save()?;
    let shown = std::path::absolute(&report.path)?;
    println!("Results: {}", shown.display());
    if !synthetic {
        ui::KEY.store(0, Ordering::Relaxed);
        window.shrink(false);
        window.say(&format!(
            "{}\n\nResults are in\n{}\n\nNow put your three- and four-finger swipes back the way you had them\n\
             (Settings, Bluetooth & devices, Touchpad).\n\nPress SPACE to close.",
            match &result {
                Ok(()) => "Done. Thank you.".to_owned(),
                Err(error) => format!("Stopped: {error}."),
            },
            shown.display()
        ));
        window.focus();
        while !matches!(ui::KEY.load(Ordering::Relaxed), 0x20) {
            wait(Duration::from_millis(100));
        }
    }
    result
}

fn session(plan: &Plan, window: &Window, source: HWND, report: &mut Report) -> Result<()> {
    let listener = Listener::spawn()?;
    if !plan.synthetic {
        window.say(
            "Touchpad test, about six minutes.\n\nWyndow can stay running. Close what you can that \
             works in the background (builds, video, downloads), and do not plug or unplug the \
             charger meanwhile.\n\nEsc stops at any point.\n\nPress SPACE to start.",
        );
        key(&[0x20])?;
    }

    // 1. A precision touchpad, and reports that decode.
    let pads = hid::touchpads();
    report.line(format!("precision touchpads: {}", pads.len()));
    let mut width = synthetic::WIDTH;
    if !plan.synthetic {
        let Some(&pad) = pads.first() else {
            return Err("no precision touchpad found, so there is nothing to measure".into());
        };
        let device = hid::Device::open(pad)?;
        width = device.width;
        report.line(format!(
            "touchpad: {} x {} units, {} contacts per report",
            device.width,
            device.height,
            device.slots()
        ));
        let _ = writeln!(
            report.data,
            "[preparsed]\n{}\n\n[reports] microseconds, bytes",
            hex(&device.preparsed_bytes())
        );
    }
    report.save()?;

    // 2. Windows' own gestures off.
    let before = reg_query();
    report.line(format!("\n[settings before]\n{before}"));
    if !plan.synthetic {
        window.shrink(true);
        // SAFETY: a static URI.
        unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                w!("ms-settings:devices-touchpad"),
                None,
                None,
                SW_SHOWNORMAL,
            )
        };
        window.say(
            "In the Settings window that opened:\n\n1. Note how your gestures are set now.\n\
             2. Under Three-finger gestures, set Swipes to Nothing.\n\
             3. Under Four-finger gestures, set Swipes to Nothing.\n\n\
             Then click this black panel and press SPACE.",
        );
        key(&[0x20])?;
        window.shrink(false);
        window.focus();
    }
    report.line(format!("[settings on Nothing]\n{}", reg_query()));
    report.save()?;
    if !plan.synthetic {
        check_three_fingers(window, &listener, report)?;
        report.save()?;
    }

    // 3. CPU.
    let mut helpers = (0..MANY)
        .map(|_| Helper::spawn())
        .collect::<Result<Vec<_>>>()?;
    let (direct, amplified) = measure_cpu(plan, window, &mut helpers, report)?;
    report.save()?;
    drop(helpers);

    // 4. Key delay.
    let p99 = measure_keys(plan, window, &listener, report)?;
    report.save()?;

    // 5. Swipes.
    let swipes = record_swipes(plan, window, source, &listener, width, report)?;
    report.save()?;

    // Verdict.
    let answer = if plan.synthetic {
        0x4E
    } else {
        window.say(
            "Last question.\n\nDid Windows itself react to any of your swipes (window switcher, \
             desktop change, volume, anything)?\n\nPress Y or N.",
        );
        window.focus();
        key(&[0x59, 0x4E])?
    };
    let kept_out = answer == 0x4E && swipes.lost == 0;
    report.line(format!(
        "\nWindows reacted to a swipe (answer): {}; focus lost {} times",
        if answer == 0x59 { "YES" } else { "no" },
        swipes.lost
    ));

    let pass = |ok: bool| if ok { "pass" } else { "FAIL" };
    let cost = verdict(direct, amplified);
    // `None`: not measured, which is neither a pass nor a failure.
    let keys_ok = p99.map(|p| p <= 2.0);
    let frames_ok = (swipes.frames >= 300).then(|| swipes.missed * 300 <= swipes.frames);
    let failed =
        cost == Verdict::NoGo || keys_ok == Some(false) || frames_ok == Some(false) || !kept_out;
    let overall = if failed {
        "NO-GO"
    } else if cost == Verdict::Go && keys_ok.is_some() && frames_ok.is_some() {
        "GO"
    } else {
        "INCONCLUSIVE"
    };
    let checked = |ok: Option<bool>| ok.map_or("NOT MEASURED", pass);
    report.verdict = if plan.synthetic {
        "VERDICT: none, synthetic run".into()
    } else {
        format!(
            "VERDICT: {overall}\n\
             - CPU, at most {LIMIT} % of one core more (D61): {cost:?}; one receiver {:+.3} ± {:.3}, \
             per receiver of {MANY} {:+.3} ± {:.3}\n\
             - key delay p99 at most 2 ms: {} ({})\n\
             - thumbnail misses at most 1 frame in 300: {} ({} of {})\n\
             - Windows' gestures kept out by a setting: {}",
            direct.mean,
            direct.half,
            amplified.mean,
            amplified.half,
            checked(keys_ok),
            p99.map_or("-".into(), |p| format!("{p:.3} ms")),
            checked(frames_ok),
            swipes.missed,
            swipes.frames,
            pass(kept_out),
        )
    };
    println!("{}", report.verdict);
    Ok(())
}

fn check_three_fingers(window: &Window, listener: &Listener, report: &mut Report) -> Result<()> {
    listener.register(true)?;
    window.say("Rest THREE fingers on the touchpad for a moment.");
    let end = Instant::now() + Duration::from_secs(30);
    let (mut reports, mut most) = (0, 0);
    while Instant::now() < end && most < 3 {
        rest(Duration::from_millis(20))?;
        while let Ok(event) = listener.events.try_recv() {
            match event {
                Event::Report(at, bytes) => {
                    reports += 1;
                    if reports <= 200 {
                        record(&mut report.data, at, &bytes);
                    }
                }
                Event::Frame(frame) => most = most.max(frame.fingers().count()),
            }
        }
    }
    listener.register(false)?;
    listener.drain();
    report.line(format!(
        "three-finger check: {reports} reports, at most {most} fingers decoded"
    ));
    if most < 3 {
        return Err(
            "three fingers were not decoded within 30 s; the reports are in the file".into(),
        );
    }
    window.say("Good, the touchpad reads. Lift your fingers.");
    rest(Duration::from_secs(2))
}

fn record(data: &mut String, at: i64, bytes: &[u8]) {
    let micros = at as i128 * 1_000_000 / i128::from(sys::qpc_frequency());
    let _ = writeln!(data, "{micros} {}", hex(bytes));
}

fn countdown(window: &Window, text: &str, plan: &Plan) -> Result<()> {
    if plan.synthetic {
        window.say(text);
        return Ok(());
    }
    for left in (1..=3).rev() {
        window.say(&format!("{text}\n\nStarting in {left}"));
        rest(Duration::from_secs(1))?;
    }
    Ok(())
}

/// The three conditions: no receiver, one, and [`MANY`].
const CONDITIONS: [usize; 3] = [0, 1, MANY];

struct Block {
    usage: cpu::Usage,
    moves: f64,
    /// Reports a second at the registered receiver that got the fewest.
    reports: f64,
}

fn block(plan: &Plan, helpers: &mut [Helper], receivers: usize) -> Result<Block> {
    let pids: Vec<u32> = helpers.iter().map(Helper::pid).collect();
    for (index, helper) in helpers.iter_mut().enumerate() {
        helper.register(index < receivers)?;
    }
    let mover = plan.synthetic.then(Mover::start);
    rest(plan.settle)?;
    let mut reports = Vec::new();
    for helper in &mut helpers[..receivers] {
        reports.push(helper.reports()?);
    }
    let moves = ui::MOVES.load(Ordering::Relaxed);
    let from = cpu::sample(&pids);
    rest(plan.block)?;
    let to = cpu::sample(&pids);
    let moved = ui::MOVES.load(Ordering::Relaxed) - moves;
    let mut seen = Vec::new();
    for (helper, before) in helpers.iter_mut().zip(reports) {
        seen.push(helper.reports()? - before);
    }
    let seen = seen.into_iter().min().unwrap_or(0);
    drop(mover);
    let usage = cpu::usage(&from, &to);
    Ok(Block {
        usage,
        moves: moved as f64 / usage.seconds,
        reports: seen as f64 / usage.seconds,
    })
}

/// Why a round does not count, if it does not.
fn flaw(round: &[Block; 3]) -> Option<&'static str> {
    let slowest = round.iter().map(|b| b.moves).fold(f64::MAX, f64::min);
    let fastest = round.iter().map(|b| b.moves).fold(0.0, f64::max);
    if slowest < MOVING {
        Some("the pointer stopped")
    } else if slowest < fastest * 0.75 {
        Some("the finger's pace changed too much")
    } else if round[1].reports < MOVING || round[2].reports < MOVING {
        Some("the receivers got no reports")
    } else if round[1].usage.helper <= 0.0 {
        // It was woken for every report: zero means the counter was not read.
        Some("the receiver's cycles read as zero")
    } else {
        None
    }
}

fn measure_cpu(
    plan: &Plan,
    window: &Window,
    helpers: &mut [Helper],
    report: &mut Report,
) -> Result<(Estimate, Estimate)> {
    countdown(
        window,
        "CPU measurement, about three and a half minutes.\n\nMove ONE finger in circles on the \
         touchpad, at a steady, easy pace, and keep going until the screen says stop.\nKeep the \
         pointer on this black screen.",
        plan,
    )?;
    report.line(
        "\n[cpu blocks] % of one core; receivers, moves/s, reports/s, busy (all processors), \
         receiver process, csrss, System, dwm, TSC MHz",
    );
    let mut rounds: Vec<[Block; 3]> = Vec::new();
    let mut repeats = 0;
    while rounds.len() < plan.rounds {
        window.say(&format!(
            "Keep circling ONE finger.\n\nRound {} of {}",
            rounds.len() + 1,
            plan.rounds
        ));
        // Each condition takes each place in the order equally often.
        let mut taken: [Option<Block>; 3] = [None, None, None];
        for step in 0..3 {
            let condition = (rounds.len() + repeats + step) % 3;
            taken[condition] = Some(block(plan, helpers, CONDITIONS[condition])?);
        }
        let round = taken.map(|b| b.expect("all three taken"));
        let flaw = if plan.synthetic { None } else { flaw(&round) };
        for (receivers, b) in CONDITIONS.iter().zip(&round) {
            let u = b.usage;
            report.line(format!(
                "round {:2} x{receivers}: {:6.1} {:6.1} {:8.3} {:7.3} {:7.3} {:7.3} {:7.3} {:6.0}{}",
                rounds.len() + 1,
                b.moves,
                b.reports,
                u.busy,
                u.helper,
                u.csrss,
                u.system,
                u.dwm,
                u.tsc_mhz,
                flaw.map_or(String::new(), |f| format!("  discarded: {f}")),
            ));
        }
        match flaw {
            None => rounds.push(round),
            Some(flaw) => {
                repeats += 1;
                if repeats > 12 {
                    return Err(format!("too many rounds discarded; the last: {flaw}").into());
                }
            }
        }
    }
    for helper in helpers.iter_mut() {
        helper.register(false)?;
    }

    let of =
        |f: &dyn Fn(&[Block; 3]) -> f64| Estimate::of(&rounds.iter().map(f).collect::<Vec<_>>());
    let direct = of(&|r| {
        // The helper's own process is zero when not registered.
        r[1].usage.helper - r[0].usage.helper + r[1].usage.csrss - r[0].usage.csrss
    });
    let amplified = of(&|r| (r[2].usage.busy - r[0].usage.busy) / MANY as f64);
    report.line("\n[cpu summary] mean of paired differences to no receiver, ± 95 % interval");
    let mut row = |name: &str, e: Estimate| {
        report.line(format!(
            "{name:40} {:+.3} ± {:.3}  (n = {})",
            e.mean, e.half, e.n
        ));
    };
    row("one receiver: its process + csrss", direct);
    row(
        "one receiver: its process alone",
        of(&|r| r[1].usage.helper),
    );
    row(
        "one receiver: csrss",
        of(&|r| r[1].usage.csrss - r[0].usage.csrss),
    );
    row(
        "one receiver: System",
        of(&|r| r[1].usage.system - r[0].usage.system),
    );
    row(
        "one receiver: dwm",
        of(&|r| r[1].usage.dwm - r[0].usage.dwm),
    );
    row(
        "one receiver: whole machine",
        of(&|r| r[1].usage.busy - r[0].usage.busy),
    );
    row("many receivers: whole machine, per one", amplified);
    let mean = |f: &dyn Fn(&[Block; 3]) -> f64| of(f).mean;
    report.line(format!(
        "reports/s with one finger: {:.1}; pointer moves/s: {:.1} / {:.1} / {:.1}",
        mean(&|r| r[1].reports),
        mean(&|r| r[0].moves),
        mean(&|r| r[1].moves),
        mean(&|r| r[2].moves),
    ));
    Ok((direct, amplified))
}

fn probe() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                // An unassigned key: no app acts on it.
                wVk: VIRTUAL_KEY(0xE8),
                dwFlags: flags,
                dwExtraInfo: input::PROBE,
                ..Default::default()
            },
        },
    };
    input::PROBE_SENT.store(sys::qpc(), Ordering::SeqCst);
    // SAFETY: two inputs and their size.
    unsafe {
        SendInput(
            &[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)],
            size_of::<INPUT>() as i32,
        )
    };
}

/// The p99 key delay in milliseconds with the registration on.
fn measure_keys(
    plan: &Plan,
    window: &Window,
    listener: &Listener,
    report: &mut Report,
) -> Result<Option<f64>> {
    window.say("Keep circling ONE finger.\n\nNow timing key presses (about 25 seconds).");
    if !input::send(listener.window, input::HOOK, 0) {
        return Err("cannot install the keyboard hook".into());
    }
    let mut delays = [Vec::new(), Vec::new()];
    let mut reports = 0;
    for block in 0..4 {
        let on = block % 2 == 1;
        listener.register(on)?;
        let mover = plan.synthetic.then(Mover::start);
        rest(plan.settle)?;
        if let Ok(mut d) = input::DELAYS.lock() {
            d.clear();
        }
        let before = input::REPORTS.load(Ordering::Relaxed);
        for _ in 0..plan.keys {
            probe();
            rest(Duration::from_millis(50))?;
        }
        drop(mover);
        reports += input::REPORTS.load(Ordering::Relaxed) - before;
        if let Ok(mut d) = input::DELAYS.lock() {
            let ms = 1000.0 / sys::qpc_frequency() as f64;
            delays[usize::from(on)].extend(d.drain(..).map(|t| t as f64 * ms));
        }
    }
    listener.register(false)?;
    listener.drain();
    input::send(listener.window, input::UNHOOK, 0);
    report.line("\n[key delay] injected key to hook on the receiving thread, ms");
    let mut p99 = None;
    for (name, samples) in ["off", "on"].iter().zip(&mut delays) {
        let p50 = percentile(samples, 50.0);
        let high = percentile(samples, 99.0);
        report.line(format!(
            "registration {name}: n = {}, p50 = {:.3}, p99 = {:.3}",
            samples.len(),
            p50.unwrap_or(f64::NAN),
            high.unwrap_or(f64::NAN)
        ));
        p99 = high;
    }
    report.line(format!(
        "reports while timing with the registration: {reports}"
    ));
    // Without reports the thread had nothing to delay a key with.
    Ok(p99.filter(|_| plan.synthetic || reports >= 500))
}

#[derive(Default)]
struct Swipes {
    frames: u64,
    missed: u64,
    lost: u64,
}

const PROMPTS: [(usize, Direction); 16] = {
    use Direction::*;
    [
        (3, Left),
        (3, Right),
        (3, Up),
        (3, Down),
        (4, Up),
        (3, Right),
        (3, Left),
        (3, Down),
        (3, Up),
        (4, Up),
        (3, Left),
        (3, Up),
        (3, Right),
        (3, Down),
        (4, Up),
        (4, Up),
    ]
};

fn record_swipes(
    plan: &Plan,
    window: &Window,
    source: HWND,
    listener: &Listener,
    width: i32,
    report: &mut Report,
) -> Result<Swipes> {
    countdown(
        window,
        "Stop circling.\n\nNow swipes, about a minute and a half. When the screen names a swipe, \
         do it once, at a normal pace, and lift your fingers.\nThe small picture follows your \
         fingers.",
        plan,
    )?;
    let thumbnail = Thumbnail::new(window, source)
        .map_err(|error| report.line(format!("no thumbnail: {error}")))
        .ok();
    if let Some(t) = &thumbnail {
        t.show(window, 0, 0);
    }
    let lost = ui::LOST.load(Ordering::Relaxed);
    if !plan.synthetic {
        listener.register(true)?;
    }
    let mut recogniser = Recogniser::default();
    let mut intervals = Vec::new();
    let mut right = 0;
    report.line("\n[swipes] asked -> recognised");
    for (number, &(fingers, direction)) in PROMPTS.iter().enumerate() {
        check_abort()?;
        window.say(&format!(
            "Swipe {} of {}\n\n{} fingers {}",
            number + 1,
            PROMPTS.len(),
            if fingers == 3 { "THREE" } else { "FOUR" },
            format!("{direction:?}").to_uppercase()
        ));
        let _ = writeln!(
            report.data,
            "# swipe {} {fingers} {direction:?}",
            number + 1
        );
        let mut synthetic = if plan.synthetic {
            synthetic::swipe(fingers, direction)
        } else {
            Vec::new()
        }
        .into_iter();
        let mut seen: Vec<Swipe> = Vec::new();
        let mut last_frame = Instant::now();
        let mut flushed: Option<i64> = None;
        let end = Instant::now() + plan.swipe;
        while Instant::now() < end {
            if let Some(frame) = synthetic.next() {
                input::send(listener.window, input::INJECT, &raw const frame as isize);
            }
            pump();
            loop {
                match listener.events.try_recv() {
                    Ok(Event::Report(at, bytes)) => record(&mut report.data, at, &bytes),
                    Ok(Event::Frame(frame)) => {
                        last_frame = Instant::now();
                        record_frame(&mut report.data, &frame);
                        seen.extend(recogniser.push(&frame, width));
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return Err("the input thread died".into()),
                }
            }
            // Lost a lift report: do not animate forever.
            if last_frame.elapsed() > Duration::from_millis(300) {
                recogniser = Recogniser::default();
            }
            match (recogniser.travel(), &thumbnail) {
                (Some((x, y)), Some(thumbnail)) => {
                    let scale = f64::from(window.width()) / f64::from(width);
                    thumbnail.show(window, (x * scale) as i32, (y * scale) as i32);
                    // One update per compositor frame, from the latest report.
                    // SAFETY: no arguments.
                    unsafe { DwmFlush() }?;
                    let now = sys::qpc();
                    if let Some(before) = flushed.replace(now) {
                        intervals.push((now - before) as f64);
                    }
                }
                _ => {
                    flushed = None;
                    wait(Duration::from_millis(5));
                }
            }
        }
        if let Some(t) = &thumbnail {
            t.show(window, 0, 0);
        }
        let ok = seen == [Swipe { fingers, direction }];
        right += usize::from(ok);
        report.line(format!(
            "{fingers} {direction:?} -> {}{}",
            if seen.is_empty() {
                "nothing".to_owned()
            } else {
                seen.iter()
                    .map(|s| format!("{} {:?}", s.fingers, s.direction))
                    .collect::<Vec<_>>()
                    .join(", ")
            },
            if ok { "" } else { "  (differs)" }
        ));
        window.say("...");
        rest(plan.pause)?;
    }
    if !plan.synthetic {
        listener.register(false)?;
    }
    listener.drain();
    report.line(format!("recognised as asked: {right} of {}", PROMPTS.len()));

    // A miss is a gap of more than one and a half of the usual frame.
    let period = percentile(&mut intervals.clone(), 50.0).unwrap_or(1.0);
    let missed = intervals
        .iter()
        .map(|i| (i / period).round().max(1.0) as u64 - 1)
        .sum();
    let swipes = Swipes {
        frames: intervals.len() as u64,
        missed,
        lost: ui::LOST.load(Ordering::Relaxed) - lost,
    };
    report.line(format!(
        "thumbnail: {} frames, {} missed, frame period {:.2} ms",
        swipes.frames,
        swipes.missed,
        period * 1000.0 / sys::qpc_frequency() as f64
    ));
    Ok(swipes)
}

/// A decoded frame, as test input for a recogniser.
fn record_frame(data: &mut String, frame: &Frame) {
    let _ = write!(data, "f {}", frame.scan_time);
    for c in &frame.contacts {
        let _ = write!(
            data,
            " {},{},{},{},{}",
            c.id,
            c.x,
            c.y,
            u8::from(c.tip),
            u8::from(c.confidence)
        );
    }
    data.push('\n');
}
