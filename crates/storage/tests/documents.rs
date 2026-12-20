use std::fs::{self, File};
use std::sync::{Arc, Barrier};
use std::thread;
use tempfile::tempdir;
use xingmang_storage::{MAX_BYTES, StorageError, backup_path, read, read_limited, save};

#[test]
fn save_as_then_repeated_updates_keep_the_last_distinct_version() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("分镜 第一版.xmcanvas");
    let backup = backup_path(&path);
    assert_eq!(backup, dir.path().join("分镜 第一版.xmcanvas.bak"));
    save(&path, b"v1", None).unwrap();
    assert_eq!(read(&path).unwrap(), b"v1");
    assert!(!backup.exists());
    assert!(matches!(
        save(&path, b"unexpected", None),
        Err(StorageError::AlreadyExists)
    ));

    for (old, new) in [(b"v1", b"v2"), (b"v2", b"v3"), (b"v3", b"v4")] {
        save(&path, new, Some(old)).unwrap();
        save(&path, new, Some(new)).unwrap();
        assert_eq!(read(&path).unwrap(), new);
        assert_eq!(fs::read(&backup).unwrap(), old);
    }
    // Main document, raw backup, and ownership record only.
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
}

#[test]
fn original_import_is_read_only_and_can_be_saved_separately() {
    let dir = tempdir().unwrap();
    let original = dir.path().join("项目.json");
    fs::write(&original, b"original").unwrap();
    let bytes = read(&original).unwrap();
    assert!(matches!(
        save(&original, b"changed", Some(&bytes)),
        Err(StorageError::WrongExtension)
    ));
    let new = dir.path().join("项目.XMCANVAS");
    save(&new, b"converted", None).unwrap();
    assert_eq!(read(&original).unwrap(), b"original");
    assert_eq!(read(&new).unwrap(), b"converted");
}

#[test]
fn stale_or_deleted_document_is_never_recreated_or_overwritten() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("draft.xmcanvas");
    save(&path, b"v1", None).unwrap();
    save(&path, b"v2", Some(b"v1")).unwrap();
    fs::write(&path, b"v3").unwrap();
    assert!(matches!(
        save(&path, b"v4", Some(b"v2")),
        Err(StorageError::Conflict)
    ));
    assert_eq!(read(&path).unwrap(), b"v3");
    fs::remove_file(&path).unwrap();
    assert!(matches!(
        save(&path, b"v5", Some(b"v3")),
        Err(StorageError::Conflict)
    ));
    assert!(!path.exists());
    assert_eq!(read(&backup_path(&path)).unwrap(), b"v1");
}

#[test]
fn unrelated_backup_or_record_survives_save_as_and_update_attempts() {
    for name in ["a.xmcanvas.bak", "a.xmcanvas.bak.meta"] {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.xmcanvas");
        let unrelated = dir.path().join(name);
        fs::write(&unrelated, b"personal file").unwrap();
        save(&path, b"v1", None).unwrap();
        assert!(matches!(
            save(&path, b"v2", Some(b"v1")),
            Err(StorageError::BackupOccupied)
        ));
        assert_eq!(read(&path).unwrap(), b"v1");
        assert_eq!(read(&unrelated).unwrap(), b"personal file");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}

#[test]
fn externally_modified_backup_is_not_rotated() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("a.xmcanvas");
    save(&path, b"v1", None).unwrap();
    save(&path, b"v2", Some(b"v1")).unwrap();
    let backup = backup_path(&path);
    fs::write(&backup, b"vx").unwrap();
    assert!(matches!(
        save(&path, b"v3", Some(b"v2")),
        Err(StorageError::BackupOccupied)
    ));
    assert_eq!(read(&backup).unwrap(), b"vx");
    assert_eq!(read(&path).unwrap(), b"v2");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
}

#[test]
fn size_and_empty_checks_apply_before_commit() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("draft.xmcanvas");
    let file = File::create(&path).unwrap();
    assert!(matches!(read(&path), Err(StorageError::Empty)));
    file.set_len(MAX_BYTES as u64 + 1).unwrap();
    assert!(matches!(
        read(&path),
        Err(StorageError::TooLarge(MAX_BYTES))
    ));
    let imported = read_limited(&path, MAX_BYTES + 1).unwrap();
    assert_eq!(imported.len(), MAX_BYTES + 1);
    file.set_len(96 * 1024 * 1024 + 1).unwrap();
    assert!(matches!(
        read_limited(&path, usize::MAX),
        Err(StorageError::TooLarge(_))
    ));
    drop(file);
    fs::write(&path, b"v1").unwrap();
    assert!(matches!(
        save(&path, &imported, Some(b"v1")),
        Err(StorageError::TooLarge(MAX_BYTES))
    ));
    assert!(matches!(
        save(&path, b"", Some(b"v1")),
        Err(StorageError::Empty)
    ));
    assert_eq!(read(&path).unwrap(), b"v1");
    assert!(!backup_path(&path).exists());
}

