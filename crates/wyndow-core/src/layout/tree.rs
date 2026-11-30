//! The binary split tree of one workspace (D5, D6). Its shape comes only from
//! where each window was inserted.

use slotmap::{Key, SlotMap, new_key_type};
use smallvec::SmallVec;

use super::Gaps;
use crate::config::raw::SplitMode;
use crate::geom::{Axis, Direction, Point, Rect};

new_key_type! {
    pub struct NodeId;
    pub struct WindowId;
}

pub const MIN_RATIO: f32 = 0.1;
pub const MAX_RATIO: f32 = 0.9;

/// Tiled rects, without heap allocation up to 32 windows.
pub type Rects = SmallVec<[(WindowId, Rect); 32]>;

#[derive(Clone, Copy, Debug)]
enum Kind {
    Leaf(WindowId),
    /// `ratio` is the share of `a`, the left or top child.
    Split {
        axis: Axis,
        ratio: f32,
        a: NodeId,
        b: NodeId,
    },
}

#[derive(Clone, Copy, Debug)]
struct Node {
    parent: NodeId,
    kind: Kind,
    /// A leaf's smallest width and height; zero where unknown (T17).
    min: (i32, i32),
}

/// Where a removed window was, so it can go back (minimize, float, fullscreen).
#[derive(Clone, Copy, Debug)]
pub struct Position {
    sibling: NodeId,
    axis: Axis,
    ratio: f32,
    was_first: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Tree {
    nodes: SlotMap<NodeId, Node>,
    root: NodeId,
}

impl Tree {
    pub fn new() -> Tree {
        Tree::default()
    }

    pub fn is_empty(&self) -> bool {
        self.root.is_null()
    }

    pub fn len(&self) -> usize {
        self.nodes
            .values()
            .filter(|node| matches!(node.kind, Kind::Leaf(_)))
            .count()
    }

    pub fn contains(&self, window: WindowId) -> bool {
        self.leaf(window).is_some()
    }

    fn leaf(&self, window: WindowId) -> Option<NodeId> {
        self.nodes
            .iter()
            .find(|(_, node)| matches!(node.kind, Kind::Leaf(id) if id == window))
            .map(|(id, _)| id)
    }

    /// The windows, left to right and top to bottom.
    pub fn windows(&self) -> SmallVec<[WindowId; 32]> {
        let mut windows = SmallVec::new();
        let mut stack: SmallVec<[NodeId; 32]> = SmallVec::new();
        if !self.root.is_null() {
            stack.push(self.root);
        }
        while let Some(id) = stack.pop() {
            match self.nodes[id].kind {
                Kind::Leaf(window) => windows.push(window),
                Kind::Split { a, b, .. } => {
                    stack.push(b);
                    stack.push(a);
                }
            }
        }
        windows
    }

    /// Makes `new` the only window of an empty tree. Returns false otherwise.
    pub fn insert_root(&mut self, new: WindowId) -> bool {
        if !self.root.is_null() {
            return false;
        }
        self.root = self.nodes.insert(Node {
            parent: NodeId::null(),
            kind: Kind::Leaf(new),
            min: (0, 0),
        });
        true
    }

    /// Splits `target`'s leaf, putting `new` on `side` of it. `ratio` is the
    /// share of the left or top half.
    pub fn insert_beside(
        &mut self,
        target: WindowId,
        new: WindowId,
        side: Direction,
        ratio: f32,
    ) -> bool {
        let Some(leaf) = self.leaf(target) else {
            return false;
        };
        self.split_node(leaf, new, side.axis(), !side.is_forward(), ratio);
        true
    }

    /// Replaces `node` by a split of it and a new leaf.
    fn split_node(&mut self, node: NodeId, new: WindowId, axis: Axis, new_first: bool, ratio: f32) {
        let parent = self.nodes[node].parent;
        let leaf = self.nodes.insert(Node {
            parent: NodeId::null(),
            kind: Kind::Leaf(new),
            min: (0, 0),
        });
        let (a, b) = if new_first {
            (leaf, node)
        } else {
            (node, leaf)
        };
        let split = self.nodes.insert(Node {
            parent,
            kind: Kind::Split {
                axis,
                ratio: ratio.clamp(MIN_RATIO, MAX_RATIO),
                a,
                b,
            },
            min: (0, 0),
        });
        self.nodes[node].parent = split;
        self.nodes[leaf].parent = split;
        self.replace_child(parent, node, split);
    }

