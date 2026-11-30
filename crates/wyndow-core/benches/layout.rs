//! `compute` budget: at most 50 µs for 50 windows.

use criterion::{Criterion, criterion_group, criterion_main};
use slotmap::SlotMap;
use wyndow_core::geom::{Direction, Rect};
use wyndow_core::layout::tree::along_edge;
use wyndow_core::layout::{Gaps, Strip, Tree, WindowId};

fn tree(windows: usize) -> Tree {
    let mut ids: SlotMap<WindowId, ()> = SlotMap::with_key();
    let mut tree = Tree::new();
    let mut all = vec![ids.insert(())];
    tree.insert_root(all[0]);
    for index in 1..windows {
        let new = ids.insert(());
        let side = if index % 2 == 0 {
            Direction::Right
        } else {
            Direction::Down
        };
        tree.insert_beside(all[index / 2], new, side, 0.5);
        all.push(new);
    }
    tree
}

fn compute(c: &mut Criterion) {
    let area = Rect::new(0, 0, 3840, 2160);
    let gaps = Gaps {
        inner: 4,
        outer: [0; 4],
        smart: false,
    };
    for windows in [10, 50] {
        let tree = tree(windows);
        c.bench_function(&format!("compute/{windows}"), |b| {
            b.iter(|| std::hint::black_box(&tree).compute(std::hint::black_box(area), &gaps));
        });
        // Every third window has a minimum size (T17).
        let mut constrained = self::tree(windows);
        for window in constrained.windows().into_iter().step_by(3) {
            constrained.set_min(window, (200, 120));
        }
        c.bench_function(&format!("compute_min_sizes/{windows}"), |b| {
            b.iter(|| {
                std::hint::black_box(&constrained).compute(std::hint::black_box(area), &gaps)
            });
        });
    }
}

/// T21: each tree operation at most 100 µs on 50 windows.
fn operations(c: &mut Criterion) {
    let mut tree = tree(50);
    let area = Rect::new(0, 0, 3840, 2160);
    let gaps = Gaps {
        inner: 4,
        outer: [0; 4],
        smart: false,
    };
    let windows = tree.windows();
    let last = windows[windows.len() - 1];
    c.bench_function("rotate/50", |b| {
        b.iter(|| tree.rotate(std::hint::black_box(last)));
    });
    c.bench_function("equalize/50", |b| {
        b.iter(|| std::hint::black_box(&mut tree).equalize());
    });
    let rects = tree.compute(area, &gaps);
    c.bench_function("along_edge/50", |b| {
        b.iter(|| along_edge(std::hint::black_box(&rects), Direction::Left));
    });
    c.bench_function("insert_remove/50", |b| {
        let mut ids: SlotMap<WindowId, ()> = SlotMap::with_key();
        for _ in 0..50 {
            ids.insert(());
        }
        let new = ids.insert(());
        b.iter(|| {
            tree.insert_beside(last, new, Direction::Right, 0.5);
            tree.remove(new)
        });
    });
}

/// T30: the strip's `compute`, 50 µs for 50 windows too.
fn strip(c: &mut Criterion) {
    let area = Rect::new(0, 0, 3840, 2160);
    let gaps = Gaps {
        inner: 4,
        outer: [0; 4],
        smart: false,
    };
    let mut ids: SlotMap<WindowId, ()> = SlotMap::with_key();
    let mut strip = Strip::new();
    let mut head = ids.insert(());
    for index in 0..50 {
        let new = ids.insert(());
        // Columns of two.
        if index % 2 == 0 {
            strip.insert_column(index, new, 0.5);
            head = new;
        } else {
            strip.stack(head, new);
        }
    }
    c.bench_function("strip_compute/50", |b| {
        b.iter(|| std::hint::black_box(&strip).compute(std::hint::black_box(area), &gaps));
    });
}

criterion_group!(benches, compute, operations, strip);
criterion_main!(benches);
