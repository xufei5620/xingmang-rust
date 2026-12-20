//! 固定版本的 Windows x64 免安装包。调用方独占暂存目录，失败时丢弃整棵树。
use crate::{Result, running, transfer::same_hex};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::Path,
    sync::atomic::AtomicBool,
};
use xingmang_storage::tools;
use zip::{CompressionMethod, System, ZipArchive};

pub(super) const SIZE: usize = 37_748_064;
pub(super) const SHA256: &str = "d2046d28c2c3dcd211ac5145c0bf30e2047ef9dfb306693c8c6e2eccd8b95fa5";
const PREFIX: &str = "node-v24.22.1-win-x64/";
const NODE: &str = "node.exe";
const MANIFEST: &str = "node_modules/npm/package.json";
const BLOCK: usize = 64 * 1024;
const BAD_HASH: &str = "Node.js 安装包大小或校验值不符。";
const BAD_ZIP: &str = "Node.js 安装包损坏或内容与指定版本不符。";
const BAD_PATH: &str = "Node.js 安装包包含异常或重复的路径。";
const WRITE_ERROR: &str = "无法写入独立的 Node.js 暂存目录。";

struct Layout {
    entries: usize,
    expanded: u64,
    node_sha256: &'static str,
}

const RELEASE: Layout = Layout {
    entries: 2459,
    expanded: 107_345_970,
    node_sha256: "d702daa815eabbff763c7d3808e235cf031cf2ca70211b56847bc72f51e240e5",
};

pub(super) fn extract(bytes: &[u8], root: &Path, cancel: &AtomicBool) -> Result<()> {
    running(cancel)?;
    if bytes.len() != SIZE {
        return Err(BAD_HASH);
    }
    let mut hash = Sha256::new();
    for block in bytes.chunks(BLOCK) {
        running(cancel)?;
        hash.update(block);
    }
    if !same_hex(&hash.finalize(), SHA256) {
        return Err(BAD_HASH);
    }
    // 只有整包摘要匹配后，才允许 ZIP 库按中央目录分配内存。
    unpack(bytes, root, cancel, &RELEASE)
}

fn valid_part(part: &str) -> bool {
    if part.is_empty()
        || part.len() > 96
        || part.ends_with('.')
        || !part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+@".contains(&b))
    {
        return false;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "NUL" | "AUX" | "PRN")
        && !matches!(
            stem.as_bytes(),
            [b'C', b'O', b'M', b'0'..=b'9'] | [b'L', b'P', b'T', b'0'..=b'9']
        )
}

fn relative(raw: &[u8], dir: bool) -> Result<&str> {
    let name = std::str::from_utf8(raw).map_err(|_| BAD_PATH)?;
    if dir && name == PREFIX {
        return Ok("");
    }
    let rest = name.strip_prefix(PREFIX).ok_or(BAD_PATH)?;
    let rest = if dir {
        rest.strip_suffix('/').ok_or(BAD_PATH)?
    } else {
        rest
    };
    if rest.len() > 160 || rest.split('/').count() > 12 || !rest.split('/').all(valid_part) {
        return Err(BAD_PATH);
    }
    Ok(rest)
}

struct Item {
    index: usize,
    name: String,
    dir: bool,
}

