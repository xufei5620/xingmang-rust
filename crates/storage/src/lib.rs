//! Bounded local storage for user-selected projects, pictures and transcripts.
//!
//! New saves never overwrite an existing name. Updates compare the bytes the
//! editor actually opened and keep one directly readable sibling backup.

#![forbid(unsafe_code)]

mod backup;
pub mod drafts;
mod local;
pub mod profile_tx;
pub mod project_write;
mod projects;
pub mod tools;

pub use projects::{
    MAX_DIRECTORY_ENTRIES, ProjectEntry, ProjectKind, ProjectListing, list_projects,
};

use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

pub const MAX_BYTES: usize = 32 * 1024 * 1024;
const IMPORT_MAX_BYTES: usize = 96 * 1024 * 1024;

type Result<T> = std::result::Result<T, StorageError>;

#[derive(Debug)]
pub enum StorageError {
    InvalidPath,
    WrongExtension,
    ImageExtension,
    TranscriptExtension,
    Empty,
    TooLarge(usize),
    AlreadyExists,
    Conflict,
    BackupOccupied,
    DraftCapacity,
    Io(io::Error),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPath => write!(f, "请选择本地文件或文件夹，路径中不能有链接或重定向。"),
            Self::WrongExtension => write!(f, "请另存为 .xmcanvas 文件，原工程只能导入。"),
            Self::TranscriptExtension => write!(f, "请选择新的 .md 文件名。"),
            Self::ImageExtension => write!(f, "扩展名与实际图片格式不符。"),
            Self::DraftCapacity => write!(f, "本地恢复草稿已满，请先清理不再需要的草稿。"),
            Self::Empty => write!(f, "文件内容为空。"),
            Self::TooLarge(limit) => write!(f, "文件超过允许的大小（{limit} 字节）。"),
            Self::AlreadyExists => write!(f, "同名文件已存在，请选择其他文件名。"),
            Self::Conflict => write!(f, "文件已变化或正在保存，请重新打开或另存为。"),
            Self::BackupOccupied => write!(f, "备份文件已被修改或同名文件已存在，请另存为。"),
            Self::Io(error) => match error.kind() {
                io::ErrorKind::NotFound => write!(f, "未找到文件或目录，请重新选择。"),
                io::ErrorKind::PermissionDenied => write!(f, "无法访问文件，请检查权限或另存为。"),
                io::ErrorKind::StorageFull => write!(f, "磁盘空间不足，请清理空间或另存为。"),
                _ => match error.raw_os_error() {
                    Some(code) => write!(f, "无法读写画布文件（系统错误 {code}）。"),
                    None => write!(f, "无法读写画布文件，请检查文件和目录。"),
                },
            },
        }
    }
}

impl Error for StorageError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for StorageError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Load a canvas or import source without imposing a file extension.
pub fn read(path: &Path) -> Result<Vec<u8>> {
    read_limited(path, MAX_BYTES)
}

/// Legacy imports may request a larger bound, up to 96 MiB. No save uses this limit.
pub fn read_limited(path: &Path, limit: usize) -> Result<Vec<u8>> {
    local::contents(&local::open(path, false)?, limit.min(IMPORT_MAX_BYTES))
}

