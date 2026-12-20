//! Local dependency inspection only. All IDs are live Board indices, never
//! compacted document indices. No model selection, execution or network access.
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use xingmang_canvas_core::{Board, Kind};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    /// The target and every upstream dependency.
    Through(usize),
    /// The target and its successors, plus dependencies of the entire set.
    From(usize),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Includes nodes on or blocked by cycles.
    pub node_count: usize,
    pub edge_count: usize,
    /// Disabled sources and their downstream branches, in document order.
    /// Not included in node_count, edge_count or ordered.
    pub skipped: Vec<Skipped>,
    /// Structural order only. A missing input does not change dependencies.
    pub ordered: Vec<usize>,
    /// Stable by node ID. A node can have both a cycle and a missing input.
    pub issues: Vec<Issue>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub node: usize,
    pub cause: SkipCause,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipCause {
    Disabled,
    Upstream,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Issue {
    pub node: usize,
    pub kind: IssueKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    Cycle,
    BlockedByCycle,
    MissingMedia,
    EmptyPrompt,
}

impl Issue {
    pub fn message(&self) -> &'static str {
        match self.kind {
            IssueKind::Cycle => "此节点参与了循环，请调整连线",
            IssueKind::BlockedByCycle => "上游存在循环，暂时无法确定此节点的顺序",
            IssueKind::MissingMedia => "此节点引用的图片缺失，请重新添加图片",
            IssueKind::EmptyPrompt => "文本节点没有上游输入，请填写文本",
        }
    }
}

/// Inspect enabled content without mutating the board. Group headings select
/// all their enabled descendants. Locks protect edits only. A deleted or unknown
/// target yields an empty scope, never an accidental inspection of everything.
/// Graph work is O(E + V log V) in time and O(V + E) in space.
pub fn inspect(board: &Board, scope: Scope) -> Report {
    let mut graph = Graph::new(board);
    let mut included = graph.select(board, scope);
    let mut report = Report {
        skipped: graph.skip_disabled(board, &mut included),
        ..Report::default()
    };
    let mut degree = vec![0; board.nodes.len()];
    // Always choose the smallest ready ID, regardless of link insertion order.
    let mut ready = BinaryHeap::new();
    for (id, _) in board.visible_nodes().filter(|&(id, _)| included[id]) {
        report.node_count += 1;
        // Every scope is closed under dependencies, so all incoming links count.
        degree[id] = graph.incoming[id].len();
        report.edge_count += degree[id];
        if degree[id] == 0 {
            ready.push(Reverse(id));
        }
    }
    while let Some(Reverse(id)) = ready.pop() {
        report.ordered.push(id);
        for &next in &graph.outgoing[id] {
            if included[next] {
                degree[next] -= 1;
                if degree[next] == 0 {
                    ready.push(Reverse(next));
                }
            }
        }
    }

    let cyclic = graph.cycle_members(&degree);
    for (id, node) in board.visible_nodes().filter(|&(id, _)| included[id]) {
        let mut flag = |kind| report.issues.push(Issue { node: id, kind });
        if degree[id] != 0 {
            flag(if cyclic[id] {
                IssueKind::Cycle
            } else {
                IssueKind::BlockedByCycle
            });
        }
        if node.missing_media
            || node
                .media_id
                .as_deref()
                .is_some_and(|key| board.picture(key).is_none())
        {
            flag(IssueKind::MissingMedia);
        }
        if node.kind == Kind::Prompt && graph.incoming[id].is_empty() && node.text.trim().is_empty()
        {
            flag(IssueKind::EmptyPrompt);
        }
    }
    report
}

struct Graph {
    active: Vec<bool>,
    incoming: Vec<Vec<usize>>,
    outgoing: Vec<Vec<usize>>,
}

impl Graph {
    fn new(board: &Board) -> Self {
        let mut incoming = vec![Vec::new(); board.nodes.len()];
        let mut outgoing = vec![Vec::new(); board.nodes.len()];
        let active: Vec<_> = board
            .nodes
            .iter()
            .map(|node| !node.hidden && node.group_id.is_none())
            .collect();
        for (source, target) in board.visible_links() {
            if !active[source] || !active[target] {
                continue;
            }
            incoming[target].push(source);
            outgoing[source].push(target);
        }
        Self {
            active,
            incoming,
            outgoing,
        }
    }

