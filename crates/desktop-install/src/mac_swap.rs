//! Directory transactions for desktop_macos::Host on macOS.
//!
//! The trusted, non-elevated host owns the installation lock throughout, resolves
//! outstanding transactions first, approves the local roots/owners/ACLs and
//! supplies a private durable recovery root outside the disposable attempt.
//! It verifies both packages, versions and process ownership, flushes extracted
//! files, requires idle apps and seals cancellation immediately before promotion.
//! Recheck the lock, paths and idle state before finishing, including the original
//! backup's signature and version before rollback. A directory
//! ID does not attest to contents. No writer may bypass the lock: RENAME_SWAP
//! has no compare-by-inode mode. A disk record alone never authorizes a write.

#![cfg(any(target_os = "macos", test))]

use crate::desktop_macos::{Installed, Result, mac_target};
use std::path::Path;
use xingmang_distribution::desktop_sources::{Failure, Identity};
use xingmang_tool_planner::Tool;

#[cfg(target_os = "macos")]
pub(crate) use native::retire_first;
#[cfg(target_os = "macos")]
pub use native::{Replacement, promote, review};

const INVALID: Failure = Failure::InstallRejected;

fn bundle(tool: Tool, path: &Path) -> Result<&'static str> {
    let identity = mac_target(tool, "macos", "arm64")
        .ok_or(INVALID)?
        .identity();
    let Identity::MacBundle { bundle, .. } = identity else {
        return Err(INVALID);
    };
    let parent = path.parent().ok_or(INVALID)?;
    if mac_target(tool, "macos", "x64").ok_or(INVALID)?.identity() != identity
        || !path.is_absolute()
        || parent.join(bundle).as_os_str() != path.as_os_str()
    {
        return Err(INVALID);
    }
    Ok(bundle)
}

fn expected(old: Option<&Installed>, dest: &Path, occupied: bool) -> Result<()> {
    if old.is_some() != occupied
        || old.is_some_and(|app| app.path.as_os_str() != dest.as_os_str() || app.version.is_empty())
    {
        return Err(INVALID);
    }
    Ok(())
}

