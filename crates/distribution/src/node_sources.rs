//! Offline Node.js / npm policy. No filesystem, command or network access.
//! Use the direct region for winget and re-evaluate the download region after
//! a route change. Start each fallback from its own index and a fresh file.
//! Never treat a matching digest as proof of an Authenticode or Developer ID
//! signature. The installer must enforce the publisher and protect staging.

use crate::{Order, Result, transfer::same_hex};
use serde::{
    Deserialize, Deserializer,
    de::{Error as _, IgnoredAny, SeqAccess, Visitor},
};
use sha2::{Digest, Sha256};
use std::time::Duration;
pub use xingmang_tool_planner::Platform;

const MIB: usize = 1024 * 1024;
const INDEX_LIMIT: usize = 4 * MIB;
const SUMS_LIMIT: usize = 2 * MIB;
const PACKAGE_LIMIT: usize = 160 * MIB;
const OFFICIAL: &str = "https://nodejs.org/dist/";
const MIRROR: &str = "https://npmmirror.com/mirrors/node/";
const CDN: &str = "https://cdn.npmmirror.com/binaries/node/";
const BAD_INDEX: &str = "未找到适用于此处理器的有效 Node.js LTS 安装包。";
const BAD_SUM: &str = "无法从 Node.js 校验清单确定唯一的安装包摘要。";
const BAD_SIZE: &str = "Node.js 安装包大小无效或下载不完整。";
pub const PINNED_VERSION: &str = "v24.22.1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arch {
    X64,
    Arm64,
}

impl Arch {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "x86_64" | "x64" => Some(Self::X64),
            "aarch64" | "arm64" => Some(Self::Arm64),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    platform: Platform,
    arch: Arch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Prepare,
    InstallTool,
    UpdateForCertificates,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Local<'a> {
    /// Trusted probe output. None means missing or unknown, not a failed probe.
    pub node_version: Option<&'a str>,
    pub npm_usable: bool,
    pub detection_failed: bool,
    /// Only true if the selected executable is the verified managed bin/node.
    pub using_managed_node: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Keep,
    Install,
    /// Keep using the previous working installation if this refresh fails.
    RefreshIfPossible,
}

