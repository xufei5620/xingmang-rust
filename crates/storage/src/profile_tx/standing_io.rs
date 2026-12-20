//! Global instructions under the same isolated profile and lock as CLI settings.
//! Only the selected Markdown document is published. Each backup has a fresh,
//! no-clobber name, so the ordinary profile history and manifest stay untouched.

use super::{
    BUSY, Change, ConfigStore, Guard, HISTORY, INCOMPLETE, INVALID, Identity, LIMIT, LOCK, MAIN,
    Profile, Result, SIZE, Version, directory, image, install, local, replace, stage, storage,
    verify,
};
use crate::{MAX_DIRECTORY_ENTRIES, StorageError};
use std::fs;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

pub const AGENTS: &str = "AGENTS.md";
pub const OVERRIDE: &str = "AGENTS.override.md";
const LANGUAGE_LIMIT: usize = 64 * 1024;
const STALE: &str = "工具说明或目录已变化，请重新预览后再保存。";
const PENDING: &str = "试用配置有未完成的写入，请先检查配置和备份。";
const DIRECTORY_FULL: &str = "工具目录中的文件太多，无法确认已有说明。";

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Purpose {
    Standing,
    Language,
}

impl Purpose {
    fn limit(self) -> usize {
        match self {
            Self::Standing => LIMIT,
            Self::Language => LANGUAGE_LIMIT,
        }
    }
}

#[derive(Eq, PartialEq)]
struct State {
    name: &'static str,
    file: Option<Version>,
    // Only relevant aliases, preserving case. No listing of unrelated files.
    names: Vec<String>,
}

/// A snapshot is tied to its store and can't be redirected by the caller.
/// Customer text and file identities are never printable.
pub struct Document {
    store: ConfigStore,
    purpose: Purpose,
    state: State,
    directories: [Option<Identity>; 3],
    lock_id: Option<Identity>,
}