fn plan(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    layout: &Layout,
    cancel: &AtomicBool,
) -> Result<Vec<Item>> {
    if archive.len() != layout.entries
        || archive.offset() != 0
        || archive.decompressed_size() != Some(layout.expanded.into())
    {
        return Err(BAD_ZIP);
    }
    // 同时拒绝重复的原始名称、重叠项、目录外的本地头以及两处文件头不一致。
    archive.validate_header_consistency().map_err(|_| BAD_ZIP)?;
    let mut seen = BTreeMap::<String, (String, bool)>::new();
    let mut items = Vec::new();
    for index in 0..archive.len() {
        running(cancel)?;
        let entry = archive.by_index_data(index).map_err(|_| BAD_ZIP)?;
        let dir = entry.is_dir();
        let name = relative(entry.name_raw(), dir)?;
        // 本版恰好只有 DOS 目录和普通文件。不接受 Unix 链接、设备、重解析点等其他属性。
        if entry.system() != System::Dos
            || entry.external_attributes() != if dir { 0x10 } else { 0x20 }
            || entry.encrypted()
            || !matches!(
                entry.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated
            )
            || (dir && (entry.size() != 0 || entry.compressed_size() != 0))
            || (name != NODE && entry.size() > 1024 * 1024)
            || (name == MANIFEST && entry.size() > BLOCK as u64)
            || (index == 0) != name.is_empty()
        {
            return Err(BAD_ZIP);
        }
        // 官方包逐层列出父目录。要求父目录已经出现，原始拼写完全相同。
        if !name.is_empty() {
            let parent = name.rsplit_once('/').map_or("", |(p, _)| p);
            if !seen
                .get(&parent.to_ascii_lowercase())
                .is_some_and(|(p, d)| *d && p == parent)
            {
                return Err(BAD_PATH);
            }
        }
        if seen
            .insert(name.to_ascii_lowercase(), (name.to_owned(), dir))
            .is_some()
        {
            return Err(BAD_PATH);
        }
        if matches!(name, NODE | "LICENSE" | "node_modules" | "node_modules/npm")
            || name.starts_with("node_modules/npm/")
        {
            items.push(Item {
                index,
                name: name.to_owned(),
                dir,
            });
        }
    }
    for required in [
        NODE,
        "LICENSE",
        MANIFEST,
        "node_modules/npm/LICENSE",
        "node_modules/npm/bin/npm-cli.js",
        "node_modules/npm/lib/cli.js",
    ] {
        if !items.iter().any(|item| !item.dir && item.name == required) {
            return Err(BAD_ZIP);
        }
    }
    Ok(items)
}

#[derive(serde::Deserialize)]
struct Npm {
    name: String,
    version: String,
}

