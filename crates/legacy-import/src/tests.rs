use super::*;
use serde_json::{Value, json};

// Synthetic fixtures only. This is the public v2 wire format, not a dump
// from an installation or an export produced by the implementation under test.
fn node(id: &str, kind: &str) -> Value {
    json!({
        "id":id, "kind":kind, "definitionVersion":1,
        "position":{"x":-35.5, "y":120.25},
        "data":{"prompt":"", "model":""}
    })
}

fn edge(id: &str, source: &str, target: &str) -> Value {
    json!({
        "id":id, "source":source, "sourceHandle":"out:text",
        "target":target, "targetHandle":"in:text"
    })
}

fn workflow() -> Value {
    let mut note = node("a", "note");
    note["data"]["settings"] = json!({"title":"手记 🌿", "text":"  /imagine 湖面\n第二行  "});
    note["width"] = json!(312);
    note["height"] = json!(160);
    let mut prompt = node("b", "text-generate");
    prompt["position"] = json!({"x":495,"y":-20});
    prompt["data"]["prompt"] = json!("描述水色");
    prompt["data"]["outputText"] = json!("青绿\n湛蓝");
    let mut input = node("c", "prompt");
    input["position"] = json!({"x":30,"y":-150});
    input["data"]["prompt"] = json!("湖面");
    json!({
        "schemaVersion":2, "name":"合成测试",
        "nodes":[note, prompt, input], "edges":[edge("e1", "c", "b")]
    })
}

fn package() -> Value {
    json!({
        "format":"xingmang-canvas-project", "packageVersion":1,
        "createdAt":"2026-01-04T10:00:00.000Z",
        "workflow":workflow(), "assets":[], "provenance":[]
    })
}

fn load(value: &Value) -> Result<Imported, ImportError> {
    import(&serde_json::to_vec(value).unwrap())
}

#[test]
fn desktop_package_preserves_coordinates_text_and_directed_links_after_native_round_trip() {
    let result = load(&package()).unwrap();
    let board = result.board;
    assert_eq!(board.nodes.len(), 3);
    assert_eq!(board.links, vec![(2, 1)]);
    let note = &board.nodes[0];
    assert_eq!(
        (note.x, note.y, note.w, note.h),
        (-35.5, 120.25, 312., 160.)
    );
    assert_eq!(note.name, "手记 🌿");
    assert_eq!(note.text, "  /imagine 湖面\n第二行  ");
    assert_eq!(board.nodes[1].text, "描述水色\n\n【输出文字】\n青绿\n湛蓝");
    assert_eq!((board.nodes[2].w, board.nodes[2].h), (288., 176.));
    assert_eq!(board.nodes[2].text, "湖面");
    assert!(!note.missing_media);
    let copy = Board::decode(&board.encode().unwrap()).unwrap();
    assert_eq!(copy.nodes, board.nodes);
    assert_eq!(copy.links, board.links);
    assert_eq!(copy.selection, board.selection);
    assert!(result.warnings.join("").contains("运行参数"));
}

#[test]
fn local_record_and_lightweight_package_use_the_same_graph_without_paths_or_assets() {
    let plain = load(&workflow()).unwrap();
    let local = json!({
        "version":3, "id":"87654321-1234-7890-a123-123456789012",
        "createdAt":"2026-01-01T00:00:00Z", "updatedAt":"2026-01-01T00:00:00Z",
        "lastOpenedAt":"2026-01-01T00:00:00Z",
        "workspaceDirectory":"C:\\never-follow-this-path", "workflow":workflow()
    });
    let light = json!({
        "format":"xingmang-canvas-project", "packageVersion":1,
        "createdAt":"2026-01-01T00:00:00Z", "workflow":workflow(), "licenses":[]
    });
    for input in [local, light] {
        let imported = load(&input).unwrap();
        assert_eq!(imported.board.nodes, plain.board.nodes);
        assert_eq!(imported.board.links, plain.board.links);
        let serialized = String::from_utf8(imported.board.encode().unwrap()).unwrap();
        assert!(!serialized.contains("never-follow-this-path"));
    }
}

#[test]
fn out_of_order_nested_groups_preserve_world_positions_and_labels() {
    let mut graph = workflow();
    let mut inner = node("inner", "group");
    inner["position"] = json!({"x":30,"y":-5});
    inner["parentId"] = json!("outer");
    let mut outer = node("outer", "group");
    outer["data"]["settings"] = json!({"title":"片头"});
    outer["position"] = json!({"x":-300,"y":400});
    graph["nodes"][0]["parentId"] = json!("inner");
    graph["nodes"][1]["parentId"] = json!("outer");
    graph["nodes"]
        .as_array_mut()
        .unwrap()
        .extend([inner, outer]);
    let result = load(&graph).unwrap();
    let nodes = &result.board.nodes;
    assert_eq!((nodes[0].x, nodes[0].y), (-305.5, 515.25));
    assert_eq!((nodes[1].x, nodes[1].y), (195., 380.));
    assert_eq!(nodes[4].name, "片头");
    assert!(result.warnings.join("").contains("2 个分组"));
}

