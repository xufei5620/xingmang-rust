//! Transactions for the isolated trial profiles. All names are fixed relative to
//! an existing, caller-supplied root. Never look up a user or a CLI home here.
//!
//! Cooperating readers and writers take the same per-profile lock. Individual
//! replacements are atomic. An editor ignoring the lock can still race the last
//! comparison and rename. This is not a crash-atomic multi-file filesystem.

use super::{StorageError, install, local, stage};
use sha2::{Digest, Sha256};
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, &'static str>;
type Identity = (u64, u64);
const LIMIT: usize = 2 * 1024 * 1024;
const HISTORY: &str = ".previous";
const LOCK: &str = ".profile.lock";
const MAGIC: &[u8] = b"XM-TRIAL-PROFILE-1\n";
const INVALID: &str = "试用配置路径不安全或文件类型不受支持。";
const CONFLICT: &str = "试用配置或备份已变化，请重新读取后再操作。";
const BUSY: &str = "试用配置正在保存，请稍后再试。";
const IO: &str = "无法读写试用配置，请检查磁盘和文件权限。";
const SIZE: &str = "单个试用配置文件不能超过 2 MiB。";
const BAD_BACKUP: &str = "试用配置备份不完整或已被修改，无法恢复。";
const INCOMPLETE: &str = "回退未能全部完成，已停止覆盖，请检查当前配置和备份。";
#[cfg(windows)]
const PERMISSION: &str = "试用配置可能为只读或没有写入权限，请检查文件属性。";
#[cfg(not(windows))]
const PERMISSION: &str = "没有权限修改试用配置，请检查文件所有者和读写权限。";

// Install the complete recovery set first. Roll back in reverse order.
const OLD_MAIN: usize = 0;
const OLD_AUTH: usize = 1;
const MANIFEST: usize = 2;
const MAIN: usize = 3;
const AUTH: usize = 4;
const COUNT: usize = 5;

#[derive(Copy, Clone, Eq, PartialEq)]
pub enum Profile {
    Claude,
    Codex,
    Grok,
    Antigravity,
    WorkBuddy,
    WorkBuddyInternational,
}

impl Profile {
    fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Grok => "grok",
            Self::Antigravity => "antigravity",
            Self::WorkBuddy => "workbuddy",
            Self::WorkBuddyInternational => "workbuddy-ai",
        }
    }

    fn main(self) -> &'static str {
        match self {
            Self::Claude => "settings.json",
            Self::Codex | Self::Grok => "config.toml",
            Self::Antigravity => "config.json",
            Self::WorkBuddy | Self::WorkBuddyInternational => "models.json",
        }
    }
}

#[derive(Clone, Eq, PartialEq)]
pub struct ConfigStore {
    base: PathBuf,
    kind: Profile,
}

// The bytes never appear in diagnostics, error messages or a Debug impl.
#[derive(Eq, PartialEq)]
struct Version {
    id: Identity,
    data: Zeroizing<Vec<u8>>,
}

#[derive(Eq, PartialEq)]
pub struct Snapshot {
    owner: ConfigStore,
    files: [Option<Version>; COUNT],
}

impl Snapshot {
    fn content(&self, index: usize) -> Option<&[u8]> {
        self.files[index].as_ref().map(|v| v.data.as_slice())
    }

    pub fn main(&self) -> Option<&str> {
        self.content(MAIN).and_then(|b| std::str::from_utf8(b).ok())
    }

    pub fn auth(&self) -> Option<&str> {
        self.content(AUTH).and_then(|b| std::str::from_utf8(b).ok())
    }

    pub fn has_backup(&self) -> bool {
        self.files[MANIFEST].is_some()
    }
}

fn storage(error: StorageError) -> &'static str {
    match error {
        StorageError::InvalidPath => INVALID,
        StorageError::TooLarge(_) => SIZE,
        StorageError::Conflict | StorageError::AlreadyExists => CONFLICT,
        StorageError::Io(e) if e.kind() == io::ErrorKind::PermissionDenied => PERMISSION,
        _ => IO,
    }
}

