use serde_json::{Value, json};
use xingmang_canvas_core::{
    Board, DocumentError, Kind, MAX_DOCUMENT_BYTES, MAX_LINKS, MAX_NAME_BYTES, MAX_NODES,
    MAX_TEXT_BYTES, Projection,
};

fn snapshot(board: &Board) -> Value {
    serde_json::from_slice(&board.encode().unwrap()).unwrap()
}

fn invalid(value: &Value) -> DocumentError {
    Board::decode(&serde_json::to_vec(value).unwrap()).unwrap_err()
}

#[test]
fn empty_board_supports_editing_projection_and_reopening() {
    let mut board = Board::blank();
    let mut projection = Projection::default();
    board.fit();
    board.detail();
    board.resize(f32::INFINITY, 120.);
    board.zoom([f32::NAN, 3.], 1.2);
    assert_eq!(board.extent(), None);
    assert_eq!(board.hit(board.view.center(), 8.), None);
    assert_eq!(board.link(0, 1), None);
    assert!(!board.update_selected(|_| panic!("empty selection")));
    assert!(!board.history(false));
    assert!(!board.history(true));
    projection.update(&board);
    assert!(projection.ids.is_empty() && projection.wires.is_empty());
    assert_eq!(
        Board::decode(&board.encode().unwrap()).unwrap().counts(),
        (0, 0)
    );

    board.insert(Kind::Prompt, true);
    assert_eq!(board.current().unwrap().text, "");
    assert_eq!(board.hit(board.view.center(), 0.), Some((0, false)));
    assert!(board.history(false));
    assert_eq!(board.counts(), (0, 0));
    assert_eq!(board.selection, None);
    assert!(board.history(true));
    assert_eq!(board.counts(), (1, 0));
}

#[test]
fn edits_survive_save_with_exact_camera_and_without_history_or_window_state() {
    let mut board = Board::new(0);
    board.selection = Some(0);
    assert_eq!(
        board.current().unwrap().text,
        "暮色漫过远山，湖面倒映\n最后一束金色的光。\n薄雾、松林、归鸟。"
    );
    assert!(board.update_selected(|n| {
        n.name = "夏夜 🌌".into();
        n.text = "第一行\n  原样保留空白\t第二行\n".into();
        n.x = 9_938_514.123_456_79;
    }));
    board.view.x = -9_951_231.56789123;
    board.view.y = 9_999_999.000000002;
    board.view.z = 0.124890912983212;
    let bytes = board.encode().unwrap();
    let mut loaded = Board::decode(&bytes).unwrap();
    loaded.resize(1400., 900.);
    assert_eq!(loaded.view.x, board.view.x);
    assert_eq!(loaded.view.y, board.view.y);
    assert_eq!(loaded.view.z, board.view.z);
    assert_eq!(loaded.selection, board.selection);
    assert_eq!(loaded.nodes, board.nodes);
    assert_eq!(loaded.links, board.links);
    assert!(board.can_undo());
    assert!(!loaded.can_undo() && !loaded.can_redo());
    assert_eq!(loaded.encode().unwrap(), bytes);
    let doc = snapshot(&board);
    assert_eq!(doc["schema"], "xingmang.canvas");
    assert_eq!(doc["version"], 1);
    assert_eq!(doc.as_object().unwrap().len(), 6);
    assert_eq!(doc["view"].as_object().unwrap().len(), 3);
    assert!(doc["nodes"][0].get("hidden").is_none());
}

#[test]
fn missing_media_survives_edits_and_defaults_to_false_for_earlier_files() {
    let mut board = Board::new(0);
    assert!(!board.current().unwrap().missing_media);
    assert!(board.update_selected(|n| n.missing_media = true));
    let bytes = board.encode().unwrap();
    let loaded = Board::decode(&bytes).unwrap();
    assert!(loaded.current().unwrap().missing_media);
    assert!(board.history(false));
    assert!(!board.current().unwrap().missing_media);
    assert!(board.history(true));
    assert!(board.current().unwrap().missing_media);
    let mut old = snapshot(&board);
    old["nodes"][2]
        .as_object_mut()
        .unwrap()
        .remove("missing_media");
    let loaded = Board::decode(&serde_json::to_vec(&old).unwrap()).unwrap();
    assert!(!loaded.current().unwrap().missing_media);
}

