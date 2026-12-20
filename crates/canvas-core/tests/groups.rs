use serde_json::{Value, json};
use xingmang_canvas_core::{
    Arrangement, Board, DocumentError, Kind, LayoutMode, MAX_GROUP_DEPTH, MAX_NODES, MAX_TEXT_BYTES,
};

fn doc(b: &Board) -> Value {
    serde_json::from_slice(&b.encode().unwrap()).unwrap()
}

fn decode(value: &Value) -> Result<Board, DocumentError> {
    Board::decode(&serde_json::to_vec(value).unwrap())
}

fn title(b: &Board, index: usize) -> u32 {
    b.nodes[index].group_id.unwrap()
}

fn nested() -> (Board, usize, usize) {
    let mut b = Board::new(0);
    let outer = b.try_group(&[0, 1, 2]).unwrap();
    let inner = b.try_group(&[0, 2]).unwrap();
    (b, outer, inner)
}

#[test]
fn nested_titles_reserve_space_without_displacing_members_and_undo_per_edit() {
    let mut b = Board::new(0);
    let old = b.encode().unwrap();
    let positions: Vec<_> = b.nodes.iter().map(|n| (n.x, n.y)).collect();
    let outer = b.try_group(&[0, 1, 2, 2]).unwrap();
    let first = b.encode().unwrap();
    assert_eq!(b.selection, Some(outer));
    assert_eq!(b.nodes[outer].kind, Kind::Prompt);
    assert_eq!(b.nodes[outer].h, 48.);
    assert_eq!(doc(&b)["version"], 3);
    let inner = b.try_group(&[0, 2]).unwrap();
    assert!(b.nodes[outer].y + b.nodes[outer].h < b.nodes[inner].y);
    assert!(b.nodes[inner].y + b.nodes[inner].h < b.nodes[0].y);
    assert_eq!(b.nodes[inner].parent_group, Some(title(&b, outer)));
    assert_eq!(b.nodes[0].parent_group, Some(title(&b, inner)));
    assert_eq!(b.nodes[1].parent_group, Some(title(&b, outer)));
    assert_ne!(title(&b, outer), title(&b, inner));
    assert_eq!(b.group_members(outer), [0, 1, 2, outer, inner]);
    assert_eq!(b.group_members(inner), [0, 2, inner]);
    assert_eq!(b.group_members(0), [0]);
    assert!(b.group_members(usize::MAX).is_empty());
    assert_eq!(
        b.expand_groups(&[inner, 0, outer, inner, usize::MAX]),
        [inner, 0, outer, 1, 2]
    );
    for (i, pos) in positions.into_iter().enumerate() {
        assert_eq!((b.nodes[i].x, b.nodes[i].y), pos);
    }
    let second = b.encode().unwrap();
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), first);
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), old);
    assert!(!b.can_undo());
    assert!(b.history(true) && b.history(true));
    assert_eq!(b.encode().unwrap(), second);
    assert!(b.try_update_selected(|n| n.name = "内层".into()).unwrap());
    let renamed = b.encode().unwrap();
    assert_eq!(b.try_ungroup(outer).unwrap(), [1, inner]);
    assert!(b.nodes[inner].parent_group.is_none());
    assert_eq!(b.nodes[inner].name, "内层");
    assert_eq!(b.nodes[0].parent_group, b.nodes[inner].group_id);
    assert!(b.group_members(outer).is_empty());
    let compacted = b.snapshot();
    assert_eq!(compacted.encode().unwrap(), b.encode().unwrap());
    assert_eq!(compacted.nodes.len(), 6);
    assert_eq!(compacted.nodes[0].parent_group, compacted.nodes[5].group_id);
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), renamed);
    assert_eq!(b.try_ungroup(inner).unwrap(), [0, 2]);
    assert_eq!(b.nodes[0].parent_group, b.nodes[outer].group_id);
    b.try_ungroup(outer).unwrap();
    assert_eq!(doc(&b)["version"], 1);
}