pub(super) fn directory_id(path: &Path) -> Result<Identity> {
    local::check_directory(path).map_err(storage)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = fs::metadata(path).map_err(|e| storage(e.into()))?;
        Ok((m.dev(), m.ino()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        const FILE_READ_ATTRIBUTES: u32 = 0x80;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const REPARSE_POINT: u32 = 0x400;
        let handle = fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
            .open(path)
            .map_err(|e| storage(e.into()))?;
        let m = handle.metadata().map_err(|e| storage(e.into()))?;
        if !m.is_dir() || m.file_attributes() & REPARSE_POINT != 0 {
            return Err(INVALID);
        }
        let info = winapi_util::file::information(&handle).map_err(|e| storage(e.into()))?;
        Ok((info.volume_serial_number(), info.file_index()))
    }
}

fn directories(store: &ConfigStore) -> Result<[Option<Identity>; 3]> {
    let mut ids = [Some(directory_id(&store.base)?), None, None];
    for (index, dir) in [store.base.join("profiles"), store.folder()]
        .iter()
        .enumerate()
    {
        if !directory(dir, false)? {
            break;
        }
        ids[index + 1] = Some(directory_id(dir)?);
    }
    Ok(ids)
}

fn check_directories(expected: &[Option<Identity>; 3], store: &ConfigStore) -> Result<()> {
    // Saving the first tool can create "profiles" for the other two. Existing
    // directories may never change identity, including the supplied base.
    for (old, now) in expected.iter().copied().zip(directories(store)?) {
        if old.is_some() && old != now {
            return Err(STALE);
        }
    }
    Ok(())
}

fn raw(path: &Path, limit: usize) -> Result<Option<Version>> {
    local::parent(path).map_err(storage)?;
    if !local::exists(path).map_err(storage)? {
        return Ok(None);
    }
    let file = local::open(path, false).map_err(storage)?;
    let id = local::identity(&file).map_err(storage)?;
    let data = Zeroizing::new(match local::contents(&file, limit) {
        Ok(bytes) => bytes,
        Err(StorageError::Empty) => Vec::new(),
        Err(e) => return Err(storage(e)),
    });
    // Keep invalid UTF-8 intact so the planner can distinguish "skipped"
    // from an I/O failure. Never decode with replacement characters.
    let current = local::open(path, false).map_err(storage)?;
    if local::identity(&current).map_err(storage)? != id {
        return Err(STALE);
    }
    Ok(Some(Version { id, data }))
}

fn aliases(store: &ConfigStore) -> Result<Vec<String>> {
    let wanted: &[&str] = match store.kind {
        Profile::Codex => &[AGENTS, OVERRIDE],
        Profile::Grok => &[AGENTS, "AGENT.md", "CLAUDE.md", "CLAUDE.local.md"],
        _ => return Err(INVALID),
    };
    let mut names = Vec::new();
    let entries = fs::read_dir(store.folder()).map_err(|e| storage(e.into()))?;
    for (i, entry) in entries.enumerate() {
        if i >= MAX_DIRECTORY_ENTRIES {
            return Err(DIRECTORY_FULL);
        }
        let name = entry.map_err(|e| storage(e.into()))?.file_name();
        if let Some(name) = name.to_str()
            && wanted
                .iter()
                .any(|wanted| name.eq_ignore_ascii_case(wanted))
        {
            // A directory or link with a recognized name also blocks generation.
            names.push(name.to_owned());
        }
    }
    names.sort_unstable();
    Ok(names)
}

fn capture(store: &ConfigStore, purpose: Purpose) -> Result<State> {
    let present = store.prepare_folders(false)?;
    let folder = store.folder();
    let name = match (store.kind, purpose) {
        (Profile::Claude, Purpose::Standing) => "CLAUDE.md",
        (Profile::Codex, Purpose::Standing)
            if present && local::exists(&folder.join(OVERRIDE)).map_err(storage)? =>
        {
            OVERRIDE
        }
        (Profile::Codex | Profile::Grok, _) => AGENTS,
        _ => return Err(INVALID),
    };
    let names = if present && purpose == Purpose::Language {
        aliases(store)?
    } else {
        Vec::new()
    };
    let file = if present {
        raw(&folder.join(name), purpose.limit())?
    } else {
        None
    };
    Ok(State { name, file, names })
}

fn history(store: &ConfigStore, create: bool) -> Result<Option<PathBuf>> {
    let root = store.folder().join(HISTORY);
    if !store.prepare_folders(create)? || !directory(&root, create)? {
        return Ok(None);
    }
    // A preview must not recover a different transaction or inspect credentials.
    if local::exists(&root.join(".profile.pending")).map_err(storage)? {
        return Err(PENDING);
    }
    Ok(Some(root))
}

impl Document {
    /// Strictly read only, including a missing profile or lock file.
    pub fn read(base: &Path, kind: Profile, purpose: Purpose) -> Result<Self> {
        if !matches!(
            (kind, purpose),
            (Profile::Claude, Purpose::Standing) | (Profile::Codex | Profile::Grok, _)
        ) {
            return Err(INVALID);
        }
        let store = ConfigStore::new(base.to_owned(), kind);
        let directories = directories(&store)?;
        let guard = match history(&store, false)? {
            Some(root) => Guard::acquire(root.join(LOCK), false)?,
            None => None,
        };
        let state = capture(&store, purpose)?;
        check_directories(&directories, &store)?;
        let lock_id = if let Some(guard) = guard {
            guard.check()?;
            Some(local::identity(&guard.file).map_err(storage)?)
        } else {
            if let Some(root) = history(&store, false)?
                && local::exists(&root.join(LOCK)).map_err(storage)?
            {
                return Err(STALE);
            }
            None
        };
        Ok(Self {
            store,
            purpose,
            state,
            directories,
            lock_id,
        })
    }

    pub fn name(&self) -> &'static str {
        self.state.name
    }

    pub fn bytes(&self) -> Option<&[u8]> {
        self.state.file.as_ref().map(|v| v.data.as_slice())
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.state.names.iter().map(String::as_str)
    }

    /// Even an unchanged preview can become stale before confirmation.
    pub fn check(&self) -> Result<()> {
        let now = Self::read(&self.store.base, self.store.kind, self.purpose)?;
        check_directories(&self.directories, &self.store)?;
        if self.state != now.state || self.lock_id != now.lock_id {
            return Err(STALE);
        }
        Ok(())
    }

    fn check_locked(&self, guard: &Guard) -> Result<()> {
        guard.check()?;
        let id = local::identity(&guard.file).map_err(storage)?;
        if self.lock_id.is_some_and(|expected| expected != id) {
            return Err(STALE);
        }
        check_directories(&self.directories, &self.store)?;
        if history(&self.store, false)?.is_none()
            || capture(&self.store, self.purpose)? != self.state
        {
            return Err(STALE);
        }
        Ok(())
    }

    /// Publish a single file under the profile lock. Never overwrite an older
    /// backup, even on failure. A crash can leave an extra readable backup but
    /// cannot tear a multi-file settings transaction or consume its restore slot.
    pub fn commit(self, next: Option<&str>, current: impl Fn() -> bool) -> Result<()> {
        if !current() {
            return Err(STALE);
        }
        let next = next.map(str::as_bytes);
        if next.is_some_and(|b| b.len() > self.purpose.limit()) {
            return Err(SIZE);
        }
        if next.is_some_and(|b| b.is_empty())
            || self
                .bytes()
                .is_some_and(|b| std::str::from_utf8(b).is_err())
            || (self.purpose == Purpose::Language && next.is_none())
        {
            return Err(INVALID);
        }
        self.check()?;
        if self.bytes() == next {
            return Ok(());
        }
        let root = history(&self.store, true)?.ok_or(INVALID)?;
        let guard = Guard::acquire(root.join(LOCK), true)?.ok_or(BUSY)?;
        self.check_locked(&guard)?;
        let path = self.store.folder().join(self.name());
        let mut change = Change::prepare(MAIN, path, image(&self.state.file), next)?;
        if let Some(file) = &change.forward {
            verify(file.path(), change.to)?;
        }
        if let Some((_, old)) = change.from {
            let file = stage(&root.join(self.name()), old).map_err(storage)?;
            let id = local::identity(file.as_file()).map_err(storage)?;
            let nonce = file
                .path()
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or(INVALID)?;
            let backup = root.join(format!("{}.bak.{nonce}", self.name()));
            verify(file.path(), Some((id, old)))?;
            self.check_locked(&guard)?;
            if !current() {
                return Err(STALE);
            }
            install(file, &backup, false).map_err(storage)?;
            verify(&backup, Some((id, old)))?;
        }
        self.check_locked(&guard)?;
        if !current() {
            return Err(STALE);
        }
        if let Some(file) = &change.forward {
            verify(file.path(), change.to)?;
        }
        replace(&change.path, change.from, change.forward.take())?;
        let checked = (|| {
            guard.check()?;
            verify(&change.path, change.to)?;
            if !current() {
                return Err(STALE);
            }
            Ok(())
        })();
        if let Err(error) = checked {
            // Only undo a result that is still ours. An external editor may
            // have changed it after the atomic operation. Its edits win.
            guard.check().map_err(|_| INCOMPLETE)?;
            if let (Some(file), Some((_, old))) = (&change.reverse, change.from) {
                let id = local::identity(file.as_file()).map_err(|_| INCOMPLETE)?;
                verify(file.path(), Some((id, old))).map_err(|_| INCOMPLETE)?;
            }
            replace(&change.path, change.to, change.reverse.take()).map_err(|_| INCOMPLETE)?;
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn read(base: &Path) -> Result<Document> {
        Document::read(base, Profile::Codex, Purpose::Standing)
    }

    #[test]
    fn rejects_relative_missing_and_non_cli_profiles_without_creating_anything() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        assert!(read(Path::new("relative-preview")).is_err());
        assert!(read(&base.join("absent")).is_err());
        assert!(read(&base.join("a/../b")).is_err());
        assert!(Document::read(base, Profile::ClaudeDesktop, Purpose::Standing).is_err());
        assert!(Document::read(base, Profile::Claude, Purpose::Language).is_err());
        assert_eq!(fs::read_dir(base).unwrap().count(), 0);
    }

    #[test]
    fn refuses_substituted_directories_even_when_the_document_was_absent() {
        let tmp = tempdir().unwrap();
        let store = ConfigStore::new(tmp.path().to_owned(), Profile::Codex);
        store.prepare_folders(true).unwrap();
        let pending = read(tmp.path()).unwrap();
        fs::rename(store.folder(), store.folder().with_file_name("old")).unwrap();
        store.prepare_folders(true).unwrap();
        assert!(pending.commit(Some("new"), || true).is_err());
        assert!(!store.folder().join(AGENTS).exists());
    }

    #[test]
    fn shares_the_profile_lock_and_never_recovers_an_unrelated_journal() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let store = ConfigStore::new(base.to_owned(), Profile::Codex);
        let root = history(&store, true).unwrap().unwrap();
        let held = Guard::acquire(root.join(LOCK), true).unwrap().unwrap();
        assert!(read(base).is_err());
        drop(held);
        let pending = read(base).unwrap();
        let journal = root.join(".profile.pending");
        fs::write(&journal, "pending").unwrap();
        assert!(pending.commit(Some("new"), || true).is_err());
        assert_eq!(fs::read_to_string(journal).unwrap(), "pending");
        assert!(!store.folder().join(AGENTS).exists());
    }

    #[test]
    fn revoked_confirmation_rolls_back_only_our_own_published_bytes() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let target = base.join("profiles/codex/AGENTS.md");
        read(base).unwrap().commit(Some("old"), || true).unwrap();
        let pending = read(base).unwrap();
        assert!(
            pending
                .commit(Some("new"), || {
                    fs::read_to_string(&target).unwrap() != "new"
                })
                .is_err()
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "old");
        let pending = read(base).unwrap();
        assert!(pending.commit(None, || target.exists()).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "old");
    }

    #[test]
    fn does_not_follow_new_hard_links_or_overwrite_a_read_only_document() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let target = base.join("profiles/codex/AGENTS.md");
        read(base).unwrap().commit(Some("old"), || true).unwrap();
        let pending = read(base).unwrap();
        let alias = base.join("alias");
        fs::hard_link(&target, &alias).unwrap();
        assert!(pending.commit(None, || true).is_err());
        assert_eq!(fs::read_to_string(&alias).unwrap(), "old");
        fs::remove_file(alias).unwrap();
        let pending = read(base).unwrap();
        let original = fs::metadata(&target).unwrap().permissions();
        let mut readonly = original.clone();
        readonly.set_readonly(true);
        fs::set_permissions(&target, readonly).unwrap();
        let result = pending.commit(Some("new"), || true);
        fs::set_permissions(&target, original).unwrap();
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "old");
    }

    #[test]
    fn rejects_linked_parent_or_history_without_touching_the_destination() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let outside = base.join("other");
        directory(&outside, true).unwrap();
        let store = ConfigStore::new(base.to_owned(), Profile::Codex);
        store.prepare_folders(true).unwrap();
        let link = store.folder().join(HISTORY);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        #[cfg(windows)]
        if let Err(e) = std::os::windows::fs::symlink_dir(&outside, &link) {
            if e.raw_os_error() == Some(1314) {
                return;
            }
            panic!("could not create test link: {e}");
        }
        assert!(read(base).is_err());
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    }
}
