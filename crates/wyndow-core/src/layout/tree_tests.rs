use std::fmt::Write;

use slotmap::SlotMap;

use super::*;

const AREA: Rect = Rect::new(0, 0, 1920, 1080);
const NO_GAPS: Gaps = Gaps {
    inner: 0,
    outer: [0; 4],
    smart: false,
};

struct Setup {
    ids: SlotMap<WindowId, ()>,
    names: Vec<WindowId>,
    tree: Tree,
}

impl Setup {
    fn new() -> Setup {
        Setup {
            ids: SlotMap::with_key(),
            names: Vec::new(),
            tree: Tree::new(),
        }
    }

    fn id(&mut self) -> WindowId {
        let id = self.ids.insert(());
        self.names.push(id);
        id
    }

    /// Opens a window with the cursor at `cursor`, over whichever window is there.
    fn open(&mut self, mode: SplitMode, cursor: Point) -> WindowId {
        let new = self.id();
        if self.tree.insert_root(new) {
            return new;
        }
        let (target, rect) = *self
            .tree
            .compute(AREA, &NO_GAPS)
            .iter()
            .find(|(_, rect)| rect.contains(cursor))
            .expect("a window under the cursor");
        let side = Tree::side_for(rect, mode, Some(cursor));
        assert!(self.tree.insert_beside(target, new, side, 0.5));
        new
    }

    fn dump(&self) -> String {
        let mut text = String::new();
        for (id, rect) in self.tree.compute(AREA, &NO_GAPS) {
            let name = self.names.iter().position(|n| *n == id).unwrap() + 1;
            let _ = writeln!(text, "{name}: {},{} {}x{}", rect.x, rect.y, rect.w, rect.h);
        }
        text
    }
}

fn at(x: i32, y: i32) -> Point {
    Point { x, y }
}

