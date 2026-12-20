//! Current-user, first-install only. No update, launch, quit, elevation or configuration.
//!
//! Called by the native installation queue with its own live DesktopArchive. No
//! path, version, digest, permission or process verdict comes from the renderer.
//! The archive owner keeps the attempt alive until this call returns. Persistent
//! transactions are outside that directory and are never recursively deleted here.

#![cfg(any(target_os = "macos", test))]

use crate::desktop_macos::{
    BundleEvidence, Install, Installed, Result, mac_target, verify_evidence,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use xingmang_distribution::desktop_sources::{Failure, Identity, Target};
use xingmang_tool_planner::Tool;

#[cfg(target_os = "macos")]
pub use native::install;

const REJECT: Failure = Failure::InstallRejected;
const DENIED: Failure = Failure::PermissionDenied;
const INVALID: Failure = Failure::InvalidSignature;
type Outcome<T> = std::result::Result<T, Install>;

/// The host holds the exclusive installation lock for the whole call. At each
/// checkpoint it must confirm the lock, absence of other installations outside
/// the two inventory roots, and that the selected application is idle. Unknown
/// process state is a refusal. Never close a process to manufacture consent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Checkpoint {
    /// Consume this job's explicit approval for this tool, release and user.
    Confirm,
    /// Recheck the same account, policy and cancellation state.
    Check,
    /// Atomically seal cancellation for this job, or refuse before the rename.
    Seal,
    /// No more cancellation or account work. Only permit a safe transaction
    /// decision under the same lock, with the same current user and idle app.
    Finish,
}

fn active(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(Failure::Cancelled)
    } else {
        Ok(())
    }
}

fn home_name(home: &str) -> Result<&str> {
    let name = home.strip_prefix("/Users/").ok_or(DENIED)?;
    if name.is_empty()
        || name.len() > 255
        || name.starts_with('.')
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err(DENIED);
    }
    Ok(name)
}

// /bin/ls -ldne, C locale, one validated directory argument. The common
// "everyone deny delete" entry protects a home directory. Reject other ACLs,
// incomplete output, diagnostics and unknown formats. An @ can mask a +.
fn directory_acl_ok(output: &[u8]) -> bool {
    let Some(end) = output.iter().position(|b| *b == b'\n') else {
        return false;
    };
    let (head, rest) = (&output[..end], &output[end + 1..]);
    let mode = head
        .split(|b| b.is_ascii_whitespace())
        .next()
        .unwrap_or_default();
    if !matches!(mode.len(), 10 | 11)
        || mode[0] != b'd'
        || !mode[1..10].iter().all(|c| b"rwx-".contains(c))
        || (mode.len() == 11 && !matches!(mode[10], b'+' | b'@'))
        || head.len() <= mode.len() + 1
    {
        return false;
    }
    if rest.is_empty() {
        return mode.last() != Some(&b'+');
    }
    let Ok(acl) = std::str::from_utf8(rest) else {
        return false;
    };
    acl.ends_with('\n')
        && acl.lines().count() == 1
        && acl
            .split_ascii_whitespace()
            .eq(["0:", "group:everyone", "deny", "delete"])
}

struct Plan<'a> {
    tool: Tool,
    target: Target,
    version: &'a str,
    staged: PathBuf,
    destination: PathBuf,
}

impl<'a> Plan<'a> {
    fn new(tool: Tool, arch: &str, version: &'a str, work: &Path, home: &Path) -> Result<Self> {
        let target = mac_target(tool, "macos", arch).ok_or(REJECT)?;
        let Identity::MacBundle { bundle, .. } = target.identity() else {
            return Err(REJECT);
        };
        if version.is_empty() || version.len() > 29 {
            return Err(INVALID);
        }
        Ok(Self {
            tool,
            target,
            version,
            staged: work.join(bundle),
            destination: home.join("Applications").join(bundle),
        })
    }

    fn verify(&self, proof: &BundleEvidence, expected: Option<&BundleEvidence>) -> Result<()> {
        verify_evidence(self.target, self.target.architecture(), proof, self.version)?;
        if expected.is_some_and(|previous| previous != proof) {
            return Err(INVALID);
        }
        Ok(())
    }
}

