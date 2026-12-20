use xingmang_canvas_core::{Board, Kind, MAX_LINKS, MAX_NODES, Node};
use xingmang_flow::{Issue, IssueKind, Report, Scope, SkipCause, Skipped, inspect};

fn graph(count: usize, links: &[(usize, usize)]) -> Board {
    let mut board = Board::blank();
    board.nodes = vec![Node::new(0., 0., 120., 90., "图像", Kind::Image, 0); count];
    board.links.extend_from_slice(links);
    board
}

fn issue(node: usize, kind: IssueKind) -> Issue {
    Issue { node, kind }
}

#[test]
fn from_adds_dependencies_of_successors_without_taking_their_other_branches() {
    let mut board = graph(9, &[(0, 1), (1, 3), (2, 3), (4, 2), (0, 5), (2, 6), (3, 7)]);
    board.nodes[6].missing_media = true;
    let through = inspect(&board, Scope::Through(1));
    assert_eq!((through.node_count, through.edge_count), (2, 1));
    assert_eq!(through.ordered, [0, 1]);
    let from = inspect(&board, Scope::From(1));
    assert_eq!((from.node_count, from.edge_count), (6, 5));
    assert_eq!(from.ordered, [0, 1, 4, 2, 3, 7]);
    assert!(from.issues.is_empty());
    let all = inspect(&board, Scope::All);
    assert_eq!((all.node_count, all.edge_count), (9, 7));
    assert_eq!(all.ordered, [0, 1, 4, 2, 3, 5, 6, 7, 8]);
    assert_eq!(all.issues, [issue(6, IssueKind::MissingMedia)]);
    board.links.reverse();
    assert_eq!(inspect(&board, Scope::All), all);
    assert_eq!(inspect(&board, Scope::From(1)), from);
}

#[test]
fn empty_and_stale_targets_never_widen_the_scope_or_renumber_live_nodes() {
    assert_eq!(inspect(&Board::blank(), Scope::All), Report::default());
    let mut board = graph(4, &[(0, 1), (1, 2), (2, 3), (3, usize::MAX), (99, 0)]);
    board.nodes[1].hidden = true;
    board.nodes[1].missing_media = true;
    board.nodes[2].kind = Kind::Prompt;
    for scope in [Scope::From(1), Scope::Through(usize::MAX)] {
        assert_eq!(inspect(&board, scope), Report::default());
    }
    let report = inspect(&board, Scope::Through(3));
    assert_eq!((report.node_count, report.edge_count), (2, 1));
    assert_eq!(report.ordered, [2, 3]);
    assert_eq!(report.issues, [issue(2, IssueKind::EmptyPrompt)]);
    assert_eq!(inspect(&board, Scope::All).ordered, [0, 2, 3]);
}

#[test]
fn separate_cycles_and_downstream_blockage_do_not_affect_healthy_branches() {
    use IssueKind::{BlockedByCycle, Cycle, MissingMedia};
    let mut board = graph(
        10,
        &[
            (0, 1),
            (1, 2),
            (2, 1),
            (2, 3),
            (3, 4),
            (4, 5),
            (5, 4),
            (5, 6),
            (7, 8),
            (7, 3),
            (9, 9),
        ],
    );
    board.nodes[4].missing_media = true;
    let all = inspect(&board, Scope::All);
    assert_eq!(all.ordered, [0, 7, 8]);
    assert_eq!(
        all.issues,
        [
            issue(1, Cycle),
            issue(2, Cycle),
            issue(3, BlockedByCycle),
            issue(4, Cycle),
            issue(4, MissingMedia),
            issue(5, Cycle),
            issue(6, BlockedByCycle),
            issue(9, Cycle)
        ]
    );
    assert_ne!(all.issues[0].message(), all.issues[2].message());
    let part = inspect(&board, Scope::Through(3));
    assert_eq!((part.node_count, part.edge_count), (5, 5));
    assert_eq!(part.ordered, [0, 7]);
    assert_eq!(part.issues, all.issues[..3]);
    assert!(inspect(&board, Scope::Through(8)).issues.is_empty());
    board.links.reverse();
    assert_eq!(inspect(&board, Scope::All), all);
}

