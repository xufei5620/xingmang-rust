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

fn round_trip(board: &Board, version: u32) -> Board {
    let bytes = board.encode().unwrap();
    let document: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(document["version"], version);
    let copy = Board::decode(&bytes).unwrap();
    assert_eq!(copy.nodes, board.nodes);
    assert_eq!(copy.links, board.links);
    assert_eq!(copy.selection, board.selection);
    copy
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
    round_trip(&board, 1);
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
    assert_eq!((nodes[3].x, nodes[3].y), (-270., 395.));
    assert_eq!(nodes[0].parent_group, Some(4));
    assert_eq!(nodes[1].parent_group, Some(5));
    assert_eq!(nodes[2].parent_group, None);
    assert_eq!(nodes[3].group_id, Some(4));
    assert_eq!(nodes[3].parent_group, Some(5));
    assert_eq!(nodes[4].group_id, Some(5));
    assert_eq!(nodes[4].parent_group, None);
    assert!(nodes[4].y + nodes[4].h <= nodes[3].y);
    assert_eq!(nodes[4].name, "片头");
    assert!(result.warnings.join("").contains("2 个分组"));
    assert!(result.warnings.join("").contains("移动 1 个组标题"));
    round_trip(&result.board, 3);
}

#[test]
fn all_legacy_containers_preserve_own_flags_membership_and_disabled_links() {
    let mut graph = workflow();
    let mut inner = node("inner", "group");
    inner["parentId"] = json!("outer");
    inner["position"] = json!({"x":24,"y":84});
    inner["locked"] = json!(true);
    inner["data"]["settings"] = json!({"title":"  分镜 🌿  "});
    let mut outer = node("outer", "group");
    outer["position"] = json!({"x":-40.5,"y":35.25});
    outer["width"] = json!(1024);
    outer["height"] = json!(768);
    outer["disabled"] = json!(true);
    graph["nodes"][0]["data"]["group"] = json!("outer");
    graph["nodes"][0]["data"]["settings"]["locked"] = json!(true);
    graph["nodes"][0]["data"]["settings"]["disabled"] = json!(true);
    graph["nodes"][0]["futureFlag"] = json!("never-copy-this");
    graph["nodes"][1]["disabled"] = json!(true);
    graph["nodes"][1]["locked"] = json!(true);
    graph["nodes"][2]["position"] = json!({"x":12.25,"y":83.5});
    graph["nodes"][2]["parentId"] = json!("inner");
    graph["nodes"][2]["locked"] = json!(false);
    graph["nodes"][2]["disabled"] = json!(false);
    graph["nodes"]
        .as_array_mut()
        .unwrap()
        .extend([inner, outer]);
    let mut desktop = package();
    desktop["workflow"] = graph.clone();
    let local = json!({
        "version":3, "id":"87654321-1234-7890-a123-123456789012",
        "workflow":graph
    });
    let light = json!({
        "format":"xingmang-canvas-project", "packageVersion":1,
        "createdAt":"2026-01-01T00:00:00Z", "workflow":graph, "licenses":[]
    });
    for input in [graph, desktop, light, local] {
        let result = load(&input).unwrap();
        let copy = round_trip(&result.board, 3);
        let nodes = &copy.nodes;
        assert_eq!(copy.links, [(2, 1)]);
        assert!(nodes[..3].iter().all(|n| n.group_id.is_none()));
        assert_eq!(nodes[0].parent_group, None);
        assert!(!nodes[0].locked && !nodes[0].disabled);
        assert!(nodes[1].locked && nodes[1].disabled);
        assert!(!nodes[2].locked && !nodes[2].disabled);
        assert!(copy.is_locked(2) && copy.is_disabled(2));
        assert_eq!(nodes[2].parent_group, nodes[3].group_id);
        assert_eq!(nodes[3].parent_group, nodes[4].group_id);
        assert!(nodes[3].locked && !nodes[3].disabled);
        assert!(!nodes[4].locked && nodes[4].disabled);
        assert_eq!((nodes[2].x, nodes[2].y), (-4.25, 202.75));
        assert_eq!((nodes[3].x, nodes[3].y), (-16.5, 119.25));
        assert_eq!((nodes[4].x, nodes[4].y), (-40.5, 35.25));
        assert_eq!(nodes[3].name, "  分镜 🌿  ");
        assert_eq!(nodes[4].kind, Kind::Prompt);
        assert_eq!((nodes[4].w, nodes[4].h), (224., 48.));
        let notices = result.warnings.join("");
        assert!(notices.contains("模型调用分组未导入"));
        assert!(!notices.contains("移动"));
        assert!(!notices.contains("锁定状态"));
        assert!(!notices.contains("never-copy-this"));
        let encoded = String::from_utf8(copy.encode().unwrap()).unwrap();
        assert!(!encoded.contains("never-copy-this"));
        assert!(!encoded.contains("outer"));
    }
}

