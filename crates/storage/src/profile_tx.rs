//! Transactions for the isolated trial profiles. All names are fixed relative to
//! an existing, caller-supplied root. Never look up a user or a CLI home here.
//!
//! Cooperating readers and writers take the same per-profile lock. Individual
//! replacements are atomic. An editor ignoring the lock can still race the last
//! comparison and rename. A journal reconciles interrupted replacements on
//! reopen. The operating system still exposes each individual rename.

mod recovery;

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
const DESKTOP_DIR: &str = "Claude-3p";
const LIBRARY_DIR: &str = "configLibrary";
/// 隔离预览专用。配置库中的文件名和外部归属记录须引用同一个固定标识。
pub const CLAUDE_DESKTOP_ID: &str = "87a36e3b-99fb-4fc6-9ae3-4876e28b45c1";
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
const OLD_METADATA: usize = 2;
const OLD_GATEWAY: usize = 3;
const OLD_OWNER: usize = 4;
const SLOTS: usize = 5;
const MANIFEST: usize = SLOTS;
const MAIN: usize = MANIFEST + 1;
const AUTH: usize = MAIN + OLD_AUTH;
const METADATA: usize = MAIN + OLD_METADATA;
const GATEWAY: usize = MAIN + OLD_GATEWAY;
const OWNER: usize = MAIN + OLD_OWNER;
const COUNT: usize = MAIN + SLOTS;
type Contents<'a> = [Option<&'a [u8]>; SLOTS];

#[derive(Copy, Clone, Eq, PartialEq)]
pub enum Profile {
    Claude,
    ClaudeDesktop,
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
            Self::ClaudeDesktop => "claude-desktop",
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
            Self::ClaudeDesktop => "claude_desktop_config.json",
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

type FilePin = (Identity, Zeroizing<[u8; 32]>);

/// Opaque in-memory identity of one complete profile and its recovery set.
/// Includes the store and file identities as well as digests. No credential
/// bytes, serialisation, diagnostic formatter or cross-login persistence.
#[derive(Eq, PartialEq)]
pub struct SnapshotPin {
    owner: ConfigStore,
    files: [Option<FilePin>; COUNT],
}
impl Snapshot {
    pub fn pin(&self) -> SnapshotPin {
        SnapshotPin {
            owner: self.owner.clone(),
            files: std::array::from_fn(|n| {
                self.files[n].as_ref().map(|file| {
                    (
                        file.id,
                        Zeroizing::new(Sha256::digest(file.data.as_slice()).into()),
                    )
                })
            }),
        }
    }
    fn content(&self, index: usize) -> Option<&[u8]> {
        self.files[index].as_ref().map(|v| v.data.as_slice())
    }

    fn group(&self, first: usize) -> Contents<'_> {
        std::array::from_fn(|slot| self.content(first + slot))
    }

    fn text(&self, index: usize) -> Option<&str> {
        self.content(index)
            .and_then(|b| std::str::from_utf8(b).ok())
    }

    pub fn main(&self) -> Option<&str> {
        self.text(MAIN)
    }

    pub fn auth(&self) -> Option<&str> {
        self.text(AUTH)
    }

    pub fn desktop(&self) -> Option<&str> {
        if self.owner.kind == Profile::ClaudeDesktop {
            self.main()
        } else {
            None
        }
    }

    pub fn developer(&self) -> Option<&str> {
        if self.owner.kind == Profile::ClaudeDesktop {
            self.auth()
        } else {
            None
        }
    }

    pub fn metadata(&self) -> Option<&str> {
        self.text(METADATA)
    }

    pub fn gateway(&self) -> Option<&str> {
        self.text(GATEWAY)
    }

