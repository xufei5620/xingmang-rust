//! Each installation owns a fresh bundle. The only switch is a small marker,
//! written under an OS lock. Config files live outside this directory.
use crate::{Result, Spec, fingerprint, probe, running};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;
use xingmang_storage::tools::{self, Lock};

pub(crate) mod remove;
pub(super) mod revert;

const PREFIX: &str = "version-";
const NONE: &[u8] = b"disabled\n";
const BUSY: &str = "工具记录已被其他程序修改，请重新检查。";
const ROOT_ERROR: &str = "无法创建临时安装目录。";
const MISSING: &str = "尚未在预览区安装这个版本。";

fn decode(value: Option<&[u8]>) -> Result<Option<&str>> {
    match value {
        None | Some(NONE) => Ok(None),
        Some(bytes) => {
            let id = std::str::from_utf8(bytes).map_err(|_| BUSY)?;
            let suffix = id.strip_prefix(PREFIX).ok_or(BUSY)?;
            if suffix.len() != 16 || !suffix.bytes().all(|c| c.is_ascii_alphanumeric()) {
                return Err(BUSY);
            }
            Ok(Some(id))
        }
    }
}

// In-flight markers are never accepted by readers as active. If the process
// exits before the second probe, recover the prior pointer under the same
// lock. Never remove files found while recovering a previous process.
const PENDING: &[u8] = b"XM-SWITCH-1\n";

/// Read-only snapshot for version queries. A present marker with unrecognised
/// content is different from an absent installation. Never recover on a read.
pub(super) fn read_version(
    root: &Path,
    tool: crate::Tool,
    cancel: &AtomicBool,
) -> Result<Option<(String, Option<String>)>> {
    running(cancel)?;
    let spec = Spec::current(tool)?;
    let apps = root.join("apps");
    let slot = apps.join(spec.id());
    for path in [root, apps.as_path(), slot.as_path()] {
        match std::fs::symlink_metadata(path) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(BUSY),
            Ok(_) => tools::check_directory(path)?,
        }
    }
    let marker = tools::marker(&slot)?;
    let Some(id) = decode(marker.as_deref())? else {
        return Ok(None);
    };
    let dir = slot.join(id);
    tools::check_directory(&dir)?;
    let digest = fingerprint::digest(&dir, cancel)?;
    let mut version = None;
    for channel in [crate::Channel::Recommended, crate::Channel::Alternate] {
        if let Ok(pin) = Spec::selected(tool, channel)
            && pin.tree == digest
        {
            version = Some(pin.version);
            break;
        }
    }
    if tools::marker(&slot)? != marker {
        return Err(BUSY);
    }
    Ok(Some((id.into(), version)))
}

fn recover(tool: &Path, lock: &Lock, root: &Path) -> Result<Option<Vec<u8>>> {
    let Some(value) = tools::marker(tool)? else {
        return Ok(None);
    };
    if let Some(suffix) = value.strip_prefix(PENDING) {
        let cut = suffix.iter().position(|b| *b == b'\n').ok_or(BUSY)?;
        let (new, rest) = suffix.split_at(cut);
        let old = &rest[1..];
        let id = decode(Some(new))?.ok_or(BUSY)?;
        if decode(Some(old))? == Some(id) {
            return Err(BUSY);
        }
        lock.check(root)?;
        tools::switch(tool, Some(&value), old)?;
        Ok(Some(old.to_vec()))
    } else {
        decode(Some(&value))?;
        Ok(Some(value))
    }
}

fn name(staging: &TempDir) -> Result<&str> {
    let id = staging
        .path()
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(ROOT_ERROR)?;
    decode(Some(id.as_bytes()))?.ok_or(ROOT_ERROR)
}

pub(super) struct Slots<'a> {
    root: &'a Path,
    tool: PathBuf,
    lock: Lock,
    previous: Option<Vec<u8>>,
    staging: Option<TempDir>,
}

