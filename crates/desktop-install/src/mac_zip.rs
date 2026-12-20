//! Expand one vendor ZIP inside desktop_macos::Job's private attempt directory.
//! Only the caller owns cleanup, signature checks, promotion and rollback.

use crate::desktop_macos::Result;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicBool, Ordering};
use xingmang_distribution::desktop_sources::Failure;
use xingmang_storage::tools;
use zip::read::{ArchiveOffset, Config};
use zip::{CompressionMethod, ZipArchive};

const INVALID: Failure = Failure::InvalidSignature;
const MIB: u64 = 1024 * 1024;
const MAX_ARCHIVE: u64 = 2048 * MIB;
const MAX_FILE: u64 = 2048 * MIB;
const MAX_EXPANDED: u64 = 6144 * MIB;
const MAX_DIRECTORY: u64 = 32 * MIB;
const MAX_NODES: usize = 100_000;
const MAX_PATH: usize = 1024;
const MAX_LINKS: usize = 1024;

fn active(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(Failure::Cancelled)
    } else {
        Ok(())
    }
}

fn output_error(error: io::Error) -> Failure {
    match error.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Failure::DiskFull,
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            Failure::PermissionDenied
        }
        _ => Failure::InstallRejected,
    }
}

// Check cancellation during ZIP parsing and inflate, including streams that
// consume many compressed blocks without producing a single output byte.
struct Input<'a> {
    source: BufReader<&'a File>,
    cancel: &'a AtomicBool,
    budget: u64,
}

impl Read for Input<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) || self.budget == 0 {
            return Err(io::Error::other("ZIP read stopped"));
        }
        let len = (buf.len() as u64).min(self.budget) as usize;
        let count = self.source.read(&mut buf[..len])?;
        self.budget -= count as u64;
        Ok(count)
    }
}

impl Seek for Input<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.source.seek(pos)
    }
}

fn field<const N: usize>(bytes: &[u8], offset: usize) -> Result<[u8; N]> {
    bytes
        .get(offset..offset + N)
        .and_then(|s| s.try_into().ok())
        .ok_or(INVALID)
}

// ZipArchive indexes all entries up front. Limit *before* that allocation,
// including the variable-sized ZIP64 end record. Accept a single unambiguous
// footer, a contiguous central directory, and no prepended archive offset.
fn directory_bounds(reader: &mut Input<'_>, len: u64) -> Result<(u64, usize)> {
    let mut tail = vec![0; len.min(68 * 1024) as usize];
    reader
        .seek(SeekFrom::End(-(tail.len() as i64)))
        .map_err(|_| INVALID)?;
    reader.read_exact(&mut tail).map_err(|_| INVALID)?;
    let mut ends = tail
        .windows(4)
        .enumerate()
        .filter(|(_, s)| *s == b"PK\x05\x06");
    let (at, _) = ends.next().ok_or(INVALID)?;
    let end = &tail[at..];
    if ends.next().is_some()
        || end.len() != 22 + usize::from(u16::from_le_bytes(field(end, 20)?))
        || field::<4>(end, 4)? != [0; 4]
        || field::<2>(end, 8)? != field::<2>(end, 10)?
    {
        return Err(INVALID);
    }
    let count = u16::from_le_bytes(field(end, 10)?);
    let size = u32::from_le_bytes(field(end, 12)?);
    let start = u32::from_le_bytes(field(end, 16)?);
    let footer = len - end.len() as u64;
    let (count, size, start, footer) = if count == u16::MAX || size == u32::MAX || start == u32::MAX
    {
        let block = &tail[at.checked_sub(76).ok_or(INVALID)?..at];
        let offset = footer.checked_sub(76).ok_or(INVALID)?;
        if &block[..4] != b"PK\x06\x06"
            || u64::from_le_bytes(field(block, 4)?) != 44
            || &block[56..60] != b"PK\x06\x07"
            || u64::from_le_bytes(field(block, 64)?) != offset
            || u32::from_le_bytes(field(block, 72)?) != 1
        {
            return Err(INVALID);
        }
        (
            u64::from_le_bytes(field(block, 32)?),
            u64::from_le_bytes(field(block, 40)?),
            u64::from_le_bytes(field(block, 48)?),
            offset,
        )
    } else {
        (u64::from(count), u64::from(size), u64::from(start), footer)
    };
    if !(1..=MAX_NODES as u64).contains(&count)
        || !(count * 46..=MAX_DIRECTORY).contains(&size)
        || start.checked_add(size) != Some(footer)
    {
        return Err(INVALID);
    }
    Ok((start, count as usize))
}