fn append(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The backup of "draft.xmcanvas" is "draft.xmcanvas.bak" in the same directory.
pub fn backup_path(path: &Path) -> PathBuf {
    append(path, ".bak")
}

fn stage(path: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(local::parent(path)?)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    Ok(file)
}

fn install(file: NamedTempFile, path: &Path, replace: bool) -> Result<File> {
    // Check the directory entry still points at the single-link file we wrote.
    if local::identity(file.as_file())? != local::identity(&local::open(file.path(), false)?)? {
        return Err(StorageError::Conflict);
    }
    let persisted = if replace {
        file.persist(path)
    } else {
        file.persist_noclobber(path)
    };
    let installed = persisted.map_err(|error| {
        if error.error.kind() == io::ErrorKind::AlreadyExists {
            StorageError::AlreadyExists
        } else {
            StorageError::Io(error.error)
        }
    })?;

    // The rename has committed. Unsupported directory fsync cannot turn a
    // successful save into a reported failure and a subsequent stale retry.
    #[cfg(unix)]
    if let Some(directory) = path.parent() {
        let _ = File::open(directory).and_then(|dir| dir.sync_all());
    }
    Ok(installed)
}

fn compare(path: &Path, expected: &[u8]) -> Result<()> {
    match read(path) {
        Ok(bytes) if bytes == expected => Ok(()),
        Ok(_) | Err(StorageError::Empty | StorageError::TooLarge(_)) => Err(StorageError::Conflict),
        Err(StorageError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
            Err(StorageError::Conflict)
        }
        Err(error) => Err(error),
    }
}

/// Only a picture validated by the media library can be exported. Its
/// original bytes, MIME type and file suffix always describe the same format.
pub fn create_picture(path: &Path, picture: &xingmang_media::Picture) -> Result<()> {
    let ext = picture.extension();
    if !path.extension().is_some_and(|s| {
        s.eq_ignore_ascii_case(ext) || (ext == "jpg" && s.eq_ignore_ascii_case("jpeg"))
    }) {
        return Err(StorageError::ImageExtension);
    }
    local::parent(path)?;
    create(path, picture.original())
}

/// A conversation export can only create a new Markdown file. It can never
/// rotate a canvas backup, overwrite a selected source or follow a link.
pub fn create_markdown(path: &Path, content: &str) -> Result<()> {
    create_markdown_checked(path, content, || true)
}

/// Recheck the caller's selection after staging and before the no-clobber commit.
pub fn create_markdown_checked(
    path: &Path,
    content: &str,
    current: impl FnOnce() -> bool,
) -> Result<()> {
    const LIMIT: usize = 16 * 1024 * 1024;
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("md"))
    {
        return Err(StorageError::TranscriptExtension);
    }
    if content.is_empty() {
        return Err(StorageError::Empty);
    }
    if content.len() > LIMIT {
        return Err(StorageError::TooLarge(LIMIT));
    }
    local::parent(path)?;
    create_checked(path, content.as_bytes(), current)
}

fn create(path: &Path, bytes: &[u8]) -> Result<()> {
    create_checked(path, bytes, || true)
}

fn create_checked(path: &Path, bytes: &[u8], current: impl FnOnce() -> bool) -> Result<()> {
    if local::exists(path)? {
        return Err(StorageError::AlreadyExists);
    }
    let staged = stage(path, bytes)?;
    if !current() {
        return Err(StorageError::Conflict);
    }
    install(staged, path, false).map(drop)
}

/// Pass None for a new file or Save As. For an update, pass the exact bytes
/// previously read or saved. The previous document remains intact on failure.
/// Writers using this API share a lock. An unrelated editor that ignores it
/// can still race the last comparison and rename on ordinary filesystems.
pub fn save(path: &Path, bytes: &[u8], expected: Option<&[u8]>) -> Result<()> {
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xmcanvas"))
    {
        return Err(StorageError::WrongExtension);
    }
    if bytes.is_empty() {
        return Err(StorageError::Empty);
    }
    if bytes.len() > MAX_BYTES || expected.is_some_and(|old| old.len() > MAX_BYTES) {
        return Err(StorageError::TooLarge(MAX_BYTES));
    }
    local::parent(path)?;
    let Some(previous) = expected else {
        return create(path, bytes);
    };

    compare(path, previous)?;
    if previous == bytes {
        return Ok(());
    }
    let next = stage(path, bytes)?;
    let mut backup = backup::Backup::lock(path)?;
    compare(path, previous)?;
    backup.rotate(previous)?;
    compare(path, previous)?;
    install(next, path, true)?;
    Ok(())
}
