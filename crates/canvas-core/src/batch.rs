//! Atomic, in-memory edits over an ordered list of live board indices.
//! Repeated, deleted and stale indices are ignored. Empty operations leave
//! selection, content ID and both history stacks intact.
use super::{Board, DocumentError, Edit, MAX_HISTORY_BYTES, MAX_LINKS, MAX_NODES, Node, document};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::{fmt, mem};
use xingmang_media::Picture;
mod layout;
pub use layout::{LayoutMode, SnapGuide, SnapResult};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrangement {
    Left,
    Top,
    Right,
    Bottom,
    CenterX,
    CenterY,
    DistributeX,
    DistributeY,
}

/// App-local clipboard. Only the board can construct a fragment, and no
/// external or serialized representation is accepted as a fragment.
#[derive(Clone)]
pub struct Fragment(Arc<Contents>);

impl fmt::Debug for Fragment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fragment")
            .field("nodes", &self.0.nodes.len())
            .field("links", &self.0.links.len())
            .field("pictures", &self.0.pictures.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
struct Contents {
    nodes: Vec<Node>,
    links: Vec<(usize, usize)>,
    primary: usize,
    pictures: BTreeMap<String, Picture>,
    history_bytes: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Capture {
    Clipboard,
    Duplicate,
    DuplicateWithInputs,
}

type Position = (usize, f64, f64);

#[derive(Debug)]
pub(super) enum BatchEdit {
    Positions {
        other: Vec<Position>,
        primary: Option<usize>,
    },
    Removed {
        other: Vec<(usize, Node)>,
        previous: Option<usize>,
        next: Option<usize>,
    },
    Inserted {
        node_start: usize,
        link_start: usize,
        nodes: Vec<Node>,
        links: Vec<(usize, usize)>,
        previous: Option<usize>,
        primary: usize,
    },
}

fn swap_positions(nodes: &mut [Node], positions: &mut [Position]) {
    for (i, x, y) in positions {
        let n = &mut nodes[*i];
        mem::swap(x, &mut n.x);
        mem::swap(y, &mut n.y);
    }
}

// One scan accounts for shared images, even if many thousands of nodes
// disappear at once. Staged, unrelated importer pictures remain registered.
fn archive_unused<'a>(
    board: &mut Board,
    archived: &mut Vec<Picture>,
    removed: impl Iterator<Item = &'a Node>,
) {
    let mut gone: HashSet<_> = removed.filter_map(|n| n.media_id.as_deref()).collect();
    if gone.is_empty() {
        return;
    }
    for (_, n) in board.visible_nodes() {
        if let Some(id) = n.media_id.as_deref() {
            gone.remove(id);
        }
    }
    for id in gone {
        archived.extend(board.pictures.remove(id));
    }
}

impl BatchEdit {
    pub(super) fn apply(&mut self, board: &mut Board, archived: &mut Vec<Picture>, forward: bool) {
        for picture in archived.drain(..) {
            board
                .pictures
                .entry(picture.id().to_owned())
                .or_insert(picture);
        }
        match self {
            Self::Positions { other, primary } => {
                swap_positions(&mut board.nodes, other);
                board.selection = *primary;
            }
            Self::Removed {
                other,
                previous,
                next,
            } => {
                for (i, node) in other.iter_mut() {
                    mem::swap(&mut board.nodes[*i], node);
                }
                if forward {
                    archive_unused(board, archived, other.iter().map(|(_, node)| node));
                }
                board.selection = if forward { *next } else { *previous };
            }
            Self::Inserted {
                node_start,
                link_start,
                nodes,
                links,
                previous,
                primary,
            } => {
                if forward {
                    board.nodes.extend(mem::take(nodes));
                    board.links.extend(mem::take(links));
                    board.selection = Some(*primary);
                } else {
                    // LIFO means the complete appended suffix belongs to this
                    // edit, plus any now-hidden slots needed by later redo steps.
                    *nodes = board.nodes.split_off(*node_start);
                    *links = board.links.split_off(*link_start);
                    archive_unused(board, archived, nodes.iter());
                    board.selection = *previous;
                }
            }
        }
    }
}

fn heap_bytes(n: &Node) -> usize {
    n.name.capacity() + n.text.capacity() + n.media_id.as_ref().map_or(0, String::capacity)
}

fn check_budget(bytes: usize) -> Result<(), DocumentError> {
    if bytes > MAX_HISTORY_BYTES {
        return Err(DocumentError::HistoryBytes);
    }
    Ok(())
}

impl Board {
    pub(super) fn batch_ids(&self, ids: &[usize]) -> Vec<usize> {
        let mut seen = vec![false; self.nodes.len()];
        let mut live = Vec::with_capacity(ids.len().min(self.nodes.len()));
        for &id in ids {
            if self.visible(id) && !seen[id] {
                live.push(id);
                seen[id] = true;
            }
        }
        live
    }

    fn move_batch(&mut self, mut positions: Vec<Position>) -> Result<bool, DocumentError> {
        positions.retain(|&(i, x, y)| self.nodes[i].x != x || self.nodes[i].y != y);
        if positions.is_empty() {
            return Ok(false);
        }
        for &(i, x, y) in &positions {
            if !document::valid_position(x, y) {
                return Err(DocumentError::Geometry(i));
            }
        }
        let bytes = positions.capacity() * size_of::<Position>();
        check_budget(bytes)?;
        // Temporarily exchange just the coordinates, never the node strings.
        // Restore before propagating an error or touching the history stacks.
        swap_positions(&mut self.nodes, &mut positions);
        let check = self.check_position_batch();
        swap_positions(&mut self.nodes, &mut positions);
        check?;
        self.commit(
            Edit::Batch(BatchEdit::Positions {
                other: positions,
                primary: self.selection,
            }),
            bytes,
        );
        Ok(true)
    }

    pub fn try_translate(
        &mut self,
        ids: &[usize],
        dx: f64,
        dy: f64,
    ) -> Result<bool, DocumentError> {
        let ids = self.expanded_ids(ids)?;
        self.check_unlocked(&ids)?;
        let positions = ids
            .into_iter()
            .map(|i| {
                let n = &self.nodes[i];
                (i, n.x + dx, n.y + dy)
            })
            .collect();
        self.move_batch(positions)
    }

    pub fn try_arrange(&mut self, ids: &[usize], op: Arrangement) -> Result<bool, DocumentError> {
        use Arrangement::*;
        let mut ids = self.batch_ids(ids);
        let geometry = layout::Geometry::new(self, &mut ids)?;
        if ids.len() < 2 {
            return Ok(false);
        }
        let mut positions = Vec::with_capacity(ids.len());
        let horizontal = matches!(op, Left | Right | CenterX | DistributeX);
        let axis = |i: usize| {
            let n = &geometry.bounds[i];
            if horizontal { (n.x, n.w) } else { (n.y, n.h) }
        };
        let place = |i: usize, value: f64| {
            let n = &geometry.bounds[i];
            if horizontal {
                (i, value, n.y)
            } else {
                (i, n.x, value)
            }
        };
        if matches!(op, DistributeX | DistributeY) {
            if ids.len() < 3 {
                return Ok(false);
            }
            ids.sort_by(|&a, &b| axis(a).0.total_cmp(&axis(b).0));
            // Each locked item is another fixed endpoint. Space the movable
            // spans on either side separately so they cannot drift past it.
            let mut left = 0;
            for right in 1..ids.len() {
                if right + 1 != ids.len() && !geometry.fixed[ids[right]] {
                    continue;
                }
                let span = &ids[left..=right];
                let (start, first_size) = axis(ids[left]);
                let (end, last_size) = axis(ids[right]);
                let occupied: f64 = span.iter().map(|&i| axis(i).1).sum();
                let gap = (end + last_size - start - occupied) / (right - left) as f64;
                let mut cursor = start + (first_size + gap);
                for &i in &ids[left + 1..right] {
                    // Match Math.round on the old canvas, including negative halves.
                    let lower = cursor.floor();
                    let rounded = if cursor - lower >= 0.5 {
                        lower + 1.
                    } else {
                        lower
                    };
                    positions.push(place(i, rounded));
                    cursor += axis(i).1 + gap;
                }
                left = right;
            }
        } else {
            let (mut start, mut end) = (f64::INFINITY, f64::NEG_INFINITY);
            for &i in &ids {
                let (origin, size) = axis(i);
                start = start.min(origin);
                end = end.max(origin + size);
            }
            for i in ids {
                let size = axis(i).1;
                let value = if matches!(op, Left | Top) {
                    start
                } else if matches!(op, Right | Bottom) {
                    end - size
                } else {
                    (start + end) * 0.5 - size * 0.5
                };
                positions.push(place(i, value));
            }
        }
        self.move_batch(geometry.expand(self, positions))
    }

    pub fn try_remove_set(&mut self, ids: &[usize]) -> Result<bool, DocumentError> {
        let ids = self.expanded_ids(ids)?;
        if ids.is_empty() {
            return Ok(false);
        }
        // Removing either endpoint also removes the wire. Protect incident
        // links even when the locked endpoint is outside the selection.
        let flags = self.inherited_flags();
        let mut removed = vec![false; self.nodes.len()];
        for &i in &ids {
            if flags[i].0 {
                return Err(DocumentError::Locked(i));
            }
            removed[i] = true;
        }
        for (a, b) in self.visible_links() {
            if removed[a] && flags[b].0 {
                return Err(DocumentError::Locked(b));
            }
            if removed[b] && flags[a].0 {
                return Err(DocumentError::Locked(a));
            }
        }
        let bytes = ids.len() * size_of::<(usize, Node)>()
            + ids
                .iter()
                .map(|&i| heap_bytes(&self.nodes[i]))
                .sum::<usize>();
        check_budget(bytes)?;
        let next = self.selection.filter(|i| !ids.contains(i));
        let other = ids
            .into_iter()
            .map(|i| (i, self.nodes[i].tombstone()))
            .collect();
        self.commit(
            Edit::Batch(BatchEdit::Removed {
                other,
                previous: self.selection,
                next,
            }),
            bytes,
        );
        Ok(true)
    }

    fn check_insert_capacity(
        &self,
        nodes: usize,
        links: usize,
        bytes: usize,
    ) -> Result<(), DocumentError> {
        let (live, wires) = self.counts();
        if live + nodes > MAX_NODES {
            return Err(DocumentError::TooManyNodes);
        }
        if wires + links > MAX_LINKS {
            return Err(DocumentError::TooManyLinks);
        }
        check_budget(bytes)
    }

    fn capture(&self, ids: &[usize], mode: Capture) -> Result<Option<Contents>, DocumentError> {
        let ids = self.expanded_ids(ids)?;
        if ids.is_empty() {
            return Ok(None);
        }
        if ids.len() > MAX_NODES {
            return Err(DocumentError::TooManyNodes);
        }
        let mut index = vec![None; self.nodes.len()];
        let tree = self.groups()?;
        let mut history_bytes = ids.len() * size_of::<Node>();
        let mut pictures = BTreeMap::new();
        for (slot, &i) in ids.iter().enumerate() {
            let node = &self.nodes[i];
            document::check_node(i, node)?;
            if let Some(id) = &node.media_id
                && !pictures.contains_key(id)
            {
                let picture = self.picture(id).ok_or(DocumentError::PictureMissing)?;
                pictures.insert(id.clone(), picture.clone());
            }
            index[i] = Some(slot);
            history_bytes +=
                node.name.len() + node.text.len() + node.media_id.as_ref().map_or(0, String::len);
        }
        // Clipboard links are always fragment-local. Same-board duplicates
        // resolve the new indices here, preserving the original input order
        // when external and internal sources feed the same selected target.
        let offset = if mode == Capture::Clipboard {
            0
        } else {
            self.nodes.len()
        };
        let mut links = Vec::new();
        for &(a, b) in &self.links {
            let Some(&Some(target)) = index.get(b) else {
                continue;
            };
            let source = match index.get(a) {
                Some(Some(local)) => offset + local,
                Some(None) if mode == Capture::DuplicateWithInputs && self.visible(a) => {
                    if tree.flags(&self.nodes[a]).0 {
                        return Err(DocumentError::Locked(a));
                    }
                    a
                }
                _ => continue,
            };
            if links.len() == MAX_LINKS {
                return Err(DocumentError::TooManyLinks);
            }
            links.push((source, offset + target));
        }
        history_bytes += links.len() * size_of::<(usize, usize)>();
        if mode != Capture::Clipboard {
            self.check_insert_capacity(ids.len(), links.len(), history_bytes)?;
        }
        // No large strings are cloned before checking duplicate/undo capacity.
        let mut nodes = Vec::with_capacity(ids.len());
        for i in ids {
            let original = &self.nodes[i];
            let mut copy = original.clone();
            if let Some((parent, _)) = tree.ancestors(original).next()
                && index[parent].is_none()
            {
                if mode == Capture::Clipboard {
                    // A clipboard must never acquire an unrelated parent
                    // with the same numeric ID on another board.
                    copy.parent_group = None;
                    (copy.locked, copy.disabled) = tree.flags(original);
                } else if tree.flags(&self.nodes[parent]).0 {
                    return Err(DocumentError::Locked(parent));
                }
            }
            nodes.push(copy);
        }
        let primary = self
            .selection
            .and_then(|i| index.get(i).copied().flatten())
            .unwrap_or(0);
        Ok(Some(Contents {
            nodes,
            links,
            primary,
            pictures,
            history_bytes,
        }))
    }

    pub fn copy_set(&self, ids: &[usize]) -> Option<Fragment> {
        self.capture(ids, Capture::Clipboard)
            .ok()
            .flatten()
            .map(|data| Fragment(Arc::new(data)))
    }

    pub fn try_duplicate_set(&mut self, ids: &[usize]) -> Result<Vec<usize>, DocumentError> {
        self.try_duplicate_at(ids, 36., 36.)
    }

    pub fn try_duplicate_at(
        &mut self,
        ids: &[usize],
        dx: f64,
        dy: f64,
    ) -> Result<Vec<usize>, DocumentError> {
        let Some(data) = self.capture(ids, Capture::Duplicate)? else {
            return Ok(Vec::new());
        };
        self.insert_contents(data, dx, dy)
    }

    /// Shift+Alt duplication keeps incoming wires from visible, unselected
    /// sources on this board. No such references ever enter a Fragment.
    pub fn try_duplicate_with_inputs(
        &mut self,
        ids: &[usize],
        dx: f64,
        dy: f64,
    ) -> Result<Vec<usize>, DocumentError> {
        let Some(data) = self.capture(ids, Capture::DuplicateWithInputs)? else {
            return Ok(Vec::new());
        };
        self.insert_contents(data, dx, dy)
    }

    pub fn try_paste(
        &mut self,
        fragment: &Fragment,
        dx: f64,
        dy: f64,
    ) -> Result<Vec<usize>, DocumentError> {
        let data = fragment.0.as_ref();
        self.check_insert_capacity(data.nodes.len(), data.links.len(), data.history_bytes)?;
        let mut paste = data.clone();
        for (a, b) in &mut paste.links {
            *a += self.nodes.len();
            *b += self.nodes.len();
        }
        self.insert_contents(paste, dx, dy)
    }

    fn insert_contents(
        &mut self,
        mut data: Contents,
        dx: f64,
        dy: f64,
    ) -> Result<Vec<usize>, DocumentError> {
        // Assign all IDs before rewriting any parents: a child can precede
        // its header, and imported u32 IDs need not be small or contiguous.
        let mut remap = HashMap::new();
        if data.nodes.iter().any(|n| n.group_id.is_some()) {
            let occupied: HashSet<_> = self
                .visible_nodes()
                .filter_map(|(_, n)| n.group_id)
                .collect();
            let mut next = 1;
            for id in data.nodes.iter().filter_map(|n| n.group_id) {
                while occupied.contains(&next) {
                    next += 1;
                }
                remap.insert(id, next);
                next += 1;
            }
        }
        for node in &mut data.nodes {
            if let Some(id) = node.group_id {
                node.group_id = Some(remap[&id]);
            }
            if let Some(parent) = node.parent_group.and_then(|id| remap.get(&id)) {
                node.parent_group = Some(*parent);
            }
            node.x += dx;
            node.y += dy;
        }
        self.check_fragment(&data.nodes, &data.links, &data.pictures)?;
        let node_start = self.nodes.len();
        let link_start = self.links.len();
        let ids = (node_start..node_start + data.nodes.len()).collect();
        for (id, picture) in data.pictures {
            self.pictures.entry(id).or_insert(picture);
        }
        self.commit(
            Edit::Batch(BatchEdit::Inserted {
                node_start,
                link_start,
                nodes: data.nodes,
                links: data.links,
                previous: self.selection,
                primary: node_start + data.primary,
            }),
            data.history_bytes,
        );
        Ok(ids)
    }
}