fn normal(path: &str) -> bool {
    path.len() <= MAX_PATH
        && path.split('/').count() <= 64
        && path.split('/').all(|part| {
            !part.is_empty()
                && part.len() <= 255
                && !part.ends_with(['.', ' '])
                && !part.contains(['\\', ':'])
                && !part.chars().any(char::is_control)
        })
}

enum Node {
    Dir,
    File { index: usize, executable: bool },
    Link(String),
}

type Tree = BTreeMap<String, Node>;

// Explicit directory records are optional and can follow their children.
// Duplicate central names were already rejected by validate_header_consistency.
fn insert(tree: &mut Tree, path: &str, node: Node) -> Result<()> {
    if let Some(existing) = tree.get(path) {
        return if matches!((existing, &node), (Node::Dir, Node::Dir)) {
            Ok(())
        } else {
            Err(INVALID)
        };
    }
    let mut entry = path;
    while let Some((parent, _)) = entry.rsplit_once('/') {
        match tree.get(parent) {
            Some(Node::Dir) => break,
            Some(_) => return Err(INVALID),
            None => {
                tree.insert(parent.to_owned(), Node::Dir);
                entry = parent;
            }
        }
    }
    tree.insert(path.to_owned(), node);
    if tree.len() > MAX_NODES {
        return Err(INVALID);
    }
    Ok(())
}

// The real framework layout uses sibling/descendant aliases, e.g.
// Resources -> Versions/Current/Resources and Versions/Current -> A.
// Resolve each hop against the plan, never against the filesystem. Only the
// Codex dependency shims below can address the single parent of their .bin.
const CODEX_BIN: &str = "Contents/Resources/cua_node/lib/node_modules/.bin";
fn valid_alias(app: &str, path: &str, target: &str) -> bool {
    if path.starts_with("Contents/Frameworks/") && path.contains(".framework/") {
        return normal(target);
    }
    if app != "ChatGPT.app" {
        return false;
    }
    // Only these two signed helper bundles have their own frameworks.
    // Every target still resolves from its own parent in the immutable tree.
    for base in [
        "Contents/Resources/Spot.app/Contents/Frameworks/OpenAIXPlat.framework/",
        "Contents/Resources/Spot.app/Contents/Frameworks/Sentry.framework/",
        "Contents/Resources/Skydive.app/Contents/Frameworks/LiveKitWebRTC.framework/",
    ] {
        if let Some(leaf) = path.strip_prefix(base) {
            return match leaf {
                "Versions/Current" => target == "A",
                "Resources" => target == "Versions/Current/Resources",
                _ => {
                    base.ends_with(&format!("/{leaf}.framework/"))
                        && !leaf.contains('/')
                        && target == format!("Versions/Current/{leaf}")
                }
            };
        }
    }
    if path
        .rsplit_once('/')
        .is_some_and(|(base, _)| base == CODEX_BIN)
    {
        return target.len() <= MAX_PATH && target.strip_prefix("../").is_some_and(normal);
    }
    matches!(
        (path, target),
        (
            "Contents/Resources/Spot.app/Contents/MacOS/Spot",
            "ChatGPT Dot"
        ) | ("Contents/Resources/rg", "codex-cli/codex-path/rg")
            | ("Contents/Resources/Hyperdrive.app", "Skydive.app")
            | ("Contents/Resources/node", "cua_node/bin/node")
    )
}

fn resolve(tree: &Tree, parent: &str, target: &str, hops: &mut usize) -> Result<String> {
    *hops = hops.checked_sub(1).ok_or(INVALID)?;
    let (parent, target) = match (parent, target.strip_prefix("../")) {
        (CODEX_BIN, Some(relative)) if normal(relative) => {
            (CODEX_BIN.rsplit_once('/').ok_or(INVALID)?.0, relative)
        }
        (_, None) if normal(target) => (parent, target),
        _ => return Err(INVALID),
    };
    let mut at = parent.to_owned();
    for part in target.split('/') {
        if !matches!(tree.get(&at), Some(Node::Dir)) {
            return Err(INVALID);
        }
        at.push('/');
        at.push_str(part);
        match tree.get(&at).ok_or(INVALID)? {
            Node::Link(next) => {
                let (base, _) = at.rsplit_once('/').ok_or(INVALID)?;
                at = resolve(tree, base, next, hops)?;
            }
            Node::Dir | Node::File { .. } => {}
        }
    }
    Ok(at)
}

