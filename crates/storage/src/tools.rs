//! File operations shared by the isolated CLI store. All paths supplied by the
//! host are absolute, the marker contains no path and the lock never holds secrets.

use super::{StorageError, install, local, stage};
use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "本地文件路径无效、包含链接或暂时无法访问。";
const CHANGED: &str = "工具目录已被其他程序修改，请重新检查。";
const LOCK: &[u8] = b"XM-TOOLS-LOCK-1\n";

pub fn check_directory(path: &Path) -> Result<()> {
    local::check_directory(path).map_err(|_| INVALID)
}

/// Creates at most one level. Do not follow existing links or make parents.
pub fn ensure_private(path: &Path) -> Result<()> {
    super::profile_tx::directory(path, true).map(|_| ())
}

pub fn open_source(path: &Path) -> Result<File> {
    local::open(path, false).map_err(|_| INVALID)
}

/// Compare the volume and file ID without keeping a Windows marker open
/// across the atomic replacement of that marker.
pub fn identity(file: &File) -> Result<(u64, u64)> {
    local::identity(file).map_err(|_| INVALID)
}

pub fn same_file(path: &Path, file: &File) -> Result<()> {
    let current = open_source(path)?;
    if identity(&current)? != identity(file)? {
        return Err(CHANGED);
    }
    Ok(())
}

pub struct Lock {
    handle: File,
}

impl Lock {
    pub fn acquire(root: &Path) -> Result<Self> {
        let path = root.join(".tools.lock");
        local::parent(&path).map_err(|_| INVALID)?;
        if !local::exists(&path).map_err(|_| INVALID)? {
            match install(stage(&path, LOCK).map_err(|_| INVALID)?, &path, false) {
                Ok(_) | Err(StorageError::AlreadyExists) => {}
                Err(_) => return Err(INVALID),
            }
        }
        let handle = open_source(&path)?;
        handle
            .try_lock()
            .map_err(|_| "已有工具操作正在进行，请稍后重试。")?;
        if local::contents(&handle, LOCK.len()).map_err(|_| INVALID)? != LOCK {
            return Err(INVALID);
        }
        same_file(&path, &handle)?;
        Ok(Self { handle })
    }

    pub fn check(&self, root: &Path) -> Result<()> {
        same_file(&root.join(".tools.lock"), &self.handle)
    }
}

const MARKER_LIMIT: usize = 1024;

pub fn marker(folder: &Path) -> Result<Option<Vec<u8>>> {
    let path = folder.join("state");
    local::parent(&path).map_err(|_| INVALID)?;
    match local::open(&path, false) {
        Ok(file) => Ok(Some(
            local::contents(&file, MARKER_LIMIT).map_err(|_| INVALID)?,
        )),
        Err(StorageError::Io(e)) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err(INVALID),
    }
}

/// The caller holds the parent lock. The marker is the only mutable pointer.
/// An empty slot is explicitly represented by a non-empty 'inactive' marker.
pub fn switch(folder: &Path, before: Option<&[u8]>, after: &[u8]) -> Result<()> {
    if after.is_empty() || after.len() > MARKER_LIMIT {
        return Err(INVALID);
    }
    let path = folder.join("state");
    let staged = stage(&path, after).map_err(|_| INVALID)?;
    if marker(folder)?.as_deref() != before {
        return Err(CHANGED);
    }
    install(staged, &path, before.is_some()).map_err(|_| INVALID)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn serializes_switches_and_blocks_changed_or_linked_markers() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let guard = Lock::acquire(dir).unwrap();
        assert!(Lock::acquire(dir).is_err());
        switch(dir, None, b"first").unwrap();
        switch(dir, Some(b"first"), b"next").unwrap();
        assert!(switch(dir, Some(b"first"), b"unexpected").is_err());
        assert_eq!(marker(dir).unwrap().unwrap(), b"next");
        fs::hard_link(dir.join("state"), dir.join("alias")).unwrap();
        assert!(switch(dir, Some(b"next"), b"unexpected").is_err());
        assert!(open_source(&dir.join("alias")).is_err());
        guard.check(dir).unwrap();
        drop(guard);
        Lock::acquire(dir).unwrap();
    }
}
