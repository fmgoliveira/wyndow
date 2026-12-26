//! The scrolling strip of one workspace (D7): columns side by side, each a
//! vertical stack, seen through a viewport the width of the work area.
//!
//! [`Strip::compute`] gives logical rects, which may lie outside the monitor.
//! [`visibility`] and [`clamped`] turn them into what a real window may do: it
//! is never placed outside its monitor.

use smallvec::SmallVec;

use super::{Gaps, Rects, WindowId};
use crate::config::raw::CenterFocused;
use crate::geom::{Axis, Direction, Point, Rect};

/// The narrowest and widest a column gets, as shares of the work area.
pub const MIN_WIDTH: f32 = 0.1;
pub const MAX_WIDTH: f32 = 1.0;
/// The smallest share a window keeps of its column.
const MIN_SHARE: f32 = 0.1;

#[derive(Clone, Copy, Debug)]
struct Tile {
    window: WindowId,
    /// Its part of the column's height, against the other shares.
    share: f32,
    /// Its smallest width and height; zero where unknown (T17).
    min: (i32, i32),
}

#[derive(Clone, Debug)]
struct Column {
    tiles: SmallVec<[Tile; 4]>,
    width: f32,
}

impl Column {
    fn new(window: WindowId, width: f32) -> Column {
        let mut tiles = SmallVec::new();
        tiles.push(Tile {
            window,
            share: 1.0,
            min: (0, 0),
        });
        Column { tiles, width }
    }

    fn average_share(&self) -> f32 {
        self.tiles.iter().map(|tile| tile.share).sum::<f32>() / self.tiles.len().max(1) as f32
    }
}

/// Where a removed window was, so it can go back.
#[derive(Clone, Copy, Debug)]
pub struct StripPosition {
    column: usize,
    /// A window of the column it shared, if it was not alone.
    beside: Option<WindowId>,
    row: usize,
    width: f32,
}

/// How much of a window's logical rect the monitor can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Full,
    Partial,
    Hidden,
}

pub fn visibility(rect: Rect, area: Rect) -> Visibility {
    if rect.x >= area.x && rect.right() <= area.right() {
        Visibility::Full
    } else if rect.right() > area.x && rect.x < area.right() {
        Visibility::Partial
    } else {
        Visibility::Hidden
    }
}

/// `rect` moved sideways until it lies inside `area`.
pub fn clamped(rect: Rect, area: Rect) -> Rect {
    let w = rect.w.min(area.w);
    let x = rect.x.clamp(area.x, area.right() - w);
    Rect::new(x, rect.y, w, rect.h)
}

#[derive(Clone, Debug, Default)]
pub struct Strip {
    columns: Vec<Column>,
    /// How far the viewport's left edge is into the strip.
    offset: i32,
    /// Counts the changes that move columns about.
    revision: u32,
    /// The focused window and revision the viewport was last brought to.
    revealed: Option<(WindowId, u32)>,
    /// A window alone keeps its column's width instead of taking it all.
    keep_lone_width: bool,
}

impl Strip {
    pub fn new() -> Strip {
        Strip::default()
    }

    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    /// `scroll.expand_lone_window`.
    pub fn set_expand_lone(&mut self, expand: bool) {
        if self.keep_lone_width == expand {
            self.keep_lone_width = !expand;
            self.changed();
        }
    }

    /// One window on the whole strip.
    fn alone(&self) -> bool {
        self.columns.len() == 1 && self.columns[0].tiles.len() == 1
    }

    fn expanded(&self) -> bool {
        !self.keep_lone_width && self.alone()
    }

    pub fn offset(&self) -> i32 {
        self.offset
    }

    /// Puts the viewport's left edge `offset` into the strip (T52).
    pub fn set_offset(&mut self, offset: i32) {
        self.offset = offset;
    }

    /// Where a swipe may leave the viewport: each column centred under
    /// `center_focused: always`, else with each column against the left or the
    /// right edge. With the column each one is for.
    pub fn landings(
        &self,
        mode: CenterFocused,
        work_area: Rect,
        gaps: &Gaps,
    ) -> SmallVec<[(usize, i32); 32]> {
        let inside = self.inside(work_area, gaps);
        let spans = self.spans(inside, gaps.inner);
        let total = spans.last().map_or(0, |(start, width)| start + width);
        let range = (total - inside.w).max(0);
        let mut landings = SmallVec::new();
        for (column, (start, width)) in spans.into_iter().enumerate() {
            if mode == CenterFocused::Always {
                landings.push((column, start - (inside.w - width) / 2));
            } else {
                landings.push((column, start.clamp(0, range)));
                landings.push((column, (start + width - inside.w).clamp(0, range)));
            }
        }
        landings
    }

