//! The GlazeWM reference config and the example config load (D12).

use serde_json::Value;
use wyndow_core::config::{self, schema};

const REFERENCE: &str = include_str!("../../../docs/reference/glazewm-config.yaml");
const EXAMPLE: &str = include_str!("../../../docs/examples/config.yaml");
const SCHEMA: &str = include_str!("../../../docs/config.schema.json");

#[test]
fn both_files_load() {
    for (name, text) in [("reference", REFERENCE), ("example", EXAMPLE)] {
        let loaded = config::load(text).unwrap_or_else(|error| panic!("{name}:\n{error}"));
        // D24: only the reference's two expressions that are not regexes warn.
        let expected: &[&str] = if name == "reference" {
            &[
                "window_rules[0].match[3].window_title.regex: `* Remote Desktop Connection`",
                "window_rules[0].match[6].window_title.regex: `*Properties`",
            ]
        } else {
            &[]
        };
        let warned: Vec<&str> = loaded
            .warnings
            .iter()
            .map(|warning| warning.split(" is not a valid regex").next().unwrap())
            .collect();
        assert_eq!(warned, expected, "{name}");
        assert_eq!(loaded.config.workspaces.len(), 9, "{name}");
        assert_eq!(loaded.config.window_rules.len(), 2, "{name}");
        assert_eq!(loaded.config.binding_modes.len(), 1, "{name}");
    }
}

#[test]
fn schema_is_current() {
    assert_eq!(
        SCHEMA.replace("\r\n", "\n"),
        schema::json(),
        "regenerate with: cargo run -p wyndow -- schema > docs/config.schema.json"
    );
}

fn errors(yaml: &str) -> Vec<String> {
    match config::load(yaml) {
        Ok(_) => panic!("loaded: {yaml}"),
        Err(error) => error.errors.iter().map(ToString::to_string).collect(),
    }
}

#[test]
fn bad_values_name_their_path() {
    for (yaml, expected) in [
        (
            "animations: {events: {window_open: {curve: [0, 0, 1]}}}",
            "animations.events.window_open.curve: expected 4 numbers",
        ),
        (
            "animations: {events: {window_open: {duration: soon}}}",
            "animations.events.window_open.duration: `soon` is not a duration",
        ),
        (
            "gaps: {inner_gap: wide}",
            "gaps.inner_gap: expected a length",
        ),
        (
            "gaps: {outer_gap: {left: wide}}",
            "gaps.outer_gap.left: expected a length",
        ),
        (
            "theme: {color.accent: blue}",
            "theme.color.accent: expected a colour",
        ),
        (
            "theme: {color.accent: $color.nope}",
            "theme.color.accent: unknown token `color.nope`",
        ),
        (
            "window_effects: {focused_window: {border: {color: red}}}",
            "window_effects.focused_window.border.color: expected a colour",
        ),
        (
            "layout: {default_split_ratio: 0.95}",
            "layout.default_split_ratio: expected 0.1 to 0.9",
        ),
        (
            "perf: {device_idle_release: later}",
            "perf.device_idle_release: expected a duration such as 30s",
        ),
        (
            "workspaces: [{name: a}, {name: a}]",
            "workspaces[1].name: `a` is used twice",
        ),
        (
            "keybindings: [{commands: ['focus --direction north'], bindings: [a]}]",
            "keybindings[0].commands[0]:",
        ),
    ] {
        let found = errors(yaml);
        assert!(
            found.iter().any(|error| error.starts_with(expected)),
            "{yaml}: {found:?}"
        );
    }
    // Type errors come from the YAML parser, which also names the key.
    let found = errors("general: {focus_follows_cursor: maybe}");
    assert!(
        found[0].contains("general.focus_follows_cursor"),
        "{found:?}"
    );
}

#[test]
fn token_cycles_are_named() {
    let found = errors("theme: {color.accent: $color.error, color.error: $color.accent@50%}");
    assert!(
        found.iter().any(|error| error
            .contains("token cycle: color.accent -> color.error -> color.accent")),
        "{found:?}"
    );
}

#[test]
fn unknown_keys_and_commands_warn() {
    let loaded = config::load(
        "general: {frobnicate: 1}\nbogus: true\nkeybindings: [{commands: [dance], bindings: [a]}]",
    )
    .unwrap();
    assert!(loaded.config.keybindings.is_empty());
    for expected in [
        "general.frobnicate: unknown key, ignored",
        "bogus: unknown key, ignored",
        "keybindings[0].commands[0]: unknown command `dance`, skipped",
    ] {
        assert!(
            loaded.warnings.iter().any(|warning| warning == expected),
            "{:?}",
            loaded.warnings
        );
    }
}

