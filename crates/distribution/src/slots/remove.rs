//! One-shot removal of the active, pinned preview bundle. No executable is run.
//! Confirmation never grants authority over older slots or a replacement file.
use super::{BUSY, Lock, MISSING, NONE, Result, Slots, Spec, decode, fingerprint, running, tools};
use crate::{Channel, Tool};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

const CHANGED: &str = "安装文件已变化或无法确认来源，已停止卸载，请重新检查。";
const IN_USE: &str = "程序文件正被占用或无权移除，请关闭工具后重试。";
const UNCERTAIN: &str = "卸载时工具记录发生变化，已停止清理。请重新检测，目录中可能还有程序文件。";

// Bound the inventory as strictly as fingerprint::digest bounds its input.
const MAX_ENTRIES: usize = 1024;
const MAX_DEPTH: usize = 24;

#[derive(Debug, Eq, PartialEq)]
#[must_use]
pub enum RemovalOutcome {
    Removed,
    /// The marker is disabled. Never take this path as permission to remove
    /// the directory or retry against its contents without fresh evidence.
    Residual {
        directory: PathBuf,
    },
}

// Even a read handle opened with FILE_SHARE_DELETE can prevent Windows
// from replacing the target of MoveFileExW. Retain volume + file ID and
// metadata across confirmation, never an open file or a pathname alone.
#[derive(Eq, PartialEq)]
struct Stamp {
    identity: (u64, u64),
    modified: std::time::SystemTime,
    length: u64,
}

impl Stamp {
    fn read(file: &File) -> Result<Self> {
        let meta = file.metadata().map_err(|_| CHANGED)?;
        Ok(Self {
            identity: tools::identity(file)?,
            modified: meta.modified().map_err(|_| CHANGED)?,
            length: meta.len(),
        })
    }
}

struct Pinned {
    path: PathBuf,
    stamp: Stamp,
}

impl Pinned {
    fn open(path: PathBuf) -> Result<Self> {
        let stamp = Stamp::read(&tools::open_source(&path)?)?;
        Ok(Self { path, stamp })
    }

    fn check_at(&self, path: &Path) -> Result<()> {
        if Stamp::read(&tools::open_source(path)?)? != self.stamp {
            return Err(CHANGED);
        }
        Ok(())
    }

    fn check(&self) -> Result<()> {
        self.check_at(&self.path)
    }

    #[cfg(windows)]
    fn deletable(&self) -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        // Request DELETE only after the publisher check. A signature reader
        // need not share DELETE, and no deletion is requested on close.
        self.check()?;
        let file = File::options()
            .access_mode(0x0001_0000 | 0x80) // DELETE | FILE_READ_ATTRIBUTES
            .share_mode(0x1 | 0x4) // Reject active writers.
            .custom_flags(0x0020_0000)
            .open(&self.path)
            .map_err(|_| IN_USE)?;
        if file
            .metadata()
            .map_err(|_| IN_USE)?
            .permissions()
            .readonly()
        {
            return Err(IN_USE);
        }
        if Stamp::read(&file)? != self.stamp {
            return Err(CHANGED);
        }
        Ok(())
    }

    fn retire(self, isolated: &Path, slots: &Slots<'_>, disabled: &Pinned) -> Result<()> {
        // Never unlink the public installation name. If a replacement wins a
        // race with the no-clobber move, preserve it in the isolated directory.
        // In particular, do not let a TempPath destructor unlink any name.
        let mut source =
            tempfile::TempPath::try_from_path(self.path.clone()).map_err(|_| CHANGED)?;
        source.disable_cleanup(true);
        check_disabled(slots, disabled)?;
        tools::check_directory(isolated.parent().ok_or(CHANGED)?)?;
        self.check()?;
        source.persist_noclobber(isolated).map_err(|_| IN_USE)?;
        check_disabled(slots, disabled)?;
        self.check_at(isolated)?;
        fs::remove_file(isolated).map_err(|_| IN_USE)
    }
}

// Keep directory names stable during the commit on supported Windows hosts.
// No directory handle survives its own empty-directory removal.
struct Directory {
    path: PathBuf,
    #[cfg(windows)]
    _guard: File,
}

