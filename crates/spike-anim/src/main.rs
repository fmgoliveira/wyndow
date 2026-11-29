//! `spike-anim` (T02). Build with `cargo build --release -p spike-anim`.
//!
//! ```text
//! spike-anim source [--tool]
//! spike-anim backdrop
//! spike-anim load [--seconds 300]
//! spike-anim run --variant a|b --title <substring>
//!     [--to x,y,w,h] [--seconds 10] [--warm 30] [--released 30]
//!     [--no-cloak] [--shots <dir>] [--label <name>] [--out <file>]
//!     [--from x,y,w,h] [--backdrop] [--once] [--priority high]
//! ```
//!
//! `run` moves the target there and back once through a proxy (cold start,
//! cloaked content, pop at the end), then loops for `--seconds` twice (CPU and
//! memory, then missed frames), and samples memory with the devices warm and
//! after they are released. The window ends where it started.
//!
//! `--from` places the window first. `--backdrop` hides the rest of the monitor
//! and keeps the window on top, for clips. `--once` stops after there and back.
//! Rects are visible bounds in screen pixels. `load` keeps every logical
//! processor busy; `--priority high` raises the animating thread.

mod frames;
mod overlay;
mod proxy;
mod shot;
mod source;
mod spring;

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use spike_hooks::cloak::{Cloaker, cloaked_state};
use spike_hooks::{sys, win};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongW, IsIconic, IsZoomed, SW_RESTORE, ShowWindow, WS_EX_TOPMOST,
};
use windows::core::BOOL;

use overlay::Overlay;
use proxy::{Proxy, Variant};
use spring::{Leg, Rect};

/// What to undo on any exit: (window, its original outer rect).
static RESTORE: Mutex<Option<(isize, [i32; 4])>> = Mutex::new(None);

/// The window `--backdrop` made top-most, to be put back.
static RAISED: Mutex<Option<isize>> = Mutex::new(None);

fn restore() {
    if let Some(hwnd) = RAISED.lock().ok().and_then(|mut r| r.take()) {
        let _ = overlay::set_topmost(HWND(hwnd as *mut _), false);
    }
    let Some((hwnd, [left, top, right, bottom])) = RESTORE.lock().ok().and_then(|mut r| r.take())
    else {
        return;
    };
    let hwnd = HWND(hwnd as *mut _);
    if cloaked_state(hwnd) != 0
        && let Err(e) = Cloaker::new().and_then(|c| c.set(hwnd, false))
    {
        eprintln!("UNCLOAK FAILED ({e}); run `spike-hooks uncloak <title>`");
    }
    let _ = overlay::place(
        hwnd,
        RECT {
            left,
            top,
            right,
            bottom,
        },
    );
}

unsafe extern "system" fn on_console_close(_kind: u32) -> BOOL {
    restore();
    false.into()
}

struct Options {
    args: Vec<String>,
}

impl Options {
    fn get(&self, name: &str) -> Option<&str> {
        let i = self.args.iter().position(|a| a == name)?;
        self.args.get(i + 1).map(String::as_str)
    }

    fn number(&self, name: &str, default: f64) -> f64 {
        self.get(name)
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    }

    fn flag(&self, name: &str) -> bool {
        self.args.iter().any(|a| a == name)
    }
}

/// The target window and the arithmetic between its three rects: outer (what
/// `SetWindowPos` takes), frame (what is visible) and overlay coordinates.
struct Target {
    hwnd: HWND,
    area: RECT,
    /// Invisible border: left, top, right, bottom.
    inset: [i32; 4],
}

impl Target {
    fn new(hwnd: HWND) -> windows::core::Result<Self> {
        let outer = overlay::window_rect(hwnd)?;
        let frame = overlay::frame_rect(hwnd)?;
        Ok(Self {
            hwnd,
            area: overlay::work_area(hwnd),
            inset: [
                frame.left - outer.left,
                frame.top - outer.top,
                outer.right - frame.right,
                outer.bottom - frame.bottom,
            ],
        })
    }

