//! Single-directory document discovery. Never inspect document contents here.

use super::{Result, local};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Count every directory entry, including unrelated files and subdirectories.
pub const MAX_DIRECTORY_ENTRIES: usize = 4096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectKind {
    Canvas,
    Backup,
    Legacy,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectEntry {
    /// Use the original path for a fresh, checked open after the user selects it.
    pub path: PathBuf,
    pub bytes: u64,
    pub kind: ProjectKind,
    pub modified: Option<SystemTime>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectListing {
    pub entries: Vec<ProjectEntry>,
    /// Only a prefix of this directory was examined. Offer opening a file directly.
    pub truncated: bool,
}

fn classify(path: &Path) -> Option<ProjectKind> {
    let extension = path.extension()?;
    if extension.eq_ignore_ascii_case("xmcanvas") {
        Some(ProjectKind::Canvas)
    } else if extension.eq_ignore_ascii_case("xingcanvas") {
        Some(ProjectKind::Legacy)
    } else if extension.eq_ignore_ascii_case("bak")
        && Path::new(path.file_stem()?)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("xmcanvas"))
    {
        Some(ProjectKind::Backup)
    } else {
        None
    }
}

/// List direct children of an explicitly selected absolute local directory.
/// Skip links, special files and entries whose metadata cannot be verified.
/// Sizes and timestamps do not imply that a document is valid or safe to open.
/// Order the inspected subset newest first, then by filename. Missing dates come last.
pub fn list_projects(directory: &Path) -> Result<ProjectListing> {
    list_with_limit(directory, MAX_DIRECTORY_ENTRIES)
}

fn list_with_limit(directory: &Path, limit: usize) -> Result<ProjectListing> {
    local::check_directory(directory)?;
    let mut children = fs::read_dir(directory)?;
    let mut entries = Vec::new();
    for item in children.by_ref().take(limit) {
        let item = item?;
        let path = item.path();
        let Some(kind) = classify(&path) else {
            continue;
        };
        let Ok(metadata) = local::entry_metadata(&item) else {
            continue;
        };
        entries.push(ProjectEntry {
            path,
            kind,
            bytes: metadata.len(),
            modified: metadata.modified().ok(),
        });
    }
    // One lookahead distinguishes an exact fit from a truncated result.
    let truncated = children.next().transpose()?.is_some();
    local::check_directory(directory)?;
    entries.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.path.file_name().cmp(&b.path.file_name()))
    });
    Ok(ProjectListing { entries, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_counts_every_child_and_only_if_another_one_exists() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("nested")).unwrap();
        fs::write(dir.path().join("notes.txt"), []).unwrap();
        assert!(!list_with_limit(dir.path(), 2).unwrap().truncated);
        fs::write(dir.path().join("other.bak"), []).unwrap();
        let listing = list_with_limit(dir.path(), 2).unwrap();
        assert!(listing.truncated);
        assert!(listing.entries.is_empty());
    }
}