impl Directory {
    fn pin(path: PathBuf) -> Result<Self> {
        tools::check_directory(&path)?;
        #[cfg(windows)]
        let _guard = {
            use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
            let file = File::options()
                .access_mode(0x80 | 0x1) // FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY
                .share_mode(0x1 | 0x2) // Deny renaming this directory.
                .custom_flags(0x0200_0000 | 0x0020_0000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
                .open(&path)
                .map_err(|_| IN_USE)?;
            let meta = file.metadata().map_err(|_| IN_USE)?;
            if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
                return Err(CHANGED);
            }
            file
        };
        Ok(Self {
            path,
            #[cfg(windows)]
            _guard,
        })
    }

    fn remove_empty(self, slots: &Slots<'_>, disabled: &Pinned) -> Result<()> {
        let path = self.path;
        #[cfg(windows)]
        drop(self._guard);
        check_disabled(slots, disabled)?;
        tools::check_directory(&path)?;
        fs::remove_dir(path).map_err(|_| IN_USE)
    }
}

/// Holds only the confirmation snapshot. Discarding it never changes
/// the installation or interferes with a concurrent installation.
#[must_use]
pub struct Removal {
    root: PathBuf,
    tool: Tool,
    channel: Channel,
    version: String,
    marker: Pinned,
    directory: PathBuf,
    directories: Vec<PathBuf>,
    files: Vec<Pinned>,
}

// Slots::open recovers an interrupted switch. Merely requesting a removal
// preview must never do that, create a tool directory, or adopt a pending ID.
pub(super) fn current<'a>(root: &'a Path, spec: &Spec) -> Result<Slots<'a>> {
    let tool = root.join("apps").join(spec.id());
    tools::check_directory(&tool)?;
    let lock = Lock::acquire(root)?;
    let previous = tools::marker(&tool)?;
    decode(previous.as_deref())?.ok_or(MISSING)?;
    Ok(Slots {
        root,
        tool,
        lock,
        previous,
        staging: None,
    })
}

fn check_disabled(slots: &Slots<'_>, marker: &Pinned) -> Result<()> {
    slots.lock.check(slots.root)?;
    if tools::marker(&slots.tool)?.as_deref() != Some(NONE) {
        return Err(BUSY);
    }
    marker.check()
}

fn verify_bundle(path: &Path, spec: &Spec, cancel: &AtomicBool) -> Result<PathBuf> {
    fingerprint::verify(path, spec, cancel).map_err(|error| match error {
        crate::CANCELLED => crate::CANCELLED,
        _ => CHANGED,
    })
}

pub fn preview(root: &Path, tool: Tool, cancel: &AtomicBool) -> Result<Removal> {
    preview_for(root, tool, Channel::Recommended, cancel)
}

pub fn preview_for(
    root: &Path,
    tool: Tool,
    channel: Channel,
    cancel: &AtomicBool,
) -> Result<Removal> {
    running(cancel)?;
    let spec = Spec::selected(tool, channel)?;
    Removal::capture(root, &spec, channel, cancel, verify_bundle)
}