#[test]
fn touching_titles_move_inside_out_without_moving_any_content() {
    let mut graph = workflow();
    let mut outer = node("outer", "group");
    outer["position"] = json!({"x":100,"y":100});
    let mut inner = node("inner", "group");
    inner["position"] = json!({"x":10,"y":28});
    inner["parentId"] = json!("outer");
    let mut child = node("child", "prompt");
    child["parentId"] = json!("inner");
    child["position"] = json!({"x":15,"y":12});
    graph["nodes"] = json!([outer, inner, child]);
    graph["edges"] = json!([]);
    let result = load(&graph).unwrap();
    let copy = round_trip(&result.board, 3);
    let nodes = &copy.nodes;
    assert_eq!(nodes[0].group_id, Some(1));
    assert_eq!(nodes[1].parent_group, Some(1));
    assert_eq!(nodes[2].parent_group, Some(2));
    assert_eq!((nodes[2].x, nodes[2].y), (125., 140.));
    assert!(nodes[0].y + nodes[0].h <= nodes[1].y);
    assert!(nodes[1].y + nodes[1].h <= nodes[2].y);
    assert!(result.warnings.join("").contains("移动 2 个组标题"));
}

#[test]
fn nesting_limit_counts_group_titles_and_accepts_a_leaf_at_the_limit() {
    use xingmang_canvas_core::MAX_GROUP_DEPTH;

    for count in [MAX_GROUP_DEPTH, MAX_GROUP_DEPTH + 1] {
        let mut nodes = Vec::new();
        for i in 0..=count {
            let mut entry = node(&format!("n{i}"), if i == count { "note" } else { "group" });
            entry["position"] = json!({"x":-1,"y":96});
            if i > 0 {
                entry["parentId"] = json!(format!("n{}", i - 1));
            }
            nodes.push(entry);
        }
        for _ in 0..2 {
            let graph = json!({"schemaVersion":2,"name":"嵌套","nodes":nodes,"edges":[]});
            if count == MAX_GROUP_DEPTH {
                let result = load(&graph).unwrap();
                let copy = round_trip(&result.board, 3);
                let leaf = copy.nodes.iter().find(|n| n.group_id.is_none()).unwrap();
                assert_eq!(leaf.y, ((count + 1) * 96) as f64);
                assert!(leaf.parent_group.is_some());
            } else {
                assert!(load(&graph).err().unwrap().to_string().contains("层"));
            }
            nodes.reverse();
        }
    }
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
    assert!(result.board.nodes[1].disabled);
    assert!(result.board.links.is_empty());
    assert!(warnings.contains("未知节点关联的 1 条连线"));
    let bytes = result.board.encode().unwrap();
    assert!(Board::decode(&bytes).unwrap().nodes[0].missing_media);
    assert!(!String::from_utf8(bytes).unwrap().contains("do-not-copy"));
    assert!(!warnings.contains("do-not-copy"));
}

