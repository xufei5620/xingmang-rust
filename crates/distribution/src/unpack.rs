//! 仅处理已校验摘要的官方安装包。上层提供独占空目录，任何失败均丢弃整棵暂存树。
use std::{
    collections::{BTreeMap, btree_map::Entry},
    fs::{DirBuilder, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use brotli::{BrotliDecompressStream, BrotliResult, BrotliState, HeapAlloc};
use flate2::bufread::GzDecoder;
use serde::Deserialize;
use xingmang_tool_planner::Tool;

const MAX_ENTRIES: usize = 512;
const MAX_FILE: u64 = 640 * 1024 * 1024;
const MAX_TOTAL: u64 = 1024 * 1024 * 1024;
const MAX_MANIFEST: u64 = 256 * 1024;
const BLOCK: usize = 64 * 1024;
const BAD_ARCHIVE: &str = "安装包损坏或格式不受支持";
const BAD_PATH: &str = "安装包包含不安全或重复的路径";
const BAD_LAYOUT: &str = "安装包内容与预期的工具或平台不符";
const TOO_LARGE: &str = "安装包展开后超出大小或数量限制";
const WRITE_ERROR: &str = "无法写入安装暂存目录";
const CANCELLED: &str = "安装已取消";

type Checked<T> = Result<T, &'static str>;

#[derive(Deserialize, PartialEq)]
struct NpmManifest {
    name: String,
    version: String,
    os: [String; 1],
    cpu: [String; 1],
    libc: Option<[String; 1]>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct CodexManifest {
    layout_version: u32,
    version: String,
    target: String,
    variant: String,
    entrypoint: String,
    resources_dir: String,
    path_dir: String,
}

struct Layout {
    npm: NpmManifest,
    entry: String,
    grok: bool,
    codex: Option<CodexManifest>,
}

pub(super) fn unpack(
    input: &mut File,
    directory: &Path,
    spec: &super::Spec,
    cancel: &AtomicBool,
) -> Result<(), &'static str> {
    active(cancel)?;
    if spec.tool == Tool::AntigravityCli && spec.os == "darwin" {
        return crate::agy_mac::unpack(input, directory, spec, cancel);
    }
    if spec.standalone() {
        if spec.os != "win32" {
            return Err(BAD_LAYOUT);
        }
        // On Windows the npm Grok payload can be unsigned even at the same
        // version. Only the native releases of xAI and Google are selected here.
        let mut file =
            std::fs::File::create_new(directory.join(spec.entry())).map_err(|_| WRITE_ERROR)?;
        let mut source = Source(input, cancel);
        let size = std::io::copy(&mut source.by_ref().take(spec.bytes + 1), &mut file)
            .map_err(|_| WRITE_ERROR)?;
        active(cancel)?;
        if size != spec.bytes {
            return Err(BAD_LAYOUT);
        }
        return file.sync_all().map_err(|_| WRITE_ERROR);
    }
    let layout = Layout {
        npm: NpmManifest {
            name: spec.package.clone(),
            version: spec.package_version.clone(),
            os: [spec.os.into()],
            cpu: [spec.cpu.into()],
            libc: (spec.tool == Tool::Claude && spec.os == "linux").then(|| ["glibc".into()]),
        },
        entry: spec.entry(),
        grok: matches!(spec.tool, Tool::Grok),
        codex: matches!(spec.tool, Tool::Codex).then(|| CodexManifest {
            layout_version: 1,
            version: spec.version.clone(),
            target: spec.target.into(),
            variant: "codex".into(),
            entrypoint: if spec.os == "win32" {
                "bin/codex.exe"
            } else {
                "bin/codex"
            }
            .into(),
            resources_dir: "codex-resources".into(),
            path_dir: "codex-path".into(),
        }),
    };
    let result = extract(input, directory, &layout, cancel);
    active(cancel)?;
    result
}

fn active(cancel: &AtomicBool) -> Checked<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(CANCELLED)
    } else {
        Ok(())
    }
}

// 即使压缩流长时间不产出数据，也在下一次读取压缩块时响应取消。
struct Source<'a, R>(R, &'a AtomicBool);

impl<R: Read> Read for Source<'_, R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        active(self.1).map_err(io::Error::other)?;
        self.0.read(bytes)
    }
}

