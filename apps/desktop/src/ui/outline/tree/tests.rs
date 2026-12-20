use super::*;
use crate::board::{Kind, Node};

fn node(name: &str, group: Option<u32>, parent: Option<u32>) -> Node {
    let mut value = Node::new(0., 0., 224., 148., name, Kind::Prompt, 0);
    value.group_id = group;
    value.parent_group = parent;
    value
}

fn fixture() -> Board {
    let mut board = Board::blank();
    // The first child predates both its parents. Slot 2 is a tombstone.
    board.nodes = vec![
        node("海边 MiXeD", None, Some(81)),
        node("封面", None, None),
        node("海边", None, Some(90)),
        node("参考图", None, Some(90)),
        node("内层", Some(81), Some(90)),
        node("内层说明", None, Some(81)),
        node("外层", Some(90), None),
        node("封底", None, None),
    ];
    board.nodes[2].hidden = true;
    board.nodes[4].disabled = true;
    board.nodes[6].locked = true;
    board.selection = Some(0);
    board
}

fn indices(tree: &Tree) -> Vec<usize> {
    (0..tree.len())
        .map(|p| tree.row(p).unwrap().index)
        .collect()
}

#[test]
fn siblings_follow_document_order_and_flags_follow_ancestors() {
    let board = fixture();
    let tree = Tree::new(&board);
    assert_eq!(indices(&tree), [1, 6, 3, 4, 0, 5, 7]);
    assert_eq!(tree.selected_indices(), [0]);
    assert_eq!(tree.row(1).unwrap().children, 2);
    assert_eq!(tree.row(2).unwrap().depth, 1);
    assert_eq!(tree.row(4).unwrap().depth, 2);
    assert!(tree.row(4).unwrap().locked && tree.row(4).unwrap().disabled);
    assert!(tree.row(2).unwrap().locked && !tree.row(2).unwrap().disabled);
    assert!(!tree.row(6).unwrap().locked);
}

#[test]
fn search_expands_only_ancestors_and_restores_nested_folds_and_cursor() {
    let board = fixture();
    let mut tree = Tree::new(&board);
    tree.toggle(3);
    tree.toggle(1);
    tree.navigate("end", false);
    assert_eq!(indices(&tree), [1, 6, 7]);
    tree.search(&board, "  mIxEd ");
    assert_eq!(indices(&tree), [6, 4, 0]);
    assert_eq!(tree.matches, 1);
    assert_eq!(tree.selected_indices(), [0]);
    assert!(!tree.row(0).unwrap().matched);
    tree.toggle(0);
    assert_eq!(indices(&tree), [6, 4, 0]);
    tree.search(&board, "内层");
    assert_eq!(indices(&tree), [6, 4, 5]);
    assert_eq!(tree.matches, 2);
    assert_eq!(tree.selected_indices(), [4]);
    tree.search(&board, " ");
    assert_eq!(indices(&tree), [1, 6, 7]);
    assert_eq!(tree.selected_indices(), [7]);
    tree.toggle(1);
    assert_eq!(indices(&tree), [1, 6, 3, 4, 7]);
    assert!(tree.row(3).unwrap().folded);
}

#[test]
fn number_search_uses_one_based_board_slots_and_not_group_ids_or_list_positions() {
    let board = fixture();
    let mut tree = Tree::new(&board);
    for query in ["#1", "1", "海边"] {
        tree.search(&board, query);
        assert_eq!(tree.selected_indices(), [0]);
        assert_eq!(tree.matches, 1);
    }
    for query in ["#0", "#3", "#81", "#999999999999999999999999999999"] {
        tree.search(&board, query);
        tree.navigate("down", true);
        assert_eq!(tree.matches, 0);
        assert!(tree.page().is_empty());
        assert!(tree.selected_indices().is_empty());
    }
    tree.search(&board, "#7");
    assert_eq!(indices(&tree), [6]);
}

#[test]
fn arrow_keys_collapse_then_visit_parent_and_expand_then_visit_child() {
    let mut tree = Tree::new(&fixture());
    for (key, index) in [("left", 4), ("left", 4), ("left", 6), ("right", 3)] {
        tree.navigate(key, false);
        assert_eq!(tree.selected_indices(), [index]);
    }
    tree.navigate("down", false);
    assert!(tree.row(tree.active).unwrap().folded);
    tree.navigate("right", false);
    assert!(!tree.row(tree.active).unwrap().folded);
    tree.navigate("right", false);
    assert_eq!(tree.selected_indices(), [0]);
}

#[test]
fn ranges_include_only_shown_rows_in_both_directions() {
    let board = fixture();
    let mut tree = Tree::new(&board);
    tree.toggle(3);
    tree.navigate("home", false);
    tree.navigate("end", true);
    assert_eq!(tree.selected_indices(), [1, 6, 3, 4, 7]);
    tree.toggle(1);
    tree.navigate("end", false);
    tree.select(0, true);
    assert_eq!(tree.selected_indices(), [1, 6, 7]);
    tree.search(&board, "海边");
    tree.select(0, true);
    assert_eq!(tree.selected_indices(), [6, 4, 0]);
    tree.search(&board, "");
    assert_eq!(tree.selected_indices(), [1]);
}

#[test]
fn large_board_pages_are_bounded_and_selection_can_span_pages() {
    let mut board = Board::blank();
    board.nodes = vec![node("节点", None, None); 20_000];
    let mut tree = Tree::new(&board);
    assert_eq!(tree.page(), 0..PAGE);
    tree.navigate("pagedown", true);
    assert_eq!(tree.page(), PAGE..PAGE * 2);
    assert_eq!(tree.selected_indices(), (0..=PAGE).collect::<Vec<_>>());
    tree.navigate("pageup", false);
    let mut visited = Vec::new();
    loop {
        let page = tree.page();
        assert!(page.len() <= PAGE);
        visited.extend(page.clone());
        if page.end == tree.len() {
            break;
        }
        tree.navigate("pagedown", false);
    }
    assert_eq!(visited, (0..20_000).collect::<Vec<_>>());
    tree.navigate("end", false);
    tree.navigate("down", false);
    assert_eq!(tree.selected_indices(), [19_999]);
    tree.search(&board, "#20000");
    assert_eq!(tree.page(), 0..1);
    assert_eq!(tree.selected_indices(), [19_999]);
}

#[test]
fn refresh_invalidates_a_stale_choice_and_handles_empty_boards() {
    let mut board = fixture();
    let mut tree = Tree::new(&board);
    tree.search(&board, "#1");
    assert!(!tree.refresh(&board));
    board.nodes[0].hidden = true;
    assert!(tree.refresh(&board));
    assert!(tree.selected_indices().is_empty());
    board.nodes.clear();
    board.changed();
    assert!(tree.refresh(&board));
    tree.search(&board, "");
    tree.toggle(0);
    tree.navigate("end", true);
    assert!(tree.page().is_empty());
    assert!(tree.selected_indices().is_empty());
}