#[test]
fn inherited_and_explicit_flags_are_independent_and_protect_every_edit_path() {
    let (mut b, outer, inner) = nested();
    b.selection = Some(0);
    assert!(b.try_set_disabled(&[inner], true).unwrap());
    assert!(b.is_disabled(0) && b.is_disabled(2) && !b.is_disabled(1));
    assert!(!b.nodes[0].disabled);
    assert!(
        b.try_update_selected(|n| n.text = "禁用仍可编辑".into())
            .unwrap()
    );
    assert_eq!(b.try_link(0, 3), Ok(Some(true)));
    assert!(b.try_set_locked(&[0], true).unwrap());
    assert!(b.try_set_locked(&[outer], true).unwrap());
    assert_eq!(b.inherited_flags()[0], (true, true));
    assert_eq!(b.inherited_flags()[1], (true, false));
    assert_eq!(b.inherited_flags()[inner], (true, true));
    assert!(!b.is_locked(3));
    let saved = b.encode().unwrap();
    let reloaded = Board::decode(&saved).unwrap();
    assert_eq!(reloaded.inherited_flags(), b.inherited_flags());
    assert_eq!(reloaded.links, b.links);
    assert_eq!(reloaded.encode().unwrap(), saved);
    let revision = (b.revision, b.content_id(), b.selection);
    assert!(b.try_set_disabled(&[4, 0], true).is_err());
    assert!(b.try_set_locked(&[0], false).is_err());
    assert!(b.try_update_selected(|n| n.locked = false).is_err());
    assert!(b.try_update_selected(|n| n.hidden = true).is_err());
    assert!(b.try_link(0, 3).is_err());
    assert!(b.try_link(4, 1).is_err());
    assert!(b.try_insert(Kind::Prompt, true).is_err());
    assert!(b.try_duplicate_with_inputs(&[3], 2., 2.).is_err());
    assert!(b.try_group(&[0, 2]).is_err());
    assert!(b.try_ungroup(inner).is_err());
    assert!(b.try_translate(&[outer, 3], 3., 4.).is_err());
    assert!(b.try_remove_set(&[3]).is_err()); // locked source outside selection
    assert!(b.try_remove_set(&[0]).is_err());
    let old = b.nodes[0].clone();
    b.preview_move(0, 777., 888.);
    assert_eq!(b.nodes[0], old);
    assert!(b.try_finish_drag(0, old).is_err());
    assert_eq!(b.encode().unwrap(), saved);
    assert_eq!((b.revision, b.content_id(), b.selection), revision);
    assert!(b.try_set_locked(&[outer], false).unwrap());
    assert!(b.is_locked(0) && !b.is_locked(1));
    assert!(b.try_translate(&[outer], 5., 6.).is_err());
    assert!(b.try_remove_set(&[outer]).is_err());
    assert!(b.try_ungroup(outer).is_err());
    let title = b.nodes[inner].clone();
    b.preview_move(inner, 700., -50.);
    assert_eq!(b.nodes[inner], title);
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), saved);
    assert!(b.history(true));
    assert!(b.try_set_locked(&[0], false).unwrap());
    assert!(b.try_set_disabled(&[inner], false).unwrap());
    assert!(!b.is_disabled(0));
}

