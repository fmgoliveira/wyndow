//! `wyndow command|query|subscribe`: a pipe client of the running instance.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::process::ExitCode;

use serde_json::{Value, json};
use wyndow_platform::pipe;

fn connect() -> std::io::Result<File> {
    // ERROR_PIPE_BUSY: every instance is taken for a moment.
    const BUSY: i32 = 231;
    loop {
        match OpenOptions::new().read(true).write(true).open(pipe::NAME) {
            Err(error)
                if error.raw_os_error() == Some(BUSY)
                    && pipe::wait_for_instance(pipe::NAME, 2000) => {}
            result => return result,
        }
    }
}

fn fail(message: &str) -> ExitCode {
    let _ = writeln!(std::io::stderr(), "{message}");
    ExitCode::FAILURE
}

/// Sends one request and prints the reply; with `stream`, then every event.
fn request(body: &Value, stream: bool) -> ExitCode {
    let Ok(mut pipe) = connect() else {
        return fail("wyndow is not running");
    };
    if let Err(error) = pipe.write_all(format!("{body}\n").as_bytes()) {
        return fail(&error.to_string());
    }
    let mut lines = BufReader::new(pipe).lines();
    let Some(Ok(reply)) = lines.next() else {
        return fail("wyndow closed the connection");
    };
    let ok =
        serde_json::from_str::<Value>(&reply).is_ok_and(|value| value["ok"] == Value::Bool(true));
    let mut out = std::io::stdout();
    if writeln!(out, "{reply}").is_err() || !ok {
        return ExitCode::FAILURE;
    }
    if stream {
        for line in lines {
            let Ok(line) = line else { break };
            if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
                break;
            }
        }
    }
    ExitCode::SUCCESS
}

pub fn command(words: &[String]) -> ExitCode {
    if words.is_empty() {
        return fail("usage: wyndow command <command...>");
    }
    request(&json!({ "command": words.join(" ") }), false)
}

pub fn query(words: &[String]) -> ExitCode {
    match words {
        [what] => request(&json!({ "query": what }), false),
        _ => fail(
            "usage: wyndow query <monitors|workspaces|windows|focused|binding_modes|config_path>",
        ),
    }
}

pub fn subscribe(events: &[String]) -> ExitCode {
    if events.is_empty() {
        return fail("usage: wyndow subscribe <event...>");
    }
    request(&json!({ "subscribe": events }), true)
}
