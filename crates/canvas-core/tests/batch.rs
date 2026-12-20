use xingmang_canvas_core::{
    Arrangement, Board, DocumentError, Kind, MAX_HISTORY, MAX_TEXT_BYTES, Node,
};

fn graph() -> Board {
    let mut b = Board::blank();
    b.nodes = vec![
        Node::new(0., 0., 100., 50., "甲", Kind::Prompt, 0),
        Node::new(150., 60., 400., 80., "乙", Kind::Image, 1),
        Node::new(900., 400., 100., 50., "丙", Kind::Preview, 2),
        Node::new(-300., -300., 100., 60., "外部", Kind::Palette, 0),
    ];
    b.links = vec![(0, 1), (1, 2), (3, 0), (2, 3)];
    b.selection = Some(1);
    b
}

#[test]
fn stale_repeated_and_empty_ids_do_not_mutate_unrelated_nodes() {
    let mut b = graph();
    b.nodes[3].hidden = true;
    let invalid = [3, 3, usize::MAX, 4];
    assert!(b.copy_set(&invalid).is_none());
    assert!(!b.try_translate(&invalid, f64::NAN, 0.).unwrap());
    assert!(!b.try_remove_set(&[]).unwrap());
    assert!(!b.try_arrange(&[2, 2, 3], Arrangement::Left).unwrap());
    assert!(!b.try_arrange(&[2, 1, 1], Arrangement::DistributeX).unwrap());
    assert!(b.try_duplicate_set(&invalid).unwrap().is_empty());
    assert!(!b.can_undo());
    assert_eq!(b.content_id(), 1);
    assert!(
        b.try_translate(&[1, 0, 1, 3, usize::MAX], 12., -17.)
            .unwrap()
    );
    assert_eq!((b.nodes[1].x, b.nodes[1].y), (162., 43.));
    assert_eq!((b.nodes[0].x, b.nodes[0].y), (12., -17.));
    assert_eq!(b.nodes[3].x, -300.);
    assert_eq!(b.selection, Some(1));
    assert!(b.history(false));
    assert_eq!(b.content_id(), 1);
    assert!(!b.can_undo());
}

#[test]
fn each_arrangement_is_one_reversible_edit_against_selection_bounds() {
    use Arrangement::*;
    for (op, x, y) in [
        (Left, 0., 60.),
        (Right, 600., 60.),
        (Top, 150., 0.),
        (Bottom, 150., 370.),
        (CenterX, 300., 60.),
        (CenterY, 150., 185.),
        (DistributeX, 300., 60.),
        (DistributeY, 150., 185.),
    ] {
        let mut b = graph();
        let initial = b.encode().unwrap();
        assert!(b.try_arrange(&[2, 1, 0], op).unwrap(), "{op:?}");
        assert_eq!((b.nodes[1].x, b.nodes[1].y), (x, y), "{op:?}");
        assert_eq!(b.nodes[3].x, -300.);
        let arranged = b.encode().unwrap();
        assert!(!b.try_arrange(&[0, 1, 2], op).unwrap());
        assert!(b.history(false));
        assert_eq!(b.encode().unwrap(), initial);
        assert!(!b.can_undo());
        assert!(b.history(true));
        assert_eq!(b.encode().unwrap(), arranged);
    }
}

#[test]
fn distribution_keeps_outer_nodes_and_rounds_negative_half_towards_positive() {
    let mut b = graph();
    b.nodes[0].x = -401.;
    b.nodes[1].x = -35.;
    b.nodes[2].x = 100.;
    assert!(b.try_arrange(&[2, 0, 1], Arrangement::DistributeX).unwrap());
    assert_eq!(b.nodes[0].x, -401.);
    assert_eq!(b.nodes[2].x, 100.);
    // (-401 + 100) + ((100 + 100 + 401) - (100 + 400 + 100)) / 2
    assert_eq!(b.nodes[1].x, -300.);
}

#[test]
fn coordinate_only_edits_keep_the_original_large_text_allocation() {
    let mut b = graph();
    b.nodes[1].text = "x".repeat(MAX_TEXT_BYTES);
    let original = b.nodes[1].text.as_ptr();
    for _ in 0..55 {
        assert!(b.try_translate(&[0, 1, 2], 1., 2.).unwrap());
        assert_eq!(b.nodes[1].text.as_ptr(), original);
    }
    assert_eq!(MAX_HISTORY, 50);
    for _ in 0..MAX_HISTORY {
        assert!(b.history(false));
    }
    assert!(!b.history(false));
    assert_eq!(b.nodes[1].x, 155.);
    assert!(b.try_arrange(&[0, 1, 2], Arrangement::Top).unwrap());
    assert_eq!(b.nodes[1].text.as_ptr(), original);
    assert!(!b.can_redo());
}

