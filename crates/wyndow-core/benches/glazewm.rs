//! `query monitors` budget (T22): at most 200 µs for 9 workspaces and 30
//! windows.

use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use wyndow_core::command::WorkspaceTarget;
use wyndow_core::geom::Rect;
use wyndow_core::ipc::glazewm;
use wyndow_core::model::{Hwnd, Model, MonitorInfo, Neighbourhood, NewWindow};
use wyndow_core::session::{Session, snapshot};

fn model(windows: isize) -> Model {
    let names: Vec<String> = (1..=9).map(|n| format!("{{name: '{n}'}}")).collect();
    let yaml = format!("workspaces: [{}]", names.join(", "));
    let config = Arc::new(wyndow_core::config::load(&yaml).unwrap().config);
    let rect = Rect::new(0, 0, 3840, 2160);
    let monitor = MonitorInfo {
        device: r"\\.\DISPLAY1".into(),
        name: String::new(),
        id: String::new(),
        internal: false,
        rect,
        work_area: rect,
        dpi: 96,
        primary: true,
    };
    let mut model = Model::new(config, vec![monitor]);
    for hwnd in 0..windows {
        let name = (hwnd % 9 + 1).to_string();
        model.focus_workspace(&WorkspaceTarget::Name(name));
        let window = NewWindow {
            hwnd: Hwnd(hwnd + 1),
            process: "app".into(),
            class: "Class".into(),
            title: "title".into(),
            rect: Rect::new(100, 100, 800, 600),
            resizable: true,
            maximizable: true,
            minimized: false,
            maximized: false,
        };
        model.manage(window, Neighbourhood::Cursor);
        model.commit();
    }
    model
}

fn reply(c: &mut Criterion) {
    let model = model(30);
    c.bench_function("glazewm_monitors/30", |b| {
        b.iter(|| {
            let data = glazewm::monitors(std::hint::black_box(&model));
            glazewm::response("query monitors", Ok(data))
        });
    });
}

/// T42: taking the snapshot and comparing it with the last one, at most 20 µs
/// for 50 windows.
fn session_snapshot(c: &mut Criterion) {
    let model = model(50);
    let mut session = Session::default();
    let mut last = Session::default();
    snapshot(&model, &mut last);
    c.bench_function("session_snapshot/50", |b| {
        b.iter(|| {
            snapshot(std::hint::black_box(&model), &mut session);
            std::hint::black_box(session.windows == last.windows)
                && std::hint::black_box(session.workspaces == last.workspaces)
        });
    });
}

criterion_group!(benches, reply, session_snapshot);
criterion_main!(benches);