#[test]
fn unsupported_content_is_reported_and_only_safe_display_fields_are_transferred() {
    let mut file = package();
    file["assets"] = json!([{"bytesBase64":"do-not-copy-asset-content"}]);
    file["workflow"]["sequences"] = json!([{"id":"sequence"}]);
    file["workflow"]["nodes"][0]["kind"] = json!("image-generate");
    file["workflow"]["nodes"][0]["data"]["prompt"] = json!("轻雾");
    file["workflow"]["nodes"][0]["data"]["settings"] =
        json!({"title":"主视觉","privateMetadata":"do-not-copy-metadata"});
    file["workflow"]["nodes"][1]["kind"] = json!("future-tool");
    let result = load(&file).unwrap();
    let warnings = result.warnings.join("\n");
    for warning in ["素材", "时间线", "暂不支持", "运行参数"] {
        assert!(warnings.contains(warning));
    }
    assert_eq!(result.board.nodes[0].kind, Kind::Image);
    assert_eq!(result.board.nodes[0].text, "轻雾");
    assert_eq!(result.board.nodes[1].kind, Kind::Prompt);
    let bytes = result.board.encode().unwrap();
    assert!(Board::decode(&bytes).unwrap().nodes[0].missing_media);
    assert!(!String::from_utf8(bytes).unwrap().contains("do-not-copy"));
    assert!(!warnings.contains("do-not-copy"));
}

#[test]
fn parallel_links_collapse_without_flipping_direction_or_leaving_self_links() {
    let mut graph = workflow();
    let mut parallel = edge("e2", "c", "b");
    parallel["targetHandle"] = json!("reference");
    graph["edges"].as_array_mut().unwrap().extend([
        parallel,
        edge("e3", "b", "c"),
        edge("e4", "c", "c"),
    ]);
    let result = load(&graph).unwrap();
    assert_eq!(result.board.links, vec![(2, 1), (1, 2)]);
    assert!(result.warnings.join("").contains("2 条"));
    result.board.encode().unwrap();
}

#[test]
fn invalid_wrappers_and_workflow_versions_never_fall_back_to_another_format() {
    for bytes in [b"not JSON".as_slice(), b"{", b"[]", b"\xff\xfe", b"{}"] {
        assert!(import(bytes).is_err());
    }
    for (field, value) in [
        ("packageVersion", json!(2)),
        ("format", json!("unrelated")),
        ("version", json!(3)),
        ("assets", json!({})),
        ("workflow", Value::Null),
    ] {
        let mut file = package();
        file[field] = value;
        assert!(load(&file).is_err(), "{field}");
    }
    let mut file = package();
    file["workflow"]["schemaVersion"] = json!(3);
    assert!(load(&file).is_err());
    assert!(import(&Board::blank().encode().unwrap()).is_err());
}

#[test]
fn invalid_geometry_references_and_ambiguous_ids_fail_the_whole_import() {
    for (path, value) in [
        ("/nodes/0/position/x", json!(10_000_001)),
        ("/nodes/0/position/y", json!("unknown")),
        ("/nodes/0/width", json!(-1)),
        ("/nodes/0/id", json!("b")),
        ("/nodes/0/data/prompt", json!("bad\0prompt")),
        ("/edges/0/source", json!("unknown")),
        ("/edges/0/targetHandle", json!("")),
    ] {
        let mut graph = workflow();
        if path == "/nodes/0/id" {
            graph["edges"] = json!([]);
        }
        *graph.pointer_mut(path).unwrap() = value;
        assert!(load(&graph).is_err(), "{path}");
    }
    let mut graph = workflow();
    graph["nodes"][0]["parentId"] = json!("missing");
    assert!(load(&graph).is_err());
    graph["nodes"][0]["parentId"] = json!("b");
    assert!(load(&graph).is_err());
    graph["nodes"][0]["kind"] = json!("group");
    graph["nodes"][1]["kind"] = json!("group");
    graph["nodes"][1]["parentId"] = json!("a");
    assert!(load(&graph).is_err());
}

#[test]
fn bounds_reject_oversized_lists_and_utf8_content_instead_of_truncating_them() {
    let mut graph = workflow();
    graph["nodes"][0]["data"]["settings"]["title"] = json!("长".repeat(342));
    assert!(load(&graph).is_err());
    let mut graph = workflow();
    graph["nodes"][0]["data"]["settings"]["text"] = json!("字".repeat(90_000));
    assert!(load(&graph).is_err());
    let mut graph = workflow();
    graph["nodes"] = json!(vec![0; 5_001]);
    assert!(load(&graph).is_err());
    let mut graph = workflow();
    graph["edges"] = json!(vec![0; 20_001]);
    assert!(load(&graph).is_err());
}

#[test]
fn empty_workflows_do_not_create_example_nodes_or_invalid_selections() {
    let graph = json!({"schemaVersion":2,"name":"空图","nodes":[],"edges":[]});
    let result = load(&graph).unwrap();
    assert!(result.board.nodes.is_empty());
    assert!(result.board.links.is_empty());
    assert_eq!(result.board.selection, None);
    result.board.encode().unwrap();
}
