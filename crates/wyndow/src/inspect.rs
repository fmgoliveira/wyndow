//! `wyndow debug window`: what Wyndow knows and sees about one window (T34).

use serde_json::{Value, json};
use wyndow_core::config::Config;
use wyndow_core::geom::Rect;
use wyndow_core::model::{Hwnd, Model, Placement};
use wyndow_core::rules::{WindowFacts, manageable};
use wyndow_platform::window;

use crate::history::History;

fn rect(rect: Rect) -> Value {
    json!({ "x": rect.x, "y": rect.y, "width": rect.w, "height": rect.h })
}

/// The window rules matching these facts, and which of them ran.
fn rules(config: &Config, facts: WindowFacts<'_>, done: &[u16]) -> Vec<Value> {
    config
        .window_rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule.is_match(facts))
        .map(|(index, rule)| {
            json!({
                "rule": format!("window_rules[{index}]"),
                "match": rule
                    .matchers
                    .iter()
                    .map(|matcher| matcher.describe())
                    .collect::<Vec<_>>(),
                "commands": rule
                    .commands
                    .iter()
                    .map(|command| format!("{command:?}"))
                    .collect::<Vec<_>>(),
                "ran": done.contains(&(index as u16)),
            })
        })
        .collect()
}

/// `None` if there is no such window.
pub fn report(model: &Model, history: &History, hwnd: Hwnd, now: u64) -> Option<Value> {
    if !window::exists(hwnd) {
        return None;
    }
    let pid = window::process_id(hwnd);
    let process = window::process_name(pid).unwrap_or_default();
    let class = window::class_name(hwnd);
    let title = window::title(hwnd);
    let styles = window::styles(hwnd);
    let elevated = window::is_elevated_above_us(pid);
    let facts = WindowFacts {
        process: &process,
        class: &class,
        title: &title,
    };
    let managed = model
        .window_by_hwnd(hwnd)
        .map(|id| (id, &model.windows[id]));
    let done = managed.map_or(&[][..], |(_, entry)| &entry.done_rules);
    let rules = rules(model.config(), facts, done);

    let ignored = model
        .config()
        .window_rules
        .iter()
        .position(|rule| rule.ignores() && rule.is_match(facts));
    let (verdict, reason) = match managed {
        Some((_, entry)) if entry.state == wyndow_core::model::WindowState::Ignored => (
            "ignored",
            match ignored {
                Some(index) => format!("window_rules[{index}] says `ignore`"),
                None => "an `ignore` rule matched it".into(),
            },
        ),
        Some(_) => ("managed", "it is managed".into()),
        None if pid == std::process::id() => ("left", "it is Wyndow's own".into()),
        None => {
            let facts = window::facts(hwnd);
            let reason = manageable::reason(facts);
            let verdict = match manageable::manageable(facts) {
                manageable::Verdict::Manage => "not yet managed",
                manageable::Verdict::Elevated => "elevated",
                manageable::Verdict::Leave => "left",
            };
            (verdict, reason.to_owned())
        }
    };

    let current = window::frame_bounds(hwnd).map(|frame| rect(frame.visual));
    let mut out = json!({
        "handle": hwnd.0,
        "processName": process,
        "processId": pid,
        "className": class,
        "title": title,
        "style": format!("{:#010x}", styles.style),
        "exStyle": format!("{:#010x}", styles.ex_style),
        "elevated": elevated,
        "verdict": verdict,
        "reason": reason,
        "rules": rules,
        "currentRect": current,
    });
    if let Some((id, entry)) = managed {
        let workspace = &model.workspaces[entry.workspace];
        let target = match model.applied(id) {
            Some(Placement::Rect(target)) => rect(target),
            Some(Placement::Maximized) => json!("maximized"),
            Some(Placement::Minimized) => json!("minimized"),
            None => Value::Null,
        };
        out["state"] = wyndow_core::ipc::proto::window(model, id)["state"].clone();
        out["workspace"] = json!(&*workspace.name);
        out["pending"] = json!(model.is_pending(id));
        out["cloaked"] = json!(model.is_cloaked(id));
        out["minSize"] = json!([entry.min_size.0, entry.min_size.1]);
        out["targetRect"] = target;
    }
    out["history"] = history
        .of(hwnd)
        .map(|entry| {
            json!({
                "msAgo": now.saturating_sub(entry.at),
                "event": entry.what.name(),
                "width": entry.size.0,
                "height": entry.size.1,
            })
        })
        .collect();
    Some(out)
}
