//! Stable world coordinates, reversible edits and versioned canvas documents.
//! No UI, filesystem or platform dependencies.
mod batch;
mod document;
mod groups;
mod pictures;
mod placement;

pub use batch::{Arrangement, Fragment, LayoutMode, SnapGuide, SnapResult};
pub use document::{
    DocumentError, MAX_DOCUMENT_BYTES, MAX_LINKS, MAX_NAME_BYTES, MAX_NODES, MAX_TEXT_BYTES,
};
pub use groups::{GROUP_PADDING, MAX_GROUP_DEPTH};
pub use pictures::{MAX_PICTURE_BYTES, MAX_PICTURES};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::mem;
use xingmang_media::Picture;

pub const MAX_HISTORY: usize = 50;
const MAX_HISTORY_BYTES: usize = 8 * 1024 * 1024;

pub const SCALES: [usize; 5] = [0, 1000, 2000, 5000, 10000];
pub const COLORS: [u32; 4] = [0x83acff, 0xedbe78, 0x5dccbb, 0xb89af8];
pub const SERIES: [&str; 3] = ["山湖暮色", "星河漫游", "海岬晨光"];
pub const PALETTES: [[u32; 5]; 3] = [
    [0x192d44, 0x305466, 0x6b9996, 0xf0c188, 0xe77749],
    [0x1b214d, 0x40478b, 0x667ac2, 0xa2b6e7, 0xeee9d8],
    [0x263e56, 0x548594, 0xdd9790, 0xfcbb87, 0xffe0ad],
];
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Prompt,
    Image,
    Palette,
    Preview,
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Prompt => "文本",
            Self::Image => "图像",
            Self::Palette => "色板",
            Self::Preview => "预览",
        }
    }
    pub fn color(self) -> u32 {
        COLORS[self as usize]
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "document::FileNode")]
pub struct Node {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub name: String,
    pub text: String,
    pub kind: Kind,
    pub art: usize,
    /// The source referenced a media asset that is unavailable in this document.
    /// A placeholder must be shown instead of unrelated sample artwork.
    pub missing_media: bool,
    /// A content ID only. Original bytes are shared by all nodes using it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_id: Option<String>,
    /// Only group title cards have an ID. It is independent of the node slot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_id: Option<u32>,
    /// Membership never changes the coordinate system. All positions are absolute.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_group: Option<u32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    // Tombstones exist only to give undo stable indices. Never load or save them.
    #[serde(skip)]
    pub hidden: bool,
}
impl Node {
    pub fn new(
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        name: impl Into<String>,
        kind: Kind,
        art: usize,
    ) -> Self {
        Self {
            x,
            y,
            w,
            h,
            name: name.into(),
            text: String::new(),
            kind,
            art: art % PALETTES.len(),
            missing_media: false,
            media_id: None,
            group_id: None,
            parent_group: None,
            locked: false,
            disabled: false,
            hidden: false,
        }
    }
    pub fn center(&self) -> [f64; 2] {
        [self.x + self.w * 0.5, self.y + self.h * 0.5]
    }
    fn tombstone(&self) -> Self {
        // The history entry owns the restorable data. An expired deletion
        // should leave only a stable slot, never a large, unreachable string.
        Self {
            name: String::new(),
            text: String::new(),
            media_id: None,
            group_id: None,
            parent_group: None,
            locked: false,
            disabled: false,
            hidden: true,
            ..*self
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub width: f64,
    pub height: f64,
}
impl View {
    fn new() -> Self {
        Self {
            x: 0.,
            y: 0.,
            z: 1.,
            width: 960.,
            height: 670.,
        }
    }
    pub fn center(&self) -> [f32; 2] {
        [self.width as f32 * 0.5, self.height as f32 * 0.5]
    }
    pub fn world(&self, p: [f32; 2]) -> [f64; 2] {
        [
            self.x + (p[0] as f64 - self.width * 0.5) / self.z,
            self.y + (p[1] as f64 - self.height * 0.5) / self.z,
        ]
    }
    pub fn zoom_to(&mut self, p: [f32; 2], z: f64) {
        if !z.is_finite() || !p[0].is_finite() || !p[1].is_finite() {
            return;
        }
        let anchor = self.world(p);
        self.z = z.clamp(0.01, 2.5);
        let moved = self.world(p);
        self.set_center(
            self.x + (anchor[0] - moved[0]),
            self.y + (anchor[1] - moved[1]),
        );
    }
    fn set_center(&mut self, x: f64, y: f64) {
        if x.is_finite() && y.is_finite() {
            self.x = x.clamp(-document::MAX_COORD, document::MAX_COORD);
            self.y = y.clamp(-document::MAX_COORD, document::MAX_COORD);
        }
    }
    pub fn rect(&self, n: &Node) -> [f32; 4] {
        [
            ((n.x - self.x) * self.z + self.width * 0.5) as f32,
            ((n.y - self.y) * self.z + self.height * 0.5) as f32,
            (n.w * self.z) as f32,
            (n.h * self.z) as f32,
        ]
    }
    pub fn overview(&self) -> bool {
        self.z < 0.38
    }
}
#[derive(Debug)]
enum Edit {
    Batch(batch::BatchEdit),
    Groups(groups::GroupEdit),
    Node {
        index: usize,
        other: Node,
        keep_name: bool,
        keep_text: bool,
        previous: Option<usize>,
    },
    Link {
        pair: (usize, usize),
        position: usize,
        present: bool,
        previous: Option<usize>,
    },
}
#[derive(Debug)]
struct HistoryEntry {
    edit: Edit,
    other_id: u64,
    // Only the edit that removes the last live reference owns the picture.
    // Dropping undo/redo history then releases the bytes automatically.
    pictures: Vec<Picture>,
    // Reserve the larger string allocation in either direction. Undo can move
    // a large current value onto the redo stack without exceeding this budget.
    bytes: usize,
}
#[derive(Debug)]
pub struct Board {
    pub nodes: Vec<Node>,
    pub links: Vec<(usize, usize)>,
    pub selection: Option<usize>,
    pub view: View,
    pub scale: usize,
    pub snap_fit: bool,
    pub revision: u64,
    content_id: u64,
    last_issued_id: u64,
    pictures: BTreeMap<String, Picture>,
    past: VecDeque<HistoryEntry>,
    future: Vec<HistoryEntry>,
}
#[derive(Default)]
pub struct Projection {
    pub ids: Vec<usize>,
    pub boxes: Vec<[f32; 4]>,
    pub wires: Vec<[f32; 4]>,
    pub near: Vec<bool>,
    rects: Vec<[f32; 4]>,
}
impl Projection {
    pub fn update(&mut self, b: &Board) {
        self.project(b, b.view, false);
    }
    /// Render the stable background without the selected node and its incident links.
    pub fn backdrop(&mut self, b: &Board, camera: View) {
        self.project(b, camera, true);
    }
    fn project(&mut self, b: &Board, camera: View, background: bool) {
        self.ids.clear();
        self.boxes.clear();
        self.rects.clear();
        self.wires.clear();
        self.near.clear();
        let w = camera.width as f32;
        let h = camera.height as f32;
        for (i, n) in b.nodes.iter().enumerate() {
            let q = camera.rect(n);
            self.rects.push(q);
            let [x, y, nw, nh] = q;
            if n.hidden || x + nw < -8. || x > w + 8. || y + nh < -8. || y > h + 8. {
                continue;
            }
            if b.selection != Some(i) {
                self.ids.push(i);
                self.boxes.push(q)
            }
        }
        if !background && let Some(i) = b.selection.filter(|&i| i < self.rects.len()) {
            let [x, y, nw, nh] = self.rects[i];
            if !b.nodes[i].hidden && x + nw >= -8. && x <= w + 8. && y + nh >= -8. && y <= h + 8. {
                self.ids.push(i);
                self.boxes.push(self.rects[i]);
            }
        }
        for &(a, c) in &b.links {
            if background && (Some(a) == b.selection || Some(c) == b.selection) {
                continue;
            }
            if !b.visible(a) || !b.visible(c) {
                continue;
            }
            let [ax, ay, aw, ah] = self.rects[a];
            let [bx, by, _, bh] = self.rects[c];
            let (x, y, r, s) = (ax + aw, ay + ah * 0.5, bx, by + bh * 0.5);
            if x.min(r) > w + 3. || x.max(r) < -3. || y.min(s) > h + 3. || y.max(s) < -3. {
                continue;
            }
            self.wires.push([x, y, r, s]);
            self.near
                .push(b.selection == Some(a) || b.selection == Some(c));
        }
    }
}
impl Board {
    pub fn blank() -> Self {
        Self {
            nodes: Vec::new(),
            links: Vec::new(),
            selection: None,
            view: View::new(),
            scale: 0,
            snap_fit: true,
            revision: 1,
            content_id: 1,
            last_issued_id: 1,
            pictures: BTreeMap::new(),
            past: VecDeque::new(),
            future: Vec::new(),
        }
    }

    pub fn new(scale: usize) -> Self {
        let scale = scale.min(SCALES.len() - 1);
        let mut nodes = vec![];
        let mut links = vec![];
        let picked;
        if scale == 0 {
            nodes.extend([
                Node::new(0., 0., 224., 148., "场景描述", Kind::Prompt, 0),
                Node::new(0., 208., 224., 186., "星夜参考", Kind::Image, 1),
                Node::new(294., 77., 278., 240., "山湖暮色", Kind::Image, 0),
                Node::new(642., 0., 224., 186., "海岬晨光", Kind::Preview, 2),
                Node::new(642., 246., 224., 148., "提取配色", Kind::Palette, 0),
            ]);
            nodes[0].text = "暮色漫过远山，湖面倒映\n最后一束金色的光。\n薄雾、松林、归鸟。".into();
            links.extend([(0, 2), (1, 2), (2, 3), (2, 4)]);
            picked = 2;
        } else {
            let count = SCALES[scale];
            let cols = (count as f64).sqrt().ceil() as usize;
            let rows = count.div_ceil(cols);
            picked = (rows / 2) * cols + cols / 2;
            // Use large coordinates to exercise precision at deep zoom.
            for i in 0..count {
                let k = match i % 4 {
                    0 => Kind::Prompt,
                    1 => Kind::Image,
                    2 => Kind::Palette,
                    _ => Kind::Preview,
                };
                let x = 9_950_000. + (i % cols) as f64 * 232. + (i * 19 % 15) as f64;
                let y = 9_950_000. + (i / cols) as f64 * 151. + (i * 37 % 17) as f64;
                nodes.push(Node::new(
                    x,
                    y,
                    166.,
                    106.,
                    format!("{} {:04}", k.label(), i + 1),
                    k,
                    i,
                ));
            }
            // Two or four neighbouring columns/rows per node. Wrap at the boundary
            // by reversing the offset, so the overview is dominated by local wires.
            for src in 0..count {
                let (row, col) = (src / cols, src % cols);
                let mut targets = [usize::MAX; 4];
                let ys = [0i32, 1, -1, 2, -2, 3, -3];
                let mut used = 0;
                'next: for step in [1usize, 2, 3] {
                    for off in ys {
                        let ty = row as i32 + off;
                        if ty < 0 || ty >= rows as i32 {
                            continue;
                        }
                        let ty = ty as usize;
                        let last = (count - ty * cols).min(cols) - 1;
                        let tx = if col + step <= last {
                            col + step
                        } else {
                            col.saturating_sub(step).min(last)
                        };
                        let target = ty * cols + tx;
                        if src == target || targets.contains(&target) {
                            continue;
                        }
                        targets[used] = target;
                        links.push((src, target));
                        used += 1;
                        if used == if count <= 2000 { 2 } else { 4 } {
                            break 'next;
                        }
                    }
                }
            }
        }
        let mut board = Self {
            nodes,
            links,
            selection: Some(picked),
            scale,
            ..Self::blank()
        };
        board.fit();
        board
    }
    pub fn current(&self) -> Option<&Node> {
        self.selection
            .and_then(|i| self.nodes.get(i))
            .filter(|n| !n.hidden)
    }
    fn visible(&self, index: usize) -> bool {
        self.nodes.get(index).is_some_and(|n| !n.hidden)
    }
    /// Indices refer to the in-memory graph, including gaps left by deletions.
    pub fn visible_nodes(&self) -> impl Iterator<Item = (usize, &Node)> {
        self.nodes.iter().enumerate().filter(|(_, n)| !n.hidden)
    }
    pub fn visible_links(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.links
            .iter()
            .copied()
            .filter(|&(a, b)| self.visible(a) && self.visible(b))
    }
    pub fn counts(&self) -> (usize, usize) {
        let n = self.visible_nodes().count();
        let m = if n == self.nodes.len() {
            self.links.len()
        } else {
            self.visible_links().count()
        };
        (n, m)
    }
    pub fn extent(&self) -> Option<[f64; 4]> {
        let (mut x, mut y, mut r, mut s) = (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        );
        for n in &self.nodes {
            if !n.hidden {
                x = x.min(n.x);
                y = y.min(n.y);
                r = r.max(n.x + n.w);
                s = s.max(n.y + n.h);
            }
        }
        x.is_finite().then_some([x, y, r, s])
    }
    /// Keep an interactive pan inside the coordinate range supported on disk.
    pub fn set_view_center(&mut self, x: f64, y: f64) {
        self.view.set_center(x, y);
    }
    pub fn fit(&mut self) {
        self.snap_fit = true;
        if let Some([x, y, r, s]) = self.extent() {
            let z = ((self.view.width - 78.).max(80.) / (r - x))
                .min((self.view.height - 138.).max(80.) / (s - y));
            self.set_view_center((x + r) * 0.5, (y + s) * 0.5);
            self.view.z = z.clamp(0.01, 1.25);
        } else {
            self.view.x = 0.;
            self.view.y = 0.;
            self.view.z = 1.;
        }
    }
    pub fn resize(&mut self, width: f32, height: f32) {
        if width.is_finite()
            && height.is_finite()
            && width > 0.
            && height > 0.
            && (self.view.width != width as f64 || self.view.height != height as f64)
        {
            self.view.width = width as f64;
            self.view.height = height as f64;
            if self.snap_fit {
                self.fit()
            }
        }
    }
    pub fn detail(&mut self) {
        self.snap_fit = false;
        let center = self
            .current()
            .map(|n| n.center())
            .unwrap_or([self.view.x, self.view.y]);
        self.set_view_center(center[0], center[1]);
        self.view.z = 1.;
    }
    pub fn zoom(&mut self, p: [f32; 2], factor: f64) {
        self.snap_fit = false;
        self.view.zoom_to(p, self.view.z * factor);
    }
    pub fn hit(&self, p: [f32; 2], port_radius: f32) -> Option<(usize, bool)> {
        let hit = |i: usize| {
            let n = self.nodes.get(i)?;
            if n.hidden {
                return None;
            }
            let [x, y, w, h] = self.view.rect(n);
            if !self.view.overview()
                && port_radius > 0.
                && n.group_id.is_none()
                && (p[0] - x - w).hypot(p[1] - y - h * 0.5) <= port_radius
                && !self.is_locked(i)
            {
                return Some((i, true));
            }
            (p[0] >= x - 2. && p[0] <= x + w + 2. && p[1] >= y - 2. && p[1] <= y + h + 2.)
                .then_some((i, false))
        };
        self.selection
            .and_then(hit)
            .or_else(|| (0..self.nodes.len()).rev().find_map(hit))
    }
    /// Only the foreground moves in a drag. Changing any other node or
    /// committing the gesture invalidates the persistent backdrop.
    pub fn preview_move(&mut self, id: usize, x: f64, y: f64) {
        if !x.is_finite() || !y.is_finite() || self.is_locked(id) {
            return;
        }
        if self.nodes.get(id).is_some_and(|n| n.group_id.is_some())
            && self
                .expanded_ids(&[id])
                .and_then(|ids| self.check_unlocked(&ids))
                .is_err()
        {
            return;
        }
        let Some(n) = self.nodes.get_mut(id).filter(|n| !n.hidden) else {
            return;
        };
        n.x = x;
        n.y = y;
        if self.selection != Some(id) {
            self.changed();
        }
    }
    pub fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1)
    }
    /// Identifies a committed edit state within this board. Unlike the render
    /// revision, it follows undo/redo and ignores viewport and selection changes.
    /// Use edit methods after constructing/importing the public graph.
    pub fn content_id(&self) -> u64 {
        self.content_id
    }
    fn apply(&mut self, entry: &mut HistoryEntry, forward: bool) {
        match &mut entry.edit {
            Edit::Batch(batch) => batch.apply(self, &mut entry.pictures, forward),
            Edit::Groups(group) => group.apply(self, forward),
            Edit::Node {
                index,
                other,
                keep_name,
                keep_text,
                previous,
            } => {
                let live = &mut self.nodes[*index];
                mem::swap(live, other);
                // Unchanged strings always stay in the live node. A drag or
                // title change therefore needs no extra copy of a long prompt.
                if *keep_name {
                    mem::swap(&mut live.name, &mut other.name);
                }
                if *keep_text {
                    mem::swap(&mut live.text, &mut other.text);
                }
                self.selection = if forward {
                    (!live.hidden).then_some(*index)
                } else {
                    *previous
                };
                if live.media_id != other.media_id {
                    for picture in entry.pictures.drain(..) {
                        self.pictures
                            .entry(picture.id().to_owned())
                            .or_insert(picture);
                    }
                    if let Some(id) = &other.media_id
                        && !self
                            .nodes
                            .iter()
                            .any(|n| !n.hidden && n.media_id.as_ref() == Some(id))
                    {
                        entry.pictures.extend(self.pictures.remove(id));
                    }
                }
            }
            Edit::Link {
                pair,
                position,
                present,
                previous,
            } => {
                if forward == *present {
                    self.links.insert(*position, *pair)
                } else {
                    self.links.remove(*position);
                }
                self.selection = if forward { Some(pair.0) } else { *previous };
            }
        }
        mem::swap(&mut self.content_id, &mut entry.other_id);
        self.changed()
    }
    fn commit(&mut self, edit: Edit, bytes: usize) {
        // Undo restores content_id but never rewinds this allocator. A new
        // branch cannot look saved merely because its history depth matches.
        self.last_issued_id = self
            .last_issued_id
            .checked_add(1)
            .expect("画布版本号已用尽");
        let mut entry = HistoryEntry {
            edit,
            other_id: self.last_issued_id,
            pictures: Vec::new(),
            bytes,
        };
        self.apply(&mut entry, true);
        self.future.clear();
        self.past.push_back(entry);
        let mut total: usize = self.past.iter().map(|e| e.bytes).sum();
        let mut archived: usize = self
            .past
            .iter()
            .flat_map(|e| &e.pictures)
            .map(|p| p.original().len())
            .sum();
        while self.past.len() > MAX_HISTORY
            || ((total > MAX_HISTORY_BYTES || archived > MAX_PICTURE_BYTES) && self.past.len() > 1)
        {
            let dropped = self.past.pop_front().unwrap();
            total -= dropped.bytes;
            archived -= dropped
                .pictures
                .iter()
                .map(|p| p.original().len())
                .sum::<usize>();
        }
    }
    fn commit_node(&mut self, index: usize, mut other: Node) {
        if other.hidden {
            other = other.tombstone();
        }
        let current = &self.nodes[index];
        let keep_name = !other.hidden && current.name == other.name;
        let keep_text = !other.hidden && current.text == other.text;
        let mut bytes = 0;
        if keep_name {
            other.name = String::new();
        } else {
            bytes += current.name.capacity().max(other.name.capacity());
        }
        if keep_text {
            other.text = String::new();
        } else {
            bytes += current.text.capacity().max(other.text.capacity());
        }
        self.commit(
            Edit::Node {
                index,
                other,
                keep_name,
                keep_text,
                previous: self.selection,
            },
            bytes,
        );
    }
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
    pub fn history(&mut self, redo: bool) -> bool {
        if redo {
            if let Some(mut e) = self.future.pop() {
                self.apply(&mut e, true);
                self.past.push_back(e);
                return true;
            }
        } else if let Some(mut e) = self.past.pop_back() {
            self.apply(&mut e, false);
            self.future.push(e);
            return true;
        }
        false
    }
    pub fn finish_drag(&mut self, index: usize, old: Node) {
        let _ = self.try_finish_drag(index, old);
    }
    /// Validate the final position once, after the last preview frame. On
    /// rejection the original node is already back in place, with no undo step.
    pub fn try_finish_drag(&mut self, index: usize, mut old: Node) -> Result<(), DocumentError> {
        if self.is_locked(index) {
            return Err(DocumentError::Locked(index));
        }
        let Some(live) = self.nodes.get_mut(index).filter(|n| !n.hidden) else {
            return Ok(());
        };
        if *live != old {
            // A stale pre-drag snapshot must never undo a concurrent title,
            // membership, lock or picture change.
            let (x, y) = (old.x, old.y);
            old.x = live.x;
            old.y = live.y;
            if *live != old {
                return Err(DocumentError::Selection);
            }
            old.x = x;
            old.y = y;
            let new = mem::replace(live, old);
            if new.group_id.is_some() {
                let delta = (new.x - x, new.y - y);
                return self.try_translate(&[index], delta.0, delta.1).map(|_| ());
            }
            if let Err(error) = self.check_node_change(index, &new, None) {
                if self.selection != Some(index) {
                    self.changed();
                }
                return Err(error);
            }
            self.commit_node(index, new);
        }
        Ok(())
    }
    pub fn update_selected(&mut self, mutate: impl FnOnce(&mut Node)) -> bool {
        self.try_update_selected(mutate).unwrap_or(false)
    }
    pub fn try_update_selected(
        &mut self,
        mutate: impl FnOnce(&mut Node),
    ) -> Result<bool, DocumentError> {
        let Some(index) = self.selection else {
            return Ok(false);
        };
        let Some(old) = self.current() else {
            return Ok(false);
        };
        self.check_unlocked(&[index])?;
        let mut new = old.clone();
        mutate(&mut new);
        if new == *old {
            return Ok(false);
        }
        if new.group_id != old.group_id
            || new.parent_group != old.parent_group
            || new.locked != old.locked
            || new.disabled != old.disabled
        {
            return Err(DocumentError::Group(index));
        }
        if new.hidden {
            return self.try_remove_set(&[index]);
        }
        if old.group_id.is_some() {
            if new.kind != Kind::Prompt || new.media_id.is_some() || new.missing_media {
                return Err(DocumentError::Group(index));
            }
            if new.x != old.x || new.y != old.y {
                let delta = (new.x - old.x, new.y - old.y);
                new.x = old.x;
                new.y = old.y;
                if new != *old {
                    return Err(DocumentError::GroupLayout);
                }
                return self.try_translate(&[index], delta.0, delta.1);
            }
        }
        self.check_node_change(index, &new, None)?;
        self.commit_node(index, new);
        Ok(true)
    }
    pub fn link(&mut self, a: usize, b: usize) -> Option<bool> {
        self.try_link(a, b).ok().flatten()
    }
    pub fn try_link(&mut self, a: usize, b: usize) -> Result<Option<bool>, DocumentError> {
        if a == b || !self.visible(a) || !self.visible(b) {
            return Ok(None);
        }
        self.check_unlocked(&[a, b])?;
        for index in [a, b] {
            if self.nodes[index].group_id.is_some() {
                return Err(DocumentError::Group(index));
            }
        }
        let pair = (a, b);
        let existing = self.links.iter().position(|&link| link == pair);
        let present = existing.is_none();
        if present {
            self.check_added_link(pair)?;
        }
        self.commit(
            Edit::Link {
                pair,
                position: existing.unwrap_or(self.links.len()),
                present,
                previous: self.selection,
            },
            0,
        );
        Ok(Some(present))
    }
    pub fn insert(&mut self, kind: Kind, duplicate: bool) {
        let _ = self.try_insert(kind, duplicate);
    }
    pub fn try_insert(&mut self, kind: Kind, duplicate: bool) -> Result<(), DocumentError> {
        self.insert_near(kind, duplicate, [self.view.x, self.view.y])
    }
    pub fn try_insert_at(&mut self, kind: Kind, center: [f64; 2]) -> Result<(), DocumentError> {
        self.insert_near(kind, false, center)
    }
    fn insert_near(
        &mut self,
        kind: Kind,
        duplicate: bool,
        center: [f64; 2],
    ) -> Result<(), DocumentError> {
        if self.nodes.len() >= MAX_NODES && self.visible_nodes().count() >= MAX_NODES {
            return Err(DocumentError::TooManyNodes);
        }
        if duplicate
            && let Some(index) = self.selection
            && self
                .current()
                .is_some_and(|n| n.group_id.is_some() || n.parent_group.is_some())
        {
            let copies = self.try_duplicate_set(&[index])?;
            self.reveal_inserted(copies[0]);
            return Ok(());
        }
        let sample = if duplicate {
            self.current().cloned()
        } else {
            None
        };
        let mut new = if let Some(mut n) = sample {
            n.x += 36.;
            n.y += 36.;
            n.name = format!("{} 副本", n.name.chars().take(16).collect::<String>());
            n
        } else {
            let h = match kind {
                Kind::Image | Kind::Preview => 186.,
                _ => 148.,
            };
            Node::new(
                center[0] - 112.,
                center[1] - h / 2.,
                224.,
                h,
                format!("{} {}", kind.label(), self.nodes.len() + 1),
                kind,
                self.nodes.len(),
            )
        };
        if !duplicate {
            self.place_card(&mut new)?
        } else {
            for _ in 0..12 {
                if self
                    .nodes
                    .iter()
                    .any(|n| !n.hidden && (n.x - new.x).abs() < 16. && (n.y - new.y).abs() < 16.)
                {
                    new.x += 32.;
                    new.y += 32.;
                } else {
                    break;
                }
            }
        }
        let index = self.nodes.len();
        self.check_node_change(index, &new, None)?;
        self.nodes.push(new.tombstone());
        self.commit_node(index, new);
        self.reveal_inserted(index);
        Ok(())
    }
    fn reveal_inserted(&mut self, index: usize) {
        let [x, y, w, h] = self.view.rect(&self.nodes[index]);
        if self.view.overview()
            || x < 0.
            || y < 0.
            || x + w > self.view.width as f32
            || y + h > self.view.height as f32
        {
            self.detail()
        }
        self.snap_fit = false;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_replacements_reserve_a_bounded_budget_for_undo_and_redo() {
        let mut board = Board::blank();
        board.insert(Kind::Prompt, false);
        for i in 0..60 {
            assert!(
                board.update_selected(|n| n.text = format!("{i:02}").repeat(MAX_TEXT_BYTES / 2))
            );
        }
        let count = board.past.len();
        assert!(count > 1 && count < 60);
        assert!(board.past.iter().map(|e| e.bytes).sum::<usize>() <= MAX_HISTORY_BYTES);
        let newest = board.content_id();
        for _ in 0..count {
            assert!(board.history(false));
        }
        assert!(!board.can_undo());
        assert!(board.future.iter().map(|e| e.bytes).sum::<usize>() <= MAX_HISTORY_BYTES);
        for _ in 0..count {
            assert!(board.history(true));
        }
        assert_eq!(board.content_id(), newest);
        assert_eq!(board.current().unwrap().text.len(), MAX_TEXT_BYTES);
        assert!(board.current().unwrap().text.ends_with("59"));
    }
    #[test]
    fn backdrop_excludes_selected_card_and_all_its_links() {
        let mut b = Board::new(4);
        let id = b.selection.unwrap();
        let mut p = Projection::default();
        p.update(&b);
        let incident = p.near.iter().filter(|x| **x).count();
        assert!(incident > 0);
        p.backdrop(&b, b.view);
        assert_eq!(p.ids.len(), 9999);
        assert!(!p.ids.contains(&id));
        assert_eq!(p.wires.len() + incident, 40000);
        assert!(!p.near.contains(&true));
        let old = b.nodes[id].clone();
        let before = b.revision;
        b.preview_move(id, old.x + 45., old.y + 17.);
        assert_eq!(b.revision, before);
        b.finish_drag(id, old.clone());
        assert_ne!(b.revision, before);
        assert!(b.history(false));
        assert_eq!(b.current(), Some(&old));
        let before = b.revision;
        b.preview_move(1, 12., 27.);
        assert_ne!(b.revision, before);
        b.selection = None;
        p.backdrop(&b, b.view);
        assert_eq!(p.ids.len(), 9999); // node 1 is now far outside the view
    }
    #[test]
    fn scale_and_edge_contract() {
        for (k, &n) in SCALES.iter().enumerate() {
            let b = Board::new(k);
            assert_eq!(
                b.counts(),
                if k == 0 {
                    (5, 4)
                } else {
                    (n, n * if n > 2000 { 4 } else { 2 })
                }
            );
            let mut seen = std::collections::HashSet::new();
            for &(s, t) in &b.links {
                assert!(s != t && t < b.nodes.len() && seen.insert((s, t)))
            }
            let mut p = Projection::default();
            p.update(&b);
            assert_eq!(p.ids.len(), b.counts().0);
            assert_eq!(p.wires.len(), b.counts().1);
            assert_eq!(p.ids.last(), b.selection.as_ref());
        }
    }
    #[test]
    fn anchor_stable_at_large_coordinates() {
        let mut b = Board::new(3);
        let p = [228.2, 84.3];
        let start = b.view.world(p);
        for _ in 0..100 {
            b.zoom(p, 1.1);
            b.zoom(p, 1. / 1.1)
        }
        let end = b.view.world(p);
        assert!((start[0] - end[0]).abs() < 0.00001 && (start[1] - end[1]).abs() < 0.00001);
        b.detail();
        let id = b.selection.unwrap();
        b.nodes[id].x += 0.25;
        assert_eq!(b.hit(b.view.center(), 0.), Some((id, false)));
        assert_eq!(
            b.view.rect(&b.nodes[id])[0] as f64,
            b.view.width / 2. - 83. + 0.25
        );
    }
    #[test]
    fn reversible_edits_and_new_branch() {
        let mut b = Board::new(0);
        assert_eq!(b.link(2, 2), None);
        assert_eq!(b.link(2, 3), Some(false));
        assert_eq!(b.counts(), (5, 3));
        b.update_selected(|n| n.hidden = true);
        assert_eq!(b.counts(), (4, 0));
        assert!(b.history(false));
        assert!(b.history(false));
        assert_eq!(b.counts(), (5, 4));
        b.insert(Kind::Image, true);
        assert_eq!(b.counts(), (6, 4));
        assert!(!b.can_redo());
        assert!(b.history(false));
        assert_eq!(b.counts(), (5, 4));
        assert!(b.history(true));
        assert_eq!(b.counts(), (6, 4));
    }
    #[test]
    fn clipped_curves_survive_outside_endpoints() {
        let mut b = Board::new(0);
        b.detail();
        b.resize(250., 180.);
        let mut p = Projection::default();
        p.update(&b);
        assert_eq!(p.ids, vec![2]);
        b.nodes[0].x = -600.;
        b.nodes[1].x = 1200.;
        b.link(0, 1);
        p.update(&b);
        assert!(p.wires.iter().any(|q| q[0] < 0. && q[2] > 250.));
    }
}