    pub fn column_count(&self) -> usize {
        self.columns.len()
    }

    fn find(&self, window: WindowId) -> Option<(usize, usize)> {
        self.columns.iter().enumerate().find_map(|(index, column)| {
            let row = column.tiles.iter().position(|tile| tile.window == window)?;
            Some((index, row))
        })
    }

    pub fn contains(&self, window: WindowId) -> bool {
        self.find(window).is_some()
    }

    pub fn column_of(&self, window: WindowId) -> Option<usize> {
        self.find(window).map(|(column, _)| column)
    }

    /// Every window, left to right and top to bottom.
    pub fn windows(&self) -> SmallVec<[WindowId; 32]> {
        self.columns
            .iter()
            .flat_map(|column| column.tiles.iter().map(|tile| tile.window))
            .collect()
    }

    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// A new column holding `window`, `at` columns from the left.
    pub fn insert_column(&mut self, at: usize, window: WindowId, width: f32) {
        let column = Column::new(window, width.clamp(MIN_WIDTH, MAX_WIDTH));
        self.columns.insert(at.min(self.columns.len()), column);
        self.changed();
    }

    /// Puts `window` at the bottom of the column of `with`.
    pub fn stack(&mut self, with: WindowId, window: WindowId) -> bool {
        let Some((index, _)) = self.find(with) else {
            return false;
        };
        let column = &mut self.columns[index];
        let share = column.average_share();
        column.tiles.push(Tile {
            window,
            share,
            min: (0, 0),
        });
        self.changed();
        true
    }

    /// Where a new window goes (D6 on the horizontal axis): left or right of
    /// the column under the cursor by the half it is in, else right of the
    /// `focused` window's column, else at the end.
    pub fn insertion(
        &self,
        rects: &Rects,
        cursor: Option<Point>,
        focused: Option<WindowId>,
    ) -> usize {
        let under = cursor.and_then(|point| {
            rects
                .iter()
                .find(|(_, rect)| rect.contains(point))
                .and_then(|(id, rect)| {
                    let column = self.column_of(*id)?;
                    Some(column + usize::from(point.x >= rect.center().x))
                })
        });
        under
            .or_else(|| focused.and_then(|id| self.column_of(id)).map(|at| at + 1))
            .unwrap_or(self.columns.len())
    }

    pub fn remove(&mut self, window: WindowId) -> Option<StripPosition> {
        let (index, row) = self.find(window)?;
        let column = &mut self.columns[index];
        column.tiles.remove(row);
        let position = StripPosition {
            column: index,
            beside: column.tiles.first().map(|tile| tile.window),
            row,
            width: column.width,
        };
        if column.tiles.is_empty() {
            self.columns.remove(index);
        }
        self.changed();
        Some(position)
    }

    /// Puts a removed window back: into the column it shared, if that is still
    /// there, else as a column of its own where it was.
    pub fn restore(&mut self, window: WindowId, position: StripPosition) {
        if let Some((index, _)) = position.beside.and_then(|id| self.find(id)) {
            let column = &mut self.columns[index];
            let share = column.average_share();
            let row = position.row.min(column.tiles.len());
            column.tiles.insert(
                row,
                Tile {
                    window,
                    share,
                    min: (0, 0),
                },
            );
            self.changed();
        } else {
            self.insert_column(position.column, window, position.width);
        }
    }

    pub fn set_min(&mut self, window: WindowId, min: (i32, i32)) {
        if let Some((column, row)) = self.find(window) {
            self.columns[column].tiles[row].min = min;
        }
    }

    /// The area windows are laid out in: no gaps for one window alone.
    fn inside(&self, work_area: Rect, gaps: &Gaps) -> Rect {
        if gaps.smart && self.alone() {
            work_area
        } else {
            gaps.inside(work_area)
        }
    }

    fn width_px(&self, column: &Column, inside: Rect, inner: i32) -> i32 {
        if self.expanded() {
            return inside.w.max(1);
        }
        // Two columns of 50 % and their gap fill the area exactly.
        let share = ((inside.w + inner) as f32 * column.width).round() as i32 - inner;
        let min = column
            .tiles
            .iter()
            .map(|tile| tile.min.0)
            .max()
            .unwrap_or(0);
        share.max(min).clamp(1, inside.w.max(1))
    }