pub(super) fn directory(path: &Path, create: bool) -> Result<bool> {
    local::parent(path).map_err(storage)?;
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if !create {
                return Ok(false);
            }
            let builder = fs::DirBuilder::new();
            #[cfg(unix)]
            let builder = {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = builder;
                builder.mode(0o700);
                builder
            };
            match builder.create(path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(storage(e.into())),
            }
        }
        Err(e) => return Err(storage(e.into())),
        Ok(_) => {}
    }
    local::check_directory(path).map_err(storage)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::symlink_metadata(path).map_err(|e| storage(e.into()))?;
        if meta.mode() & 0o077 != 0 {
            return Err(PERMISSION);
        }
    }
    Ok(true)
}

fn read(path: &Path) -> Result<Option<Version>> {
    local::parent(path).map_err(storage)?;
    if !local::exists(path).map_err(storage)? {
        return Ok(None);
    }
    let file = local::open(path, false).map_err(storage)?;
    let id = local::identity(&file).map_err(storage)?;
    let data = Zeroizing::new(match local::contents(&file, LIMIT) {
        Ok(bytes) => bytes,
        // Empty is a valid UTF-8 file and differs from an absent file.
        Err(StorageError::Empty) => Vec::new(),
        Err(e) => return Err(storage(e)),
    });
    std::str::from_utf8(&data).map_err(|_| "试用配置文件必须使用 UTF-8 编码。")?;
    if id != local::identity(&local::open(path, false).map_err(storage)?).map_err(storage)? {
        return Err(CONFLICT);
    }
    Ok(Some(Version { id, data }))
}

// The manifest commits to both slots, including their order and absence. No
// path read from disk is ever interpreted as a destination for a restore.
fn manifest(kind: Profile, main: Option<&[u8]>, auth: Option<&[u8]>) -> String {
    let mut hash = Sha256::new();
    hash.update(MAGIC);
    hash.update(kind.name().as_bytes());
    for value in [main, auth] {
        match value {
            Some(bytes) => {
                hash.update([1]);
                hash.update((bytes.len() as u64).to_le_bytes());
                hash.update(bytes);
            }
            None => hash.update([0]),
        }
    }
    use std::fmt::Write;
    let mut marker = String::from("XM-TRIAL-BACKUP-1\n");
    for byte in hash.finalize() {
        write!(&mut marker, "{byte:02x}").expect("writing to String");
    }
    marker
}

struct Guard {
    path: PathBuf,
    file: File,
}

impl Guard {
    fn acquire(path: PathBuf, create: bool) -> Result<Option<Self>> {
        local::parent(&path).map_err(storage)?;
        if !local::exists(&path).map_err(storage)? {
            if !create {
                return Ok(None);
            }
            match install(stage(&path, MAGIC).map_err(storage)?, &path, false) {
                Ok(_) | Err(StorageError::AlreadyExists) => {}
                Err(e) => return Err(storage(e)),
            }
        }
        let file = local::open(&path, false).map_err(storage)?;
        for attempt in 0..=3 {
            match file.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if attempt < 3 => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(TryLockError::WouldBlock) => return Err(BUSY),
                Err(TryLockError::Error(e)) => return Err(storage(e.into())),
            }
        }
        if local::contents(&file, MAGIC.len()).map_err(|_| INVALID)? != MAGIC {
            return Err(INVALID);
        }
        let guard = Self { path, file };
        guard.check()?;
        Ok(Some(guard))
    }

    fn check(&self) -> Result<()> {
        let current = local::open(&self.path, false).map_err(storage)?;
        if local::identity(&current).map_err(storage)?
            != local::identity(&self.file).map_err(storage)?
        {
            return Err(CONFLICT);
        }
        Ok(())
    }
}

impl ConfigStore {
    pub fn new(base: PathBuf, kind: Profile) -> Self {
        Self { base, kind }
    }

    fn folder(&self) -> PathBuf {
        self.base.join("profiles").join(self.kind.name())
    }

    fn paths(&self) -> [Option<PathBuf>; COUNT] {
        let folder = self.folder();
        let previous = folder.join(HISTORY);
        let codex = self.kind == Profile::Codex;
        [
            Some(previous.join(self.kind.main())),
            codex.then(|| previous.join("auth.json")),
            Some(previous.join("manifest")),
            Some(folder.join(self.kind.main())),
            codex.then(|| folder.join("auth.json")),
        ]
    }