impl<'a> Slots<'a> {
    pub fn open(root: &'a Path, spec: &Spec) -> Result<Self> {
        let lock = Lock::acquire(root)?;
        let apps = root.join("apps");
        tools::ensure_private(&apps)?;
        let tool = apps.join(spec.id());
        tools::ensure_private(&tool)?;
        let previous = recover(&tool, &lock, root)?;
        Ok(Self {
            root,
            tool,
            lock,
            previous,
            staging: None,
        })
    }

    pub fn previous(&self) -> Result<Option<PathBuf>> {
        Ok(decode(self.previous.as_deref())?.map(|id| self.tool.join(id)))
    }

    pub(super) fn check_identity(&self, expected: &Path) -> Result<()> {
        self.lock.check(self.root)?;
        if tools::marker(&self.tool)? != self.previous
            || self.previous()?.as_deref() != Some(expected)
        {
            return Err(BUSY);
        }
        tools::check_directory(expected)
    }

    pub fn prepare(&mut self) -> Result<&Path> {
        self.lock.check(self.root)?;
        tools::check_directory(&self.tool)?;
        let mut builder = tempfile::Builder::new();
        builder.prefix(PREFIX).rand_bytes(16);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let staging = builder.tempdir_in(&self.tool).map_err(|_| ROOT_ERROR)?;
        name(&staging)?;
        Ok(self.staging.insert(staging).path())
    }

    fn staged_name(&self) -> Result<&str> {
        name(self.staging.as_ref().ok_or(ROOT_ERROR)?)
    }

    fn pending(&self) -> Result<Vec<u8>> {
        Ok([
            PENDING,
            self.staged_name()?.as_bytes(),
            b"\n",
            self.previous.as_deref().unwrap_or(NONE),
        ]
        .concat())
    }

    pub fn finalize(&mut self) -> Result<()> {
        self.lock.check(self.root)?;
        let id = self.staged_name()?;
        tools::check_directory(&self.tool.join(id))?;
        tools::switch(&self.tool, Some(&self.pending()?), id.as_bytes())?;
        self.previous = Some(id.as_bytes().to_vec());
        self.keep();
        Ok(())
    }

    pub fn activate(&self) -> Result<()> {
        self.lock.check(self.root)?;
        let id = self.staged_name()?;
        tools::check_directory(&self.tool.join(id))?;
        tools::switch(&self.tool, self.previous.as_deref(), &self.pending()?)
    }

    pub fn verify_current(&self, spec: &Spec, cancel: &AtomicBool) -> Result<()> {
        self.lock.check(self.root)?;
        let marker = tools::marker(&self.tool)?;
        let value = if self.staging.is_some() {
            if marker.as_deref() != Some(self.pending()?.as_slice()) {
                return Err(BUSY);
            }
            self.staged_name()?
        } else {
            if marker != self.previous {
                return Err(BUSY);
            }
            decode(marker.as_deref())?.ok_or(MISSING)?
        };
        let root = self.tool.join(value);
        let exe = fingerprint::verify(&root, spec, cancel)?;
        running(cancel)?;
        probe::probe(&exe, self.root, spec.tool, &spec.version, cancel)?;
        self.lock.check(self.root)?;
        if tools::marker(&self.tool)? != marker {
            return Err(BUSY);
        }
        Ok(())
    }

    pub fn rollback(&mut self) -> Result<()> {
        let restore = || {
            self.lock.check(self.root)?;
            tools::switch(
                &self.tool,
                Some(&self.pending()?),
                self.previous.as_deref().unwrap_or(NONE),
            )
        };
        if let Err(problem) = restore() {
            // Never destroy either copy when an outside writer has taken over.
            self.keep();
            return Err(problem);
        }
        Ok(())
    }

