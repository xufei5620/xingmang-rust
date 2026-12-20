//! Group IDs are document-local, independent of compacted node indices.
//! All parent walks are bounded. We rebuild the index for a batch because
//! importers construct the public graph directly, including forward references.
use super::{Board, DocumentError, Edit, Kind, MAX_HISTORY_BYTES, MAX_NODES, Node};
use std::collections::{HashMap, HashSet};
use std::mem;

pub const MAX_GROUP_DEPTH: usize = 16;
/// World-space inset for each frame, shared with the renderer and layout.
pub const GROUP_PADDING: f64 = 12.;
const TITLE_GAP: f64 = 16.;

pub(super) struct Groups<'a> {
    headers: HashMap<u32, (usize, &'a Node)>,
}

impl<'a> Groups<'a> {
    pub(super) fn build(
        nodes: impl Iterator<Item = (usize, &'a Node)> + Clone,
    ) -> Result<Self, DocumentError> {
        let mut headers = HashMap::new();
        for (i, n) in nodes.clone() {
            if let Some(id) = n.group_id
                && (id == 0
                    || n.kind != Kind::Prompt
                    || n.missing_media
                    || n.media_id.is_some()
                    || headers.insert(id, (i, n)).is_some())
            {
                return Err(DocumentError::Group(i));
            }
        }
        for (i, n) in nodes {
            let mut depth = usize::from(n.group_id.is_some());
            let mut parent = n.parent_group;
            while let Some(id) = parent {
                if depth >= MAX_GROUP_DEPTH {
                    return Err(DocumentError::GroupDepth);
                }
                let (_, header) = headers.get(&id).ok_or(DocumentError::Group(i))?;
                parent = header.parent_group;
                depth += 1;
            }
        }
        Ok(Self { headers })
    }

    pub(super) fn ancestors(&self, n: &Node) -> impl Iterator<Item = (usize, &'a Node)> + '_ {
        let mut next = n.parent_group;
        std::iter::from_fn(move || {
            let &(index, header) = self.headers.get(&next?)?;
            next = header.parent_group;
            Some((index, header))
        })
    }

    pub(super) fn flags(&self, n: &Node) -> (bool, bool) {
        self.ancestors(n)
            .fold((n.locked, n.disabled), |(l, d), (_, p)| {
                (l || p.locked, d || p.disabled)
            })
    }

    fn check_unlocked(&self, board: &Board, ids: &[usize]) -> Result<(), DocumentError> {
        for &i in ids {
            if self.flags(&board.nodes[i]).0 {
                return Err(DocumentError::Locked(i));
            }
        }
        Ok(())
    }

    fn expand(&self, board: &Board, mut ids: Vec<usize>) -> Vec<usize> {
        let mut selected = vec![false; board.nodes.len()];
        for &i in &ids {
            selected[i] = true;
        }
        for (i, n) in board.visible_nodes() {
            if !selected[i] && self.ancestors(n).any(|(p, _)| selected[p]) {
                ids.push(i);
            }
        }
        ids
    }
}

// Swapping only the edited fields keeps long prompts and shared pictures in
// place. At most one title card is inserted or retired in a hierarchy edit.
#[derive(Debug)]
struct Change {
    index: usize,
    parent_group: Option<u32>,
    x: f64,
    y: f64,
    locked: bool,
    disabled: bool,
}

impl Change {
    fn new(index: usize, node: &Node) -> Self {
        Self {
            index,
            parent_group: node.parent_group,
            x: node.x,
            y: node.y,
            locked: node.locked,
            disabled: node.disabled,
        }
    }
}

#[derive(Debug)]
pub(super) struct GroupEdit {
    changes: Vec<Change>,
    title: Option<(usize, Node)>,
    previous: Option<usize>,
    next: Option<usize>,
}

impl GroupEdit {
    pub(super) fn apply(&mut self, board: &mut Board, forward: bool) {
        if let Some((index, title)) = &mut self.title {
            mem::swap(&mut board.nodes[*index], title);
        }
        for change in &mut self.changes {
            let n = &mut board.nodes[change.index];
            mem::swap(&mut n.parent_group, &mut change.parent_group);
            mem::swap(&mut n.x, &mut change.x);
            mem::swap(&mut n.y, &mut change.y);
            mem::swap(&mut n.locked, &mut change.locked);
            mem::swap(&mut n.disabled, &mut change.disabled);
        }
        board.selection = if forward { self.next } else { self.previous };
    }
}

impl Board {
    pub(super) fn groups(&self) -> Result<Groups<'_>, DocumentError> {
        Groups::build(self.nodes.iter().enumerate().filter(|(_, n)| !n.hidden))
    }

    pub(super) fn check_unlocked(&self, ids: &[usize]) -> Result<(), DocumentError> {
        if ids.iter().any(|&i| self.nodes[i].parent_group.is_some()) {
            return self.groups()?.check_unlocked(self, ids);
        }
        if let Some(&i) = ids.iter().find(|&&i| self.nodes[i].locked) {
            return Err(DocumentError::Locked(i));
        }
        Ok(())
    }

    fn inherited(&self, index: usize) -> (bool, bool) {
        let Some(n) = self.nodes.get(index).filter(|n| !n.hidden) else {
            return (false, false);
        };
        if n.parent_group.is_none() {
            return (n.locked, n.disabled);
        }
        self.groups().map_or((true, true), |tree| tree.flags(n))
    }

    /// For an entire graph use inherited_flags to resolve all parents once.
    pub fn is_locked(&self, index: usize) -> bool {
        self.inherited(index).0
    }

    pub fn is_disabled(&self, index: usize) -> bool {
        self.inherited(index).1
    }

    /// (Locked, disabled) including ancestors, indexed by in-memory slot.
    pub fn inherited_flags(&self) -> Vec<(bool, bool)> {
        let tree = self.groups();
        self.nodes
            .iter()
            .map(|n| {
                if n.hidden {
                    (false, false)
                } else {
                    tree.as_ref().map_or((true, true), |t| t.flags(n))
                }
            })
            .collect()
    }

    /// All live nodes in a subtree (including its root), in document order.
    pub fn group_members(&self, index: usize) -> Vec<usize> {
        if !self.visible(index) {
            return Vec::new();
        }
        if self.nodes[index].group_id.is_none() {
            return vec![index];
        }
        let mut ids = self.expand_groups(&[index]);
        ids.sort_unstable();
        ids
    }

    /// Keep explicit selection order, then append remaining descendants in
    /// document order. A member selected via several groups occurs only once.
    pub fn expand_groups(&self, ids: &[usize]) -> Vec<usize> {
        self.expanded_ids(ids).unwrap_or_default()
    }

    pub(super) fn expanded_ids(&self, ids: &[usize]) -> Result<Vec<usize>, DocumentError> {
        let live = self.batch_ids(ids);
        if live.iter().any(|&i| self.nodes[i].group_id.is_some()) {
            return Ok(self.groups()?.expand(self, live));
        }
        Ok(live)
    }

    fn commit_groups(&mut self, mut edit: GroupEdit) -> Result<(), DocumentError> {
        let mut bytes = edit.changes.capacity() * size_of::<Change>();
        let mut insert = false;
        if let Some((index, title)) = &edit.title {
            insert = *index == self.nodes.len();
            let stored = if insert { title } else { &self.nodes[*index] };
            bytes += size_of::<Node>() + stored.name.capacity() + stored.text.capacity();
        }
        if bytes > MAX_HISTORY_BYTES {
            return Err(DocumentError::HistoryBytes);
        }
        if insert && let Some((_, title)) = &edit.title {
            self.nodes.push(title.tombstone());
        }
        // Preflight the resulting graph and exact file size before publishing
        // a new revision. A failed edit must not consume a slot or redo step.
        edit.apply(self, true);
        let result = self.check_group_change();
        edit.apply(self, false);
        if let Err(error) = result {
            if insert {
                self.nodes.pop();
            }
            return Err(error);
        }
        self.commit(Edit::Groups(edit), bytes);
        Ok(())
    }

    pub fn try_group(&mut self, ids: &[usize]) -> Result<usize, DocumentError> {
        let selected = self.batch_ids(ids);
        if selected.is_empty() {
            return Err(DocumentError::GroupSelection);
        }
        if self.visible_nodes().count() >= MAX_NODES {
            return Err(DocumentError::TooManyNodes);
        }
        let tree = self.groups()?;
        let chosen: HashSet<_> = selected.iter().copied().collect();
        let roots: Vec<_> = selected
            .iter()
            .copied()
            .filter(|&i| {
                !tree
                    .ancestors(&self.nodes[i])
                    .any(|(p, _)| chosen.contains(&p))
            })
            .collect();
        let top = &self.nodes[roots[0]];
        let parent = top.parent_group;
        if roots.iter().any(|&i| self.nodes[i].parent_group != parent) {
            return Err(DocumentError::GroupSelection);
        }
        let members = tree.expand(self, selected);
        tree.check_unlocked(self, &members)?;
        let mut id = 1;
        while tree.headers.contains_key(&id) {
            id += 1;
        }
        let mut left = f64::INFINITY;
        let mut above = f64::INFINITY;
        for i in members {
            left = left.min(self.nodes[i].x);
            above = above.min(self.nodes[i].y);
        }
        let mut title = Node::new(
            left,
            above - 48. - TITLE_GAP,
            224.,
            48.,
            format!("分组 {id}"),
            Kind::Prompt,
            0,
        );
        title.group_id = Some(id);
        title.parent_group = parent;
        let mut changes: Vec<_> = roots
            .into_iter()
            .map(|i| Change {
                parent_group: Some(id),
                ..Change::new(i, &self.nodes[i])
            })
            .collect();
        // Reserve room for the new title by moving only overlapping ancestor
        // titles upward. Siblings and descendants stay in world coordinates.
        let mut y = title.y;
        for (i, ancestor) in tree.ancestors(top) {
            y = (y - ancestor.h - TITLE_GAP).min(ancestor.y);
            if y < ancestor.y {
                changes.push(Change {
                    y,
                    ..Change::new(i, ancestor)
                });
            }
        }
        let index = self.nodes.len();
        self.commit_groups(GroupEdit {
            changes,
            title: Some((index, title)),
            previous: self.selection,
            next: Some(index),
        })?;
        Ok(index)
    }

    /// Promote direct children only. Descendant groups keep their original IDs.
    pub fn try_ungroup(&mut self, index: usize) -> Result<Vec<usize>, DocumentError> {
        let title = self
            .nodes
            .get(index)
            .filter(|n| !n.hidden)
            .ok_or(DocumentError::GroupSelection)?;
        let id = title.group_id.ok_or(DocumentError::GroupSelection)?;
        let tree = self.groups()?;
        tree.check_unlocked(self, &tree.expand(self, vec![index]))?;
        let ids: Vec<_> = self
            .visible_nodes()
            .filter_map(|(i, n)| (n.parent_group == Some(id)).then_some(i))
            .collect();
        let changes = ids
            .iter()
            .map(|&i| Change {
                parent_group: title.parent_group,
                ..Change::new(i, &self.nodes[i])
            })
            .collect();
        self.commit_groups(GroupEdit {
            changes,
            title: Some((index, title.tombstone())),
            previous: self.selection,
            next: ids.first().copied(),
        })?;
        Ok(ids)
    }

    pub fn try_set_locked(&mut self, ids: &[usize], locked: bool) -> Result<bool, DocumentError> {
        self.set_flags(ids, Some(locked), None)
    }

    pub fn try_set_disabled(
        &mut self,
        ids: &[usize],
        disabled: bool,
    ) -> Result<bool, DocumentError> {
        self.set_flags(ids, None, Some(disabled))
    }

    fn set_flags(
        &mut self,
        ids: &[usize],
        lock: Option<bool>,
        disable: Option<bool>,
    ) -> Result<bool, DocumentError> {
        let ids = self.batch_ids(ids);
        let tree = self.groups()?;
        let selected: HashSet<_> = ids.iter().copied().collect();
        let mut changes = Vec::new();
        for i in ids {
            let n = &self.nodes[i];
            let locked = lock.unwrap_or(n.locked);
            let disabled = disable.unwrap_or(n.disabled);
            if (locked, disabled) == (n.locked, n.disabled) {
                continue;
            }
            if (n.locked && lock != Some(false))
                || tree
                    .ancestors(n)
                    .any(|(p, a)| a.locked && !(lock == Some(false) && selected.contains(&p)))
            {
                return Err(DocumentError::Locked(i));
            }
            changes.push(Change {
                locked,
                disabled,
                ..Change::new(i, n)
            });
        }
        if changes.is_empty() {
            return Ok(false);
        }
        self.commit_groups(GroupEdit {
            changes,
            title: None,
            previous: self.selection,
            next: self.selection,
        })?;
        Ok(true)
    }
}