    fn replace_child(&mut self, parent: NodeId, old: NodeId, new: NodeId) {
        if parent.is_null() {
            self.root = new;
        } else if let Kind::Split { a, b, .. } = &mut self.nodes[parent].kind {
            if *a == old {
                *a = new;
            } else {
                *b = new;
            }
        }
    }

    /// Removes a window; its sibling takes the parent's place.
    pub fn remove(&mut self, window: WindowId) -> Option<Position> {
        let leaf = self.leaf(window)?;
        let parent = self.nodes[leaf].parent;
        self.nodes.remove(leaf);
        if parent.is_null() {
            self.root = NodeId::null();
            return None;
        }
        let Node {
            parent: grandparent,
            kind: Kind::Split { axis, ratio, a, b },
            ..
        } = self.nodes[parent]
        else {
            unreachable!("a leaf's parent is a split");
        };
        let was_first = a == leaf;
        let sibling = if was_first { b } else { a };
        self.nodes[sibling].parent = grandparent;
        self.replace_child(grandparent, parent, sibling);
        self.nodes.remove(parent);
        Some(Position {
            sibling,
            axis,
            ratio,
            was_first,
        })
    }

    /// Puts a removed window back, if its old sibling still exists.
    pub fn restore(&mut self, window: WindowId, position: Position) -> bool {
        if !self.nodes.contains_key(position.sibling) {
            return false;
        }
        self.split_node(
            position.sibling,
            window,
            position.axis,
            position.was_first,
            position.ratio,
        );
        true
    }

    pub fn swap(&mut self, first: WindowId, second: WindowId) -> bool {
        let (Some(a), Some(b)) = (self.leaf(first), self.leaf(second)) else {
            return false;
        };
        self.nodes[a].kind = Kind::Leaf(second);
        self.nodes[b].kind = Kind::Leaf(first);
        // A minimum goes with its window.
        let (min_a, min_b) = (self.nodes[a].min, self.nodes[b].min);
        self.nodes[a].min = min_b;
        self.nodes[b].min = min_a;
        true
    }

    /// The smallest rect `window` accepts; zero on an axis where unknown.
    pub fn set_min(&mut self, window: WindowId, min: (i32, i32)) {
        if let Some(leaf) = self.leaf(window) {
            self.nodes[leaf].min = min;
        }
    }

    /// The smallest size the subtree under `node` accepts.
    fn min_of(&self, node: NodeId, inner: i32) -> (i32, i32) {
        let entry = &self.nodes[node];
        match entry.kind {
            Kind::Leaf(_) => entry.min,
            Kind::Split { axis, a, b, .. } => {
                let (a, b) = (self.min_of(a, inner), self.min_of(b, inner));
                let sum = |x: i32, y: i32| if x + y == 0 { 0 } else { x + inner + y };
                match axis {
                    Axis::Horizontal => (sum(a.0, b.0), a.1.max(b.1)),
                    Axis::Vertical => (a.0.max(b.0), sum(a.1, b.1)),
                }
            }
        }
    }

    /// The two halves of `split`'s `rect`, honouring minimum sizes when any
    /// window has one. `None` for a leaf.
    fn split_rect(
        &self,
        split: NodeId,
        rect: Rect,
        inner: i32,
        constrained: bool,
    ) -> Option<(NodeId, Rect, NodeId, Rect)> {
        let Kind::Split { axis, ratio, a, b } = self.nodes[split].kind else {
            return None;
        };
        let (min_a, min_b) = if constrained {
            let (a, b) = (self.min_of(a, inner), self.min_of(b, inner));
            match axis {
                Axis::Horizontal => (a.0, b.0),
                Axis::Vertical => (a.1, b.1),
            }
        } else {
            (0, 0)
        };
        let (first, second) = halves(rect, axis, ratio, inner, min_a, min_b);
        Some((a, first, b, second))
    }

    fn constrained(&self) -> bool {
        self.nodes.values().any(|node| node.min != (0, 0))
    }

