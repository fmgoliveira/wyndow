//! The whole session without a touchpad: windows, helper processes, counters,
//! key probes, thumbnail and the results file.

#![cfg(windows)]

use std::io::Write;
use std::process::Command;

#[test]
fn synthetic_session_writes_every_section() {
    let out = std::env::temp_dir().join(format!("touchpad-{}.txt", std::process::id()));
    let status = Command::new(env!("CARGO_BIN_EXE_spike-touchpad"))
        .args(["--synthetic", "--out"])
        .arg(&out)
        .status()
        .unwrap();
    let text = std::fs::read_to_string(&out).unwrap_or_default();
    // Not `println!`, which the test harness keeps: CI's log shows the file.
    let _ = std::io::stdout().write_all(text.as_bytes());
    let _ = std::fs::remove_file(&out);
    assert!(status.success());
    for wanted in [
        "VERDICT: none, synthetic run",
        "[cpu summary]",
        "registration on: n = ",
        "recognised as asked: 16 of 16",
        "thumbnail: ",
    ] {
        assert!(text.contains(wanted), "missing {wanted:?}");
    }
}
