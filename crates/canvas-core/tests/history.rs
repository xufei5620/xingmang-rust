use xingmang_canvas_core::{Board, DocumentError, Kind, MAX_TEXT_BYTES};

#[test]
fn camera_selection_cache_and_cancelled_drags_never_mark_content_dirty() {
    let mut board = Board::new(0);
    assert_eq!(board.content_id(), 1);
    let revision = board.revision;
    board.selection = Some(0);
    board.view.x += 50.;
    board.view.y -= 18.;
    board.zoom([145., 234.], 1.2);
    board.resize(1111., 800.);
    board.fit();
    board.detail();
    board.changed();
    assert_ne!(board.revision, revision);
    let original = board.current().unwrap().clone();
    board.preview_move(0, original.x + 8., original.y + 16.);
    assert_eq!(board.content_id(), 1);
    board.preview_move(0, original.x, original.y);
    board.finish_drag(0, original.clone());
    assert!(!board.update_selected(|_| {}));
    assert_eq!(board.link(1, 1), None);
    assert!(!board.history(false));
    assert_eq!(board.content_id(), 1);

    board.preview_move(0, original.x + 20., original.y);
    board.finish_drag(0, original.clone());
    let dragged_id = board.content_id();
    assert_ne!(dragged_id, 1);
    assert!(board.history(false));
    assert_eq!(board.content_id(), 1);
    assert_eq!(board.current(), Some(&original));
    assert!(board.history(true));
    assert_eq!(board.content_id(), dragged_id);
    assert_eq!(board.current().unwrap().x, original.x + 20.);
}

#[test]
fn undo_and_redo_restore_saved_ids_but_branching_never_reuses_them() {
    let mut board = Board::blank();
    assert_eq!(board.content_id(), 1);
    board.insert(Kind::Prompt, false);
    let inserted = board.content_id();
    assert!(board.update_selected(|n| n.text = "已保存".into()));
    let saved = board.content_id();
    assert_ne!(inserted, saved);
    board.insert(Kind::Prompt, true);
    let duplicated = board.content_id();
    assert_eq!(board.link(0, 1), Some(true));
    let connected = board.content_id();
    assert!(board.update_selected(|n| n.hidden = true));
    let deleted = board.content_id();
    let ids = [1, inserted, saved, duplicated, connected, deleted];
    assert!(ids.windows(2).all(|pair| pair[1] > pair[0]));
    for &id in ids[..5].iter().rev() {
        assert!(board.history(false));
        assert_eq!(board.content_id(), id);
    }
    for &id in &ids[1..] {
        assert!(board.history(true));
        assert_eq!(board.content_id(), id);
    }
    for _ in 0..4 {
        assert!(board.history(false));
    }
    assert_eq!(board.content_id(), inserted);
    assert!(board.update_selected(|n| n.text = "另一条分支".into()));
    let fork = board.content_id();
    assert!(!ids.contains(&fork));
    assert!(!board.can_redo());
    assert!(board.history(false));
    assert_eq!(board.content_id(), inserted);
    assert!(board.history(true));
    assert_eq!(board.content_id(), fork);
    assert_eq!(board.current().unwrap().text, "另一条分支");
    assert_eq!(
        Board::decode(&board.encode().unwrap())
            .unwrap()
            .content_id(),
        1
    );
}

#[test]
fn background_snapshot_captures_only_live_data_and_isolated_content_version() {
    let mut board = Board::new(0);
    board.selection = Some(1);
    assert!(board.update_selected(|n| n.hidden = true));
    board.selection = Some(3);
    assert!(board.update_selected(|n| n.name = "保存期间".into()));
    assert!(board.history(false));
    assert!(board.can_undo() && board.can_redo());
    board.view.x = -923.75;
    let saved = board.content_id();
    let expected = board.encode().unwrap();
    let snapshot = board.snapshot();
    assert_eq!(snapshot.content_id(), saved);
    assert!(!snapshot.can_undo() && !snapshot.can_redo());
    assert_eq!(snapshot.nodes.len(), 4);
    assert!(snapshot.nodes.iter().all(|node| !node.hidden));
    assert_eq!(snapshot.selection, Some(2));
    assert_eq!(snapshot.links, [(0, 1), (1, 2), (1, 3)]);
    let task = std::thread::spawn(move || (snapshot.content_id(), snapshot.encode().unwrap()));
    assert!(board.update_selected(|n| n.name = "稍后的编辑".into()));
    assert_ne!(board.content_id(), saved);
    assert_eq!(task.join().unwrap(), (saved, expected));
    assert!(board.history(false));
    assert_eq!(board.content_id(), saved);
    let clean = board.snapshot();
    assert!(board.history(false));
    assert_eq!(board.nodes.len(), 5);
    assert_eq!(clean.nodes.len(), 4);
    assert_eq!(board.snapshot().encode().unwrap(), board.encode().unwrap());
}

#[test]
fn snapshots_do_not_mask_broken_references_during_compaction() {
    let mut board = Board::new(0);
    board.nodes[1].hidden = true;
    board.selection = Some(99);
    assert_eq!(
        board.snapshot().encode().unwrap_err(),
        DocumentError::Selection
    );
    board.selection = None;
    board.links.push((1, 99));
    assert!(matches!(
        board.snapshot().encode(),
        Err(DocumentError::Link(_))
    ));
}

#[test]
fn unchanged_long_text_survives_many_renames_and_deletion_without_truncation() {
    let mut board = Board::blank();
    board.insert(Kind::Prompt, false);
    let text = "x".repeat(MAX_TEXT_BYTES);
    assert!(board.update_selected(|n| n.text.clone_from(&text)));
    let saved = board.content_id();
    for i in 0..49 {
        assert!(board.update_selected(|n| n.name = format!("新名称 {i}")));
    }
    assert!(board.update_selected(|n| n.hidden = true));
    assert!(board.nodes[0].text.is_empty());
    for _ in 0..50 {
        assert!(board.history(false));
        assert_eq!(board.current().unwrap().text, text);
    }
    assert_eq!(board.content_id(), saved);
    assert!(!board.can_undo());
    for _ in 0..50 {
        assert!(board.history(true));
    }
    assert!(board.current().is_none());
    assert!(board.history(false));
    assert_eq!(board.current().unwrap().text, text);
}
