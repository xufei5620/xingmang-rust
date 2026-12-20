//! Explicit project actions. No home discovery, automatic creation or launch.
//! The host asks before calling inspect, only for a selected ordinary project,
//! Desktop, Documents or Downloads. A receipt never grants launch permission.

use crate::{StorageError, local, profile_tx::standing_io::directory_id};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

type Identity = (u64, u64);
type Result<T> = std::result::Result<T, &'static str>;
const CONTAINER: &str = "XingmangProjects";
const MAX_PROJECTS: usize = 99;
const TIMEOUT: Duration = Duration::from_secs(3);
const CHANGED: &str = "项目位置已变化、不可访问或包含链接，请重新选择。";
const CANCELLED: &str = "已取消新建项目。";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Writability {
    Writable,
    Denied,
    ReadOnly,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Failure {
    Changed,
    Denied,
    ReadOnly,
    Full,
    Exhausted,
    Other,
}

impl Failure {
    fn message(self) -> &'static str {
        match self {
            Self::Changed => CHANGED,
            Self::Denied => "没有权限新建项目，请选择其他文件夹。",
            Self::ReadOnly => "磁盘只读，请选择其他位置新建项目。",
            Self::Full => "磁盘空间不足，请清理后再新建项目。",
            Self::Exhausted => "项目文件夹中同名目录过多，请自行选择项目位置。",
            Self::Other => "无法新建项目，请检查文件夹和磁盘状态。",
        }
    }

    fn from_io(error: &io::Error) -> Self {
        // A temporary-file error may wrap the system error with a path. Never
        // propagate that text. In particular, write protection is not an ACL.
        let mut failure = Self::Other;
        let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error);
        for _ in 0..5 {
            let Some(source) = cause else { break };
            let Some(current) = source.downcast_ref::<io::Error>() else {
                cause = source.source();
                continue;
            };
            #[cfg(windows)]
            match current.raw_os_error() {
                Some(19) => return Self::ReadOnly,
                Some(39 | 112) => return Self::Full,
                _ => {}
            }
            match current.kind() {
                ErrorKind::ReadOnlyFilesystem => return Self::ReadOnly,
                ErrorKind::StorageFull | ErrorKind::QuotaExceeded => return Self::Full,
                ErrorKind::PermissionDenied => failure = Self::Denied,
                _ => {}
            }
            cause = current
                .get_ref()
                .map(|e| e as &(dyn std::error::Error + 'static));
        }
        failure
    }
}

type Attempt<T> = std::result::Result<T, Failure>;

fn verify(path: &Path, expected: Identity) -> Attempt<()> {
    if directory_id(path).ok() == Some(expected) {
        Ok(())
    } else {
        Err(Failure::Changed)
    }
}

// Do not hold locks while the user is deciding. During a write, pin the
// selected directory, reject a redirected final component and compare the
// handle to the original selection. Windows denies rename while pinned.
struct Pinned<'a> {
    path: &'a Path,
    identity: Identity,
    _handle: File,
}

impl<'a> Pinned<'a> {
    fn new(path: &'a Path, expected: Identity) -> Attempt<Self> {
        verify(path, expected)?;
        let mut options = File::options();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options
                .access_mode(0x80 | 0x1) // READ_ATTRIBUTES | LIST_DIRECTORY
                .share_mode(0x1 | 0x2)
                .custom_flags(0x0200_0000 | 0x0020_0000); // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
        }
        let handle = options.open(path).map_err(|_| Failure::Changed)?;
        let meta = handle.metadata().map_err(|_| Failure::Changed)?;
        if !meta.is_dir() {
            return Err(Failure::Changed);
        }
        #[cfg(windows)]
        let identity = {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(Failure::Changed);
            }
            let info = winapi_util::file::information(&handle).map_err(|_| Failure::Changed)?;
            (info.volume_serial_number(), info.file_index())
        };
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino())
        };
        if identity != expected {
            return Err(Failure::Changed);
        }
        verify(path, identity)?;
        Ok(Self {
            path,
            identity,
            _handle: handle,
        })
    }

    fn check(&self) -> Attempt<()> {
        verify(self.path, self.identity)
    }

    fn target(&self) -> PathBuf {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            // Resolve children relative to the open directory, including when
            // an ancestor has been moved between verification and creation.
            PathBuf::from(format!("/proc/self/fd/{}", self._handle.as_raw_fd()))
        }
        #[cfg(not(target_os = "linux"))]
        self.path.to_owned()
    }
}

