use std::fs::{self, File};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};
use tempfile::tempdir;
use xingmang_storage::{ProjectKind, StorageError, list_projects};

#[test]
fn lists_only_supported_direct_children_in_stable_date_order() {
    let folder = tempdir().unwrap();
    let root = folder.path();
    let old = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let new = old + Duration::from_secs(60);
    for (name, modified, bytes) in [
        ("b.XMCANVAS.Bak", old, 0),
        ("a.part.xmcanvas", old, 123),
        ("原工程.XingCanvas", new, 42),
    ] {
        let file = File::create(root.join(name)).unwrap();
        file.set_len(bytes).unwrap();
        file.set_modified(modified).unwrap();
    }
    for name in [
        "draft.xmcanvas.bak.meta",
        "notxmcanvas.bak",
        "settings.json",
        "legacy.xingcanvas.bak",
        "sample.xmcanvas.tmp",
    ] {
        fs::write(root.join(name), b"untouched").unwrap();
    }
    let nested = root.join("folder.xmcanvas");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("nested.xmcanvas"), b"nested").unwrap();

    let listing = list_projects(root).unwrap();
    assert!(!listing.truncated);
    assert_eq!(listing.entries.len(), 3);
    for (entry, (name, kind, bytes, modified)) in listing.entries.iter().zip([
        ("原工程.XingCanvas", ProjectKind::Legacy, 42, new),
        ("a.part.xmcanvas", ProjectKind::Canvas, 123, old),
        ("b.XMCANVAS.Bak", ProjectKind::Backup, 0, old),
    ]) {
        assert_eq!(entry.path, root.join(name));
        assert_eq!(entry.kind, kind);
        assert_eq!(entry.bytes, bytes);
        assert_eq!(entry.modified, Some(modified));
    }
    assert_eq!(listing, list_projects(root).unwrap());
    assert_eq!(fs::read_dir(root).unwrap().count(), 9);
}

#[test]
fn refuses_relative_parents_non_directories_and_hard_links() {
    let folder = tempdir().unwrap();
    let root = folder.path();
    let path = root.join("original.xmcanvas");
    fs::write(&path, b"data").unwrap();
    fs::hard_link(&path, root.join("copy.xingcanvas")).unwrap();
    assert!(list_projects(root).unwrap().entries.is_empty());
    for invalid in [Path::new("."), &path, &root.join("child").join("..")] {
        assert!(matches!(
            list_projects(invalid),
            Err(StorageError::InvalidPath)
        ));
    }
}

#[cfg(unix)]
#[test]
fn ignores_file_aliases_and_sockets_and_refuses_redirected_folders() {
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;

    let folder = tempfile::tempdir_in("/tmp").unwrap();
    let real = folder.path().join("real");
    let alias = folder.path().join("alias");
    fs::create_dir(&real).unwrap();
    fs::create_dir(real.join("child")).unwrap();
    symlink(&real, &alias).unwrap();
    for redirected in [&alias, &alias.join("child")] {
        assert!(matches!(
            list_projects(redirected),
            Err(StorageError::InvalidPath)
        ));
    }
    symlink(real.join("child"), real.join("folder.xmcanvas")).unwrap();
    symlink(real.join("missing"), real.join("missing.xingcanvas")).unwrap();
    let _socket = UnixListener::bind(real.join("socket.xmcanvas.bak")).unwrap();
    assert!(list_projects(&real).unwrap().entries.is_empty());
}

#[cfg(unix)]
#[test]
fn preserves_non_utf8_filenames_for_the_host() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let dir = tempdir().unwrap();
    let path = dir
        .path()
        .join(OsString::from_vec(b"\xff.xmcanvas".to_vec()));
    fs::write(&path, []).unwrap();
    let listing = list_projects(dir.path()).unwrap();
    assert_eq!(listing.entries[0].path, path);
}

#[cfg(windows)]
#[test]
fn metadata_listing_does_not_require_permission_to_read_document_data() {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;

    let folder = tempdir().unwrap();
    let path = folder.path().join("busy.xmcanvas");
    fs::write(&path, b"on disk").unwrap();
    let _exclusive = OpenOptions::new()
        .write(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    assert!(File::open(&path).is_err());
    let listing = list_projects(folder.path()).unwrap();
    assert_eq!(listing.entries.len(), 1);
    assert_eq!(listing.entries[0].path, path);
    assert_eq!(listing.entries[0].bytes, 7);
}
