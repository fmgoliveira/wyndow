//! The JSON Schema of the config, generated from [`super::raw`], and the
//! unknown-key warnings derived from it.

use serde_json::Value;
use serde_yaml_ng::Value as Yaml;

/// The schema as written to `docs/config.schema.json`.
pub fn json() -> String {
    let mut text = serde_json::to_string_pretty(&schema()).expect("a schema is valid JSON");
    text.push('\n');
    text
}

fn schema() -> Value {
    schemars::schema_for!(super::raw::Config).to_value()
}

pub(super) fn unknown_keys(document: &Yaml) -> Vec<String> {
    let root = schema();
    let mut warnings = Vec::new();
    walk(&root, &root, document, "", &mut warnings);
    warnings
}

fn walk(root: &Value, schema: &Value, value: &Yaml, path: &str, warnings: &mut Vec<String>) {
    let schema = branch(root, schema, value);
    match value {
        Yaml::Mapping(entries) => {
            let properties = schema.get("properties").and_then(Value::as_object);
            let extra = schema.get("additionalProperties");
            for (key, child) in entries {
                let Some(key) = key.as_str() else { continue };
                let path = if path.is_empty() {
                    key.to_owned()
                } else {
                    format!("{path}.{key}")
                };
                match properties.and_then(|properties| properties.get(key)) {
                    Some(property) => walk(root, property, child, &path, warnings),
                    None => match extra {
                        Some(extra) => walk(root, extra, child, &path, warnings),
                        None if properties.is_some() => {
                            warnings.push(format!("{path}: unknown key, ignored"));
                        }
                        None => {}
                    },
                }
            }
        }
        Yaml::Sequence(items) => {
            if let Some(item) = schema.get("items") {
                for (index, child) in items.iter().enumerate() {
                    walk(root, item, child, &format!("{path}[{index}]"), warnings);
                }
            }
        }
        _ => {}
    }
}

/// Follows `$ref`, and picks the `anyOf`/`oneOf` branch that fits a container.
fn branch<'a>(root: &'a Value, schema: &'a Value, value: &Yaml) -> &'a Value {
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        let target = reference
            .strip_prefix('#')
            .and_then(|pointer| root.pointer(pointer));
        return target.map_or(schema, |target| branch(root, target, value));
    }
    let wanted = match value {
        Yaml::Mapping(_) => "properties",
        Yaml::Sequence(_) => "items",
        _ => return schema,
    };
    for key in ["anyOf", "oneOf", "allOf"] {
        if let Some(options) = schema.get(key).and_then(Value::as_array) {
            for option in options {
                let option = branch(root, option, value);
                if option.get(wanted).is_some() {
                    return option;
                }
            }
        }
    }
    schema
}