impl Removal {
    pub fn tool(&self) -> Tool {
        self.tool
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    fn inventory(&mut self, path: &Path, depth: usize, cancel: &AtomicBool) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(CHANGED);
        }
        tools::check_directory(path)?;
        for entry in fs::read_dir(path).map_err(|_| CHANGED)? {
            running(cancel)?;
            if self.files.len() + self.directories.len() >= MAX_ENTRIES {
                return Err(CHANGED);
            }
            let item = entry.map_err(|_| CHANGED)?;
            let kind = item.file_type().map_err(|_| CHANGED)?;
            if kind.is_dir() {
                self.directories.push(item.path());
                self.inventory(&item.path(), depth + 1, cancel)?;
            } else if kind.is_file() {
                self.files.push(Pinned::open(item.path())?);
            } else {
                return Err(CHANGED);
            }
        }
        Ok(())
    }

    fn check_active(&self, slots: &Slots<'_>) -> Result<()> {
        if slots.previous()?.as_ref() != Some(&self.directory) {
            return Err(BUSY);
        }
        // All expected names must exist and the total must be exact. Do not
        // adopt a new file that arrived after the signed-tree verification.
        let mut remaining = self.files.len() + self.directories.len();
        for dir in std::iter::once(&self.directory).chain(&self.directories) {
            tools::check_directory(dir)?;
            for item in fs::read_dir(dir).map_err(|_| CHANGED)? {
                item.map_err(|_| CHANGED)?;
                remaining = remaining.checked_sub(1).ok_or(CHANGED)?;
            }
        }
        if remaining != 0 {
            return Err(CHANGED);
        }
        for file in &self.files {
            file.check()?;
        }
        slots.lock.check(slots.root)?;
        if tools::marker(&slots.tool)? != slots.previous {
            return Err(BUSY);
        }
        self.marker.check()
    }

    fn capture(
        root: &Path,
        spec: &Spec,
        channel: Channel,
        cancel: &AtomicBool,
        verify: impl FnOnce(&Path, &Spec, &AtomicBool) -> Result<PathBuf>,
    ) -> Result<Self> {
        running(cancel)?;
        let slots = current(root, spec)?;
        let directory = slots.previous()?.ok_or(MISSING)?;
        let mut plan = Self {
            root: root.to_owned(),
            tool: spec.tool,
            channel,
            version: spec.version.clone(),
            marker: Pinned::open(slots.tool.join("state"))?,
            directory: directory.clone(),
            directories: Vec::new(),
            files: Vec::new(),
        };
        plan.inventory(&directory, 0, cancel)?;
        verify(&directory, spec, cancel)?;
        plan.check_active(&slots)?;
        running(cancel)?;
        Ok(plan)
    }

    /// Consume exactly one confirmation. Cancellation ends at the marker
    /// switch. A partial cleanup must never re-enable a partial executable.
    pub fn apply(self, cancel: &AtomicBool) -> Result<RemovalOutcome> {
        let spec = self.selected()?;
        self.commit(&spec, cancel, verify_bundle)
    }

    fn selected(&self) -> Result<Spec> {
        Spec::selected(self.tool, self.channel)
    }

    fn commit(
        self,
        spec: &Spec,
        cancel: &AtomicBool,
        verify: impl FnOnce(&Path, &Spec, &AtomicBool) -> Result<PathBuf>,
    ) -> Result<RemovalOutcome> {
        running(cancel)?;
        if self.tool != spec.tool || self.version != spec.version {
            return Err(CHANGED);
        }
        let root = self.root.clone();
        let slots = current(&root, spec)?;
        self.check_active(&slots)?;
        let _root = Directory::pin(root.clone())?;
        let _apps = Directory::pin(root.join("apps"))?;
        let _tool = Directory::pin(slots.tool.clone())?;
        let bundle = Directory::pin(self.directory.clone())?;
        let directories = self
            .directories
            .iter()
            .cloned()
            .map(Directory::pin)
            .collect::<Result<Vec<_>>>()?;
        verify(&self.directory, spec, cancel)?;
        #[cfg(windows)]
        for file in &self.files {
            file.deletable()?;
        }
        self.check_active(&slots)?;
        running(cancel)?;
        tools::switch(&slots.tool, slots.previous.as_deref(), NONE)?;
        let disabled = Pinned::open(slots.tool.join("state")).map_err(|_| UNCERTAIN)?;
        check_disabled(&slots, &disabled).map_err(|_| UNCERTAIN)?;

        let _ = slots.forget_history();
        self.finish(&slots, &disabled, bundle, directories)
    }

    fn finish(
        mut self,
        slots: &Slots<'_>,
        disabled: &Pinned,
        bundle: Directory,
        directories: Vec<Directory>,
    ) -> Result<RemovalOutcome> {
        let result = self.cleanup(slots, disabled, bundle, directories);
        check_disabled(slots, disabled).map_err(|_| UNCERTAIN)?;
        if result.is_err()
            || !matches!(
                fs::symlink_metadata(&self.directory),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound
            )
        {
            return Ok(RemovalOutcome::Residual {
                directory: self.directory,
            });
        }
        Ok(RemovalOutcome::Removed)
    }

    fn cleanup(
        &mut self,
        slots: &Slots<'_>,
        disabled: &Pinned,
        bundle: Directory,
        directories: Vec<Directory>,
    ) -> Result<()> {
        check_disabled(slots, disabled)?;
        tools::check_directory(&self.directory)?;
        let mut builder = tempfile::Builder::new();
        builder
            .prefix(".remove-")
            .rand_bytes(16)
            .disable_cleanup(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let temp = builder.tempdir_in(&self.directory).map_err(|_| IN_USE)?;
        let isolated = Directory::pin(temp.keep())?;
        for (index, file) in self.files.drain(..).enumerate() {
            file.retire(&isolated.path.join(index.to_string()), slots, disabled)?;
        }
        isolated.remove_empty(slots, disabled)?;
        for dir in directories.into_iter().rev() {
            dir.remove_empty(slots, disabled)?;
        }
        bundle.remove_empty(slots, disabled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    static READY: AtomicBool = AtomicBool::new(false);

    struct Fixture {
        root: TempDir,
        spec: Spec,
        bundle: PathBuf,
        hash: String,
    }

    impl Fixture {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let spec = Spec::for_platform(Tool::Grok, "windows", "x86_64").unwrap();
            let bundle = Self::install(root.path(), &spec);
            let hash = fingerprint::digest(&bundle, &READY).unwrap();
            Self {
                root,
                spec,
                bundle,
                hash,
            }
        }

        fn install(root: &Path, spec: &Spec) -> PathBuf {
            let mut slots = Slots::open(root, spec).unwrap();
            let dir = slots.prepare().unwrap().to_owned();
            fs::write(dir.join(spec.entry()), b"fixture only").unwrap();
            fs::create_dir(dir.join("assets")).unwrap();
            fs::create_dir(dir.join("assets").join("empty")).unwrap();
            fs::write(dir.join("assets").join("notice"), b"notice").unwrap();
            slots.activate().unwrap();
            slots.finalize().unwrap();
            dir
        }

        fn executable(&self) -> PathBuf {
            self.bundle.join(self.spec.entry())
        }

        fn folder(&self) -> &Path {
            self.bundle.parent().unwrap()
        }

        fn marker(&self) -> Vec<u8> {
            tools::marker(self.folder()).unwrap().unwrap()
        }

        // No signed artifact is required for the state-machine tests. The
        // public API always uses verify_bundle, including publisher checks.
        fn verify(&self, path: &Path, spec: &Spec, cancel: &AtomicBool) -> Result<PathBuf> {
            if fingerprint::digest(path, cancel)? != self.hash {
                return Err(CHANGED);
            }
            Ok(path.join(spec.entry()))
        }

        fn plan(&self) -> Result<Removal> {
            Removal::capture(
                self.root.path(),
                &self.spec,
                Channel::Recommended,
                &READY,
                |p, s, c| self.verify(p, s, c),
            )
        }

        fn apply(&self, plan: Removal) -> Result<RemovalOutcome> {
            plan.commit(&self.spec, &READY, |p, s, c| self.verify(p, s, c))
        }
    }

    #[test]
    fn removes_only_the_confirmed_slot_without_starting_it() {
        let mut fixture = Fixture::new();
        let old = fixture.bundle.clone();
        fixture.bundle = Fixture::install(fixture.root.path(), &fixture.spec);
        let settings = fixture.root.path().join("settings");
        let neighbor = fixture.folder().join("history");
        fs::write(&settings, b"user settings").unwrap();
        fs::write(&neighbor, b"history").unwrap();
        let plan = fixture.plan().unwrap();
        assert_eq!(plan.tool(), Tool::Grok);
        assert_eq!(plan.version(), fixture.spec.version);
        assert_eq!(plan.file_count(), 2);
        assert_eq!(fixture.apply(plan), Ok(RemovalOutcome::Removed));
        assert_eq!(fixture.marker(), NONE);
        assert!(!fixture.bundle.exists());
        assert_eq!(fs::read(settings).unwrap(), b"user settings");
        assert_eq!(fs::read(neighbor).unwrap(), b"history");
        assert_eq!(fingerprint::digest(&old, &READY).unwrap(), fixture.hash);
        assert!(fixture.plan().is_err());
    }

    #[test]
    fn public_verifier_rejects_unsigned_synthetic_content() {
        let fixture = Fixture::new();
        let marker = fixture.marker();
        let result = Removal::capture(
            fixture.root.path(),
            &fixture.spec,
            Channel::Recommended,
            &READY,
            verify_bundle,
        );
        assert!(result.is_err());
        assert_eq!(fixture.marker(), marker);
        assert!(fixture.executable().is_file());
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn alternate_confirmation_cannot_fall_back_to_the_recommended_release() {
        let fixture = Fixture::new();
        let marker = fixture.marker();
        let alternate = Spec::selected(fixture.spec.tool, Channel::Alternate).unwrap();
        let capture = || {
            Removal::capture(
                fixture.root.path(),
                &alternate,
                Channel::Alternate,
                &READY,
                |p, s, c| fixture.verify(p, s, c),
            )
            .unwrap()
        };
        let plan = capture();
        assert_ne!(plan.version(), fixture.spec.version);
        assert_eq!(fixture.apply(plan), Err(CHANGED));
        assert_eq!(fixture.marker(), marker);
        let plan = capture();
        let selected = plan.selected().unwrap();
        assert_eq!(selected.tree, alternate.tree);
        assert_eq!(selected.version, alternate.version);
        assert_eq!(
            plan.commit(&selected, &READY, |p, s, c| fixture.verify(p, s, c)),
            Ok(RemovalOutcome::Removed)
        );
    }

    #[cfg(windows)]
    #[test]
    fn confirmation_dialog_leaves_every_marker_and_program_handle_closed() {
        use std::os::windows::fs::OpenOptionsExt;
        let fixture = Fixture::new();
        let plan = fixture.plan().unwrap();
        for path in [
            fixture.folder().join("state"),
            fixture.executable(),
            fixture.bundle.join("assets").join("notice"),
        ] {
            let _exclusive = File::options().read(true).share_mode(0).open(path).unwrap();
        }
        drop(plan);
    }

    #[test]
    fn preview_is_non_mutating_and_does_not_hold_the_install_lock() {
        let fixture = Fixture::new();
        let marker = fixture.marker();
        drop(fixture.plan().unwrap());
        let plan = fixture.plan().unwrap();
        let _lock = Lock::acquire(fixture.root.path()).unwrap();
        assert!(fixture.apply(plan).is_err());
        assert!(fixture.plan().is_err());
        assert_eq!(fixture.marker(), marker);
        assert_eq!(
            fingerprint::digest(&fixture.bundle, &READY).unwrap(),
            fixture.hash
        );
    }

    #[test]
    fn cancellation_after_verification_keeps_the_active_slot() {
        let fixture = Fixture::new();
        let marker = fixture.marker();
        let cancel = AtomicBool::new(false);
        let result = fixture
            .plan()
            .unwrap()
            .commit(&fixture.spec, &cancel, |p, s, c| {
                let verified = fixture.verify(p, s, c)?;
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                Ok(verified)
            });
        assert_eq!(result, Err(crate::CANCELLED));
        assert_eq!(fixture.marker(), marker);
        assert!(fixture.executable().is_file());
    }

    #[test]
    fn pending_install_is_never_recovered_by_removal_preview() {
        let fixture = Fixture::new();
        let mut slots = Slots::open(fixture.root.path(), &fixture.spec).unwrap();
        let pending = slots.prepare().unwrap().to_owned();
        slots.activate().unwrap();
        slots.keep();
        drop(slots);
        let marker = fixture.marker();
        assert!(fixture.plan().is_err());
        assert_eq!(fixture.marker(), marker);
        assert!(pending.is_dir());
        assert!(fixture.executable().is_file());
    }

    #[test]
    fn stale_confirmation_cannot_remove_a_reinstall_or_recreated_marker() {
        let fixture = Fixture::new();
        let plan = fixture.plan().unwrap();
        let marker = fixture.marker();
        tools::switch(fixture.folder(), Some(&marker), &marker).unwrap();
        assert!(fixture.apply(plan).is_err());
        let plan = fixture.plan().unwrap();
        let new = Fixture::install(fixture.root.path(), &fixture.spec);
        let latest = fixture.marker();
        assert!(fixture.apply(plan).is_err());
        assert_eq!(fixture.marker(), latest);
        assert!(fixture.executable().is_file());
        assert_eq!(fingerprint::digest(&new, &READY).unwrap(), fixture.hash);
    }

    #[test]
    fn byte_identical_replacement_and_in_place_change_are_both_rejected() {
        let fixture = Fixture::new();
        let marker = fixture.marker();
        let plan = fixture.plan().unwrap();
        let exe = fixture.executable();
        fs::rename(&exe, fixture.root.path().join("original")).unwrap();
        fs::write(&exe, b"fixture only").unwrap();
        assert!(fixture.apply(plan).is_err());
        let plan = fixture.plan().unwrap();
        fs::write(&exe, b"other binary").unwrap();
        assert!(fixture.apply(plan).is_err());
        assert_eq!(fs::read(exe).unwrap(), b"other binary");
        assert_eq!(fixture.marker(), marker);
    }

    #[test]
    fn file_added_during_recheck_is_never_adopted() {
        let fixture = Fixture::new();
        let marker = fixture.marker();
        let extra = fixture.bundle.join("assets").join("unrelated");
        let plan = fixture.plan().unwrap();
        let result = plan.commit(&fixture.spec, &READY, |p, s, c| {
            let path = fixture.verify(p, s, c)?;
            fs::write(&extra, b"user data").unwrap();
            Ok(path)
        });
        assert!(result.is_err());
        assert_eq!(fixture.marker(), marker);
        assert_eq!(fs::read(extra).unwrap(), b"user data");
    }

    #[test]
    fn hard_links_never_authorize_removing_an_external_file() {
        let fixture = Fixture::new();
        let marker = fixture.marker();
        let plan = fixture.plan().unwrap();
        let outside = fixture.root.path().join("outside");
        fs::hard_link(fixture.executable(), &outside).unwrap();
        assert!(fixture.apply(plan).is_err());
        assert!(fixture.plan().is_err());
        assert_eq!(fixture.marker(), marker);
        assert_eq!(fs::read(outside).unwrap(), b"fixture only");
    }

    #[cfg(unix)]
    #[test]
    fn directory_links_are_refused_without_following_the_target() {
        let fixture = Fixture::new();
        let plan = fixture.plan().unwrap();
        let outside = fixture.root.path().join("outside");
        let assets = fixture.bundle.join("assets");
        fs::rename(&assets, &outside).unwrap();
        std::os::unix::fs::symlink(&outside, assets).unwrap();
        assert!(fixture.apply(plan).is_err());
        assert!(fixture.plan().is_err());
        assert_eq!(fs::read(outside.join("notice")).unwrap(), b"notice");
    }

    #[cfg(windows)]
    #[test]
    fn denied_delete_sharing_fails_before_disabling_the_tool() {
        use std::os::windows::fs::OpenOptionsExt;
        let fixture = Fixture::new();
        let plan = fixture.plan().unwrap();
        let marker = fixture.marker();
        let _busy = File::options()
            .read(true)
            .share_mode(0x1)
            .open(fixture.executable())
            .unwrap();
        assert_eq!(fixture.apply(plan), Err(IN_USE));
        assert_eq!(fixture.marker(), marker);
        assert!(fixture.executable().is_file());
    }

    #[test]
    fn post_commit_replacement_is_preserved_and_reported_as_residual() {
        let fixture = Fixture::new();
        let plan = fixture.plan().unwrap();
        let slots = current(fixture.root.path(), &fixture.spec).unwrap();
        let bundle = Directory::pin(fixture.bundle.clone()).unwrap();
        let dirs = plan
            .directories
            .iter()
            .cloned()
            .map(Directory::pin)
            .collect::<Result<Vec<_>>>()
            .unwrap();
        tools::switch(&slots.tool, slots.previous.as_deref(), NONE).unwrap();
        let disabled = Pinned::open(slots.tool.join("state")).unwrap();
        let exe = fixture.executable();
        fs::rename(&exe, fixture.root.path().join("old")).unwrap();
        fs::write(&exe, b"fixture only").unwrap();
        assert_eq!(
            plan.finish(&slots, &disabled, bundle, dirs),
            Ok(RemovalOutcome::Residual {
                directory: fixture.bundle.clone(),
            })
        );
        assert_eq!(fixture.marker(), NONE);
        assert_eq!(fs::read(exe).unwrap(), b"fixture only");
    }
}