    /// Where each column starts and how wide it is, in strip coordinates.
    fn spans(&self, inside: Rect, inner: i32) -> SmallVec<[(i32, i32); 16]> {
        let mut start = 0;
        self.columns
            .iter()
            .map(|column| {
                let width = self.width_px(column, inside, inner);
                let span = (start, width);
                start += width + inner;
                span
            })
            .collect()
    }

    /// The logical rect of every window with the viewport where it is.
    pub fn compute(&self, work_area: Rect, gaps: &Gaps) -> Rects {
        let mut rects = Rects::new();
        if self.columns.is_empty() {
            return rects;
        }
        let inside = self.inside(work_area, gaps);
        let spans = self.spans(inside, gaps.inner);
        for (column, (start, width)) in self.columns.iter().zip(spans) {
            let x = inside.x + start - self.offset;
            let heights = heights(&column.tiles, inside.h, gaps.inner);
            let mut y = inside.y;
            for (tile, height) in column.tiles.iter().zip(heights) {
                rects.push((tile.window, Rect::new(x, y, width, height)));
                y += height + gaps.inner;
            }
        }
        rects
    }

    /// Scrolls so that `focused`'s column is seen as `mode` asks. Does nothing
    /// while neither the focus nor the columns have changed.
    pub fn reveal(&mut self, focused: WindowId, mode: CenterFocused, work_area: Rect, gaps: &Gaps) {
        let Some(column) = self.column_of(focused) else {
            return;
        };
        if self.revealed == Some((focused, self.revision)) {
            return;
        }
        let previous = self
            .revealed
            .filter(|(id, _)| *id != focused)
            .and_then(|(id, _)| self.column_of(id));
        self.revealed = Some((focused, self.revision));

        let inside = self.inside(work_area, gaps);
        let spans = self.spans(inside, gaps.inner);
        let (start, width) = spans[column];
        let centered = start - (inside.w - width) / 2;
        let center = match mode {
            CenterFocused::Always => true,
            CenterFocused::Never => false,
            // It and the column left behind cannot be seen together.
            CenterFocused::OnOverflow => previous.is_some_and(|previous| {
                let (other, other_width) = spans[previous];
                let span = (start + width).max(other + other_width) - start.min(other);
                span > inside.w
            }),
        };
        if center {
            self.offset = centered;
            return;
        }
        let total = spans.last().map_or(0, |(start, width)| start + width);
        let range = 0..=(total - inside.w).max(0);
        // A centred column at an end stays so until the focus or columns move.
        let mut offset = self.offset.clamp(*range.start(), *range.end());
        offset = offset.max(start + width - inside.w).min(start);
        self.offset = offset;
    }

    /// Brings the viewport to the focused column again.
    pub fn forget_reveal(&mut self) {
        self.revealed = None;
    }

    /// Moves the viewport by the distance between two columns, for
    /// `scroll --direction`.
    pub fn scroll_between(&mut self, from: WindowId, to: WindowId, work_area: Rect, gaps: &Gaps) {
        let (Some(from), Some(to)) = (self.column_of(from), self.column_of(to)) else {
            return;
        };
        let inside = self.inside(work_area, gaps);
        let spans = self.spans(inside, gaps.inner);
        let total = spans.last().map_or(0, |(start, width)| start + width);
        let range = (total - inside.w).max(0);
        let step = spans[to].0 - spans[from].0;
        self.offset = (self.offset + step).clamp(0, range.max(self.offset.min(range)));
    }

    /// The window `direction` from `from`: up and down within the column, left
    /// and right the most recently focused one of the next column. `recency`
    /// lists windows, most recent first.
    pub fn neighbour(
        &self,
        from: WindowId,
        direction: Direction,
        recency: &[WindowId],
    ) -> Option<WindowId> {
        let (column, row) = self.find(from)?;
        let tiles = &self.columns[column].tiles;
        match direction {
            Direction::Up => row.checked_sub(1).map(|row| tiles[row].window),
            Direction::Down => tiles.get(row + 1).map(|tile| tile.window),
            Direction::Left | Direction::Right => {
                let next = if direction == Direction::Left {
                    column.checked_sub(1)?
                } else {
                    column + 1
                };
                let tiles = &self.columns.get(next)?.tiles;
                recency
                    .iter()
                    .copied()
                    .find(|id| tiles.iter().any(|tile| tile.window == *id))
                    .or_else(|| tiles.first().map(|tile| tile.window))
            }
        }
    }

