//! Layout and drag geometry in world coordinates. No document or history
//! mutations occur while planning a layout or resolving a pointer frame.
use super::{Board, DocumentError, Node, Position, document};
use std::collections::BTreeSet;

const LINE_GAP: f64 = 80.;
const COLUMN_GAP: f64 = 100.;
const ROW_GAP: f64 = 52.;
const CLEARANCE: f64 = 24.;

// A selected group is a single layout item. An unselected group is also a
// single obstacle unless the user is editing individual nodes inside it.
// All input edges retain their actual endpoints in the saved graph.
#[derive(Clone, Copy, Default)]
pub(super) struct Bounds {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) w: f64,
    pub(super) h: f64,
}

impl Bounds {
    fn include(&mut self, n: &Node, levels: usize) {
        let pad = levels as f64 * crate::GROUP_PADDING;
        let (x, y) = (n.x - pad, n.y - pad);
        if self.w == 0. {
            *self = Self {
                x,
                y,
                w: n.w + 2. * pad,
                h: n.h + 2. * pad,
            };
        } else {
            let right = (self.x + self.w).max(n.x + n.w + pad);
            let bottom = (self.y + self.h).max(n.y + n.h + pad);
            self.x = self.x.min(x);
            self.y = self.y.min(y);
            self.w = right - self.x;
            self.h = bottom - self.y;
        }
    }
}

pub(super) struct Geometry {
    owner: Vec<usize>,
    pub(super) bounds: Vec<Bounds>,
    pub(super) fixed: Vec<bool>,
    has_frames: bool,
}

impl Geometry {
    pub(super) fn new(board: &Board, ids: &mut Vec<usize>) -> Result<Self, DocumentError> {
        let tree = board.groups()?;
        let len = board.nodes.len();
        let mut collapse = vec![true; len];
        for &i in ids.iter() {
            for (p, _) in tree.ancestors(&board.nodes[i]) {
                collapse[p] = false;
            }
        }
        for &i in ids.iter() {
            collapse[i] = true;
        }
        let mut result = Self {
            owner: (0..len).collect(),
            bounds: vec![Bounds::default(); len],
            fixed: vec![false; len],
            has_frames: false,
        };
        for (i, n) in board.visible_nodes() {
            let mut root = i;
            let mut locked = n.locked;
            let mut depth = usize::from(n.group_id.is_some());
            let mut levels = if collapse[i] { depth } else { 0 };
            for (p, ancestor) in tree.ancestors(n) {
                depth += 1;
                locked |= ancestor.locked;
                if collapse[p] {
                    root = p;
                    levels = depth;
                }
            }
            result.owner[i] = root;
            result.fixed[root] |= locked;
            result.has_frames |= levels > 0;
            result.bounds[root].include(n, levels);
        }
        ids.retain(|&i| result.owner[i] == i);
        Ok(result)
    }

