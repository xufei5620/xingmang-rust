use super::*;
use crate::board::Kind;
use std::fs;

#[test]
fn new_title_keeps_version_and_prevents_legacy_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    assert_eq!(
        destination(path("分镜 1.2")).unwrap(),
        path("分镜 1.2.xmcanvas")
    );
    assert_eq!(
        destination(path("二.XMCANVAS")).unwrap(),
        path("二.XMCANVAS")
    );
    for name in ["a.xingcanvas", "b.JSON", "c.xmcanvas.bak"] {
        assert!(destination(path(name)).is_err());
    }
}

#[test]
fn save_undo_reopen_and_recover_without_overwriting_either_side() {
    let dir = tempfile::tempdir().unwrap();
    let next = dir.path().join("下一版.xmcanvas");
    let Loaded {
        mut board, project, ..
    } = Loaded::blank();
    assert!(!project.dirty(&board));
    board.insert(Kind::Prompt, false);
    board.update_selected(|n| n.text = "清晨\n湖畔".into());
    let saved = project
        .write(&board.snapshot(), Some(next.clone()))
        .unwrap();
    assert!(!saved.dirty(&board));
    assert_eq!(saved.path(), Some(next.as_path()));
    board.update_selected(|n| n.text = "傍晚".into());
    assert!(saved.dirty(&board));
    board.history(false);
    assert!(!saved.dirty(&board));
    board.history(true);
    let old_bytes = fs::read(&next).unwrap();
    let updated = saved.write(&board.snapshot(), None).unwrap();
    assert!(!updated.dirty(&board));
    let new_bytes = fs::read(&next).unwrap();
    let loaded = Loaded::open(&next, false).unwrap();
    assert_eq!(loaded.board.current().unwrap().text, "傍晚");
    let backup = store::backup_path(&next);
    let recovered = Loaded::open(&backup, false).unwrap();
    assert_eq!(recovered.board.current().unwrap().text, "清晨\n湖畔");
    assert!(recovered.project.dirty(&recovered.board));
    assert!(recovered.project.path().is_none());
    assert!(recovered.project.write(&recovered.board, None).is_err());
    assert!(
        recovered
            .project
            .write(&recovered.board, Some(next.clone()))
            .is_err()
    );
    recovered
        .project
        .write(&recovered.board, Some(dir.path().join("恢复")))
        .unwrap();
    assert_eq!(fs::read(next).unwrap(), new_bytes);
    assert_eq!(fs::read(backup).unwrap(), old_bytes);
}

#[test]
fn restore_first_open_is_pathless_and_does_not_rotate_the_disk_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("初始.xmcanvas");
    let Loaded {
        mut board, project, ..
    } = Loaded::blank();
    assert!(project.initial().is_none());
    board.insert(Kind::Prompt, false);
    board.update_selected(|n| n.text = "甲 初始".into());
    let mut saved = project
        .write(&board.snapshot(), Some(path.clone()))
        .unwrap();
    let first = saved.initial().unwrap();
    for value in ["乙", "丙", "丁"] {
        board.update_selected(|n| n.text = value.into());
        saved = saved.write(&board.snapshot(), None).unwrap();
    }
    let backup = store::backup_path(&path);
    let latest = fs::read(&path).unwrap();
    let earlier = fs::read(&backup).unwrap();
    assert_eq!(
        Board::decode(&latest).unwrap().current().unwrap().text,
        "丁"
    );
    assert_eq!(
        Board::decode(&earlier).unwrap().current().unwrap().text,
        "丙"
    );
    let restored = first.review().unwrap();
    assert_eq!(restored.board.current().unwrap().text, "甲 初始");
    assert!(!restored.notes.is_empty() && restored.project.dirty(&restored.board));
    assert!(restored.project.initial().is_none());
    assert!(restored.project.write(&restored.board, None).is_err());
    assert!(
        restored
            .project
            .write(&restored.board, Some(path.clone()))
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), latest);
    assert_eq!(fs::read(&backup).unwrap(), earlier);
}

#[test]
fn external_replacement_and_broken_file_never_claim_success() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("原图.xmcanvas");
    let Loaded {
        mut board, project, ..
    } = Loaded::sample();
    let saved = project.write(&board, Some(target.clone())).unwrap();
    board.insert(Kind::Image, false);
    fs::write(&target, b"another editor").unwrap();
    assert!(saved.write(&board, None).is_err());
    assert!(saved.dirty(&board));
    assert!(Loaded::open(&target, false).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"another editor");
    let other = dir.path().join("另存为.xmcanvas");
    let copy = saved.write(&board, Some(other.clone())).unwrap();
    assert!(!copy.dirty(&board));
    assert_eq!(copy.path(), Some(other.as_path()));
    assert_eq!(fs::read(target).unwrap(), b"another editor");
}

#[test]
fn legacy_document_always_becomes_an_unsaved_copy_with_warnings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("旧稿.json");
    let sample = include_str!("../../../../examples/lake.json");
    fs::write(&path, sample).unwrap();
    let Loaded {
        board,
        project,
        notes,
    } = Loaded::open(&path, true).unwrap();
    assert!(project.dirty(&board));
    assert!(!notes.is_empty());
    assert_eq!(board.counts(), (3, 2));
    assert!(board.nodes.iter().any(|n| n.missing_media));
    assert!(project.write(&board, None).is_err());
    assert!(project.write(&board, Some(path.clone())).is_err());
    let copy = dir.path().join(project.suggestion(false));
    project.write(&board, Some(copy.clone())).unwrap();
    let reopened = Loaded::open(&copy, false).unwrap();
    assert_eq!(reopened.board.nodes, board.nodes);
    assert_eq!(reopened.board.links, board.links);
    assert!(Loaded::open(&copy, true).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), sample);
}