#[test]
fn removing_a_batch_hides_incident_edges_and_one_undo_restores_everything() {
    let mut b = graph();
    let before = b.encode().unwrap();
    assert!(b.try_remove_set(&[1, 1, 0, usize::MAX]).unwrap());
    assert_eq!(b.selection, None);
    assert_eq!(b.visible_links().collect::<Vec<_>>(), [(2, 3)]);
    assert_eq!(b.snapshot().links, [(0, 1)]);
    assert!(!b.try_remove_set(&[0, 1]).unwrap());
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), before);
    assert!(!b.can_undo());
    assert!(b.history(true));
    assert_eq!(b.counts(), (2, 1));
    assert!(b.history(false));
    assert!(b.try_remove_set(&[2, 3]).unwrap());
    assert_eq!(b.selection, Some(1));
}

#[test]
fn duplicate_and_paste_remap_internal_wires_without_external_connections() {
    let mut b = graph();
    b.nodes[0].text = "原始内容".into();
    let fragment = b.copy_set(&[2, 0, 1, 0, usize::MAX]).unwrap();
    let before = b.encode().unwrap();
    let ids = b.try_duplicate_at(&[2, 0, 1, 0], -24., 33.).unwrap();
    assert_eq!(ids, [4, 5, 6]);
    assert_eq!(b.selection, Some(6));
    assert_eq!(b.nodes[5].text, "原始内容");
    assert_eq!((b.nodes[5].x, b.nodes[5].y), (-24., 33.));
    assert_eq!(&b.links[4..], &[(5, 6), (6, 4)]);
    let duplicated = b.encode().unwrap();
    b.try_insert(Kind::Palette, false).unwrap();
    assert!(b.history(false));
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), before);
    assert_eq!(b.nodes.len(), 4);
    assert_eq!(b.links.len(), 4);
    assert!(b.history(true));
    assert_eq!(b.encode().unwrap(), duplicated);
    assert!(b.history(true));
    assert_eq!(b.counts(), (8, 6));
    b.nodes[0].text.clear();
    let mut other = Board::blank();
    assert_eq!(other.try_paste(&fragment, 7., -9.).unwrap(), [0, 1, 2]);
    assert_eq!(other.selection, Some(2));
    assert_eq!(other.links, [(1, 2), (2, 0)]);
    assert_eq!(other.nodes[1].text, "原始内容");
    assert_eq!((other.nodes[1].x, other.nodes[1].y), (7., -9.));
    assert!(other.history(false));
    assert_eq!(other.counts(), (0, 0));
    assert!(other.history(true));
    assert_eq!(other.counts(), (3, 2));
}

#[test]
fn clipboard_insertion_after_tombstones_uses_live_indices_and_does_not_expose_text() {
    let mut b = graph();
    b.nodes[1].text = "不可出现在调试日志里的正文".into();
    b.try_remove_set(&[0]).unwrap();
    let fragment = b.copy_set(&[0, 2, 1, 2]).unwrap();
    assert!(!format!("{fragment:?}").contains("不可出现在调试日志里的正文"));
    let before = b.encode().unwrap();
    assert_eq!(b.try_paste(&fragment, 40., 50.).unwrap(), [4, 5]);
    assert_eq!(b.selection, Some(5));
    let restored = Board::decode(&b.encode().unwrap()).unwrap();
    assert_eq!(restored.selection, Some(4));
    assert_eq!(restored.links, [(0, 1), (1, 2), (4, 3)]);
    assert_eq!(restored.nodes[4].text, b.nodes[1].text);
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), before);
    assert!(b.history(false));
    assert_eq!(b.counts(), (4, 4));
}

