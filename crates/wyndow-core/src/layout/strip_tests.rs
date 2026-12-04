use std::fmt::Write;

use slotmap::SlotMap;

use super::*;
use crate::config::raw::CenterFocused;

const AREA: Rect = Rect::new(0, 0, 1000, 600);
const NO_GAPS: Gaps = Gaps {
    inner: 0,
    outer: [0; 4],
    smart: false,
};

#[derive(Default)]
struct Setup {
    ids: SlotMap<WindowId, ()>,
    names: Vec<WindowId>,
    strip: Strip,
}

impl Setup {
    fn id(&mut self) -> WindowId {
        let id = self.ids.insert(());
        self.names.push(id);
        id
    }

    /// `count` windows, each a column of `width`, left to right.
    fn columns(count: usize, width: f32) -> (Setup, Vec<WindowId>) {
        let mut setup = Setup::default();
        let ids: Vec<WindowId> = (0..count)
            .map(|index| {
                let id = setup.id();
                setup.strip.insert_column(index, id, width);
                id
            })
            .collect();
        (setup, ids)
    }

    fn name(&self, id: WindowId) -> usize {
        self.names.iter().position(|n| *n == id).unwrap() + 1
    }

    fn dump(&self) -> String {
        let mut text = String::new();
        for (id, rect) in self.strip.compute(AREA, &NO_GAPS) {
            let seen = match visibility(rect, AREA) {
                Visibility::Full => "",
                Visibility::Partial => " partial",
                Visibility::Hidden => " hidden",
            };
            let _ = writeln!(
                text,
                "{}: {},{} {}x{}{seen}",
                self.name(id),
                rect.x,
                rect.y,
                rect.w,
                rect.h
            );
        }
        text
    }