    /// `move --direction`. Up and down swap within the column. Left and right
    /// take a stacked window out into a column of its own, and put a lone one
    /// into the next column. False at the strip's edge.
    pub fn move_window(&mut self, window: WindowId, direction: Direction) -> bool {
        let Some((column, row)) = self.find(window) else {
            return false;
        };
        let count = self.columns[column].tiles.len();
        match direction {
            Direction::Up | Direction::Down => {
                let other = if direction == Direction::Up {
                    row.checked_sub(1)
                } else {
                    Some(row + 1).filter(|other| *other < count)
                };
                let Some(other) = other else { return false };
                self.columns[column].tiles.swap(row, other);
            }
            Direction::Left | Direction::Right if count > 1 => {
                let width = self.columns[column].width;
                let tile = self.columns[column].tiles.remove(row);
                let at = column + usize::from(direction == Direction::Right);
                let mut own = Column::new(window, width);
                own.tiles[0].min = tile.min;
                self.columns.insert(at, own);
            }
            Direction::Left | Direction::Right => {
                let next = if direction == Direction::Left {
                    column.checked_sub(1)
                } else {
                    Some(column + 1).filter(|next| *next < self.columns.len())
                };
                let Some(next) = next else { return false };
                let mut tile = self.columns[column].tiles[0];
                tile.share = self.columns[next].average_share();
                self.columns[next].tiles.push(tile);
                self.columns.remove(column);
            }
        }
        self.changed();
        true
    }

    /// Changes the width of `window`'s column by `pixels`.
    pub fn resize_width(&mut self, window: WindowId, pixels: i32, work_area: Rect, gaps: &Gaps) {
        let Some((index, _)) = self.find(window) else {
            return;
        };
        // Filling the area: there is no width to change.
        if self.expanded() {
            return;
        }
        let inside = self.inside(work_area, gaps);
        let whole = (inside.w + gaps.inner).max(1) as f32;
        let now = self.width_px(&self.columns[index], inside, gaps.inner);
        let width = (now + pixels + gaps.inner) as f32 / whole;
        self.columns[index].width = width.clamp(MIN_WIDTH, MAX_WIDTH);
        self.changed();
    }

    /// Grows or shrinks `window` by `pixels` of height, taken from or given to
    /// its neighbour in the column: the one below, else the one above.
    pub fn resize_height(&mut self, window: WindowId, pixels: i32, work_area: Rect, gaps: &Gaps) {
        let Some((_, row)) = self.find(window) else {
            return;
        };
        let edge = self.edge_pair(window, row);
        let pixels = if edge == Some(row) { pixels } else { -pixels };
        if let Some(above) = edge {
            self.shift(window, above, pixels, work_area, gaps);
        }
    }

    /// As [`super::Tree::resize_border`]: the column's right edge with its
    /// share of the viewport, or the border within the stack.
    pub fn resize_border(
        &self,
        window: WindowId,
        axis: Axis,
        work_area: Rect,
        gaps: &Gaps,
    ) -> Option<(Rect, f32)> {
        let (column, row) = self.find(window)?;
        let rects = self.compute(work_area, gaps);
        let of = |id: WindowId| rects.iter().find(|(of, _)| *of == id).map(|(_, r)| *r);
        match axis {
            Axis::Horizontal => {
                let rect = of(window)?;
                let x = (rect.right() + gaps.inner / 2).min(work_area.right());
                let line = Rect::new(x, work_area.y, 0, work_area.h);
                Some((line, self.columns[column].width))
            }
            Axis::Vertical => {
                let above = self.edge_pair(window, row)?;
                let tiles = &self.columns[column].tiles;
                let upper = of(tiles[above].window)?;
                let lower = of(tiles.get(above + 1)?.window)?;
                let y = (upper.bottom() + lower.y) / 2;
                let share = upper.h as f32 / (upper.h + lower.h).max(1) as f32;
                Some((Rect::new(upper.x, y, upper.w, 0), share))
            }
        }
    }

    /// The upper row of the border that resizing `window` moves.
    fn edge_pair(&self, window: WindowId, row: usize) -> Option<usize> {
        let (column, _) = self.find(window)?;
        let count = self.columns[column].tiles.len();
        if row + 1 < count {
            Some(row)
        } else {
            row.checked_sub(1)
        }
    }

