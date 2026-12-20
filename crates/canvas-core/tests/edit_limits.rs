use xingmang_canvas_core::{
    Board, DocumentError, Kind, MAX_DOCUMENT_BYTES, MAX_LINKS, MAX_NAME_BYTES, MAX_NODES,
    MAX_TEXT_BYTES, Node,
};

fn prompt() -> Node {
    Node::new(0., 0., 160., 100., "文本", Kind::Prompt, 0)
}

#[test]
fn invalid_edits_preserve_undo_redo_selection_and_saved_content() {
    let mut b = Board::blank();
    b.try_insert(Kind::Prompt, false).unwrap();
    assert!(b.try_update_selected(|n| n.name = "下一步".into()).unwrap());
    assert!(b.history(false));
    let before = b.encode().unwrap();
    let state = (b.content_id(), b.revision, b.selection);
    assert_eq!(
        b.try_update_selected(|n| n.name = "字".repeat(MAX_NAME_BYTES / 3 + 1)),
        Err(DocumentError::Content(0))
    );
    assert_eq!(
        b.try_update_selected(|n| n.text = "x".repeat(MAX_TEXT_BYTES + 1)),
        Err(DocumentError::Content(0))
    );
    assert_eq!(
        b.try_update_selected(|n| n.w = f64::NAN),
        Err(DocumentError::Geometry(0))
    );
    let old = b.current().unwrap().clone();
    b.preview_move(0, 1.1e12, -8.);
    assert_eq!(b.try_finish_drag(0, old), Err(DocumentError::Geometry(0)));
    assert_eq!((b.content_id(), b.revision, b.selection), state);
    assert_eq!(b.encode().unwrap(), before);
    assert!(b.can_undo() && b.can_redo());
    assert!(b.history(true));
    assert_eq!(b.current().unwrap().name, "下一步");
}

#[test]
fn capacity_counts_visible_nodes_and_rejected_insert_never_creates_a_slot() {
    let mut b = Board::blank();
    b.nodes.resize(MAX_NODES, prompt());
    b.selection = Some(0);
    for duplicate in [false, true] {
        assert_eq!(
            b.try_insert(Kind::Prompt, duplicate),
            Err(DocumentError::TooManyNodes)
        );
    }
    assert_eq!(b.nodes.len(), MAX_NODES);
    assert_eq!(b.selection, Some(0));
    assert!(!b.can_undo());
    assert!(b.try_update_selected(|n| n.hidden = true).unwrap());
    b.try_insert(Kind::Image, false).unwrap();
    assert_eq!(b.selection, Some(MAX_NODES));
    assert_eq!(b.counts().0, MAX_NODES);
    let loaded = Board::decode(&b.encode().unwrap()).unwrap();
    assert_eq!(loaded.selection, Some(MAX_NODES - 1));
    assert_eq!(loaded.current().unwrap().kind, Kind::Image);
    assert!(b.history(false));
    assert!(b.history(false));
    assert_eq!(b.counts().0, MAX_NODES);
}

#[test]
fn full_graph_allows_unlinking_and_reuses_capacity_freed_by_hidden_endpoints() {
    let mut b = Board::blank();
    b.nodes.resize(321, prompt());
    b.links = (0..321)
        .flat_map(|a| (0..321).filter(move |&b| a != b).map(move |b| (a, b)))
        .take(MAX_LINKS)
        .collect();
    b.selection = Some(0);
    assert_eq!(b.try_link(320, 319), Err(DocumentError::TooManyLinks));
    assert_eq!(
        b.try_duplicate_with_inputs(&[1], 1., 1.),
        Err(DocumentError::TooManyLinks)
    );
    assert_eq!(
        b.try_duplicate_set(&[0, 1]),
        Err(DocumentError::TooManyLinks)
    );
    assert_eq!(b.content_id(), 1);
    assert_eq!(b.selection, Some(0));
    assert!(!b.can_undo());
    assert_eq!(b.try_link(0, 1).unwrap(), Some(false));
    assert!(b.history(false));
    assert!(b.try_update_selected(|n| n.hidden = true).unwrap());
    assert_eq!(b.try_link(0, 1).unwrap(), None);
    assert_eq!(b.try_link(320, 319).unwrap(), Some(true));
    assert_eq!(b.links.len(), MAX_LINKS + 1);
    let loaded = Board::decode(&b.encode().unwrap()).unwrap();
    assert_eq!(loaded.counts(), b.counts());
    assert!(loaded.links.contains(&(319, 318)));
}