#[test]
fn invalid_graphs_and_version_smuggling_fail_before_the_board_is_published() {
    let (mut b, outer, inner) = nested();
    let original = doc(&b);
    let mut cases = vec![
        (inner, "group_id", json!(0)),
        (inner, "group_id", json!(title(&b, outer))),
        (outer, "parent_group", json!(title(&b, outer))),
        (outer, "parent_group", json!(title(&b, inner))),
        (inner, "parent_group", json!(999)),
        (0, "parent_group", json!(0)),
        (outer, "kind", json!("palette")),
        (outer, "missing_media", json!(true)),
    ];
    for (slot, key, value) in cases.drain(..) {
        let mut bad = original.clone();
        bad["nodes"][slot][key] = value;
        assert!(decode(&bad).is_err(), "slot {slot} {key}");
    }
    let mut bad = original.clone();
    bad["links"] = json!([[outer, 3]]);
    assert!(matches!(decode(&bad), Err(DocumentError::Link(_))));
    assert!(b.try_link(outer, 3).is_err());
    assert!(b.try_link(2, inner).is_err());
    assert!(b.try_update_selected(|n| n.kind = Kind::Image).is_err());
    assert!(b.try_update_selected(|n| n.parent_group = None).is_err());
    assert!(b.try_update_selected(|n| n.group_id = None).is_err());
    assert!(b.try_update_selected(|n| n.locked = true).is_err());
    assert!(b.try_update_selected(|n| n.disabled = true).is_err());
    assert_eq!(doc(&b), original);
    b.nodes[inner].parent_group = Some(999);
    assert!(b.encode().is_err() && b.snapshot().encode().is_err());
    assert!(b.try_group(&[0, 2]).is_err());
    let flat = doc(&Board::new(0));
    for version in [1, 2] {
        for (key, value) in [
            ("locked", json!(false)),
            ("disabled", json!(true)),
            ("group_id", Value::Null),
            ("parent_group", Value::Null),
        ] {
            let mut bad = flat.clone();
            bad["version"] = json!(version);
            bad["nodes"][0][key] = value;
            assert_eq!(decode(&bad).unwrap_err(), DocumentError::GroupVersion);
        }
    }
    let mut modern = flat.clone();
    modern["version"] = json!(3);
    modern["nodes"][0]["locked"] = json!(false);
    modern["nodes"][0]["parent_group"] = Value::Null;
    assert_eq!(doc(&decode(&modern).unwrap()), flat);
}

#[test]
fn depth_and_cross_parent_failures_are_atomic_and_preserve_redo() {
    let mut b = Board::new(0);
    let mut root = 0;
    for _ in 0..MAX_GROUP_DEPTH {
        root = b.try_group(&[root]).unwrap();
    }
    let bytes = b.encode().unwrap();
    let restored = Board::decode(&bytes).unwrap();
    assert_eq!(restored.group_members(root).len(), MAX_GROUP_DEPTH + 1);
    assert_eq!(restored.nodes[0].x, 0.);
    b.try_set_disabled(&[root], true).unwrap();
    assert!(b.history(false));
    let before = (b.revision, b.content_id(), b.nodes.len(), b.selection);
    assert_eq!(b.try_group(&[root]), Err(DocumentError::GroupDepth));
    assert_eq!(b.try_group(&[0]), Err(DocumentError::GroupDepth));
    assert_eq!(b.try_group(&[0, 1]), Err(DocumentError::GroupSelection));
    assert_eq!(
        (b.revision, b.content_id(), b.nodes.len(), b.selection),
        before
    );
    assert_eq!(b.encode().unwrap(), bytes);
    assert!(b.can_redo());
    let mut too_deep = doc(&b);
    too_deep["nodes"][0]["group_id"] = json!(u32::MAX);
    too_deep["links"] = json!([]);
    assert_eq!(decode(&too_deep).unwrap_err(), DocumentError::GroupDepth);
    assert!(b.history(true));
    assert!(b.is_disabled(0));
}

