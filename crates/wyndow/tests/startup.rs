//! T43 and T44 on a real desktop: the first run, a broken config at start, the
//! toast, the fix, and the message box. Run with `--ignored`, with no other window manager running.
//! Pictures go to `target/startup`.

#![cfg(windows)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use wyndow_core::session::{SavedWorkspace, Session, hash};
use wyndow_platform::session::Record;
use wyndow_platform::window::{self, Hwnd};

const WYNDOW: &str = env!("CARGO_BIN_EXE_wyndow");
const BROKEN: &str = "gaps: { inner_gap: wide }\n";

/// A config that leaves every window on the desktop alone.
fn config(workspace: &str) -> String {
    format!(
        "workspaces: [{{ name: \"{workspace}\", keep_alive: true }}]\n\
         animations: {{ enabled: false }}\n\
         window_rules:\n  - commands: [ignore]\n    match:\n      \
         - window_process: {{ not_equals: wyndow-nothing }}\n"
    )
}

/// The harness may sleep while it waits; the measured process never does.
fn within(what: &str, mut ready: impl FnMut() -> bool) {
    let started = Instant::now();
    while !ready() {
        assert!(started.elapsed() < Duration::from_secs(10), "no {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

struct Home {
    root: PathBuf,
}

impl Home {
    fn command(&self) -> Command {
        let mut command = Command::new(WYNDOW);
        command
            .env("USERPROFILE", &self.root)
            .env("LOCALAPPDATA", self.root.join("local"))
            .env_remove("WYNDOW_CONFIG")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    fn config(&self) -> PathBuf {
        self.root.join(".config/wyndow/config.yaml")
    }

    fn copies(&self) -> Vec<String> {
        fs::read_dir(self.root.join("local/wyndow"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                let name = path.file_name().unwrap().to_string_lossy();
                name.starts_with("last-good-") && name.ends_with(".yaml")
            })
            .filter_map(|path| fs::read_to_string(path).ok())
            .collect()
    }

    fn start(&self) -> Running<'_> {
        let child = self.command().spawn().unwrap();
        within("answer on the pipe", || self.workspaces().is_some());
        Running { home: self, child }
    }

    fn workspaces(&self) -> Option<String> {
        let output = self
            .command()
            .args(["query", "workspaces"])
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn monitors(&self) -> String {
        let output = self
            .command()
            .args(["query", "monitors"])
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn has_workspace(&self, name: &str) -> bool {
        self.workspaces()
            .is_some_and(|reply| reply.contains(&format!("\"name\":\"{name}\"")))
    }
}

struct Running<'a> {
    home: &'a Home,
    child: Child,
}

impl Running<'_> {
    fn toasts(&self) -> usize {
        window::enum_top_level()
            .into_iter()
            .filter(|hwnd| {
                window::process_id(*hwnd) == self.child.id()
                    && window::is_visible(*hwnd)
                    && window::class_name(*hwnd) == "wyndow.sign"
            })
            .count()
    }

    fn exit(mut self) {
        let status = self
            .home
            .command()
            .args(["command", "wm-exit"])
            .status()
            .unwrap();
        assert!(status.success());
        within("exit", || self.child.try_wait().unwrap().is_some());
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        // Only after a failed assertion is there anything left to stop.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn shot(name: &str) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/startup");
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join(format!("{name}.png"));
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms,System.Drawing
         $area = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
         $picture = [System.Drawing.Bitmap]::new($area.Width, $area.Height)
         $drawing = [System.Drawing.Graphics]::FromImage($picture)
         $drawing.CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
         $picture.Save('{}')",
        file.display()
    );
    let status = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .status()
        .unwrap();
    assert!(status.success(), "no screenshot");
}

fn message_box() -> Option<Hwnd> {
    window::enum_top_level().into_iter().find(|hwnd| {
        window::is_visible(*hwnd)
            && window::class_name(*hwnd) == "#32770"
            && window::title(*hwnd) == "Wyndow"
    })
}

/// An empty user folder gets the example config, and a toast says so.
fn first_run() {
    let home = Home {
        root: std::env::temp_dir().join(format!("wyndow-first-{}", std::process::id())),
    };
    let _ = fs::remove_dir_all(&home.root);
    fs::create_dir_all(&home.root).unwrap();
    let running = home.start();
    let written = fs::read_to_string(home.config()).unwrap();
    assert_eq!(written, wyndow_core::config::path::EXAMPLE);
    within("first-run toast", || running.toasts() == 1);
    shot("toast-first-run");
    // Only the example has a workspace 9.
    let status = home
        .command()
        .args(["command", "focus", "--workspace", "9"])
        .status()
        .unwrap();
    assert!(status.success());
    assert!(home.has_workspace("9"));
    // The timed toast goes by itself.
    within("toast to go", || running.toasts() == 0);
    running.exit();
    fs::remove_dir_all(&home.root).unwrap();
}

/// One test: the manager is single-instance and its pipe has one name.
#[test]
#[ignore = "starts the window manager on the desktop"]
fn first_run_broken_config_and_message_box() {
    first_run();
    let home = Home {
        root: std::env::temp_dir().join(format!("wyndow-startup-{}", std::process::id())),
    };
    let _ = fs::remove_dir_all(&home.root);
    fs::create_dir_all(home.config().parent().unwrap()).unwrap();

    // On the defaults the record of the user's workspaces stays as it is, until
    // a config loads (T42).
    let record = home.root.join("local/wyndow/session.bin");
    Record::new(record.clone()).write(&Session {
        workspaces: vec![SavedWorkspace {
            name: hash("mine"),
            monitor: hash("gone"),
            displayed: true,
            ..SavedWorkspace::default()
        }],
        windows: Vec::new(),
    });
    let kept = fs::read(&record).unwrap();
    fs::write(home.config(), BROKEN).unwrap();
    let running = home.start();
    // The toast comes after the first layout, when the record is written.
    within("toast on the defaults", || running.toasts() == 1);
    assert!(home.workspaces().is_some());
    assert!(
        fs::read(&record).unwrap() == kept,
        "written on the defaults"
    );
    fs::write(home.config(), config("alpha")).unwrap();
    within("record once a config loads", || {
        fs::read(&record).unwrap() != kept
    });
    // T50: what `bind_to_monitor` matches is there to copy.
    let monitors = home.monitors();
    println!("{monitors}");
    assert!(monitors.contains(r#""internal":"#), "{monitors}");
    assert!(monitors.contains(r#""id":"\\\\?\\DISPLAY"#), "{monitors}");
    running.exit();
    fs::remove_dir_all(home.root.join("local")).unwrap();

    // Broken with no copy: the defaults, and the toast.
    fs::write(home.config(), BROKEN).unwrap();
    let running = home.start();
    within("toast on the defaults", || running.toasts() == 1);
    assert!(home.copies().is_empty());
    shot("toast-defaults");
    running.exit();

    // A good start keeps a copy.
    fs::write(home.config(), config("alpha")).unwrap();
    let running = home.start();
    within("last good copy", || home.copies() == [config("alpha")]);
    assert_eq!(running.toasts(), 0);
    running.exit();

    // Broken with a copy: the copy's workspaces, until the file is fixed.
    fs::write(home.config(), BROKEN).unwrap();
    let running = home.start();
    assert!(home.has_workspace("alpha"));
    within("toast on the copy", || running.toasts() == 1);
    // Longer than a timed toast lasts.
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(running.toasts(), 1, "the toast must stay");
    shot("toast-last-good");

    // A second start says no on stderr, and no box holds it up.
    let mut second = home.command().spawn().unwrap();
    within("second instance to leave", || {
        second.try_wait().unwrap().is_some()
    });
    assert!(message_box().is_none());

    let mut events = home
        .command()
        .args(["subscribe", "config_reloaded"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let (lines, received) = mpsc::channel();
    let output = BufReader::new(events.stdout.take().unwrap());
    std::thread::spawn(move || {
        for line in output.lines().map_while(Result::ok) {
            let _ = lines.send(line);
        }
    });
    let next = || received.recv_timeout(Duration::from_secs(10)).unwrap();
    next(); // The reply to the subscription.

    fs::write(home.config(), config("gamma")).unwrap();
    let event = next();
    assert!(
        event.contains("config_reloaded") && event.contains("\"ok\":true"),
        "{event}"
    );
    within("toast to go", || running.toasts() == 0);
    within("new copy", || home.copies() == [config("gamma")]);
    // A reload does not open new workspaces, but the new one can be focused.
    let status = home
        .command()
        .args(["command", "focus", "--workspace", "gamma"])
        .status()
        .unwrap();
    assert!(status.success());
    assert!(home.has_workspace("gamma"));
    let _ = events.kill();
    let _ = events.wait();
    running.exit();

    // With nothing to read stderr, a failure that cannot be got past shows a
    // box. `wscript` has no console and hands down no handles.
    let script = home.root.join("launch.vbs");
    fs::write(
        &script,
        format!("CreateObject(\"WScript.Shell\").Run \"\"\"{WYNDOW}\"\" --nonsense\", 1, False\n"),
    )
    .unwrap();
    let status = Command::new("wscript")
        .arg("//B")
        .arg(&script)
        .status()
        .unwrap();
    assert!(status.success());
    within("message box", || message_box().is_some());
    shot("message-box");
    let process = window::process_id(message_box().unwrap());
    let status = Command::new("taskkill")
        .args(["/F", "/PID", &process.to_string()])
        .status()
        .unwrap();
    assert!(status.success());

    fs::remove_dir_all(&home.root).unwrap();
}