    pub fn keep(&mut self) {
        if let Some(dir) = self.staging.take() {
            let _ = dir.keep();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tool;
    use std::fs;

    #[test]
    fn marker_is_one_exact_component_or_explicit_absence() {
        for text in [
            "",
            "../version-aaaaaaaaaaaaaaaa",
            "version-................",
            "version-abcdefghijklmnop/",
            "version-a",
            "version-abcdefghijklmn:o",
        ] {
            assert!(decode(Some(text.as_bytes())).is_err());
        }
        assert!(decode(Some(NONE)).unwrap().is_none());
        assert!(decode(Some(b"version-1234567890123456")).unwrap().is_some());
    }
    #[test]
    fn interrupted_install_or_repair_restores_the_previous_pointer_without_deleting_unknown_files()
    {
        let tmp = tempfile::tempdir().unwrap();
        let spec = Spec::for_platform(Tool::Grok, "windows", "x86_64").unwrap();
        for with_previous in [false, true] {
            let mut slots = Slots::open(tmp.path(), &spec).unwrap();
            if with_previous {
                slots.prepare().unwrap();
                slots.activate().unwrap();
                slots.finalize().unwrap();
                drop(slots);
                slots = Slots::open(tmp.path(), &spec).unwrap();
            }
            let previous = slots.previous().unwrap();
            assert_eq!(previous.is_some(), with_previous);
            let unverified = slots.prepare().unwrap().to_owned();
            slots.activate().unwrap();
            // Simulate loss of the running process, leaving its files behind.
            slots.keep();
            drop(slots);
            let recovered = Slots::open(tmp.path(), &spec).unwrap();
            assert_eq!(recovered.previous().unwrap(), previous);
            assert!(unverified.is_dir());
        }
    }
    #[test]
    fn invalid_inflight_pointer_is_never_rewritten() {
        let tmp = tempfile::tempdir().unwrap();
        let spec = Spec::for_platform(Tool::Codex, "windows", "x86_64").unwrap();
        let slots = Slots::open(tmp.path(), &spec).unwrap();
        let folder = slots.tool.clone();
        let bad = b"XM-SWITCH-1\nversion-abcdefghijklmnop\n../old";
        tools::switch(&folder, None, bad).unwrap();
        drop(slots);
        assert!(Slots::open(tmp.path(), &spec).is_err());
        assert_eq!(tools::marker(&folder).unwrap().unwrap(), bad);
    }
    #[test]
    fn failed_first_verification_returns_to_not_installed_and_drops_only_staging() {
        let tmp = tempfile::tempdir().unwrap();
        let spec = Spec::for_platform(Tool::Codex, "windows", "x86_64").unwrap();
        let mut slots = Slots::open(tmp.path(), &spec).unwrap();
        assert!(Slots::open(tmp.path(), &spec).is_err());
        let staged = slots.prepare().unwrap().to_owned();
        slots.activate().unwrap();
        assert!(
            slots
                .verify_current(&spec, &AtomicBool::new(false))
                .is_err()
        );
        slots.rollback().unwrap();
        drop(slots);
        assert!(!staged.exists());
        assert!(
            Slots::open(tmp.path(), &spec)
                .unwrap()
                .previous()
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn rollback_preserves_exact_previous_install_and_never_erases_a_changed_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let spec = Spec::for_platform(Tool::Claude, "windows", "x86_64").unwrap();
        let mut slots = Slots::open(tmp.path(), &spec).unwrap();
        let first = slots.prepare().unwrap().to_owned();
        fs::write(first.join("old"), b"previous").unwrap();
        slots.activate().unwrap();
        slots.finalize().unwrap();
        drop(slots);
        let mut slots = Slots::open(tmp.path(), &spec).unwrap();
        slots.prepare().unwrap();
        slots.activate().unwrap();
        slots.rollback().unwrap();
        drop(slots);
        let mut slots = Slots::open(tmp.path(), &spec).unwrap();
        assert_eq!(slots.previous().unwrap().unwrap(), first);
        let latest = slots.prepare().unwrap().to_owned();
        slots.activate().unwrap();
        fs::write(slots.tool.join("state"), b"external").unwrap();
        assert!(slots.rollback().is_err());
        drop(slots);
        assert!(latest.is_dir());
        assert_eq!(fs::read(first.join("old")).unwrap(), b"previous");
    }
}