#[test]
fn nested_translation_single_drag_deletion_and_duplication_are_indivisible() {
    let (mut b, outer, inner) = nested();
    b.selection = Some(outer);
    let before = b.encode().unwrap();
    let children = b.group_members(outer);
    let positions = b.nodes.clone();
    assert!(b.try_translate(&[inner, outer, 2], 35.25, -89.5).unwrap());
    for (i, old) in positions.iter().enumerate() {
        if children.contains(&i) {
            assert_eq!((b.nodes[i].x, b.nodes[i].y), (old.x + 35.25, old.y - 89.5));
        } else {
            assert_eq!(&b.nodes[i], old);
        }
    }
    let moved = b.encode().unwrap();
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), before);
    let old = b.nodes[outer].clone();
    b.preview_move(outer, old.x + 35.25, old.y - 89.5);
    b.try_finish_drag(outer, old).unwrap();
    assert_eq!(b.encode().unwrap(), moved);
    assert!(b.history(false));
    assert!(
        b.try_update_selected(|n| {
            n.x += 35.25;
            n.y -= 89.5
        })
        .unwrap()
    );
    assert_eq!(b.encode().unwrap(), moved);
    assert!(b.history(false));
    assert!(b.try_update_selected(|n| n.hidden = true).unwrap());
    assert_eq!(b.counts(), (2, 0));
    assert_eq!(doc(&b)["version"], 1);
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), before);
    b.try_insert(Kind::Prompt, true).unwrap();
    let copy = b.selection.unwrap();
    assert_eq!(b.group_members(copy).len(), children.len());
    assert_ne!(title(&b, outer), title(&b, copy));
    assert_eq!(b.counts(), (12, 6));
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), before);
    let both = b.try_group(&[0, outer, inner, 3]).unwrap();
    assert_eq!(b.nodes[inner].parent_group, b.nodes[outer].group_id);
    assert_eq!(b.nodes[outer].parent_group, b.nodes[both].group_id);
    assert_eq!(b.nodes[3].parent_group, b.nodes[both].group_id);
    assert_eq!(b.group_members(both).len(), 7);
}

#[test]
fn clipboard_remaps_every_group_once_and_cannot_bind_a_foreign_parent() {
    let (mut source, outer, inner) = nested();
    // Imported IDs may be sparse and as large as u32::MAX.
    let old = title(&source, outer);
    source.nodes[outer].group_id = Some(u32::MAX);
    for n in &mut source.nodes {
        if n.parent_group == Some(old) {
            n.parent_group = Some(u32::MAX);
        }
    }
    source.selection = Some(inner);
    source.try_set_disabled(&[outer], true).unwrap();
    source.try_set_locked(&[2], true).unwrap();
    let frag = source.copy_set(&[outer, 0, inner, 0]).unwrap();
    let only_inner = source.copy_set(&[inner]).unwrap();
    let detached = source.copy_set(&[2]).unwrap();
    let mut target = Board::new(0);
    target.try_remove_set(&[4]).unwrap();
    let occupied = target.try_group(&[0, 1]).unwrap();
    let occupied2 = target.try_group(&[2, 3]).unwrap();
    let initial = target.encode().unwrap();
    let ids = target.try_paste(&frag, 20., 40.).unwrap();
    assert_eq!(ids.len(), 5);
    let (top, a, sub, b, c) = (ids[0], ids[1], ids[2], ids[3], ids[4]);
    assert_eq!(target.selection, Some(sub));
    assert_ne!(title(&target, top), title(&target, occupied));
    assert_ne!(title(&target, sub), title(&target, occupied2));
    assert_eq!(target.nodes[sub].parent_group, target.nodes[top].group_id);
    assert_eq!(target.nodes[b].parent_group, target.nodes[top].group_id);
    assert_eq!(target.nodes[a].parent_group, target.nodes[sub].group_id);
    assert_eq!(target.nodes[c].parent_group, target.nodes[sub].group_id);
    assert!(target.nodes[c].locked && target.nodes[top].disabled);
    assert_eq!(target.nodes[a].x, source.nodes[0].x + 20.);
    assert_eq!(target.nodes[c].y, source.nodes[2].y + 40.);
    assert!(target.links.ends_with(&[(a, c), (b, c)]));
    let saved = target.encode().unwrap();
    assert!(target.history(false));
    assert_eq!(target.encode().unwrap(), initial);
    assert!(target.history(true));
    assert_eq!(target.encode().unwrap(), saved);
    let second = target.try_paste(&frag, -12., 0.).unwrap();
    assert_ne!(target.nodes[second[0]].group_id, target.nodes[top].group_id);
    let partial = target.try_paste(&only_inner, 0., 0.).unwrap();
    assert!(target.nodes[partial[0]].parent_group.is_none());
    assert!(target.nodes[partial[0]].disabled);
    let single = target.try_paste(&detached, 1., 1.).unwrap()[0];
    assert!(target.nodes[single].parent_group.is_none());
    assert!(target.is_locked(single) && target.is_disabled(single));
    let read = Board::decode(&target.encode().unwrap()).unwrap();
    assert_eq!(read.counts(), target.counts());
    let copies = source.try_duplicate_with_inputs(&[inner], 8., 20.).unwrap();
    assert_eq!(
        source.nodes[copies[0]].parent_group,
        source.nodes[outer].group_id
    );
    assert!(source.nodes[copies[2]].locked);
    assert!(
        source
            .links
            .ends_with(&[(copies[1], copies[2]), (1, copies[2])])
    );
}

