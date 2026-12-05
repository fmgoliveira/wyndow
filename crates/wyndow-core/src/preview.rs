//! Where everything goes in the workspace preview (T40): the workspaces of one
//! monitor stacked top to bottom, each a scaled copy of its own layout.

use crate::geom::Rect;
use crate::model::Hwnd;

/// The part of a window shown, as its logical pixels: where it starts within
/// the window and how much of it, with the window's logical size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub shown: Rect,
    pub of: (i32, i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub window: Hwnd,
    /// Relative to the overlay.
    pub rect: Rect,
    pub part: Part,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arranged {
    /// Where each workspace's screen is, relative to the overlay.
    pub screens: Vec<Rect>,
    /// In the order they are to be drawn.
    pub tiles: Vec<Tile>,
}

/// Lays `rows`, each a workspace's windows in screen coordinates, out in an
/// overlay over `area`. A row is at most `height` (0..1) of the area high, and
/// all of them fit. A strip's columns beyond the screen stay beside it, as far
/// as the overlay reaches.
pub fn arrange(area: Rect, rows: &[Vec<(Hwnd, Rect)>], height: f32, gap: i32) -> Arranged {
    let mut arranged = Arranged::default();
    let count = i32::try_from(rows.len()).unwrap_or(i32::MAX);
    if count == 0 || area.w <= 0 || area.h <= 0 {
        return arranged;
    }
    let wanted = (area.h as f32 * height) as i32;
    let fitting = (area.h - gap.saturating_mul(count.saturating_add(1))) / count;
    let row = wanted.min(fitting).max(1);
    let scale = row as f32 / area.h as f32;
    let width = (area.w as f32 * scale).round() as i32;
    let top = (area.h - (row * count + gap * (count - 1))) / 2;
    let bounds = Rect::new(0, 0, area.w, area.h);
    let scaled = |value: i32| (value as f32 * scale).round() as i32;
    let mut y = top;
    for windows in rows {
        let screen = Rect::new((area.w - width) / 2, y, width, row);
        arranged.screens.push(screen);
        y += row + gap;
        for &(window, rect) in windows {
            // Edges are scaled, not sizes, so that neighbours stay flush.
            let left = screen.x + scaled(rect.x - area.x);
            let right = screen.x + scaled(rect.right() - area.x);
            let upper = screen.y + scaled(rect.y - area.y);
            let lower = screen.y + scaled(rect.bottom() - area.y);
            let x0 = left.max(bounds.x);
            let x1 = right.min(bounds.right());
            let y0 = upper.max(bounds.y);
            let y1 = lower.min(bounds.bottom());
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let back = |value: i32| (value as f32 / scale).round() as i32;
            let shown = Rect::new(
                back(x0 - left),
                back(y0 - upper),
                back(x1 - x0).min(rect.w),
                back(y1 - y0).min(rect.h),
            );
            arranged.tiles.push(Tile {
                window,
                rect: Rect::new(x0, y0, x1 - x0, y1 - y0),
                part: Part {
                    shown,
                    of: (rect.w, rect.h),
                },
            });
        }
    }
    arranged
}

/// Where `rest`, part of an overview over a `width` by `height` area, starts
/// and ends its zoom: the whole thing so large that `screen`, one of its
/// workspaces, fills the area.
pub fn zoomed(rest: Rect, screen: Rect, (width, height): (i32, i32)) -> Rect {
    let along = |value: i32, from: i32, size: i32, full: i32| {
        (f64::from(value - from) * f64::from(full) / f64::from(size.max(1))).round() as i32
    };
    let x = along(rest.x, screen.x, screen.w, width);
    let y = along(rest.y, screen.y, screen.h, height);
    let right = along(rest.right(), screen.x, screen.w, width);
    let bottom = along(rest.bottom(), screen.y, screen.h, height);
    Rect::new(x, y, right - x, bottom - y)
}

/// `from` and `to` mixed, `progress` 0 to 1 of the way.
pub fn between(from: Rect, to: Rect, progress: f64) -> Rect {
    let mix = |a: i32, b: i32| (f64::from(a) + f64::from(b - a) * progress).round() as i32;
    let (x, y) = (mix(from.x, to.x), mix(from.y, to.y));
    Rect::new(
        x,
        y,
        mix(from.right(), to.right()) - x,
        mix(from.bottom(), to.bottom()) - y,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(1000, 0, 1000, 800);

    #[test]
    fn rows_stack_and_a_strip_stays_side_by_side() {
        let half = |x| Rect::new(1000 + x, 0, 500, 800);
        let rows = [
            vec![
                (Hwnd(1), half(0)),
                (Hwnd(2), half(500)),
                (Hwnd(3), half(1000)),
            ],
            vec![(Hwnd(4), AREA)],
        ];
        let arranged = arrange(AREA, &rows, 0.25, 20);
        assert_eq!(arranged.screens[0], Rect::new(375, 190, 250, 200));
        assert_eq!(arranged.screens[1], Rect::new(375, 410, 250, 200));
        let rects: Vec<Rect> = arranged.tiles.iter().map(|tile| tile.rect).collect();
        // The third column is off the screen, and beside it here too.
        assert_eq!(rects[0], Rect::new(375, 190, 125, 200));
        assert_eq!(rects[1], Rect::new(500, 190, 125, 200));
        assert_eq!(rects[2], Rect::new(625, 190, 125, 200));
        assert_eq!(rects[3], arranged.screens[1]);
    }

    #[test]
    fn closed_the_shown_screen_fills_the_area() {
        let screen = Rect::new(375, 190, 250, 200);
        let size = (1000, 800);
        let full = zoomed(screen, screen, size);
        assert_eq!(full, Rect::new(0, 0, 1000, 800));
        assert!(zoomed(Rect::new(375, 410, 250, 200), screen, size).y >= 800);
        assert_eq!(between(full, screen, 0.0), full);
        assert_eq!(between(full, screen, 1.0), screen);
    }

    #[test]
    fn many_rows_shrink_to_fit_and_the_overlay_cuts_what_overhangs() {
        let rows = vec![vec![(Hwnd(1), Rect::new(-9000, 0, 5000, 800))]; 10];
        let arranged = arrange(AREA, &rows, 0.25, 10);
        assert_eq!(arranged.screens[0].h, 69);
        assert!(arranged.screens[9].bottom() <= 800);
        for tile in &arranged.tiles {
            assert!(tile.rect.x >= 0);
            assert!(tile.part.shown.x > 0 && tile.part.shown.w < tile.part.of.0);
        }
    }
}
