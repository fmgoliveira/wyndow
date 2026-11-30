//! Behaviour of milestone M2 on real windows: minimum sizes, presel, rotate,
//! hot reload and window effects. Each check counts what went wrong.

use std::time::{Duration, Instant};

use wyndow_core::geom::Rect;
use wyndow_platform::window::{self, Hwnd};

use crate::windows::TestWindows;
use crate::{CONFIG, Check, Wm};

/// Added to the harness's config, then taken away again.
const DRESSED: &str = "
window_effects:
  other_windows:
    hide_title_bar: { enabled: true }
    transparency: { enabled: true, opacity: 90% }
";

fn visual(hwnd: Hwnd) -> Result<Rect, String> {
    window::frame_bounds(hwnd)
        .map(|frame| frame.visual)
        .ok_or_else(|| "a test window is gone".into())
}

/// Whether `ready` comes true within `limit`, and how long it took.
fn within(limit: Duration, mut ready: impl FnMut() -> bool) -> Option<Duration> {
    let started = Instant::now();
    while started.elapsed() < limit {
        if ready() {
            return Some(started.elapsed());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    None
}

fn captioned(hwnd: Hwnd) -> bool {
    window::styles(hwnd).caption()
}

fn layered(hwnd: Hwnd) -> bool {
    wyndow_platform::dwm::is_layered(hwnd)
}

pub fn run() -> Result<Vec<Check>, String> {
    let test = TestWindows::new()?;
    let wm = Wm::start_with(CONFIG)?;
    let mut failures = Vec::new();
    let mut check = |name: &str, passed: bool| {
        if !passed {
            println!("  failed: {name}");
            failures.push(name.to_owned());
        }
    };
    let second = Duration::from_secs(1);

    let first = test.open(false)?;
    check(
        "the first window is tiled",
        within(second, || visual(first).is_ok_and(|r| r.w > 640)).is_some(),
    );
    let area = visual(first)?;
    check(
        "a settled window has the focus",
        within(second, || window::foreground() == first).is_some(),
    );

    wm.command("presel --direction right")?;
    let wide = area.w * 7 / 10;
    let large = test.open_min(wide)?;
    let beside = within(second, || {
        let (Ok(a), Ok(b)) = (visual(first), visual(large)) else {
            return false;
        };
        // The minimum is of the whole window, invisible borders included. It
        // is first placed where it overflows; the split then moves.
        b.x >= a.right()
            && b.right() <= area.right()
            && window::window_rect(large).is_some_and(|r| r.w >= wide)
    });
    println!("  {:?} and {:?}", visual(first)?, visual(large)?);
    check(
        "presel right, and a minimum size moves the split without overlap",
        beside.is_some(),
    );

    wm.command("rotate")?;
    check(
        "rotate stacks them",
        within(second, || {
            let (Ok(a), Ok(b)) = (visual(first), visual(large)) else {
                return false;
            };
            a.x == b.x && b.y >= a.bottom()
        })
        .is_some(),
    );

    let gap = || Ok::<_, String>(visual(large)?.y - visual(first)?.bottom());
    let path = std::env::temp_dir().join("wyndow-bench-config.yaml");
    let write = |text: &str| std::fs::write(&path, text).map_err(|error| error.to_string());
    let wider = CONFIG.replace("inner_gap: 4px", "inner_gap: 24px");
    let before = gap()?;
    write(&wider)?;
    let reloaded = within(Duration::from_secs(2), || gap().is_ok_and(|g| g > before));
    let reload_ms = reloaded.map_or(f64::INFINITY, |time| time.as_secs_f64() * 1000.0);

    let applied = gap()?;
    write("gaps: { inner_gap: wide }")?;
    std::thread::sleep(Duration::from_millis(400));
    check("a bad file changes nothing", gap()? == applied);
    check("and Wyndow still answers", wm.command("wm-redraw").is_ok());

    write(&format!("{wider}{DRESSED}"))?;
    // `large` is focused; `first` is the other window.
    check(
        "other windows lose their title bar and turn translucent",
        within(second, || !captioned(first) && layered(first)).is_some(),
    );
    check("the focused one keeps its title bar", captioned(large));

    drop(wm);
    check(
        "exit gives title bars and opacity back",
        within(second, || {
            [first, large]
                .iter()
                .all(|hwnd| captioned(*hwnd) && !layered(*hwnd))
        })
        .is_some(),
    );
    test.close_all()?;

    Ok(vec![
        Check {
            name: "M2 behaviour checks failed",
            value: failures.len() as f64,
            budget: 0.0,
            unit: "",
        },
        Check {
            name: "config saved to re-laid out",
            value: reload_ms,
            budget: 200.0,
            unit: "ms",
        },
    ])
}