    /// The windows of the first split whose two sides cannot both have their
    /// minimum size, those with a minimum on that axis only.
    pub fn conflict(&self, work_area: Rect, gaps: &Gaps) -> SmallVec<[WindowId; 4]> {
        let mut found = SmallVec::new();
        if !self.constrained() {
            return found;
        }
        let mut stack: SmallVec<[(NodeId, Rect); 32]> = SmallVec::new();
        stack.push((self.root, gaps.inside(work_area)));
        while let Some((id, rect)) = stack.pop() {
            let Kind::Split { axis, a, b, .. } = self.nodes[id].kind else {
                continue;
            };
            let along = |size: (i32, i32)| match axis {
                Axis::Horizontal => size.0,
                Axis::Vertical => size.1,
            };
            let (min_a, min_b) = (
                along(self.min_of(a, gaps.inner)),
                along(self.min_of(b, gaps.inner)),
            );
            if (min_a > 0 || min_b > 0) && min_a + min_b > along((rect.w, rect.h)) - gaps.inner {
                let mut below: SmallVec<[NodeId; 32]> = SmallVec::new();
                below.push(id);
                while let Some(node) = below.pop() {
                    match self.nodes[node].kind {
                        Kind::Leaf(window) if along(self.nodes[node].min) > 0 => found.push(window),
                        Kind::Leaf(_) => {}
                        Kind::Split { a, b, .. } => below.extend([a, b]),
                    }
                }
                return found;
            }
            if let Some((a, first, b, second)) = self.split_rect(id, rect, gaps.inner, true) {
                stack.push((b, second));
                stack.push((a, first));
            }
        }
        found
    }

    /// The axis of the split that holds `window`; `None` if it is alone.
    pub fn parent_axis(&self, window: WindowId) -> Option<Axis> {
        let parent = self.nodes[self.leaf(window)?].parent;
        match self.nodes.get(parent)?.kind {
            Kind::Split { axis, .. } => Some(axis),
            Kind::Leaf(_) => None,
        }
    }

    /// Gives each split the ratio of the windows on its two sides, so that all
    /// windows get the same area (as far as the ratio limits allow).
    pub fn equalize(&mut self) {
        if !self.root.is_null() {
            self.equalize_under(self.root);
        }
    }

    /// Returns how many windows are under `node`.
    fn equalize_under(&mut self, node: NodeId) -> u16 {
        let Kind::Split { a, b, .. } = self.nodes[node].kind else {
            return 1;
        };
        let (first, second) = (self.equalize_under(a), self.equalize_under(b));
        if let Kind::Split { ratio, .. } = &mut self.nodes[node].kind {
            *ratio = (f32::from(first) / f32::from(first + second)).clamp(MIN_RATIO, MAX_RATIO);
        }
        first + second
    }

    /// Flips the axis of the split that holds `window`. False if it is alone.
    pub fn rotate(&mut self, window: WindowId) -> bool {
        let Some(leaf) = self.leaf(window) else {
            return false;
        };
        let parent = self.nodes[leaf].parent;
        if parent.is_null() {
            return false;
        }
        let Kind::Split { ref mut axis, .. } = self.nodes[parent].kind else {
            return false;
        };
        *axis = match *axis {
            Axis::Horizontal => Axis::Vertical,
            Axis::Vertical => Axis::Horizontal,
        };
        true
    }

    /// The rects of every window inside `work_area`. The last child of a split
    /// takes the rounding remainder, so there are no seams.
    pub fn compute(&self, work_area: Rect, gaps: &Gaps) -> Rects {
        let mut rects = Rects::new();
        if self.root.is_null() {
            return rects;
        }
        if gaps.smart
            && let Kind::Leaf(window) = self.nodes[self.root].kind
        {
            rects.push((window, work_area));
            return rects;
        }
        self.visit(gaps.inside(work_area), gaps.inner, &mut |node, rect| {
            if let Kind::Leaf(window) = node.kind {
                rects.push((window, rect));
            }
        });
        rects
    }

    /// Calls `each` with every node and its rect, parents first.
    fn visit(&self, area: Rect, inner: i32, each: &mut impl FnMut(&Node, Rect)) {
        let mut stack: SmallVec<[(NodeId, Rect); 32]> = SmallVec::new();
        if !self.root.is_null() {
            stack.push((self.root, area));
        }
        let constrained = self.constrained();
        while let Some((id, rect)) = stack.pop() {
            let node = &self.nodes[id];
            each(node, rect);
            if let Some((a, first, b, second)) = self.split_rect(id, rect, inner, constrained) {
                stack.push((b, second));
                stack.push((a, first));
            }
        }
    }

