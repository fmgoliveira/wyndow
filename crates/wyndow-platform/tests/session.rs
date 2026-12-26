//! T42: the session record. It touches only a file of its own.

#![cfg(windows)]

use wyndow_core::session::{SavedWindow, SavedWorkspace, Session, hash};
use wyndow_platform::session::Record;
use wyndow_platform::window::Hwnd;

fn sample() -> Session {
    Session {
        workspaces: vec![SavedWorkspace {
            name: hash("1"),
            monitor: hash("DISPLAY1"),
            displayed: true,
            focused: true,
            scroll: true,
            toggled: true,
            scratchpad: false,
        }],
        windows: (1..=3)
            .map(|n| SavedWindow {
                hwnd: Hwnd(n),
                pid: 10 + n as u32,
                started: 1000 + n as u64,
                workspace: hash("1"),
                order: n as u16,
                floating: n == 2,
                sticky: n == 3,
            })
            .collect(),
    }
}

#[test]
fn the_record_round_trips_and_survives_being_reopened() {
    let folder = std::env::temp_dir().join(format!("wyndow-session-{}", std::process::id()));
    let path = folder.join("session.bin");
    let _ = std::fs::remove_file(&path);

    // Clearing what is not there creates nothing.
    Record::new(path.clone()).clear();
    assert!(!path.exists());

    let mut session = sample();
    let mut record = Record::new(path.clone());
    assert!(record.read().is_empty());
    record.write(&session);
    drop(record);

    let mut record = Record::new(path.clone());
    let read = record.read();
    assert_eq!(read.workspaces, session.workspaces);
    assert_eq!(read.windows, session.windows);

    // A window gone, and one without an identity yet, leave the record.
    session.windows.remove(0);
    session.windows[0].pid = 0;
    record.write(&session);
    assert_eq!(record.read().windows, session.windows[1..]);

    record.clear();
    drop(record);
    assert!(Record::new(path.clone()).read().is_empty());

    // Another format reads as empty.
    let mut record = Record::new(path.clone());
    record.write(&sample());
    drop(record);
    let mut bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes.len(), 16 * 1024);
    bytes[..4].copy_from_slice(b"WYS9");
    std::fs::write(&path, bytes).unwrap();
    assert!(Record::new(path.clone()).read().is_empty());

    let _ = std::fs::remove_dir_all(folder);
}