/// Resolve the base via the host's trusted path provider. Never join values
/// supplied by a release, archive, environment override or renderer as names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base {
    ProgramFiles,
    Home,
    /// Absolute XDG_DATA_HOME or the user's ~/.local/share.
    LinuxDataHome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Publisher {
    /// Verify both the MSI and installed node.exe using Windows trust APIs.
    Authenticode {
        common_names: [&'static str; 2],
    },
    /// Require the pinned Apple Developer ID on the extracted bin/node.
    DeveloperId {
        team: &'static str,
    },
    PinnedArchive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub base: Base,
    pub directory: &'static str,
    pub node: &'static str,
    pub npm_cli: &'static str,
    pub publisher: Publisher,
}

impl Target {
    pub fn new(platform: Platform, arch: &str) -> Result<Self> {
        Ok(Self {
            platform,
            arch: Arch::parse(arch).ok_or("Node.js 自动安装仅支持 x64 和 ARM64 处理器。")?,
        })
    }

    /// An emulated process may report x64 on ARM Windows. Keep the existing
    /// Node machine on replacement, and prefer the native CPU on a fresh install.
    /// Unknown machine for an existing installation falls back to process arch.
    pub fn windows(
        process_arch: &str,
        native_arch: Option<&str>,
        node_installed: bool,
        node_arch: Option<&str>,
    ) -> Result<Self> {
        let preferred = if node_installed {
            node_arch
        } else {
            native_arch
        };
        match preferred.and_then(Arch::parse) {
            Some(arch) => Ok(Self {
                platform: Platform::Windows,
                arch,
            }),
            None => Self::new(Platform::Windows, process_arch),
        }
    }

    pub fn architecture(self) -> &'static str {
        match self.arch {
            Arch::X64 => "x64",
            Arch::Arm64 => "arm64",
        }
    }

    pub fn action(self, local: Local<'_>, purpose: Purpose) -> Result<Action> {
        if local.detection_failed {
            return Err("Node.js 或 npm 检测失败，请重新检测后再试。");
        }
        let Some(version @ [major, minor, _]) = local.node_version.and_then(local_version) else {
            return Ok(Action::Install);
        };
        if major < 20 || !local.npm_usable {
            return Ok(Action::Install);
        }
        let system_certs = matches!((major, minor), (22, 19..) | (24, 6..) | (25.., _));
        if purpose == Purpose::UpdateForCertificates
            && self.platform != Platform::Mac
            && !system_certs
        {
            return Ok(Action::Install);
        }
        if purpose == Purpose::InstallTool
            && self.platform != Platform::Windows
            && local.using_managed_node
            && release_version(PINNED_VERSION).is_some_and(|pin| version < pin)
        {
            return Ok(Action::RefreshIfPossible);
        }
        Ok(Action::Keep)
    }

    pub fn layout(self) -> Layout {
        let (base, directory, publisher) = match self.platform {
            Platform::Windows => {
                return Layout {
                    base: Base::ProgramFiles,
                    directory: "nodejs",
                    node: "node.exe",
                    npm_cli: "node_modules/npm/bin/npm-cli.js",
                    publisher: Publisher::Authenticode {
                        common_names: ["OpenJS Foundation", "Node.js Foundation"],
                    },
                };
            }
            Platform::Mac => (
                Base::Home,
                "Library/Application Support/XingMangAI/Runtime/node",
                Publisher::DeveloperId { team: "HX7739G8FX" },
            ),
            Platform::Linux => (
                Base::LinuxDataHome,
                "XingMangAI/Runtime/node",
                Publisher::PinnedArchive,
            ),
        };
        Layout {
            base,
            directory,
            node: "bin/node",
            npm_cli: "lib/node_modules/npm/bin/npm-cli.js",
            publisher,
        }
    }

    /// Pass the observed direct connection order, not a forced preference.
    /// Skip if unavailable or disabled. Use the verified system winget only.
    pub fn winget(self, direct: Order) -> Option<&'static str> {
        (self.platform == Platform::Windows && direct == Order::OfficialFirst)
            .then_some("OpenJS.NodeJS.LTS")
    }

    /// Auto without a region result uses the mainland order. A source failure
    /// can try the second entry. Never retry cancellation, refused elevation
    /// or Windows Installer busy (1618) on another source.
    pub fn downloads(self, order: Order) -> [Download; 2] {
        let roots = if order == Order::OfficialFirst {
            [OFFICIAL, MIRROR]
        } else {
            [MIRROR, OFFICIAL]
        };
        roots.map(|root| Download { target: self, root })
    }
}

/// Validate the initial URL, every redirect *before* following it, and the
/// final response. Comparing original strings avoids normalization of "..",
/// credentials, backslashes, explicit ports, queries and encoded paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resource {
    url: String,
    pub max_bytes: usize,
}

impl Resource {
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn timeout(&self) -> Duration {
        Duration::from_secs(if self.max_bytes == PACKAGE_LIMIT {
            1800
        } else {
            30
        })
    }

