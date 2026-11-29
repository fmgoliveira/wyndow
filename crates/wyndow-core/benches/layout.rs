//! `compute` budget: at most 50 µs for 50 windows.

use criterion::{Criterion, criterion_group, criterion_main};
use slotmap::SlotMap;
use wyndow_core::geom::{Direction, Rect};
use wyndow_core::layout::{Gaps, Tree, WindowId};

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
    }
}

criterion_group!(benches, compute);
criterion_main!(benches);