    fn node_rect(&self, node: NodeId, area: Rect, inner: i32) -> Rect {
        let mut path: SmallVec<[NodeId; 32]> = SmallVec::new();
        let mut current = node;
        while !current.is_null() {
            path.push(current);
            current = self.nodes[current].parent;
        }
        let mut rect = area;
        let constrained = self.constrained();
        for pair in path.windows(2).rev() {
            let (child, parent) = (pair[0], pair[1]);
            if let Some((a, first, _, second)) = self.split_rect(parent, rect, inner, constrained) {
                rect = if a == child { first } else { second };
            }
        }
        rect
    }

    /// The nearest ancestor split along `axis`, and whether `window` is in its
    /// first half. With `first_half` set, only a split where it is in that half.
    fn ancestor(
        &self,
        window: WindowId,
        axis: Axis,
        first_half: Option<bool>,
    ) -> Option<(NodeId, bool)> {
        let mut child = self.leaf(window)?;
        loop {
            let parent = self.nodes[child].parent;
            if parent.is_null() {
                return None;
            }
            if let Kind::Split {
                axis: split_axis,
                a,
                ..
            } = self.nodes[parent].kind
            {
                let first = a == child;
                if split_axis == axis && first_half.is_none_or(|wanted| wanted == first) {
                    return Some((parent, first));
                }
            }
            child = parent;
        }
    }

    /// The border that resizing `window` along `axis` moves: a line of no
    /// width between the split's two sides, and the first side's share.
    pub fn resize_border(
        &self,
        window: WindowId,
        axis: Axis,
        work_area: Rect,
        gaps: &Gaps,
    ) -> Option<(Rect, f32)> {
        let (split, _) = self.ancestor(window, axis, None)?;
        let rect = self.node_rect(split, gaps.inside(work_area), gaps.inner);
        let (_, first, _, second) = self.split_rect(split, rect, gaps.inner, self.constrained())?;
        Some(match axis {
            Axis::Horizontal => {
                let x = (first.right() + second.x) / 2;
                let share = first.w as f32 / (first.w + second.w).max(1) as f32;
                (Rect::new(x, rect.y, 0, rect.h), share)
            }
            Axis::Vertical => {
                let y = (first.bottom() + second.y) / 2;
                let share = first.h as f32 / (first.h + second.h).max(1) as f32;
                (Rect::new(rect.x, y, rect.w, 0), share)
            }
        })
    }

    fn shift(&mut self, split: NodeId, work_area: Rect, gaps: &Gaps, pixels: i32) -> bool {
        let rect = self.node_rect(split, gaps.inside(work_area), gaps.inner);
        let Kind::Split { axis, ratio, .. } = self.nodes[split].kind else {
            return false;
        };
        let along = |rect: Rect| match axis {
            Axis::Horizontal => rect.w,
            Axis::Vertical => rect.h,
        };
        let extent = along(rect) - gaps.inner;
        if extent <= 0 {
            return false;
        }
        // From where the split is seen, which a minimum size may have moved.
        let mut current = ratio;
        if self.constrained()
            && let Some((_, first, _, _)) = self.split_rect(split, rect, gaps.inner, true)
            && first != halves(rect, axis, ratio, gaps.inner, 0, 0).0
        {
            current = along(first) as f32 / extent as f32;
        }
        let new = (current + pixels as f32 / extent as f32).clamp(MIN_RATIO, MAX_RATIO);
        let Kind::Split { ref mut ratio, .. } = self.nodes[split].kind else {
            return false;
        };
        let changed = new != *ratio;
        *ratio = new;
        changed
    }

    /// Grows (`pixels > 0`) or shrinks a window along `axis` by moving the
    /// nearest split on that axis.
    pub fn resize(
        &mut self,
        window: WindowId,
        axis: Axis,
        pixels: i32,
        work_area: Rect,
        gaps: &Gaps,
    ) -> bool {
        let Some((split, first)) = self.ancestor(window, axis, None) else {
            return false;
        };
        let pixels = if first { pixels } else { -pixels };
        self.shift(split, work_area, gaps, pixels)
    }

    /// Moves the border on `edge` of a window by `pixels` towards the right or
    /// bottom, as after a mouse resize. A work area edge does not move.
    pub fn move_edge(
        &mut self,
        window: WindowId,
        edge: Direction,
        pixels: i32,
        work_area: Rect,
        gaps: &Gaps,
    ) -> bool {
        // The right or bottom edge of a window is the border of a split in whose
        // first half it sits.
        match self.ancestor(window, edge.axis(), Some(edge.is_forward())) {
            Some((split, _)) => self.shift(split, work_area, gaps, pixels),
            None => false,
        }
    }

