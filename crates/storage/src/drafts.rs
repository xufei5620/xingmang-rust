//! Private recovery copies. Only a previously observed version can be replaced or removed.

#![forbid(unsafe_code)]

use super::{MAX_BYTES, MAX_DIRECTORY_ENTRIES, Result, StorageError, install, local, stage};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

const FOLDER: &str = "XingmangRust-Recovery-v1";
const LOCK: &str = ".recovery.lock";
const MAGIC: &str = "XM-CANVAS-RECOVERY-1\n";
const ID_LEN: usize = 20;
const MAX_DRAFTS: usize = 48;
const MAX_TOTAL: u64 = 256 * 1024 * 1024;

#[derive(Clone)]
pub struct Drafts {
    directory: PathBuf,
}

#[derive(Clone, Eq, PartialEq)]
pub struct Draft {
    path: PathBuf,
    id: String,
    identity: (u64, u64),
    pub modified: SystemTime,
    pub bytes: u64,
}

impl fmt::Debug for Draft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Draft")
            .field("id", &self.id)
            .field("modified", &self.modified)
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

impl Draft {
    pub fn id(&self) -> &str {
        &self.id
    }

    fn inspect(path: PathBuf, id: String, file: &File) -> Result<Self> {
        let identity = local::identity(file)?;
        let metadata = file.metadata()?;
        Ok(Self {
            path,
            id,
            identity,
            modified: metadata.modified()?,
            bytes: metadata.len(),
        })
    }
}

/// Clones share the same locked handle. A crash or the last drop releases it.
#[derive(Clone)]
pub struct Active {
    draft: Draft,
    file: Arc<Mutex<Option<File>>>,
    digest: [u8; 32],
}

impl Active {
    pub fn id(&self) -> &str {
        self.draft.id()
    }
}

impl fmt::Debug for Active {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Active")
            .field("id", &self.id())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy)]