#[test]
fn theme_precedence() {
    let loaded = config::load(
        "gaps: {inner_gap: 8px, outer_gap: {top: 2px}}\n\
         window_effects: {focused_window: {border: {enabled: true, color: '#010203'}}}",
    )
    .unwrap();
    let theme = &loaded.config.theme;
    assert_eq!(theme.color.accent.b, 3);
    // `floating` is derived from the accent.
    assert_eq!((theme.color.floating.b, theme.color.floating.a), (3, 153));
    assert_eq!(theme.gap_inner, wyndow_core::geom::Length::Px(8.0));
    assert_eq!(theme.gap_outer[0], wyndow_core::geom::Length::Px(2.0));
    assert_eq!(theme.gap_outer[1], wyndow_core::geom::Length::Px(0.0));

    let loaded = config::load("gaps: {inner_gap: 8px}\ntheme: {gap.inner: 3px}").unwrap();
    assert_eq!(
        loaded.config.theme.gap_inner,
        wyndow_core::geom::Length::Px(3.0)
    );
    assert!(config::load("").is_ok());
}

/// Enough of JSON Schema for what `schemars` emits from our types.
fn validate(root: &Value, schema: &Value, value: &Value, path: &str) -> Result<(), String> {
    let fail = |what: &str| Err(format!("{path}: {what}"));
    let Some(schema) = schema.as_object() else {
        return match schema.as_bool() {
            Some(false) => fail("not allowed"),
            _ => Ok(()),
        };
    };
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        let target = root
            .pointer(reference.trim_start_matches('#'))
            .ok_or_else(|| format!("{path}: bad $ref {reference}"))?;
        validate(root, target, value, path)?;
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(options) = schema.get(key).and_then(Value::as_array)
            && !options
                .iter()
                .any(|option| validate(root, option, value, path).is_ok())
        {
            return fail("matches no option");
        }
    }
    if let Some(kind) = schema.get("type") {
        let is = |name: &str| match name {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "number" => value.is_number(),
            "integer" => value.is_i64() || value.is_u64(),
            "boolean" => value.is_boolean(),
            "null" => value.is_null(),
            _ => false,
        };
        let matches = match kind {
            Value::Array(names) => names.iter().filter_map(Value::as_str).any(is),
            other => other.as_str().is_some_and(is),
        };
        if !matches {
            return fail("wrong type");
        }
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
        && !allowed.contains(value)
    {
        return fail("not in enum");
    }
    if let Some(constant) = schema.get("const")
        && constant != value
    {
        return fail("not the constant");
    }
    if let Some(object) = value.as_object() {
        for name in schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !object.contains_key(name) {
                return fail(&format!("missing {name}"));
            }
        }
        let properties = schema.get("properties").and_then(Value::as_object);
        for (key, child) in object {
            let child_schema = properties
                .and_then(|properties| properties.get(key))
                .or_else(|| schema.get("additionalProperties"));
            if let Some(child_schema) = child_schema {
                validate(root, child_schema, child, &format!("{path}.{key}"))?;
            }
        }
    }
    if let (Some(items), Some(array)) = (schema.get("items"), value.as_array()) {
        for (index, child) in array.iter().enumerate() {
            validate(root, items, child, &format!("{path}[{index}]"))?;
        }
    }
    Ok(())
}

#[test]
fn schema_accepts_both_files() {
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    for (name, text) in [("reference", REFERENCE), ("example", EXAMPLE)] {
        let document: Value = serde_yaml_ng::from_str(text).unwrap();
        validate(&schema, &schema, &document, name).unwrap();
    }
    // The validator does reject something.
    let bad = serde_json::json!({ "workspaces": [{ "keep_alive": 3 }] });
    assert!(validate(&schema, &schema, &bad, "bad").is_err());
}

#[test]
fn reference_parse_time() {
    let start = std::time::Instant::now();
    for _ in 0..20 {
        std::hint::black_box(config::load(REFERENCE).unwrap());
    }
    println!(
        "reference config load: {:?} on average",
        start.elapsed() / 20
    );
}