#[test]
fn group_metadata_does_not_copy_prompts_and_oversize_edits_leave_no_slot() {
    let mut b = Board::new(0);
    b.nodes[0].text = "x".repeat(MAX_TEXT_BYTES);
    b.nodes.resize(38, b.nodes[0].clone());
    let address = b.nodes[0].text.as_ptr();
    let ids: Vec<_> = (0..b.nodes.len()).collect();
    let group = b.try_group(&ids).unwrap();
    b.try_set_disabled(&ids, true).unwrap();
    assert_eq!(b.nodes[0].text.as_ptr(), address);
    assert!(b.history(false));
    let original = b.content_id();
    assert_eq!(b.try_remove_set(&[group]), Err(DocumentError::HistoryBytes));
    assert_eq!(
        b.try_duplicate_set(&[group]),
        Err(DocumentError::HistoryBytes)
    );
    assert_eq!(b.content_id(), original);
    assert!(b.can_redo());
    assert_eq!(b.nodes[0].text.as_ptr(), address);
    let mut capacity = Board::new(0);
    capacity.nodes.resize(MAX_NODES, capacity.nodes[0].clone());
    assert_eq!(
        capacity.try_group(&[0, 1]),
        Err(DocumentError::TooManyNodes)
    );
    assert_eq!(capacity.nodes.len(), MAX_NODES);
    let mut edge = Board::new(0);
    edge.nodes[1].y = -1e12;
    assert!(matches!(
        edge.try_group(&[0, 1]),
        Err(DocumentError::Geometry(_))
    ));
    assert_eq!(edge.nodes.len(), 5);
    assert!(!edge.can_undo());
}

#[test]
fn layout_keeps_locked_nodes_fixed_and_does_not_separate_a_group() {
    let (mut b, outer, inner) = nested();
    b.try_set_locked(&[inner], true).unwrap();
    let before = b.encode().unwrap();
    let old = b.nodes.clone();
    for mode in [
        LayoutMode::Smart,
        LayoutMode::Horizontal,
        LayoutMode::Vertical,
    ] {
        if b.try_layout(&[], mode).unwrap() {
            for i in b.group_members(outer) {
                assert_eq!(b.nodes[i], old[i]);
            }
            assert!(b.history(false));
        }
    }
    assert_eq!(
        b.try_layout(&[outer], LayoutMode::Smart),
        Err(DocumentError::GroupLayout)
    );
    assert!(b.try_arrange(&[outer, 3], Arrangement::Left).unwrap());
    assert_eq!(b.nodes[3].x, frame(&b, outer)[0]);
    for i in b.group_members(outer) {
        assert_eq!(b.nodes[i], old[i]);
    }
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), before);
    let fixed = b.nodes[2].clone();
    assert!(b.try_arrange(&[2, 3, 4], Arrangement::Left).unwrap());
    assert_eq!(b.nodes[2], fixed);
    assert!(b.history(false));
    b.try_layout(&[2, 3, 4], LayoutMode::Vertical).unwrap();
    assert_eq!(b.nodes[2], fixed);
}