fn valid_component(part: &str) -> bool {
    if part.is_empty()
        || part.len() > 128
        || part.starts_with(' ')
        || part.ends_with([' ', '.'])
        || !part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+@ ()".contains(&b))
    {
        return false;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !matches!(
            stem.as_bytes(),
            [b'C', b'O', b'M', b'0'..=b'9'] | [b'L', b'P', b'T', b'0'..=b'9']
        )
}

fn invalid_path_field(field: &[u8]) -> bool {
    field.contains(&b'\\') || field.iter().skip_while(|b| **b != 0).any(|b| *b != 0)
}

fn relative_name(header: &tar::Header, directory: bool) -> Checked<String> {
    // 在标准库进行平台相关的路径处理前检查原始字节，包括可能被 tar 转成斜杠的反斜杠。
    let raw = header.as_old();
    if invalid_path_field(&raw.name)
        || raw.linkname.iter().any(|b| *b != 0)
        || header
            .as_ustar()
            .is_some_and(|h| invalid_path_field(&h.prefix))
    {
        return Err(BAD_PATH);
    }
    let bytes = header.path_bytes();
    let name = std::str::from_utf8(&bytes).map_err(|_| BAD_PATH)?;
    let name = if directory {
        name.strip_suffix('/').unwrap_or(name)
    } else {
        name
    };
    if name == "package" && directory {
        return Ok(String::new());
    }
    let rel = name.strip_prefix("package/").ok_or(BAD_PATH)?;
    if rel.len() > 240 || rel.split('/').count() > 16 || !rel.split('/').all(valid_component) {
        return Err(BAD_PATH);
    }
    Ok(rel.to_owned())
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Parent,
    Directory,
    File,
}

// 同时登记隐式父目录，避免 A/x 和 a/y 在不同系统中指向不同的树。
// 目录允许在子文件之后显式出现一次。只新建本次记录过的路径，从不复用已有文件或目录。
#[derive(Default)]
struct Names(BTreeMap<String, (String, Kind)>);

impl Names {
    fn reserve(&mut self, root: &Path, name: &str, kind: Kind) -> Checked<()> {
        let mut path = String::new();
        for part in name.split('/') {
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(part);
            let node = if path == name { kind } else { Kind::Parent };
            match self.0.entry(path.to_ascii_lowercase()) {
                Entry::Vacant(v) => {
                    if node != Kind::File && !path.is_empty() {
                        let builder = DirBuilder::new();
                        #[cfg(unix)]
                        let builder = {
                            let mut b = builder;
                            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
                            b
                        };
                        builder.create(root.join(&path)).map_err(|_| WRITE_ERROR)?;
                    }
                    v.insert((path.clone(), node));
                }
                Entry::Occupied(mut o) => {
                    let (spelling, previous) = o.get_mut();
                    if *spelling != path || *previous == Kind::File {
                        return Err(BAD_PATH);
                    }
                    match node {
                        Kind::Parent => {}
                        Kind::Directory if *previous == Kind::Parent => *previous = Kind::Directory,
                        _ => return Err(BAD_PATH),
                    }
                }
            }
        }
        Ok(())
    }

    fn contains(&self, name: &str, file: bool) -> bool {
        self.0
            .get(&name.to_ascii_lowercase())
            .is_some_and(|(spelling, kind)| spelling == name && (*kind == Kind::File) == file)
    }
}

fn charge(left: &mut u64, size: u64) -> Checked<()> {
    if size > MAX_FILE || size > *left {
        return Err(TOO_LARGE);
    }
    *left -= size;
    Ok(())
}

// npm 包里连 runtime.json 也可能带执行位。只认指定目标目录内、明确列出的程序，
// 同一份清单用于检查缺件和授予执行位，Windows 上离线解包时也检查 Unix 包的完整性。
fn codex_helpers(os: &str) -> Checked<&'static [&'static str]> {
    const CODE_HOST: &str = "bin/codex-code-mode-host";
    const VOICE_HOST: &str = "codex-resources/voice/bin/codex-voice-host";
    const RG: &str = "codex-path/rg";
    match os {
        "win32" => Ok(&["codex-path/rg.exe"]),
        "darwin" => Ok(&[CODE_HOST, VOICE_HOST, RG]),
        "linux" => Ok(&[CODE_HOST, VOICE_HOST, RG, "codex-resources/bwrap"]),
        _ => Err(BAD_LAYOUT),
    }
}