    fn layout(&self) -> String {
        self.strip
            .columns()
            .map(|column| {
                column
                    .iter()
                    .map(|id| self.name(*id).to_string())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn reveal(&mut self, id: WindowId, mode: CenterFocused) -> i32 {
        self.strip.reveal(id, mode, AREA, &NO_GAPS);
        self.strip.offset()
    }
}

#[test]
fn a_new_window_goes_beside_the_column_under_the_cursor() {
    let (mut setup, ids) = Setup::columns(2, 0.5);
    let rects = setup.strip.compute(AREA, &NO_GAPS);
    let point = |x| Some(Point { x, y: 10 });
    // Either half of the first column, then of the second.
    assert_eq!(setup.strip.insertion(&rects, point(100), None), 0);
    assert_eq!(setup.strip.insertion(&rects, point(400), None), 1);
    assert_eq!(setup.strip.insertion(&rects, point(600), None), 1);
    assert_eq!(setup.strip.insertion(&rects, point(900), None), 2);
    // No cursor over a column: right of the focused one, else at the end.
    assert_eq!(setup.strip.insertion(&rects, None, Some(ids[0])), 1);
    assert_eq!(setup.strip.insertion(&rects, None, None), 2);

    let third = setup.id();
    setup.strip.insert_column(1, third, 0.5);
    assert_eq!(
        setup.dump(),
        "1: 0,0 500x600\n3: 500,0 500x600\n2: 1000,0 500x600 hidden\n"
    );
}

#[test]
fn moving_stacks_takes_out_and_swaps() {
    let (mut setup, ids) = Setup::columns(3, 0.5);
    // A lone window moves into the next column, at the bottom.
    assert!(setup.strip.move_window(ids[0], Direction::Right));
    assert_eq!(setup.layout(), "2/1 3");
    // Up and down swap within the column, and stop at its ends.
    assert!(setup.strip.move_window(ids[0], Direction::Up));
    assert_eq!(setup.layout(), "1/2 3");
    assert!(!setup.strip.move_window(ids[0], Direction::Up));
    // A stacked window moves out into a column of its own.
    assert!(setup.strip.move_window(ids[0], Direction::Right));
    assert_eq!(setup.layout(), "2 1 3");
    assert!(setup.strip.move_window(ids[1], Direction::Right));
    assert!(setup.strip.move_window(ids[0], Direction::Left));
    assert_eq!(setup.layout(), "1 2 3");
    // At the strip's end a lone window has nowhere to go.
    assert!(!setup.strip.move_window(ids[0], Direction::Left));
    assert!(!setup.strip.move_window(ids[2], Direction::Right));
}

#[test]
fn focus_goes_along_columns_to_the_most_recent_window() {
    let (mut setup, ids) = Setup::columns(3, 0.5);
    setup.strip.move_window(ids[1], Direction::Right);
    assert_eq!(setup.layout(), "1 3/2");
    let recency = [ids[1], ids[0], ids[2]];
    let next = |from, direction| setup.strip.neighbour(from, direction, &recency);
    assert_eq!(next(ids[0], Direction::Right), Some(ids[1]));
    assert_eq!(next(ids[1], Direction::Up), Some(ids[2]));
    assert_eq!(next(ids[2], Direction::Down), Some(ids[1]));
    assert_eq!(next(ids[2], Direction::Left), Some(ids[0]));
    assert_eq!(next(ids[0], Direction::Left), None);
    assert_eq!(next(ids[0], Direction::Up), None);
}

#[test]
fn never_scrolls_only_as_far_as_needed() {
    let (mut setup, ids) = Setup::columns(4, 0.4);
    assert_eq!(setup.reveal(ids[0], CenterFocused::Never), 0);
    assert_eq!(setup.reveal(ids[1], CenterFocused::Never), 0);
    assert_eq!(setup.reveal(ids[2], CenterFocused::Never), 200);
    assert_eq!(
        setup.dump(),
        "1: -200,0 400x600 partial\n2: 200,0 400x600\n3: 600,0 400x600\n\
         4: 1000,0 400x600 hidden\n"
    );
    assert_eq!(setup.reveal(ids[3], CenterFocused::Never), 600);
    assert_eq!(setup.reveal(ids[2], CenterFocused::Never), 600);
    assert_eq!(setup.reveal(ids[0], CenterFocused::Never), 0);
}

#[test]
fn always_keeps_the_focused_column_in_the_middle() {
    let (mut setup, ids) = Setup::columns(3, 0.5);
    assert_eq!(setup.reveal(ids[0], CenterFocused::Always), -250);
    assert_eq!(
        setup.dump(),
        "1: 250,0 500x600\n2: 750,0 500x600 partial\n3: 1250,0 500x600 hidden\n"
    );
    assert_eq!(setup.reveal(ids[1], CenterFocused::Always), 250);
    assert_eq!(setup.reveal(ids[2], CenterFocused::Always), 750);
}

#[test]
fn on_overflow_centres_what_cannot_be_seen_with_the_last_one() {
    let (mut setup, ids) = Setup::columns(3, 0.4);
    assert_eq!(setup.reveal(ids[0], CenterFocused::OnOverflow), 0);
    // Both fit: nothing moves.
    assert_eq!(setup.reveal(ids[1], CenterFocused::OnOverflow), 0);
    // The first and third cannot be seen together: the third is centred.
    assert_eq!(setup.reveal(ids[0], CenterFocused::OnOverflow), 0);
    assert_eq!(setup.reveal(ids[2], CenterFocused::OnOverflow), 500);
    // Asked again with nothing changed, it stays.
    assert_eq!(setup.reveal(ids[2], CenterFocused::OnOverflow), 500);
    // Two that do not fit side by side.
    let (mut setup, ids) = Setup::columns(2, 0.6);
    assert_eq!(setup.reveal(ids[0], CenterFocused::OnOverflow), 0);
    assert_eq!(setup.reveal(ids[1], CenterFocused::OnOverflow), 400);
}

#[test]
fn scroll_moves_the_view_a_column() {
    let (mut setup, ids) = Setup::columns(4, 0.4);
    setup.reveal(ids[0], CenterFocused::Never);
    setup.strip.scroll_between(ids[0], ids[1], AREA, &NO_GAPS);
    assert_eq!(setup.strip.offset(), 400);
    assert_eq!(setup.reveal(ids[1], CenterFocused::Never), 400);
    setup.strip.scroll_between(ids[1], ids[0], AREA, &NO_GAPS);
    assert_eq!(setup.strip.offset(), 0);
}

#[test]
fn gaps_and_widths() {
    let gaps = Gaps {
        inner: 10,
        outer: [8; 4],
        smart: false,
    };
    let (setup, _) = Setup::columns(2, 0.5);
    let rects = setup.strip.compute(AREA, &gaps);
    // Two halves and their gap fill the area inside the outer gaps.
    assert_eq!(rects[0].1, Rect::new(8, 8, 487, 584));
    assert_eq!(rects[1].1, Rect::new(505, 8, 487, 584));
    let alone = Gaps {
        smart: true,
        ..gaps
    };
    let (setup, _) = Setup::columns(1, 1.0);
    assert_eq!(setup.strip.compute(AREA, &alone)[0].1, AREA);
}

#[test]
fn resizing_changes_the_column_or_the_stack() {
    let (mut setup, ids) = Setup::columns(2, 0.5);
    setup.strip.resize_width(ids[0], 100, AREA, &NO_GAPS);
    setup.strip.move_window(ids[1], Direction::Left);
    setup.strip.resize_height(ids[1], 60, AREA, &NO_GAPS);
    assert_eq!(setup.dump(), "1: 0,0 600x240\n2: 0,240 600x360\n");
    setup.strip.resize_width(ids[0], -10_000, AREA, &NO_GAPS);
    assert_eq!(setup.strip.compute(AREA, &NO_GAPS)[0].1.w, 100);
    setup.strip.equalize_column(ids[0]);
    assert_eq!(setup.strip.compute(AREA, &NO_GAPS)[0].1.h, 300);
}

#[test]
fn minimum_sizes_widen_the_column_and_share_its_height() {
    let (mut setup, ids) = Setup::columns(2, 0.2);
    setup.strip.set_min(ids[0], (400, 0));
    assert_eq!(setup.strip.compute(AREA, &NO_GAPS)[0].1.w, 400);
    setup.strip.move_window(ids[1], Direction::Left);
    setup.strip.set_min(ids[0], (0, 450));
    assert_eq!(setup.dump(), "1: 0,0 200x450\n2: 0,450 200x150\n");
    assert!(setup.strip.conflict(AREA, &NO_GAPS).is_empty());
    setup.strip.set_min(ids[1], (0, 200));
    assert_eq!(setup.strip.conflict(AREA, &NO_GAPS).len(), 2);
}

#[test]
fn a_removed_window_goes_back_where_it_was() {
    let (mut setup, ids) = Setup::columns(3, 0.5);
    setup.strip.move_window(ids[1], Direction::Left);
    let stacked = setup.strip.remove(ids[0]).unwrap();
    let alone = setup.strip.remove(ids[2]).unwrap();
    assert_eq!(setup.layout(), "2");
    setup.strip.restore(ids[2], alone);
    setup.strip.restore(ids[0], stacked);
    assert_eq!(setup.layout(), "1/2 3");
}

/// A small deterministic generator, so failures repeat.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % limit
    }
}

#[test]
fn no_placed_window_leaves_its_monitor() {
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    let directions = [
        Direction::Left,
        Direction::Right,
        Direction::Up,
        Direction::Down,
    ];
    let modes = [
        CenterFocused::Never,
        CenterFocused::Always,
        CenterFocused::OnOverflow,
    ];
    for round in 0..600 {
        let area = Rect::new(
            -2561,
            37,
            800 + random.below(2700) as i32,
            600 + random.below(1400) as i32,
        );
        let gaps = Gaps {
            inner: random.below(12) as i32,
            outer: [random.below(16) as i32; 4],
            smart: random.below(2) == 0,
        };
        let mut setup = Setup::default();
        for _ in 0..1 + random.below(12) {
            let id = setup.id();
            let at = random.below(8) as usize;
            let width = 0.1 + random.below(90) as f32 / 100.0;
            setup.strip.insert_column(at, id, width);
        }
        for _ in 0..20 {
            let windows = setup.strip.windows();
            let id = windows[random.below(windows.len() as u64) as usize];
            let direction = directions[random.below(4) as usize];
            match random.below(5) {
                0 => {
                    setup.strip.move_window(id, direction);
                }
                1 => setup
                    .strip
                    .resize_width(id, random.below(800) as i32 - 400, area, &gaps),
                2 => setup
                    .strip
                    .resize_height(id, random.below(800) as i32 - 400, area, &gaps),
                3 => setup
                    .strip
                    .set_min(id, (random.below(900) as i32, random.below(200) as i32)),
                _ => setup
                    .strip
                    .reveal(id, modes[random.below(3) as usize], area, &gaps),
            }
            for (_, rect) in setup.strip.compute(area, &gaps) {
                assert!(rect.w > 0 && rect.h > 0, "round {round}: {rect:?}");
                let placed = clamped(rect, area);
                assert!(
                    placed.x >= area.x && placed.right() <= area.right(),
                    "round {round}: {placed:?} outside {area:?}"
                );
            }
        }
        // The focused column ends up wholly in view.
        let focused = setup.strip.windows()[0];
        setup.strip.forget_reveal();
        setup
            .strip
            .reveal(focused, CenterFocused::Never, area, &gaps);
        let rects = setup.strip.compute(area, &gaps);
        let rect = rects.iter().find(|(id, _)| *id == focused).unwrap().1;
        assert_eq!(visibility(rect, area), Visibility::Full, "round {round}");
    }
}

#[test]
fn a_lone_window_fills_the_area_unless_told_not_to() {
    let (mut setup, ids) = Setup::columns(1, 0.5);
    assert_eq!(
        setup.dump(),
        "1: 0,0 1000x600
"
    );
    // Nothing to resize while it fills the area.
    setup.strip.resize_width(ids[0], -100, AREA, &NO_GAPS);
    setup.strip.set_expand_lone(false);
    assert_eq!(
        setup.dump(),
        "1: 0,0 500x600
"
    );
}