#[test]
fn deleted_nodes_and_incident_links_stay_deleted_without_damaging_undo() {
    let mut board = Board::new(0);
    board.selection = Some(1);
    let before = board.encode().unwrap();
    assert!(board.update_selected(|n| n.hidden = true));
    board.selection = Some(3);
    let bytes = board.encode().unwrap();
    assert!(!std::str::from_utf8(&bytes).unwrap().contains("星夜参考"));
    let loaded = Board::decode(&bytes).unwrap();
    assert_eq!(loaded.nodes.len(), 4);
    assert_eq!(loaded.links, [(0, 1), (1, 2), (1, 3)]);
    assert_eq!(loaded.selection, Some(2));
    assert_eq!(loaded.current(), board.current());
    assert!(loaded.nodes.iter().all(|n| !n.hidden));
    assert!(board.history(false));
    assert_eq!(board.encode().unwrap(), before);
    assert!(board.history(true));
    assert_eq!(board.counts(), (4, 3));
    assert_eq!(board.selection, None);
}

#[test]
fn full_stress_fixture_round_trips_and_remains_editable() {
    let board = Board::new(4);
    let bytes = board.encode().unwrap();
    let mut loaded = Board::decode(&bytes).unwrap();
    assert_eq!(loaded.counts(), (10_000, 40_000));
    assert_eq!(loaded.nodes, board.nodes);
    assert_eq!(loaded.links, board.links);
    assert_eq!(loaded.selection, board.selection);
    loaded.insert(Kind::Prompt, false);
    assert!(loaded.update_selected(|n| n.text = "新节点".to_owned()));
    assert_eq!(
        Board::decode(&loaded.encode().unwrap()).unwrap().counts(),
        (10_001, 40_000)
    );
}

#[test]
fn undo_restores_edge_order_selection_and_user_content_and_redo_is_bounded() {
    let mut board = Board::new(0);
    board.selection = Some(0);
    let first = board.encode().unwrap();
    assert_eq!(board.link(1, 2), Some(false));
    assert!(board.history(false));
    assert_eq!(board.encode().unwrap(), first);
    assert!(board.update_selected(|n| n.text = "自定义内容".into()));
    assert!(!board.can_redo());
    board.insert(Kind::Image, true);
    assert_eq!(board.current().unwrap().text, "自定义内容");
    assert!(board.history(false));
    assert_eq!(board.selection, Some(0));
    assert!(board.history(false));
    assert_eq!(board.encode().unwrap(), first);
    assert!(board.history(true));
    assert_eq!(board.current().unwrap().text, "自定义内容");
    for i in 0..120 {
        assert!(board.update_selected(|n| n.text = format!("值 {i}")));
    }
    for _ in 0..96 {
        assert!(board.history(false));
    }
    assert!(!board.history(false));
    assert_eq!(board.current().unwrap().text, "值 23");
    for _ in 0..96 {
        assert!(board.history(true));
    }
    assert!(!board.history(true));
    assert_eq!(board.current().unwrap().text, "值 119");
}

#[test]
fn malformed_schema_versions_unknown_fields_and_hidden_nodes_are_rejected() {
    let doc = snapshot(&Board::new(0));
    assert!(Board::decode(b"broken").is_err());
    let mut value = doc.clone();
    value["schema"] = json!("other");
    assert_eq!(invalid(&value), DocumentError::Schema);
    value = doc.clone();
    value["version"] = json!(7);
    assert_eq!(invalid(&value), DocumentError::Version(7));
    for key in ["history", "credentials"] {
        value = doc.clone();
        value[key] = json!("private test text");
        assert!(!invalid(&value).to_string().contains("private test text"));
    }
    for key in ["hidden", "apiKey", "accessToken"] {
        value = doc.clone();
        value["nodes"][0][key] = json!(true);
        assert!(matches!(invalid(&value), DocumentError::Malformed { .. }));
    }
}

