//! T04: open Notepad, read it, place it with a batch and read the rect back.
//!
//! Ignored by default because it opens a window on the desktop, and a running
//! window manager would move it: `cargo test -p wyndow-platform -- --ignored`.

use std::time::{Duration, Instant};

use wyndow_core::geom::Rect;
use wyndow_platform::window::{self, Hwnd};
use wyndow_platform::{monitor, place::Batch};

fn notepads() -> Vec<Hwnd> {
    window::enum_top_level()
        .into_iter()
        .filter(|hwnd| {
            window::is_visible(*hwnd)
                && window::process_name(window::process_id(*hwnd))
                    .is_some_and(|name| name.eq_ignore_ascii_case("notepad"))
                && window::class_name(*hwnd).eq_ignore_ascii_case("notepad")
        })
        .collect()
}

/// Waits for a condition on another process's window, which has no event we
/// could block on from a test.
fn wait_for<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "opens Notepad on the desktop"]
fn notepad_is_read_and_placed() {
    monitor::set_dpi_aware();
    let before = notepads();
    let mut child = std::process::Command::new("notepad.exe")
        .spawn()
        .expect("start notepad");
    let hwnd = wait_for("a new Notepad window", || {
        notepads().into_iter().find(|hwnd| !before.contains(hwnd))
    });

    assert_eq!(window::class_name(hwnd), "Notepad");
    assert!(window::title(hwnd).contains("Notepad"));
    let pid = window::process_id(hwnd);
    let start = Instant::now();
    for _ in 0..100 {
        std::hint::black_box(window::process_name(pid));
    }
    println!("process_name: {:?} on average", start.elapsed() / 100);

    // Let it finish appearing: its frame settles after the open animation.
    std::thread::sleep(Duration::from_millis(500));
    let area = monitor::monitors()
        .into_iter()
        .find(|monitor| monitor.primary)
        .expect("a primary monitor");
    println!("dpi {}", area.dpi);
    let target = Rect::new(area.work_area.x + 100, area.work_area.y + 80, 900, 600);
    let mut batch = Batch::new();
    assert!(batch.push(hwnd, target).is_some());
    batch.apply(|_| {});
    let visual = wait_for("the rect", || {
        let visual = window::frame_bounds(hwnd)?.visual;
        let close = |a: i32, b: i32| (a - b).abs() <= 1;
        (close(visual.x, target.x)
            && close(visual.y, target.y)
            && close(visual.w, target.w)
            && close(visual.h, target.h))
        .then_some(visual)
    });
    println!("target {target:?}, visual {visual:?}");
    // Already there: skipped.
    if visual == target {
        assert!(batch.push(hwnd, target).is_none());
    }

    window::close(hwnd);
    wait_for("Notepad to close", || (!window::exists(hwnd)).then_some(()));
    let _ = child.kill();
    let _ = child.wait();
}
