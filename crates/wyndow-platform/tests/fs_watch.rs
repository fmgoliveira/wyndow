//! The config watch on a real folder.

use std::time::Duration;

use wyndow_platform::{fs_watch, process, wait};

#[test]
fn reports_writes_and_renames_into_place_once() {
    let folder = std::env::temp_dir().join(format!("wyndow-watch-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("config.yaml");
    std::fs::write(&file, "a").unwrap();

    let (changed, changes) = crossbeam_channel::unbounded();
    let (ready, started) = crossbeam_channel::bounded(1);
    let watched = file.clone();
    let thread = std::thread::spawn(move || {
        let mut registry = wait::Registry::default();
        fs_watch::watch(
            &mut registry,
            &watched,
            Duration::from_millis(100),
            move || {
                let _ = changed.send(());
            },
        )
        .unwrap();
        // Make the queue before anyone posts to it.
        wait::ensure_queue();
        ready.send(process::current_thread_id()).unwrap();
        wait::run(registry).unwrap();
    });
    let id = started.recv().unwrap();
    let quiet = Duration::from_millis(400);
    let soon = Duration::from_secs(2);

    std::fs::write(folder.join("other.yaml"), "x").unwrap();
    assert!(changes.recv_timeout(quiet).is_err(), "another file");

    // Several writes in a row are one change.
    for text in ["b", "c", "d"] {
        std::fs::write(&file, text).unwrap();
    }
    changes.recv_timeout(soon).expect("a write");
    assert!(changes.recv_timeout(quiet).is_err(), "reported once");

    // As VS Code and others save: a temporary file renamed over the real one.
    let temporary = folder.join("config.yaml.tmp");
    std::fs::write(&temporary, "e").unwrap();
    std::fs::rename(&temporary, &file).unwrap();
    changes.recv_timeout(soon).expect("a rename");

    assert!(process::post_quit(id));
    thread.join().unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
}