fn frame(b: &Board, root: usize) -> [f64; 4] {
    let mut union = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for id in b.group_members(root) {
        let n = &b.nodes[id];
        let mut depth = usize::from(n.group_id.is_some());
        let mut p = n.parent_group;
        if id != root {
            while let Some(parent) = p {
                depth += 1;
                if parent == title(b, root) {
                    break;
                }
                p = b
                    .visible_nodes()
                    .find(|(_, n)| n.group_id == Some(parent))
                    .unwrap()
                    .1
                    .parent_group;
            }
        }
        let pad = depth as f64 * xingmang_canvas_core::GROUP_PADDING;
        union[0] = union[0].min(n.x - pad);
        union[1] = union[1].min(n.y - pad);
        union[2] = union[2].max(n.x + n.w + pad);
        union[3] = union[3].max(n.y + n.h + pad);
    }
    union
}

#[test]
fn rigid_groups_use_nested_frames_and_collapsed_dependencies_in_every_layout() {
    let (mut b, outer, inner) = nested();
    b.try_translate(&[outer], 1400., 640.).unwrap();
    let before = b.encode().unwrap();
    let members = b.group_members(outer);
    let positions = b.nodes.clone();
    for mode in [
        LayoutMode::Horizontal,
        LayoutMode::Vertical,
        LayoutMode::Smart,
    ] {
        assert!(b.try_layout(&[], mode).unwrap());
        let (dx, dy) = (
            b.nodes[outer].x - positions[outer].x,
            b.nodes[outer].y - positions[outer].y,
        );
        for &i in &members {
            assert_eq!(
                (b.nodes[i].x - positions[i].x, b.nodes[i].y - positions[i].y),
                (dx, dy)
            );
        }
        let bounds = frame(&b, outer);
        if mode == LayoutMode::Smart {
            assert!(bounds[2] + 100. <= b.nodes[3].x);
            assert_eq!(b.nodes[3].x, b.nodes[4].x);
        }
        if mode == LayoutMode::Horizontal {
            assert_eq!(bounds[1], b.nodes[3].y);
            assert!(b.nodes[4].x + b.nodes[4].w + 80. <= bounds[0]);
        }
        if mode == LayoutMode::Vertical {
            assert_eq!(bounds[0], b.nodes[3].x);
            assert!(b.nodes[4].y + b.nodes[4].h + 80. <= bounds[1]);
        }
        assert!(!b.try_layout(&[], mode).unwrap());
        assert!(b.history(false));
        assert_eq!(b.encode().unwrap(), before);
    }
    assert!(
        b.try_arrange(&[outer, 3, inner, 1], Arrangement::Left)
            .unwrap()
    );
    assert_eq!(frame(&b, outer)[0], b.nodes[3].x);
    assert_eq!(b.nodes[4], positions[4]);
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), before);
}

#[test]
fn distribution_spaces_each_side_of_a_locked_anchor_independently() {
    let mut b = Board::new(0);
    for (n, x) in b.nodes.iter_mut().zip([0., 40., 100., 130., 450.]) {
        n.x = x;
        n.w = 20.;
    }
    b.try_set_locked(&[2], true).unwrap();
    let start = b.encode().unwrap();
    assert!(
        b.try_arrange(&[0, 1, 2, 3, 4], Arrangement::DistributeX)
            .unwrap()
    );
    assert_eq!(
        b.nodes.iter().map(|n| n.x).collect::<Vec<_>>(),
        [0., 50., 100., 275., 450.]
    );
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), start);
}