#[test]
fn camera_and_insertion_remain_valid_at_world_limits() {
    let mut b = Board::blank();
    b.nodes.push(prompt());
    b.nodes[0].x = 1.0e12;
    b.nodes[0].y = 1.0e12;
    b.selection = Some(0);
    b.fit();
    assert_eq!(b.view.x, 1.0e12);
    b.detail();
    assert_eq!(b.view.y, 1.0e12);
    assert!(b.encode().is_ok());
    assert_eq!(
        b.try_insert(Kind::Prompt, true),
        Err(DocumentError::Geometry(1))
    );
    b.set_view_center(-2.0e12, -2.0e12);
    b.zoom([0., 0.], 2.);
    let view = b.view;
    assert_eq!(view.x, -1.0e12);
    assert_eq!(
        b.try_insert(Kind::Image, false),
        Err(DocumentError::Geometry(1))
    );
    assert_eq!(b.view, view);
    assert_eq!(b.selection, Some(0));
    assert_eq!(b.content_id(), 1);
    assert!(b.encode().is_ok());
}

// Keep the first two nodes small and fill the rest with valid text. This is
// a real file at the byte limit, including the exact serialized JSON envelope.
fn full_document() -> Board {
    let mut b = Board::blank();
    b.nodes
        .resize(MAX_DOCUMENT_BYTES / MAX_TEXT_BYTES + 3, prompt());
    b.selection = Some(0);
    let mut remaining = MAX_DOCUMENT_BYTES - b.encode().unwrap().len();
    for n in b.nodes.iter_mut().skip(2) {
        let len = remaining.min(MAX_TEXT_BYTES);
        n.text = "x".repeat(len);
        remaining -= len;
    }
    assert_eq!(remaining, 0);
    assert_eq!(b.encode().unwrap().len(), MAX_DOCUMENT_BYTES);
    b
}

#[test]
fn byte_limit_checks_all_content_edits_then_recovers_after_a_smaller_change() {
    let mut b = full_document();
    let count = b.nodes.len();
    let original = b.current().unwrap().clone();
    assert_eq!(b.try_group(&[0, 1]), Err(DocumentError::TooLarge));
    assert_eq!(
        b.try_set_disabled(&[0, 1], true),
        Err(DocumentError::TooLarge)
    );
    assert_eq!(b.try_set_locked(&[0], true), Err(DocumentError::TooLarge));
    assert_eq!(b.nodes.len(), count);
    assert!(b.nodes[1].parent_group.is_none() && !b.nodes[1].disabled);
    assert_eq!(b.current(), Some(&original));
    assert_eq!(
        b.try_update_selected(|n| n.text.push('A')),
        Err(DocumentError::TooLarge)
    );
    assert_eq!(
        b.try_insert(Kind::Image, false),
        Err(DocumentError::TooLarge)
    );
    assert_eq!(
        b.try_insert(Kind::Prompt, true),
        Err(DocumentError::TooLarge)
    );
    assert_eq!(b.try_link(0, 1), Err(DocumentError::TooLarge));
    assert_eq!(
        b.try_translate(&[0, 1], 132., 23.),
        Err(DocumentError::TooLarge)
    );
    assert_eq!(b.try_duplicate_set(&[0, 1]), Err(DocumentError::TooLarge));
    b.preview_move(0, 1234.5, -9999.75);
    assert_eq!(
        b.try_finish_drag(0, original.clone()),
        Err(DocumentError::TooLarge)
    );
    assert_eq!(b.current(), Some(&original));
    assert_eq!(b.content_id(), 1);
    assert!(!b.can_undo());
    assert_eq!(b.nodes.len(), count);
    assert_eq!(b.selection, Some(0));
    assert!(b.links.is_empty());

    b.selection = Some(2);
    assert!(
        b.try_update_selected(|n| n.text.truncate(MAX_TEXT_BYTES - 1024))
            .unwrap()
    );
    assert_eq!(
        b.try_insert(Kind::Prompt, true),
        Err(DocumentError::TooLarge)
    );
    b.selection = Some(0);
    // One byte of text can cost six bytes in JSON.
    assert_eq!(
        b.try_update_selected(|n| n.text = "\u{1}".repeat(200)),
        Err(DocumentError::TooLarge)
    );
    assert!(b.try_update_selected(|n| n.hidden = true).unwrap());
    b.selection = Some(1);
    assert!(
        b.try_update_selected(|n| n.text = "缩小后可编辑".into())
            .unwrap()
    );
    assert_eq!(b.try_link(1, 2).unwrap(), Some(true));
    b.try_insert(Kind::Prompt, true).unwrap();
    b.set_view_center(-9_876_543.123_456_79, 1.234_567_890_123_456_7e-298);
    b.zoom(b.view.center(), 0.812_345_678_901_234_5);
    assert!(b.encode().unwrap().len() <= MAX_DOCUMENT_BYTES);
}