#[test]
fn only_blank_source_prompts_and_unresolved_media_need_input() {
    let mut board = graph(7, &[(0, 1)]);
    for node in &mut board.nodes[..3] {
        node.kind = Kind::Prompt;
        node.text = "   \n\t　".into();
    }
    board.nodes[2].text.push('景');
    board.nodes[3].missing_media = true;
    board.nodes[4].kind = Kind::Preview;
    board.nodes[4].media_id = Some("a".repeat(64));
    board.nodes[6].kind = Kind::Palette;
    let report = inspect(&board, Scope::All);
    assert_eq!(report.ordered, [0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(
        report.issues,
        [
            issue(0, IssueKind::EmptyPrompt),
            issue(3, IssueKind::MissingMedia),
            issue(4, IssueKind::MissingMedia)
        ]
    );
    assert!(
        report
            .issues
            .iter()
            .all(|issue| !issue.message().is_empty())
    );
}

#[test]
fn registered_image_is_valid_and_inspection_preserves_the_document() {
    // A one-pixel PNG in a v2 board exercises the actual picture registry.
    let doc = br#"{
        "schema":"xingmang.canvas","version":2,"view":{"x":0,"y":0,"z":1},"selection":0,
        "nodes":[{"x":0,"y":0,"w":120,"h":90,"name":"A","text":"","kind":"image","art":0,
          "media_id":"431ced6916a2a21a156e38701afe55bbd7f88969fbbfc56d7fe099d47f265460"}],
        "links":[],
        "pictures":[{"mimeType":"image/png",
          "bytesBase64":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
          "sha256":"431ced6916a2a21a156e38701afe55bbd7f88969fbbfc56d7fe099d47f265460"}]
    }"#;
    let board = Board::decode(doc).unwrap();
    let before = board.encode().unwrap();
    let report = inspect(&board, Scope::All);
    assert_eq!(report.ordered, [0]);
    assert!(report.issues.is_empty());
    assert_eq!(board.encode().unwrap(), before);
}

#[test]
fn document_limits_support_long_paths_and_deep_cycles_without_recursion() {
    let mut board = graph(MAX_NODES, &[]);
    board.links = (1..MAX_NODES)
        .flat_map(|gap| (0..MAX_NODES - gap).map(move |id| (id, id + gap)))
        .take(MAX_LINKS)
        .collect();
    let all = inspect(&board, Scope::Through(MAX_NODES - 1));
    assert_eq!((all.node_count, all.edge_count), (MAX_NODES, MAX_LINKS));
    assert!(all.ordered.into_iter().eq(0..MAX_NODES));
    *board.links.last_mut().unwrap() = (1, 0);
    let tail = inspect(&board, Scope::From(0));
    assert!(tail.ordered.is_empty());
    assert_eq!(tail.issues.len(), MAX_NODES);
    assert_eq!(tail.issues[1], issue(1, IssueKind::Cycle));
    assert!(
        tail.issues[2..]
            .iter()
            .all(|i| i.kind == IssueKind::BlockedByCycle)
    );
    *board.links.last_mut().unwrap() = (MAX_NODES - 1, 0);
    let ring = inspect(&board, Scope::All);
    assert!(ring.ordered.is_empty());
    assert_eq!(ring.issues.len(), MAX_NODES);
    assert!(ring.issues.iter().all(|i| i.kind == IssueKind::Cycle));
}

#[test]
fn every_three_node_graph_agrees_with_transitive_closure() {
    let mut board = graph(3, &[]);
    for mask in 0..512 {
        board.links.clear();
        let mut reach = [[false; 3]; 3];
        for bit in 0..9 {
            if mask & (1 << bit) != 0 {
                let (from, to) = (bit / 3, bit % 3);
                board.links.push((from, to));
                reach[from][to] = true;
            }
        }
        // Warshall without a reflexive diagonal: reach[i][i] requires a cycle.
        for via in 0..3 {
            let suffix = reach[via];
            for row in &mut reach {
                if row[via] {
                    for (cell, path) in row.iter_mut().zip(suffix) {
                        *cell |= path;
                    }
                }
            }
        }
        let targeted = (0..3).flat_map(|i| [Scope::Through(i), Scope::From(i)]);
        for scope in std::iter::once(Scope::All).chain(targeted) {
            let target = |id| match scope {
                Scope::All => true,
                Scope::Through(root) => root == id,
                Scope::From(root) => root == id || reach[root][id],
            };
            let selected = |id: usize| target(id) || (0..3).any(|to| target(to) && reach[id][to]);
            let mut expected = Report::default();
            let mut sortable = Vec::new();
            for id in (0..3).filter(|&id| selected(id)) {
                expected.node_count += 1;
                if reach[id][id] {
                    expected.issues.push(issue(id, IssueKind::Cycle));
                } else if (0..3).any(|i| reach[i][i] && reach[i][id]) {
                    expected.issues.push(issue(id, IssueKind::BlockedByCycle));
                } else {
                    sortable.push(id);
                }
            }
            for &(from, to) in &board.links {
                if selected(from) && selected(to) {
                    expected.edge_count += 1;
                }
            }
            while !sortable.is_empty() {
                let ready = sortable
                    .iter()
                    .position(|&id| !sortable.iter().any(|&i| reach[i][id]))
                    .unwrap();
                expected.ordered.push(sortable.remove(ready));
            }
            assert_eq!(inspect(&board, scope), expected, "{mask:#011b} {scope:?}");
        }
    }
}

#[test]
fn a_group_scope_inspects_live_descendants_and_respects_boundary_edges() {
    let mut b = graph(7, &[(0, 1), (1, 2), (2, 3), (4, 5), (0, 6)]);
    let inner = b.try_group(&[1, 2]).unwrap();
    let outer = b.try_group(&[inner, 4]).unwrap();
    b.try_set_locked(&[outer], true).unwrap();
    let through = inspect(&b, Scope::Through(outer));
    assert_eq!(through.ordered, [0, 1, 2, 4]);
    assert_eq!(through.edge_count, 2);
    assert_eq!(inspect(&b, Scope::From(inner)).ordered, [0, 1, 2, 3]);
    assert_eq!(inspect(&b, Scope::From(outer)).ordered, [0, 1, 2, 3, 4, 5]);
    let all = inspect(&b, Scope::All);
    assert_eq!(all.node_count, 7);
    assert_eq!(all.edge_count, 5);
    assert!(all.issues.is_empty());
}

#[test]
fn disabled_branches_are_dormant_without_changing_the_saved_graph() {
    let mut b = graph(5, &[(0, 1), (1, 2), (2, 1), (2, 3)]);
    b.nodes[1].missing_media = true;
    b.nodes[3].kind = Kind::Prompt;
    let inner = b.try_group(&[1, 2]).unwrap();
    let outer = b.try_group(&[inner, 4]).unwrap();
    let before = inspect(&b, Scope::All);
    assert!(before.issues.contains(&issue(1, IssueKind::Cycle)));
    let links = b.links.clone();
    b.try_set_disabled(&[outer], true).unwrap();
    let selected = inspect(&b, Scope::All);
    assert_eq!(selected.ordered, [0]);
    assert_eq!(selected.edge_count, 0);
    assert!(selected.issues.is_empty());
    assert_eq!(
        selected.skipped,
        [
            Skipped {
                node: 1,
                cause: SkipCause::Disabled
            },
            Skipped {
                node: 2,
                cause: SkipCause::Disabled
            },
            Skipped {
                node: 3,
                cause: SkipCause::Upstream
            },
            Skipped {
                node: 4,
                cause: SkipCause::Disabled
            },
        ]
    );
    for scope in [Scope::Through(outer), Scope::From(inner), Scope::Through(2)] {
        let report = inspect(&b, scope);
        assert_eq!(report.ordered, [0]);
        assert!(
            report
                .skipped
                .iter()
                .any(|s| s.node == 2 && s.cause == SkipCause::Disabled)
        );
    }
    assert_eq!(b.links, links);
    assert!(b.history(false));
    assert_eq!(inspect(&b, Scope::All), before);
}

#[test]
fn skip_is_transitive_across_joins_without_unrelated_siblings() {
    let mut b = graph(8, &[(0, 2), (1, 2), (2, 3), (3, 4), (1, 5), (5, 6), (7, 4)]);
    b.nodes[0].disabled = true;
    b.nodes[3].missing_media = true;
    let all = inspect(&b, Scope::All);
    assert_eq!(all.ordered, [1, 5, 6, 7]);
    assert_eq!(all.edge_count, 2);
    assert!(all.issues.is_empty());
    let branch = inspect(&b, Scope::From(2));
    assert_eq!(branch.ordered, [1, 7]);
    assert_eq!(branch.skipped, all.skipped);
    assert_eq!(branch.skipped.last().unwrap().cause, SkipCause::Upstream);
    assert!(inspect(&b, Scope::Through(6)).skipped.is_empty());
}