    fn prepare_folders(&self, create: bool) -> Result<bool> {
        // The base must already exist. Never create a caller-supplied path.
        local::check_directory(&self.base).map_err(storage)?;
        Ok(directory(&self.base.join("profiles"), create)? && directory(&self.folder(), create)?)
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        let mut snapshot = Snapshot {
            owner: self.clone(),
            files: std::array::from_fn(|_| None),
        };
        if !self.prepare_folders(false)? {
            return Ok(snapshot);
        }
        let previous = self.folder().join(HISTORY);
        let history = directory(&previous, false)?;
        let lock = previous.join(LOCK);
        let guard = if history {
            Guard::acquire(lock.clone(), false)?
        } else {
            None
        };
        for (index, path) in self.paths().into_iter().enumerate() {
            if let Some(path) = path
                && (history || index >= MAIN)
            {
                snapshot.files[index] = read(&path)?;
            }
        }
        if let Some(guard) = guard {
            guard.check()?;
        } else if directory(&previous, false)? && local::exists(&lock).map_err(storage)? {
            // The first writer appeared while we were reading unlocked.
            return Err(CONFLICT);
        } else if snapshot.has_backup() {
            return Err(BAD_BACKUP);
        }
        let old_main = snapshot.content(OLD_MAIN);
        let old_auth = snapshot.content(OLD_AUTH);
        match snapshot.content(MANIFEST) {
            Some(bytes) if bytes == manifest(self.kind, old_main, old_auth).as_bytes() => {}
            None if old_main.is_none() && old_auth.is_none() => {}
            _ => return Err(BAD_BACKUP),
        }
        Ok(snapshot)
    }

    pub fn commit(&self, expected: &Snapshot, main: &str, auth: Option<&str>) -> Result<()> {
        if auth.is_some() != (self.kind == Profile::Codex) {
            return Err("试用配置文件数量与所选工具不匹配。");
        }
        if main.len() > LIMIT || auth.is_some_and(|value| value.len() > LIMIT) {
            return Err(SIZE);
        }
        self.transact(
            expected,
            Some(main.as_bytes()),
            auth.map(str::as_bytes),
            |_| Ok(()),
        )
    }

    pub fn restore(&self, expected: &Snapshot) -> Result<()> {
        if !expected.has_backup() {
            return Err("当前没有可恢复的试用配置备份。");
        }
        self.transact(
            expected,
            expected.content(OLD_MAIN),
            expected.content(OLD_AUTH),
            |_| Ok(()),
        )
    }

    fn transact(
        &self,
        expected: &Snapshot,
        main: Option<&[u8]>,
        auth: Option<&[u8]>,
        mut before_write: impl FnMut(usize) -> Result<()>,
    ) -> Result<()> {
        if self != &expected.owner || &self.snapshot()? != expected {
            return Err(CONFLICT);
        }
        let old_main = expected.content(MAIN);
        let old_auth = expected.content(AUTH);
        if (old_main, old_auth) == (main, auth) {
            return Ok(());
        }
        self.prepare_folders(true)?;
        let previous = self.folder().join(HISTORY);
        directory(&previous, true)?;
        let guard = Guard::acquire(previous.join(LOCK), true)?.ok_or(BUSY)?;
        let record = manifest(self.kind, old_main, old_auth);
        let target = [old_main, old_auth, Some(record.as_bytes()), main, auth];
        let mut changes = Vec::new();
        for (index, path) in self.paths().into_iter().enumerate() {
            if let Some(path) = path {
                let from = image(&expected.files[index]);
                verify(&path, from)?;
                changes.push(Change::prepare(index, path, from, target[index])?);
            }
        }
        // Both forward and reverse writes are durable before any destination
        // is touched, including the backup. Check the entire set a second time.
        guard.check()?;
        for change in &changes {
            verify(&change.path, change.from)?;
        }
        let result = (|| {
            for change in &mut changes {
                if change.from != change.to {
                    before_write(change.index)?;
                    guard.check()?;
                    replace(&change.path, change.from, change.forward.take())?;
                    change.applied = true;
                }
            }
            guard.check()?;
            for change in &changes {
                verify(&change.path, change.to)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            let mut failed = false;
            for change in changes.iter_mut().rev().filter(|step| step.applied) {
                if failed && change.index < MAIN {
                    // A current file could not be reverted. Keep the complete
                    // pre-operation recovery set instead of rotating it away.
                    break;
                }
                if guard.check().is_err()
                    || replace(&change.path, change.to, change.reverse.take()).is_err()
                {
                    failed = true;
                }
            }
            return Err(if failed { INCOMPLETE } else { error });
        }
        Ok(())
    }
}

type Image<'a> = Option<(Identity, &'a [u8])>;

fn image(version: &Option<Version>) -> Image<'_> {
    version.as_ref().map(|v| (v.id, v.data.as_slice()))
}