#[test]
fn geometry_strings_palette_and_view_are_validated_on_both_boundaries() {
    let mut board = Board::new(0);
    let doc = snapshot(&board);
    for (field, value) in [
        ("x", json!(1e30)),
        ("y", json!(-1e30)),
        ("w", json!(0)),
        ("h", json!(-4)),
        ("h", json!(1e8)),
        ("name", json!("a".repeat(MAX_NAME_BYTES + 1))),
        ("text", json!("a".repeat(MAX_TEXT_BYTES + 1))),
        ("text", json!("ab\0cd")),
        ("art", json!(999)),
    ] {
        let mut bad = doc.clone();
        bad["nodes"][0][field] = value;
        assert!(
            Board::decode(&serde_json::to_vec(&bad).unwrap()).is_err(),
            "{field}"
        );
    }
    for z in [0., 0.001, 2.501] {
        let mut bad = doc.clone();
        bad["view"]["z"] = json!(z);
        assert_eq!(invalid(&bad), DocumentError::View);
    }
    board.nodes[0].x = f64::NAN;
    assert_eq!(board.encode().unwrap_err(), DocumentError::Geometry(0));
    board.nodes[0].x = 0.;
    board.view.y = f64::INFINITY;
    assert_eq!(board.encode().unwrap_err(), DocumentError::View);
    board.view.y = 0.;
    board.nodes[0].text = "x".repeat(MAX_TEXT_BYTES);
    assert!(board.encode().is_ok());
    board.nodes[0].text.push('x');
    assert_eq!(board.encode().unwrap_err(), DocumentError::Content(0));
}

#[test]
fn selection_and_links_require_live_in_range_indices_and_unique_directed_pairs() {
    let mut board = Board::new(0);
    let doc = snapshot(&board);
    for links in [json!([[5, 0]]), json!([[0, 0]]), json!([[0, 1], [0, 1]])] {
        let mut bad = doc.clone();
        bad["links"] = links;
        assert!(matches!(invalid(&bad), DocumentError::Link(_)));
    }
    let mut bad = doc;
    bad["selection"] = json!(5);
    assert_eq!(invalid(&bad), DocumentError::Selection);
    board.links.push((4, usize::MAX));
    assert_eq!(board.encode().unwrap_err(), DocumentError::Link(4));
    board.links.pop();
    board.selection = Some(usize::MAX);
    assert_eq!(board.encode().unwrap_err(), DocumentError::Selection);
    board.selection = Some(1);
    board.nodes[1].hidden = true;
    assert_eq!(snapshot(&board)["selection"], Value::Null);
}

#[test]
fn size_and_counts_are_bounded() {
    assert_eq!(
        Board::decode(&vec![b' '; MAX_DOCUMENT_BYTES + 1]).unwrap_err(),
        DocumentError::TooLarge
    );
    let mut board = Board::new(0);
    board.links.resize(MAX_LINKS + 1, (0, 1));
    assert_eq!(board.encode().unwrap_err(), DocumentError::TooManyLinks);
    board.links.clear();
    board.nodes.resize(MAX_NODES + 1, board.nodes[0].clone());
    assert_eq!(board.encode().unwrap_err(), DocumentError::TooManyNodes);
    let doc = snapshot(&Board::new(0));
    let mut bad = doc.clone();
    bad["links"] = json!(vec![(0, 1); MAX_LINKS + 1]);
    assert!(matches!(invalid(&bad), DocumentError::Malformed { .. }));
    let mut bad = doc.clone();
    bad["nodes"] = Value::Array(vec![doc["nodes"][0].clone(); MAX_NODES + 1]);
    assert!(matches!(invalid(&bad), DocumentError::Malformed { .. }));
}
