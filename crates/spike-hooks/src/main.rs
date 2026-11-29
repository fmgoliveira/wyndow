//! `spike-hooks` (T03). Build with `cargo build --release -p spike-hooks`.
//!
//! ```text
//! spike-hooks run <label> [--minutes 10] [--delay 10] [--out file]
//! spike-hooks cloak <title substring> [--seconds 30]
//! spike-hooks uncloak <title substring>
//! spike-hooks etl <trace.etl> <tid,tid,...> [--seconds 600]
//! ```

use std::io::Write;
use std::sync::atomic::{AtomicIsize, Ordering::SeqCst};
use std::thread;
use std::time::Duration;

use spike_hooks::cloak::{Cloaker, cloaked_state};
use spike_hooks::{etl, hooks, win};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::core::BOOL;

/// The window currently cloaked, so every exit path can put it back.
static CLOAKED: AtomicIsize = AtomicIsize::new(0);

fn restore() {
    let hwnd = CLOAKED.swap(0, SeqCst);
    if hwnd != 0 {
        match Cloaker::new().and_then(|c| c.set(HWND(hwnd as *mut _), false)) {
            Ok(()) => eprintln!("uncloaked"),
            Err(e) => eprintln!("UNCLOAK FAILED ({e}); run `spike-hooks uncloak <title>`"),
        }
    }
}

unsafe extern "system" fn on_console_close(_kind: u32) -> BOOL {
    restore();
    false.into()
}

fn option(args: &[String], name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    args.get(i + 1).cloned()
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let target = args.get(1).ok_or("usage: see the top of main.rs")?;
    match args[0].as_str() {
        "run" => {
            let number = |name, default: f64| {
                option(&args, name)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(default)
            };
            let report = hooks::run(
                target,
                number("--minutes", 10.0),
                number("--delay", 10.0) as u64,
            );
            println!("{report}");
            if let Some(path) = option(&args, "--out") {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .and_then(|mut f| writeln!(f, "{report}"))
                    .map_err(|e| e.to_string())?;
            }
        }
        "cloak" => {
            let hwnd = win::find(target, false)?;
            let seconds = option(&args, "--seconds")
                .and_then(|v| v.parse().ok())
                .unwrap_or(30);
            let cloaker = Cloaker::new().map_err(|e| e.to_string())?;
            let default_hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                restore();
                default_hook(info);
            }));
            // SAFETY: the handler is a static function.
            unsafe { SetConsoleCtrlHandler(Some(on_console_close), true) }
                .map_err(|e| e.to_string())?;
            CLOAKED.store(hwnd.0 as isize, SeqCst);
            cloaker.set(hwnd, true).map_err(|e| e.to_string())?;
            println!(
                "cloaked {:?} ({}), DWMWA_CLOAKED = {}. Check the taskbar and Alt-Tab; \
                 uncloaking in {seconds} s.",
                win::title(hwnd),
                win::class(hwnd),
                cloaked_state(hwnd),
            );
            thread::sleep(Duration::from_secs(seconds));
            restore();
            println!("DWMWA_CLOAKED = {}", cloaked_state(hwnd));
        }
        "uncloak" => {
            let hwnd = win::find(target, true)?;
            Cloaker::new()
                .and_then(|c| c.set(hwnd, false))
                .map_err(|e| e.to_string())?;
            println!("DWMWA_CLOAKED = {}", cloaked_state(hwnd));
        }
        "etl" => {
            let tids = args
                .get(2)
                .ok_or("etl <trace.etl> <tid,tid,...>")?
                .split(',')
                .map(str::parse)
                .collect::<Result<_, _>>()
                .map_err(|e| format!("thread ids: {e}"))?;
            let seconds = option(&args, "--seconds")
                .and_then(|v| v.parse().ok())
                .unwrap_or(600.0);
            for (tid, rate) in etl::count(target, tids, seconds)? {
                println!("thread {tid}: {rate:.3} wakeups/s");
            }
        }
        other => return Err(format!("unknown subcommand {other:?}")),
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
