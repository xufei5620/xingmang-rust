//! Local paths only. Refuse aliases before opening and inspect the opened handle too.

use super::{Result, StorageError};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::path::{Component, Path};

#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

#[cfg(windows)]
fn is_link(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(unix)]
fn is_link(meta: &Metadata) -> bool {
    meta.is_symlink()
}

#[cfg(windows)]
fn device_name(name: &str) -> bool {
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

#[cfg(windows)]
fn valid_component(component: Component<'_>) -> bool {
    use std::path::Prefix;
    match component {
        Component::Prefix(prefix) => {
            matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        }
        Component::Normal(name) => {
            let name = name.to_string_lossy();
            // An alternate data stream can otherwise look like a new .xmcanvas file.
            !name.contains(':') && !name.ends_with(['.', ' ']) && !device_name(&name)
        }
        Component::RootDir => true,
        _ => false,
    }
}

#[cfg(unix)]
fn valid_component(component: Component<'_>) -> bool {
    matches!(component, Component::RootDir | Component::Normal(_))
}

fn directory(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() && !is_link(&meta) {
        return Ok(());
    }
    // macOS file pickers and the test runner can use either spelling.
    #[cfg(target_os = "macos")]
    if (path == Path::new("/tmp") || path == Path::new("/var"))
        && meta.is_symlink()
        && fs::canonicalize(path)? == Path::new("/private").join(path.strip_prefix("/").unwrap())
    {
        return Ok(());
    }
    Err(StorageError::InvalidPath)
}

pub(super) fn check_directory(path: &Path) -> Result<()> {
    if !path.is_absolute() || !path.components().all(valid_component) {
        return Err(StorageError::InvalidPath);
    }
    // Walk from the root, never inspecting a child through an unchecked parent.
    for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        directory(dir)?;
    }
    Ok(())
}

pub(super) fn parent(path: &Path) -> Result<&Path> {
    let name = path.file_name().ok_or(StorageError::InvalidPath)?;
    if !valid_component(Component::Normal(name)) {
        return Err(StorageError::InvalidPath);
    }
    let parent = path.parent().ok_or(StorageError::InvalidPath)?;
    check_directory(parent)?;
    Ok(parent)
}

fn regular(meta: &Metadata) -> Result<()> {
    if !meta.is_file() || is_link(meta) {
        return Err(StorageError::InvalidPath);
    }
    Ok(())
}

/// A file's identity depends on both the volume and the file ID on that volume.
pub(super) fn identity(file: &File) -> Result<(u64, u64)> {
    let meta = file.metadata()?;
    regular(&meta)?;
    #[cfg(unix)]
    let (links, volume, id) = {
        use std::os::unix::fs::MetadataExt;
        (meta.nlink(), meta.dev(), meta.ino())
    };
    #[cfg(windows)]
    let (links, volume, id) = {
        let info = winapi_util::file::information(file)?;
        (
            info.number_of_links(),
            info.volume_serial_number(),
            info.file_index(),
        )
    };
    if links != 1 {
        return Err(StorageError::InvalidPath);
    }
    Ok((volume, id))
}

pub(super) fn open(path: &Path, writable: bool) -> Result<File> {
    parent(path)?;
    regular(&fs::symlink_metadata(path)?)?;
    let mut options = OpenOptions::new();
    options.read(true).write(writable);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }

    let file = options.open(path)?;
    identity(&file)?;
    Ok(file)
}

/// Inspect a child of an already checked directory without requesting file data.
pub(super) fn entry_metadata(entry: &fs::DirEntry) -> Result<Metadata> {
    if !valid_component(Component::Normal(&entry.file_name())) {
        return Err(StorageError::InvalidPath);
    }
    let meta = entry.metadata()?;
    regular(&meta)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(StorageError::InvalidPath);
        }
        Ok(meta)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Directory enumeration does not reliably supply the link count on Windows.
        const FILE_READ_ATTRIBUTES: u32 = 0x80;
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(entry.path())?;
        identity(&file)?;
        Ok(file.metadata()?)
    }
}

pub(super) fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            regular(&meta)?;
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn contents(file: &File, limit: usize) -> Result<Vec<u8>> {
    let before = file.metadata()?;
    if before.len() > limit as u64 {
        return Err(StorageError::TooLarge(limit));
    }
    let mut bytes = Vec::with_capacity(before.len() as usize);
    // A writer can extend a file between the metadata check and the final read.
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(StorageError::TooLarge(limit));
    }
    let after = file.metadata()?;
    if bytes.len() as u64 != before.len()
        || after.len() != before.len()
        || after.modified().ok() != before.modified().ok()
    {
        return Err(StorageError::Conflict);
    }
    if bytes.is_empty() {
        return Err(StorageError::Empty);
    }
    Ok(bytes)
}