#[test]
fn four_quadrants_make_a_grid() {
    let mut setup = Setup::new();
    setup.open(SplitMode::Proportional, at(0, 0));
    // Near the right edge of the only window.
    setup.open(SplitMode::Proportional, at(1900, 500));
    // Near the bottom of the left window, then of the right one.
    setup.open(SplitMode::Proportional, at(480, 1070));
    setup.open(SplitMode::Proportional, at(1440, 1070));
    insta::assert_snapshot!(setup.dump(), @r"
    1: 0,0 960x540
    3: 0,540 960x540
    2: 960,0 960x540
    4: 960,540 960x540
    ");
}

#[test]
fn right_edge_makes_a_spiral() {
    let mut setup = Setup::new();
    setup.open(SplitMode::Proportional, at(0, 0));
    setup.open(SplitMode::Proportional, at(1919, 540));
    setup.open(SplitMode::Proportional, at(1919, 540));
    insta::assert_snapshot!(setup.dump(), @r"
    1: 0,0 960x1080
    2: 960,0 480x1080
    3: 1440,0 480x1080
    ");
}

#[test]
fn longest_side_sequence() {
    let mut setup = Setup::new();
    for _ in 0..5 {
        // The cursor follows the last window, which longest ignores.
        let cursor = setup
            .tree
            .compute(AREA, &NO_GAPS)
            .last()
            .map_or(at(0, 0), |(_, rect)| rect.center());
        setup.open(SplitMode::Longest, cursor);
    }
    insta::assert_snapshot!(setup.dump(), @r"
    1: 0,0 960x1080
    2: 960,0 960x540
    3: 960,540 480x540
    4: 1440,540 480x270
    5: 1440,810 480x270
    ");
}

#[test]
fn left_and_top_put_the_new_window_first() {
    let mut setup = Setup::new();
    setup.open(SplitMode::Proportional, at(0, 0));
    setup.open(SplitMode::Proportional, at(3, 540));
    setup.open(SplitMode::Proportional, at(1440, 3));
    insta::assert_snapshot!(setup.dump(), @r"
    2: 0,0 960x1080
    3: 960,0 960x540
    1: 960,540 960x540
    ");
}

#[test]
fn cursor_off_the_target_falls_back_to_longest() {
    let tall = Rect::new(0, 0, 100, 400);
    for cursor in [None, Some(at(900, 900))] {
        assert_eq!(
            Tree::side_for(tall, SplitMode::Proportional, cursor),
            Direction::Down
        );
    }
}

#[test]
fn the_two_cursor_rules_on_a_wide_tile() {
    let wide = Rect::new(0, 0, 2880, 900);
    let side = |mode, cursor| Tree::side_for(wide, mode, Some(cursor));
    // Near the top, left of the middle.
    let near_top = at(1200, 100);
    assert_eq!(side(SplitMode::Dwindle, near_top), Direction::Left);
    assert_eq!(side(SplitMode::Proportional, near_top), Direction::Up);
    // A fifth of the way in, halfway down: far from the left edge in pixels,
    // near it for a tile this wide.
    let leftish = at(576, 450);
    assert_eq!(side(SplitMode::Dwindle, leftish), Direction::Left);
    assert_eq!(side(SplitMode::Proportional, leftish), Direction::Left);
    // A tall tile stacks whatever the cursor's x.
    let tall = Rect::new(0, 0, 900, 1800);
    assert_eq!(
        Tree::side_for(tall, SplitMode::Dwindle, Some(at(10, 1000))),
        Direction::Down
    );
}

#[test]
fn remove_and_restore() {
    let mut setup = Setup::new();
    let a = setup.open(SplitMode::Proportional, at(0, 0));
    let b = setup.open(SplitMode::Proportional, at(1900, 500));
    let c = setup.open(SplitMode::Proportional, at(1440, 1070));
    let before = setup.dump();
    let position = setup.tree.remove(b).unwrap();
    assert_eq!(setup.tree.len(), 2);
    assert!(setup.tree.restore(b, position));
    assert_eq!(setup.dump(), before);

    // Once the sibling is gone the position is useless.
    let position = setup.tree.remove(b).unwrap();
    setup.tree.remove(c);
    assert!(!setup.tree.restore(b, position));
    assert!(setup.tree.remove(a).is_none());
    assert!(setup.tree.is_empty());
    assert!(setup.tree.remove(a).is_none());
}

#[test]
fn swap_and_neighbours() {
    let mut setup = Setup::new();
    let a = setup.open(SplitMode::Proportional, at(0, 0));
    let b = setup.open(SplitMode::Proportional, at(1900, 500));
    let c = setup.open(SplitMode::Proportional, at(1440, 1070));
    let rects = setup.tree.compute(AREA, &NO_GAPS);
    assert_eq!(neighbour(&rects, a, Direction::Right, &[c, b]), Some(c));
    assert_eq!(neighbour(&rects, a, Direction::Right, &[b, c]), Some(b));
    assert_eq!(neighbour(&rects, b, Direction::Down, &[]), Some(c));
    assert_eq!(neighbour(&rects, c, Direction::Left, &[]), Some(a));
    assert_eq!(neighbour(&rects, a, Direction::Left, &[]), None);
    assert_eq!(neighbour(&rects, a, Direction::Up, &[]), None);
    assert!(setup.tree.swap(a, c));
    assert_eq!(setup.tree.windows().as_slice(), &[c, b, a]);
}

fn rect_of(setup: &Setup, window: WindowId, gaps: &Gaps) -> Rect {
    setup
        .tree
        .compute(AREA, gaps)
        .iter()
        .find(|(id, _)| *id == window)
        .unwrap()
        .1
}

#[test]
fn resize_grows_the_window_and_clamps() {
    let mut setup = Setup::new();
    let a = setup.open(SplitMode::Proportional, at(0, 0));
    let b = setup.open(SplitMode::Proportional, at(1900, 500));
    assert!(setup.tree.resize(a, Axis::Horizontal, 96, AREA, &NO_GAPS));
    assert_eq!(rect_of(&setup, a, &NO_GAPS).w, 1056);
    assert!(setup.tree.resize(b, Axis::Horizontal, 96, AREA, &NO_GAPS));
    assert_eq!(rect_of(&setup, b, &NO_GAPS).w, 960);
    assert!(!setup.tree.resize(a, Axis::Vertical, 96, AREA, &NO_GAPS));
    assert!(setup.tree.resize(a, Axis::Horizontal, 5000, AREA, &NO_GAPS));
    assert_eq!(rect_of(&setup, a, &NO_GAPS).w, 1728);
    assert!(!setup.tree.resize(a, Axis::Horizontal, 10, AREA, &NO_GAPS));
    assert!(
        setup
            .tree
            .resize(a, Axis::Horizontal, -5000, AREA, &NO_GAPS)
    );
    assert_eq!(rect_of(&setup, a, &NO_GAPS).w, 192);
}

#[test]
fn move_edge_moves_the_right_split() {
    let mut setup = Setup::new();
    let a = setup.open(SplitMode::Proportional, at(0, 0));
    let b = setup.open(SplitMode::Proportional, at(1900, 500));
    let c = setup.open(SplitMode::Proportional, at(1900, 500));
    // The middle window's left edge belongs to the outer split.
    assert!(
        setup
            .tree
            .move_edge(b, Direction::Left, -96, AREA, &NO_GAPS)
    );
    assert_eq!(rect_of(&setup, a, &NO_GAPS).w, 864);
    // The screen edge cannot move.
    assert!(!setup.tree.move_edge(a, Direction::Left, 50, AREA, &NO_GAPS));
    assert!(
        !setup
            .tree
            .move_edge(c, Direction::Right, 50, AREA, &NO_GAPS)
    );
}

#[test]
fn smart_gaps() {
    let gaps = Gaps {
        inner: 4,
        outer: [10; 4],
        smart: true,
    };
    let mut setup = Setup::new();
    let a = setup.open(SplitMode::Proportional, at(0, 0));
    assert_eq!(rect_of(&setup, a, &gaps), AREA);
    setup.open(SplitMode::Proportional, at(1900, 500));
    assert_eq!(rect_of(&setup, a, &gaps), Rect::new(10, 10, 948, 1060));
}

/// xorshift, so the random trees are the same on every run.
struct Random(u64);

impl Random {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % bound
    }
}

/// Random trees at 100, 125 and 150 % DPI: no overlaps, no seams, no leaks.
#[test]
fn random_trees_fill_the_area_exactly() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    for round in 0..600 {
        let scale = [1.0, 1.25, 1.5][round % 3];
        let inner = (4.0f32 * scale).round() as i32;
        let outer = (8.0f32 * scale).round() as i32;
        let gaps = Gaps {
            inner,
            outer: [outer; 4],
            smart: false,
        };
        let area = Rect::new(
            -2561,
            37,
            1200 + random.below(2700) as i32,
            800 + random.below(1400) as i32,
        );
        let mut setup = Setup::new();
        let first = setup.id();
        setup.tree.insert_root(first);
        for _ in 0..random.below(9) {
            let windows = setup.tree.windows();
            let target = windows[random.below(windows.len() as u64) as usize];
            let side = [
                Direction::Left,
                Direction::Right,
                Direction::Up,
                Direction::Down,
            ][random.below(4) as usize];
            let ratio = 0.3 + random.below(40) as f32 / 100.0;
            let new = setup.id();
            setup.tree.insert_beside(target, new, side, ratio);
        }
        let rects = setup.tree.compute(area, &gaps);
        let inside = gaps.inside(area);
        for (id, rect) in &rects {
            assert!(rect.w > 0 && rect.h > 0, "round {round}: {rect:?}");
            assert_eq!(
                rect.overlap(inside),
                i64::from(rect.w) * i64::from(rect.h),
                "round {round}: {rect:?} leaves the area"
            );
            // Each edge is the area's edge or exactly one gap from a neighbour.
            for (edge, at_border) in [
                (Direction::Left, rect.x == inside.x),
                (Direction::Right, rect.right() == inside.right()),
                (Direction::Up, rect.y == inside.y),
                (Direction::Down, rect.bottom() == inside.bottom()),
            ] {
                let next = neighbour(&rects, *id, edge, &[]);
                let gap = next.map(|next| {
                    let other = rects.iter().find(|(i, _)| *i == next).unwrap().1;
                    rect.gap_towards(other, edge).unwrap()
                });
                if at_border {
                    continue;
                }
                assert_eq!(gap, Some(inner), "round {round}: seam at {edge:?}");
            }
        }
        for (index, (_, a)) in rects.iter().enumerate() {
            for (_, b) in &rects[index + 1..] {
                assert_eq!(a.overlap(*b), 0, "round {round}: {a:?} overlaps {b:?}");
            }
        }
    }
}
