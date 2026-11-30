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

/// `debug window [--hwnd <n>]`: the report, laid out to be read.
pub fn debug(words: &[String]) -> ExitCode {
    const USAGE: &str = "usage: wyndow debug window [--hwnd <n>]";
    let handle = match words {
        [what] if what == "window" => None,
        [what, flag, value] if what == "window" && flag == "--hwnd" => {
            let parsed = match value.strip_prefix("0x") {
                Some(hex) => isize::from_str_radix(hex, 16),
                None => value.parse(),
            };
            match parsed {
                Ok(handle) => Some(handle),
                Err(_) => return fail(USAGE),
            }
        }
        _ => return fail(USAGE),
    };
    let body = match handle {
        Some(handle) => json!({ "query": "debug_window", "handle": handle }),
        None => json!({ "query": "debug_window" }),
    };
    let Ok(mut pipe) = connect() else {
        return fail("wyndow is not running");
    };
    if let Err(error) = pipe.write_all(format!("{body}\n").as_bytes()) {
        return fail(&error.to_string());
    }
    let Some(Ok(reply)) = BufReader::new(pipe).lines().next() else {
        return fail("wyndow closed the connection");
    };
    let Ok(reply) = serde_json::from_str::<Value>(&reply) else {
        return fail("wyndow's reply is not JSON");
    };
    if reply["ok"] != Value::Bool(true) {
        return fail(reply["error"].as_str().unwrap_or("the request failed"));
    }
    match serde_json::to_string_pretty(&reply["data"]) {
        Ok(text) if writeln!(std::io::stdout(), "{text}").is_ok() => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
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