#[test]
fn reject_non_files_and_multiple_names_for_one_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("draft.xmcanvas");
    assert!(read(dir.path()).is_err());
    fs::create_dir(&path).unwrap();
    assert!(save(&path, b"v1", None).is_err());
    fs::remove_dir(&path).unwrap();
    let other = dir.path().join("my-data");
    fs::write(&other, b"v1").unwrap();
    fs::hard_link(&other, &path).unwrap();
    assert!(matches!(read(&path), Err(StorageError::InvalidPath)));
    assert!(save(&path, b"v2", Some(b"v1")).is_err());
    assert_eq!(fs::read(&other).unwrap(), b"v1");
}

#[test]
fn parallel_writers_cannot_both_commit_the_same_base_version() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("draft.xmcanvas");
    for expected in [None, Some(b"v1".as_slice())] {
        if expected.is_some() {
            fs::write(&path, b"v1").unwrap();
        }
        let gate = Arc::new(Barrier::new(2));
        let workers = [b"aa", b"bb"].map(|value| {
            let gate = gate.clone();
            let path = path.clone();
            thread::spawn(move || {
                gate.wait();
                save(&path, value, expected)
            })
        });
        let outcomes = workers.map(|worker| worker.join().unwrap());
        assert_eq!(outcomes.iter().filter(|o| o.is_ok()).count(), 1);
        let bytes = read(&path).unwrap();
        assert!(bytes == b"aa" || bytes == b"bb");
    }
    assert_eq!(read(&backup_path(&path)).unwrap(), b"v1");
}

#[cfg(unix)]
#[test]
fn symlink_file_directory_and_backup_are_all_rejected() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let real = dir.path().join("real");
    fs::create_dir(&real).unwrap();
    let source = real.join("draft.xmcanvas");
    save(&source, b"v1", None).unwrap();
    let alias = dir.path().join("alias");
    symlink(&real, &alias).unwrap();
    assert!(read(&alias.join("draft.xmcanvas")).is_err());
    assert!(save(&alias.join("new.xmcanvas"), b"v2", None).is_err());
    let link = dir.path().join("link.xmcanvas");
    symlink(&source, &link).unwrap();
    assert!(read(&link).is_err());
    assert!(save(&link, b"v2", Some(b"v1")).is_err());
    symlink(&source, backup_path(&source)).unwrap();
    assert!(save(&source, b"v2", Some(b"v1")).is_err());
    assert_eq!(read(&source).unwrap(), b"v1");
}

#[cfg(windows)]
#[test]
fn an_alternate_data_stream_is_not_a_document() {
    let dir = tempdir().unwrap();
    let original = dir.path().join("sample.json");
    fs::write(&original, b"v1").unwrap();
    for name in [
        "sample.json:hidden.xmcanvas",
        "Lpt3.xmcanvas",
        "nul.xmcanvas",
    ] {
        let stream = dir.path().join(name);
        assert!(matches!(
            save(&stream, b"v2", None),
            Err(StorageError::InvalidPath)
        ));
    }
    assert_eq!(read(&original).unwrap(), b"v1");
}

#[cfg(windows)]
#[test]
fn failed_final_rename_leaves_a_readable_original_and_can_be_retried() {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;

    let dir = tempdir().unwrap();
    let path = dir.path().join("in-use.xmcanvas");
    save(&path, b"v1", None).unwrap();
    // Simulate another program allowing reads but denying deletion/rename.
    let reader = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    assert!(save(&path, b"v2", Some(b"v1")).is_err());
    assert_eq!(read(&path).unwrap(), b"v1");
    assert_eq!(read(&backup_path(&path)).unwrap(), b"v1");
    drop(reader);
    save(&path, b"v2", Some(b"v1")).unwrap();
    assert_eq!(read(&path).unwrap(), b"v2");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
}