fn write_status(write: io::Result<()>) -> Writability {
    match write.as_ref().err().map(Failure::from_io) {
        None => Writability::Writable,
        Some(Failure::Denied) => Writability::Denied,
        Some(Failure::ReadOnly) => Writability::ReadOnly,
        _ => Writability::Unknown,
    }
}

fn probe(path: &Path, expected: Identity, deadline: Instant) -> Attempt<Writability> {
    let pinned = Pinned::new(path, expected)?;
    if Instant::now() >= deadline {
        return Ok(Writability::Unknown);
    }
    // An anonymous temporary file has no path-based destructor. The host
    // never removes a name in the user's directory or opens an existing file.
    let write = match tempfile::tempfile_in(pinned.target()) {
        Ok(mut file) => {
            pinned.check()?;
            if Instant::now() >= deadline {
                return Ok(Writability::Unknown);
            }
            file.write_all(b"ok")
        }
        Err(e) => Err(e),
    };
    pinned.check()?;
    Ok(write_status(write))
}

fn bounded_probe(
    timeout: Duration,
    task: impl FnOnce(Instant) -> Attempt<Writability> + Send + 'static,
) -> Result<Writability> {
    let deadline = Instant::now() + timeout;
    let (send, receive) = mpsc::channel();
    if std::thread::Builder::new()
        .spawn(move || {
            let _ = send.send(task(deadline));
        })
        .is_err()
    {
        return Ok(Writability::Unknown);
    }
    match receive.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(result) => result.map_err(Failure::message),
        Err(_) => Ok(Writability::Unknown),
    }
}

/// Only call after the user approves a probe for this selection. A timeout
/// is inconclusive. Revalidate the selection separately before any launch.
pub fn inspect(path: &Path, expected: Identity) -> Result<Writability> {
    if !path.is_absolute() || path.parent().is_none() {
        return Err(CHANGED);
    }
    let path = path.to_owned();
    bounded_probe(TIMEOUT, move |deadline| probe(&path, expected, deadline))
}

fn existing_id(path: &Path) -> Attempt<Option<Identity>> {
    match local::check_directory(path) {
        Ok(()) => directory_id(path).map(Some).map_err(|_| Failure::Changed),
        Err(StorageError::Io(e)) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(StorageError::Io(e)) => Err(Failure::from_io(&e)),
        Err(_) => Err(Failure::Changed),
    }
}

fn inside_one_drive(path: &Path, roots: &[PathBuf]) -> bool {
    fn folded(path: &Path) -> PathBuf {
        let text = path.to_string_lossy().to_lowercase();
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
    }
    let path = folded(path);
    path.components().any(|part| {
        let name = part.as_os_str().to_string_lossy();
        name == "onedrive"
            || name
                .strip_prefix("onedrive - ")
                .is_some_and(|s| !s.is_empty())
    }) || roots
        .iter()
        .any(|root| root.is_absolute() && path.starts_with(folded(root)))
}

fn new_folder(path: &Path) -> io::Result<()> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    builder.create(path)
}

fn project_name(index: usize) -> String {
    if index == 1 {
        "my-project".to_owned()
    } else {
        format!("my-project-{index}")
    }
}

struct Place {
    root: PathBuf,
    id: Identity,
    container: Option<Identity>,
}

impl Place {
    fn capture(root: &Path, id: Identity) -> Attempt<Self> {
        if root.parent().is_none() {
            return Err(Failure::Changed);
        }
        verify(root, id)?;
        let container = existing_id(&root.join(CONTAINER))?;
        verify(root, id)?;
        Ok(Self {
            root: root.to_owned(),
            id,
            container,
        })
    }