    pub fn owner(&self) -> Option<&str> {
        self.text(OWNER)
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

// Existing v1 manifests always include two slots, even for one-file profiles.
// Desktop adds three slots under a new profile name. Never hash the added
// absences into a legacy profile, or its existing backups become unreadable.
fn manifest(kind: Profile, files: Contents<'_>) -> String {
    let mut hash = Sha256::new();
    hash.update(MAGIC);
    hash.update(kind.name().as_bytes());
    let count = if kind == Profile::ClaudeDesktop {
        SLOTS
    } else {
        2
    };
    for value in files.into_iter().take(count) {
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

    /// 仅供预览记录归属。此处不创建、读取或信任任何文件。
    pub fn desktop_directory(&self) -> Result<PathBuf> {
        if self.kind != Profile::ClaudeDesktop {
            return Err("所选工具没有 Claude Desktop 试用配置目录。");
        }
        Ok(self.folder().join(DESKTOP_DIR))
    }

    fn paths(&self) -> [Option<PathBuf>; COUNT] {
        let folder = self.folder();
        let previous = folder.join(HISTORY);
        let mut paths = std::array::from_fn(|_| None);
        paths[MANIFEST] = Some(previous.join("manifest"));
        for (first, root) in [(OLD_MAIN, previous), (MAIN, folder)] {
            if self.kind == Profile::ClaudeDesktop {
                let desktop = root.join(DESKTOP_DIR);
                let library = desktop.join(LIBRARY_DIR);
                paths[first] = Some(desktop.join(self.kind.main()));
                paths[first + OLD_AUTH] = Some(desktop.join("developer_settings.json"));
                paths[first + OLD_METADATA] = Some(library.join("_meta.json"));
                paths[first + OLD_GATEWAY] =
                    Some(library.join(format!("{CLAUDE_DESKTOP_ID}.json")));
                paths[first + OLD_OWNER] = Some(root.join(".owner.json"));
            } else {
                paths[first] = Some(root.join(self.kind.main()));
                if self.kind == Profile::Codex {
                    paths[first + OLD_AUTH] = Some(root.join("auth.json"));
                }
            }
        }
        paths
    }

    // Missing subdirectories are a valid empty or partial profile. Validate
    // each existing component before looking underneath it. Only a writer
    // holding the per-profile lock may create the missing directories.
    fn available_paths(&self, history: bool, create: bool) -> Result<[Option<PathBuf>; COUNT]> {
        let mut paths = self.paths();
        if !history {
            paths[..MAIN].fill(None);
        }
        if self.kind == Profile::ClaudeDesktop {
            let folder = self.folder();
            for (first, root) in [(OLD_MAIN, folder.join(HISTORY)), (MAIN, folder)] {
                if first == OLD_MAIN && !history {
                    continue;
                }
                let desktop = root.join(DESKTOP_DIR);
                if !directory(&desktop, create)? {
                    paths[first..first + OLD_OWNER].fill(None);
                } else if !directory(&desktop.join(LIBRARY_DIR), create)? {
                    paths[first + OLD_METADATA..first + OLD_OWNER].fill(None);
                }
            }
        }
        Ok(paths)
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
        if history {
            recovery::recover(self, guard.as_ref())?;
        }
        for (index, path) in self
            .available_paths(history, false)?
            .into_iter()
            .enumerate()
        {
            if let Some(path) = path {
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
        let backup = snapshot.group(OLD_MAIN);
        match snapshot.content(MANIFEST) {
            Some(bytes) if bytes == manifest(self.kind, backup).as_bytes() => {}
            None if backup.iter().all(Option::is_none) => {}
            _ => return Err(BAD_BACKUP),
        }
        Ok(snapshot)
    }

    pub fn commit(&self, expected: &Snapshot, main: &str, auth: Option<&str>) -> Result<()> {
        self.commit_if(expected, main, auth, || true)
    }

    /// A revoked installation may finish its download, but must not change
    /// any profile. Recheck under the lock before publishing every file.
    pub fn commit_if(
        &self,
        expected: &Snapshot,
        main: &str,
        auth: Option<&str>,
        current: impl Fn() -> bool,
    ) -> Result<()> {
        if !current() {
            return Err(CONFLICT);
        }
        if self.kind == Profile::ClaudeDesktop || auth.is_some() != (self.kind == Profile::Codex) {
            return Err("试用配置文件数量与所选工具不匹配。");
        }
        self.transact(
            expected,
            [
                Some(main.as_bytes()),
                auth.map(str::as_bytes),
                None,
                None,
                None,
            ],
            |_| if current() { Ok(()) } else { Err(CONFLICT) },
        )
    }

    /// 五份预览文件必须一起提交，归属信息始终放在客户端目录外。
    pub fn commit_desktop(
        &self,
        expected: &Snapshot,
        desktop: &str,
        developer: &str,
        metadata: &str,
        gateway: &str,
        owner: &str,
    ) -> Result<()> {
        if self.kind != Profile::ClaudeDesktop {
            return Err("只能在 Claude Desktop 试用配置中保存这五份文件。");
        }
        let files = [desktop, developer, metadata, gateway, owner];
        self.transact(
            expected,
            files.map(|text| Some(text.as_bytes())),
            |_| Ok(()),
        )
    }

    pub fn restore(&self, expected: &Snapshot) -> Result<()> {
        if !expected.has_backup() {
            return Err("当前没有可恢复的试用配置备份。");
        }
        self.transact(expected, expected.group(OLD_MAIN), |_| Ok(()))
    }

    fn transact(
        &self,
        expected: &Snapshot,
        next: Contents<'_>,
        mut before_write: impl FnMut(usize) -> Result<()>,
    ) -> Result<()> {
        if next.iter().flatten().any(|value| value.len() > LIMIT) {
            return Err(SIZE);
        }
        if self != &expected.owner || &self.snapshot()? != expected {
            return Err(CONFLICT);
        }
        let current = expected.group(MAIN);
        if current == next {
            return Ok(());
        }
        self.prepare_folders(true)?;
        let previous = self.folder().join(HISTORY);
        directory(&previous, true)?;
        let guard = Guard::acquire(previous.join(LOCK), true)?.ok_or(BUSY)?;
        recovery::recover(self, Some(&guard))?;
        let record = manifest(self.kind, current);
        let mut target = [None; COUNT];
        target[..MANIFEST].copy_from_slice(&current);
        target[MANIFEST] = Some(record.as_bytes());
        target[MAIN..].copy_from_slice(&next);
        let mut changes = Vec::new();
        for (index, path) in self.available_paths(true, true)?.into_iter().enumerate() {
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
        let journal = recovery::begin(self, &guard, &changes)?;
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
            for change in changes.iter_mut().rev().filter(|step| step.applied) {
                // Stop at the first failure so the applied changes still
                // form a prefix. A failed rename must keep its inverse.
                if let Some(file) = &mut change.reverse {
                    file.disable_cleanup(true);
                }
                if guard.check().is_err()
                    || replace(&change.path, change.to, change.reverse.take()).is_err()
                {
                    for step in &mut changes {
                        for file in step.forward.iter_mut().chain(&mut step.reverse) {
                            file.disable_cleanup(true);
                        }
                    }
                    return Err(INCOMPLETE);
                }
            }
            drop(changes);
            journal.finish(&guard)?;
            return Err(error);
        }
        drop(changes);
        journal.finish(&guard)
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
            change.reverse = Some(recovery::stage_change(&change.path, data)?);
        }
        change.to = if let Some(data) = bytes {
            let file = recovery::stage_change(&change.path, data)?;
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
    fn existing_two_slot_manifests_round_trip_byte_for_byte_for_all_old_profiles() {
        // Pre-desktop v1 fixtures. Their bytes must not be derived by the
        // new manifest code, or a change to its format would pass unnoticed.
        for (kind, folder, name, digest) in [
            (
                Profile::Claude,
                "claude",
                "settings.json",
                "2db0ca63d0ef61819f69d0fdfd3381cf8ab430168403a705ba43bef47d9d818c",
            ),
            (
                Profile::Codex,
                "codex",
                "config.toml",
                "a7419e965fe2a377dd12a1dde3dd9fcf6b1ff26da832116a0685a42e2db476bd",
            ),
            (
                Profile::Grok,
                "grok",
                "config.toml",
                "ccba6474babddad93062c8b6c3a493df5298134d199c690cac56acdea6098a98",
            ),
            (
                Profile::Antigravity,
                "antigravity",
                "config.json",
                "e42a6f822f2ac9a6826d95a95ebd9c8e6db454929ead4d66159a71c1bbde35d8",
            ),
            (
                Profile::WorkBuddy,
                "workbuddy",
                "models.json",
                "72a39a946e5ca8c8a383920cf176854d4b9b5bb4374374644cd73f05a5fed323",
            ),
            (
                Profile::WorkBuddyInternational,
                "workbuddy-ai",
                "models.json",
                "6132161daaf3145a4e52d47c10c28567ff5091584bbc32a8b20d4d0128b0c977",
            ),
        ] {
            let (base, profile) = store(kind);
            let auth = (kind == Profile::Codex).then_some("after-2");
            profile
                .commit(&profile.snapshot().unwrap(), "after-1", auth)
                .unwrap();
            let previous = base.path().join("profiles").join(folder).join(".previous");
            fs::write(previous.join(name), b"before-1").unwrap();
            if auth.is_some() {
                fs::write(previous.join("auth.json"), b"before-2").unwrap();
            }
            let marker = format!("XM-TRIAL-BACKUP-1\n{digest}");
            fs::write(previous.join("manifest"), marker.as_bytes()).unwrap();
            let current = assert_pair(&profile, Some("after-1"), auth);
            assert!(current.desktop().is_none() && current.developer().is_none());
            profile.restore(&current).unwrap();
            let old = assert_pair(&profile, Some("before-1"), auth.map(|_| "before-2"));
            profile.restore(&old).unwrap();
            assert_pair(&profile, Some("after-1"), auth);
            assert_eq!(
                fs::read(previous.join("manifest")).unwrap(),
                marker.as_bytes()
            );
        }
    }

    const DESKTOP_FILES: [&str; SLOTS] = ["desktop", "developer", "metadata", "gateway", "owner"];

    fn save_desktop(store: &ConfigStore, expected: &Snapshot, files: [&str; SLOTS]) -> Result<()> {
        let [desktop, developer, metadata, gateway, owner] = files;
        store.commit_desktop(expected, desktop, developer, metadata, gateway, owner)
    }

    fn desktop_files(snapshot: &Snapshot) -> [Option<&str>; SLOTS] {
        [
            snapshot.desktop(),
            snapshot.developer(),
            snapshot.metadata(),
            snapshot.gateway(),
            snapshot.owner(),
        ]
    }

    #[test]
    fn desktop_inspection_and_invalid_changes_never_create_nested_directories() {
        let (base, desktop) = store(Profile::ClaudeDesktop);
        let dir = desktop.desktop_directory().unwrap();
        assert_eq!(
            dir,
            base.path()
                .join("profiles")
                .join("claude-desktop")
                .join("Claude-3p")
        );
        let empty = desktop.snapshot().unwrap();
        assert_eq!(desktop_files(&empty), [None; SLOTS]);
        assert!(desktop.commit(&empty, "x", None).is_err());
        assert!(desktop.commit(&empty, "x", Some("y")).is_err());
        let large = "x".repeat(LIMIT + 1);
        for slot in 0..SLOTS {
            let mut values = DESKTOP_FILES;
            values[slot] = &large;
            assert_eq!(save_desktop(&desktop, &empty, values), Err(SIZE));
        }
        let cli = ConfigStore::new(base.path().to_owned(), Profile::Claude);
        let initial = cli.snapshot().unwrap();
        assert!(cli.desktop_directory().is_err());
        assert!(save_desktop(&cli, &initial, DESKTOP_FILES).is_err());
        assert_eq!(
            save_desktop(&desktop, &initial, DESKTOP_FILES),
            Err(CONFLICT)
        );
        assert_eq!(fs::read_dir(base.path()).unwrap().count(), 0);
        desktop.prepare_folders(true).unwrap();
        assert!(desktop.snapshot().unwrap() == empty);
        assert!(!dir.exists());
        fs::write(&dir, b"not a directory").unwrap();
        assert!(desktop.snapshot().is_err());
        assert!(save_desktop(&desktop, &empty, DESKTOP_FILES).is_err());
        assert_eq!(fs::read(&dir).unwrap(), b"not a directory");
    }

    #[test]
    fn desktop_restores_the_partial_initial_layout_without_adopting_unrelated_files() {
        let (_base, desktop) = store(Profile::ClaudeDesktop);
        desktop.prepare_folders(true).unwrap();
        let dir = desktop.desktop_directory().unwrap();
        directory(&dir, true).unwrap();
        let library = dir.join("configLibrary");
        fs::write(dir.join("developer_settings.json"), b"").unwrap();
        fs::write(desktop.folder().join(".owner.json"), b"existing").unwrap();
        let partial = desktop.snapshot().unwrap();
        assert_eq!(
            desktop_files(&partial),
            [None, Some(""), None, None, Some("existing")]
        );
        assert!(!library.exists());
        assert!(!desktop.folder().join(HISTORY).exists());
        directory(&library, true).unwrap();
        let unrelated = library.join("00112233-4455-4677-8899-aabbccddeeff.json");
        fs::write(&unrelated, b"user").unwrap();
        save_desktop(&desktop, &partial, DESKTOP_FILES).unwrap();
        let saved = desktop.snapshot().unwrap();
        assert_eq!(desktop_files(&saved), DESKTOP_FILES.map(Some));
        assert_eq!(saved.main(), saved.desktop());
        assert_eq!(saved.auth(), saved.developer());
        let files = [
            dir.join("claude_desktop_config.json"),
            dir.join("developer_settings.json"),
            library.join("_meta.json"),
            library.join(format!("{CLAUDE_DESKTOP_ID}.json")),
            desktop.folder().join(".owner.json"),
        ];
        for (path, contents) in files.iter().zip(DESKTOP_FILES) {
            assert_eq!(fs::read(path).unwrap(), contents.as_bytes());
        }
        save_desktop(&desktop, &saved, DESKTOP_FILES).unwrap();
        assert!(desktop.snapshot().unwrap() == saved);
        desktop.restore(&saved).unwrap();
        let restored = desktop.snapshot().unwrap();
        assert_eq!(desktop_files(&restored), desktop_files(&partial));
        assert!(!files[0].exists() && !files[2].exists() && !files[3].exists());
        desktop.restore(&restored).unwrap();
        assert_eq!(
            desktop_files(&desktop.snapshot().unwrap()),
            DESKTOP_FILES.map(Some)
        );
        assert_eq!(fs::read(unrelated).unwrap(), b"user");
    }

    #[test]
    fn desktop_checks_every_backup_and_current_slot_before_writing() {
        let (_base, desktop) = store(Profile::ClaudeDesktop);
        save_desktop(&desktop, &desktop.snapshot().unwrap(), DESKTOP_FILES).unwrap();
        save_desktop(&desktop, &desktop.snapshot().unwrap(), ["new"; SLOTS]).unwrap();
        let saved = desktop.snapshot().unwrap();
        let paths = desktop.paths();
        for (slot, original) in DESKTOP_FILES.into_iter().enumerate() {
            let current = paths[MAIN + slot].as_ref().unwrap();
            fs::write(current, b"edited").unwrap();
            assert_eq!(desktop.restore(&saved), Err(CONFLICT));
            assert_eq!(fs::read(current).unwrap(), b"edited");
            fs::write(current, b"new").unwrap();
            let backup = paths[OLD_MAIN + slot].as_ref().unwrap();
            fs::write(backup, b"edited").unwrap();
            assert!(matches!(desktop.snapshot(), Err(BAD_BACKUP)));
            assert_eq!(desktop.restore(&saved), Err(BAD_BACKUP));
            fs::write(backup, original).unwrap();
        }
        assert!(desktop.snapshot().unwrap() == saved);
    }

    #[test]
    fn desktop_final_write_failure_reverts_both_five_file_sets() {
        let (_base, desktop) = store(Profile::ClaudeDesktop);
        save_desktop(&desktop, &desktop.snapshot().unwrap(), DESKTOP_FILES).unwrap();
        save_desktop(&desktop, &desktop.snapshot().unwrap(), ["second"; SLOTS]).unwrap();
        let saved = desktop.snapshot().unwrap();
        let result = desktop.transact(&saved, [Some(b"third"); SLOTS], |index| {
            if index == OWNER {
                return Err(IO);
            }
            Ok(())
        });
        assert_eq!(result, Err(IO));
        let restored = desktop.snapshot().unwrap();
        assert_eq!(desktop_files(&restored), [Some("second"); SLOTS]);
        desktop.restore(&restored).unwrap();
        assert_eq!(
            desktop_files(&desktop.snapshot().unwrap()),
            DESKTOP_FILES.map(Some)
        );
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
        let result = codex.transact(
            &expected,
            [Some(b"v3"), Some(b"a3"), None, None, None],
            |index| {
                if index == AUTH {
                    reached_auth = true;
                    assert_eq!(fs::read(codex.folder().join("config.toml")).unwrap(), b"v3");
                    assert_eq!(fs::read(codex.folder().join("auth.json")).unwrap(), b"a2");
                    return Err(IO);
                }
                Ok(())
            },
        );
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
            codex.transact(&saved, [None; SLOTS], |index| {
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
        let result = codex.transact(
            &saved,
            [Some(b"v2"), Some(b"a2"), None, None, None],
            |index| {
                if index == AUTH {
                    fs::write(codex.folder().join("config.toml"), b"external").unwrap();
                    return Err(IO);
                }
                Ok(())
            },
        );
        assert_eq!(result, Err(INCOMPLETE));
        let previous = codex.folder().join(HISTORY);
        let main = codex.folder().join("config.toml");
        assert!(codex.snapshot().is_err());
        assert_eq!(fs::read(&main).unwrap(), b"external");
        assert_eq!(fs::read(previous.join("config.toml")).unwrap(), b"v1");
        assert_eq!(fs::read(previous.join("auth.json")).unwrap(), b"a1");
        // Once the external writer restores the exact in-flight contents
        // in place, the journal can safely finish the interrupted rollback.
        fs::write(main, b"v2").unwrap();
        assert_pair(&codex, Some("v1"), Some("a1"));
        assert!(codex.snapshot().unwrap().has_backup());
        codex.restore(&codex.snapshot().unwrap()).unwrap();
        assert_pair(&codex, None, None);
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
