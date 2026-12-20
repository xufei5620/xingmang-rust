//! Rows refer to stable board slots, never to group IDs. Only the list of
//! visible rows changes during filtering and folding.
use crate::board::Board;
use std::collections::HashMap;
use std::ops::Range;

#[cfg(test)]
mod tests;

pub(super) const PAGE: usize = 24;

#[derive(Clone, Copy)]
pub(super) struct Entry {
    pub index: usize,
    pub depth: usize,
    pub children: usize,
    pub folded: bool,
    pub locked: bool,
    pub disabled: bool,
    pub matched: bool,
    parent: Option<usize>,
}

#[derive(Default)]
pub(super) struct Tree {
    entries: Vec<Entry>,
    shown: Vec<usize>,
    revision: u64,
    anchor: usize,
    restore: usize,
    pub active: usize,
    pub query: String,
    pub matches: usize,
}

impl Tree {
    pub fn new(board: &Board) -> Self {
        // A group title can follow its members in storage. Collect headers
        // first, then append siblings in the order in which they were saved.
        let headers: HashMap<_, _> = board
            .visible_nodes()
            .filter_map(|(i, n)| n.group_id.map(|id| (id, i)))
            .collect();
        let mut roots = Vec::new();
        let mut children = vec![Vec::new(); board.nodes.len()];
        for (i, node) in board.visible_nodes() {
            if let Some(&parent) = node.parent_group.as_ref().and_then(|id| headers.get(id)) {
                children[parent].push(i);
            } else {
                roots.push(i);
            }
        }
        let flags = board.inherited_flags();
        let mut tree = Self {
            revision: board.revision,
            ..Self::default()
        };
        let mut stack = Vec::new();
        let mut seen = vec![false; board.nodes.len()];
        // Valid boards are exhausted by the roots. For a partially constructed
        // graph also surface disconnected cycles exactly once, without recursion.
        for root in roots
            .into_iter()
            .chain(board.visible_nodes().map(|(i, _)| i))
        {
            if seen[root] {
                continue;
            }
            stack.push((root, None, 0));
            while let Some((index, parent, depth)) = stack.pop() {
                if seen[index] {
                    continue;
                }
                seen[index] = true;
                let pos = tree.entries.len();
                let (locked, disabled) = flags[index];
                tree.entries.push(Entry {
                    index,
                    parent,
                    depth,
                    children: children[index].len(),
                    locked,
                    disabled,
                    folded: false,
                    matched: false,
                });
                if Some(index) == board.selection {
                    tree.active = pos;
                }
                for &child in children[index].iter().rev() {
                    stack.push((child, Some(pos), depth + 1));
                }
            }
        }
        tree.anchor = tree.active;
        tree.shown.extend(0..tree.entries.len());
        tree
    }

    /// Never commit a click or Enter against a row that has been replaced.
    pub fn refresh(&mut self, board: &Board) -> bool {
        if self.revision == board.revision
            && self
                .row(self.active)
                .is_none_or(|e| board.nodes.get(e.index).is_some_and(|n| !n.hidden))
        {
            return false;
        }
        let query = std::mem::take(&mut self.query);
        *self = Self::new(board);
        self.search(board, &query);
        true
    }

    pub fn search(&mut self, board: &Board, value: &str) {
        if self.query.is_empty() {
            self.restore = self.active;
        }
        self.query = value.trim().to_lowercase();
        self.matches = 0;
        if self.query.is_empty() {
            self.unfiltered();
            self.select(self.restore, false);
            return;
        }
        let needle = self.query.as_str();
        let number = needle
            .strip_prefix('#')
            .unwrap_or(needle)
            .parse::<usize>()
            .ok();
        let fold = needle.chars().any(char::is_lowercase);
        let mut include = vec![false; self.entries.len()];
        for (i, entry) in self.entries.iter_mut().enumerate().rev() {
            let name = &board.nodes[entry.index].name;
            entry.matched = number == Some(entry.index + 1)
                || name.contains(needle)
                || (fold && name.to_lowercase().contains(needle));
            if entry.matched {
                include[i] = true;
                self.matches += 1;
            }
            // Parents precede children, so one reverse pass is enough even
            // for many matches sharing the same chain of ancestors.
            if include[i]
                && let Some(parent) = entry.parent
            {
                include[parent] = true;
            }
        }
        self.shown.clear();
        self.shown
            .extend((0..include.len()).filter(|&i| include[i]));
        let first = self.shown.iter().position(|&i| self.entries[i].matched);
        self.select(first.unwrap_or(0), false);
    }

    fn unfiltered(&mut self) {
        self.shown.clear();
        let mut skip_below = usize::MAX;
        for (i, entry) in self.entries.iter().enumerate() {
            if entry.depth <= skip_below {
                self.shown.push(i);
                skip_below = if entry.folded {
                    entry.depth
                } else {
                    usize::MAX
                };
            }
        }
    }

    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn row(&self, pos: usize) -> Option<Entry> {
        self.shown.get(pos).map(|&i| self.entries[i])
    }

    pub fn page(&self) -> Range<usize> {
        let start = self.active / PAGE * PAGE;
        start..(start + PAGE).min(self.len())
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.active)..(self.anchor.max(self.active) + 1).min(self.len())
    }

    pub fn selected_indices(&self) -> Vec<usize> {
        self.selection()
            .map(|p| self.entries[self.shown[p]].index)
            .collect()
    }

    pub fn select(&mut self, pos: usize, extend: bool) {
        self.active = pos.min(self.len().saturating_sub(1));
        if !extend {
            self.anchor = self.active;
        }
    }

    pub fn toggle(&mut self, pos: usize) {
        if !self.query.is_empty() || self.row(pos).is_none_or(|e| e.children == 0) {
            return;
        }
        let entry = &mut self.entries[self.shown[pos]];
        entry.folded = !entry.folded;
        self.unfiltered();
        // Toggling never changes the row of the title itself.
        self.select(pos, false);
    }

    pub fn navigate(&mut self, key: &str, extend: bool) {
        let Some(current) = self.row(self.active) else {
            return;
        };
        let pos = match key {
            "home" => 0,
            "end" => self.len() - 1,
            "up" => self.active.saturating_sub(1),
            "down" => self.active + 1,
            "pageup" => self.active.saturating_sub(PAGE),
            "pagedown" => self.active + PAGE,
            "left" | "right" if !self.query.is_empty() => return,
            "left" if !current.folded && current.children > 0 => return self.toggle(self.active),
            "left" => {
                let Some(parent) = current.parent else { return };
                self.shown.binary_search(&parent).unwrap_or(self.active)
            }
            "right" if current.folded => return self.toggle(self.active),
            "right" if current.children > 0 => self.active + 1,
            _ => return,
        };
        self.select(pos, extend);
    }
}
