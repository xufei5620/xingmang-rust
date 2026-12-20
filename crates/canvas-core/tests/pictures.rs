use serde_json::{Value, json};
use xingmang_canvas_core::{
    Board, DocumentError, Kind, MAX_DOCUMENT_BYTES, MAX_PICTURE_BYTES, MAX_PICTURES,
    MAX_TEXT_BYTES, Node,
};
use xingmang_media::Picture;

// A 1x1 grayscale PNG. Additional test images use a tiny, valid tEXt chunk
// before IDAT so all the files have distinct source bytes but the same pixels.
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0,
    0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5, 1, 1,
    39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn picture(tag: u8) -> Picture {
    if tag == 0 {
        return Picture::decode(PNG.to_vec()).unwrap();
    }
    let chunk = format!("tEXtSample\0{tag}");
    let mut crc = !0u32;
    for byte in chunk.bytes() {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 0 { 0 } else { 0xedb8_8320 };
        }
    }
    let mut bytes = PNG[..33].to_vec();
    bytes.extend_from_slice(&((chunk.len() - 4) as u32).to_be_bytes());
    bytes.extend_from_slice(chunk.as_bytes());
    bytes.extend_from_slice(&(!crc).to_be_bytes());
    bytes.extend_from_slice(&PNG[33..]);
    Picture::decode(bytes).unwrap()
}

fn board() -> Board {
    let mut board = Board::blank();
    let mut node = Node::new(0., 0., 150., 150., "原图", Kind::Image, 0);
    node.missing_media = true;
    board.nodes.push(node);
    board.selection = Some(0);
    board
}

fn doc(board: &Board) -> Value {
    serde_json::from_slice(&board.encode().unwrap()).unwrap()
}

fn failure(value: &Value) -> DocumentError {
    Board::decode(&serde_json::to_vec(value).unwrap()).unwrap_err()
}

#[test]
fn nested_picture_groups_preserve_shared_sources_locks_and_versions() {
    let mut b = board();
    let png = picture(0);
    b.attach_picture(png.clone()).unwrap();
    b.try_duplicate_set(&[0]).unwrap();
    let legacy = doc(&b);
    assert_eq!(legacy["version"], 2);
    let mut wrong = legacy.clone();
    wrong["nodes"][0]["locked"] = json!(false);
    assert_eq!(failure(&wrong), DocumentError::GroupVersion);
    let title = b.try_group(&[0, 1]).unwrap();
    b.try_set_locked(&[title], true).unwrap();
    b.selection = Some(0);
    let bytes = b.encode().unwrap();
    assert_eq!(doc(&b)["version"], 3);
    assert_eq!(doc(&b)["pictures"], legacy["pictures"]);
    let mut broken = doc(&b);
    broken.as_object_mut().unwrap().remove("pictures");
    assert_eq!(failure(&broken), DocumentError::PictureMissing);
    assert_eq!(Board::decode(&bytes).unwrap().encode().unwrap(), bytes);
    assert!(matches!(
        b.attach_picture(picture(3)),
        Err(DocumentError::Locked(0))
    ));
    assert_eq!(b.pictures().count(), 1);
    assert_eq!(b.encode().unwrap(), bytes);
    let fragment = b.copy_set(&[title]).unwrap();
    let mut target = Board::blank();
    let group = target.try_paste(&fragment, 50., 70.).unwrap()[0];
    assert!(target.is_locked(1));
    assert_eq!(target.pictures().count(), 1);
    assert_eq!(target.snapshot().picture(png.id()).unwrap().original(), PNG);
    assert!(target.history(false));
    assert_eq!(target.pictures().count(), 0);
    assert!(target.history(true));
    target.try_set_locked(&[group], false).unwrap();
    target.try_remove_set(&[group]).unwrap();
    assert_eq!(target.pictures().count(), 0);
    assert_eq!(doc(&target)["version"], 1);
    assert!(target.history(false));
    assert_eq!(target.picture(png.id()).unwrap().original(), PNG);
    target.try_ungroup(group).unwrap();
    assert_eq!(doc(&target)["version"], 2);
}