    fn create(self, moved: bool) -> Attempt<StarterReceipt> {
        let root = Pinned::new(&self.root, self.id)?;
        let path = self.root.join(CONTAINER);
        let container_id = match self.container {
            Some(id) => id,
            None => {
                let creation = new_folder(&root.target().join(CONTAINER));
                root.check()?;
                match creation {
                    Ok(()) => directory_id(&path).map_err(|_| Failure::Changed)?,
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(Failure::Changed),
                    Err(e) => return Err(Failure::from_io(&e)),
                }
            }
        };
        let container = Pinned::new(&path, container_id)?;
        for index in 1..=MAX_PROJECTS {
            let name = project_name(index);
            root.check()?;
            container.check()?;
            // Non-recursive mkdir is the only claim on the name. Even a
            // completely empty, pre-existing directory belongs to someone else.
            let creation = new_folder(&container.target().join(&name));
            root.check()?;
            container.check()?;
            match creation {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(Failure::from_io(&e)),
            }
            let project = path.join(&name);
            let id = directory_id(&project).map_err(|_| Failure::Changed)?;
            let receipt = StarterReceipt {
                project,
                id,
                root_id: self.id,
                container_id,
                moved,
                writability: Writability::Unknown,
            };
            receipt.verify()?;
            return Ok(receipt);
        }
        Err(Failure::Exhausted)
    }
}

/// A read-only, single-use preview, bound to the caller's system folders.
/// Supply the actual known Documents folder, and the OneDrive, OneDriveConsumer
/// and OneDriveCommercial roots (if available). No environment is read here.
#[must_use]
pub struct StarterPlan {
    home: Attempt<Place>,
    documents: Option<Attempt<Place>>,
}

impl StarterPlan {
    pub fn prepare(
        home: &Path,
        documents: Option<&Path>,
        one_drive_roots: &[PathBuf],
    ) -> Result<Self> {
        let documents = documents.filter(|p| {
            !cfg!(target_os = "macos")
                && p.is_absolute()
                && !(cfg!(windows) && inside_one_drive(p, one_drive_roots))
        });
        Self::capture(home, documents).map_err(Failure::message)
    }

    fn capture(home: &Path, documents: Option<&Path>) -> Attempt<Self> {
        if home.parent().is_none() {
            return Err(Failure::Changed);
        }
        let home_id = existing_id(home)?.ok_or(Failure::Changed)?;
        let home = Place::capture(home, home_id);
        let documents = match documents {
            Some(path) => match existing_id(path) {
                Ok(Some(id)) if id != home_id => Some(Place::capture(path, id)),
                Ok(_) => None,
                Err(Failure::Denied) => Some(Err(Failure::Denied)),
                Err(e) => return Err(e),
            },
            None => None,
        };
        // A rejected Documents path may only fall back for a permission
        // refusal. Missing or cloud-synced Documents starts in home directly.
        match documents.as_ref() {
            Some(Err(Failure::Denied)) | Some(Ok(_)) => {}
            Some(Err(e)) => return Err(*e),
            None => {
                home.as_ref().map_err(|&e| e)?;
            }
        }
        Ok(Self { home, documents })
    }

    pub fn uses_documents(&self) -> bool {
        self.documents.is_some()
    }

    /// Call with the response to this particular preview. A declined or
    /// discarded plan has no side effects. Require a new plan for any retry.
    pub fn create(self, confirmed: bool) -> Result<StarterReceipt> {
        if !confirmed {
            return Err(CANCELLED);
        }
        self.create_with(|project| {
            inspect(project.path(), project.identity()).map_err(|_| Failure::Changed)
        })
        .map_err(Failure::message)
    }

    fn create_with(
        self,
        inspect_new: impl FnOnce(&StarterReceipt) -> Attempt<Writability>,
    ) -> Attempt<StarterReceipt> {
        let Some(documents) = self.documents else {
            return self.home?.create(false);
        };
        match documents.and_then(|place| place.create(false)) {
            Ok(mut project) => {
                project.writability = inspect_new(&project)?;
                project.verify()?;
                if project.writability != Writability::Denied {
                    // Even a failed extra probe cannot undo a successful
                    // mkdir or silently move the project to another volume.
                    return Ok(project);
                }
                project.remove_if_empty()?;
            }
            Err(Failure::Denied) => {}
            Err(e) => return Err(e),
        }
        self.home?.create(true)
    }
}

