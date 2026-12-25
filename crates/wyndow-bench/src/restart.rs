//! T42: after an exit and after a kill, every window is back on its workspace.

use std::collections::BTreeSet;
use std::process::Command;
use std::time::Duration;

use serde_json::Value;
use wyndow_platform::window::{self, Hwnd};

use crate::windows::TestWindows;
use crate::{CONFIG, Check, Wm, open_windows};

/// The harness's config with the record turned off, which also clears it.
fn forgetting() -> String {
    CONFIG.replace("general:\n", "general:\n  restore_workspaces: false\n")
}

/// Per workspace: whether it is shown and focused, its layout, and its windows
/// with their states.
type Picture = BTreeSet<(String, bool, bool, String, BTreeSet<(i64, String)>)>;

fn picture(wm: &Wm) -> Result<Picture, String> {
    let output = Command::new(&wm.exe)
        .args(["query", "workspaces"])
        .output()
        .map_err(|error| error.to_string())?;
    let reply: Value = serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let workspaces = reply["data"]["workspaces"]
        .as_array()
        .ok_or("no workspaces in the reply")?;
    Ok(workspaces
        .iter()
        .map(|workspace| {
            let windows = workspace["children"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|window| {
                    let handle = window["handle"].as_i64().unwrap_or_default();
                    (handle, text(&window["state"]["type"]))
                })
                .collect();
            (
                text(&workspace["name"]),
                workspace["isDisplayed"] == true,
                workspace["hasFocus"] == true,
                text(&workspace["layout"]),
                windows,
            )
        })
        .collect())
}

/// Windows of the displayed workspaces that cannot be seen.
fn cloaked(picture: &Picture) -> usize {
    picture
        .iter()
        .filter(|(_, displayed, ..)| *displayed)
        .flat_map(|(.., windows)| windows)
        .filter(|(handle, _)| window::is_cloaked(Hwnd(*handle as isize)))
        .count()
}

fn pause() {
    std::thread::sleep(Duration::from_millis(500));
}

pub fn run() -> Result<Vec<Check>, String> {
    let test = TestWindows::new()?;
    drop(Wm::start_with(&forgetting())?);
    let mut failures = 0;
    let mut check = |name: &str, passed: bool| {
        if !passed {
            println!("  failed: {name}");
            failures += 1;
        }
    };

    let mut wm = Wm::start_with(CONFIG)?;
    open_windows(&test, &mut wm, 3)?;
    // The hidden workspace scrolls: its layout kind must come back too.
    wm.command("toggle-layout scroll")?;
    wm.command("focus --workspace 2")?;
    open_windows(&test, &mut wm, 3)?;
    wm.command("set-floating")?;
    pause();
    let before = picture(&wm)?;
    let windows: usize = before.iter().map(|(.., windows)| windows.len()).sum();
    check("six windows are managed", windows == 6);
    check(
        "one of them floats",
        before
            .iter()
            .flat_map(|(.., windows)| windows)
            .filter(|(_, state)| state == "floating")
            .count()
            == 1,
    );
    drop(wm);

    let mut wm = Wm::start_with(CONFIG)?;
    pause();
    let after = picture(&wm)?;
    println!("  before {before:?}\n  after  {after:?}");
    check("the same after wm-exit", after == before);
    check("none left cloaked after wm-exit", cloaked(&after) == 0);

    wm.child.kill().map_err(|error| error.to_string())?;
    wm.child.wait().map_err(|error| error.to_string())?;
    drop(wm);
    let wm = Wm::start_with(CONFIG)?;
    pause();
    let after = picture(&wm)?;
    check("the same after a kill", after == before);
    check("none left cloaked after a kill", cloaked(&after) == 0);
    drop(wm);

    // Leave nothing for the scenarios that follow.
    drop(Wm::start_with(&forgetting())?);
    test.close_all()?;

    Ok(vec![Check {
        name: "windows lost their workspace over a restart",
        value: f64::from(failures),
        budget: 0.0,
        unit: "",
    }])
}