#[test]
fn picture_free_v1_and_embedded_v2_round_trip_without_history_or_path_fields() {
    let mut b = board();
    let old = b.encode().unwrap();
    assert_eq!(doc(&b)["version"], 1);
    assert!(doc(&b).get("pictures").is_none());
    assert!(doc(&b)["nodes"][0].get("media_id").is_none());
    assert_eq!(Board::decode(&old).unwrap().encode().unwrap(), old);
    let png = picture(0);
    assert!(b.attach_picture(png.clone()).unwrap());
    let saved = b.content_id();
    assert!(!b.attach_picture(png.clone()).unwrap());
    assert_eq!(b.content_id(), saved);
    assert!(!b.current().unwrap().missing_media);
    let encoded = b.encode().unwrap();
    let value = doc(&b);
    assert_eq!(value["version"], 2);
    assert_eq!(value["nodes"][0]["media_id"], png.id());
    assert_eq!(value["pictures"].as_array().unwrap().len(), 1);
    assert_eq!(
        value["pictures"][0],
        json!({
            "bytesBase64": png.encoded(),
            "mimeType": "image/png",
            "sha256": png.id()
        })
    );
    let snapshot = b.snapshot();
    let loaded = Board::decode(&encoded).unwrap();
    assert!(!loaded.can_undo());
    assert_eq!(loaded.picture(png.id()).unwrap().original(), PNG);
    assert_eq!(loaded.encode().unwrap(), encoded);
    assert!(b.history(false));
    assert_eq!(b.content_id(), 1);
    assert!(b.current().unwrap().missing_media);
    assert_eq!(b.pictures().count(), 0);
    assert_eq!(b.encode().unwrap(), old);
    assert_eq!(snapshot.encode().unwrap(), encoded);
    assert!(b.history(true));
    assert_eq!(b.content_id(), saved);
    assert_eq!(b.encode().unwrap(), encoded);
}

#[test]
fn registration_is_idempotent_and_unreferenced_sources_never_leave_the_editor() {
    let mut b = board();
    let bytes = b.encode().unwrap();
    let id = b.register_picture(picture(0)).unwrap();
    assert_eq!(b.register_picture(picture(0)).unwrap(), id);
    assert_eq!(b.pictures().count(), 1);
    assert_eq!(b.content_id(), 1);
    assert!(!b.can_undo());
    assert_eq!(b.snapshot().pictures().count(), 0);
    assert_eq!(b.encode().unwrap(), bytes);
    b.nodes[0].media_id = Some(id.clone());
    b.nodes[0].missing_media = false;
    assert_eq!(b.snapshot().picture(&id).unwrap().original(), PNG);
    assert_eq!(doc(&b)["version"], 2);
}

#[test]
fn copies_share_one_source_until_the_last_reference_disappears() {
    let mut b = board();
    let picture = picture(0);
    b.attach_picture(picture.clone()).unwrap();
    b.insert(Kind::Image, true);
    assert_eq!(b.nodes[1].media_id, b.nodes[0].media_id);
    assert_eq!(doc(&b)["pictures"].as_array().unwrap().len(), 1);
    assert_eq!(b.pictures().count(), 1);
    assert!(b.update_selected(|n| n.hidden = true));
    assert_eq!(b.pictures().count(), 1);
    assert_eq!(b.snapshot().picture(picture.id()).unwrap().original(), PNG);
    b.selection = Some(0);
    assert!(b.update_selected(|n| n.hidden = true));
    assert_eq!(b.pictures().count(), 0);
    assert_eq!(doc(&b)["version"], 1);
    assert_eq!(b.snapshot().pictures().count(), 0);
    assert!(b.history(false));
    assert!(b.history(false));
    assert_eq!(b.pictures().count(), 1);
    assert_eq!(b.nodes[1].media_id, b.nodes[0].media_id);
    assert_eq!(b.picture(picture.id()).unwrap().original(), PNG);
}

#[test]
fn rejected_changes_preserve_shared_picture_references_and_redo() {
    let mut b = board();
    b.attach_picture(picture(0)).unwrap();
    b.try_insert(Kind::Image, true).unwrap();
    b.attach_picture(picture(1)).unwrap();
    assert!(b.history(false));
    let saved = b.content_id();
    let bytes = b.encode().unwrap();
    assert_eq!(
        b.try_update_selected(|n| n.kind = Kind::Prompt),
        Err(DocumentError::PictureReference(1))
    );
    assert_eq!(
        b.try_update_selected(|n| n.media_id = Some("a".repeat(64))),
        Err(DocumentError::PictureMissing)
    );
    assert_eq!(b.content_id(), saved);
    assert_eq!(b.encode().unwrap(), bytes);
    assert_eq!(b.pictures().count(), 1);
    assert!(b.history(true));
    assert_eq!(b.pictures().count(), 2);
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), bytes);
}