    /// The side and axis on which a new window goes into `target`'s rect (D6).
    pub fn side_for(rect: Rect, mode: SplitMode, cursor: Option<Point>) -> Direction {
        let longest = if rect.w >= rect.h {
            Direction::Right
        } else {
            Direction::Down
        };
        let Some(cursor) = cursor.filter(|point| rect.contains(*point)) else {
            return longest;
        };
        match mode {
            SplitMode::Longest => longest,
            // The tile's shape picks the axis, the cursor's half the side.
            SplitMode::Dwindle => match longest.axis() {
                Axis::Horizontal if cursor.x < rect.center().x => Direction::Left,
                Axis::Horizontal => Direction::Right,
                Axis::Vertical if cursor.y < rect.center().y => Direction::Up,
                Axis::Vertical => Direction::Down,
            },
            // The nearest edge, each distance taken as a share of the tile.
            SplitMode::Proportional => {
                let share = |distance: i32, extent: i32| {
                    i64::from(distance) * i64::from(rect.w) * i64::from(rect.h)
                        / i64::from(extent.max(1))
                };
                [
                    (share(cursor.x - rect.x, rect.w), Direction::Left),
                    (share(rect.right() - 1 - cursor.x, rect.w), Direction::Right),
                    (share(cursor.y - rect.y, rect.h), Direction::Up),
                    (share(rect.bottom() - 1 - cursor.y, rect.h), Direction::Down),
                ]
                .into_iter()
                .min_by_key(|(distance, _)| *distance)
                .map_or(longest, |(_, side)| side)
            }
        }
    }
}

/// The windows touching the `edge` of the laid out area, with their rects.
pub fn along_edge(rects: &Rects, edge: Direction) -> Rects {
    let distance = |rect: &Rect| match edge {
        Direction::Left => rect.x,
        Direction::Right => -rect.right(),
        Direction::Up => rect.y,
        Direction::Down => -rect.bottom(),
    };
    let nearest = rects.iter().map(|(_, rect)| distance(rect)).min();
    rects
        .iter()
        .filter(|(_, rect)| Some(distance(rect)) == nearest)
        .copied()
        .collect()
}

/// `min_first` and `min_second` move the split when both fit.
fn halves(
    rect: Rect,
    axis: Axis,
    ratio: f32,
    inner: i32,
    min_first: i32,
    min_second: i32,
) -> (Rect, Rect) {
    let extent = match axis {
        Axis::Horizontal => rect.w,
        Axis::Vertical => rect.h,
    };
    let usable = (extent - inner).max(2);
    let mut first = ((usable as f32 * ratio).round() as i32).clamp(1, usable - 1);
    if min_first + min_second <= usable {
        first = first.clamp(
            min_first.clamp(1, usable - 1),
            (usable - min_second).clamp(1, usable - 1),
        );
    }
    let second = usable - first;
    match axis {
        Axis::Horizontal => (
            Rect::new(rect.x, rect.y, first, rect.h),
            Rect::new(rect.x + first + inner, rect.y, second, rect.h),
        ),
        Axis::Vertical => (
            Rect::new(rect.x, rect.y, rect.w, first),
            Rect::new(rect.x, rect.y + first + inner, rect.w, second),
        ),
    }
}

/// The window next to `from` in `direction`: the nearest facing edge, then the
/// most recently focused (`recency` lists windows, most recent first).
pub fn neighbour(
    rects: &[(WindowId, Rect)],
    from: WindowId,
    direction: Direction,
    recency: &[WindowId],
) -> Option<WindowId> {
    let origin = rects.iter().find(|(id, _)| *id == from)?.1;
    rects
        .iter()
        .filter(|(id, rect)| *id != from && origin.shared_edge(*rect, direction) > 0)
        .filter_map(|(id, rect)| {
            let gap = origin.gap_towards(*rect, direction)?;
            let rank = recency
                .iter()
                .position(|window| window == id)
                .unwrap_or(usize::MAX);
            Some((gap, rank, *id))
        })
        .min_by_key(|(gap, rank, _)| (*gap, *rank))
        .map(|(_, _, id)| id)
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