fn validate_tree(tree: &Tree, cancel: &AtomicBool) -> Result<()> {
    let mut names = HashSet::new();
    let mut executable = false;
    let mut name_bytes = 0u64;
    for (path, node) in tree {
        active(cancel)?;
        name_bytes += path.len() as u64;
        if name_bytes > MAX_DIRECTORY || !names.insert(path.to_lowercase()) {
            return Err(INVALID);
        }
        match node {
            Node::Link(target) => {
                let (parent, _) = path.rsplit_once('/').ok_or(INVALID)?;
                let mut hops = 24;
                resolve(tree, parent, target, &mut hops)?;
            }
            Node::File {
                executable: true, ..
            } if path
                .strip_prefix("Contents/MacOS/")
                .is_some_and(|s| !s.contains('/')) =>
            {
                executable = true;
            }
            _ => {}
        }
    }
    if !executable || !matches!(tree.get("Contents/Info.plist"), Some(Node::File { .. })) {
        return Err(INVALID);
    }
    Ok(())
}

fn copy_exact(
    mut source: impl Read,
    mut output: impl Write,
    mut remaining: u64,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut buffer = [0; 64 * 1024];
    loop {
        active(cancel)?;
        let n = source.read(&mut buffer).map_err(|_| INVALID)?;
        if n == 0 {
            break;
        }
        remaining = remaining.checked_sub(n as u64).ok_or(INVALID)?;
        active(cancel)?;
        output.write_all(&buffer[..n]).map_err(output_error)?;
    }
    if remaining != 0 {
        return Err(INVALID);
    }
    output.flush().map_err(output_error)
}

fn plan<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str, cancel: &AtomicBool) -> Result<Tree> {
    let mut tree = Tree::new();
    let mut remaining = MAX_EXPANDED;
    let mut links = 0;
    for index in 0..zip.len() {
        active(cancel)?;
        let entry = zip.by_index_data(index).map_err(|_| INVALID)?;
        let size = entry.size();
        remaining = remaining.checked_sub(size).ok_or(INVALID)?;
        if size > MAX_FILE
            || entry.encrypted()
            || !matches!(
                entry.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
        {
            return Err(INVALID);
        }
        let raw = std::str::from_utf8(entry.name_raw()).map_err(|_| INVALID)?;
        let path = raw.strip_suffix('/').unwrap_or(raw);
        let mode = entry.unix_mode().unwrap_or(0);
        let kind = mode & 0o170000;
        let directory = raw.ends_with('/');
        if !normal(path) || directory && (!matches!(kind, 0 | 0o040000) || size != 0) {
            return Err(INVALID);
        }
        if path == name && directory {
            continue;
        }
        let path = path
            .strip_prefix(name)
            .and_then(|s| s.strip_prefix('/'))
            .ok_or(INVALID)?;
        if path != "Contents" && !path.starts_with("Contents/") {
            return Err(INVALID);
        }
        if directory {
            insert(&mut tree, path, Node::Dir)?;
        } else if kind == 0o120000 {
            links += 1;
            if links > MAX_LINKS || !(1..=MAX_PATH as u64).contains(&size) {
                return Err(INVALID);
            }
            let owned = path.to_owned();
            let mut bytes = Vec::with_capacity(size as usize);
            let file = zip.by_index(index).map_err(|_| INVALID)?;
            copy_exact(file, &mut bytes, size, cancel)?;
            let target = String::from_utf8(bytes).map_err(|_| INVALID)?;
            if !valid_alias(name, &owned, &target) {
                return Err(INVALID);
            }
            insert(&mut tree, &owned, Node::Link(target))?;
        } else {
            let executable = mode & 0o100 != 0;
            if !matches!(kind, 0 | 0o100000)
                || (path == "Contents/Info.plist" && !(1..=MIB).contains(&size))
                || (path.starts_with("Contents/MacOS/") && size == 0 && executable)
            {
                return Err(INVALID);
            }
            insert(&mut tree, path, Node::File { index, executable })?;
        }
    }
    validate_tree(&tree, cancel)?;
    Ok(tree)
}

fn create_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o755)
            .create(path)
            .map_err(output_error)
    }
    #[cfg(not(unix))]
    fs::create_dir(path).map_err(output_error)
}