#[test]
fn shared_images_follow_batch_deletion_and_cross_board_clipboard_history() {
    let mut b = board();
    let a = picture(0);
    let second = picture(1);
    b.attach_picture(a.clone()).unwrap();
    b.try_duplicate_set(&[0]).unwrap();
    b.try_insert(Kind::Preview, false).unwrap();
    b.attach_picture(second.clone()).unwrap();
    b.try_link(0, 1).unwrap();
    b.try_link(1, 2).unwrap();
    let saved = b.encode().unwrap();
    let clipboard = b.copy_set(&[0, 1, 2]).unwrap();
    assert!(b.try_remove_set(&[1, 2]).unwrap());
    assert_eq!(b.pictures().count(), 1);
    assert!(b.picture(a.id()).is_some());
    assert!(b.picture(second.id()).is_none());
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), saved);
    b.try_remove_set(&[0, 1, 2]).unwrap();
    assert_eq!(b.pictures().count(), 0);
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), saved);
    drop(b);
    let mut pasted = Board::blank();
    pasted.try_paste(&clipboard, 0., 0.).unwrap();
    assert_eq!(pasted.pictures().count(), 2);
    assert_eq!(pasted.encode().unwrap(), saved);
    assert!(pasted.history(false));
    assert_eq!(pasted.pictures().count(), 0);
    assert!(pasted.history(true));
    assert_eq!(pasted.encode().unwrap(), saved);
}

#[test]
fn replacement_is_one_edit_and_forking_drops_the_abandoned_source() {
    let mut b = board();
    b.nodes[0].kind = Kind::Preview;
    let a = picture(0);
    let other = picture(1);
    b.attach_picture(a.clone()).unwrap();
    let first = b.encode().unwrap();
    b.attach_picture(other.clone()).unwrap();
    let second = b.encode().unwrap();
    assert_ne!(first, second);
    assert!(b.picture(a.id()).is_none());
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), first);
    assert!(b.picture(other.id()).is_none());
    assert!(b.history(true));
    assert_eq!(b.encode().unwrap(), second);
    assert!(b.history(false));
    b.update_selected(|n| n.name = "另一条分支".into());
    assert!(!b.can_redo());
    assert_eq!(b.pictures().count(), 1);
    assert!(b.picture(other.id()).is_none());
    assert_eq!(b.snapshot().picture(a.id()).unwrap().original(), PNG);
}

#[test]
fn only_image_and_preview_can_attach_and_failures_leave_no_registration() {
    let mut b = Board::blank();
    assert_eq!(
        b.attach_picture(picture(0)),
        Err(DocumentError::PictureTarget)
    );
    for kind in [Kind::Palette, Kind::Prompt] {
        b.insert(kind, false);
        let previous = b.content_id();
        assert_eq!(
            b.attach_picture(picture(0)),
            Err(DocumentError::PictureTarget)
        );
        assert_eq!(b.content_id(), previous);
        assert_eq!(b.pictures().count(), 0);
    }
}

#[test]
fn invalid_references_missing_unused_duplicate_and_corrupt_records_are_rejected() {
    let mut b = board();
    b.nodes[0].missing_media = false;
    b.nodes[0].media_id = Some("a".repeat(64));
    assert_eq!(b.encode().unwrap_err(), DocumentError::PictureMissing);
    b.nodes[0].media_id = None;
    b.attach_picture(picture(0)).unwrap();
    let valid = doc(&b);
    let mut bad = valid.clone();
    bad["version"] = json!(1);
    assert_eq!(failure(&bad), DocumentError::PictureVersion);
    bad = valid.clone();
    bad["pictures"] = json!([]);
    assert_eq!(failure(&bad), DocumentError::PictureMissing);
    bad = valid.clone();
    bad["nodes"][0]["media_id"] = Value::Null;
    assert_eq!(failure(&bad), DocumentError::UnusedPicture);
    bad = valid.clone();
    bad["pictures"]
        .as_array_mut()
        .unwrap()
        .push(valid["pictures"][0].clone());
    assert_eq!(failure(&bad), DocumentError::DuplicatePicture);
    for (field, value) in [
        ("media_id", json!("../file.png")),
        ("kind", json!("prompt")),
        ("missing_media", json!(true)),
    ] {
        bad = valid.clone();
        bad["nodes"][0][field] = value;
        assert_eq!(failure(&bad), DocumentError::PictureReference(0));
    }
    for (field, data) in [
        ("bytesBase64", json!("not base64!")),
        ("bytesBase64", json!("AQID")),
        ("mimeType", json!("image/jpeg")),
        ("sha256", json!("0".repeat(64))),
    ] {
        bad = valid.clone();
        if field == "sha256" {
            bad["nodes"][0]["media_id"] = data.clone();
        }
        bad["pictures"][0][field] = data;
        assert_eq!(failure(&bad), DocumentError::PictureFormat);
    }
}

