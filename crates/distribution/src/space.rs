//! Reserve the pinned archive, its full uncompressed data and scratch
//! space. Previous versions remain in place until verification completes.
use crate::{Result, Spec};
use std::path::Path;
#[cfg(test)]
use xingmang_tool_planner::Tool;

const PAD: u64 = 32 * 1024 * 1024;
const UNKNOWN: &str = "无法核对安装盘的可用空间，请检查预览目录。";
const LOW: &str = "安装盘空间不足，请腾出空间后再试。现用版本不会改变。";

pub(super) fn required(spec: &Spec) -> u64 {
    // The expanded sizes include manifests and every companion file,
    // even when the extractor only uses a subset of the archive.
    spec.bytes.saturating_add(spec.expanded).saturating_add(PAD)
}

pub(super) fn preflight(root: &Path, spec: &Spec) -> Result<()> {
    enough(available(root)?, spec)
}

#[cfg(windows)]
pub(super) fn preflight_npm(root: &Path, spec: &Spec) -> Result<()> {
    // Runtime, two dependency resolutions and downloads, staged offline
    // prefix, verified archive and final extraction. No writes to host Node.
    let remaining = available(root)?.saturating_sub(3 * 1024 * 1024 * 1024);
    enough(remaining, spec)
}

pub(super) fn preflight_archive(root: &Path, bytes: u64) -> Result<()> {
    if available(root)? < bytes.saturating_add(PAD) {
        Err(LOW)
    } else {
        Ok(())
    }
}

fn enough(bytes: u64, spec: &Spec) -> Result<()> {
    if bytes < required(spec) {
        Err(LOW)
    } else {
        Ok(())
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn available(root: &Path) -> Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    xingmang_storage::tools::check_directory(root)?;
    let path: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: the input is a live, NUL-terminated wide path. Only the
    // caller-specific writable byte count is requested. Other outputs are optional.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 { Err(UNKNOWN) } else { Ok(free) }
}

#[cfg(unix)]
fn available(root: &Path) -> Result<u64> {
    xingmang_storage::tools::check_directory(root)?;
    let fs = rustix::fs::statvfs(root).map_err(|_| UNKNOWN)?;
    let size = if fs.f_frsize == 0 {
        fs.f_bsize
    } else {
        fs.f_frsize
    };
    fs.f_bavail.checked_mul(size).ok_or(UNKNOWN)
}

#[cfg(not(any(windows, unix)))]
fn available(_: &Path) -> Result<u64> {
    Err(UNKNOWN)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reserve_full_size_before_download_without_credit_for_existing_copy() {
        for t in [Tool::Claude, Tool::Codex, Tool::Grok, Tool::AntigravityCli] {
            let spec = Spec::for_platform(t, "windows", "x86_64").unwrap();
            let n = required(&spec);
            assert!(n >= spec.bytes * 2 + PAD);
            assert_eq!(enough(n - 1, &spec), Err(LOW));
            assert_eq!(enough(n, &spec), Ok(()));
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn reads_caller_quota_for_the_preview_directory() {
        let temp = tempfile::tempdir().unwrap();
        assert!(available(temp.path()).is_ok());
        assert!(available(&temp.path().join("missing")).is_err());
    }
}