// Pure coordinator. Native code owns all handles and observations; in tests
// no files, subprocesses, network or installed applications are involved.
trait Backend {
    type Ready;
    type Pending;

    fn inventory(&self) -> Result<Option<String>>;
    fn unpack(&self) -> Outcome<Self::Ready>;
    fn inspect(&self, ready: &Self::Ready, path: &Path) -> Result<BundleEvidence>;
    fn promote(
        &self,
        ready: &Self::Ready,
        verify_and_seal: impl FnOnce(&Path) -> Result<()>,
    ) -> Outcome<Self::Pending>;
    fn settle(&self, ready: &Self::Ready, pending: Self::Pending, commit: bool) -> Result<()>;
}

fn run(
    plan: &Plan<'_>,
    host: &impl Backend,
    cancel: &AtomicBool,
    mut guard: impl FnMut(Checkpoint, &Path) -> Result<()>,
) -> Outcome<Installed> {
    let dest = plan.destination.as_path();
    active(cancel)?;
    guard(Checkpoint::Confirm, dest)?;
    active(cancel)?;
    if host.inventory()?.is_some() {
        return Err(Install::Unchanged);
    }
    guard(Checkpoint::Check, dest)?;
    active(cancel)?;
    let ready = host.unpack()?;
    active(cancel)?;
    let proof = host.inspect(&ready, &plan.staged)?;
    plan.verify(&proof, None)?;
    active(cancel)?;
    guard(Checkpoint::Check, dest)?;
    let absent = || match host.inventory()? {
        None => Ok(()),
        Some(_) => Err(REJECT),
    };
    absent()?;
    active(cancel)?;
    let pending = host.promote(&ready, |moved| {
        active(cancel)?;
        plan.verify(&host.inspect(&ready, moved)?, Some(&proof))?;
        absent()?;
        active(cancel)?;
        guard(Checkpoint::Seal, dest)
    })?;

    // Do not use '?' or poll cancellation between promotion and settlement.
    // The final proof must refer to the live candidate, never a cached version.
    let checked = host.inspect(&ready, dest).and_then(|live| {
        plan.verify(&live, Some(&proof))?;
        if host.inventory()?.as_deref() != Some(live.version.as_str()) {
            return Err(REJECT);
        }
        Ok(live)
    });
    guard(Checkpoint::Finish, dest).map_err(|_| Install::RecoveryRequired)?;
    host.settle(&ready, pending, checked.is_ok())
        .map_err(|_| Install::RecoveryRequired)?;
    let live = checked.map_err(Install::Failed)?;
    Ok(Installed {
        path: plan.destination.clone(),
        version: live.version,
    })
}