#[test]
fn max_picture_count_allows_replacing_but_not_silently_adding_another_source() {
    let mut b = Board::blank();
    for tag in 0..MAX_PICTURES {
        let id = b.register_picture(picture(tag as u8)).unwrap();
        let mut n = Node::new(0., 0., 20., 20., "图片", Kind::Image, 0);
        n.media_id = Some(id);
        b.nodes.push(n);
    }
    b.selection = Some(0);
    let bytes = b.encode().unwrap();
    let extra = picture(MAX_PICTURES as u8);
    let mut source = board();
    source.attach_picture(extra.clone()).unwrap();
    let clipboard = source.copy_set(&[0]).unwrap();
    assert_eq!(
        b.try_paste(&clipboard, 5., 7.),
        Err(DocumentError::TooManyPictures)
    );
    assert!(b.picture(extra.id()).is_none());
    assert!(!b.can_undo());
    assert_eq!(
        b.register_picture(extra.clone()),
        Err(DocumentError::TooManyPictures)
    );
    assert_eq!(b.encode().unwrap(), bytes);
    assert!(b.attach_picture(extra).unwrap());
    assert_eq!(b.pictures().count(), MAX_PICTURES);
    assert_eq!(
        Board::decode(&b.encode().unwrap())
            .unwrap()
            .pictures()
            .count(),
        MAX_PICTURES
    );
    assert!(b.history(false));
    assert_eq!(b.encode().unwrap(), bytes);
}

#[test]
fn full_original_budget_rejects_additions_but_allows_reversible_replacement() {
    // Fill a private ancillary PNG chunk with zeros. Its CRC covers the four
    // bytes "ruSt" and 20,971,440 zero bytes, preserving the original 1x1 image.
    let padding = MAX_PICTURE_BYTES - PNG.len() - 12;
    let mut bytes = Vec::with_capacity(MAX_PICTURE_BYTES);
    bytes.extend_from_slice(&PNG[..33]);
    bytes.extend_from_slice(&(padding as u32).to_be_bytes());
    bytes.extend_from_slice(b"ruSt");
    bytes.resize(bytes.len() + padding, 0);
    bytes.extend_from_slice(&0x8568_5da0u32.to_be_bytes());
    bytes.extend_from_slice(&PNG[33..]);
    let full = Picture::decode(bytes).unwrap();
    let original_id = full.id().to_owned();
    let mut b = board();
    b.nodes
        .push(Node::new(0., 0., 20., 20., "预览", Kind::Preview, 0));
    assert!(b.attach_picture(full).unwrap());
    let saved = b.content_id();
    b.selection = Some(1);
    assert_eq!(
        b.attach_picture(picture(0)),
        Err(DocumentError::PictureBytes)
    );
    let mut source = board();
    source.attach_picture(picture(0)).unwrap();
    let clipboard = source.copy_set(&[0]).unwrap();
    assert_eq!(
        b.try_paste(&clipboard, 0., 0.),
        Err(DocumentError::PictureBytes)
    );
    assert_eq!(b.nodes.len(), 2);
    assert_eq!(b.content_id(), saved);
    assert!(b.nodes[1].media_id.is_none());
    assert_eq!(b.pictures().count(), 1);
    b.selection = Some(0);
    assert!(b.attach_picture(picture(0)).unwrap());
    assert!(b.picture(&original_id).is_none());
    assert!(b.history(false));
    assert_eq!(b.content_id(), saved);
    assert_eq!(
        b.picture(&original_id).unwrap().original().len(),
        MAX_PICTURE_BYTES
    );
}

#[test]
fn json_size_preflight_includes_escaped_text_and_does_not_commit_on_failure() {
    let mut b = board();
    let mut n = Node::new(0., 0., 20., 20., "文本", Kind::Prompt, 0);
    n.text = "\u{1}".repeat(MAX_TEXT_BYTES);
    let count = MAX_DOCUMENT_BYTES / (6 * MAX_TEXT_BYTES) + 1;
    b.nodes.resize(count + 1, n);
    assert_eq!(b.attach_picture(picture(0)), Err(DocumentError::TooLarge));
    assert_eq!(b.pictures().count(), 0);
    assert_eq!(b.content_id(), 1);
    assert!(!b.can_undo());
    assert!(b.nodes[0].missing_media);
}