fn extract(input: impl Read, root: &Path, layout: &Layout, cancel: &AtomicBool) -> Checked<()> {
    active(cancel)?;
    let codex_root = layout
        .codex
        .as_ref()
        .map(|c| format!("vendor/{}/", c.target));
    let codex_json = codex_root
        .as_ref()
        .map(|p| format!("{p}codex-package.json"));
    let helpers = if codex_root.is_some() {
        codex_helpers(&layout.npm.os[0])?
    } else {
        &[]
    };
    let grok_br = layout.grok.then(|| format!("{}.br", layout.entry));
    let mut names = Names::default();
    let mut tar_left = MAX_TOTAL;
    let mut disk_left = MAX_TOTAL;
    let mut gzip = GzDecoder::new(BufReader::with_capacity(BLOCK, Source(input, cancel)));
    let mut archive = tar::Archive::new(&mut gzip);
    let mut buffer = vec![0; BLOCK];

    // raw 禁止库自动收集 PAX、GNU 长名及稀疏文件等扩展，所有头都必须先过本层限制。
    let entries = archive.entries().map_err(|_| BAD_ARCHIVE)?.raw(true);
    for (index, item) in entries.enumerate() {
        active(cancel)?;
        if index >= MAX_ENTRIES {
            return Err(TOO_LARGE);
        }
        let mut entry = item.map_err(|_| BAD_ARCHIVE)?;
        let ty = entry.header().entry_type();
        let size = entry.size();
        if !(ty.is_file() || ty.is_dir() && size == 0) {
            return Err(BAD_ARCHIVE);
        }
        charge(&mut tar_left, size)?;
        let name = relative_name(entry.header(), ty.is_dir())?;
        if ty.is_dir() {
            names.reserve(root, &name, Kind::Directory)?;
            continue;
        }
        names.reserve(root, &name, Kind::File)?;
        let compressed = grok_br.as_deref() == Some(name.as_str());
        let path = if compressed {
            names.reserve(root, &layout.entry, Kind::File)?;
            layout.entry.as_str()
        } else {
            if layout.grok && name == layout.entry {
                return Err(BAD_LAYOUT);
            }
            charge(&mut disk_left, size)?;
            name.as_str()
        };

        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut output = options.open(root.join(path)).map_err(|_| WRITE_ERROR)?;
        let written = if compressed {
            let count = decode_grok(
                &mut entry,
                &mut output,
                size,
                disk_left.min(MAX_FILE),
                cancel,
            )?;
            charge(&mut disk_left, count)?;
            count
        } else if path == "package.json" || codex_json.as_deref() == Some(path) {
            if size > MAX_MANIFEST {
                return Err(TOO_LARGE);
            }
            let mut bytes = vec![0; size as usize];
            entry.read_exact(&mut bytes).map_err(|_| BAD_ARCHIVE)?;
            let valid = if path == "package.json" {
                serde_json::from_slice::<NpmManifest>(&bytes).is_ok_and(|m| m == layout.npm)
            } else {
                serde_json::from_slice::<CodexManifest>(&bytes)
                    .is_ok_and(|m| Some(&m) == layout.codex.as_ref())
            };
            if !valid {
                return Err(BAD_LAYOUT);
            }
            output.write_all(&bytes).map_err(|_| WRITE_ERROR)?;
            size
        } else {
            let mut left = size;
            while left != 0 {
                active(cancel)?;
                let count = left.min(BLOCK as u64) as usize;
                entry
                    .read_exact(&mut buffer[..count])
                    .map_err(|_| BAD_ARCHIVE)?;
                output
                    .write_all(&buffer[..count])
                    .map_err(|_| WRITE_ERROR)?;
                left -= count as u64;
            }
            size
        };
        let executable = path == layout.entry
            || codex_root
                .as_deref()
                .and_then(|base| path.strip_prefix(base))
                .is_some_and(|relative| helpers.contains(&relative));
        if executable && written == 0 {
            return Err(BAD_LAYOUT);
        }
        #[cfg(unix)]
        if executable {
            use std::os::unix::fs::PermissionsExt;
            output
                .set_permissions(std::fs::Permissions::from_mode(0o700))
                .map_err(|_| WRITE_ERROR)?;
        }
    }

    // tar 迭代器消费了第一个全零块。继续读到 gzip EOF，校验 CRC、长度并拒绝拼接流。
    let mut padding = 0_usize;
    loop {
        active(cancel)?;
        let count = gzip.read(&mut buffer).map_err(|_| BAD_ARCHIVE)?;
        if count == 0 {
            break;
        }
        padding += count;
        if padding > 1024 * 1024 || buffer[..count].iter().any(|b| *b != 0) {
            return Err(BAD_ARCHIVE);
        }
    }
    if padding < 512
        || !padding.is_multiple_of(512)
        || !gzip
            .into_inner()
            .fill_buf()
            .map_err(|_| BAD_ARCHIVE)?
            .is_empty()
    {
        return Err(BAD_ARCHIVE);
    }
    if !names.contains("package.json", true) || !names.contains(&layout.entry, true) {
        return Err(BAD_LAYOUT);
    }
    if let (Some(c), Some(base), Some(json)) = (&layout.codex, codex_root, codex_json)
        && (layout.entry != format!("{base}{}", c.entrypoint)
            || !names.contains(&json, true)
            || !names.contains(&format!("{base}{}", c.resources_dir), false)
            || helpers
                .iter()
                .any(|name| !names.contains(&format!("{base}{name}"), true)))
    {
        return Err(BAD_LAYOUT);
    }
    active(cancel)
}