    fn select(&self, board: &Board, scope: Scope) -> Vec<bool> {
        let mut included = vec![false; board.nodes.len()];
        match scope {
            Scope::All => included.clone_from(&self.active),
            Scope::Through(root) | Scope::From(root) => {
                if board.nodes.get(root).is_some_and(|node| !node.hidden) {
                    let mut ids = board.group_members(root);
                    ids.retain(|&id| self.active[id]);
                    for &id in &ids {
                        included[id] = true;
                    }
                    // Do not follow siblings of a dependency discovered in pass two.
                    if matches!(scope, Scope::From(_)) {
                        expand(&mut ids, &mut included, &self.outgoing);
                    }
                    expand(&mut ids, &mut included, &self.incoming);
                }
            }
        }
        included
    }

    /// First select the requested branch using the intact graph. Removing a
    /// disabled link sooner can incorrectly turn its consumer into a new input.
    fn skip_disabled(&mut self, board: &Board, included: &mut [bool]) -> Vec<Skipped> {
        if !board.nodes.iter().any(|node| node.disabled && !node.hidden) {
            return Vec::new();
        }
        let flags = board.inherited_flags();
        let mut queue = Vec::new();
        let mut skipped = vec![false; included.len()];
        for (i, &inside) in included.iter().enumerate() {
            if inside && flags[i].1 {
                queue.push(i);
                skipped[i] = true;
            }
        }
        let mut at = 0;
        while at < queue.len() {
            let source = queue[at];
            at += 1;
            for &i in &self.outgoing[source] {
                if included[i] && !skipped[i] {
                    skipped[i] = true;
                    queue.push(i);
                }
            }
        }
        let mut reasons = Vec::with_capacity(queue.len());
        for (i, selected) in included.iter_mut().enumerate() {
            if skipped[i] {
                *selected = false;
                reasons.push(Skipped {
                    node: i,
                    cause: if flags[i].1 {
                        SkipCause::Disabled
                    } else {
                        SkipCause::Upstream
                    },
                });
            }
        }
        // Ignore dormant links in both Kahn's pass and cycle attribution.
        for (i, &inside) in included.iter().enumerate() {
            if inside {
                self.incoming[i].retain(|&from| included[from]);
                self.outgoing[i].retain(|&to| included[to]);
            }
        }
        reasons
    }

    // Kahn leaves both cycles and their downstream dependants. Iterative
    // Kosaraju on just that remainder distinguishes them even on deep chains.
    fn cycle_members(&self, degree: &[usize]) -> Vec<bool> {
        let mut cyclic = vec![false; degree.len()];
        if degree.iter().all(|&d| d == 0) {
            return cyclic;
        }
        let mut seen = vec![false; degree.len()];
        let mut finished = Vec::new();
        let mut frames = Vec::new();
        for root in 0..degree.len() {
            if degree[root] == 0 || seen[root] {
                continue;
            }
            seen[root] = true;
            frames.push((root, 0));
            while let Some((id, cursor)) = frames.last_mut() {
                if let Some(&to) = self.outgoing[*id].get(*cursor) {
                    *cursor += 1;
                    if degree[to] != 0 && !seen[to] {
                        seen[to] = true;
                        frames.push((to, 0));
                    }
                } else {
                    finished.push(*id);
                    frames.pop();
                }
            }
        }
        // Mark everything outside the remainder visited so a reverse walk
        // cannot pull already ordered predecessors into a component.
        for (visited, &d) in seen.iter_mut().zip(degree) {
            *visited = d == 0;
        }
        let mut component = Vec::new();
        for root in finished.into_iter().rev() {
            if seen[root] {
                continue;
            }
            seen[root] = true;
            component.clear();
            component.push(root);
            expand(&mut component, &mut seen, &self.incoming);
            if component.len() > 1 || self.outgoing[root].contains(&root) {
                for &id in &component {
                    cyclic[id] = true;
                }
            }
        }
        cyclic
    }
}

fn expand(ids: &mut Vec<usize>, seen: &mut [bool], links: &[Vec<usize>]) {
    let mut cursor = 0;
    while cursor < ids.len() {
        for &id in &links[ids[cursor]] {
            if !seen[id] {
                seen[id] = true;
                ids.push(id);
            }
        }
        cursor += 1;
    }
}
