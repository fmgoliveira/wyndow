//! The pipe server and the restore record. Neither opens a window.

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};

use wyndow_core::geom::Rect;
use wyndow_platform::pipe::{self, Incoming};
use wyndow_platform::{process, restore, wait, window};

/// The server echoes each line; two clients, one after another, on one thread.
#[test]
fn pipe_round_trips_lines() {
    let name = format!(r"\\.\pipe\wyndow-test-{}", std::process::id());
    let (outbox, setup) = pipe::channel().unwrap();
    let (ready, started) = std::sync::mpsc::channel();
    let (closed_sender, closed) = std::sync::mpsc::channel();
    let server_name = name.clone();
    let server = std::thread::spawn(move || {
        let mut registry = wait::Registry::default();
        pipe::serve(
            &mut registry,
            setup,
            &server_name,
            Box::new(move |incoming| match incoming {
                Incoming::Line(client, line) => outbox.send(client, line.into_bytes()),
                Incoming::Closed(client) => {
                    let _ = closed_sender.send(client);
                }
            }),
        )
        .unwrap();
        ready.send(process::current_thread_id()).unwrap();
        wait::run(registry).unwrap();
    });
    let thread = started.recv().unwrap();

    for round in 0..40 {
        let mut client = loop {
            match OpenOptions::new().read(true).write(true).open(&name) {
                Ok(client) => break client,
                Err(error) => {
                    assert!(pipe::wait_for_instance(&name, 2000), "{round}: {error}");
                }
            }
        };
        let long = "x".repeat(10_000);
        client
            .write_all(format!("first {round}\nsecond\n{long}\n").as_bytes())
            .unwrap();
        let mut lines = BufReader::new(client).lines();
        assert_eq!(lines.next().unwrap().unwrap(), format!("first {round}"));
        assert_eq!(lines.next().unwrap().unwrap(), "second");
        assert_eq!(lines.next().unwrap().unwrap(), long);
        drop(lines);
        closed
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
    }

    assert!(process::post_quit(thread));
    server.join().unwrap();
}

#[test]
fn restore_record_keeps_and_forgets_windows() {
    let path = std::env::temp_dir().join(format!("wyndow-restore-{}.bin", std::process::id()));
    let _ = std::fs::remove_file(&path);
    // The desktop window: it exists, and nothing here changes it.
    let desktop = window::desktop();
    let rect = Rect::new(-1920, 5, 800, 600);
    {
        let mut guard = restore::Guard::open(&path).unwrap();
        assert!(guard.manage(desktop, rect));
        let entry = guard.entry(desktop).unwrap();
        assert_eq!((entry.original, entry.cloaked), (rect, false));
    }
    // It outlives the process that wrote it.
    let entries = restore::entries(&path).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].hwnd, desktop);
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 4096);
    // Nothing was hidden, so nothing is shown, and the record empties.
    assert_eq!(restore::restore_all(&path).unwrap(), 0);
    assert!(restore::entries(&path).unwrap().is_empty());
    let mut guard = restore::Guard::open(&path).unwrap();
    assert!(guard.manage(desktop, rect));
    guard.unmanage(desktop);
    assert!(restore::entries(&path).unwrap().is_empty());
    drop(guard);
    std::fs::remove_file(&path).unwrap();
}