/// Not printable: the host may show the location for this interaction, but
/// error messages and logs should only contain the static status text.
#[must_use]
pub struct StarterReceipt {
    project: PathBuf,
    id: Identity,
    root_id: Identity,
    container_id: Identity,
    moved: bool,
    writability: Writability,
}

impl StarterReceipt {
    pub fn path(&self) -> &Path {
        &self.project
    }

    pub fn identity(&self) -> Identity {
        self.id
    }

    pub fn moved_from_documents(&self) -> bool {
        self.moved
    }

    /// Home placements are not probed. Unknown does not imply write access.
    pub fn writability(&self) -> Writability {
        self.writability
    }

    pub fn check(&self) -> Result<()> {
        self.verify().map_err(Failure::message)
    }

    fn verify(&self) -> Attempt<()> {
        let container = self.project.parent().ok_or(Failure::Changed)?;
        verify(container.parent().ok_or(Failure::Changed)?, self.root_id)?;
        verify(container, self.container_id)?;
        verify(&self.project, self.id)
    }

    // Consumes the only proof of creation. An unremovable directory or one
    // that has acquired files is left intact. Never remove the container.
    fn remove_if_empty(self) -> Attempt<()> {
        let parent = self.project.parent().ok_or(Failure::Changed)?;
        let pinned = Pinned::new(parent, self.container_id)?;
        let target = pinned
            .target()
            .join(self.project.file_name().ok_or(Failure::Changed)?);
        self.verify()?;
        let _ = fs::remove_dir(target);
        pinned.check()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{TempDir, tempdir};

    fn fixture() -> (TempDir, PathBuf, PathBuf) {
        let tmp = tempdir().unwrap();
        let home = tmp.path().join("home");
        let docs = home.join("Documents");
        fs::create_dir(&home).unwrap();
        fs::create_dir(&docs).unwrap();
        (tmp, home, docs)
    }

    fn first(parent: &Path) -> PathBuf {
        parent.join(CONTAINER).join("my-project")
    }

    #[test]
    fn probes_only_the_selected_identity_and_leaves_existing_files_alone() {
        let (_tmp, home, path) = fixture();
        let existing = path.join(".write-check-0000000000000000.tmp");
        fs::write(&existing, b"keep").unwrap();
        let id = directory_id(&path).unwrap();
        assert_eq!(inspect(&path, id), Ok(Writability::Writable));
        assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
        assert_eq!(fs::read(&existing).unwrap(), b"keep");
        fs::rename(&path, home.join("previous")).unwrap();
        fs::create_dir(&path).unwrap();
        assert_eq!(inspect(&path, id), Err(CHANGED));
        assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
        assert_eq!(inspect(Path::new("relative"), id), Err(CHANGED));
    }

    #[test]
    fn storage_and_timeout_failures_are_not_permission_denials() {
        let status = |kind: ErrorKind| write_status(Err(kind.into()));
        assert_eq!(status(ErrorKind::PermissionDenied), Writability::Denied);
        assert_eq!(status(ErrorKind::ReadOnlyFilesystem), Writability::ReadOnly);
        let wrapped = io::Error::new(
            ErrorKind::PermissionDenied,
            io::Error::from(ErrorKind::StorageFull),
        );
        assert_eq!(write_status(Err(wrapped)), Writability::Unknown);
        for kind in [
            ErrorKind::StorageFull,
            ErrorKind::TimedOut,
            ErrorKind::NotFound,
            ErrorKind::AlreadyExists,
        ] {
            assert_eq!(status(kind), Writability::Unknown);
        }
        let (resume, blocked) = mpsc::channel::<()>();
        let result = bounded_probe(Duration::from_millis(10), move |_| {
            let _ = blocked.recv();
            Ok(Writability::Denied)
        });
        drop(resume);
        assert_eq!(result, Ok(Writability::Unknown));
        #[cfg(windows)]
        {
            assert_eq!(
                write_status(Err(io::Error::from_raw_os_error(19))),
                Writability::ReadOnly
            );
            for code in [39, 112] {
                assert_eq!(
                    Failure::from_io(&io::Error::from_raw_os_error(code)),
                    Failure::Full
                );
            }
        }
    }

    #[test]
    fn preview_and_cancellation_never_create_anything() {
        let (_tmp, home, docs) = fixture();
        let plan = StarterPlan::prepare(&home, Some(&docs), &[]).unwrap();
        assert_eq!(plan.uses_documents(), !cfg!(target_os = "macos"));
        assert_eq!(plan.create(false).err(), Some(CANCELLED));
        drop(StarterPlan::prepare(&home, None, &[]).unwrap());
        assert!(!home.join(CONTAINER).exists());
        assert!(!docs.join(CONTAINER).exists());
    }

    #[test]
    fn missing_documents_uses_home_directly_without_an_extra_probe() {
        let (_tmp, home, _) = fixture();
        let missing = home.join("absent");
        let plan = StarterPlan::prepare(&home, Some(&missing), &[]).unwrap();
        assert!(!plan.uses_documents());
        let receipt = plan.create_with(|_| panic!("unexpected probe")).unwrap();
        assert_eq!(receipt.path(), first(&home));
        assert!(!receipt.moved_from_documents());
        assert_eq!(receipt.writability(), Writability::Unknown);
        assert!(!missing.exists());
    }

    #[test]
    fn cloud_detection_matches_whole_components_and_the_supplied_roots() {
        let (_tmp, home, _) = fixture();
        let roots = [home.join("Cloud")];
        for name in ["onedrive", "OneDrive - 公司", "CLOUD"] {
            assert!(inside_one_drive(&home.join(name).join("Documents"), &roots));
        }
        assert!(!inside_one_drive(
            &home.join("CloudBackup").join("Documents"),
            &roots
        ));
        assert!(!inside_one_drive(&home.join("OneDriveBackup"), &roots));
    }

    #[test]
    fn successful_creation_preserves_taken_names_and_rechecks_its_receipt() {
        let (_tmp, home, docs) = fixture();
        let parent = docs.join(CONTAINER);
        fs::create_dir(&parent).unwrap();
        fs::create_dir(first(&docs)).unwrap();
        let other = parent.join("my-project-2");
        fs::write(&other, b"existing").unwrap();
        let plan = StarterPlan::capture(&home, Some(&docs)).unwrap();
        let receipt = plan.create(true).unwrap();
        assert_eq!(receipt.path(), parent.join("my-project-3"));
        assert_eq!(receipt.writability(), Writability::Writable);
        assert_eq!(fs::read_dir(receipt.path()).unwrap().count(), 0);
        assert!(first(&docs).is_dir());
        assert_eq!(fs::read(other).unwrap(), b"existing");
        receipt.check().unwrap();
        fs::rename(receipt.path(), parent.join("original")).unwrap();
        fs::create_dir(receipt.path()).unwrap();
        assert_eq!(receipt.check(), Err(CHANGED));
    }

    #[test]
    fn all_ninety_nine_names_taken_never_switches_locations() {
        let (_tmp, home, docs) = fixture();
        let parent = docs.join(CONTAINER);
        fs::create_dir(&parent).unwrap();
        for index in 1..=99 {
            fs::create_dir(parent.join(project_name(index))).unwrap();
        }
        let plan = StarterPlan::capture(&home, Some(&docs)).unwrap();
        assert_eq!(plan.create(true).err(), Some(Failure::Exhausted.message()));
        assert_eq!(fs::read_dir(parent).unwrap().count(), 99);
        assert!(!home.join(CONTAINER).exists());
    }

    #[test]
    fn only_a_denied_creation_falls_back_and_no_second_probe_runs() {
        let (_tmp, home, docs) = fixture();
        for failure in [
            Failure::Full,
            Failure::ReadOnly,
            Failure::Other,
            Failure::Denied,
        ] {
            let mut plan = StarterPlan::capture(&home, Some(&docs)).unwrap();
            plan.documents = Some(Err(failure));
            let result = plan.create_with(|_| panic!("no directory to probe"));
            if failure == Failure::Denied {
                let receipt = result.unwrap();
                assert!(receipt.moved_from_documents());
                assert_eq!(receipt.path(), first(&home));
            } else {
                assert_eq!(result.err(), Some(failure));
                assert!(!home.join(CONTAINER).exists());
            }
        }
    }

    #[test]
    fn denied_probe_removes_only_our_own_empty_project() {
        for occupied in [false, true] {
            let (_tmp, home, docs) = fixture();
            let plan = StarterPlan::capture(&home, Some(&docs)).unwrap();
            let receipt = plan
                .create_with(|project| {
                    if occupied {
                        fs::write(project.path().join("keep"), b"unrelated").unwrap();
                    }
                    Ok(Writability::Denied)
                })
                .unwrap();
            assert_eq!(receipt.path(), first(&home));
            assert!(receipt.moved_from_documents());
            assert_eq!(first(&docs).exists(), occupied);
            assert!(docs.join(CONTAINER).is_dir());
            if occupied {
                assert_eq!(fs::read(first(&docs).join("keep")).unwrap(), b"unrelated");
            }
        }
    }

    #[test]
    fn full_or_read_only_disk_during_extra_probe_keeps_the_created_folder() {
        for reason in [ErrorKind::StorageFull, ErrorKind::ReadOnlyFilesystem] {
            let (_tmp, home, docs) = fixture();
            let plan = StarterPlan::capture(&home, Some(&docs)).unwrap();
            let receipt = plan
                .create_with(|_| Ok(write_status(Err(reason.into()))))
                .unwrap();
            assert_eq!(receipt.path(), first(&docs));
            assert!(!receipt.moved_from_documents());
            assert!(!home.join(CONTAINER).exists());
            receipt.check().unwrap();
        }
    }

    #[test]
    fn replaced_root_or_container_invalidates_confirmation_before_creation() {
        for replace_root in [false, true] {
            let (_tmp, home, docs) = fixture();
            let container = docs.join(CONTAINER);
            fs::create_dir(&container).unwrap();
            let plan = StarterPlan::capture(&home, Some(&docs)).unwrap();
            let target = if replace_root { &docs } else { &container };
            fs::rename(target, home.join("previous")).unwrap();
            fs::create_dir(target).unwrap();
            assert_eq!(plan.create(true).err(), Some(CHANGED));
            assert_eq!(fs::read_dir(target).unwrap().count(), 0);
            assert!(!home.join(CONTAINER).exists());
        }
    }

    #[test]
    fn replacement_during_probe_cannot_authorize_its_removal() {
        let (_tmp, home, docs) = fixture();
        let plan = StarterPlan::capture(&home, Some(&docs)).unwrap();
        let result = plan.create_with(|project| {
            fs::rename(project.path(), docs.join("previous")).unwrap();
            fs::create_dir(project.path()).unwrap();
            Ok(Writability::Denied)
        });
        assert_eq!(result.err(), Some(Failure::Changed));
        assert!(first(&docs).is_dir());
        assert!(docs.join("previous").is_dir());
        assert!(!home.join(CONTAINER).exists());
    }

    #[cfg(unix)]
    #[test]
    fn linked_ancestors_and_containers_are_never_followed() {
        use std::os::unix::fs::symlink;
        let (tmp, home, docs) = fixture();
        let alias = tmp.path().join("alias");
        symlink(&home, &alias).unwrap();
        assert_eq!(
            inspect(&alias.join("Documents"), directory_id(&docs).unwrap()),
            Err(CHANGED)
        );
        let target = tmp.path().join("target");
        fs::create_dir(&target).unwrap();
        symlink(&target, docs.join(CONTAINER)).unwrap();
        assert_eq!(
            StarterPlan::capture(&home, Some(&docs)).err(),
            Some(Failure::Changed)
        );
        assert_eq!(fs::read_dir(target).unwrap().count(), 0);
    }
}