    /// Moves the top or bottom border of `window` by `pixels` downwards, or
    /// its column's width, as after a mouse resize.
    pub fn move_edge(
        &mut self,
        window: WindowId,
        edge: Direction,
        pixels: i32,
        work_area: Rect,
        gaps: &Gaps,
    ) {
        let Some((_, row)) = self.find(window) else {
            return;
        };
        match edge {
            Direction::Left => self.resize_width(window, -pixels, work_area, gaps),
            Direction::Right => self.resize_width(window, pixels, work_area, gaps),
            Direction::Up => {
                if let Some(above) = row.checked_sub(1) {
                    self.shift(window, above, pixels, work_area, gaps);
                }
            }
            Direction::Down => self.shift(window, row, pixels, work_area, gaps),
        }
    }

    /// Moves the border below row `above` of `window`'s column down.
    fn shift(&mut self, window: WindowId, above: usize, pixels: i32, area: Rect, gaps: &Gaps) {
        let Some((column, _)) = self.find(window) else {
            return;
        };
        let inside = self.inside(area, gaps);
        let tiles = &mut self.columns[column].tiles;
        if above + 1 >= tiles.len() {
            return;
        }
        let heights = heights(tiles, inside.h, gaps.inner);
        let both = heights[above] + heights[above + 1];
        let share = tiles[above].share + tiles[above + 1].share;
        let upper = ((heights[above] + pixels) as f32 / both.max(1) as f32)
            .clamp(MIN_SHARE, 1.0 - MIN_SHARE);
        tiles[above].share = share * upper;
        tiles[above + 1].share = share * (1.0 - upper);
        self.changed();
    }

    /// Every window of `window`'s column the same height.
    pub fn equalize_column(&mut self, window: WindowId) {
        if let Some((column, _)) = self.find(window) {
            for tile in &mut self.columns[column].tiles {
                tile.share = 1.0;
            }
            self.changed();
        }
    }

    /// The windows of the columns that cannot give each its minimum.
    pub fn conflict(&self, work_area: Rect, gaps: &Gaps) -> SmallVec<[WindowId; 4]> {
        let inside = self.inside(work_area, gaps);
        let mut conflicting = SmallVec::new();
        for column in &self.columns {
            let gaps_between = gaps.inner * (column.tiles.len() as i32 - 1);
            let heights: i32 = column.tiles.iter().map(|tile| tile.min.1).sum();
            let too_tall = heights > inside.h - gaps_between;
            for tile in &column.tiles {
                if (too_tall && tile.min.1 > 0) || tile.min.0 > inside.w {
                    conflicting.push(tile.window);
                }
            }
        }
        conflicting
    }

    /// The columns from left to right, each its windows from top to bottom.
    pub fn columns(&self) -> impl Iterator<Item = SmallVec<[WindowId; 4]>> {
        self.columns
            .iter()
            .map(|column| column.tiles.iter().map(|tile| tile.window).collect())
    }
}

/// The heights of a column's windows. Minimums are met where they all fit, and
/// the last window takes the rounding remainder.
fn heights(tiles: &[Tile], total: i32, inner: i32) -> SmallVec<[i32; 4]> {
    let count = tiles.len();
    let usable = (total - inner * (count as i32 - 1)).max(count as i32);
    let fits = tiles.iter().map(|tile| tile.min.1).sum::<i32>() <= usable;
    let shares: f32 = tiles.iter().map(|tile| tile.share).sum();
    let mut heights: SmallVec<[i32; 4]> = tiles
        .iter()
        .map(|tile| ((usable as f32 * tile.share / shares).round() as i32).max(1))
        .collect();
    if fits {
        // Raise the short ones and take it from those with room to spare.
        let mut owed = 0;
        for (height, tile) in heights.iter_mut().zip(tiles) {
            if *height < tile.min.1 {
                owed += tile.min.1 - *height;
                *height = tile.min.1;
            }
        }
        for (height, tile) in heights.iter_mut().zip(tiles) {
            let spare = (*height - tile.min.1.max(1)).clamp(0, owed);
            *height -= spare;
            owed -= spare;
        }
    }
    let used: i32 = heights.iter().take(count.saturating_sub(1)).sum();
    if let Some(last) = heights.last_mut() {
        *last = (usable - used).max(1);
    }
    heights
}

#[cfg(test)]
#[path = "strip_tests.rs"]
mod tests;