    /// The visible rect now, in overlay coordinates.
    fn frame(&self) -> windows::core::Result<Rect> {
        let f = overlay::frame_rect(self.hwnd)?;
        Ok([
            f64::from(f.left - self.area.left),
            f64::from(f.top - self.area.top),
            f64::from(f.right - f.left),
            f64::from(f.bottom - f.top),
        ])
    }

    /// An overlay rect in screen coordinates.
    fn screen(&self, [x, y, w, h]: Rect) -> RECT {
        RECT {
            left: self.area.left + x as i32,
            top: self.area.top + y as i32,
            right: self.area.left + (x + w) as i32,
            bottom: self.area.top + (y + h) as i32,
        }
    }

    /// The part of the window the proxy shows, in window coordinates.
    fn source(&self) -> windows::core::Result<RECT> {
        let outer = overlay::window_rect(self.hwnd)?;
        let [l, t, r, b] = self.inset;
        Ok(RECT {
            left: l,
            top: t,
            right: outer.right - outer.left - r,
            bottom: outer.bottom - outer.top - b,
        })
    }

    /// One `SetWindowPos` that puts the visible bounds at `frame`.
    fn place(&self, frame: Rect) -> windows::core::Result<()> {
        let visible = self.screen(frame);
        let [l, t, r, b] = self.inset;
        overlay::place(
            self.hwnd,
            RECT {
                left: visible.left - l,
                top: visible.top - t,
                right: visible.right + r,
                bottom: visible.bottom + b,
            },
        )
    }
}

/// The middle half of a rect.
fn inner([x, y, w, h]: Rect) -> Rect {
    [x + w / 4.0, y + h / 4.0, w / 2.0, h / 2.0]
}

struct Run<'a> {
    target: Target,
    cloaker: Cloaker,
    variant: Variant,
    cloak: bool,
    shots: Option<&'a str>,
    overlay: Option<Overlay>,
    /// Whether the held proxy's content changed over 1.2 s.
    live: Option<bool>,
}

impl Run<'_> {
    /// One move: proxy up, window hidden and placed, animate, window shown,
    /// proxy down. Returns (milliseconds to the first frame, late updates).
    fn travel(
        &mut self,
        to: Rect,
        legs: &[Leg],
        shot: Option<&str>,
    ) -> Result<(f64, u32), Box<dyn std::error::Error>> {
        let from = self.target.frame()?;
        let start = sys::qpc();
        if self.overlay.is_none() {
            self.overlay = Some(Overlay::new(self.target.area)?);
        }
        let overlay = self.overlay.as_ref().map(|o| o.0).unwrap_or_default();
        let mut proxy = Proxy::new(
            self.variant,
            overlay,
            self.target.hwnd,
            self.target.source()?,
            from,
            [to[2], to[3]],
        )?;
        proxy.flush()?;
        let first_frame_ms = (sys::qpc() - start) as f64 * 1000.0 / sys::qpc_frequency() as f64;

        if self.cloak {
            self.cloaker.set(self.target.hwnd, true)?;
        }
        self.target.place(to)?;
        proxy.set_source(self.target.source()?)?;

        // A screenshot early in the animation, from another thread. Shots are
        // cropped to the proxy so they do not record the rest of the screen.
        let capture = shot.zip(self.shots).map(|(name, dir)| {
            let delay = legs.first().map_or(0.0, |l| l.duration / 8.0);
            let area = self.target.screen(inner(spring::sample(legs, delay)));
            let path = PathBuf::from(dir).join(format!("{name}-mid.bmp"));
            thread::spawn(move || {
                thread::sleep(Duration::from_secs_f64(delay));
                shot::save(area, &path)
            })
        });
        let late = proxy.animate(legs)?;
        if let Some(capture) = capture {
            capture.join().map_err(|_| "capture thread panicked")??;
        }
        proxy.flush()?;
        let held = shot.zip(self.shots).map(|(name, dir)| {
            (
                self.target.screen(inner(to)),
                PathBuf::from(dir).join(format!("{name}-held.bmp")),
                PathBuf::from(dir).join(format!("{name}-after.bmp")),
            )
        });
        if let Some((area, path, _)) = &held {
            // The window is still hidden: does the proxy keep changing?
            let first = shot::capture(*area);
            overlay::wait(Duration::from_millis(1200));
            let second = shot::capture(*area);
            self.live = Some(self.live.unwrap_or(false) || first != second);
            std::fs::write(path, second)?;
        }

        if self.cloak {
            println!(
                "  cloaked state during: {}",
                cloaked_state(self.target.hwnd)
            );
            self.cloaker.set(self.target.hwnd, false)?;
        }
        // Two composed frames with both on screen before the proxy goes.
        proxy.flush()?;
        proxy.flush()?;
        drop(proxy);
        if let Some((area, _, path)) = &held {
            overlay::wait(Duration::from_millis(100));
            shot::save(*area, path)?;
        }
        Ok((first_frame_ms, late))
    }
}