#[test]
fn known_specialized_tools_keep_flags_and_links_even_as_placeholders() {
    let mut graph = workflow();
    let mut source = node("source", "video-input");
    source["locked"] = json!(true);
    let mut target = node("target", "output");
    target["disabled"] = json!(true);
    graph["nodes"] = json!([source, target]);
    graph["edges"] = json!([{
        "id":"e","source":"source","target":"target",
        "sourceHandle":"out:video","targetHandle":"in:video"
    }]);
    let result = load(&graph).unwrap();
    let copy = round_trip(&result.board, 3);
    assert_eq!(copy.links, [(0, 1)]);
    assert!(copy.nodes[0].locked && !copy.nodes[0].disabled);
    assert!(!copy.nodes[1].locked && copy.nodes[1].disabled);
    assert!(result.warnings.join("").contains("文字占位"));
    assert!(!result.warnings.join("").contains("未知类型"));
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

// Construct old wire documents directly. No v2 export or private project is
// involved, and no address in the fixtures needs to be resolved.
fn bare_v1() -> Value {
    json!({
        "schemaVersion":1, "name":"沙洲构图",
        "nodes":[
            {
                "id":"words", "kind":"text", "parentId":"layout",
                "position":{"x":36,"y":94}, "data":{"prompt":"远岸有灯塔"}
            },
            {
                "id":"art", "kind":"image", "parentId":"layout",
                "position":{"x":390,"y":94}, "disabled":true,
                "data":{"settings":{"title":"水彩稿"}}
            },
            {
                "id":"layout", "kind":"group", "locked":true,
                "position":{"x":-21.5,"y":12}, "data":{"settings":{"title":"构图"}}
            }
        ],
        "edges":[edge("draw", "words", "art")]
    })
}

#[test]
fn bare_v1_upgrades_missing_or_obsolete_versions_and_preserves_the_graph() {
    let mut file = bare_v1();
    file["nodes"][0]["definitionVersion"] = json!(0);
    file["nodes"][1]["definitionVersion"] = json!({"obsolete":true});
    let mut bytes = b"\xef\xbb\xbf".to_vec();
    bytes.extend(serde_json::to_vec(&file).unwrap());
    let (graph, images) = format::read(&bytes).unwrap();
    assert!(images.is_empty());
    assert!(graph.nodes.iter().all(|n| n.definition_version == 1));
    let imported = import(&bytes).unwrap();
    let copy = round_trip(&imported.board, 3);
    assert_eq!(copy.links, [(0, 1)]);
    assert_eq!(copy.nodes[0].text, "远岸有灯塔");
    assert_eq!(copy.nodes[0].parent_group, Some(3));
    assert_eq!((copy.nodes[0].x, copy.nodes[0].y), (14.5, 106.));
    assert!(copy.nodes[1].text.is_empty());
    assert_eq!(copy.nodes[1].name, "水彩稿");
    assert!(copy.nodes[1].disabled && copy.nodes[1].missing_media);
    assert_eq!(copy.nodes[2].group_id, Some(3));
    assert!(copy.is_locked(0) && copy.is_locked(1));
    assert!(imported.warnings.join("").contains("第 1 版独立工作流"));
    assert!(!imported.warnings.join("").contains("旧素材结果"));
}

#[test]
fn bare_v1_does_not_retain_locations_runtime_data_or_an_embedded_asset_list() {
    let mut file = bare_v1();
    file["assets"] = json!([asset(IMAGE_A)]);
    file["sequences"] = json!([{"id":"unused-timeline"}]);
    file["mediaGroups"] = json!({"image":"excluded-routing"});
    file["nodes"][0]["data"]["outputText"] = json!("stray-output");
    file["nodes"][1]["data"] = json!({
        "prompt":"细砂", "model":"old-model", "status":"failed",
        "errorMessage":"old-run-details", "costQuota":314159,
        "settings":{"title":"远景","apiKey":"discard-setting","nested":{"secret":"discard-child"}},
        "result":{"kind":"image","remoteUrl":"https://example.invalid/discard-location"}
    });
    let bytes = serde_json::to_vec(&file).unwrap();
    let (graph, images) = format::read(&bytes).unwrap();
    assert!(graph.nodes[1].data.result.is_none());
    assert!(images.is_empty());
    let imported = import(&bytes).unwrap();
    let copy = round_trip(&imported.board, 3);
    assert_eq!(copy.nodes[1].name, "远景");
    assert_eq!(copy.nodes[1].text, "细砂");
    assert!(copy.nodes[1].missing_media && copy.nodes[1].media_id.is_none());
    assert_eq!(copy.pictures().count(), 0);
    let notices = imported.warnings.join("");
    assert!(notices.contains("1 个节点带有旧素材结果"));
    assert!(notices.contains("1 个节点的类型不支持文字输出"));
    assert!(notices.contains("时间线"));
    let encoded = String::from_utf8(copy.encode().unwrap()).unwrap();
    for omitted in [
        "unused-timeline",
        "excluded-routing",
        "stray-output",
        "old-model",
        "old-run-details",
        "314159",
        "discard-",
        "example.invalid",
        IMAGE_A,
        PNG,
    ] {
        assert!(!encoded.contains(omitted) && !notices.contains(omitted));
    }
}

#[test]
fn bare_v1_stable_references_and_jobs_are_only_missing_media_markers() {
    for reference in [
        json!({"kind":"image","assetId":IMAGE_A,"localUrl":"file:///not-a-source"}),
        json!({"kind":"image","localUrl":format!("xingmang-asset://image/{IMAGE_A}")}),
        json!({"kind":"video","taskId":"obsolete-job"}),
    ] {
        let mut file = bare_v1();
        file["nodes"][1]["data"]["result"] = reference;
        file["assets"] = json!([asset(IMAGE_A)]);
        let imported = load(&file).unwrap();
        let copy = round_trip(&imported.board, 3);
        assert_eq!(copy.pictures().count(), 0);
        assert!(copy.nodes[1].missing_media && copy.nodes[1].media_id.is_none());
        let encoded = String::from_utf8(copy.encode().unwrap()).unwrap();
        let notices = imported.warnings.join("");
        for omitted in [IMAGE_A, "xingmang-asset", "not-a-source", "obsolete-job"] {
            assert!(!encoded.contains(omitted) && !notices.contains(omitted));
        }
    }
}

#[test]
fn bare_v1_output_preserves_prose_without_forcing_the_native_group_format() {
    let file = json!({
        "schemaVersion":1, "name":"摘要",
        "nodes":[{
            "id":"words", "kind":"text-generate", "position":{"x":0,"y":0},
            "data":{"prompt":"拟标题","outputText":"日落前的潮汐"}
        }], "edges":[]
    });
    let copy = round_trip(&load(&file).unwrap().board, 1);
    assert_eq!(copy.nodes[0].text, "拟标题\n\n【输出文字】\n日落前的潮汐");
}

#[test]
fn positional_arrays_cannot_masquerade_as_legacy_record_objects() {
    for (field, value) in [
        ("position", json!([36, 94])),
        ("data", json!([])),
        ("data", json!(["unlabelled", "model"])),
    ] {
        let mut file = bare_v1();
        file["nodes"][0][field] = value;
        assert!(load(&file).is_err(), "{field}");
    }
    for (field, value) in [("settings", json!([])), ("result", json!(["image"]))] {
        let mut file = bare_v1();
        file["nodes"][1]["data"][field] = value;
        assert!(load(&file).is_err(), "{field}");
    }
    for mut file in [bare_v1(), workflow()] {
        let edge = &file["edges"][0];
        let row = json!([
            edge["id"],
            edge["source"],
            edge["target"],
            edge["sourceHandle"],
            edge["targetHandle"]
        ]);
        file["edges"][0] = row;
        assert!(load(&file).is_err());
    }
}

#[test]
fn bare_v1_requires_a_valid_graph_and_never_upgrades_wrappers_or_incomplete_v2() {
    for (field, value) in [
        ("version", json!(3)),
        ("packageVersion", json!(1)),
        ("format", json!("xingmang-canvas-project")),
        ("workflow", Value::Null),
        ("workflow", workflow()),
        ("edges", json!({})),
        ("nodes", json!([true])),
        ("name", json!("")),
        ("schemaVersion", json!(0)),
        ("schemaVersion", json!(3)),
    ] {
        let mut file = bare_v1();
        file[field] = value;
        assert!(load(&file).is_err(), "{field}");
    }
    for (field, value) in [
        ("prompt", Value::Null),
        ("model", json!(false)),
        ("prompt", json!("\0")),
        ("result", Value::Null),
        ("result", json!({"kind":"document"})),
        ("result", json!({"kind":"image","taskId":"! ".repeat(257)})),
    ] {
        let mut file = bare_v1();
        file["nodes"][1]["data"][field] = value;
        assert!(load(&file).is_err(), "{field}");
    }
    for field in ["width", "height"] {
        let mut file = bare_v1();
        file["nodes"][0][field] = json!(12);
        assert!(load(&file).is_err());
    }
    let mut old = workflow();
    old["schemaVersion"] = json!(1);
    let mut wrapped = package();
    wrapped["workflow"] = old.clone();
    assert!(load(&wrapped).is_err());
    let local = json!({
        "id":"87654321-1234-7890-a123-123456789012", "version":3, "workflow":old
    });
    assert!(load(&local).is_err());
    for field in ["definitionVersion", "prompt", "model"] {
        let mut file = workflow();
        let entry = &mut file["nodes"][0];
        let owner = if field == "definitionVersion" {
            entry
        } else {
            &mut entry["data"]
        };
        owner.as_object_mut().unwrap().remove(field);
        assert!(load(&file).is_err(), "{field}");
        file["schemaVersion"] = json!(1);
        assert!(load(&file).is_ok(), "{field}");
    }
    let mut file = workflow();
    file["nodes"][0]["definitionVersion"] = json!("1");
    assert!(load(&file).is_err());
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
    assert!(load(&graph).err().unwrap().to_string().contains("循环"));
}

#[test]
fn malformed_membership_flags_and_invalid_group_payloads_cannot_produce_a_copy() {
    for field in ["locked", "disabled"] {
        for bad in [Value::Null, json!(1), json!("true"), json!({}), json!([])] {
            let mut graph = workflow();
            graph["nodes"][0][field] = bad;
            assert!(load(&graph).is_err(), "{field}");
        }
    }
    for bad in [
        Value::Null,
        json!(true),
        json!(""),
        json!("a"),
        json!("bad\0id"),
    ] {
        let mut graph = workflow();
        graph["nodes"][0]["kind"] = json!("group");
        graph["nodes"][0]["parentId"] = bad;
        assert!(load(&graph).is_err());
    }
    for field in ["title", "width", "height", "definitionVersion", "group"] {
        let mut graph = workflow();
        let item = &mut graph["nodes"][0];
        item["kind"] = json!("group");
        match field {
            "title" => item["data"]["settings"]["title"] = Value::Null,
            "group" => item["data"]["group"] = json!(true),
            "definitionVersion" => item[field] = json!(10001),
            _ => item[field] = Value::Null,
        }
        assert!(load(&graph).is_err(), "{field}");
    }
    for endpoint in ["source", "target"] {
        let mut graph = workflow();
        graph["nodes"][0]["kind"] = json!("group");
        graph["edges"][0][endpoint] = json!("a");
        assert!(load(&graph).err().unwrap().to_string().contains("端口"));
    }
    let mut graph = workflow();
    graph["nodes"][0] = with_image("a", "group", IMAGE_A);
    assert!(load(&graph).err().unwrap().to_string().contains("素材"));
    graph["nodes"][0] = node("a", "group");
    graph["nodes"][0]["data"]["candidateAssetIds"] = json!([IMAGE_A]);
    assert!(load(&graph).err().unwrap().to_string().contains("候选"));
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

// A 1 x 1 opaque black PNG. The legacy random ID and the native content
// digest intentionally differ; neither is an external lookup key.
const IMAGE_A: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const IMAGE_B: &str = "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
const DIGEST: &str = "431ced6916a2a21a156e38701afe55bbd7f88969fbbfc56d7fe099d47f265460";

fn asset(id: &str) -> Value {
    json!({"assetId":id,"mimeType":"image/png","bytesBase64":PNG,"sha256":DIGEST})
}

fn with_image(id: &str, kind: &str, asset_id: &str) -> Value {
    let mut value = node(id, kind);
    value["data"]["prompt"] = json!("保留文字");
    value["data"]["result"] = json!({
        "kind":"image", "assetId":asset_id, "mimeType":"image/png",
        "localUrl":format!("xingmang-asset://image/{asset_id}"), "width":1, "height":1
    });
    value
}

fn illustrated() -> Value {
    let mut file = package();
    file["assets"] = json!([asset(IMAGE_A)]);
    file["workflow"]["nodes"] = json!([
        with_image("in", "image-input", IMAGE_A),
        with_image("out", "output", IMAGE_A)
    ]);
    file["workflow"]["edges"] = json!([{
        "id":"link","source":"in","sourceHandle":"out:image","target":"out","targetHandle":"in:image"
    }]);
    file
}

#[test]
fn shared_original_survives_native_save_and_reload_without_legacy_locations() {
    let imported = load(&illustrated()).unwrap();
    assert!(!imported.warnings.join("").contains("缺少"));
    assert_eq!(imported.board.pictures().count(), 1);
    let bytes = imported.board.encode().unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(!text.contains("xingmang-asset:"));
    assert!(!text.contains(IMAGE_A));
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["version"],
        2
    );
    let copy = Board::decode(&bytes).unwrap();
    assert_eq!(copy.links, [(0, 1)]);
    assert_eq!(copy.nodes[0].kind, Kind::Image);
    assert_eq!(copy.nodes[1].kind, Kind::Preview);
    for item in &copy.nodes {
        assert_eq!(item.text, "保留文字");
        assert_eq!(item.media_id.as_deref(), Some(DIGEST));
        assert!(!item.missing_media);
    }
    assert_eq!(copy.pictures().count(), 1);
    assert_eq!(copy.picture(DIGEST).unwrap().encoded(), PNG);
}

#[test]
fn locked_and_disabled_group_members_recover_shared_images_before_native_save() {
    let mut file = illustrated();
    let nodes = file["workflow"]["nodes"].as_array_mut().unwrap();
    for item in &mut *nodes {
        item["parentId"] = json!("photos");
    }
    nodes[0]["locked"] = json!(true);
    nodes[1]["disabled"] = json!(true);
    nodes[1]["position"] = json!({"x":300,"y":120.25});
    let mut header = node("photos", "group");
    header["position"] = json!({"x":-125,"y":-90});
    header["locked"] = json!(true);
    header["disabled"] = json!(true);
    nodes.push(header);
    let result = load(&file).unwrap();
    let copy = round_trip(&result.board, 3);
    assert_eq!(copy.links, [(0, 1)]);
    assert_eq!(copy.pictures().count(), 1);
    assert_eq!(copy.picture(DIGEST).unwrap().encoded(), PNG);
    assert_eq!((copy.nodes[0].x, copy.nodes[0].y), (-160.5, 30.25));
    assert_eq!((copy.nodes[1].x, copy.nodes[1].y), (175., 30.25));
    assert!(copy.nodes[0].locked && !copy.nodes[0].disabled);
    assert!(!copy.nodes[1].locked && copy.nodes[1].disabled);
    assert!(copy.nodes[2].locked && copy.nodes[2].disabled);
    assert_eq!(copy.nodes[2].group_id, Some(3));
    for i in 0..2 {
        let item = &copy.nodes[i];
        assert_eq!(item.parent_group, Some(3));
        assert!(copy.is_locked(i) && copy.is_disabled(i));
        assert_eq!(item.media_id.as_deref(), Some(DIGEST));
        assert!(!item.missing_media);
    }
    assert!(!result.warnings.join("").contains("缺少"));

    file["assets"] = json!([]);
    let partial = load(&file).unwrap();
    let missing = round_trip(&partial.board, 3);
    assert!(missing.nodes[0].locked && missing.nodes[0].missing_media);
    assert!(missing.nodes[1].disabled && missing.nodes[1].missing_media);
    assert_eq!(missing.nodes[0].parent_group, Some(3));
    assert_eq!(missing.links, [(0, 1)]);
    assert!(partial.warnings.join("").contains("2 个节点缺少"));
}

#[test]
fn two_ids_can_share_bytes_but_a_forged_digest_does_not_reuse_a_valid_picture() {
    let mut file = illustrated();
    file["workflow"]["nodes"][1] = with_image("out", "output", IMAGE_B);
    file["assets"] = json!([asset(IMAGE_A), asset(IMAGE_B)]);
    let board = load(&file).unwrap().board;
    assert_eq!(board.pictures().count(), 1);
    assert!(
        board
            .nodes
            .iter()
            .all(|node| node.media_id.as_deref() == Some(DIGEST))
    );

    file["assets"][1]["bytesBase64"] = json!("AAAA");
    let imported = load(&file).unwrap();
    assert_eq!(imported.board.nodes[0].media_id.as_deref(), Some(DIGEST));
    assert!(imported.board.nodes[1].media_id.is_none());
    assert!(imported.board.nodes[1].missing_media);
    assert!(imported.warnings.join("").contains("校验失败"));
    assert!(
        Board::decode(&imported.board.encode().unwrap())
            .unwrap()
            .nodes[1]
            .missing_media
    );
}

#[test]
fn duplicated_ids_disable_every_reference_even_if_only_one_record_is_readable() {
    for duplicate in [asset(IMAGE_A), json!({"assetId":IMAGE_A})] {
        let mut file = illustrated();
        file["assets"] = json!([asset(IMAGE_A), duplicate]);
        let imported = load(&file).unwrap();
        assert_eq!(imported.board.pictures().count(), 0);
        assert!(
            imported
                .board
                .nodes
                .iter()
                .all(|n| n.missing_media && n.media_id.is_none())
        );
        assert!(imported.warnings.join("").contains("重复"));
    }
}

#[test]
fn mismatched_media_and_nonlocal_references_cannot_fill_a_missing_node() {
    for (path, value) in [
        ("/assets/0/sha256", json!("0".repeat(64))),
        ("/assets/0/bytesBase64", json!("broken")),
        ("/assets/0/mimeType", json!("image/jpeg")),
        ("/assets/0/assetId", json!("bad-id")),
        ("/workflow/nodes/0/data/result/kind", json!("video")),
        (
            "/workflow/nodes/0/data/result/mimeType",
            json!("image/webp"),
        ),
        (
            "/workflow/nodes/0/data/result/localUrl",
            json!("file:///never-read-this"),
        ),
        (
            "/workflow/nodes/0/data/result/localUrl",
            json!(format!("xingmang-asset://image/{IMAGE_B}")),
        ),
    ] {
        let mut file = illustrated();
        *file.pointer_mut(path).unwrap() = value;
        let imported = load(&file).unwrap();
        let item = &imported.board.nodes[0];
        assert!(item.media_id.is_none() && item.missing_media, "{path}");
        assert_eq!(item.text, "保留文字");
        let warnings = imported.warnings.join("");
        assert!(warnings.contains("缺少"), "{path}");
        assert!(!warnings.contains("never-read-this"));
        assert!(!warnings.contains(IMAGE_A));
        assert!(!warnings.contains(DIGEST));
    }
}

#[test]
fn candidate_only_or_unreferenced_assets_are_never_substituted_for_a_missing_result() {
    let mut file = illustrated();
    file["assets"] = json!([asset(IMAGE_B)]);
    file["workflow"]["nodes"][0]["data"]["candidateAssetIds"] = json!([IMAGE_B]);
    file["workflow"]["nodes"][1]["data"]["settings"] = json!({"adoptedAssetId":IMAGE_B});
    let imported = load(&file).unwrap();
    assert_eq!(imported.board.pictures().count(), 0);
    assert!(imported.board.nodes.iter().all(|node| node.missing_media));
    let warnings = imported.warnings.join("");
    assert!(warnings.contains("候选图"));
    assert!(warnings.contains("2 个节点缺少"));
    file["assets"] = json!(vec![asset(IMAGE_A); 65]);
    assert!(load(&file).is_err());
}

#[test]
fn only_desktop_packages_can_bind_originals_and_partial_loss_is_reported() {
    let mut file = illustrated();
    file["workflow"]["nodes"][0] = with_image("in", "image-crop", IMAGE_A);
    file["workflow"]["nodes"][0]["data"]["candidateAssetIds"] = json!([IMAGE_A, IMAGE_B]);
    file["assets"] = json!([asset(IMAGE_A), asset(IMAGE_B)]);
    let imported = load(&file).unwrap();
    assert_eq!(imported.board.nodes[0].media_id.as_deref(), Some(DIGEST));
    let warnings = imported.warnings.join("");
    assert!(warnings.contains("候选图"));
    assert!(warnings.contains("编辑步骤"));
    assert!(!warnings.contains("缺少"));

    let mut plain = file["workflow"].clone();
    plain["assets"] = file["assets"].clone();
    let imported = load(&plain).unwrap();
    assert_eq!(imported.board.pictures().count(), 0);
    assert!(imported.board.nodes.iter().all(|node| node.missing_media));
}