fn verify(path: &Path, expected: Image<'_>) -> Result<()> {
    if image(&read(path)?) != expected {
        return Err(CONFLICT);
    }
    Ok(())
}

struct Change<'a> {
    index: usize,
    path: PathBuf,
    from: Image<'a>,
    to: Image<'a>,
    forward: Option<NamedTempFile>,
    reverse: Option<NamedTempFile>,
    applied: bool,
}

impl<'a> Change<'a> {
    fn prepare(
        index: usize,
        path: PathBuf,
        from: Image<'a>,
        bytes: Option<&'a [u8]>,
    ) -> Result<Self> {
        let mut change = Self {
            index,
            path,
            from,
            to: from,
            forward: None,
            reverse: None,
            applied: false,
        };
        if from.map(|(_, data)| data) == bytes {
            return Ok(change);
        }
        if let Some((_, data)) = from {
            writable(&change.path)?;
            change.reverse = Some(stage(&change.path, data).map_err(storage)?);
        }
        change.to = if let Some(data) = bytes {
            let file = stage(&change.path, data).map_err(storage)?;
            let id = local::identity(file.as_file()).map_err(storage)?;
            change.forward = Some(file);
            Some((id, data))
        } else {
            None
        };
        Ok(change)
    }
}

fn writable(path: &Path) -> Result<()> {
    let file = local::open(path, false).map_err(storage)?;
    let meta = file.metadata().map_err(|e| storage(e.into()))?;
    if meta.permissions().readonly() {
        return Err(PERMISSION);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let parent = local::parent(path).map_err(storage)?;
        if meta.uid()
            != fs::symlink_metadata(parent)
                .map_err(|e| storage(e.into()))?
                .uid()
        {
            return Err(PERMISSION);
        }
    }
    Ok(())
}