#[derive(Clone, Copy)]
struct Sample {
    private_ws: u64,
    commit: u64,
    dwm_private_ws: u64,
    cycles: u64,
    dwm_cycles: u64,
}

/// Private working set and commit of this process.
fn memory() -> (u64, u64) {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX2::default();
    // SAFETY: the size passed is the size of the buffer.
    let _ = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut counters).cast(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
        )
    };
    (
        counters.PrivateWorkingSetSize as u64,
        counters.PrivateUsage as u64,
    )
}

fn sample() -> Sample {
    // This process first, before the list of all processes allocates.
    let (private_ws, commit) = memory();
    let all = sys::processes();
    let me = all.iter().find(|p| p.pid == std::process::id());
    let dwm = all
        .iter()
        .filter(|p| p.name.eq_ignore_ascii_case("dwm.exe"))
        .max_by_key(|p| p.cycles);
    Sample {
        private_ws,
        commit,
        dwm_private_ws: dwm.map_or(0, |p| p.private_working_set),
        cycles: me.map_or(0, |p| p.cycles),
        dwm_cycles: dwm.map_or(0, |p| p.cycles),
    }
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// "during / warm / released" differences from the baseline, in MiB.
fn deltas(baseline: u64, values: [u64; 3]) -> String {
    values
        .map(|v| format!("{:+.2}", mib(v) - mib(baseline)))
        .join(" / ")
}

/// `x,y,w,h` in screen pixels, as overlay coordinates.
fn parse_rect(text: &str, area: RECT) -> Result<Rect, Box<dyn std::error::Error>> {
    let n: Vec<f64> = text.split(',').map(str::parse).collect::<Result<_, _>>()?;
    let [x, y, w, h]: Rect = n.try_into().map_err(|_| "a rect is x,y,w,h")?;
    Ok([x - f64::from(area.left), y - f64::from(area.top), w, h])
}

fn default_destination(from: Rect, area: RECT) -> Rect {
    let width = f64::from(area.right - area.left);
    let height = f64::from(area.bottom - area.top);
    // The half of the work area the window is not in.
    let x = if from[0] + from[2] / 2.0 < width / 2.0 {
        width / 2.0
    } else {
        0.0
    };
    [x, 0.0, (width / 2.0).floor(), height]
}

/// Spins one normal-priority thread per logical processor for `seconds`.
fn load(seconds: f64) {
    let end = std::time::Instant::now() + Duration::from_secs_f64(seconds);
    let count = thread::available_parallelism().map_or(1, |n| n.get());
    println!("load: {count} busy threads for {seconds} s");
    thread::scope(|scope| {
        for _ in 0..count {
            scope.spawn(move || {
                let mut x = 0u64;
                while std::time::Instant::now() < end {
                    for i in 0..100_000u64 {
                        x = std::hint::black_box(x.wrapping_add(i));
                    }
                }
            });
        }
    });
}

fn run(options: &Options) -> Result<(), Box<dyn std::error::Error>> {
    let variant = match options.get("--variant") {
        Some("a") => Variant::A,
        Some("b") => Variant::B,
        _ => return Err("--variant a|b".into()),
    };
    let title = options.get("--title").ok_or("--title <substring>")?;
    let hwnd = win::find(title, false)?;
    // SAFETY: plain queries on a window handle.
    if unsafe { IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() } {
        if options.get("--from").is_none() {
            return Err("the window is minimised or maximised: restore it or pass --from".into());
        }
        // SAFETY: plain window call.
        let _ = unsafe { ShowWindow(hwnd, SW_RESTORE) };
        overlay::wait(Duration::from_millis(500));
    }
    let seconds = options.number("--seconds", 10.0);
    let warm = options.number("--warm", 30.0);
    let released = options.number("--released", 30.0);
    let label = options
        .get("--label")
        .map_or_else(|| win::class(hwnd), str::to_owned);

    let original = overlay::window_rect(hwnd)?;
    if let Some(text) = options.get("--from") {
        // Screen pixels: an empty area makes overlay and screen coordinates equal.
        let mut screen = Target::new(hwnd)?;
        screen.area = RECT::default();
        screen.place(parse_rect(text, screen.area)?)?;
        overlay::wait(Duration::from_secs(1));
    }
    let target = Target::new(hwnd)?;
    let backdrop = match options.flag("--backdrop") {
        true => Some(overlay::Backdrop::new(target.area)?),
        false => None,
    };
    // SAFETY: plain query.
    let was_topmost = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0;
    if backdrop.is_some() && !was_topmost {
        overlay::set_topmost(hwnd, true)?;
        if let Ok(mut r) = RAISED.lock() {
            *r = Some(hwnd.0 as isize);
        }
    }
    if backdrop.is_some() {
        overlay::wait(Duration::from_secs(1));
    }
    let from = target.frame()?;
    let to = match options.get("--to") {
        Some(text) => parse_rect(text, target.area)?,
        None => default_destination(from, target.area),
    };

    let cloaker = Cloaker::new()?;
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        default_hook(info);
    }));
    // SAFETY: the handler is a static function.
    unsafe { SetConsoleCtrlHandler(Some(on_console_close), true)? };
    if let Ok(mut r) = RESTORE.lock() {
        *r = Some((
            hwnd.0 as isize,
            [original.left, original.top, original.right, original.bottom],
        ));
    }

    let period = proxy::frame_period_seconds()?;
    println!(
        "{label}: variant {variant:?}, {:.1} Hz, {from:?} -> {to:?}",
        1.0 / period
    );
    let cycles_per_ms = sys::cycles_per_ms();
    if options.get("--priority") == Some("high") {
        // SAFETY: the pseudo handle is the current thread.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST)? };
    }
    let mut run = Run {
        target,
        cloaker,
        variant,
        cloak: !options.flag("--no-cloak"),
        shots: options.get("--shots"),
        overlay: None,
        live: None,
    };
    if let Some(dir) = run.shots {
        std::fs::create_dir_all(dir)?;
    }

    let baseline = sample();

    // There and back once.
    let (cold_ms, _) = run.travel(to, &[Leg::new(from, to)], Some("there"))?;
    overlay::wait(Duration::from_secs(1));
    let reached = run.target.frame()?;
    let (second_ms, _) = run.travel(from, &[Leg::new(reached, from)], Some("back"))?;
    overlay::wait(Duration::from_secs(1));

    if let Some(live) = run.live {
        println!("{label}: content changed while hidden: {live}");
    }
    if options.flag("--once") {
        println!(
            "{label}: first frame {cold_ms:.1} ms, second {second_ms:.1} ms, reached {reached:?}"
        );
        restore();
        return Ok(());
    }
    // Shots wait over a second each, so leave them out of the loops.
    run.shots = None;

    // The loop: CPU and memory. The proxy swings between the two rects while
    // the window itself is placed once, at the destination.
    let legs = spring::legs(from, to, seconds);
    let total = spring::total(&legs);
    let during_sample = thread::spawn(move || {
        thread::sleep(Duration::from_secs_f64(total / 2.0));
        sample()
    });
    let (thread_before, before) = (sys::thread_cycles(), sample());
    let (_, late) = run.travel(to, &legs, None)?;
    let (thread_after, after) = (sys::thread_cycles(), sample());
    let during = during_sample.join().map_err(|_| "sampler panicked")?;

    // dwm.exe over the same time with nothing happening, to compare.
    let idle_before = sample();
    overlay::wait(Duration::from_secs_f64(total));
    let idle_after = sample();

    // The loop again, watched for missed frames.
    run.travel(from, &[Leg::new(to, from)], None)?;
    let watch = frames::Watch::start();
    run.travel(to, &legs, None)?;
    let count = watch.stop();
    run.travel(from, &[Leg::new(to, from)], None)?;

    overlay::wait(Duration::from_secs_f64(warm));
    let kept_warm = sample();

    run.overlay = None;
    overlay::wait(Duration::from_secs_f64(released));
    let after_release = sample();
    restore();

    let ms = |cycles: u64| cycles as f64 / cycles_per_ms;
    let percent = |cycles: u64| ms(cycles) / (total * 1000.0) * 100.0;

    let rows = [
        (
            "content changed while hidden (needs --shots)",
            run.live.map_or("not checked".to_owned(), |l| l.to_string()),
        ),
        ("cold start ms (first move)", format!("{cold_ms:.1}")),
        ("start ms (second move)", format!("{second_ms:.1}")),
        (
            "baseline MiB: private WS / commit",
            format!(
                "{:.2} / {:.2}",
                mib(baseline.private_ws),
                mib(baseline.commit)
            ),
        ),
        (
            "private WS delta MiB: during / warm / released",
            deltas(
                baseline.private_ws,
                [
                    during.private_ws,
                    kept_warm.private_ws,
                    after_release.private_ws,
                ],
            ),
        ),
        (
            "commit delta MiB: during / warm / released",
            deltas(
                baseline.commit,
                [during.commit, kept_warm.commit, after_release.commit],
            ),
        ),
        (
            "dwm.exe private WS delta MiB: during / warm / released",
            deltas(
                baseline.dwm_private_ws,
                [
                    during.dwm_private_ws,
                    kept_warm.dwm_private_ws,
                    after_release.dwm_private_ws,
                ],
            ),
        ),
        (
            "animating thread CPU, % of one core",
            format!("{:.2}", percent(thread_after - thread_before)),
        ),
        (
            "process CPU, % of one core",
            format!("{:.2}", percent(after.cycles - before.cycles)),
        ),
        (
            "dwm.exe CPU %: during / idle after",
            format!(
                "{:.2} / {:.2}",
                percent(after.dwm_cycles - before.dwm_cycles),
                percent(idle_after.dwm_cycles - idle_before.dwm_cycles)
            ),
        ),
        (
            "missed frames per 300 (composed / missed)",
            format!(
                "{:.2} ({} / {})",
                count.missed_per_300(),
                count.frames,
                count.missed
            ),
        ),
        (
            "late updates by the animating thread (variant A)",
            late.to_string(),
        ),
    ];
    let mut report = format!(
        "## {label}, variant {variant:?}{} ({:.1} Hz, loop {total:.1} s)\n\n| measure | value |\n|---|---|\n",
        if run.cloak { "" } else { ", not cloaked" },
        1.0 / period
    );
    for (name, value) in rows {
        report += &format!("| {name} | {value} |\n");
    }
    println!("{report}");
    if let Some(path) = options.get("--out") {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        writeln!(file, "{report}")?;
    }
    Ok(())
}

fn main() {
    // SAFETY: called before any window exists.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let options = Options {
        args: std::env::args().skip(1).collect(),
    };
    let result = match options.args.first().map(String::as_str) {
        Some("source") => source::run(options.flag("--tool")).map_err(Into::into),
        Some("run") => run(&options),
        Some("load") => {
            load(options.number("--seconds", 300.0));
            Ok(())
        }
        Some("backdrop") => overlay::cover().map_err(Into::into),
        _ => Err("usage: see the top of main.rs".into()),
    };
    restore();
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