fn create_link(path: &Path, target: &str) -> Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, path).map_err(output_error)
    }
    #[cfg(not(unix))]
    {
        let _ = (path, target);
        Err(Failure::InstallRejected)
    }
}

fn materialize<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    tree: &Tree,
    app: &Path,
    cancel: &AtomicBool,
) -> Result<()> {
    active(cancel)?;
    create_directory(app)?;
    // BTreeMap orders every directory ahead of its descendants. No existing
    // directory is adopted, including filesystem-specific spelling aliases.
    for (relative, node) in tree {
        active(cancel)?;
        let path = app.join(relative);
        match node {
            Node::Dir => create_directory(&path)?,
            Node::File { index, executable } => {
                let member = zip.by_index(*index).map_err(|_| INVALID)?;
                let size = member.size();
                let mut options = OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let mut output = options.open(&path).map_err(output_error)?;
                copy_exact(member, &mut output, size, cancel)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = if *executable { 0o755 } else { 0o644 };
                    output
                        .set_permissions(fs::Permissions::from_mode(mode))
                        .map_err(output_error)?;
                }
                #[cfg(not(unix))]
                let _ = executable;
            }
            Node::Link(_) => {}
        }
    }
    // No ordinary writes after the first link. Every link parent is a real
    // directory already created exclusively in this attempt.
    for (relative, node) in tree {
        active(cancel)?;
        if let Node::Link(target) = node {
            create_link(&app.join(relative), target)?;
        }
    }
    active(cancel)
}

fn expand(file: &File, app: &Path, name: &str, cancel: &AtomicBool) -> Result<()> {
    let len = file.metadata().map_err(|_| INVALID)?.len();
    if !(22..=MAX_ARCHIVE).contains(&len) {
        return Err(INVALID);
    }
    let mut input = Input {
        source: BufReader::new(file),
        cancel,
        budget: 3 * len + MAX_DIRECTORY,
    };
    let (start, count) = directory_bounds(&mut input, len)?;
    let config = Config {
        archive_offset: ArchiveOffset::Known(0),
    };
    let mut zip = ZipArchive::with_config(config, input).map_err(|_| INVALID)?;
    if zip.len() != count || zip.central_directory_start() != start {
        return Err(INVALID);
    }
    // Also rejects duplicate names, overlapping ranges and unlisted local headers.
    zip.validate_header_consistency().map_err(|_| INVALID)?;
    let tree = plan(&mut zip, name, cancel)?;
    materialize(&mut zip, &tree, app, cancel)
}