    // Translate the whole subtree by its frame offset. Preserve exact values
    // on unchanged axes, even for fractional positions at large coordinates.
    pub(super) fn expand(&self, board: &Board, mut planned: Vec<Position>) -> Vec<Position> {
        planned.retain(|&(i, _, _)| !self.fixed[i]);
        if !self.has_frames {
            return planned;
        }
        let mut targets = vec![None; board.nodes.len()];
        for (i, x, y) in planned {
            targets[i] = Some((x, y));
        }
        let offset = |value, start, target| {
            if start == target {
                value
            } else {
                target + (value - start)
            }
        };
        board
            .visible_nodes()
            .filter_map(|(i, n)| {
                let root = self.owner[i];
                let (x, y) = targets[root]?;
                let bounds = self.bounds[root];
                Some((i, offset(n.x, bounds.x, x), offset(n.y, bounds.y, y)))
            })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutMode {
    Horizontal,
    Vertical,
    Smart,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapGuide {
    pub position: f64,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapResult {
    pub x: f64,
    pub y: f64,
    /// A vertical line at a constant x, spanning the two boxes along y.
    pub guide_x: Option<SnapGuide>,
    /// A horizontal line at a constant y, spanning the two boxes along x.
    pub guide_y: Option<SnapGuide>,
}

#[derive(Clone, Copy)]
struct Match {
    delta: f64,
    at: f64,
    id: usize,
}

fn anchors(start: f64, size: f64) -> [f64; 3] {
    [start, start + size * 0.5, start + size]
}

fn nearest(best: &mut Option<Match>, moving: [f64; 3], other: [f64; 3], id: usize, threshold: f64) {
    // Preserve document order on a tie, then prefer leading edge, centre,
    // trailing edge. Repeated frames must never oscillate between matches.
    for at in other {
        for edge in moving {
            let delta = at - edge;
            if delta.abs() <= threshold && best.is_none_or(|m| delta.abs() < m.delta.abs()) {
                *best = Some(Match { delta, at, id });
            }
        }
    }
}

impl Board {
    /// Resolve a single drag frame. Pass the same result to preview and commit.
    /// Negative/non-finite thresholds disable snapping. Multi-selection motion
    /// is a rigid translation and never snaps an individual member.
    pub fn snap_drag(&self, ids: &[usize], x: f64, y: f64, threshold: f64) -> SnapResult {
        let mut result = SnapResult {
            x,
            y,
            guide_x: None,
            guide_y: None,
        };
        let &[id] = ids else { return result };
        if !self.visible(id)
            || self.nodes[id].group_id.is_some()
            || self.is_locked(id)
            || !threshold.is_finite()
            || threshold < 0.
            || !document::valid_position(x, y)
        {
            return result;
        }
        let moving = &self.nodes[id];
        let xs = anchors(x, moving.w);
        let ys = anchors(y, moving.h);
        let (mut best_x, mut best_y) = (None, None);
        for (i, n) in self.visible_nodes() {
            if i != id {
                nearest(&mut best_x, xs, anchors(n.x, n.w), i, threshold);
                nearest(&mut best_y, ys, anchors(n.y, n.h), i, threshold);
            }
        }
        let best_x = best_x.filter(|m| document::valid_position(x + m.delta, y));
        let best_y = best_y.filter(|m| document::valid_position(x, y + m.delta));
        result.x += best_x.map_or(0., |m| m.delta);
        result.y += best_y.map_or(0., |m| m.delta);
        // Both axes may snap in one frame. Span the final, displayed bounds.
        if let Some(m) = best_x {
            let n = &self.nodes[m.id];
            result.guide_x = Some(SnapGuide {
                position: m.at,
                start: result.y.min(n.y),
                end: (result.y + moving.h).max(n.y + n.h),
            });
        }
        if let Some(m) = best_y {
            let n = &self.nodes[m.id];
            result.guide_y = Some(SnapGuide {
                position: m.at,
                start: result.x.min(n.x),
                end: (result.x + moving.w).max(n.x + n.w),
            });
        }
        result
    }

    /// Empty selection means the entire canvas. Explicit stale IDs never
    /// promote a selection to "all". Fixed nodes remain obstacles.
    pub fn try_layout(&mut self, ids: &[usize], mode: LayoutMode) -> Result<bool, DocumentError> {
        let mut ids = if ids.is_empty() {
            self.visible_nodes().map(|(i, _)| i).collect()
        } else {
            self.batch_ids(ids)
        };
        let geometry = Geometry::new(self, &mut ids)?;
        if ids.len() < 2 {
            if ids
                .first()
                .is_some_and(|&i| self.nodes[i].group_id.is_some())
            {
                return Err(DocumentError::GroupLayout);
            }
            return Ok(false);
        }
        ids.retain(|&i| !geometry.fixed[i]);
        if ids.is_empty() {
            return Ok(false);
        }

        // In lane coordinates, u increases across columns, v along a column.
        // A horizontal row is the same problem with the axes exchanged.
        let horizontal = mode == LayoutMode::Horizontal;
        // Keep adjacency lists only for the moving subset. History tombstones
        // and fixed nodes need just one slot in the index map.
        let mut local = vec![usize::MAX; self.nodes.len()];
        let count = ids.len();
        let (mut u, mut v) = (f64::INFINITY, f64::INFINITY);
        for (slot, &i) in ids.iter().enumerate() {
            local[i] = slot;
            let rect = Rect::new(&geometry.bounds[i], horizontal);
            u = u.min(rect.u);
            v = v.min(rect.v);
        }
        let mut fixed = Vec::new();
        for (i, n) in self.visible_nodes() {
            document::check_node(i, n)?;
            if geometry.owner[i] == i && local[i] == usize::MAX {
                fixed.push(Rect::new(&geometry.bounds[i], horizontal));
            }
        }
        fixed.sort_unstable_by(|a, b| a.u.total_cmp(&b.u));

        let smart = mode == LayoutMode::Smart;
        let columns = if smart {
            self.layout_columns(&local, &geometry.owner, count)
        } else {
            ids.sort_unstable_by(|&i, &j| {
                let a = Rect::new(&geometry.bounds[i], horizontal);
                let b = Rect::new(&geometry.bounds[j], horizontal);
                a.v.total_cmp(&b.v)
                    .then(a.u.total_cmp(&b.u))
                    .then(i.cmp(&j))
            });
            vec![ids]
        };
        let gap = if smart { ROW_GAP } else { LINE_GAP };
        let plan = |start| {
            let mut sweep = Obstacles::new(&fixed);
            let mut positions: Vec<Position> = Vec::with_capacity(count);
            let mut cross = u;
            for column in &columns {
                let rect = |i: usize| Rect::new(&geometry.bounds[i], horizontal);
                let width = column.iter().map(|&i| rect(i).width).fold(0., f64::max);
                sweep.advance(cross, width);
                let mut cursor = start;
                for &i in column {
                    let n = rect(i);
                    let along = sweep.place(cross, cursor, n.width, n.height);
                    positions.push(if horizontal {
                        (i, along, cross)
                    } else {
                        (i, cross, along)
                    });
                    cursor = along + n.height + gap;
                }
                cross += width + COLUMN_GAP;
            }
            positions
        };
        let mut positions = plan(v);
        if smart && !fixed.is_empty() {
            // If every first row was displaced, the next invocation would
            // start at a new origin. One pass from that origin is sufficient:
            // the first unobstructed node there now anchors all later runs.
            let top = positions.iter().map(|p| p.2).fold(f64::INFINITY, f64::min);
            if top > v {
                positions = plan(top);
            }
        }
        self.move_batch(geometry.expand(self, positions))
    }

    fn layout_columns(&self, local: &[usize], owner: &[usize], count: usize) -> Vec<Vec<usize>> {
        // Kahn's algorithm, with longest upstream path as rank. Dependencies
        // across the selection boundary do not affect the induced subgraph.
        let mut incoming = vec![0usize; count];
        let mut outgoing = vec![Vec::new(); count];
        for (a, b) in self.visible_links() {
            let (a, b) = (local[owner[a]], local[owner[b]]);
            if a < count && b < count && a != b {
                incoming[b] += 1;
                outgoing[a].push(b);
            }
        }
        let mut ready: Vec<_> = (0..count).filter(|&i| incoming[i] == 0).collect();
        let mut rank = vec![0usize; count];
        let mut depth = 0;
        while let Some(i) = ready.pop() {
            depth = depth.max(rank[i] + 1);
            for &j in &outgoing[i] {
                rank[j] = rank[j].max(rank[i] + 1);
                incoming[j] -= 1;
                if incoming[j] == 0 {
                    ready.push(j);
                }
            }
        }
        // A cycle (including a cycle with an acyclic input) and its blocked
        // successors share a stable final column. No recursive graph walk.
        let mut columns = vec![Vec::new(); depth + 1];
        for (id, &i) in local.iter().enumerate() {
            if i < count {
                let column = if incoming[i] == 0 { rank[i] } else { depth };
                columns[column].push(id);
            }
        }
        columns.retain(|c| !c.is_empty());
        columns
    }
}

#[derive(Clone, Copy)]
struct Rect {
    u: f64,
    v: f64,
    width: f64,
    height: f64,
}

impl Rect {
    fn new(n: &Bounds, horizontal: bool) -> Self {
        if horizontal {
            Self {
                u: n.y,
                v: n.x,
                width: n.h,
                height: n.w,
            }
        } else {
            Self {
                u: n.x,
                v: n.y,
                width: n.w,
                height: n.h,
            }
        }
    }
}

// Sweep the columns from left to right. A fixed box crossing the left edge
// blocks every width in that column, so index its occupied vertical span.
// A box starting inside a column may hit only some widths. Such a box can
// start inside at most ONE column, and is consumed at most once as we move
// down it. Even a wall spanning thousands of columns needs only two updates.
// Total work O((nodes + links) log nodes), space O(nodes + links).
struct Obstacles<'a> {
    fixed: &'a [Rect],
    ends: Vec<usize>,
    entered: usize,
    expired: usize,
    occupied: Gaps,
    pending: Vec<usize>,
    partial: BTreeSet<usize>,
}

impl<'a> Obstacles<'a> {
    fn new(fixed: &'a [Rect]) -> Self {
        let mut ends: Vec<_> = (0..fixed.len()).collect();
        let end = |i: usize| fixed[i].u + fixed[i].width;
        ends.sort_unstable_by(|&a, &b| end(a).total_cmp(&end(b)));
        Self {
            fixed,
            ends,
            entered: 0,
            expired: 0,
            occupied: Gaps::new(fixed),
            pending: Vec::new(),
            partial: BTreeSet::new(),
        }
    }

    fn advance(&mut self, u: f64, width: f64) {
        let fixed = self.fixed;
        while self.entered < fixed.len() && fixed[self.entered].u < u + CLEARANCE {
            self.occupied.update(fixed[self.entered], true);
            self.entered += 1;
        }
        while let Some(&id) = self.ends.get(self.expired) {
            let n = fixed[id];
            if n.u + n.width + CLEARANCE > u {
                break;
            }
            self.occupied.update(n, false);
            self.expired += 1;
        }
        self.partial.clear();
        self.pending.clear();
        let right = fixed.partition_point(|r| r.u < u + width + CLEARANCE);
        self.pending.extend(self.entered..right);
        self.pending
            .sort_unstable_by(|&a, &b| fixed[b].v.total_cmp(&fixed[a].v));
    }

    fn place(&mut self, u: f64, mut v: f64, width: f64, height: f64) -> f64 {
        if self.fixed.is_empty() {
            return v;
        }
        loop {
            let first = self.occupied.first_fit(v, height);
            if first > v {
                // A collision needs 24 units of clearance but the original
                // editor advances 80 units beyond the obstacle when blocked.
                let extra = LINE_GAP - CLEARANCE;
                v = self.occupied.first_fit(first, height + extra) + extra;
            }
            while let Some(&id) = self.pending.last() {
                if self.fixed[id].v >= v + height + CLEARANCE {
                    break;
                }
                self.pending.pop();
                self.partial.insert(id);
            }
            let mut next = v;
            while let Some(&id) = self.partial.first() {
                let r = self.fixed[id];
                if r.u >= u + width + CLEARANCE {
                    break;
                }
                self.partial.pop_first();
                if r.v + r.height + CLEARANCE > v {
                    next = next.max(r.v + r.height + LINE_GAP);
                }
            }
            if next == v {
                return v;
            }
            // Recheck the new position against the shared occupied spans.
            // At least one partial obstacle was consumed on every retry.
            v = next;
        }
    }
}

// Coordinate-compressed interval tree. Keep the free prefix, free suffix
// and widest free gap so a search can skip a whole run of narrow gaps.
#[derive(Clone, Copy, Default)]
struct Span {
    lo: f64,
    hi: f64,
    prefix_end: f64,
    suffix_start: f64,
    widest: f64,
    cover: usize,
}

impl Span {
    fn free(lo: f64, hi: f64) -> Self {
        Self {
            lo,
            hi,
            prefix_end: hi,
            suffix_start: lo,
            widest: hi - lo,
            cover: 0,
        }
    }

    fn join(a: Self, b: Self) -> Self {
        Self {
            lo: a.lo,
            hi: b.hi,
            prefix_end: if a.prefix_end == a.hi {
                b.prefix_end
            } else {
                a.prefix_end
            },
            suffix_start: if b.suffix_start == b.lo {
                a.suffix_start
            } else {
                b.suffix_start
            },
            widest: a.widest.max(b.widest).max(b.prefix_end - a.suffix_start),
            cover: 0,
        }
    }
}

struct Gaps {
    coords: Vec<f64>,
    tree: Vec<Span>,
    stack: Vec<usize>,
}

impl Gaps {
    fn bounds(r: Rect) -> [f64; 2] {
        [r.v - CLEARANCE, r.v + r.height + CLEARANCE]
    }

    fn new(fixed: &[Rect]) -> Self {
        let mut coords: Vec<_> = fixed.iter().copied().flat_map(Self::bounds).collect();
        coords.sort_unstable_by(f64::total_cmp);
        coords.dedup();
        let count = coords.len().saturating_sub(1).next_power_of_two();
        let last = coords.last().copied().unwrap_or(0.);
        let mut tree = vec![Span::free(last, last); 2 * count];
        for (i, pair) in coords.windows(2).enumerate() {
            tree[count + i] = Span::free(pair[0], pair[1]);
        }
        for i in (1..count).rev() {
            tree[i] = Span::join(tree[2 * i], tree[2 * i + 1]);
        }
        Self {
            coords,
            tree,
            stack: Vec::new(),
        }
    }

    fn rebuild(&mut self, i: usize) {
        let n = self.tree[i];
        self.tree[i] = if n.cover > 0 {
            Span {
                prefix_end: n.lo,
                suffix_start: n.hi,
                widest: 0.,
                ..n
            }
        } else if 2 * i < self.tree.len() {
            Span::join(self.tree[2 * i], self.tree[2 * i + 1])
        } else {
            Span::free(n.lo, n.hi)
        };
    }

    fn update(&mut self, rect: Rect, add: bool) {
        let count = self.tree.len() / 2;
        let [start, end] =
            Self::bounds(rect).map(|p| count + self.coords.partition_point(|&v| v < p));
        let (mut a, mut b) = (start, end);
        while a < b {
            let mut mark = |i: usize| {
                if add {
                    self.tree[i].cover += 1;
                } else {
                    self.tree[i].cover -= 1;
                }
                self.rebuild(i);
            };
            if a % 2 == 1 {
                mark(a);
                a += 1;
            }
            if b % 2 == 1 {
                b -= 1;
                mark(b);
            }
            a >>= 1;
            b >>= 1;
        }
        // Only the two boundary paths above the updated spans can change.
        let (mut a, mut b) = (start / 2, (end - 1) / 2);
        while a > 0 {
            self.rebuild(a);
            if b != a {
                self.rebuild(b);
            }
            a >>= 1;
            b >>= 1;
        }
    }

    fn first_fit(&mut self, mut from: f64, size: f64) -> f64 {
        self.stack.clear();
        self.stack.push(1);
        while let Some(i) = self.stack.pop() {
            let n = self.tree[i];
            if from >= n.hi || n.prefix_end == n.hi {
                continue;
            }
            if from + size <= n.prefix_end {
                return from;
            }
            if n.widest < size || 2 * i >= self.tree.len() {
                from = from.max(n.suffix_start);
            } else {
                self.stack.push(2 * i + 1);
                self.stack.push(2 * i);
            }
        }
        from
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    fn node(x: f64, y: f64, w: f64, h: f64) -> Node {
        Node::new(x, y, w, h, "test", Kind::Prompt, 0)
    }

    fn board(nodes: Vec<Node>) -> Board {
        let mut board = Board::blank();
        board.nodes = nodes;
        board
    }

    fn xy(b: &Board, id: usize) -> (f64, f64) {
        let n = &b.nodes[id];
        (n.x, n.y)
    }

    #[test]
    fn row_and_column_sort_in_world_order_with_real_dimensions() {
        let mut b = board(vec![
            node(50., 4., 115., 65.),
            node(-20., 18., 82., 100.),
            node(50., -10., 100., 37.),
        ]);
        b.selection = Some(1);
        let before = b.encode().unwrap();
        assert!(
            b.try_layout(&[2, 0, 1, 1, 999], LayoutMode::Horizontal)
                .unwrap()
        );
        assert_eq!(xy(&b, 1), (-20., -10.));
        assert_eq!(xy(&b, 2), (142., -10.));
        assert_eq!(xy(&b, 0), (322., -10.));
        assert!(!b.try_layout(&[], LayoutMode::Horizontal).unwrap());
        assert!(b.history(false));
        assert_eq!(b.encode().unwrap(), before);
        assert!(!b.can_undo());
        assert!(
            !b.try_layout(&[0, 0, usize::MAX], LayoutMode::Vertical)
                .unwrap()
        );
        assert!(b.can_redo());
        assert!(b.try_layout(&[], LayoutMode::Vertical).unwrap());
        assert_eq!(xy(&b, 2), (-20., -10.));
        assert_eq!(xy(&b, 0), (-20., 107.));
        assert_eq!(xy(&b, 1), (-20., 252.));
        assert_eq!(b.selection, Some(1));
    }

    #[test]
    fn smart_uses_longest_path_widest_column_and_stable_peer_order() {
        let mut b = board(vec![
            node(5., 85., 70., 10.),  // join
            node(0., 20., 175., 56.), // first branch
            node(30., 4., 80., 26.),  // second branch
            node(40., -7., 50., 60.), // source
        ]);
        b.links = vec![(3, 0), (2, 0), (3, 2), (1, 0), (3, 1)];
        let before = b.encode().unwrap();
        assert!(b.try_layout(&[3, 2, 1, 0], LayoutMode::Smart).unwrap());
        assert_eq!(xy(&b, 3), (0., -7.));
        assert_eq!(xy(&b, 1), (150., -7.));
        assert_eq!(xy(&b, 2), (150., 101.));
        assert_eq!(xy(&b, 0), (425., -7.));
        let after = b.encode().unwrap();
        let id = b.content_id();
        assert!(!b.try_layout(&[], LayoutMode::Smart).unwrap());
        assert_eq!(b.content_id(), id);
        assert!(b.history(false));
        assert_eq!(b.encode().unwrap(), before);
        assert!(b.history(true));
        assert_eq!(b.encode().unwrap(), after);
        b.links.reverse();
        assert!(!b.try_layout(&[0, 3, 1, 2], LayoutMode::Smart).unwrap());
    }

    #[test]
    fn cycles_and_their_blocked_successors_have_a_stable_final_column() {
        let mut b = board(vec![node(8., 4., 100., 60.); 5]);
        b.links = vec![(0, 1), (1, 2), (2, 1), (2, 3), (4, 0)];
        b.nodes[4].hidden = true;
        assert!(b.try_layout(&[], LayoutMode::Smart).unwrap());
        assert_eq!(xy(&b, 0), (8., 4.));
        assert_eq!(xy(&b, 1), (208., 4.));
        assert_eq!(xy(&b, 2), (208., 116.));
        assert_eq!(xy(&b, 3), (208., 228.));
        assert_eq!(xy(&b, 4), (8., 4.));
        assert!(!b.try_layout(&[], LayoutMode::Smart).unwrap());
    }

    #[test]
    fn only_obstacles_reaching_the_current_row_or_column_can_displace_it() {
        let mut b = board(vec![
            node(0., 0., 100., 30.),
            node(10., 50., 100., 120.),
            node(0., 55., 350., 90.),
            node(480., 0., 100., 60.),
        ]);
        // The first node clears the obstacle by 25, the taller one hits it.
        assert!(b.try_layout(&[0, 1], LayoutMode::Horizontal).unwrap());
        assert_eq!(xy(&b, 0), (0., 0.));
        assert_eq!(xy(&b, 1), (660., 0.));
        assert_eq!(xy(&b, 2), (0., 55.));
        assert_eq!(xy(&b, 3), (480., 0.));
        assert!(!b.try_layout(&[1, 0], LayoutMode::Horizontal).unwrap());
    }

    #[test]
    fn moving_every_first_row_past_fixed_boxes_is_stable_in_one_edit() {
        let mut b = board(vec![
            node(0., 0., 100., 60.),
            node(20., 10., 100., 60.),
            node(0., 0., 100., 60.),
            node(200., 0., 100., 90.),
        ]);
        b.links = vec![(0, 1), (1, 2), (3, 0)];
        assert!(b.try_layout(&[0, 1], LayoutMode::Smart).unwrap());
        assert_eq!(xy(&b, 0), (0., 140.));
        assert_eq!(xy(&b, 1), (200., 140.));
        assert_eq!(xy(&b, 2), (0., 0.));
        assert_eq!(xy(&b, 3), (200., 0.));
        assert!(!b.try_layout(&[1, 0], LayoutMode::Smart).unwrap());
        assert!(b.history(false));
        assert_eq!(xy(&b, 1), (20., 10.));
        assert!(!b.can_undo());
    }

    #[test]
    fn invalid_final_geometry_preserves_the_whole_board_and_redo_stack() {
        let mut b = board(vec![node(document::MAX_COORD - 5., 7., 100., 60.); 3]);
        assert!(b.try_translate(&[0], -10., 3.).unwrap());
        assert!(b.history(false));
        let before = (b.encode().unwrap(), b.content_id(), b.revision);
        assert!(matches!(
            b.try_layout(&[], LayoutMode::Horizontal),
            Err(DocumentError::Geometry(_))
        ));
        assert_eq!((b.encode().unwrap(), b.content_id(), b.revision), before);
        assert!(b.can_redo());
        assert!(!b.can_undo());
    }

    #[test]
    fn closest_matches_are_independent_per_axis_and_can_use_centres() {
        let b = board(vec![
            node(0., 0., 100., 60.),
            node(150., 0., 100., 60.),
            node(180., 10., 48., 60.),
            node(-200., 290., 80., 80.),
        ]);
        let s = b.snap_drag(&[0], 155., 303., 6.);
        assert_eq!((s.x, s.y), (154., 300.));
        assert_eq!(
            s.guide_x,
            Some(SnapGuide {
                position: 204.,
                start: 10.,
                end: 360.
            })
        );
        assert_eq!(
            s.guide_y,
            Some(SnapGuide {
                position: 330.,
                start: -200.,
                end: 254.
            })
        );
        assert_eq!(xy(&b, 0), (0., 0.));
        assert!(!b.can_undo());
    }

    #[test]
    fn exact_threshold_ties_follow_board_order_and_skip_self_and_deleted_nodes() {
        let mut b = board(vec![
            node(6., 500., 100., 60.),
            node(6., 502., 100., 60.),
            node(0., 0., 100., 60.),
            node(12., 0., 100., 60.),
        ]);
        b.nodes[1].hidden = true;
        let s = b.snap_drag(&[0], 6., 500., 6.);
        assert_eq!((s.x, s.y), (0., 500.));
        assert_eq!(
            s.guide_x,
            Some(SnapGuide {
                position: 0.,
                start: 0.,
                end: 560.
            })
        );
        assert_eq!(s.guide_y, None);
        let raw = SnapResult {
            x: 6.,
            y: 500.,
            guide_x: None,
            guide_y: None,
        };
        for threshold in [5.99, -1., f64::NAN, f64::INFINITY] {
            assert_eq!(b.snap_drag(&[0], 6., 500., threshold), raw);
        }
        for ids in [&[][..], &[1], &[999], &[0, 2]] {
            assert_eq!(b.snap_drag(ids, 6., 500., 6.), raw);
        }
    }

    #[test]
    fn the_same_snap_survives_commit_undo_redo_and_reopening() {
        let mut b = board(vec![node(0., 0., 200., 100.), node(400., 300., 200., 100.)]);
        let s = b.snap_drag(&[0], 403., 297., 6.);
        assert_eq!((s.x, s.y), (400., 300.));
        assert!(b.try_translate(&[0], s.x, s.y).unwrap());
        assert!(b.history(false));
        assert_eq!(xy(&b, 0), (0., 0.));
        assert!(b.history(true));
        let reopened = Board::decode(&b.encode().unwrap()).unwrap();
        assert_eq!(xy(&reopened, 0), (s.x, s.y));
    }

    #[test]
    fn large_chain_with_walls_spanning_thousands_of_columns() {
        const N: usize = 10_000;
        let mut b = board(vec![node(0., 0., 1., 40.); N]);
        b.links = (1..N).map(|i| (i - 1, i)).collect();
        b.nodes
            .extend((0..N).map(|i| node(0., i as f64 * 75., 1e6, 24.)));
        let ids: Vec<_> = (0..N).collect();
        assert!(b.try_layout(&ids, LayoutMode::Smart).unwrap());
        assert_eq!(xy(&b, 0), (0., (N - 1) as f64 * 75. + 104.));
        assert_eq!(xy(&b, N - 1), ((N - 1) as f64 * 101., 0.));
        assert!(
            b.nodes[..N]
                .windows(2)
                .all(|pair| pair[1].x >= pair[0].x + pair[0].w + COLUMN_GAP)
        );
        assert!(!b.try_layout(&ids, LayoutMode::Smart).unwrap());
    }

    #[test]
    fn mixed_width_columns_keep_every_moved_box_clear_of_fixed_boxes() {
        let mut seed = 78321u32;
        let mut sample = |limit: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed % limit) as f64
        };
        let chosen: Vec<_> = (0..12).collect();
        for _ in 0..100 {
            let nodes = (0..40)
                .map(|_| {
                    node(
                        sample(1500) - 600.,
                        sample(1450) - 500.,
                        sample(240) + 1.,
                        sample(170) + 1.,
                    )
                })
                .collect();
            let mut b = board(nodes);
            b.links = vec![
                (0, 2),
                (0, 3),
                (1, 3),
                (2, 5),
                (5, 7),
                (7, 10),
                (8, 9),
                (9, 11),
            ];
            for mode in [
                LayoutMode::Smart,
                LayoutMode::Horizontal,
                LayoutMode::Vertical,
            ] {
                assert!(b.try_layout(&chosen, mode).unwrap());
                assert!(!b.try_layout(&chosen, mode).unwrap());
                for &i in &chosen {
                    let n = &b.nodes[i];
                    for other in &b.nodes[i + 1..] {
                        assert!(
                            n.x + n.w + CLEARANCE <= other.x
                                || other.x + other.w + CLEARANCE <= n.x
                                || n.y + n.h + CLEARANCE <= other.y
                                || other.y + other.h + CLEARANCE <= n.y,
                            "{mode:?}: {n:?} overlaps {other:?}"
                        );
                    }
                }
                assert!(b.history(false));
            }
        }
    }

    #[test]
    fn occupied_spans_keep_overlaps_until_the_last_obstacle_leaves() {
        let fixed = [-400., -100., -100., -50., 40., 56., 300., 430.].map(|v| Rect {
            u: 0.,
            v,
            width: 50.,
            height: 62.,
        });
        let mut gaps = Gaps::new(&fixed);
        let mut live = [false; 8];
        for id in [3, 1, 5, 2, 4, 7, 6, 0, 2, 5, 3, 0, 7, 4, 1, 6] {
            live[id] = !live[id];
            gaps.update(fixed[id], live[id]);
            for from in [-600., -424., -100., -14., 35., 300., 390., 700.] {
                for size in [1., 24., 40., 300.] {
                    let mut expected = from;
                    for (i, &r) in fixed.iter().enumerate() {
                        let [start, end] = Gaps::bounds(r);
                        if live[i] && expected + size > start && expected < end {
                            expected = end;
                        }
                    }
                    assert_eq!(gaps.first_fit(from, size), expected);
                }
            }
        }
    }
}
