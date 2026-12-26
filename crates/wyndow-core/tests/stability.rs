//! The 1.x promise (`docs/STABILITY.md`): everything listed in
//! `docs/stability-1.txt` still works, and nothing is added without listing it.

use std::collections::{BTreeMap, BTreeSet};
use std::mem::discriminant;

use serde_json::Value;
use wyndow_core::command::Command;
use wyndow_core::config::schema;
use wyndow_core::ipc::proto::{EventName, parse_request};

const BASELINE: &str = include_str!("../../../docs/stability-1.txt");
const COMMAND_SOURCE: &str = include_str!("../src/command/mod.rs");

/// The rest of every baseline line of one kind.
fn listed(kind: &str) -> impl Iterator<Item = &'static str> {
    BASELINE
        .lines()
        .filter_map(move |line| line.strip_prefix(kind)?.strip_prefix(' '))
}

/// Fails with what broke the promise and what is missing from the baseline.
fn check(broken: Vec<String>, new: Vec<String>) {
    assert!(
        broken.is_empty(),
        "breaks the 1.x promise (docs/STABILITY.md):\n{}",
        broken.join("\n")
    );
    assert!(
        new.is_empty(),
        "new: if meant to be kept for all of 1.x, add to docs/stability-1.txt:\n{}",
        new.join("\n")
    );
}

#[test]
fn baseline_is_sorted_and_understood() {
    let lines: Vec<&str> = BASELINE.lines().collect();
    for pair in lines.windows(2) {
        assert!(pair[0] < pair[1], "out of order or twice: {}", pair[1]);
    }
    for line in lines {
        let kind = line.split(' ').next().unwrap_or_default();
        assert!(
            ["command", "config", "event", "query"].contains(&kind),
            "unknown kind of line: {line}"
        );
    }
}

/// Every key of the schema, with what it accepts: JSON types, or the values of
/// an enum. `[]` is a list item and `*` a key the user names.
fn config_keys() -> BTreeMap<String, BTreeSet<String>> {
    fn walk(root: &Value, node: &Value, path: &str, keys: &mut BTreeMap<String, BTreeSet<String>>) {
        let mut types = BTreeSet::new();
        collect(root, node, path, &mut types, keys);
        if !path.is_empty() {
            if types.is_empty() {
                types.insert("any".to_owned());
            }
            keys.entry(path.to_owned()).or_default().extend(types);
        }
    }
    fn collect(
        root: &Value,
        node: &Value,
        path: &str,
        types: &mut BTreeSet<String>,
        keys: &mut BTreeMap<String, BTreeSet<String>>,
    ) {
        if let Some(reference) = node["$ref"].as_str() {
            let target = root
                .pointer(reference.trim_start_matches('#'))
                .expect("a reference into the schema");
            collect(root, target, path, types, keys);
        }
        for union in ["anyOf", "oneOf", "allOf"] {
            for option in node[union].as_array().into_iter().flatten() {
                collect(root, option, path, types, keys);
            }
        }
        if let Some(values) = node["enum"].as_array() {
            types.extend(values.iter().map(Value::to_string));
        } else if let Some(value) = node.get("const") {
            types.insert(value.to_string());
        } else if let Some(name) = node["type"].as_str() {
            types.insert(name.to_owned());
        } else {
            let names = node["type"].as_array().into_iter().flatten();
            types.extend(names.filter_map(Value::as_str).map(str::to_owned));
        }
        let dot = if path.is_empty() { "" } else { "." };
        for (key, child) in node["properties"].as_object().into_iter().flatten() {
            walk(root, child, &format!("{path}{dot}{key}"), keys);
        }
        if node["additionalProperties"].is_object() {
            walk(
                root,
                &node["additionalProperties"],
                &format!("{path}{dot}*"),
                keys,
            );
        }
        if node["items"].is_object() {
            walk(root, &node["items"], &format!("{path}[]"), keys);
        }
    }

    let root: Value = serde_json::from_str(&schema::json()).expect("the schema is JSON");
    let mut keys = BTreeMap::new();
    walk(&root, &root, "", &mut keys);
    keys
}

