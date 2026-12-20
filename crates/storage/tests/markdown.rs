use std::fs;
use xingmang_storage::{StorageError, create_markdown};

#[test]
fn user_selected_markdown_is_create_only() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("星芒 对话.MD");
    create_markdown(&out, "# 对话\n\n    本地备份").unwrap();
    assert!(matches!(
        create_markdown(&out, "another"),
        Err(StorageError::AlreadyExists)
    ));
    assert_eq!(fs::read_to_string(&out).unwrap(), "# 对话\n\n    本地备份");
    let original = dir.path().join("原件.jsonl");
    fs::write(&original, "original").unwrap();
    assert!(matches!(
        create_markdown(&original, "# 不可替换"),
        Err(StorageError::TranscriptExtension)
    ));
    assert_eq!(fs::read_to_string(original).unwrap(), "original");
}
#[test]
fn rejected_transcripts_leave_no_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("对话.md");
    assert!(matches!(
        create_markdown(&path, ""),
        Err(StorageError::Empty)
    ));
    assert!(matches!(
        create_markdown(&path, &"x".repeat(16 * 1024 * 1024 + 1)),
        Err(StorageError::TooLarge(_))
    ));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}