fn unpack(bytes: &[u8], root: &Path, cancel: &AtomicBool, layout: &Layout) -> Result<()> {
    running(cancel)?;
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| BAD_ZIP)?;
    let items = plan(&mut archive, layout, cancel)?;
    tools::check_directory(root)?;
    if fs::read_dir(root)
        .map_err(|_| WRITE_ERROR)?
        .next()
        .is_some()
    {
        return Err(WRITE_ERROR);
    }
    let mut buf = vec![0; BLOCK];
    for item in items {
        running(cancel)?;
        let path = root.join(&item.name);
        tools::check_directory(path.parent().ok_or(BAD_PATH)?)?;
        if item.dir {
            fs::create_dir(&path).map_err(|_| WRITE_ERROR)?;
            tools::check_directory(&path)?;
            continue;
        }
        let mut src = archive.by_index(item.index).map_err(|_| BAD_ZIP)?;
        let size = src.size();
        let mut out = File::create_new(&path).map_err(|_| WRITE_ERROR)?;
        let mut node_hash = (item.name == NODE).then(Sha256::new);
        let mut left = size;
        while left > 0 {
            running(cancel)?;
            let chunk = &mut buf[..left.min(BLOCK as u64) as usize];
            src.read_exact(chunk).map_err(|_| BAD_ZIP)?;
            if let Some(hash) = &mut node_hash {
                hash.update(&*chunk);
            }
            out.write_all(chunk).map_err(|_| WRITE_ERROR)?;
            left -= chunk.len() as u64;
        }
        // 读到 EOF 才会触发 CRC 校验，也拒绝超过声明长度的解压数据。
        if src.read(&mut [0]).map_err(|_| BAD_ZIP)? != 0
            || node_hash.is_some_and(|hash| !same_hex(&hash.finalize(), layout.node_sha256))
            || item.name == MANIFEST
                && !serde_json::from_slice::<Npm>(&buf[..size as usize])
                    .is_ok_and(|npm| npm.name == "npm" && npm.version == "11.19.1")
        {
            return Err(BAD_ZIP);
        }
        let identity = tools::identity(&out)?;
        drop(out);
        let actual = tools::open_source(&path)?;
        if tools::identity(&actual)? != identity
            || actual.metadata().map_err(|_| WRITE_ERROR)?.len() != size
        {
            return Err(WRITE_ERROR);
        }
    }
    running(cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::{ZipWriter, write::SimpleFileOptions};

    const NPM: &[u8] = br#"{"name":"npm","version":"11.19.1"}"#;
    static RUN: AtomicBool = AtomicBool::new(false);

    fn fixture(manifest: &[u8], extra: &[(&str, u32)]) -> (Vec<u8>, Layout) {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default()
            .system(System::Dos)
            .compression_method(CompressionMethod::Stored);
        let dirs = [
            "",
            "node_modules/",
            "node_modules/npm/",
            "node_modules/npm/bin/",
            "node_modules/npm/lib/",
            "node_modules/corepack/",
        ];
        for name in dirs {
            writer
                .add_directory(format!("{PREFIX}{name}"), options.external_attributes(0x10))
                .unwrap();
        }
        let files: [(&str, &[u8]); 10] = [
            (NODE, b"abc"),
            ("LICENSE", b"node license"),
            (MANIFEST, manifest),
            ("node_modules/npm/LICENSE", b"npm license"),
            ("node_modules/npm/bin/npm-cli.js", b"cli"),
            ("node_modules/npm/lib/cli.js", b"library"),
            ("node_modules/npm/bin/npx.cmd", b"internal"),
            ("node_modules/corepack/package.json", b"skip"),
            ("npm.cmd", b"skip"),
            ("install_tools.bat", b"skip"),
        ];
        for (name, data) in files {
            let mut file = options.external_attributes(0x20);
            if name == MANIFEST {
                file = file.compression_method(CompressionMethod::Deflated);
            }
            writer.start_file(format!("{PREFIX}{name}"), file).unwrap();
            writer.write_all(data).unwrap();
        }
        for &(name, attr) in extra {
            if attr == 0 {
                writer
                    .add_symlink(format!("{PREFIX}{name}"), "../node.exe", options)
                    .unwrap();
            } else {
                writer
                    .start_file(format!("{PREFIX}{name}"), options.external_attributes(attr))
                    .unwrap();
            }
        }
        let layout = Layout {
            entries: dirs.len() + files.len() + extra.len(),
            expanded: files.iter().map(|(_, data)| data.len() as u64).sum::<u64>()
                + extra.iter().filter(|(_, attr)| *attr == 0).count() as u64
                    * b"../node.exe".len() as u64,
            node_sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        (writer.finish().unwrap().into_inner(), layout)
    }

    #[test]
    fn strips_only_the_release_prefix_and_keeps_npm_intact() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let (bytes, layout) = fixture(NPM, &[]);
        unpack(&bytes, dir, &RUN, &layout).unwrap();
        assert_eq!(fs::read(dir.join(NODE)).unwrap(), b"abc");
        assert_eq!(fs::read(dir.join("LICENSE")).unwrap(), b"node license");
        assert_eq!(fs::read(dir.join(MANIFEST)).unwrap(), NPM);
        assert_eq!(
            fs::read(dir.join("node_modules/npm/bin/npx.cmd")).unwrap(),
            b"internal"
        );
        assert_eq!(fs::read_dir(dir).unwrap().count(), 3);
        assert!(!dir.join("node_modules/corepack").exists());
    }

    #[test]
    fn rejects_unsafe_names_before_platform_path_parsing() {
        for name in [
            "",
            "../node.exe",
            "npm/./foo",
            "npm//x",
            "npm/../x",
            "/x",
            "C:/x",
            "x:stream",
            "x.",
            "x ",
            "NUL.js",
            "cOm1",
            "AUX",
            "x~1",
            "a\\x",
            "x\0",
            "é",
        ] {
            assert!(
                relative(format!("{PREFIX}{name}").as_bytes(), false).is_err(),
                "{name:?}"
            );
        }
        assert!(relative(b"other/node.exe", false).is_err());
        assert!(relative(b"node-v24.22.1-win-x64//", true).is_err());
    }

    #[test]
    fn validates_even_skipped_entries_before_writing() {
        let root = tempfile::tempdir().unwrap();
        for extra in [
            ("NODE.EXE", 0x20),
            ("Node_Modules/npm/o", 0x20),
            ("node.exe/child", 0x20),
            ("missing/child", 0x20),
            ("node_modules/corepack/../x", 0x20),
            ("node_modules/corepack/link", 0),
            ("redirect", 0x420),
            ("device", 0x40),
        ] {
            let (bytes, layout) = fixture(NPM, &[extra]);
            assert!(
                unpack(&bytes, root.path(), &RUN, &layout).is_err(),
                "{extra:?}"
            );
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        }
    }

    #[test]
    fn refuses_duplicate_raw_names_and_conflicting_local_headers() {
        let root = tempfile::tempdir().unwrap();
        let (mut bytes, mut layout) = fixture(NPM, &[("node.ex2", 0x20)]);
        let needle = b"node.ex2";
        let positions: Vec<_> = bytes
            .windows(needle.len())
            .enumerate()
            .filter_map(|(i, w)| (w == needle).then_some(i + needle.len() - 1))
            .collect();
        assert_eq!(positions.len(), 2);
        bytes[positions[0]] = b'e';
        assert!(unpack(&bytes, root.path(), &RUN, &layout).is_err());
        bytes[positions[1]] = b'e';
        // 即使库按重名折叠后条目数量和总长度碰巧匹配，也必须拒绝。
        layout.entries -= 1;
        assert!(unpack(&bytes, root.path(), &RUN, &layout).is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn checks_pin_cancellation_and_expanded_size_before_writes() {
        let root = tempfile::tempdir().unwrap();
        let (bytes, mut layout) = fixture(NPM, &[]);
        assert_eq!(extract(&bytes, root.path(), &RUN), Err(BAD_HASH));
        assert_eq!(
            extract(&bytes, root.path(), &AtomicBool::new(true)),
            Err(crate::CANCELLED)
        );
        layout.expanded += 1;
        assert!(unpack(&bytes, root.path(), &RUN, &layout).is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn refuses_nonempty_staging_without_modifying_prior_contents() {
        let root = tempfile::tempdir().unwrap();
        let marker = root.path().join("unrelated");
        fs::write(&marker, b"old").unwrap();
        fs::hard_link(&marker, root.path().join(NODE)).unwrap();
        let (bytes, layout) = fixture(NPM, &[]);
        assert!(unpack(&bytes, root.path(), &RUN, &layout).is_err());
        assert_eq!(fs::read(marker).unwrap(), b"old");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    }

    #[test]
    fn rejects_wrong_node_digest_npm_version_and_bad_crc() {
        let (mut bytes, layout) = fixture(NPM, &[]);
        let root = tempfile::tempdir().unwrap();
        let wrong_digest = Layout {
            node_sha256: SHA256,
            ..layout
        };
        assert_eq!(
            unpack(&bytes, root.path(), &RUN, &wrong_digest),
            Err(BAD_ZIP)
        );
        let root = tempfile::tempdir().unwrap();
        let (wrong, other) = fixture(br#"{"name":"npm","version":"11.19.2"}"#, &[]);
        assert_eq!(unpack(&wrong, root.path(), &RUN, &other), Err(BAD_ZIP));
        let root = tempfile::tempdir().unwrap();
        let license = b"node license";
        let index = bytes
            .windows(license.len())
            .position(|w| w == license)
            .unwrap();
        bytes[index] ^= 1;
        assert_eq!(unpack(&bytes, root.path(), &RUN, &layout), Err(BAD_ZIP));
    }
}
