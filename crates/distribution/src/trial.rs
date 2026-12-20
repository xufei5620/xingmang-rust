//! Scratch space only for the signed-package exercise and the UI harness.
//! Both the parent and the leaf are newly owned by the exercise. Never accept
//! an existing installation as a cleanup target.
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use xingmang_storage::tools;

pub struct Trial {
    parent: TempDir,
}
impl Trial {
    pub fn new(base: &Path) -> io::Result<Self> {
        let base = std::path::absolute(base)?;
        tools::check_directory(&base).map_err(io::Error::other)?;
        let parent = tempfile::Builder::new()
            .prefix("xm-trial-")
            .rand_bytes(16)
            .tempdir_in(&base)?;
        Ok(Self { parent })
    }

    pub fn path(&self) -> PathBuf {
        self.parent.path().join("isolated-tools")
    }

    /// Hold the deployment lock while a local interop test runs a verified
    /// active binary. The only accepted root belongs to this fresh Trial.
    pub fn with_verified(
        &self,
        tool: crate::Tool,
        run: impl FnOnce(&Path) -> crate::Result<()>,
    ) -> crate::Result<()> {
        let root = self.path();
        let spec = crate::Spec::current(tool)?;
        let slots = crate::slots::Slots::open(&root, &spec)?;
        let dir = slots.previous()?.ok_or("未找到本次试装的程序。")?;
        let exe =
            crate::fingerprint::verify(&dir, &spec, &std::sync::atomic::AtomicBool::new(false))?;
        let handle = tools::open_source(&exe)?;
        let result = run(&exe);
        tools::same_file(&exe, &handle)?;
        drop(slots);
        result
    }

    pub fn close(self) -> io::Result<()> {
        let dir = self.path();
        // A scanner on Windows can still hold an executable briefly after
        // wait() reports success. Keep the TempDir guard through every retry.
        for step in 0..=7 {
            if !dir.try_exists()? {
                break;
            }
            tools::check_directory(&dir).map_err(io::Error::other)?;
            if dir.parent() != Some(self.parent.path()) || !dir.is_absolute() {
                return Err(io::Error::other("invalid trial directory"));
            }
            match fs::remove_dir_all(&dir) {
                Ok(()) => break,
                Err(e)
                    if cfg!(windows)
                        && matches!(e.raw_os_error(), Some(5 | 32 | 33 | 145))
                        && step < 7 =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(25 << step));
                }
                Err(e) => return Err(e),
            }
        }
        self.parent.close()
    }
}

/// The selected package has to remain the active installation from preview
/// through the last signature check. It is always a pinned native entrypoint.
/// The closure runs under the deployment lock but outside the profile lock.
pub fn with_active<T>(
    root: &Path,
    tool: crate::Tool,
    channel: crate::Channel,
    stop: &std::sync::atomic::AtomicBool,
    consume: impl FnOnce(&Path) -> crate::Result<T>,
) -> crate::Result<T> {
    let spec = crate::Spec::selected(tool, channel)?;
    let slots = crate::slots::Slots::open(root, &spec)?;
    let dir = slots.previous()?.ok_or("请先安装要打开的工具。")?;
    let exe = crate::fingerprint::verify(&dir, &spec, stop)?;
    let handle = tools::open_source(&exe)?;
    slots.check_identity(&dir)?;
    tools::same_file(&exe, &handle)?;
    super::running(stop)?;
    let result = consume(&exe)?;
    // Do not turn a successful handoff into an apparent launch failure:
    // a started process owns its lifetime from this point.
    drop(handle);
    drop(slots);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_is_limited_to_its_own_trial() {
        let base = tempfile::tempdir().unwrap();
        let sibling = base.path().join("isolated-tools");
        fs::write(&sibling, "keep").unwrap();
        for create in [true, false] {
            let sample = Trial::new(base.path()).unwrap();
            let dir = sample.path();
            if create {
                fs::create_dir(&dir).unwrap();
                fs::write(dir.join("sample"), "sample").unwrap();
            }
            sample.close().unwrap();
            assert!(!dir.parent().unwrap().exists());
            assert_eq!(fs::read(&sibling).unwrap(), b"keep");
        }
    }

    #[cfg(windows)]
    #[test]
    fn cleanup_survives_a_temporary_sharing_violation() {
        use std::os::windows::fs::OpenOptionsExt;
        let base = tempfile::tempdir().unwrap();
        let sample = Trial::new(base.path()).unwrap();
        let dir = sample.path();
        fs::create_dir(&dir).unwrap();
        let busy = fs::OpenOptions::new()
            .share_mode(0)
            .write(true)
            .create_new(true)
            .open(dir.join("sample"))
            .unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(120));
                drop(busy);
            });
            sample.close().unwrap();
        });
        assert!(!dir.parent().unwrap().exists());
    }
}