/// The caller supplies sibling paths inside a new, private xm-mac-* TempDir.
/// An error may leave a partial tree there; the caller drops the entire attempt.
pub fn extract_zip(archive: &Path, app: &Path, cancel: &AtomicBool) -> Result<()> {
    active(cancel)?;
    let work = app.parent().ok_or(INVALID)?;
    let name = app.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
    if !work.is_absolute()
        || !work
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with("xm-mac-"))
        || work.components().any(|c| {
            c == Component::ParentDir
                || c.as_os_str()
                    .to_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("Applications"))
        })
        || archive != work.join("package.zip")
        || !normal(name)
        || !name.ends_with(".app")
    {
        return Err(Failure::InstallRejected);
    }
    tools::check_directory(work).map_err(|_| Failure::PermissionDenied)?;
    let file = tools::open_source(archive).map_err(|_| INVALID)?;
    let result = expand(&file, app, name, cancel);
    active(cancel)?;
    result?;
    tools::same_file(archive, &file).map_err(|_| INVALID)?;
    active(cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::path::PathBuf;
    use tempfile::{Builder, TempDir};
    use zip::{System, ZipWriter, write::SimpleFileOptions};

    type Writer = ZipWriter<Cursor<Vec<u8>>>;
    const APP: &str = "Claude.app";
    const FRAME: &str = "Claude.app/Contents/Frameworks/Electron Framework.framework";

    fn options() -> SimpleFileOptions {
        SimpleFileOptions::default()
            .system(System::Unix)
            .compression_method(CompressionMethod::Stored)
    }

    fn package(extra: impl FnOnce(&mut Writer)) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.add_directory(APP, options()).unwrap();
        zip.start_file(
            "Claude.app/Contents/Info.plist",
            options().unix_permissions(0o666),
        )
        .unwrap();
        zip.write_all(b"synthetic plist").unwrap();
        zip.start_file(
            "Claude.app/Contents/MacOS/Claude",
            options()
                .unix_permissions(0o777)
                .compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(b"synthetic main").unwrap();
        extra(&mut zip);
        zip.finish().unwrap().into_inner()
    }

    struct Attempt {
        _dir: TempDir,
        archive: PathBuf,
        app: PathBuf,
    }

    impl Attempt {
        fn new(bytes: &[u8]) -> Self {
            let dir = Builder::new().prefix("xm-mac-").tempdir().unwrap();
            #[cfg(unix)]
            let work = dir.path().canonicalize().unwrap();
            #[cfg(not(unix))]
            let work = dir.path().to_path_buf();
            let archive = work.join("package.zip");
            fs::write(&archive, bytes).unwrap();
            Self {
                _dir: dir,
                archive,
                app: work.join(APP),
            }
        }

        fn run(&self) -> Result<()> {
            extract_zip(&self.archive, &self.app, &AtomicBool::new(false))
        }
    }

    #[test]
    fn extracts_one_bundle_with_safe_modes_and_implicit_parents() {
        let attempt = Attempt::new(&package(|zip| {
            zip.start_file("Claude.app/Contents/Resources/中文.txt", options())
                .unwrap();
            zip.write_all(b"text").unwrap();
            zip.add_directory("Claude.app/Contents/Resources", options())
                .unwrap();
        }));
        assert_eq!(attempt.run(), Ok(()));
        let contents = attempt.app.join("Contents");
        assert_eq!(
            fs::read(contents.join("MacOS/Claude")).unwrap(),
            b"synthetic main"
        );
        assert_eq!(
            fs::read(contents.join("Resources/中文.txt")).unwrap(),
            b"text"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for (file, mode) in [("Info.plist", 0o644), ("MacOS/Claude", 0o755)] {
                let actual = fs::metadata(contents.join(file))
                    .unwrap()
                    .permissions()
                    .mode();
                assert_eq!(actual & 0o7777, mode);
            }
        }
    }

    #[test]
    fn resolves_electron_aliases_before_any_link_is_created() {
        let bytes = package(|zip| {
            zip.add_symlink(
                format!("{FRAME}/Resources"),
                "Versions/Current/Resources",
                options(),
            )
            .unwrap();
            zip.add_symlink(format!("{FRAME}/Versions/Current"), "A", options())
                .unwrap();
            zip.start_file(format!("{FRAME}/Versions/A/Resources/test"), options())
                .unwrap();
            zip.write_all(b"real").unwrap();
        });
        // This verifies the same decision on Windows without requiring symlink privileges.
        let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        assert!(plan(&mut zip, APP, &AtomicBool::new(false)).is_ok());
        #[cfg(unix)]
        {
            let attempt = Attempt::new(&bytes);
            assert_eq!(attempt.run(), Ok(()));
            let framework = attempt.archive.parent().unwrap().join(FRAME);
            assert_eq!(
                fs::read_link(framework.join("Versions/Current")).unwrap(),
                Path::new("A")
            );
            assert_eq!(fs::read(framework.join("Resources/test")).unwrap(), b"real");
        }
    }

    #[test]
    fn codex_helper_links_require_matching_framework_and_in_tree_targets() {
        let mut tree = Tree::new();
        for (helper, framework) in [
            ("Spot", "Sentry"),
            ("Spot", "OpenAIXPlat"),
            ("Skydive", "LiveKitWebRTC"),
        ] {
            let base = format!(
                "Contents/Resources/{helper}.app/Contents/Frameworks/{framework}.framework"
            );
            let real = format!("{base}/Versions/A/{framework}");
            insert(
                &mut tree,
                &real,
                Node::File {
                    index: 0,
                    executable: true,
                },
            )
            .unwrap();
            insert(
                &mut tree,
                &format!("{base}/Versions/A/Resources"),
                Node::Dir,
            )
            .unwrap();
            for (leaf, dest) in [
                ("Versions/Current", "A"),
                ("Resources", "Versions/Current/Resources"),
                (framework, &format!("Versions/Current/{framework}")),
            ] {
                let path = format!("{base}/{leaf}");
                assert!(valid_alias("ChatGPT.app", &path, dest));
                assert!(!valid_alias("Claude.app", &path, dest));
                for other in ["../A", "Versions/Current/../bin", "/Applications", ""] {
                    assert!(!valid_alias("ChatGPT.app", &path, other));
                }
                insert(&mut tree, &path, Node::Link(dest.into())).unwrap();
            }
            assert_eq!(resolve(&tree, &base, framework, &mut 24).unwrap(), real);
            assert_eq!(
                resolve(&tree, &base, "Resources", &mut 24).unwrap(),
                format!("{base}/Versions/A/Resources")
            );
            assert!(!valid_alias(
                "ChatGPT.app",
                &format!("{base}/Other"),
                "Versions/Current/Other"
            ));
            let path = format!("{base}/Versions/Current");
            tree.insert(path, Node::Link("Missing".into()));
            assert!(resolve(&tree, &base, framework, &mut 24).is_err());
        }
    }

    #[test]
    fn codex_accepts_bundled_resources_and_node_shims_only_when_they_resolve() {
        let name = "ChatGPT.app";
        let shim = format!("{CODEX_BIN}/semver");
        let target = "../semver/bin/semver.js";
        let alias = "Contents/Resources/node";
        let binary = "cua_node/bin/node";
        for (path, target) in [
            (alias, binary),
            (&shim, target),
            (
                "Contents/Resources/Spot.app/Contents/MacOS/Spot",
                "ChatGPT Dot",
            ),
            ("Contents/Resources/Hyperdrive.app", "Skydive.app"),
            ("Contents/Resources/rg", "codex-cli/codex-path/rg"),
        ] {
            assert!(valid_alias(name, path, target));
            assert!(!valid_alias(APP, path, target));
        }
        let shim_target = "Contents/Resources/cua_node/lib/node_modules/semver/bin/semver.js";
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for relative in [
            "Contents/Info.plist",
            "Contents/MacOS/Codex",
            "Contents/Resources/cua_node/bin/node",
            shim_target,
        ] {
            zip.start_file(
                format!("{name}/{relative}"),
                options().unix_permissions(0o755),
            )
            .unwrap();
            zip.write_all(b"fixture").unwrap();
        }
        for (path, dest) in [(alias, binary), (shim.as_str(), target)] {
            zip.add_symlink(format!("{name}/{path}"), dest, options())
                .unwrap();
        }
        let mut zip = ZipArchive::new(zip.finish().unwrap()).unwrap();
        let tree = plan(&mut zip, name, &AtomicBool::new(false)).unwrap();
        assert_eq!(
            resolve(&tree, CODEX_BIN, target, &mut 24).unwrap(),
            shim_target
        );
        assert!(resolve(&tree, CODEX_BIN, "../missing", &mut 24).is_err());
        for bad in [
            "../..",
            ".././here",
            "../foo/../../bar",
            "../",
            "/tmp",
            "../../bin/tool",
            "..\\other",
        ] {
            assert!(!valid_alias(name, &shim, bad));
        }
        assert!(!valid_alias(name, alias, "../MacOS/Codex"));
        assert!(!valid_alias(
            name,
            "Contents/Resources/unrelated",
            "cua_node/bin/node"
        ));
    }

    #[test]
    fn rejects_other_roots_ambiguous_names_and_path_conflicts_before_writing() {
        for path in [
            "Other.app/Contents/Info.plist",
            "Claude.app/README",
            "Claude.app/Contents/../../outside",
            "Claude.app/Contents/./outside",
            "Claude.app/Contents//outside",
            "Claude.app/Contents/Info.plist/nested",
            "Claude.app/Contents/INFO.PLIST",
            "Claude.app/Contents/MacOS",
            "Claude.app/Contents/a:stream",
            r"Claude.app/Contents/..\outside",
            "/Claude.app/Contents/outside",
        ] {
            let attempt = Attempt::new(&package(|zip| {
                zip.start_file(path, options()).unwrap();
                zip.write_all(b"bad").unwrap();
            }));
            assert_eq!(attempt.run(), Err(INVALID), "{path}");
            assert!(!attempt.app.exists());
            assert!(!attempt.archive.parent().unwrap().join("outside").exists());
        }
    }

    #[test]
    fn rejects_missing_external_cyclic_and_traversed_links() {
        for target in [
            "",
            "/Applications",
            "../A",
            "A/../B",
            "C:/file",
            "Missing",
            "Loop",
        ] {
            let attempt = Attempt::new(&package(|zip| {
                zip.add_symlink(format!("{FRAME}/Loop"), target, options())
                    .unwrap();
            }));
            assert_eq!(attempt.run(), Err(INVALID), "{target}");
            assert!(!attempt.app.exists());
        }
        for link_first in [false, true] {
            let attempt = Attempt::new(&package(|zip| {
                let link = |zip: &mut Writer| {
                    zip.add_symlink(format!("{FRAME}/Alias"), "Real", options())
                        .unwrap();
                };
                zip.add_directory(format!("{FRAME}/Real"), options())
                    .unwrap();
                if link_first {
                    link(zip);
                }
                zip.start_file(format!("{FRAME}/Alias/file"), options())
                    .unwrap();
                if !link_first {
                    link(zip);
                }
            }));
            assert_eq!(attempt.run(), Err(INVALID));
            assert!(!attempt.app.exists());
        }
    }

    #[test]
    fn refuses_reuse_wrong_staging_missing_contents_and_cancelled_work() {
        let attempt = Attempt::new(&package(|_| {}));
        assert_eq!(
            extract_zip(&attempt.archive, &attempt.app, &AtomicBool::new(true)),
            Err(Failure::Cancelled)
        );
        assert!(!attempt.app.exists());
        let wrong = attempt.app.with_file_name("Other.app");
        assert_eq!(
            extract_zip(&attempt.archive, &wrong, &AtomicBool::new(false)),
            Err(INVALID)
        );
        let nested = attempt.app.join("inner").join(APP);
        assert_eq!(
            extract_zip(&attempt.archive, &nested, &AtomicBool::new(false)),
            Err(Failure::InstallRejected)
        );
        fs::create_dir(&attempt.app).unwrap();
        let marker = attempt.app.join("marker");
        fs::write(&marker, b"keep").unwrap();
        assert_eq!(attempt.run(), Err(Failure::InstallRejected));
        assert_eq!(fs::read(marker).unwrap(), b"keep");

        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.add_directory(APP, options()).unwrap();
        let empty = Attempt::new(&zip.finish().unwrap().into_inner());
        assert_eq!(empty.run(), Err(INVALID));
        assert!(!empty.app.exists());
    }

    #[test]
    fn rejects_large_declared_size_inconsistent_headers_bad_crc_and_truncated_zip() {
        let bytes = package(|_| {});
        let find = |needle: &[u8]| {
            bytes
                .windows(needle.len())
                .position(|s| s == needle)
                .unwrap()
        };
        let mut large = bytes.clone();
        let size = ((MAX_FILE + 1) as u32).to_le_bytes();
        let name = b"Claude.app/Contents/MacOS/Claude";
        let local = find(name) - 30;
        let central = bytes.windows(name.len()).rposition(|s| s == name).unwrap() - 46;
        large[local + 22..local + 26].copy_from_slice(&size);
        large[central + 24..central + 28].copy_from_slice(&size);
        let attempt = Attempt::new(&large);
        assert_eq!(attempt.run(), Err(INVALID));
        assert!(!attempt.app.exists());
        let mut mismatch = bytes.clone();
        mismatch[find(name)] = b'X';
        let attempt = Attempt::new(&mismatch);
        assert_eq!(attempt.run(), Err(INVALID));
        assert!(!attempt.app.exists());
        let mut corrupt = bytes.clone();
        corrupt[find(b"synthetic plist")] ^= 1;
        assert_eq!(Attempt::new(&corrupt).run(), Err(INVALID));
        assert_eq!(Attempt::new(&bytes[..bytes.len() - 1]).run(), Err(INVALID));
    }

    #[test]
    fn does_not_write_an_overrun_or_bytes_received_after_cancellation() {
        let cancel = AtomicBool::new(false);
        let mut written = Vec::new();
        assert_eq!(
            copy_exact(&b"too long"[..], &mut written, 2, &cancel),
            Err(INVALID)
        );
        assert!(written.is_empty());
        assert_eq!(
            copy_exact(&b"short"[..], io::sink(), 6, &cancel),
            Err(INVALID)
        );
        struct CancelOnRead<'a>(&'a AtomicBool);
        impl Read for CancelOnRead<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.0.store(true, Ordering::Relaxed);
                buf[0] = 0;
                Ok(1)
            }
        }
        assert_eq!(
            copy_exact(CancelOnRead(&cancel), &mut written, 1, &cancel),
            Err(Failure::Cancelled)
        );
        assert!(written.is_empty());
    }
}