// 只有约定的 Grok 入口可以多解一层。严格 Brotli 模式禁用大窗口扩展，
// 每轮限制输入、输出并核对流结束位置，拒绝截断及随附的第二段数据。
fn decode_grok(
    input: &mut impl Read,
    output: &mut impl Write,
    mut remaining: u64,
    limit: u64,
    cancel: &AtomicBool,
) -> Checked<u64> {
    let mut state = BrotliState::new_strict(
        HeapAlloc::default(),
        HeapAlloc::default(),
        HeapAlloc::default(),
    );
    let mut src = vec![0; BLOCK];
    let mut dst = vec![0; BLOCK];
    let (mut available, mut offset, mut total) = (0, 0, 0);
    let mut refill = true;
    let mut written = 0_u64;
    loop {
        active(cancel)?;
        if refill {
            if remaining == 0 || available != 0 {
                return Err(BAD_ARCHIVE);
            }
            available = remaining.min(BLOCK as u64) as usize;
            input
                .read_exact(&mut src[..available])
                .map_err(|_| BAD_ARCHIVE)?;
            remaining -= available as u64;
            offset = 0;
        }
        let mut space = dst.len();
        let mut count = 0;
        let status = BrotliDecompressStream(
            &mut available,
            &mut offset,
            &src,
            &mut space,
            &mut count,
            &mut dst,
            &mut total,
            &mut state,
        );
        written += count as u64;
        if written > limit {
            return Err(TOO_LARGE);
        }
        output.write_all(&dst[..count]).map_err(|_| WRITE_ERROR)?;
        match status {
            BrotliResult::NeedsMoreInput => refill = true,
            BrotliResult::NeedsMoreOutput => refill = false,
            BrotliResult::ResultSuccess if remaining == 0 && available == 0 => return Ok(written),
            _ => return Err(BAD_ARCHIVE),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use tar::{Builder, EntryType, Header};

    const NPM: &[u8] = br#"{"name":"@fixture/native","version":"1.2.3-win32-x64","os":["win32"],"cpu":["x64"],"scripts":{"install":"ignored"}}"#;
    const CODEX: &[u8] = br#"{"layoutVersion":1,"version":"1.2.3","target":"x86_64-pc-windows-msvc","variant":"codex","entrypoint":"bin/codex.exe","resourcesDir":"codex-resources","pathDir":"codex-path"}"#;

    fn layout() -> Layout {
        Layout {
            npm: NpmManifest {
                name: "@fixture/native".into(),
                version: "1.2.3-win32-x64".into(),
                os: ["win32".into()],
                cpu: ["x64".into()],
                libc: None,
            },
            entry: "claude.exe".into(),
            grok: false,
            codex: None,
        }
    }

    fn append(tar: &mut Builder<Vec<u8>>, path: &str, ty: EntryType, bytes: &[u8]) {
        let mut header = Header::new_gnu();
        header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
        header.set_entry_type(ty);
        header.set_size(bytes.len() as u64);
        header.set_mode(0o7777);
        header.set_cksum();
        tar.append(&header, bytes).unwrap();
    }

    fn gzip(tar: Builder<Vec<u8>>) -> Vec<u8> {
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(&tar.into_inner().unwrap()).unwrap();
        gz.finish().unwrap()
    }

    fn packed(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar = Builder::new(Vec::new());
        for (path, bytes) in files {
            append(&mut tar, path, EntryType::Regular, bytes);
        }
        gzip(tar)
    }

    fn run(layout: &Layout, input: &[u8]) -> Checked<tempfile::TempDir> {
        let dir = tempfile::tempdir().unwrap();
        extract(input, dir.path(), layout, &AtomicBool::new(false))?;
        Ok(dir)
    }

    #[test]
    fn claude_strips_package_prefix_and_keeps_notices_without_inheriting_tar_modes() {
        let mut tar = Builder::new(Vec::new());
        append(&mut tar, "package/", EntryType::Directory, b"");
        append(
            &mut tar,
            "package/claude.exe",
            EntryType::Regular,
            b"binary",
        );
        append(
            &mut tar,
            "package/docs/NOTICE.txt",
            EntryType::Regular,
            b"copyright",
        );
        append(&mut tar, "package/docs/", EntryType::Directory, b"");
        append(&mut tar, "package/package.json", EntryType::Regular, NPM);
        let dir = run(&layout(), &gzip(tar)).unwrap();
        let main = dir.path().join("claude.exe");
        let notice = dir.path().join("docs/NOTICE.txt");
        assert_eq!(std::fs::read(&main).unwrap(), b"binary");
        assert_eq!(std::fs::read(&notice).unwrap(), b"copyright");
        assert!(!dir.path().join("package").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                main.metadata().unwrap().permissions().mode() & 0o7777,
                0o700
            );
            assert_eq!(
                notice.metadata().unwrap().permissions().mode() & 0o7777,
                0o600
            );
        }
    }

    #[test]
    fn npm_identity_requires_exact_single_platform_and_a_nonempty_entry() {
        let check = |manifest: &[u8], binary: &[u8]| {
            run(
                &layout(),
                &packed(&[
                    ("package/claude.exe", binary),
                    ("package/package.json", manifest),
                ]),
            )
        };
        for (key, wrong) in [
            ("name", serde_json::json!("other")),
            ("version", serde_json::json!("1.2.3")),
            ("os", serde_json::json!(["linux"])),
            ("cpu", serde_json::json!(["x64", "arm64"])),
            ("cpu", serde_json::json!("x64")),
        ] {
            let mut manifest: serde_json::Value = serde_json::from_slice(NPM).unwrap();
            manifest[key] = wrong;
            assert_eq!(
                check(&serde_json::to_vec(&manifest).unwrap(), b"x").unwrap_err(),
                BAD_LAYOUT
            );
        }
        assert_eq!(check(b"{", b"x").unwrap_err(), BAD_LAYOUT);
        assert_eq!(check(NPM, b"").unwrap_err(), BAD_LAYOUT);
        assert_eq!(
            run(&layout(), &packed(&[("package/package.json", NPM)])).unwrap_err(),
            BAD_LAYOUT
        );
        assert_eq!(
            run(&layout(), &packed(&[("package/claude.exe", b"x")])).unwrap_err(),
            BAD_LAYOUT
        );
    }

    #[test]
    fn codex_checks_platform_manifest_and_retains_the_vendor_tree() {
        let mut spec = layout();
        spec.entry = "vendor/x86_64-pc-windows-msvc/bin/codex.exe".into();
        spec.codex = Some(CodexManifest {
            layout_version: 1,
            version: "1.2.3".into(),
            target: "x86_64-pc-windows-msvc".into(),
            variant: "codex".into(),
            entrypoint: "bin/codex.exe".into(),
            resources_dir: "codex-resources".into(),
            path_dir: "codex-path".into(),
        });
        let check = |manifest: &[u8]| {
            run(
                &spec,
                &packed(&[
                    ("package/package.json", NPM),
                    (
                        "package/vendor/x86_64-pc-windows-msvc/bin/codex.exe",
                        b"native",
                    ),
                    (
                        "package/vendor/x86_64-pc-windows-msvc/codex-resources/voice/licenses/NOTICE.md",
                        b"license",
                    ),
                    (
                        "package/vendor/x86_64-pc-windows-msvc/codex-path/rg.exe",
                        b"rg",
                    ),
                    (
                        "package/vendor/x86_64-pc-windows-msvc/codex-package.json",
                        manifest,
                    ),
                ]),
            )
        };
        let dir = check(CODEX).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join(&spec.entry)).unwrap(),
            b"native"
        );
        assert!(
            dir.path()
                .join("vendor/x86_64-pc-windows-msvc/codex-resources/voice/licenses/NOTICE.md")
                .is_file()
        );
        for key in [
            "layoutVersion",
            "version",
            "target",
            "variant",
            "entrypoint",
            "resourcesDir",
            "pathDir",
        ] {
            let mut json: serde_json::Value = serde_json::from_slice(CODEX).unwrap();
            json[key] = if key == "layoutVersion" {
                2.into()
            } else {
                "wrong".into()
            };
            assert_eq!(
                check(&serde_json::to_vec(&json).unwrap()).unwrap_err(),
                BAD_LAYOUT
            );
        }
    }

    #[test]
    fn grok_only_decodes_the_expected_entry_with_strict_input_and_output_limits() {
        let mut spec = layout();
        spec.entry = "bin/grok.exe".into();
        spec.grok = true;
        let mut seed = 123_u32;
        let native: Vec<_> = (0..3 * BLOCK + 7)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        let mut compressed = Vec::new();
        brotli::CompressorReader::new(native.as_slice(), 4096, 1, 20)
            .read_to_end(&mut compressed)
            .unwrap();
        assert!(compressed.len() > BLOCK);
        let check = |bytes: &[u8]| {
            run(
                &spec,
                &packed(&[
                    ("package/package.json", NPM),
                    ("package/bin/grok.exe.br", bytes),
                    ("package/notice.br", b"opaque"),
                ]),
            )
        };
        let dir = check(&compressed).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("bin/grok.exe")).unwrap(),
            native
        );
        assert_eq!(
            std::fs::read(dir.path().join("notice.br")).unwrap(),
            b"opaque"
        );
        assert!(!dir.path().join("bin/grok.exe.br").exists());
        assert_eq!(
            decode_grok(
                &mut compressed.as_slice(),
                &mut io::sink(),
                compressed.len() as u64,
                12,
                &AtomicBool::new(false)
            ),
            Err(TOO_LARGE)
        );
        assert_eq!(
            check(&compressed[..compressed.len() - 2]).unwrap_err(),
            BAD_ARCHIVE
        );
        compressed.push(0);
        assert_eq!(check(&compressed).unwrap_err(), BAD_ARCHIVE);
    }

    #[test]
    fn rejects_unsafe_component_types_and_collisions_including_parent_aliases() {
        for path in [
            "../outside",
            "/absolute",
            "package/../a",
            "package/a/./b",
            "package/a//b",
            "package/C:/b",
            "package/bin\\tool",
            "package/a:stream",
            "package/a.",
            "package/a ",
            "package/NUL.txt",
            "package/aux",
            "package/Com1.zip",
            "package/LPT9",
            "package/CON .log",
            "package/PROGRA~1/tool",
            "package/COM¹",
            "package/./a",
            "package/a\0another",
        ] {
            assert_eq!(
                run(&layout(), &packed(&[(path, b"x")])).unwrap_err(),
                BAD_PATH,
                "{path}"
            );
        }
        for (first, second) in [
            ("package/a", "package/a"),
            ("package/AA", "package/aa"),
            ("package/Bin/a", "package/bin/b"),
            ("package/a", "package/a/b"),
            ("package/a/b", "package/a"),
        ] {
            assert_eq!(
                run(&layout(), &packed(&[(first, b"x"), (second, b"y")])).unwrap_err(),
                BAD_PATH
            );
        }
        for flag in *b"123467xgLKS" {
            let mut tar = Builder::new(Vec::new());
            append(&mut tar, "package/link", EntryType::new(flag), b"");
            assert_eq!(run(&layout(), &gzip(tar)).unwrap_err(), BAD_ARCHIVE);
        }
    }

    #[test]
    fn enforces_budgets_cancellation_and_complete_single_gzip_stream() {
        let mut left = MAX_TOTAL;
        assert_eq!(charge(&mut left, MAX_FILE + 1), Err(TOO_LARGE));
        charge(&mut left, MAX_FILE).unwrap();
        assert_eq!(charge(&mut left, MAX_TOTAL - MAX_FILE + 1), Err(TOO_LARGE));
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            extract(io::empty(), dir.path(), &layout(), &AtomicBool::new(true)),
            Err(CANCELLED)
        );
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);

        let mut input = packed(&[("package/package.json", NPM), ("package/claude.exe", b"ok")]);
        assert_eq!(
            run(&layout(), &input[..input.len() - 1]).unwrap_err(),
            BAD_ARCHIVE
        );
        let crc = input.len() - 8;
        input[crc] ^= 1;
        assert_eq!(run(&layout(), &input).unwrap_err(), BAD_ARCHIVE);
        input[crc] ^= 1;
        input.extend_from_within(..);
        assert_eq!(run(&layout(), &input).unwrap_err(), BAD_ARCHIVE);
    }

    fn stage(spec: &crate::Spec, input: &[u8]) -> Checked<tempfile::TempDir> {
        use std::io::Seek;
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(input).unwrap();
        file.rewind().unwrap();
        let dir = tempfile::tempdir().unwrap();
        unpack(&mut file, dir.path(), spec, &AtomicBool::new(false))?;
        Ok(dir)
    }

    fn npm_for(spec: &crate::Spec) -> serde_json::Value {
        serde_json::json!({
            "name": spec.package, "version": spec.package_version,
            "os": [spec.os], "cpu": [spec.cpu],
        })
    }

    fn check_file(path: &Path, expected: &[u8], executable: bool) {
        assert_eq!(std::fs::read(path).unwrap(), expected);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = path.metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o7777, if executable { 0o700 } else { 0o600 });
        }
        #[cfg(not(unix))]
        let _ = executable;
    }

    #[test]
    fn mac_agy_unpacks_the_program_instead_of_copying_the_archive() {
        for arch in ["x86_64", "aarch64"] {
            let mut spec = crate::Spec::for_platform(Tool::AntigravityCli, "macos", arch).unwrap();
            let input = packed(&[("antigravity", b"native")]);
            spec.bytes = input.len() as u64;
            let dir = stage(&spec, &input).unwrap();
            assert_eq!(spec.entry(), "agy");
            check_file(&dir.path().join("agy"), b"native", true);
            assert_eq!(dir.path().read_dir().unwrap().count(), 1);
            let invalid = packed(&[("agy", b"wrong archive name")]);
            spec.bytes = invalid.len() as u64;
            assert!(stage(&spec, &invalid).is_err());
        }
    }

    #[test]
    fn unix_claude_requires_the_expected_libc_and_grok_decodes_only_bin_grok_br() {
        let mut br = Vec::new();
        brotli::CompressorReader::new(&b"native"[..], 4096, 1, 20)
            .read_to_end(&mut br)
            .unwrap();
        for platform in ["macos", "linux"] {
            for arch in ["x86_64", "aarch64"] {
                let spec = crate::Spec::for_platform(Tool::Claude, platform, arch).unwrap();
                let mut npm = npm_for(&spec);
                let check = |manifest: &serde_json::Value| {
                    stage(
                        &spec,
                        &packed(&[
                            ("package/claude", b"native"),
                            (
                                "package/package.json",
                                &serde_json::to_vec(manifest).unwrap(),
                            ),
                            ("package/LICENSE.md", b"notice"),
                        ]),
                    )
                };
                if platform == "linux" {
                    assert_eq!(check(&npm).unwrap_err(), BAD_LAYOUT);
                    npm["libc"] = serde_json::json!(["musl"]);
                    assert_eq!(check(&npm).unwrap_err(), BAD_LAYOUT);
                    npm["libc"] = serde_json::json!(["glibc"]);
                }
                let dir = check(&npm).unwrap();
                check_file(&dir.path().join("claude"), b"native", true);
                check_file(&dir.path().join("LICENSE.md"), b"notice", false);

                let spec = crate::Spec::for_platform(Tool::Grok, platform, arch).unwrap();
                let json = serde_json::to_vec(&npm_for(&spec)).unwrap();
                let check = |path: &str| {
                    stage(
                        &spec,
                        &packed(&[
                            ("package/package.json", &json),
                            (path, &br),
                            ("package/THIRD_PARTY_NOTICES.md", b"notice"),
                        ]),
                    )
                };
                let dir = check("package/bin/grok.br").unwrap();
                check_file(&dir.path().join("bin/grok"), b"native", true);
                check_file(&dir.path().join("THIRD_PARTY_NOTICES.md"), b"notice", false);
                assert!(!dir.path().join("bin/grok.br").exists());
                assert_eq!(check("package/bin/grok").unwrap_err(), BAD_LAYOUT);
                assert_eq!(check("package/bin/grok.exe.br").unwrap_err(), BAD_LAYOUT);
            }
        }
    }

    #[test]
    fn unix_codex_requires_helpers_for_the_selected_target_and_keeps_voice_resources() {
        for platform in ["macos", "linux"] {
            for arch in ["x86_64", "aarch64"] {
                let spec = crate::Spec::for_platform(Tool::Codex, platform, arch).unwrap();
                let base = format!("vendor/{}/", spec.target);
                let mut programs = vec![
                    "bin/codex",
                    "bin/codex-code-mode-host",
                    "codex-path/rg",
                    "codex-resources/voice/bin/codex-voice-host",
                ];
                let plugin = if platform == "linux" {
                    programs.push("codex-resources/bwrap");
                    "codex-resources/voice/lib/gstreamer-1.0/libgstaudioresample.so"
                } else {
                    "codex-resources/voice/plugins/libgstaudioresample.dylib"
                };
                let mut manifest: serde_json::Value = serde_json::from_slice(CODEX).unwrap();
                manifest["target"] = spec.target.into();
                manifest["version"] = spec.version.clone().into();
                manifest["entrypoint"] = "bin/codex".into();
                let check = |skip: &str, empty: &str| {
                    let mut tar = Builder::new(Vec::new());
                    append(
                        &mut tar,
                        "package/package.json",
                        EntryType::Regular,
                        &serde_json::to_vec(&npm_for(&spec)).unwrap(),
                    );
                    let mut add = |name: &str, content: &[u8]| {
                        let mut h = Header::new_ustar();
                        h.set_path(format!("package/{base}{name}")).unwrap();
                        h.set_mode(0o7777);
                        h.set_entry_type(EntryType::Regular);
                        h.set_size(content.len() as u64);
                        h.set_cksum();
                        tar.append(&h, content).unwrap();
                    };
                    add(
                        "codex-package.json",
                        &serde_json::to_vec(&manifest).unwrap(),
                    );
                    add("codex-resources/voice/runtime.json", b"{}");
                    add(plugin, b"plugin");
                    for &program in &programs {
                        if program != skip {
                            add(program, if program == empty { b"" } else { b"program" });
                        }
                    }
                    stage(&spec, &gzip(tar))
                };
                let dir = check("", "").unwrap();
                let vendor = dir.path().join(base.as_str());
                for &program in &programs {
                    check_file(&vendor.join(program), b"program", true);
                    assert_eq!(check(program, "").unwrap_err(), BAD_LAYOUT);
                    assert_eq!(check("", program).unwrap_err(), BAD_LAYOUT);
                }
                check_file(&vendor.join(plugin), b"plugin", false);
                check_file(
                    &vendor.join("codex-resources/voice/runtime.json"),
                    b"{}",
                    false,
                );
            }
        }
    }

    #[test]
    fn ustar_prefix_rejects_ambiguous_paths_before_joining_the_name() {
        let mut h = Header::new_ustar();
        h.set_path("file").unwrap();
        for prefix in ["package/../x", "package\\dir", "package/dir\0suffix"] {
            let field = &mut h.as_ustar_mut().unwrap().prefix;
            field.fill(0);
            field[..prefix.len()].copy_from_slice(prefix.as_bytes());
            assert_eq!(relative_name(&h, false), Err(BAD_PATH));
        }
    }
}