fn verify_bytes(
    mut source: impl std::io::Read,
    bytes: u64,
    sha256: [u8; 32],
    cancel: &AtomicBool,
) -> Result<()> {
    use sha2::{Digest, Sha256};
    if !(22..=2 * 1024 * 1024 * 1024).contains(&bytes) {
        return Err(INVALID);
    }
    let mut hash = Sha256::new();
    let mut remaining = bytes;
    let mut buffer = [0; 64 * 1024];
    loop {
        active(cancel)?;
        let count = source.read(&mut buffer).map_err(|_| INVALID)?;
        if count == 0 {
            break;
        }
        remaining = remaining.checked_sub(count as u64).ok_or(INVALID)?;
        hash.update(&buffer[..count]);
    }
    let observed: [u8; 32] = hash.finalize().into();
    if remaining != 0 || observed != sha256 {
        return Err(INVALID);
    }
    active(cancel)
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use crate::{mac_bundle, mac_inventory, mac_swap, mac_zip};
    use rustix::fs::{Mode, OFlags, fsync, mkdirat, open, openat};
    use rustix::io::Errno;
    use rustix::process::{getegid, geteuid, getgid, getuid};
    use std::fs::{self, File, Metadata};
    use std::io::{Error, ErrorKind};
    use std::os::unix::fs::MetadataExt;
    use xingmang_distribution::DesktopArchive;
    use xingmang_storage::tools;

    fn io(error: Error) -> Failure {
        match error.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Failure::DiskFull,
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => DENIED,
            _ => REJECT,
        }
    }

    fn posix(error: Errno) -> Failure {
        io(error.into())
    }

    fn current_user() -> Result<(u32, PathBuf)> {
        let uid = geteuid();
        if uid.is_root() || uid != getuid() || getgid() != getegid() {
            return Err(DENIED);
        }
        let home = std::env::var("HOME").map_err(|_| DENIED)?;
        home_name(&home)?;
        Ok((uid.as_raw(), home.into()))
    }

    fn flags() -> OFlags {
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK
    }

    fn id(meta: &Metadata) -> (u64, u64) {
        (meta.dev(), meta.ino())
    }

    fn changed(meta: &Metadata) -> (i64, i64) {
        (meta.ctime(), meta.ctime_nsec())
    }

    fn owners(path: &Path, meta: &Metadata, uid: u32, private: bool) -> Result<()> {
        let system = matches!(path.to_str(), Some("/" | "/Users" | "/Applications"));
        let group_ok = system && matches!(meta.gid(), 0 | 80);
        if !meta.is_dir()
            || meta.ino() == 0
            || meta.uid() != (if system { 0 } else { uid })
            || meta.mode() & 0o7002 != 0
            || (meta.mode() & 0o020 != 0 && !group_ok)
            || (private && meta.mode() & 0o777 != 0o700)
        {
            return Err(DENIED);
        }
        Ok(())
    }

    // Retain directory descriptors until the transaction ends. Re-check the
    // whole path before taking a new observation and compare to the pinned ID.
    struct Directory {
        path: PathBuf,
        fd: File,
        uid: u32,
        private: bool,
    }

    impl Directory {
        fn open(path: &Path, uid: u32, private: bool) -> Result<Self> {
            tools::check_directory(path).map_err(|_| DENIED)?;
            let fd = open(path, flags() | OFlags::DIRECTORY, Mode::empty()).map_err(posix)?;
            let dir = Self {
                path: path.into(),
                fd: fd.into(),
                uid,
                private,
            };
            dir.confirm(path)?;
            Ok(dir)
        }

        fn confirm(&self, path: &Path) -> Result<()> {
            tools::check_directory(path).map_err(|_| DENIED)?;
            let before = self.fd.metadata().map_err(io)?;
            owners(path, &before, self.uid, self.private)?;
            if path != Path::new("/") && !directory_acl_ok(&mac_bundle::directory_acl(path)?) {
                return Err(DENIED);
            }
            let now = fs::symlink_metadata(path).map_err(io)?;
            owners(path, &now, self.uid, self.private)?;
            if id(&before) != id(&now) || changed(&before) != changed(&now) {
                return Err(DENIED);
            }
            Ok(())
        }

        fn volume(&self) -> Result<u64> {
            Ok(self.fd.metadata().map_err(io)?.dev())
        }

        fn ensure(&self, name: &str, private: bool) -> Result<Self> {
            if name.is_empty() || name.contains(['/', '\\', ':']) || matches!(name, "." | "..") {
                return Err(DENIED);
            }
            self.confirm(&self.path)?;
            let path = self.path.join(name);
            match fs::symlink_metadata(&path) {
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {
                    mkdirat(&self.fd, name, Mode::from_bits_truncate(0o700)).map_err(posix)?;
                    fsync(&self.fd).map_err(posix)?;
                }
                Err(e) => return Err(io(e)),
            }
            self.confirm(&self.path)?;
            let dir = Self::open(&path, self.uid, private)?;
            if dir.volume()? != self.volume()? {
                return Err(DENIED);
            }
            Ok(dir)
        }

        fn absent(&self, name: &str) -> Result<()> {
            match openat(&self.fd, name, flags() | OFlags::DIRECTORY, Mode::empty()) {
                Err(Errno::NOENT) => Ok(()),
                _ => Err(REJECT),
            }
        }

        fn empty(&self) -> Result<bool> {
            self.confirm(&self.path)?;
            Ok(fs::read_dir(&self.path).map_err(io)?.next().is_none())
        }
    }

    // mac_zip permits only in-bundle aliases, materialized last. Never follow
    // them here. Sync the real files and directory entries from the leaves up.
    fn flush_tree(
        path: &Path,
        dir: &File,
        uid: u32,
        cancel: &AtomicBool,
        left: &mut usize,
        depth: usize,
    ) -> Result<()> {
        if depth > 64 {
            return Err(REJECT);
        }
        active(cancel)?;
        let root = dir.metadata().map_err(io)?;
        tools::check_directory(path).map_err(|_| DENIED)?;
        if id(&fs::symlink_metadata(path).map_err(io)?) != id(&root) {
            return Err(REJECT);
        }
        for entry in fs::read_dir(path).map_err(io)? {
            active(cancel)?;
            *left = left.checked_sub(1).ok_or(REJECT)?;
            let entry = entry.map_err(io)?;
            let meta = fs::symlink_metadata(entry.path()).map_err(io)?;
            if meta.uid() != uid || meta.dev() != root.dev() {
                return Err(DENIED);
            }
            if meta.is_symlink() {
                continue;
            }
            if meta.mode() & 0o7022 != 0 || !(meta.is_dir() || meta.is_file()) {
                return Err(DENIED);
            }
            let file =
                File::from(openat(dir, entry.file_name(), flags(), Mode::empty()).map_err(posix)?);
            let got = file.metadata().map_err(io)?;
            if id(&got) != id(&meta) || changed(&got) != changed(&meta) {
                return Err(REJECT);
            }
            if got.is_dir() {
                flush_tree(&entry.path(), &file, uid, cancel, left, depth + 1)?;
            } else if got.is_file() && got.nlink() == 1 {
                fsync(&file).map_err(posix)?;
            } else {
                return Err(DENIED);
            }
        }
        if changed(&dir.metadata().map_err(io)?) != changed(&root) {
            return Err(REJECT);
        }
        fsync(dir).map_err(posix)
    }

    struct Ready {
        ancestors: Vec<Directory>,
        system: Directory,
        apps: Directory,
        recovery: Directory,
        work: Directory,
        candidate: Directory,
    }

    impl Ready {
        fn roots(&self) -> Result<()> {
            for dir in
                self.ancestors
                    .iter()
                    .chain([&self.system, &self.apps, &self.recovery, &self.work])
            {
                dir.confirm(&dir.path)?;
            }
            Ok(())
        }

        fn slots(&self, plan: &Plan<'_>, live: bool) -> Result<()> {
            let Identity::MacBundle { bundle, .. } = plan.target.identity() else {
                return Err(REJECT);
            };
            self.system.absent(bundle)?;
            if !live {
                self.apps.absent(bundle)?;
            }
            if plan.tool == Tool::CodexDesktop && bundle != "Codex.app" {
                self.system.absent("Codex.app")?;
                self.apps.absent("Codex.app")?;
            }
            Ok(())
        }
    }

    struct Native<'a> {
        plan: &'a Plan<'a>,
        archive: &'a DesktopArchive,
        cancel: &'a AtomicBool,
        uid: u32,
        home: PathBuf,
        system_version: String,
        cleanup_pending: std::cell::Cell<bool>,
    }

    impl Native<'_> {
        fn user(&self) -> Result<()> {
            let (uid, home) = current_user()?;
            if uid != self.uid || home.as_os_str() != self.home.as_os_str() {
                return Err(DENIED);
            }
            Ok(())
        }

        fn unpack_archive(&self, work: &Directory) -> Result<Directory> {
            active(self.cancel)?;
            work.confirm(&work.path)?;
            let path = self.archive.path();
            if path.as_os_str() != work.path.join("package.zip").as_os_str() {
                return Err(REJECT);
            }
            let source = tools::open_source(path).map_err(|_| INVALID)?;
            let meta = source.metadata().map_err(io)?;
            if meta.uid() != self.uid
                || meta.len() != self.archive.bytes
                || meta.dev() != work.volume()?
                || meta.mode() & 0o7022 != 0
            {
                return Err(INVALID);
            }
            let same = || {
                tools::same_file(path, &source).map_err(|_| INVALID)?;
                if changed(&source.metadata().map_err(io)?) != changed(&meta) {
                    return Err(INVALID);
                }
                Ok(())
            };
            verify_bytes(
                &source,
                self.archive.bytes,
                self.archive.sha256,
                self.cancel,
            )?;
            same()?;
            mac_zip::extract_zip(path, &self.plan.staged, self.cancel)?;
            same()?;
            work.confirm(&work.path)?;
            let app = Directory::open(&self.plan.staged, self.uid, false)?;
            if app.volume()? != work.volume()? {
                return Err(DENIED);
            }
            let mut left = 100_000;
            flush_tree(&app.path, &app.fd, self.uid, self.cancel, &mut left, 0)?;
            fsync(&work.fd).map_err(posix)?;
            Ok(app)
        }

        fn review(&self, ready: &Ready, dir: &Path, expected: mac_swap::Review) -> Result<()> {
            self.user()?;
            ready.roots()?;
            if dir.parent() != Some(ready.recovery.path.as_path()) {
                return Err(REJECT);
            }
            Directory::open(dir, self.uid, true)?;
            if mac_swap::review(self.plan.tool, &self.plan.destination, dir)? != expected {
                return Err(REJECT);
            }
            Ok(())
        }
    }

    impl Backend for Native<'_> {
        type Ready = Ready;
        type Pending = mac_swap::Replacement;

        fn inventory(&self) -> Result<Option<String>> {
            self.user()?;
            mac_inventory::probe(self.plan.tool).map_err(|_| REJECT)
        }

        fn unpack(&self) -> Outcome<Ready> {
            self.user()?;
            let mut ancestors = vec![
                Directory::open(Path::new("/"), self.uid, false)?,
                Directory::open(Path::new("/Users"), self.uid, false)?,
            ];
            let system = Directory::open(Path::new("/Applications"), self.uid, false)?;
            let home = Directory::open(&self.home, self.uid, false)?;
            let directory = self.archive.directory();
            let relative = directory.strip_prefix(&self.home).map_err(|_| DENIED)?;
            let mut path = self.home.clone();
            let mut parts = relative.components().peekable();
            while let Some(part) = parts.next() {
                let std::path::Component::Normal(name) = part else {
                    return Err(DENIED.into());
                };
                if name
                    .to_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("Applications"))
                    || ancestors.len() > 32
                    || !name
                        .to_str()
                        .is_some_and(|s| !s.chars().any(char::is_control))
                {
                    return Err(DENIED.into());
                }
                path.push(name);
                if parts.peek().is_some() {
                    ancestors.push(Directory::open(&path, self.uid, false)?);
                }
            }
            if path.as_os_str() != directory.as_os_str()
                || !relative
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.starts_with("xm-mac-"))
            {
                return Err(DENIED.into());
            }
            let work = Directory::open(directory, self.uid, true)?;
            if work.volume()? != home.volume()? {
                return Err(DENIED.into());
            }
            let Identity::MacBundle { identifier, .. } = self.plan.target.identity() else {
                return Err(REJECT.into());
            };
            let store = format!(".xingmang-mac-{identifier}");
            if directory.starts_with(home.path.join(&store)) {
                return Err(DENIED.into());
            }
            active(self.cancel)?;
            let recovery = home.ensure(&store, true)?;
            // Previously interrupted attempts, even unparseable ones, require
            // explicit review. Do not infer permission to resume or clean up.
            if !recovery.empty().unwrap_or(false) {
                return Err(Install::RecoveryRequired);
            }
            let apps = home.ensure("Applications", false)?;
            ancestors.push(home);
            let candidate = self.unpack_archive(&work)?;
            Ok(Ready {
                ancestors,
                system,
                apps,
                recovery,
                work,
                candidate,
            })
        }

        fn inspect(&self, ready: &Ready, path: &Path) -> Result<BundleEvidence> {
            self.user()?;
            ready.roots()?;
            let live = path == self.plan.destination;
            ready.slots(self.plan, live)?;
            if !live && path != self.plan.staged {
                let transaction = path.parent().ok_or(REJECT)?;
                self.review(ready, transaction, mac_swap::Review::Original)?;
            }
            ready.candidate.confirm(path)?;
            let proof = mac_bundle::inspect(self.plan.tool, path, &self.system_version)?;
            ready.candidate.confirm(path)?;
            ready.slots(self.plan, live)?;
            Ok(proof)
        }

        fn promote(
            &self,
            ready: &Ready,
            verify_and_seal: impl FnOnce(&Path) -> Result<()>,
        ) -> Outcome<mac_swap::Replacement> {
            self.user()?;
            ready.roots()?;
            ready.slots(self.plan, false)?;
            ready.candidate.confirm(&self.plan.staged)?;
            if !ready.recovery.empty().unwrap_or(false) {
                return Err(Install::RecoveryRequired);
            }
            active(self.cancel)?;
            let moved = mac_swap::promote(
                self.plan.tool,
                &self.plan.staged,
                &self.plan.destination,
                None, // Always NOREPLACE. An empty directory is still an occupant.
                &ready.recovery.path,
                verify_and_seal,
            );
            match moved {
                Ok(tx) => Ok(tx),
                Err(reason) if ready.recovery.empty().unwrap_or(false) => Err(reason.into()),
                Err(_) => Err(Install::RecoveryRequired),
            }
        }

        fn settle(
            &self,
            ready: &Ready,
            pending: mac_swap::Replacement,
            commit: bool,
        ) -> Result<()> {
            let dir = pending.directory().to_owned();
            self.review(ready, &dir, mac_swap::Review::AwaitingVerification)?;
            ready.candidate.confirm(&self.plan.destination)?;
            if commit {
                ready.slots(self.plan, true)?;
            }
            pending.finish_replacement(commit)?;
            let expected = if commit {
                mac_swap::Review::Committed
            } else {
                mac_swap::Review::Restored
            };
            self.review(ready, &dir, expected)?;
            if commit {
                ready.candidate.confirm(&self.plan.destination)?;
                ready.slots(self.plan, true)?;
                if mac_swap::retire_first(
                    self.plan.tool,
                    &self.plan.destination,
                    &dir,
                    &ready.recovery.path,
                )
                .is_err()
                {
                    self.cleanup_pending.set(true);
                }
            }
            Ok(())
        }
    }

    /// The host creates the private xm-mac-* download attempt below the
    /// authenticated user's home, outside Applications. Pass the still-open
    /// verified archive before the verify-only path extracts or closes it.
    /// guard captures this job's tool, archive, cancellation latch and lease.
    /// Only Ok(Installed) permits the caller to start post-install processing.
    pub fn install(
        tool: Tool,
        archive: &DesktopArchive,
        cancel: &AtomicBool,
        guard: impl FnMut(Checkpoint, &Path) -> Result<()>,
    ) -> Outcome<(Installed, bool)> {
        active(cancel)?;
        let (uid, home) = current_user()?;
        let (arch, system_version) = mac_bundle::machine()?;
        let version = archive.version.as_deref().ok_or(INVALID)?;
        let plan = Plan::new(tool, arch, version, archive.directory(), &home)?;
        let host = Native {
            plan: &plan,
            archive,
            cancel,
            uid,
            home,
            system_version,
            cleanup_pending: std::cell::Cell::new(false),
        };
        let app = run(&plan, &host, cancel, guard)?;
        Ok((app, host.cleanup_pending.get()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::cell::RefCell;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Case {
        Good,
        Denied,
        Already,
        Unknown,
        Race,
        WrongArchive,
        WrongTeam,
        ChangedInTransit,
        CancelSeal,
        LateCancel,
        WrongVersion,
        WrongInventory,
        LostLock,
        FailedCommit,
        FailedRestore,
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Event {
        Confirm,
        Unpack,
        Staged,
        Moved,
        Seal,
        Rename,
        Live,
        Finish,
        Commit,
        Restore,
    }

    struct Fake<'a> {
        plan: &'a Plan<'a>,
        cancel: &'a AtomicBool,
        case: Case,
        log: RefCell<Vec<Event>>,
    }

    impl Fake<'_> {
        fn event(&self, event: Event) {
            self.log.borrow_mut().push(event);
        }

        fn guard(&self, point: Checkpoint, path: &Path) -> Result<()> {
            assert_eq!(path, self.plan.destination);
            match point {
                Checkpoint::Confirm => {
                    self.event(Event::Confirm);
                    if self.case == Case::Denied {
                        return Err(DENIED);
                    }
                }
                Checkpoint::Check => active(self.cancel)?,
                Checkpoint::Seal => {
                    self.event(Event::Seal);
                    if self.case == Case::CancelSeal {
                        self.cancel.store(true, Ordering::Release);
                    }
                    active(self.cancel)?;
                }
                Checkpoint::Finish => {
                    self.event(Event::Finish);
                    if self.case == Case::LostLock {
                        return Err(DENIED);
                    }
                }
            }
            Ok(())
        }
    }

    impl Backend for Fake<'_> {
        type Ready = ();
        type Pending = ();

        fn inventory(&self) -> Result<Option<String>> {
            let log = self.log.borrow();
            if log.contains(&Event::Rename) {
                return Ok((self.case != Case::WrongInventory).then(|| self.plan.version.into()));
            }
            match self.case {
                Case::Already => Ok(Some("1.0.0".into())),
                Case::Unknown => Err(REJECT),
                Case::Race if log.contains(&Event::Moved) => Ok(Some("2.0.0".into())),
                _ => Ok(None),
            }
        }

        fn unpack(&self) -> Outcome<()> {
            self.event(Event::Unpack);
            if self.case == Case::WrongArchive {
                return Err(INVALID.into());
            }
            Ok(())
        }

        fn inspect(&self, _: &(), path: &Path) -> Result<BundleEvidence> {
            let Identity::MacBundle {
                bundle,
                identifier,
                team,
                ..
            } = self.plan.target.identity()
            else {
                unreachable!()
            };
            let mut proof = BundleEvidence {
                bundle: bundle.into(),
                identifier: identifier.into(),
                team: team.into(),
                version: self.plan.version.into(),
                arch: "arm64".into(),
                codesign_ok: true,
                gatekeeper_ok: true,
                plain_bundle: true,
                minimum_os_met: true,
            };
            if path == self.plan.staged {
                self.event(Event::Staged);
                if self.case == Case::WrongTeam {
                    proof.team = "OTHER".into();
                }
            } else if path == self.plan.destination {
                self.event(Event::Live);
                if self.case == Case::WrongVersion {
                    proof.version = "1.0.0".into();
                }
                if self.case == Case::FailedRestore {
                    proof.gatekeeper_ok = false;
                }
            } else {
                self.event(Event::Moved);
                if self.case == Case::ChangedInTransit {
                    // Each proof is individually valid but is not the same app.
                    proof.arch = "universal".into();
                }
            }
            Ok(proof)
        }

        fn promote(&self, _: &(), seal: impl FnOnce(&Path) -> Result<()>) -> Outcome<()> {
            let moved = Path::new("transaction").join(self.plan.staged.file_name().unwrap());
            seal(&moved)?;
            self.event(Event::Rename);
            if self.case == Case::LateCancel {
                self.cancel.store(true, Ordering::Release);
            }
            Ok(())
        }

        fn settle(&self, _: &(), _: (), commit: bool) -> Result<()> {
            self.event(if commit {
                Event::Commit
            } else {
                Event::Restore
            });
            if matches!(self.case, Case::FailedCommit | Case::FailedRestore) {
                Err(REJECT)
            } else {
                Ok(())
            }
        }
    }

    fn simulate(tool: Tool, case: Case) -> (Outcome<Installed>, Vec<Event>) {
        let plan = Plan::new(
            tool,
            "arm64",
            "26.12.3",
            Path::new("xm-mac-test"),
            Path::new("home"),
        )
        .unwrap();
        assert_eq!(plan.tool, tool);
        let cancel = AtomicBool::new(false);
        let fake = Fake {
            plan: &plan,
            cancel: &cancel,
            case,
            log: RefCell::new(Vec::new()),
        };
        let result = run(&plan, &fake, &cancel, |p, dest| fake.guard(p, dest));
        (result, fake.log.into_inner())
    }

    #[test]
    fn only_verified_first_installs_commit_even_if_cancellation_arrives_after_sealing() {
        use Event::*;
        for (tool, name) in [
            (Tool::ClaudeDesktop, "Claude.app"),
            (Tool::CodexDesktop, "ChatGPT.app"),
            (Tool::AntigravityDesktop, "Antigravity.app"),
        ] {
            for case in [Case::Good, Case::LateCancel] {
                let (result, log) = simulate(tool, case);
                assert_eq!(
                    result,
                    Ok(Installed {
                        path: Path::new("home").join("Applications").join(name),
                        version: "26.12.3".into(),
                    })
                );
                assert_eq!(
                    log,
                    [
                        Confirm, Unpack, Staged, Moved, Seal, Rename, Live, Finish, Commit
                    ]
                );
            }
        }
    }

    #[test]
    fn refuses_existing_unknown_unapproved_or_changed_candidates_without_a_live_rename() {
        for (case, expected, last) in [
            (Case::Denied, Install::Failed(DENIED), Event::Confirm),
            (Case::Already, Install::Unchanged, Event::Confirm),
            (Case::Unknown, Install::Failed(REJECT), Event::Confirm),
            (Case::WrongArchive, Install::Failed(INVALID), Event::Unpack),
            (Case::WrongTeam, Install::Failed(INVALID), Event::Staged),
            (
                Case::ChangedInTransit,
                Install::Failed(INVALID),
                Event::Moved,
            ),
            (Case::Race, Install::Failed(REJECT), Event::Moved),
            (Case::CancelSeal, Install::Cancelled, Event::Seal),
        ] {
            let (result, log) = simulate(Tool::CodexDesktop, case);
            assert_eq!(result, Err(expected), "{case:?}");
            assert_eq!(log.last(), Some(&last));
            assert!(!log.contains(&Event::Rename));
        }
    }

    #[test]
    fn readback_failure_restores_only_our_candidate_and_uncertain_settlement_never_retries() {
        for (case, expected, last) in [
            (Case::WrongVersion, Install::Failed(INVALID), Event::Restore),
            (
                Case::WrongInventory,
                Install::Failed(REJECT),
                Event::Restore,
            ),
            (Case::LostLock, Install::RecoveryRequired, Event::Finish),
            (Case::FailedCommit, Install::RecoveryRequired, Event::Commit),
            (
                Case::FailedRestore,
                Install::RecoveryRequired,
                Event::Restore,
            ),
        ] {
            let (result, log) = simulate(Tool::ClaudeDesktop, case);
            assert_eq!(result, Err(expected));
            assert_eq!(log.last(), Some(&last));
            assert_eq!(log.iter().filter(|&&e| e == Event::Rename).count(), 1);
        }
    }

    #[test]
    fn home_and_acl_checks_reject_ambiguous_or_shared_paths() {
        assert_eq!(home_name("/Users/小明"), Ok("小明"));
        for bad in [
            "",
            "/Users/",
            "/Users/.",
            "/Users/a/b",
            "/Users/a:bad",
            "/tmp/me",
        ] {
            assert_eq!(home_name(bad), Err(DENIED));
        }
        assert!(directory_acl_ok(
            b"drwx------  3 501 20 96 Dec 17 08:00 /Users/me\n"
        ));
        assert!(directory_acl_ok(
            b"drwx------+ 3 501 20 96 Dec 17 08:00 /Users/me\n 0: group:everyone deny delete\n"
        ));
        for bad in [
            &b""[..],
            b"lrwx------ 3 me\n",
            b"drwx------+ 3 me\n",
            b"drwx------@ 3 me\n 0: group:everyone allow add_file\n",
            b"drwx------+ 3 me\n 0: group:everyone deny delete\n 1: user:other allow write\n",
            b"drwx------ 3 me",
        ] {
            assert!(!directory_acl_ok(bad));
        }
    }

    #[test]
    fn binds_the_entire_archive_to_the_original_verified_bytes_before_unpacking() {
        let bytes = [9u8; 32];
        let digest: [u8; 32] = Sha256::digest(bytes).into();
        let cancel = AtomicBool::new(false);
        assert_eq!(verify_bytes(&bytes[..], 32, digest, &cancel), Ok(()));
        for size in [0, 31, 33, u64::MAX] {
            assert_eq!(
                verify_bytes(&bytes[..], size, digest, &cancel),
                Err(INVALID)
            );
        }
        assert_eq!(verify_bytes(&bytes[..], 32, [0; 32], &cancel), Err(INVALID));
        cancel.store(true, Ordering::Release);
        assert_eq!(
            verify_bytes(&bytes[..], 32, digest, &cancel),
            Err(Failure::Cancelled)
        );
    }
}