enum WriteMode<'a> {
    Ordinary(Option<&'a Draft>),
    Protected(Option<&'a Active>),
}

fn try_exclusive(file: &File) -> Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

// A per-directory random prefix distinguishes our drafts from unrelated .xmcanvas
// files. Neither this marker nor the draft names contain a title or source path.
struct Locked {
    _file: File,
    prefix: String,
}

fn valid_id(id: &str) -> bool {
    id.len() == ID_LEN && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn random_id(directory: &Path) -> Result<String> {
    let temp = tempfile::Builder::new()
        .prefix("")
        .rand_bytes(ID_LEN)
        .tempfile_in(directory)?;
    temp.path()
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|id| valid_id(id))
        .map(str::to_owned)
        .ok_or(StorageError::InvalidPath)
}

fn stale(error: StorageError) -> StorageError {
    match error {
        StorageError::Io(e) if e.kind() == io::ErrorKind::NotFound => StorageError::Conflict,
        other => other,
    }
}

fn check_capacity(others: &[Draft], incoming: usize) -> Result<()> {
    let total = others.iter().fold(incoming as u64, |sum, entry| {
        sum.saturating_add(entry.bytes)
    });
    if others.len() >= MAX_DRAFTS || total > MAX_TOTAL {
        return Err(StorageError::DraftCapacity);
    }
    Ok(())
}

impl Drafts {
    pub fn new(base: PathBuf) -> Self {
        Self {
            directory: base.join(FOLDER),
        }
    }

    fn lock(&self, create: bool) -> Result<Option<Locked>> {
        local::parent(&self.directory)?;
        match fs::symlink_metadata(&self.directory) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                #[cfg(unix)]
                let builder = {
                    use std::os::unix::fs::DirBuilderExt;
                    let mut builder = fs::DirBuilder::new();
                    builder.mode(0o700);
                    builder
                };
                #[cfg(not(unix))]
                let builder = fs::DirBuilder::new();
                match builder.create(&self.directory) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e.into()),
                }
            }
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
        local::check_directory(&self.directory)?;
        let path = self.directory.join(LOCK);
        if !local::exists(&path)? {
            if !create {
                return Ok(None);
            }
            let marker = format!("{MAGIC}{}", random_id(&self.directory)?);
            match install(stage(&path, marker.as_bytes())?, &path, false) {
                Ok(_) | Err(StorageError::AlreadyExists) => {}
                Err(error) => return Err(error),
            }
        }
        let file = local::open(&path, false)?;
        file.try_lock().map_err(|_| StorageError::Conflict)?;
        if local::identity(&file)? != local::identity(&local::open(&path, false)?)? {
            return Err(StorageError::Conflict);
        }
        let bytes = local::contents(&file, MAGIC.len() + ID_LEN)?;
        let namespace = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|text| text.strip_prefix(MAGIC))
            .filter(|id| valid_id(id))
            .ok_or(StorageError::InvalidPath)?;
        Ok(Some(Locked {
            _file: file,
            prefix: format!("draft-{namespace}-"),
        }))
    }

    fn scan(&self, locked: &Locked, limit: usize, hide_active: bool) -> Result<Vec<Draft>> {
        let mut entries = Vec::new();
        let mut seen = 0;
        for item in fs::read_dir(&self.directory)? {
            let item = item?;
            let name = item.file_name();
            if name == LOCK {
                continue;
            }
            seen += 1;
            if seen > limit {
                // A partial inventory cannot safely authorize a new write.
                return Err(StorageError::DraftCapacity);
            }
            let Some(id) = name
                .to_str()
                .and_then(|s| s.strip_prefix(&locked.prefix))
                .and_then(|s| s.strip_suffix(".xmcanvas"))
                .filter(|id| valid_id(id))
            else {
                continue;
            };
            let path = item.path();
            let file = match local::open(&path, false) {
                Ok(file) => file,
                Err(StorageError::InvalidPath) => continue,
                Err(error) => return Err(error),
            };
            if hide_active && !try_exclusive(&file)? {
                continue;
            }
            entries.push(Draft::inspect(path, id.to_owned(), &file)?);
        }
        local::check_directory(&self.directory)?;
        Ok(entries)
    }

    pub fn list(&self) -> Result<Vec<Draft>> {
        let Some(locked) = self.lock(false)? else {
            return Ok(Vec::new());
        };
        let mut drafts = self.scan(&locked, MAX_DIRECTORY_ENTRIES, true)?;
        drafts.retain(|draft| (1..=MAX_BYTES as u64).contains(&draft.bytes));
        drafts.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.id.cmp(&b.id)));
        Ok(drafts)
    }

    fn current(&self, locked: &Locked, draft: &Draft) -> Result<File> {
        let name = format!("{}{}.xmcanvas", locked.prefix, draft.id);
        if self.directory.join(name) != draft.path {
            return Err(StorageError::InvalidPath);
        }
        let file = local::open(&draft.path, false).map_err(stale)?;
        if Draft::inspect(draft.path.clone(), draft.id.clone(), &file)? != *draft {
            return Err(StorageError::Conflict);
        }
        Ok(file)
    }

    fn exclusive(&self, locked: &Locked, draft: &Draft) -> Result<File> {
        let file = self.current(locked, draft)?;
        if !try_exclusive(&file)? {
            return Err(StorageError::Conflict);
        }
        Ok(file)
    }

    fn verify_active(&self, locked: &Locked, active: &Active, handle: &File) -> Result<()> {
        // A fresh handle has its own read offset. Never seek the shared handle.
        let file = self.current(locked, &active.draft)?;
        let digest: [u8; 32] = Sha256::digest(local::contents(&file, MAX_BYTES)?).into();
        if digest != active.digest || local::identity(handle)? != active.draft.identity {
            return Err(StorageError::Conflict);
        }
        self.current(locked, &active.draft)?;
        Ok(())
    }

    // Windows can refuse an atomic replacement while any handle to its
    // destination remains open. Hold the directory lock across the entire
    // handoff so no cooperating window can claim the released entry.
    fn change<T>(
        &self,
        locked: &Locked,
        mode: WriteMode<'_>,
        operation: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        match mode {
            WriteMode::Ordinary(Some(old)) => {
                drop(self.exclusive(locked, old)?);
                operation()
            }
            WriteMode::Protected(Some(owner)) => {
                let mut lease = owner.file.lock().map_err(|_| StorageError::Conflict)?;
                self.verify_active(locked, owner, lease.as_ref().ok_or(StorageError::Conflict)?)?;
                drop(lease.take());
                let result = operation();
                if result.is_err()
                    && let Ok(handle) = self.current(locked, &owner.draft)
                    && handle.try_lock_shared().is_ok()
                {
                    *lease = Some(handle);
                }
                result
            }
            _ => operation(),
        }
    }

    pub fn read(&self, draft: &Draft) -> Result<Vec<u8>> {
        let locked = self.lock(false)?.ok_or(StorageError::Conflict)?;
        let file = self.current(&locked, draft)?;
        let bytes = local::contents(&file, MAX_BYTES)?;
        self.current(&locked, draft)?;
        Ok(bytes)
    }

    pub fn put(&self, previous: Option<&Draft>, bytes: &[u8]) -> Result<Draft> {
        self.write(WriteMode::Ordinary(previous), bytes)
            .map(|(draft, _)| draft)
    }

    pub fn protect(&self, previous: Option<&Active>, bytes: &[u8]) -> Result<Active> {
        let (draft, file) = self.write(WriteMode::Protected(previous), bytes)?;
        Ok(Active {
            draft,
            file: Arc::new(Mutex::new(Some(file))),
            digest: Sha256::digest(bytes).into(),
        })
    }

    fn write(&self, mode: WriteMode<'_>, bytes: &[u8]) -> Result<(Draft, File)> {
        let previous = match mode {
            WriteMode::Ordinary(old) => old,
            WriteMode::Protected(old) => old.map(|owner| &owner.draft),
        };
        if bytes.is_empty() {
            return Err(StorageError::Empty);
        }
        if bytes.len() > MAX_BYTES {
            return Err(StorageError::TooLarge(MAX_BYTES));
        }
        let locked = self
            .lock(previous.is_none())?
            .ok_or(StorageError::Conflict)?;
        // Quotas include every protected document even though discovery hides them.
        let mut entries = self.scan(&locked, MAX_DIRECTORY_ENTRIES, false)?;
        if let Some(old) = previous {
            let index = entries
                .iter()
                .position(|entry| entry == old)
                .ok_or(StorageError::Conflict)?;
            entries.swap_remove(index);
        }
        check_capacity(&entries, bytes.len())?;
        let id = match previous {
            Some(old) => old.id.clone(),
            None => random_id(&self.directory)?,
        };
        let path = self
            .directory
            .join(format!("{}{}.xmcanvas", locked.prefix, id));
        let next = stage(&path, bytes)?;
        let installed = self.change(&locked, mode, || install(next, &path, previous.is_some()))?;
        let identity = local::identity(&installed)?;
        // Windows can defer the last-write timestamp until the writer closes.
        drop(installed);
        let file = local::open(&path, false)?;
        // Lock this revision before releasing the directory lock.
        if matches!(mode, WriteMode::Protected(_)) {
            file.try_lock_shared().map_err(|_| StorageError::Conflict)?;
        }
        let saved = Draft::inspect(path, id, &file)?;
        if saved.identity != identity || saved.bytes != bytes.len() as u64 {
            return Err(StorageError::Conflict);
        }
        Ok((saved, file))
    }

    pub fn discard(&self, draft: &Draft) -> Result<()> {
        let locked = self.lock(false)?.ok_or(StorageError::Conflict)?;
        self.change(&locked, WriteMode::Ordinary(Some(draft)), || {
            fs::remove_file(&draft.path).map_err(|e| stale(e.into()))
        })
    }

    pub fn clear(&self, active: &Active) -> Result<()> {
        let locked = self.lock(false)?.ok_or(StorageError::Conflict)?;
        self.change(&locked, WriteMode::Protected(Some(active)), || {
            fs::remove_file(&active.draft.path).map_err(|e| stale(e.into()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Drafts) {
        let base = tempfile::tempdir().unwrap();
        let drafts = Drafts::new(base.path().to_owned());
        (base, drafts)
    }

    #[test]
    fn active_drafts_stay_hidden_and_protected_until_the_last_clone_drops() {
        let (base, drafts) = store();
        let other = Drafts::new(base.path().to_owned());
        let active = drafts.protect(None, b"editing").unwrap();
        let snapshot = active.draft.clone();
        let held = active.clone();
        drop(active);
        assert!(other.list().unwrap().is_empty());
        assert_eq!(other.read(&snapshot).unwrap(), b"editing");
        assert!(matches!(
            other.discard(&snapshot),
            Err(StorageError::Conflict)
        ));
        assert!(matches!(
            other.put(Some(&snapshot), b"overwrite"),
            Err(StorageError::Conflict)
        ));
        assert!(!format!("{held:?}").contains(FOLDER));
        drop(held);
        let reopened = Drafts::new(base.path().to_owned());
        assert_eq!(reopened.list().unwrap(), std::slice::from_ref(&snapshot));
        assert_eq!(reopened.read(&snapshot).unwrap(), b"editing");
        reopened.discard(&snapshot).unwrap();
    }

    #[test]
    fn active_updates_preserve_id_and_old_owners_cannot_clear_or_recreate() {
        let (_base, drafts) = store();
        let old = drafts.protect(None, b"first").unwrap();
        let current = drafts.protect(Some(&old), b"other").unwrap();
        assert_eq!(current.id(), old.id());
        assert!(drafts.list().unwrap().is_empty());
        assert!(drafts.clear(&old).is_err());
        assert!(drafts.protect(Some(&old), b"stale").is_err());
        drop(old);
        assert_eq!(drafts.read(&current.draft).unwrap(), b"other");
        assert!(drafts.discard(&current.draft).is_err());
        drafts.clear(&current).unwrap();
        assert!(drafts.clear(&current).is_err());
        assert!(drafts.protect(Some(&current), b"revive").is_err());
        drop(current);
        assert!(drafts.list().unwrap().is_empty());
    }

    #[test]
    fn failed_replacement_reacquires_the_old_revision_and_permits_retry() {
        let (_base, drafts) = store();
        let active = drafts.protect(None, b"last good").unwrap();
        {
            let locked = drafts.lock(false).unwrap().unwrap();
            let attempt = drafts.change(&locked, WriteMode::Protected(Some(&active)), || {
                Err::<(), _>(StorageError::Conflict)
            });
            assert!(attempt.is_err());
        }
        assert!(drafts.list().unwrap().is_empty());
        assert_eq!(drafts.read(&active.draft).unwrap(), b"last good");
        let updated = drafts.protect(Some(&active), b"retry").unwrap();
        assert_eq!(drafts.read(&updated.draft).unwrap(), b"retry");
    }

    #[test]
    fn hidden_drafts_count_towards_the_limit_and_can_still_be_updated() {
        let (_base, drafts) = store();
        let owner = drafts.protect(None, b"open").unwrap();
        {
            let locked = drafts.lock(false).unwrap().unwrap();
            for i in 1..MAX_DRAFTS {
                let name = format!("{}{i:020}.xmcanvas", locked.prefix);
                fs::write(drafts.directory.join(name), b"d").unwrap();
            }
        }
        assert_eq!(drafts.list().unwrap().len(), MAX_DRAFTS - 1);
        assert!(matches!(
            drafts.put(None, b"more"),
            Err(StorageError::DraftCapacity)
        ));
        assert!(matches!(
            drafts.protect(None, b"more"),
            Err(StorageError::DraftCapacity)
        ));
        let latest = drafts.protect(Some(&owner), b"updated").unwrap();
        assert_eq!(drafts.list().unwrap().len(), MAX_DRAFTS - 1);
        drop(latest);
        assert_eq!(drafts.list().unwrap().len(), MAX_DRAFTS);
    }

    #[cfg(unix)]
    #[test]
    fn active_digest_rejects_in_place_edits_with_preserved_size_and_time() {
        let (_base, drafts) = store();
        let active = drafts.protect(None, b"mine").unwrap();
        let path = &active.draft.path;
        fs::write(path, b"user").unwrap();
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(active.draft.modified)
            .unwrap();
        assert_eq!(drafts.read(&active.draft).unwrap(), b"user");
        assert!(matches!(
            drafts.protect(Some(&active), b"new"),
            Err(StorageError::Conflict)
        ));
        assert!(matches!(drafts.clear(&active), Err(StorageError::Conflict)));
        assert_eq!(fs::read(path).unwrap(), b"user");
        fs::remove_file(path).unwrap();
        assert!(drafts.protect(Some(&active), b"revive").is_err());
        assert!(drafts.clear(&active).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn discovery_and_invalid_writes_do_not_create_anything() {
        let (_base, drafts) = store();
        assert!(drafts.list().unwrap().is_empty());
        assert!(matches!(drafts.put(None, &[]), Err(StorageError::Empty)));
        assert!(matches!(
            drafts.put(None, &vec![0; MAX_BYTES + 1]),
            Err(StorageError::TooLarge(MAX_BYTES))
        ));
        assert!(!drafts.directory.exists());
        fs::write(&drafts.directory, b"unrelated").unwrap();
        assert!(drafts.list().is_err());
        assert!(drafts.put(None, b"test").is_err());
        assert_eq!(fs::read(&drafts.directory).unwrap(), b"unrelated");
    }

    #[test]
    fn replacement_preserves_id_and_invalidates_old_handles_across_restarts() {
        let (base, drafts) = store();
        let old = drafts.put(None, b"first").unwrap();
        assert!(valid_id(old.id()));
        assert!(!format!("{old:?}").contains(FOLDER));
        assert_eq!(fs::read(&old.path).unwrap(), b"first");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&drafts.directory)
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        let reopened = Drafts::new(base.path().to_owned());
        assert_eq!(reopened.list().unwrap(), std::slice::from_ref(&old));
        let new = reopened.put(Some(&old), b"other").unwrap();
        assert_eq!(old.id(), new.id());
        assert_ne!(old, new);
        assert!(matches!(drafts.read(&old), Err(StorageError::Conflict)));
        assert!(matches!(drafts.discard(&old), Err(StorageError::Conflict)));
        assert!(matches!(
            drafts.put(Some(&old), b"stale"),
            Err(StorageError::Conflict)
        ));
        assert_eq!(drafts.read(&new).unwrap(), b"other");
        drafts.discard(&new).unwrap();
        assert!(reopened.list().unwrap().is_empty());
        assert!(drafts.discard(&new).is_err());
        assert!(drafts.put(Some(&new), b"revive").is_err());
    }

    #[test]
    fn rejects_cross_directory_handles_and_replaced_files_even_with_same_timestamp() {
        let (_base, drafts) = store();
        let (_other_base, other) = store();
        let draft = drafts.put(None, b"mine").unwrap();
        other.put(None, b"other").unwrap();
        assert!(other.read(&draft).is_err());
        assert!(other.put(Some(&draft), b"changed").is_err());
        assert!(other.discard(&draft).is_err());
        let next = stage(&draft.path, b"user").unwrap();
        next.as_file().set_modified(draft.modified).unwrap();
        install(next, &draft.path, true).unwrap();
        assert!(drafts.read(&draft).is_err());
        assert!(drafts.put(Some(&draft), b"changed").is_err());
        assert!(drafts.discard(&draft).is_err());
        assert_eq!(fs::read(&draft.path).unwrap(), b"user");
    }

    #[test]
    fn ignore_unrelated_files_but_count_them_towards_scan_limit_and_check_lock() {
        let (_base, drafts) = store();
        let first = drafts.put(None, b"a").unwrap();
        let unrelated = drafts.directory.join("my-project.xmcanvas");
        fs::write(&unrelated, b"untouched").unwrap();
        {
            let locked = drafts.lock(false).unwrap().unwrap();
            assert!(matches!(
                drafts.clone().discard(&first),
                Err(StorageError::Conflict)
            ));
            assert!(matches!(
                drafts.scan(&locked, 1, true),
                Err(StorageError::DraftCapacity)
            ));
            assert_eq!(drafts.scan(&locked, 2, true).unwrap(), [first]);
        }
        fs::write(drafts.directory.join(LOCK), b"unrelated").unwrap();
        assert!(drafts.put(None, b"no").is_err());
        assert_eq!(fs::read(drafts.directory.join(LOCK)).unwrap(), b"unrelated");
        assert_eq!(fs::read(unrelated).unwrap(), b"untouched");
    }

    #[test]
    fn newest_first_and_full_directory_allows_updates_but_never_evicts() {
        let (_base, drafts) = store();
        let first = drafts.put(None, b"old").unwrap();
        File::options()
            .write(true)
            .open(&first.path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000))
            .unwrap();
        let newer = drafts.put(None, b"new").unwrap();
        assert_eq!(drafts.list().unwrap()[0], newer);
        {
            let locked = drafts.lock(false).unwrap().unwrap();
            for i in 2..MAX_DRAFTS {
                let name = format!("{}{i:020}.xmcanvas", locked.prefix);
                fs::write(drafts.directory.join(name), b"d").unwrap();
            }
        }
        assert!(matches!(
            drafts.put(None, b"x"),
            Err(StorageError::DraftCapacity)
        ));
        drafts.put(Some(&newer), b"edited").unwrap();
        assert_eq!(drafts.list().unwrap().len(), MAX_DRAFTS);
        assert_eq!(fs::read(first.path).unwrap(), b"old");
        let mut full = vec![newer; 7];
        for draft in &mut full {
            draft.bytes = MAX_BYTES as u64;
        }
        check_capacity(&full, MAX_BYTES).unwrap();
        full[0].bytes += 1;
        assert!(matches!(
            check_capacity(&full, MAX_BYTES),
            Err(StorageError::DraftCapacity)
        ));
    }

    #[test]
    fn hard_links_are_never_read_replaced_or_deleted() {
        let (base, drafts) = store();
        let draft = drafts.put(None, b"kept").unwrap();
        let alias = base.path().join("alias");
        fs::hard_link(&draft.path, &alias).unwrap();
        assert!(drafts.list().unwrap().is_empty());
        assert!(drafts.read(&draft).is_err());
        assert!(drafts.put(Some(&draft), b"changed").is_err());
        assert!(drafts.discard(&draft).is_err());
        assert_eq!(fs::read(&draft.path).unwrap(), b"kept");
        assert_eq!(fs::read(alias).unwrap(), b"kept");
    }

    #[cfg(unix)]
    #[test]
    fn directory_and_file_symlinks_are_not_followed() {
        use std::os::unix::fs::symlink;
        let (_base, drafts) = store();
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), &drafts.directory).unwrap();
        assert!(drafts.list().is_err());
        assert!(drafts.put(None, b"no").is_err());
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
        fs::remove_file(&drafts.directory).unwrap();
        let draft = drafts.put(None, b"own").unwrap();
        let target = outside.path().join("source.xmcanvas");
        fs::write(&target, b"source").unwrap();
        fs::remove_file(&draft.path).unwrap();
        symlink(&target, &draft.path).unwrap();
        assert!(drafts.list().unwrap().is_empty());
        assert!(drafts.read(&draft).is_err());
        assert!(drafts.put(Some(&draft), b"changed").is_err());
        assert!(drafts.discard(&draft).is_err());
        assert!(draft.path.is_symlink());
        assert_eq!(fs::read(target).unwrap(), b"source");
    }
}
