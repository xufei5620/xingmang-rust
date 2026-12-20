//! Group geometry is independent of the projection's viewport culling.
//! Keep the selected member out of the static union, just like the overview
//! texture. A preview drag can shrink or grow its ancestors without a revision.
use super::{Board, GOLD, Node, View, bounds};
use gpui::{Window, fill, px, rgb};
use std::collections::HashMap;
use xingmang_canvas_core::MAX_GROUP_DEPTH;

// Leave a gap between the child's outline and the parent title above it.
const PAD: f64 = 12.;
pub(super) const GROUP: u32 = 0x85ced1;
pub(super) const LOCK: u32 = 0xeac78c;
pub(super) const DISABLED: u32 = 0xe3a3a2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Mark {
    pub title: bool,
    pub locked: bool,
    pub disabled: bool,
}

impl Mark {
    pub fn accent(self, normal: u32) -> u32 {
        if self.disabled {
            DISABLED
        } else if self.locked {
            LOCK
        } else if self.title {
            GROUP
        } else {
            normal
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Extent([f64; 4]);

impl Extent {
    fn padded(n: &Node, levels: usize) -> Self {
        let d = levels as f64 * PAD;
        Self([n.x - d, n.y - d, n.x + n.w + d, n.y + n.h + d])
    }

    fn union(self, other: Option<Self>) -> Self {
        let Some(Self([l, t, r, b])) = other else {
            return self;
        };
        let [x, y, u, v] = self.0;
        Self([x.min(l), y.min(t), u.max(r), v.max(b)])
    }

    fn project(self, view: View) -> Option<[f32; 4]> {
        // Clip *after* f64 camera subtraction. Leave an apron larger than a
        // rounded corner so an offscreen edge never hugs the viewport.
        let project_x = |x| (x - view.x) * view.z + view.width * 0.5;
        let project_y = |y| (y - view.y) * view.z + view.height * 0.5;
        let [l, t, r, b] = self.0;
        let (l, t, r, b) = (project_x(l), project_y(t), project_x(r), project_y(b));
        if !(l < view.width && t < view.height && r > 0. && b > 0. && r > l && b > t) {
            return None;
        }
        let (x, y) = (l.max(-32.), t.max(-32.));
        let w = r.min(view.width + 32.) - x;
        let h = b.min(view.height + 32.) - y;
        Some([x as f32, y as f32, w as f32, h as f32])
    }
}

struct Frame {
    header: usize,
    depth: usize,
    fixed: Option<Extent>,
    active_levels: usize,
}

impl Frame {
    fn extent(&self, current: Option<&Node>) -> Option<Extent> {
        if self.active_levels > 0
            && let Some(node) = current
        {
            return Some(Extent::padded(node, self.active_levels).union(self.fixed));
        }
        self.fixed
    }
}

#[derive(Default)]
pub(super) struct GroupLayers {
    key: Option<(usize, u64, usize, Option<usize>)>,
    frames: Vec<Frame>,
    marks: Vec<Mark>,
}

impl GroupLayers {
    pub fn has_frames(&self) -> bool {
        !self.frames.is_empty()
    }

    pub fn mark(&self, id: usize) -> Mark {
        self.marks.get(id).copied().unwrap_or_default()
    }

    pub fn update(&mut self, b: &Board) {
        let active = b.selection.filter(|_| {
            b.current()
                .is_some_and(|n| n.group_id.is_some() || n.parent_group.is_some())
        });
        let key = (b.scale, b.revision, b.nodes.len(), active);
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        self.frames.clear();
        self.marks.clear();
        let mut index = HashMap::new();
        let mut flags = false;
        for (id, n) in b.visible_nodes() {
            flags |= n.locked || n.disabled;
            if let Some(group) = n.group_id {
                index.insert(group, self.frames.len());
                self.frames.push(Frame {
                    header: id,
                    depth: 0,
                    fixed: None,
                    active_levels: 0,
                });
            }
        }
        if !self.has_frames() && !flags {
            return;
        }
        let inherited = (flags && self.has_frames()).then(|| b.inherited_flags());
        self.marks.resize(b.nodes.len(), Mark::default());
        for (id, n) in b.visible_nodes() {
            let (locked, disabled) = inherited
                .as_ref()
                .map_or((n.locked, n.disabled), |states| states[id]);
            self.marks[id] = Mark {
                title: n.group_id.is_some(),
                locked,
                disabled,
            };
            // Members use absolute world positions. Each additional ancestor
            // encloses the entire padded child frame, including its header.
            let mut next = n.group_id.or(n.parent_group);
            let mut depth = 0;
            for level in 1..=MAX_GROUP_DEPTH {
                let Some(&slot) = next.and_then(|key| index.get(&key)) else {
                    break;
                };
                let frame = &mut self.frames[slot];
                if b.selection == Some(id) {
                    frame.active_levels = level;
                } else {
                    frame.fixed = Some(Extent::padded(n, level).union(frame.fixed));
                }
                next = b.nodes[frame.header].parent_group;
                depth = level - 1;
            }
            if let Some(key) = n.group_id {
                self.frames[index[&key]].depth = depth;
            }
        }
        self.frames.sort_by_key(|frame| frame.depth);
    }

    pub fn paint(&self, b: &Board, x: f32, y: f32, win: &mut Window) {
        let current = b.current();
        for frame in &self.frames {
            let Some([l, t, w, h]) = frame.extent(current).and_then(|r| r.project(b.view)) else {
                continue;
            };
            let chosen = b.selection == Some(frame.header);
            let mark = self.mark(frame.header);
            let surface = [0x14202c, 0x172736, 0x192839, 0x162532][frame.depth % 4];
            let edge = if chosen {
                GOLD
            } else if mark.disabled {
                0x79535b
            } else if mark.locked {
                0x827151
            } else {
                0x3a606e
            };
            let radius = (18. * b.view.z as f32).clamp(1., 24.).min(w.min(h) * 0.5);
            win.paint_quad(
                fill(bounds(x + l, y + t, w, h), rgb(surface))
                    .corner_radii(px(radius))
                    .border_widths(px(if chosen { 1.6 } else { 1. }))
                    .border_color(rgb(edge)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xingmang_canvas_core::Kind;

    fn header(id: u32, parent: Option<u32>, y: f64) -> Node {
        let mut n = Node::new(100., y, 224., 48., "分组", Kind::Prompt, 0);
        n.group_id = Some(id);
        n.parent_group = parent;
        n
    }

    fn member(parent: u32, x: f64) -> Node {
        let mut n = Node::new(x, 240., 200., 100., "成员", Kind::Image, 0);
        n.parent_group = Some(parent);
        n
    }

    #[test]
    fn nested_frames_include_offscreen_members_and_ignore_tombstones() {
        let mut board = Board::blank();
        let mut hidden = member(9, -1e12);
        hidden.hidden = true;
        let mut outer = header(42, None, 80.);
        outer.locked = true;
        let mut inner = header(9, Some(42), 144.);
        inner.disabled = true;
        board.nodes = vec![member(9, 1e12), hidden, inner, outer];
        let mut layers = GroupLayers::default();
        layers.update(&board);
        assert_eq!(layers.frames.len(), 2);
        let outer = &layers.frames[0];
        let inner = &layers.frames[1];
        assert_eq!((outer.header, inner.header), (3, 2));
        assert_eq!(
            outer.extent(None),
            Some(Extent([76., 68., 1e12 + 224., 364.]))
        );
        assert_eq!(
            inner.extent(None),
            Some(Extent([88., 132., 1e12 + 212., 352.]))
        );
        assert!(layers.mark(3).locked && !layers.mark(3).disabled);
        assert!(layers.mark(2).title && layers.mark(2).locked && layers.mark(2).disabled);
        assert!(!layers.mark(0).title && layers.mark(0).locked && layers.mark(0).disabled);
        assert_eq!(layers.mark(1), Mark::default());
    }

    #[test]
    fn selected_preview_grows_and_shrinks_both_frames_without_a_revision() {
        let mut board = Board::blank();
        board.nodes = vec![
            header(1, None, 80.),
            header(2, Some(1), 144.),
            member(2, 500.),
        ];
        board.selection = Some(2);
        let rev = board.revision;
        let mut layers = GroupLayers::default();
        for (left, right) in [(500., 700.), (100., 324.), (750., 950.)] {
            board.preview_move(2, left, 240.);
            layers.update(&board);
            assert_eq!(board.revision, rev);
            for (frame, pad) in layers.frames.iter().zip([2. * PAD, PAD]) {
                assert_eq!(frame.extent(board.current()).unwrap().0[2], right + pad);
            }
        }
        board.selection = Some(1);
        layers.update(&board);
        assert_eq!(
            layers.frames[1].extent(board.current()).unwrap().0[2],
            950. + PAD
        );
    }

    #[test]
    fn deepest_members_are_included_in_the_outermost_frame() {
        let mut board = Board::blank();
        for i in 1..=MAX_GROUP_DEPTH as u32 {
            board
                .nodes
                .push(header(i, (i > 1).then_some(i - 1), i as f64 * 64.));
        }
        board.nodes.push(member(MAX_GROUP_DEPTH as u32, 2500.));
        let mut layers = GroupLayers::default();
        layers.update(&board);
        assert_eq!(layers.frames.len(), MAX_GROUP_DEPTH);
        assert_eq!(
            layers.frames[0].extent(None).unwrap().0[2],
            2700. + PAD * MAX_GROUP_DEPTH as f64
        );
    }

    #[test]
    fn projection_keeps_local_precision_and_bounds_large_quads() {
        let view = View {
            x: 1e12,
            y: -1e12,
            z: 2.,
            width: 800.,
            height: 600.,
        };
        let local = Extent([1e12 + 0.25, -1e12, 1e12 + 8.5, -1e12 + 4.]);
        assert_eq!(local.project(view), Some([400.5, 300., 16.5, 8.]));
        let distant = Extent([-1e12, 0., -1e12 + 5., 6.]);
        assert!(distant.project(view).is_none());
        let huge = Extent([-1e12, -1e12, 1e12, 1e12]);
        let central = View {
            x: 0.,
            y: 0.,
            ..view
        };
        assert_eq!(huge.project(central), Some([-32., -32., 864., 664.]));
        assert!(Extent([f64::NAN, 0., 10., 10.]).project(central).is_none());
    }

    #[test]
    fn flat_scene_skips_per_node_state_until_a_flag_changes() {
        let mut board = Board::new(4);
        let mut layers = GroupLayers::default();
        layers.update(&board);
        let key = layers.key;
        board.selection = Some(0);
        board.preview_move(0, 10., 10.);
        layers.update(&board);
        assert_eq!(layers.key, key);
        assert!(!layers.has_frames());
        assert_eq!(layers.marks.capacity(), 0);
        board.nodes[0].locked = true;
        board.changed();
        layers.update(&board);
        assert!(layers.mark(0).locked);
        assert_eq!(layers.mark(1), Mark::default());
        assert!(!layers.has_frames());
    }
}