#[test]
fn shift_alt_keeps_visible_incoming_links_in_order_without_cross_board_references() {
    let mut b = graph();
    b.links = vec![(3, 1), (2, 1), (0, 1), (1, 3), (2, 3), (1, 2), (3, 0)];
    b.nodes[0].hidden = true;
    let before = b.encode().unwrap();
    let clipboard = b.copy_set(&[2, 1]).unwrap();
    let copies = b
        .try_duplicate_with_inputs(&[2, 1, 1, 0, usize::MAX], 20., -9.)
        .unwrap();
    assert_eq!(copies, [4, 5]);
    assert_eq!(b.selection, Some(5));
    assert_eq!(&b.links[7..], &[(3, 5), (4, 5), (5, 4)]);
    let after = b.encode().unwrap();
    let loaded = Board::decode(&after).unwrap();
    assert_eq!(&loaded.links[5..], &[(2, 4), (3, 4), (4, 3)]);
    assert!(b.history(false));
    assert!(!b.can_undo());
    assert_eq!(b.encode().unwrap(), before);
    assert!(b.history(true));
    assert_eq!(b.encode().unwrap(), after);
    assert!(b.history(false));
    b.try_duplicate_at(&[2, 1], 20., -9.).unwrap();
    assert_eq!(&b.links[7..], &[(4, 5), (5, 4)]);
    let mut destination = graph();
    destination.try_paste(&clipboard, 20., -9.).unwrap();
    assert_eq!(&destination.links[4..], &[(4, 5), (5, 4)]);
}

#[test]
fn invalid_member_rejects_the_entire_edit_and_retains_redo() {
    let mut b = graph();
    b.nodes[2].x = 1.0e12;
    b.try_translate(&[0, 1], 3., 3.).unwrap();
    b.history(false);
    let before = b.encode().unwrap();
    let version = (b.content_id(), b.revision, b.selection);
    for dx in [1., f64::INFINITY, f64::NAN] {
        assert!(matches!(
            b.try_translate(&[0, 1, 2], dx, 0.),
            Err(DocumentError::Geometry(_))
        ));
        assert!(matches!(
            b.try_duplicate_at(&[0, 1, 2], dx, 0.),
            Err(DocumentError::Geometry(_))
        ));
    }
    assert_eq!(b.encode().unwrap(), before);
    assert_eq!((b.content_id(), b.revision, b.selection), version);
    assert!(b.can_redo());
    assert!(b.history(true));
    assert_eq!(b.nodes[0].x, 3.);
}

#[test]
fn excessive_history_payload_is_rejected_without_partial_deletion() {
    let mut b = graph();
    b.nodes[0].text = "x".repeat(MAX_TEXT_BYTES);
    b.nodes.resize(37, b.nodes[0].clone());
    let ids = (0..b.nodes.len()).collect::<Vec<_>>();
    assert_eq!(b.try_remove_set(&ids), Err(DocumentError::HistoryBytes));
    assert_eq!(b.try_duplicate_set(&ids), Err(DocumentError::HistoryBytes));
    let fragment = b.copy_set(&ids).unwrap();
    assert_eq!(
        b.try_paste(&fragment, 0., 0.),
        Err(DocumentError::HistoryBytes)
    );
    assert_eq!(b.counts(), (37, 4));
    assert_eq!(b.content_id(), 1);
    assert!(!b.can_undo());
    assert!(b.try_translate(&ids, 1., -1.).unwrap());
    assert_eq!(b.nodes[0].text.len(), MAX_TEXT_BYTES);
}

#[test]
fn ten_thousand_nodes_duplicate_as_one_edit_and_remain_fully_reversible() {
    let mut b = Board::new(4);
    let ids = (0..10_000).collect::<Vec<_>>();
    let old = b.content_id();
    b.try_translate(&ids, -2.5, 0.25).unwrap();
    let moved = b.content_id();
    let copies = b.try_duplicate_set(&ids).unwrap();
    assert_eq!(copies.len(), 10_000);
    assert_eq!(b.counts(), (20_000, 80_000));
    assert_eq!(b.try_duplicate_set(&[0]), Err(DocumentError::TooManyNodes));
    assert_eq!(b.nodes[copies[9999]].x, b.nodes[9999].x + 36.);
    assert!(b.history(false));
    assert_eq!(b.counts(), (10_000, 40_000));
    assert_eq!(b.content_id(), moved);
    assert!(b.history(false));
    assert_eq!(b.content_id(), old);
    assert!(b.history(true));
    assert!(b.history(true));
    assert_eq!(b.counts(), (20_000, 80_000));
    assert!(b.try_remove_set(&copies).unwrap());
    assert_eq!(b.counts(), (10_000, 40_000));
    assert!(b.history(false));
    assert_eq!(b.counts(), (20_000, 80_000));
}