#[test]
fn config_keys_keep_their_types() {
    let mut now = config_keys();
    let (mut broken, mut new) = (Vec::new(), Vec::new());
    let line = |key: &str, types: &BTreeSet<String>| {
        let types: Vec<&str> = types.iter().map(String::as_str).collect();
        format!("config {key}: {}", types.join(" | "))
    };
    for entry in listed("config") {
        let (key, types) = entry.split_once(": ").expect("`config <key>: <type>`");
        let Some(current) = now.remove(key) else {
            broken.push(format!("config {key} is gone"));
            continue;
        };
        let promised: BTreeSet<String> = types.split(" | ").map(str::to_owned).collect();
        if !promised.is_subset(&current) {
            broken.push(format!("config {entry}, now: {}", line(key, &current)));
        } else if promised != current {
            new.push(line(key, &current));
        }
    }
    new.extend(now.iter().map(|(key, types)| line(key, types)));
    check(broken, new);
}

/// No arm may be a wildcard: a new variant has to stop this from compiling.
fn variant_count(command: &Command) -> usize {
    use Command::*;
    match command {
        FocusDirection(_)
        | FocusWorkspace(_)
        | MoveDirection(_)
        | MoveToWorkspace(_)
        | MoveToScratchpad(_)
        | MoveWorkspace(_)
        | Resize { .. }
        | ToggleFloating { .. }
        | SetFloating { .. }
        | ToggleTiling
        | SetTiling
        | ToggleSticky
        | SetSticky { .. }
        | ToggleFullscreen
        | ToggleMinimized
        | Close
        | Ignore
        | ToggleTilingDirection
        | EnableBindingMode(_)
        | DisableBindingMode(_)
        | TogglePause
        | ToggleOverview
        | Exit
        | ReloadConfig
        | Redraw
        | CycleFocus
        | ShellExec(_)
        | Presel(_)
        | PreselCancel
        | Equalize
        | Rotate
        | ToggleLayout(_)
        | Scroll(_)
        | ToggleScratchpad(_)
        | Settle(_)
        | SetAnimation(_) => 36,
    }
}

/// The names the parser matches: commands, arguments and their fixed values.
fn parser_words() -> BTreeSet<&'static str> {
    let (_, parser) = COMMAND_SOURCE
        .split_once("impl FromStr for Command")
        .expect("the parser");
    let (parser, _) = parser.split_once("#[cfg(test)]").expect("its tests");
    // Every second piece is inside quotes; messages have spaces in them.
    parser
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|text| !text.is_empty() && text.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
        .collect()
}

#[test]
fn commands_still_parse() {
    let (mut broken, mut new) = (Vec::new(), Vec::new());
    let mut variants = Vec::new();
    let mut used = BTreeSet::new();
    let mut count = 0;
    for example in listed("command") {
        match example.parse::<Command>() {
            Ok(command) => {
                count = variant_count(&command);
                if !variants.contains(&discriminant(&command)) {
                    variants.push(discriminant(&command));
                }
                used.extend(example.split(' ').map(|word| word.trim_start_matches("--")));
            }
            Err(error) => broken.push(format!("command {example}: {error}")),
        }
    }
    let words = parser_words();
    assert!(words.contains("focus"), "the parser was not found");
    new.extend(
        words
            .difference(&used)
            .map(|word| format!("command ... an example using `{word}`")),
    );
    if broken.is_empty() && variants.len() != count {
        new.push(format!(
            "command ... examples of {} more commands",
            count - variants.len()
        ));
    }
    check(broken, new);
}

/// The names a request accepts, from the error an unknown one gets.
fn accepted(request: &str) -> BTreeSet<String> {
    let error = parse_request(request).expect_err("an unknown name");
    let (_, names) = error.split_once("expected one of").expect(&error);
    names
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

fn names_are_kept(kind: &'static str, mut now: BTreeSet<String>) {
    let broken = listed(kind)
        .filter(|name| !now.remove(*name))
        .map(|name| format!("{kind} {name} is unknown"))
        .collect();
    let new = now.iter().map(|name| format!("{kind} {name}")).collect();
    check(broken, new);
}

#[test]
fn queries_are_kept() {
    names_are_kept("query", accepted(r#"{"query": "?"}"#));
}

#[test]
fn events_are_kept() {
    let events = accepted(r#"{"subscribe": ["?"]}"#);
    assert_eq!(events.len(), EventName::ALL.len());
    names_are_kept("event", events);
}