fn replace(path: &Path, expected: Image<'_>, next: Option<NamedTempFile>) -> Result<()> {
    if expected.is_some() {
        writable(path)?;
    }
    verify(path, expected)?;
    if let Some(file) = next {
        install(file, path, expected.is_some()).map_err(storage)?;
    } else if expected.is_some() {
        fs::remove_file(path).map_err(|e| storage(e.into()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(kind: Profile) -> (tempfile::TempDir, ConfigStore) {
        let base = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(base.path().to_owned(), kind);
        (base, store)
    }

    fn assert_pair(store: &ConfigStore, main: Option<&str>, auth: Option<&str>) -> Snapshot {
        let state = store.snapshot().unwrap();
        assert_eq!(state.main(), main);
        assert_eq!(state.auth(), auth);
        state
    }

    #[test]
    fn inspection_and_rejected_input_leave_the_existing_base_empty() {
        let (base, codex) = store(Profile::Codex);
        let empty = assert_pair(&codex, None, None);
        assert!(!empty.has_backup());
        assert!(codex.restore(&empty).is_err());
        assert!(codex.commit(&empty, "first", None).is_err());
        let large = "x".repeat(LIMIT + 1);
        assert_eq!(codex.commit(&empty, &large, Some("a")), Err(SIZE));
        assert_eq!(codex.commit(&empty, "b", Some(&large)), Err(SIZE));
        for kind in [Profile::Claude, Profile::Grok] {
            let other = ConfigStore::new(base.path().to_owned(), kind);
            let fresh = other.snapshot().unwrap();
            assert!(other.commit(&fresh, "text", Some("extra")).is_err());
            assert_eq!(other.commit(&empty, "other", None), Err(CONFLICT));
        }
        let missing = ConfigStore::new(base.path().join("absent"), Profile::Codex);
        assert!(missing.snapshot().is_err());
        assert!(
            ConfigStore::new(PathBuf::from("relative"), Profile::Claude)
                .snapshot()
                .is_err()
        );
        assert_eq!(fs::read_dir(base.path()).unwrap().count(), 0);
    }

    #[test]
    fn initial_missing_state_and_restore_are_mutually_reversible() {
        let (base, codex) = store(Profile::Codex);
        let initial = codex.snapshot().unwrap();
        codex.commit(&initial, "one", Some("two")).unwrap();
        let reopened = ConfigStore::new(base.path().to_owned(), Profile::Codex);
        let first = assert_pair(&reopened, Some("one"), Some("two"));
        assert!(first.has_backup());
        reopened.commit(&first, "one", Some("two")).unwrap();
        reopened.restore(&first).unwrap();
        let empty = assert_pair(&codex, None, None);
        assert!(empty.has_backup());
        assert!(!codex.folder().join("config.toml").exists());
        assert!(!codex.folder().join("auth.json").exists());
        codex.restore(&empty).unwrap();
        assert_pair(&reopened, Some("one"), Some("two"));
    }

    #[test]
    fn partial_pair_keeps_empty_and_missing_distinct() {
        for (filename, main, auth) in [
            ("config.toml", Some(""), None),
            ("auth.json", None, Some("")),
        ] {
            let (_base, codex) = store(Profile::Codex);
            codex.prepare_folders(true).unwrap();
            fs::write(codex.folder().join(filename), b"").unwrap();
            let partial = assert_pair(&codex, main, auth);
            assert!(!codex.folder().join(HISTORY).exists());
            codex
                .commit(&partial, "replacement", Some("second"))
                .unwrap();
            codex.restore(&codex.snapshot().unwrap()).unwrap();
            let restored = assert_pair(&codex, main, auth);
            codex.restore(&restored).unwrap();
            assert_pair(&codex, Some("replacement"), Some("second"));
        }
    }

    #[test]
    fn second_file_failure_reverts_main_and_the_previous_backup() {
        let (_base, codex) = store(Profile::Codex);
        codex
            .commit(&codex.snapshot().unwrap(), "v1", Some("a1"))
            .unwrap();
        codex
            .commit(&codex.snapshot().unwrap(), "v2", Some("a2"))
            .unwrap();
        let expected = codex.snapshot().unwrap();
        let mut reached_auth = false;
        let result = codex.transact(&expected, Some(b"v3"), Some(b"a3"), |index| {
            if index == AUTH {
                reached_auth = true;
                assert_eq!(fs::read(codex.folder().join("config.toml")).unwrap(), b"v3");
                assert_eq!(fs::read(codex.folder().join("auth.json")).unwrap(), b"a2");
                return Err(IO);
            }
            Ok(())
        });
        assert!(reached_auth);
        assert_eq!(result, Err(IO));
        let reverted = assert_pair(&codex, Some("v2"), Some("a2"));
        codex.restore(&reverted).unwrap();
        assert_pair(&codex, Some("v1"), Some("a1"));
    }

    #[test]
    fn failed_restore_recreates_already_removed_main_and_preserves_absence_backup() {
        let (_base, codex) = store(Profile::Codex);
        codex
            .commit(&codex.snapshot().unwrap(), "v1", Some("a1"))
            .unwrap();
        let saved = codex.snapshot().unwrap();
        assert_eq!(
            codex.transact(&saved, None, None, |index| {
                if index == AUTH {
                    assert!(!codex.folder().join("config.toml").exists());
                    return Err(IO);
                }
                Ok(())
            }),
            Err(IO)
        );
        let restored = assert_pair(&codex, Some("v1"), Some("a1"));
        codex.restore(&restored).unwrap();
        assert_pair(&codex, None, None);
    }

    #[test]
    fn rollback_preserves_an_external_write_and_leaves_a_recoverable_pair() {
        let (_base, codex) = store(Profile::Codex);
        codex
            .commit(&codex.snapshot().unwrap(), "v1", Some("a1"))
            .unwrap();
        let saved = codex.snapshot().unwrap();
        let result = codex.transact(&saved, Some(b"v2"), Some(b"a2"), |index| {
            if index == AUTH {
                fs::write(codex.folder().join("config.toml"), b"external").unwrap();
                return Err(IO);
            }
            Ok(())
        });
        assert_eq!(result, Err(INCOMPLETE));
        let external = assert_pair(&codex, Some("external"), Some("a1"));
        codex.restore(&external).unwrap();
        assert_pair(&codex, Some("v1"), Some("a1"));
    }

    #[test]
    fn stale_input_same_byte_replacement_and_tampered_backup_are_rejected() {
        let (_base, codex) = store(Profile::Codex);
        codex
            .commit(&codex.snapshot().unwrap(), "v1", Some("a1"))
            .unwrap();
        let original = codex.snapshot().unwrap();
        let auth = codex.folder().join("auth.json");
        fs::write(&auth, b"edited").unwrap();
        assert_eq!(codex.commit(&original, "v2", Some("a2")), Err(CONFLICT));
        let edited = assert_pair(&codex, Some("v1"), Some("edited"));
        install(stage(&auth, b"edited").unwrap(), &auth, true).unwrap();
        assert_eq!(codex.restore(&edited), Err(CONFLICT));
        codex
            .commit(&codex.snapshot().unwrap(), "v2", Some("a2"))
            .unwrap();
        let fresh = codex.snapshot().unwrap();
        let backup = codex.folder().join(HISTORY).join("auth.json");
        fs::write(&backup, b"modified").unwrap();
        assert!(matches!(codex.snapshot(), Err(BAD_BACKUP)));
        assert_eq!(codex.restore(&fresh), Err(BAD_BACKUP));
        assert_eq!(fs::read(&auth).unwrap(), b"a2");
        assert_eq!(fs::read(&backup).unwrap(), b"modified");
    }

    #[test]
    fn other_writer_and_unrelated_marker_block_mutations() {
        let (_base, store) = store(Profile::Claude);
        store
            .commit(&store.snapshot().unwrap(), "first", None)
            .unwrap();
        let saved = store.snapshot().unwrap();
        let path = store.folder().join(HISTORY).join(LOCK);
        let guard = Guard::acquire(path.clone(), false).unwrap().unwrap();
        assert_eq!(store.clone().commit(&saved, "second", None), Err(BUSY));
        drop(guard);
        fs::write(&path, b"other").unwrap();
        assert!(store.commit(&saved, "second", None).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"other");
        assert_eq!(
            fs::read(store.folder().join("settings.json")).unwrap(),
            b"first"
        );
    }

    #[test]
    fn refuses_oversized_invalid_utf8_and_hard_linked_inputs() {
        let (base, store) = store(Profile::Grok);
        let max = "x".repeat(LIMIT);
        store
            .commit(&store.snapshot().unwrap(), &max, None)
            .unwrap();
        let saved = assert_pair(&store, Some(max.as_str()), None);
        let path = store.folder().join("config.toml");
        fs::write(&path, vec![b'x'; LIMIT + 1]).unwrap();
        assert!(matches!(store.snapshot(), Err(SIZE)));
        fs::write(&path, [0xff]).unwrap();
        assert!(store.snapshot().is_err());
        fs::write(&path, b"original").unwrap();
        let alias = base.path().join("alias");
        fs::hard_link(&path, &alias).unwrap();
        assert!(store.snapshot().is_err());
        assert!(store.commit(&saved, "new", None).is_err());
        assert_eq!(fs::read(alias).unwrap(), b"original");
    }

    #[cfg(unix)]
    #[test]
    fn private_modes_and_read_only_destination_are_respected() {
        use std::os::unix::fs::PermissionsExt;
        let (base, codex) = store(Profile::Codex);
        codex
            .commit(&codex.snapshot().unwrap(), "v1", Some("a1"))
            .unwrap();
        codex
            .commit(&codex.snapshot().unwrap(), "v2", Some("a2"))
            .unwrap();
        let previous = codex.folder().join(HISTORY);
        for path in [
            base.path().join("profiles"),
            codex.folder(),
            previous.clone(),
        ] {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        for path in codex
            .paths()
            .into_iter()
            .flatten()
            .chain([previous.join(LOCK)])
        {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let auth = codex.folder().join("auth.json");
        fs::set_permissions(auth, fs::Permissions::from_mode(0o400)).unwrap();
        let current = codex.snapshot().unwrap();
        assert_eq!(codex.commit(&current, "v3", Some("a3")), Err(PERMISSION));
        assert_pair(&codex, Some("v2"), Some("a2"));
    }

    #[cfg(unix)]
    #[test]
    fn never_follow_linked_directories_or_destinations() {
        use std::os::unix::fs::symlink;
        let (base, store) = store(Profile::Claude);
        let outside = tempfile::tempdir().unwrap();
        let initial = store.snapshot().unwrap();
        let profiles = base.path().join("profiles");
        symlink(outside.path(), &profiles).unwrap();
        assert!(store.commit(&initial, "a", None).is_err());
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
        fs::remove_file(profiles).unwrap();
        store.prepare_folders(true).unwrap();
        let target = outside.path().join("untouched");
        fs::write(&target, b"outside").unwrap();
        symlink(&target, store.folder().join("settings.json")).unwrap();
        assert!(store.snapshot().is_err());
        assert!(store.commit(&initial, "b", None).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"outside");
    }
}