#[test]
fn every_reference_binding_has_its_chord() {
    use wyndow_core::keys::{Chord, Side, parse_chord};

    let config = config::load(REFERENCE).unwrap().config;
    let all = config.keybindings.iter().chain(
        config
            .binding_modes
            .iter()
            .flat_map(|mode| &mode.keybindings),
    );
    let mut count = 0;
    for binding in all {
        for text in &binding.bindings {
            let chord = parse_chord(text).unwrap();
            // Rebuild the string from the chord: it must name the same keys.
            let mut rebuilt: Vec<String> = Vec::new();
            for (side, left, either) in [
                (chord.win, "lwin", "win"),
                (chord.ctrl, "lctrl", "ctrl"),
                (chord.shift, "lshift", "shift"),
                (chord.alt, "lalt", "alt"),
            ] {
                match side {
                    Side::None => {}
                    Side::Left => rebuilt.push(left.into()),
                    Side::Either => rebuilt.push(either.into()),
                    Side::Right => panic!("no right-hand modifier in the file"),
                }
            }
            rebuilt.push(match chord.key {
                0x25 => "left".into(),
                0x26 => "up".into(),
                0x27 => "right".into(),
                0x28 => "down".into(),
                0x20 => "space".into(),
                0x0D => "enter".into(),
                0x1B => "escape".into(),
                code => (code as char).to_ascii_lowercase().to_string(),
            });
            let mut written: Vec<&str> = text.split('+').collect();
            written.sort_unstable();
            rebuilt.sort_unstable();
            assert_eq!(rebuilt, written, "{text}: {chord:?}");
            count += 1;
        }
    }
    println!("{count} bindings");

    // No two bindings of one table are the same chord.
    let main: Vec<Chord> = config
        .keybindings
        .iter()
        .flat_map(|binding| &binding.bindings)
        .map(|text| parse_chord(text).unwrap())
        .collect();
    let table = |modes: &[String], paused| {
        wyndow_core::bindings::active_table(&config, modes, paused).len()
    };
    assert_eq!(table(&[], false), main.len());
    assert_eq!(table(&["resize".into()], false), 10);
    assert_eq!(table(&[], true), 1);
}

const GUIDE: &str = include_str!("../../../docs/CONFIG_REFERENCE.md");

/// The fenced `yaml` blocks of a Markdown file.
fn yaml_blocks(markdown: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut open: Option<String> = None;
    for line in markdown.lines() {
        match (&mut open, line.trim_end()) {
            (None, "```yaml") => open = Some(String::new()),
            (Some(_), "```") => blocks.extend(open.take()),
            (Some(block), line) => {
                block.push_str(line);
                block.push('\n');
            }
            (None, _) => {}
        }
    }
    blocks
}

/// Every property name in the schema, however deeply.
fn properties(value: &Value, names: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::Object(found)) = map.get("properties") {
                names.extend(found.keys().cloned());
            }
            map.values().for_each(|value| properties(value, names));
        }
        Value::Array(items) => items.iter().for_each(|value| properties(value, names)),
        _ => {}
    }
}

#[test]
fn the_reference_page_examples_load_cleanly() {
    let blocks = yaml_blocks(GUIDE);
    assert!(blocks.len() >= 12, "{}", blocks.len());
    for block in blocks {
        let loaded = config::load(&block).unwrap_or_else(|error| panic!("{block}\n{error}"));
        assert!(loaded.warnings.is_empty(), "{block}\n{:?}", loaded.warnings);
    }
}

#[test]
fn the_reference_page_names_every_key() {
    let mut names = Vec::new();
    properties(&serde_json::from_str(SCHEMA).unwrap(), &mut names);
    assert!(names.len() > 50);
    for name in names {
        // As `key`, `a.key` in a table, or `key:` in an example.
        let named = [
            format!("`{name}`"),
            format!(".{name}`"),
            format!("{name}:"),
            format!("].{name}`"),
        ];
        assert!(
            named.iter().any(|form| GUIDE.contains(form)),
            "docs/CONFIG_REFERENCE.md does not mention `{name}`"
        );
    }
}

#[test]
fn every_form_of_a_binding_loads_and_bad_ones_are_named() {
    let loaded = wyndow_core::config::load(
        "workspaces: [{name: a, bind_to_monitor: 1}, {name: b, bind_to_monitor: 'DELL U2723QE#2'}, \
         {name: c, bind_to_monitor: ['id:DEL41C5', internal, primary, 0]}]",
    )
    .unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    for bad in ["''", "'id:'", "'DELL#0'", "-1", "[[0]]"] {
        let yaml = format!("workspaces: [{{name: a, bind_to_monitor: {bad}}}]");
        let error = wyndow_core::config::load(&yaml).expect_err(bad);
        assert!(
            error.to_string().contains("bind_to_monitor"),
            "{bad}: {error}"
        );
    }
}