    pub fn validate_url(&self, raw: &str, redirects: usize) -> Result<()> {
        let cdn = redirects > 0
            && self
                .url
                .strip_prefix(MIRROR)
                .is_some_and(|suffix| raw.strip_prefix(CDN) == Some(suffix));
        if redirects > 2 || (raw != self.url && !cdn) {
            return Err("Node.js 下载地址或重定向与预期资源不一致。");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Download {
    target: Target,
    root: &'static str,
}

impl Download {
    fn resource(self, suffix: &str, max_bytes: usize) -> Resource {
        Resource {
            url: format!("{}{suffix}", self.root),
            max_bytes,
        }
    }

    pub fn index(self) -> Option<Resource> {
        (self.target.platform == Platform::Windows)
            .then(|| self.resource("index.json", INDEX_LIMIT))
    }

    /// Windows selects the latest suitable LTS per source. Unix archives
    /// under no circumstances take the version or digest from the network.
    pub fn release(self, index: Option<&[u8]>) -> Result<Release> {
        let arch = self.target.architecture();
        let (version, file) = match (self.target.platform, index) {
            (Platform::Windows, Some(input)) => {
                let version = latest_lts(input, self.target.arch)?;
                let file = format!("node-{version}-{arch}.msi");
                (version, file)
            }
            (platform @ (Platform::Linux | Platform::Mac), None) => {
                let os = if platform == Platform::Mac {
                    "darwin"
                } else {
                    "linux"
                };
                (
                    PINNED_VERSION.into(),
                    format!("node-{PINNED_VERSION}-{os}-{arch}.tar.gz"),
                )
            }
            _ => return Err(BAD_INDEX),
        };
        Ok(Release {
            download: self,
            version,
            file,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    download: Download,
    version: String,
    file: String,
}

impl Release {
    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn filename(&self) -> &str {
        &self.file
    }

    /// After extraction the archive must contain just this top directory.
    pub fn archive_root(&self) -> Option<&str> {
        self.file.strip_suffix(".tar.gz")
    }

    pub fn checksums(&self) -> Option<Resource> {
        (self.download.target.platform == Platform::Windows).then(|| {
            self.download
                .resource(&format!("{}/SHASUMS256.txt", self.version), SUMS_LIMIT)
        })
    }

    pub fn package(&self, checksums: Option<&[u8]>) -> Result<Package> {
        let target = self.download.target;
        // Pinned from the signed upstream release list in the original
        // macos-node-runtime.ts and linux-node-runtime.ts at 79806382.
        let sha256 = match (target.platform, target.arch, checksums) {
            (Platform::Windows, _, Some(input)) => checksum(input, &self.file)?,
            (Platform::Mac, Arch::X64, None) => {
                "d132557e7ee2b85af08b0c8c34338e65c6430f2238d01f727728ef42dc83b035".into()
            }
            (Platform::Mac, Arch::Arm64, None) => {
                "89c682593d76cd44233fa53b1563264e7de9cbb189cad169135c5b4fadfbc0a7".into()
            }
            (Platform::Linux, Arch::X64, None) => {
                "eb6728e77c576a35162c122c45ccadf224d89ff00abc8dae46cc2897c6002d7c".into()
            }
            (Platform::Linux, Arch::Arm64, None) => {
                "33c37be234ba8bee041961047b19160f4d7d0f164e8e246f78bdd10feff148b3".into()
            }
            _ => return Err(BAD_SUM),
        };
        let request = self
            .download
            .resource(&format!("{}/{}", self.version, self.file), PACKAGE_LIMIT);
        Ok(Package { request, sha256 })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    request: Resource,
    sha256: String,
}

impl Package {
    pub fn request(&self) -> &Resource {
        &self.request
    }

    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Recheck a bounded buffer, or use verify_digest with a streaming hash.
    /// The declared size is the original full length, including resumed data.
    pub fn verify(&self, bytes: &[u8], declared: Option<u64>) -> Result<()> {
        if !(MIB..=PACKAGE_LIMIT).contains(&bytes.len()) {
            return Err(BAD_SIZE);
        }
        self.verify_digest(bytes.len() as u64, declared, &Sha256::digest(bytes))
    }

    pub fn verify_digest(&self, size: u64, declared: Option<u64>, digest: &[u8]) -> Result<()> {
        if !(MIB as u64..=PACKAGE_LIMIT as u64).contains(&size)
            || declared.is_some_and(|expected| expected != size)
        {
            return Err(BAD_SIZE);
        }
        if digest.len() != 32 || !same_hex(digest, &self.sha256) {
            return Err("Node.js 安装包 SHA-256 校验失败。");
        }
        Ok(())
    }
}

type Version = [u64; 3];

fn numbers(text: &str, canonical: bool) -> Option<Version> {
    let mut parts = text.split('.');
    let mut version = [0; 3];
    for out in &mut version {
        let part = parts.next()?;
        if part.is_empty()
            || part.len() > 16
            || (canonical && part.len() > 1 && part.starts_with('0'))
            || !part.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        *out = part.parse().ok()?;
        // Same upper bound as Number.isSafeInteger in the original index.
        if *out > 9_007_199_254_740_991 {
            return None;
        }
    }
    parts.next().is_none().then_some(version)
}

fn release_version(text: &str) -> Option<Version> {
    numbers(text.strip_prefix('v')?, true)
}

fn local_version(text: &str) -> Option<Version> {
    if text.len() > 64 * 1024 || text.contains('\0') {
        return None;
    }
    text.split_whitespace()
        .find_map(|part| numbers(part.strip_prefix('v').unwrap_or(part), false))
}

// The real index mixes lts:false with named LTS rows. Ignore malformed
// individual records (including duplicate fields) without trusting a URL,
// digest or filename in any of them. Keep only the best version seen so far.
#[derive(Deserialize)]
#[serde(untagged)]
enum Row {
    Release {
        version: String,
        lts: String,
        files: Vec<String>,
    },
    Skip(IgnoredAny),
}

struct Index(Arch);

impl<'de> Visitor<'de> for Index {
    type Value = String;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a bounded Node.js release index")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut rows: A) -> std::result::Result<String, A::Error> {
        let mut best: Option<(Version, String)> = None;
        let mut count = 0;
        while let Some(row) = rows.next_element::<Row>()? {
            count += 1;
            if count > 16_384 {
                return Err(A::Error::custom(BAD_INDEX));
            }
            let Row::Release {
                version,
                lts,
                files,
            } = row
            else {
                continue;
            };
            let Some(v) = release_version(&version) else {
                continue;
            };
            if v[0] < 20
                || lts.trim().is_empty()
                || lts.len() > 128
                || files.len() > 256
                || best.as_ref().is_some_and(|(seen, _)| *seen >= v)
            {
                continue;
            }
            // Windows ARM MSI ships alongside the ZIP but its own marker
            // can be absent. The checksum must still identify the MSI itself.
            if files.iter().any(|file| match self.0 {
                Arch::X64 => file == "win-x64-msi",
                Arch::Arm64 => matches!(file.as_str(), "win-arm64-msi" | "win-arm64-zip"),
            }) {
                best = Some((v, version));
            }
        }
        best.map(|(_, version)| version)
            .ok_or_else(|| A::Error::custom(BAD_INDEX))
    }
}

fn latest_lts(input: &[u8], arch: Arch) -> Result<String> {
    // Cap dense arrays/maps too. Counting delimiters in string literals
    // overestimates the allocation cost, which is safe for this fixed schema.
    if input.is_empty()
        || input.len() > INDEX_LIMIT
        || input
            .iter()
            .filter(|&&b| matches!(b, b',' | b'[' | b'{'))
            .count()
            > 262_144
    {
        return Err(BAD_INDEX);
    }
    let mut decoder = serde_json::Deserializer::from_slice(input);
    let version = decoder
        .deserialize_seq(Index(arch))
        .map_err(|_| BAD_INDEX)?;
    decoder.end().map_err(|_| BAD_INDEX)?;
    Ok(version)
}

// Only Release::package supplies the exact canonical basename. Never use a
// manifest entry as a path, or accept a checksum for an arbitrary suffix.
fn checksum(input: &[u8], filename: &str) -> Result<String> {
    if input.is_empty() || input.len() > SUMS_LIMIT {
        return Err(BAD_SUM);
    }
    let text = std::str::from_utf8(input).map_err(|_| BAD_SUM)?;
    let mut found: Option<&str> = None;
    for (i, line) in text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .enumerate()
    {
        if i >= 32_768 || line.len() > 1024 || line.contains('\0') {
            return Err(BAD_SUM);
        }
        let mut parts = line.split_ascii_whitespace();
        let (Some(hex), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if name.strip_prefix('*').unwrap_or(name) != filename {
            continue;
        }
        if hex.len() != 64
            || !hex.bytes().all(|b| b.is_ascii_hexdigit())
            || found.is_some_and(|prev| !prev.eq_ignore_ascii_case(hex))
        {
            return Err(BAD_SUM);
        }
        found = Some(hex);
    }
    found.map(str::to_ascii_lowercase).ok_or(BAD_SUM)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Platform::*;

    const INDEX: &[u8] = br#"[
        null, {"version":"v90.0.0","lts":false,"files":["win-x64-msi"]},
        {"version":"v22.9.1","lts":"Jod","files":["win-x64-msi"]},
        {"version":"v22.10.0","lts":"Jod","files":["win-x64-msi","win-arm64-msi"]},
        {"version":"v24.1.0","lts":"Krypton","files":["win-x64-zip","win-arm64-zip"]},
        {"version":"v99.0.0","lts":"Fake","files":["win-x64-msi",42]}
    ]"#;

    fn target(platform: Platform) -> Target {
        Target::new(platform, "x86_64").unwrap()
    }

    #[test]
    fn native_architecture_and_existing_windows_installation() {
        assert!(Target::new(Linux, "riscv64").is_err());
        assert!(Target::new(Mac, "x64/../").is_err());
        let windows =
            |installed, old| Target::windows("x86_64", Some("arm64"), installed, old).unwrap();
        assert_eq!(windows(false, None).architecture(), "arm64");
        assert_eq!(windows(true, Some("x64")).architecture(), "x64");
        assert_eq!(windows(true, Some("x86")).architecture(), "x64");
        assert_eq!(windows(true, None).layout().base, Base::ProgramFiles);
        assert_eq!(
            target(Mac).layout().directory,
            "Library/Application Support/XingMangAI/Runtime/node"
        );
        assert_eq!(target(Linux).layout().base, Base::LinuxDataHome);
    }

    #[test]
    fn reuse_only_working_node_and_npm_and_refresh_only_older_managed_archives() {
        use Action::*;
        use Purpose::*;
        let mut local = Local {
            node_version: Some("Node v20.0.0\r\n"),
            npm_usable: true,
            ..Local::default()
        };
        for platform in [Windows, Mac, Linux] {
            let t = target(platform);
            assert_eq!(t.action(local, InstallTool), Ok(Keep));
            for node_version in [
                None,
                Some("v19.99.99"),
                Some("v20.0.0-rc1"),
                Some("unknown"),
            ] {
                assert_eq!(
                    t.action(
                        Local {
                            node_version,
                            ..local
                        },
                        Prepare
                    ),
                    Ok(Install)
                );
            }
            assert_eq!(
                t.action(
                    Local {
                        npm_usable: false,
                        ..local
                    },
                    Prepare
                ),
                Ok(Install)
            );
            assert!(
                t.action(
                    Local {
                        detection_failed: true,
                        ..local
                    },
                    Prepare
                )
                .is_err()
            );
        }
        assert_eq!(
            target(Windows).action(local, UpdateForCertificates),
            Ok(Install)
        );
        assert_eq!(target(Mac).action(local, UpdateForCertificates), Ok(Keep));
        local.using_managed_node = true;
        for version in ["22.19.0", "24.6.0"] {
            local.node_version = Some(version);
            assert_eq!(target(Linux).action(local, UpdateForCertificates), Ok(Keep));
            assert_eq!(
                target(Mac).action(local, InstallTool),
                Ok(RefreshIfPossible)
            );
            assert_eq!(target(Windows).action(local, InstallTool), Ok(Keep));
        }
        for version in [PINNED_VERSION, "v25.0.0"] {
            local.node_version = Some(version);
            assert_eq!(target(Linux).action(local, InstallTool), Ok(Keep));
        }
    }

    #[test]
    fn winget_is_independent_of_download_route_and_redirects_preserve_identity() {
        let t = target(Windows);
        assert_eq!(t.winget(Order::OfficialFirst), Some("OpenJS.NodeJS.LTS"));
        assert!(target(Mac).winget(Order::OfficialFirst).is_none());
        for order in [Order::Auto, Order::MirrorFirst] {
            assert!(t.winget(order).is_none());
            let [mirror, official] = t.downloads(order);
            assert_eq!([official, mirror], t.downloads(Order::OfficialFirst));
            let index = mirror.index().unwrap();
            assert_eq!(index.url(), "https://npmmirror.com/mirrors/node/index.json");
            let cdn = "https://cdn.npmmirror.com/binaries/node/index.json";
            assert!(index.validate_url(cdn, 0).is_err());
            assert!(index.validate_url(cdn, 2).is_ok());
            assert!(index.validate_url(cdn, 3).is_err());
            let other = official.index().unwrap();
            assert!(other.validate_url(cdn, 1).is_err());
            assert!(index.validate_url(other.url(), 1).is_err());
            for bad in [
                "../index.json",
                "%2e/index.json",
                "other",
                "index.json?x",
                "index.json#x",
            ] {
                assert!(index.validate_url(&format!("{CDN}{bad}"), 1).is_err());
            }
        }
    }

    #[test]
    fn numeric_latest_lts_requires_an_exact_platform_marker() {
        let x64 = target(Windows).downloads(Order::Auto)[0];
        let arm = Target::new(Windows, "aarch64")
            .unwrap()
            .downloads(Order::Auto)[1];
        assert_eq!(
            x64.release(Some(INDEX)).unwrap().filename(),
            "node-v22.10.0-x64.msi"
        );
        let release = arm.release(Some(INDEX)).unwrap();
        assert_eq!(release.filename(), "node-v24.1.0-arm64.msi");
        assert_eq!(
            release.checksums().unwrap().url(),
            "https://nodejs.org/dist/v24.1.0/SHASUMS256.txt"
        );
        assert!(release.archive_root().is_none());
        assert!(release.package(None).is_err());
        for v in [
            "v20.0.0/..",
            "v022.0.0",
            "v9007199254740992.0.0",
            "v25.0.0-rc1",
            "22.0.0",
            "v19.0.0",
        ] {
            let doc = serde_json::json!([{"version":v, "lts":"Jod", "files":["win-x64-msi"]}]);
            assert!(x64.release(Some(doc.to_string().as_bytes())).is_err());
        }
        let duplicate = br#"[{"version":"v20.0.0","versi\u006fn":"v30.0.0","lts":"X","files":["win-x64-msi"]}]"#;
        assert!(x64.release(Some(duplicate)).is_err());
        assert!(x64.release(Some(&[INDEX, b"[]"].concat())).is_err());
        assert!(x64.release(Some(&vec![b' '; INDEX_LIMIT + 1])).is_err());
        assert!(x64.release(None).is_err());
    }

    #[test]
    fn sums_bind_the_exact_basename_and_the_complete_download() {
        let release = target(Windows).downloads(Order::Auto)[0]
            .release(Some(INDEX))
            .unwrap();
        let file = release.filename();
        let bytes = vec![0x7e; MIB];
        let digest = Sha256::digest(&bytes);
        let hash: String = digest.iter().map(|n| format!("{n:02x}")).collect();
        let sums = format!(
            "\u{feff}{hash}  {file}\r\n{} *{file}\n",
            hash.to_uppercase()
        );
        let package = release.package(Some(sums.as_bytes())).unwrap();
        assert_eq!(package.sha256(), hash);
        assert!(package.verify(&bytes, Some(MIB as u64)).is_ok());
        assert!(package.verify_digest(MIB as u64, Some(1), &digest).is_err());
        assert!(
            package
                .verify_digest((PACKAGE_LIMIT + 1) as u64, None, &digest)
                .is_err()
        );
        assert!(package.verify_digest(MIB as u64, None, &[0; 32]).is_err());
        assert!(package.verify(&bytes[..MIB - 1], None).is_err());
        for name in [
            format!("../{file}"),
            format!("..\\{file}"),
            format!("{file}.bak"),
        ] {
            assert!(
                release
                    .package(Some(format!("{hash}  {name}").as_bytes()))
                    .is_err()
            );
        }
        let conflict = format!("{sums}{}  {file}", "a".repeat(64));
        assert!(release.package(Some(conflict.as_bytes())).is_err());
        assert!(release.package(Some(&vec![0; SUMS_LIMIT + 1])).is_err());
    }

    #[test]
    fn unix_releases_are_pinned_across_both_sources_and_do_not_read_metadata() {
        for (platform, arch, suffix, prefix) in [
            (Mac, "x86_64", "darwin-x64", "d132557e"),
            (Mac, "aarch64", "darwin-arm64", "89c68259"),
            (Linux, "x86_64", "linux-x64", "eb6728e7"),
            (Linux, "aarch64", "linux-arm64", "33c37be2"),
        ] {
            for source in Target::new(platform, arch).unwrap().downloads(Order::Auto) {
                assert!(source.index().is_none());
                assert!(source.release(Some(INDEX)).is_err());
                let release = source.release(None).unwrap();
                assert_eq!(release.version(), "v24.22.1");
                assert_eq!(
                    release.archive_root().unwrap(),
                    format!("node-v24.22.1-{suffix}")
                );
                assert!(release.checksums().is_none());
                assert!(release.package(Some(b"")).is_err());
                let package = release.package(None).unwrap();
                assert!(
                    package
                        .request()
                        .url()
                        .ends_with(&format!("/v24.22.1/node-v24.22.1-{suffix}.tar.gz"))
                );
                assert!(package.sha256().starts_with(prefix));
                assert_eq!(package.sha256().len(), 64);
                assert!(package.sha256().bytes().all(|b| b.is_ascii_hexdigit()));
            }
        }
    }
}