/// Physical observation only. Original can also mean a rollback interrupted
/// between the exchange and writing the terminal record.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Review {
    Original,
    AwaitingVerification,
    Committed,
    Restored,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Id {
    volume: u64,
    inode: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Layout {
    apps: Id,
    transaction: Id,
    live: Option<Id>,
    saved: Option<Id>,
}

impl Layout {
    fn swapped(self) -> Self {
        Self {
            live: self.saved,
            saved: self.live,
            ..self
        }
    }

    // The marker always describes the ORIGINAL layout. It contains no paths.
    // Zero is the unique encoding of a fresh install's absent original.
    fn marker(self, name: &str, phase: &str) -> Result<Vec<u8>> {
        let new = self.saved.ok_or(INVALID)?;
        let ids = [
            Some(self.apps),
            Some(self.transaction),
            self.live,
            Some(new),
        ];
        for (index, id) in ids.iter().enumerate() {
            if let Some(id) = id
                && (id.volume != self.apps.volume
                    || id.inode == 0
                    || ids[..index].contains(&Some(*id)))
            {
                return Err(INVALID);
            }
        }
        Ok(format!(
            "XM-MAC-1 {name} {} {} {} {} {} {phase}\n",
            self.apps.volume,
            self.apps.inode,
            self.transaction.inode,
            self.live.map_or(0, |id| id.inode),
            new.inode,
        )
        .into_bytes())
    }

    // Reconstruct the only legal records from trusted names and observed IDs.
    // Never parse a journal into paths or assume 'pending' implies a swap.
    fn review(self, name: &str, marker: &[u8]) -> Result<Review> {
        for (original, phase, state) in [
            (self, "pending", Review::Original),
            (self.swapped(), "pending", Review::AwaitingVerification),
            (self.swapped(), "committed", Review::Committed),
            (self, "restored", Review::Restored),
        ] {
            if original.saved.is_some() && original.marker(name, phase)? == marker {
                return Ok(state);
            }
        }
        Err(INVALID)
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use rustix::fs::{
        Mode, OFlags, RenameFlags, fcntl_fullfsync, fsync, open, openat, renameat_with,
    };
    use rustix::io::Errno;
    use std::fs::{self, File, Permissions};
    use std::io::{Error, ErrorKind};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::PathBuf;
    use xingmang_storage::tools;

    fn io(error: Error) -> Failure {
        match error.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Failure::DiskFull,
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => {
                Failure::PermissionDenied
            }
            _ => INVALID,
        }
    }

    fn posix(error: Errno) -> Failure {
        io(error.into())
    }

    fn flags() -> OFlags {
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
    }

    fn id(file: &File) -> Result<Id> {
        let meta = file.metadata().map_err(io)?;
        Ok(Id {
            volume: meta.dev(),
            inode: meta.ino(),
        })
    }

    struct Dir {
        path: PathBuf,
        fd: File,
    }

    impl Dir {
        fn pin(path: &Path, private: bool) -> Result<Self> {
            tools::check_directory(path).map_err(|_| INVALID)?;
            let fd = File::from(open(path, flags(), Mode::empty()).map_err(posix)?);
            if private && fd.metadata().map_err(io)?.mode() & 0o7077 != 0 {
                return Err(Failure::PermissionDenied);
            }
            Ok(Self {
                path: path.into(),
                fd,
            })
        }

        fn confirm(&self, private: bool) -> Result<Id> {
            let current = id(&Self::pin(&self.path, private)?.fd)?;
            (current == id(&self.fd)?).then_some(current).ok_or(INVALID)
        }

        fn child(&self, name: &str) -> Result<Option<File>> {
            match openat(&self.fd, name, flags(), Mode::empty()) {
                Ok(fd) => Ok(Some(File::from(fd))),
                Err(Errno::NOENT) => Ok(None),
                Err(error) => Err(posix(error)),
            }
        }

        fn sync(&self) -> Result<()> {
            fsync(&self.fd).map_err(posix)
        }

        // After syncing directory entries, request the stronger macOS drive
        // flush on the regular marker on this same volume. Fail closed if the
        // filesystem cannot provide it.
        fn flush_marker(&self) -> Result<()> {
            self.sync()?;
            let file = tools::open_source(&self.path.join("state")).map_err(|_| INVALID)?;
            fcntl_fullfsync(&file).map_err(posix)
        }

        fn move_to(&self, name: &str, dest: &Self, exchange: bool) -> Result<()> {
            let flags = if exchange {
                RenameFlags::EXCHANGE
            } else {
                RenameFlags::NOREPLACE
            };
            renameat_with(&self.fd, name, &dest.fd, name, flags).map_err(posix)
        }
    }

    struct Pair {
        name: &'static str,
        apps: Dir,
        tx: Dir,
    }

    impl Pair {
        fn observe(&self) -> Result<(Layout, Vec<u8>)> {
            let apps = self.apps.confirm(false)?;
            let transaction = self.tx.confirm(true)?;
            for entry in fs::read_dir(&self.tx.path).map_err(io)? {
                let name = entry.map_err(io)?.file_name();
                if name != "state" && name != self.name {
                    return Err(INVALID);
                }
            }
            let marker = tools::marker(&self.tx.path)
                .map_err(|_| INVALID)?
                .ok_or(INVALID)?;
            let layout = Layout {
                apps,
                transaction,
                live: self.apps.child(self.name)?.as_ref().map(id).transpose()?,
                saved: self.tx.child(self.name)?.as_ref().map(id).transpose()?,
            };
            Ok((layout, marker))
        }
    }

    // No recursive removal. A settled first install has only a short journal
    // file. For a cancellation the original candidate must first be returned
    // to its own private download directory. Updates always retain evidence.
    fn retire_marker(tx: &Dir, root: &Dir, marker: &[u8]) -> Result<()> {
        use rustix::fs::{AtFlags, unlinkat};
        let leaf = tx.path.file_name().ok_or(INVALID)?;
        if tx.path.parent() != Some(root.path.as_path())
            || !leaf.to_str().is_some_and(|s| s.starts_with("xm-mac-swap-"))
        {
            return Err(INVALID);
        }
        root.confirm(true)?;
        let stamp = tx.confirm(true)?;
        let contents = fs::read_dir(&tx.path)
            .map_err(io)?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(io)?;
        if contents.len() != 1
            || contents[0].file_name() != "state"
            || tools::marker(&tx.path).map_err(|_| INVALID)?.as_deref() != Some(marker)
            || tx.confirm(true)? != stamp
        {
            return Err(INVALID);
        }
        unlinkat(&tx.fd, "state", AtFlags::empty()).map_err(posix)?;
        tx.sync()?;
        root.confirm(true)?;
        if tx.confirm(true)? != stamp {
            return Err(INVALID);
        }
        unlinkat(&root.fd, leaf, AtFlags::REMOVEDIR).map_err(posix)?;
        root.sync()
    }

    pub(crate) fn retire_first(
        tool: Tool,
        dest: &Path,
        transaction: &Path,
        root: &Path,
    ) -> Result<()> {
        let pair = Pair {
            name: bundle(tool, dest)?,
            apps: Dir::pin(dest.parent().ok_or(INVALID)?, false)?,
            tx: Dir::pin(transaction, true)?,
        };
        let (layout, marker) = pair.observe()?;
        if layout.saved.is_some() || layout.review(pair.name, &marker)? != Review::Committed {
            return Err(INVALID);
        }
        retire_marker(&pair.tx, &Dir::pin(root, true)?, &marker)
    }

    /// Inspect a host-selected transaction without replaying it. Unknown
    /// occupants, missing/corrupt records and unexpected entries are errors.
    pub fn review(tool: Tool, dest: &Path, transaction: &Path) -> Result<Review> {
        let name = bundle(tool, dest)?;
        let pair = Pair {
            name,
            apps: Dir::pin(dest.parent().ok_or(INVALID)?, false)?,
            tx: Dir::pin(transaction, true)?,
        };
        let (layout, marker) = pair.observe()?;
        layout.review(name, &marker)
    }

    /// Keep both bundle handles open across host verification to prevent
    /// inode reuse. Dropping this value never deletes, restores or commits.
    #[must_use]
    pub struct Replacement {
        pair: Pair,
        original: Layout,
        _new: File,
        _old: Option<File>,
    }

    impl Replacement {
        pub fn directory(&self) -> &Path {
            &self.pair.tx.path
        }

        fn check(&self, expected: Layout, phase: &str) -> Result<()> {
            let (layout, marker) = self.pair.observe()?;
            if layout != expected || marker != self.original.marker(self.pair.name, phase)? {
                return Err(INVALID);
            }
            Ok(())
        }

        /// Only pass true after live verification. On false, the rejected
        /// candidate stays in the transaction even for a fresh installation.
        /// Any error requires review; never retry by guessing where it failed.
        pub fn finish_replacement(self, commit: bool) -> Result<()> {
            let Pair { name, apps, tx } = &self.pair;
            let promoted = self.original.swapped();
            self.check(promoted, "pending")?;
            let (layout, phase) = if commit {
                (promoted, "committed")
            } else {
                apps.move_to(name, tx, self.original.live.is_some())?;
                (self.original, "restored")
            };
            apps.sync()?;
            tx.sync()?;
            self.check(layout, "pending")?;
            tools::switch(
                &tx.path,
                Some(&self.original.marker(name, "pending")?),
                &self.original.marker(name, phase)?,
            )
            .map_err(|_| INVALID)?;
            tx.flush_marker()?;
            self.check(layout, phase)
        }
    }

    /// Called by Host::promote. The callback receives the verified candidate's
    /// NEW path in durable storage. Revalidate it and the expected installation,
    /// lock, process state, current user and cancellation there, then seal.
    /// Returning Err here always precedes the live rename. The host retains the
    /// successful Replacement until Host::finish_replacement.
    pub fn promote(
        tool: Tool,
        staged: &Path,
        dest: &Path,
        old: Option<&Installed>,
        recovery: &Path,
        verify_and_seal: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<Replacement> {
        let name = bundle(tool, dest)?;
        bundle(tool, staged)?;
        let apps = Dir::pin(dest.parent().ok_or(INVALID)?, false)?;
        let attempt = Dir::pin(staged.parent().ok_or(INVALID)?, false)?;
        let root = Dir::pin(recovery, true)?;
        let source = attempt.child(name)?.ok_or(INVALID)?;
        let previous = apps.child(name)?;
        expected(old, dest, previous.is_some())?;
        let new = id(&source)?;
        let live = previous.as_ref().map(id).transpose()?;

        let live_root = apps.path.canonicalize().map_err(io)?;
        let work = attempt.path.canonicalize().map_err(io)?;
        let store = recovery.canonicalize().map_err(io)?;
        let target = live_root.join(name);
        let volume = id(&apps.fd)?.volume;
        if live_root.starts_with(&work)
            || store.starts_with(&work)
            || work.starts_with(&target)
            || store.starts_with(&target)
            || store == live_root
            || id(&attempt.fd)?.volume != volume
            || id(&root.fd)?.volume != volume
            || new.volume != volume
            || live.is_some_and(|v| v.volume != volume)
        {
            return Err(INVALID);
        }

        // The attempt is a TempDir that the caller drops even after errors.
        // First move ONLY the new app out. The previous app never enters it.
        let path = tempfile::Builder::new()
            .prefix("xm-mac-swap-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(recovery)
            .map_err(io)?
            .keep();
        root.confirm(true)?;
        let tx = Dir::pin(&path, true)?;
        let original = Layout {
            apps: apps.confirm(false)?,
            transaction: tx.confirm(true)?,
            live,
            saved: Some(new),
        };
        tools::switch(&path, None, &original.marker(name, "pending")?).map_err(|_| INVALID)?;
        root.sync()?;
        attempt.confirm(false)?;
        if attempt.child(name)?.as_ref().map(id).transpose()? != original.saved {
            return Err(INVALID);
        }
        attempt.move_to(name, &tx, false)?;
        attempt.sync()?;
        tx.flush_marker()?;
        let replacement = Replacement {
            pair: Pair { name, apps, tx },
            original,
            _new: source,
            _old: previous,
        };
        replacement.check(original, "pending")?;
        if let Err(reason) = verify_and_seal(&path.join(name)) {
            if original.live.is_none() {
                replacement.check(original, "pending")?;
                attempt.confirm(false)?;
                root.confirm(true)?;
                let tx = &replacement.pair.tx;
                tx.move_to(name, &attempt, false)?;
                if attempt.child(name)?.as_ref().map(id).transpose()? != Some(new) {
                    return Err(INVALID);
                }
                attempt.sync()?;
                retire_marker(tx, &root, &original.marker(name, "pending")?)?;
            }
            return Err(reason);
        }
        replacement.check(original, "pending")?;
        let pair = &replacement.pair;
        pair.tx.move_to(name, &pair.apps, original.live.is_some())?;
        // Nothing fallible may follow this syscall until finish_replacement.
        Ok(replacement)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "Claude.app";
    const TOOL: Tool = Tool::ClaudeDesktop;

    fn node(inode: u64) -> Id {
        Id { volume: 17, inode }
    }

    fn original(old: bool) -> Layout {
        Layout {
            apps: node(1),
            transaction: node(2),
            live: old.then_some(node(3)),
            saved: Some(node(4)),
        }
    }

    #[test]
    fn requires_the_catalog_name_and_explicit_expected_installation() {
        let root = if cfg!(windows) { r"C:\test" } else { "/test" };
        let path = Path::new(root).join(NAME);
        let mut old = Installed {
            path: path.clone(),
            version: "1.2.3".into(),
        };
        assert_eq!(bundle(TOOL, &path), Ok(NAME));
        assert!(bundle(Tool::Claude, &path).is_err());
        assert!(bundle(Tool::CodexDesktop, &path).is_err());
        assert!(bundle(TOOL, Path::new(NAME)).is_err());
        assert!(expected(None, &path, false).is_ok());
        assert!(expected(None, &path, true).is_err());
        assert!(expected(Some(&old), &path, false).is_err());
        assert!(expected(Some(&old), &path, true).is_ok());
        assert!(expected(Some(&old), &path.with_extension("other"), true).is_err());
        old.version.clear();
        assert!(expected(Some(&old), &path, true).is_err());
    }

    #[test]
    fn pending_and_terminal_records_must_match_both_physical_slots() {
        for before in [original(false), original(true)] {
            let after = before.swapped();
            let pending = before.marker(NAME, "pending").unwrap();
            let restored = before.marker(NAME, "restored").unwrap();
            let committed = before.marker(NAME, "committed").unwrap();
            assert_eq!(before.review(NAME, &pending), Ok(Review::Original));
            assert_eq!(
                after.review(NAME, &pending),
                Ok(Review::AwaitingVerification)
            );
            assert_eq!(before.review(NAME, &restored), Ok(Review::Restored));
            assert_eq!(after.review(NAME, &committed), Ok(Review::Committed));
            assert!(before.review(NAME, &committed).is_err());
            assert!(after.review(NAME, &restored).is_err());
            assert!(after.review("Other.app", &pending).is_err());
            assert!(after.review(NAME, &pending[1..]).is_err());
            for changed in [
                Layout {
                    apps: node(9),
                    ..after
                },
                Layout {
                    transaction: node(9),
                    ..after
                },
                Layout {
                    live: Some(node(9)),
                    ..after
                },
                Layout {
                    saved: Some(node(9)),
                    ..after
                },
                Layout {
                    live: None,
                    ..after
                },
            ] {
                assert!(changed.review(NAME, &pending).is_err());
            }
        }
    }

    #[test]
    fn never_encode_cross_device_aliased_or_missing_bundles() {
        let before = original(true);
        for invalid in [
            Layout {
                saved: None,
                ..before
            },
            Layout {
                saved: before.live,
                ..before
            },
            Layout {
                transaction: before.apps,
                ..before
            },
            Layout {
                live: Some(node(0)),
                ..before
            },
            Layout {
                apps: Id {
                    volume: 2,
                    inode: 1,
                },
                ..before
            },
            Layout {
                saved: Some(Id {
                    volume: 2,
                    inode: 9,
                }),
                ..before
            },
        ] {
            assert!(invalid.marker(NAME, "pending").is_err());
        }
    }

    #[cfg(target_os = "macos")]
    mod macos {
        use super::*;
        use std::fs;
        use std::path::PathBuf;
        use tempfile::TempDir;

        struct Fixture {
            _root: TempDir,
            work: TempDir,
            store: PathBuf,
            dest: PathBuf,
            old: Option<Installed>,
        }

        impl Fixture {
            fn new(update: bool) -> Self {
                let root = tempfile::tempdir().unwrap();
                let dir = root.path().canonicalize().unwrap();
                let work = tempfile::tempdir_in(&dir).unwrap();
                let store = dir.join("recovery");
                xingmang_storage::tools::ensure_private(&store).unwrap();
                let dest = dir.join("live").join(NAME);
                fs::create_dir(dest.parent().unwrap()).unwrap();
                let candidate = work.path().join(NAME);
                fs::create_dir(&candidate).unwrap();
                fs::write(candidate.join("sample"), b"new").unwrap();
                let old = update.then(|| {
                    fs::create_dir(&dest).unwrap();
                    fs::write(dest.join("sample"), b"old").unwrap();
                    Installed {
                        path: dest.clone(),
                        version: "1.0.0".into(),
                    }
                });
                Self {
                    _root: root,
                    work,
                    store,
                    dest,
                    old,
                }
            }

            fn start(&self, seal: impl FnOnce(&Path) -> Result<()>) -> Result<Replacement> {
                promote(
                    TOOL,
                    &self.work.path().join(NAME),
                    &self.dest,
                    self.old.as_ref(),
                    &self.store,
                    seal,
                )
            }
        }

        #[test]
        fn fresh_install_and_update_survive_attempt_cleanup_and_allow_explicit_rollback() {
            for update in [false, true] {
                for commit in [false, true] {
                    let f = Fixture::new(update);
                    let tx = f.start(|_| Ok(())).unwrap();
                    let dir = tx.directory().to_owned();
                    f.work.close().unwrap();
                    assert_eq!(
                        review(TOOL, &f.dest, &dir),
                        Ok(Review::AwaitingVerification)
                    );
                    assert_eq!(fs::read(f.dest.join("sample")).unwrap(), b"new");
                    tx.finish_replacement(commit).unwrap();
                    let state = if commit {
                        Review::Committed
                    } else {
                        Review::Restored
                    };
                    assert_eq!(review(TOOL, &f.dest, &dir), Ok(state));
                    let saved = dir.join(NAME);
                    let (new, old) = if commit {
                        (&f.dest, &saved)
                    } else {
                        (&saved, &f.dest)
                    };
                    assert_eq!(fs::read(new.join("sample")).unwrap(), b"new");
                    if update {
                        assert_eq!(fs::read(old.join("sample")).unwrap(), b"old");
                    } else {
                        assert!(!old.try_exists().unwrap());
                    }
                }
            }
        }

        #[test]
        fn cancellation_allows_a_fresh_retry_and_success_can_retire_its_own_marker() {
            let f = Fixture::new(false);
            assert!(matches!(
                f.start(|_| Err(Failure::Cancelled)),
                Err(Failure::Cancelled)
            ));
            assert!(fs::read_dir(&f.store).unwrap().next().is_none());
            assert_eq!(
                fs::read(f.work.path().join(NAME).join("sample")).unwrap(),
                b"new"
            );
            assert!(!f.dest.try_exists().unwrap());
            let tx = f.start(|_| Ok(())).unwrap();
            let folder = tx.directory().to_owned();
            assert!(retire_first(TOOL, &f.dest, &folder, &f.store).is_err());
            tx.finish_replacement(true).unwrap();
            fs::write(folder.join("other"), b"untouched").unwrap();
            assert!(retire_first(TOOL, &f.dest, &folder, &f.store).is_err());
            assert_eq!(fs::read(folder.join("other")).unwrap(), b"untouched");
            fs::remove_file(folder.join("other")).unwrap();
            retire_first(TOOL, &f.dest, &folder, &f.store).unwrap();
            assert!(fs::read_dir(&f.store).unwrap().next().is_none());
            assert_eq!(fs::read(f.dest.join("sample")).unwrap(), b"new");
        }

        #[test]
        fn committed_update_keeps_the_original_even_if_first_install_cleanup_is_requested() {
            let f = Fixture::new(true);
            let tx = f.start(|_| Ok(())).unwrap();
            let folder = tx.directory().to_owned();
            tx.finish_replacement(true).unwrap();
            assert!(retire_first(TOOL, &f.dest, &folder, &f.store).is_err());
            assert_eq!(fs::read(folder.join(NAME).join("sample")).unwrap(), b"old");
            assert_eq!(review(TOOL, &f.dest, &folder), Ok(Review::Committed));
        }

        #[test]
        fn refuses_an_unexpected_occupant_before_or_after_the_exchange() {
            let fresh = Fixture::new(false);
            assert!(
                fresh
                    .start(|_| {
                        fs::create_dir(&fresh.dest).unwrap();
                        Ok(())
                    })
                    .is_err()
            );
            assert!(!fresh.dest.join("sample").exists());

            let f = Fixture::new(true);
            let tx = f.start(|_| Ok(())).unwrap();
            let dir = tx.directory().to_owned();
            let moved = f.dest.with_extension("moved");
            fs::rename(&f.dest, &moved).unwrap();
            fs::create_dir(&f.dest).unwrap();
            assert!(tx.finish_replacement(false).is_err());
            assert!(review(TOOL, &f.dest, &dir).is_err());
            assert!(!f.dest.join("sample").exists());
            assert_eq!(fs::read(moved.join("sample")).unwrap(), b"new");
            assert_eq!(fs::read(dir.join(NAME).join("sample")).unwrap(), b"old");
        }

        #[test]
        fn cancellation_and_dropped_transaction_do_not_delete_or_replay_evidence() {
            let f = Fixture::new(true);
            assert!(matches!(
                f.start(|_| Err(Failure::Cancelled)),
                Err(Failure::Cancelled)
            ));
            assert_eq!(fs::read(f.dest.join("sample")).unwrap(), b"old");
            let entry = fs::read_dir(&f.store)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            assert_eq!(review(TOOL, &f.dest, &entry), Ok(Review::Original));

            let f = Fixture::new(true);
            let tx = f.start(|_| Ok(())).unwrap();
            let dir = tx.directory().to_owned();
            drop(tx);
            assert_eq!(
                review(TOOL, &f.dest, &dir),
                Ok(Review::AwaitingVerification)
            );
            assert_eq!(fs::read(f.dest.join("sample")).unwrap(), b"new");
            assert_eq!(fs::read(dir.join(NAME).join("sample")).unwrap(), b"old");
        }
    }
}
