//! Desktop acquisition policy from 79806382. No network, command execution or
//! credentials. The host supplies the verified platform, download clock, trusted
//! App Installer path and native signature inspection results.
use crate::buckets::{self, Artifact, Index, ORIGIN};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::Url;
use serde::{Deserialize, de::IgnoredAny};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use xingmang_tool_planner::Tool;

const MIB: u64 = 1024 * 1024;
const MSIX_MAX: u64 = 1500 * MIB;
const MAC_MAX: u64 = 2048 * MIB;
const AGY_MAX: u64 = 1024 * MIB;
const BUCKET_LIMIT: usize = 256 * 1024;
const MSIX: &str = "application/vnd.ms-appx";
const ZIP: &str = "application/zip";
const PKG: &str = "application/vnd.apple.installer+xml";
const EXE: &str = "application/octet-stream";
const CODEX: &str = "https://persistent.oaistatic.com/codex-app-prod";
const STORE_ID: &str = "9PLM9XGG6VKS";
const CODEX_NAME: &str = "OpenAI.Codex";
const AGY_FEEDS: &str = "https://antigravity-hub-auto-updater-974169037036.us-central1.run.app";
const AGY_FILES: &str = "https://storage.googleapis.com/antigravity-public/antigravity-hub";
const CLAUDE_BUCKET: &str = "xingmang/offline/claude";
const AGY_BUCKET: &str = "xingmang/offline/antigravity-desktop";
const INVALID: &str = "桌面安装包清单与当前应用或系统不符。";
const REDIRECT: &str = "桌面安装包下载发生了不受信任的跳转。";
const MAC_VERSION: &str = "无法确认这台 Mac 的系统版本。";
type Result<T> = std::result::Result<T, &'static str>;

/// Bucket indexes and objects, including signed URLs, never follow redirects.
pub const BUCKET_MAX_REDIRECTS: u8 = 0;
pub const BUCKET_INDEX_TIMEOUT_SECS: u64 = 10;
pub const PACKAGE_IDLE_TIMEOUT_SECS: u64 = 45;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Product {
    Codex,
    Claude,
    Antigravity,
}
use Product::{Antigravity, Claude, Codex};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Os {
    Windows,
    Mac,
}
use Os::{Mac, Windows};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Target {
    product: Product,
    os: Os,
    chip: &'static str,
}

impl Target {
    /// On macOS pass the actual hardware architecture, including under Rosetta.
    pub fn new(tool: Tool, os: &str, arch: &str) -> Option<Self> {
        let product = match tool {
            Tool::CodexDesktop => Codex,
            Tool::ClaudeDesktop => Claude,
            Tool::AntigravityDesktop => Antigravity,
            _ => return None,
        };
        let os = match os {
            "windows" | "win32" => Windows,
            "macos" | "darwin" => Mac,
            _ => return None,
        };
        let chip = match arch {
            "x64" | "x86_64" => "x64",
            "arm64" | "aarch64" => "arm64",
            _ => return None,
        };
        Some(Self { product, os, chip })
    }

    pub fn architecture(self) -> &'static str {
        self.chip
    }

    fn family(self) -> &'static str {
        match self.os {
            Windows => "windows",
            Mac => "macos",
        }
    }

    pub fn winget(self) -> Option<Winget> {
        match (self.product, self.os) {
            (Codex, Windows) => Some(Winget::MicrosoftStore),
            (Claude, Windows) => Some(Winget::UserRepository),
            _ => None,
        }
    }

    /// This only plans routes. Call after the install-account gate. Recheck
    /// bucket authorization before each object request, including the retry.
    pub fn plan(self, bucket_allowed: bool, trusted_winget_available: bool) -> Plan {
        let winget = self.winget().filter(|_| trusted_winget_available);
        let next = if bucket_allowed {
            Source::Bucket
        } else {
            winget.map_or(Source::Official, Source::Winget)
        };
        Plan {
            target: self,
            winget,
            next: Some(next),
            deferred: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Winget {
    MicrosoftStore,
    UserRepository,
}

impl Winget {
    pub const TIMEOUT_SECS: u64 = 15 * 60;

    /// Pass these arguments directly to the system App Installer's verified
    /// winget.exe. Recheck the installed package even after a nonzero exit.
    pub fn argv(self) -> &'static [&'static str] {
        match self {
            Self::MicrosoftStore => &[
                "install",
                "--id",
                STORE_ID,
                "--exact",
                "--source",
                "msstore",
                "--silent",
                "--accept-package-agreements",
                "--accept-source-agreements",
                "--disable-interactivity",
            ],
            Self::UserRepository => &[
                "install",
                "--id",
                "Anthropic.Claude",
                "--exact",
                "--source",
                "winget",
                "--scope",
                "user",
                "--silent",
                "--accept-package-agreements",
                "--accept-source-agreements",
                "--disable-interactivity",
            ],
        }
    }

    /// For a Codex update, latest is the newer of the store manifest and
    /// bucket version, including a checked but stale index. Unknown: try Store.
    pub fn should_try(self, installed: Option<&str>, latest: Option<&str>) -> bool {
        let Some(installed) = installed else {
            return true;
        };
        self == Self::MicrosoftStore
            && !matches!(
                (windows_version(installed), latest.and_then(windows_version)),
                (Some(old), Some(new)) if old >= new
            )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    Bucket,
    Winget(Winget),
    Official,
    StaleBucket,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    /// Only for a valid index rejected solely because of its checkedAt.
    StaleIndex,
    Unavailable,
    NotNewer,
    InvalidSignature,
    InstallRejected,
    Cancelled,
    PermissionDenied,
    DiskFull,
    FirewallOff,
}

#[derive(Debug)]
pub struct Plan {
    target: Target,
    winget: Option<Winget>,
    next: Option<Source>,
    deferred: bool,
}

impl Plan {
    pub fn current(&self) -> Option<Source> {
        self.next
    }

    /// Call only after a failed attempt. Success terminates the operation.
    /// A retry rereads the index, and uses the new entry's version and hash.
    pub fn failed(&mut self, reason: Failure) -> Option<Source> {
        use Failure::*;
        use Source::*;
        let current = self.next.take()?;
        let t = self.target;
        if matches!(reason, Cancelled | PermissionDenied | DiskFull)
            || (reason == FirewallOff && t.product == Codex && t.os == Windows)
            || (reason == InstallRejected
                && !matches!(current, Winget(_))
                && !(current == Bucket && t.os == Windows && t.product != Antigravity))
        {
            return None;
        }
        self.next = match current {
            Bucket => {
                self.deferred = reason == StaleIndex && t.product != Claude;
                Some(self.winget.map_or(Official, Winget))
            }
            Winget(_) => Some(Official),
            Official
                if self.deferred
                    && !(t.product == Antigravity
                        && t.os == Windows
                        && reason == InvalidSignature) =>
            {
                Some(StaleBucket)
            }
            Official | StaleBucket => None,
        };
        self.next
    }
}

fn digits(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit())
}

fn lower_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn dotted(s: &str, widths: &[usize], canonical: bool) -> bool {
    let mut parts = s.split('.');
    widths.iter().all(|&width| {
        parts.next().is_some_and(|part| {
            digits(part, width) && (!canonical || part.len() == 1 || !part.starts_with('0'))
        })
    }) && parts.next().is_none()
}

fn windows_version(s: &str) -> Option<[u64; 4]> {
    let mut result = [0; 4];
    let mut parts = s.split('.');
    for n in &mut result {
        let part = parts.next()?;
        if !digits(part, 64 * 1024) {
            return None;
        }
        *n = part.parse().ok()?;
        if *n > 9_007_199_254_740_991 {
            return None;
        }
    }
    parts.next().is_none().then_some(result)
}

fn mac_version<const N: usize>(s: &str, width: usize) -> Option<[u32; N]> {
    let mut parts = [0; N];
    for (i, part) in s.trim().split('.').enumerate() {
        if !digits(part, width) {
            return None;
        }
        *parts.get_mut(i)? = part.parse().ok()?;
    }
    Some(parts)
}

fn system_version(version: &str) -> Option<[u32; 3]> {
    mac_version(version, 3)
}

impl Target {
    fn valid_bucket_version(self, version: &str) -> bool {
        match (self.product, self.os) {
            (Antigravity, _) => dotted(version, &[6; 3], true),
            (Codex, Mac) => dotted(version, &[4, 6, 9], false),
            (Claude, Mac) => dotted(version, &[4, 6, 6], false),
            (_, Windows) => dotted(version, &[5; 4], false),
        }
    }

    fn newer(self, version: &str, installed: &str) -> bool {
        match self.os {
            Windows => matches!((windows_version(version), windows_version(installed)),
                (Some(a), Some(b)) if a > b),
            Mac => matches!((mac_version::<4>(version, 9), mac_version::<4>(installed, 9)),
                (Some(a), Some(b)) if a > b),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BucketEntry {
    pub artifact: Artifact,
    pub stale: bool,
    target: Target,
}

impl BucketEntry {
    /// An old manifest may be used only at the end of the original plan.
    /// Replacements must advance the installed version. Windows Antigravity
    /// has no separate update comparison in the desktop installer.
    pub fn eligible(&self, plan: &Plan, installed: Option<&str>) -> bool {
        let t = self.target;
        if plan.target != t
            || !matches!(plan.current(), Some(Source::Bucket | Source::StaleBucket))
            || (self.stale && plan.current() != Some(Source::StaleBucket))
        {
            return false;
        }
        installed.is_none_or(|old| match (t.product, t.os) {
            (Antigravity, Windows) => true,
            (Claude, Windows) => false,
            _ => t.newer(&self.artifact.version, old),
        })
    }
}

struct Layout {
    prefix: &'static str,
    platform: String,
    architecture: &'static str,
    format: &'static str,
    mime: &'static str,
    verification: &'static str,
    max_bytes: u64,
}

impl Target {
    pub fn bucket_index(self) -> Index {
        let key = match self.product {
            Codex => "chatgpt/latest.json".to_owned(),
            Claude => format!("{CLAUDE_BUCKET}/latest.json"),
            Antigravity => format!("{AGY_BUCKET}/{}.json", self.family()),
        };
        Index {
            url: format!("{ORIGIN}/{key}"),
            max_bytes: BUCKET_LIMIT,
        }
    }

    fn layout(self) -> Layout {
        let (prefix, format, mime, verification, max_bytes) = match (self.product, self.os) {
            (Codex, Windows) => ("chatgpt", "msix", MSIX, "windows-authenticode", MSIX_MAX),
            (Codex, Mac) => ("chatgpt", "zip", ZIP, "official-https-sha256", MAC_MAX),
            (Claude, Windows) => (
                CLAUDE_BUCKET,
                "msix",
                MSIX,
                "windows-authenticode-msix-identity",
                MSIX_MAX,
            ),
            (Claude, Mac) => (
                CLAUDE_BUCKET,
                "pkg",
                PKG,
                "macos-installer-signature",
                MAC_MAX,
            ),
            (Antigravity, Windows) => (
                AGY_BUCKET,
                "exe",
                EXE,
                "windows-authenticode-google",
                AGY_MAX,
            ),
            (Antigravity, Mac) => (
                AGY_BUCKET,
                "zip",
                ZIP,
                "macos-developer-id-notarized",
                AGY_MAX,
            ),
        };
        let (platform, architecture) = if mime == PKG {
            ("macos-pkg-universal".to_owned(), "universal")
        } else {
            (format!("{}-{}", self.family(), self.chip), self.chip)
        };
        Layout {
            prefix,
            platform,
            architecture,
            format,
            mime,
            verification,
            max_bytes,
        }
    }

    fn bucket_name(self, version: &str) -> String {
        let chip = self.chip;
        match (self.product, self.os) {
            (Codex, Windows) => format!("ChatGPT-{chip}.msix"),
            (Codex, Mac) => format!("ChatGPT-darwin-{chip}-{version}.zip"),
            (Claude, Windows) => format!("Claude-{chip}.msix"),
            (Claude, Mac) => "Claude-universal.pkg".to_owned(),
            (Antigravity, Windows) => format!("Antigravity-{chip}.exe"),
            (Antigravity, Mac) => format!("Antigravity-darwin-{chip}.zip"),
        }
    }

    fn bucket_key(self, version: &str, sha256: &str) -> String {
        let spec = self.layout();
        let directory = if self.product == Codex && self.os == Windows {
            version.to_owned()
        } else {
            format!("sha256-{sha256}")
        };
        format!(
            "{}/{}/{directory}/{}",
            spec.prefix,
            spec.platform,
            self.bucket_name(version)
        )
    }
}

/// Parse the raw, unsigned object name before a URL parser can normalize it.
/// Index files, licenses, CLI artifacts and non-installable products are excluded.
fn key_target(key: &str) -> Option<Target> {
    if key.len() > 256 {
        return None;
    }
    let (product, tail) = if let Some(tail) = key.strip_prefix("chatgpt/") {
        (Codex, tail)
    } else if let Some(tail) = key.strip_prefix("xingmang/offline/claude/") {
        (Claude, tail)
    } else {
        (
            Antigravity,
            key.strip_prefix("xingmang/offline/antigravity-desktop/")?,
        )
    };
    let mut parts = tail.split('/');
    let (os, chip) = match parts.next()? {
        "windows-x64" => (Windows, "x64"),
        "windows-arm64" => (Windows, "arm64"),
        "macos-x64" if product != Claude => (Mac, "x64"),
        "macos-arm64" if product != Claude => (Mac, "arm64"),
        "macos-pkg-universal" if product == Claude => (Mac, "arm64"),
        _ => return None,
    };
    let t = Target { product, os, chip };
    let dir = parts.next()?;
    let name = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if product == Codex && os == Windows {
        return (t.valid_bucket_version(dir) && name == t.bucket_name(dir)).then_some(t);
    }
    if !lower_hex(dir.strip_prefix("sha256-")?, 64) {
        return None;
    }
    if product == Codex {
        let version = name
            .strip_prefix(&format!("ChatGPT-darwin-{chip}-"))?
            .strip_suffix(".zip")?;
        t.valid_bucket_version(version).then_some(t)
    } else {
        (name == t.bucket_name("")).then_some(t)
    }
}

pub fn valid_object_key(key: &str) -> bool {
    key_target(key).is_some()
}

pub fn object_key(artifact: &Artifact) -> Result<&str> {
    let key = artifact
        .url
        .strip_prefix(ORIGIN)
        .and_then(|s| s.strip_prefix('/'))
        .ok_or(INVALID)?;
    let t = key_target(key).ok_or(INVALID)?;
    let layout = t.layout();
    if !t.valid_bucket_version(&artifact.version)
        || !lower_hex(&artifact.sha256, 64)
        || key != t.bucket_key(&artifact.version, &artifact.sha256)
        || artifact.content_type != layout.mime
        || artifact.packaging != layout.format
        || !(10 * MIB..=layout.max_bytes).contains(&artifact.bytes)
        || artifact.sha512.is_some()
        || artifact.build.is_some()
    {
        return Err(INVALID);
    }
    Ok(key)
}

// Flatten accepts unrelated sync metadata, while named fields still reject
// duplicates and the object cannot be supplied as an array of positional fields.
type Extra = HashMap<String, IgnoredAny>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexIndex {
    schema_version: u8,
    product: String,
    windows: Option<WindowsBuild>,
    platforms: Platforms,
    #[serde(flatten)]
    _extra: Extra,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WindowsBuild {
    package_identity: String,
    build_version: String,
    #[serde(flatten)]
    _extra: Extra,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Platforms {
    windows_x64: Option<CodexEntry>,
    windows_arm64: Option<CodexEntry>,
    macos_x64: Option<CodexEntry>,
    macos_arm64: Option<CodexEntry>,
    #[serde(flatten)]
    _extra: Extra,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CodexEntry {
    platform: String,
    architecture: String,
    format: String,
    package_version: Option<String>,
    app_version: Option<String>,
    artifact: Object,
    #[serde(default)]
    checked_at: Value,
    #[serde(flatten)]
    _extra: Extra,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Object {
    key: String,
    url: String,
    bytes: u64,
    sha256: String,
    content_type: String,
    verification: String,
    #[serde(flatten)]
    _extra: Extra,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FilesIndex {
    schema_version: u8,
    product: String,
    files: Vec<BucketFile>,
    #[serde(default)]
    checked_at: Value,
    #[serde(flatten)]
    _extra: Extra,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BucketFile {
    platform_id: String,
    platform: String,
    architecture: String,
    format: String,
    kind: String,
    file_name: String,
    version: String,
    key: String,
    url: String,
    size: u64,
    sha256: String,
    #[serde(rename = "type")]
    mime: String,
    verification: String,
    #[serde(flatten)]
    _extra: Extra,
}

impl Target {
    fn read_codex(self, body: &[u8], spec: &Layout) -> Result<(String, Object, Value)> {
        let root: CodexIndex = serde_json::from_slice(body).map_err(|_| INVALID)?;
        if root.schema_version != 1 || root.product != "chatgpt" {
            return Err(INVALID);
        }
        let p = root.platforms;
        let entry = match spec.platform.as_str() {
            "windows-x64" => p.windows_x64,
            "windows-arm64" => p.windows_arm64,
            "macos-x64" => p.macos_x64,
            "macos-arm64" => p.macos_arm64,
            _ => None,
        }
        .ok_or(INVALID)?;
        if entry.platform != self.family()
            || entry.architecture != self.chip
            || entry.format != spec.format
        {
            return Err(INVALID);
        }
        let version = match self.os {
            Windows => {
                let info = root.windows.ok_or(INVALID)?;
                let version = entry.package_version.ok_or(INVALID)?;
                // Sync of the two architectures can complete at different times.
                if info.package_identity != CODEX_NAME
                    || !self.valid_bucket_version(&info.build_version)
                    || windows_version(&version).ok_or(INVALID)?
                        > windows_version(&info.build_version).ok_or(INVALID)?
                {
                    return Err(INVALID);
                }
                version
            }
            Mac => entry.app_version.ok_or(INVALID)?,
        };
        Ok((version, entry.artifact, entry.checked_at))
    }

    fn read_files(self, body: &[u8], spec: &Layout) -> Result<(String, Object, Value)> {
        let root: FilesIndex = serde_json::from_slice(body).map_err(|_| INVALID)?;
        let product = if self.product == Claude {
            "claude-desktop"
        } else {
            "antigravity-desktop"
        };
        if root.schema_version != 1 || root.product != product || root.files.len() > 16 {
            return Err(INVALID);
        }
        let mut matching = root
            .files
            .into_iter()
            .filter(|f| f.platform_id == spec.platform);
        let f = matching.next().ok_or(INVALID)?;
        let kind = if spec.mime == ZIP {
            "app-archive"
        } else {
            "installer"
        };
        if matching.next().is_some()
            || f.platform != self.family()
            || f.architecture != spec.architecture
            || f.kind != kind
            || f.format != spec.format
            || f.file_name != self.bucket_name(&f.version)
        {
            return Err(INVALID);
        }
        let file = Object {
            key: f.key,
            url: f.url,
            bytes: f.size,
            sha256: f.sha256,
            content_type: f.mime,
            verification: f.verification,
            _extra: Extra::new(),
        };
        Ok((f.version, file, root.checked_at))
    }

    /// Prefer the bucket response's Date (Unix seconds) over the local clock.
    /// Only fully validated objects can become candidates for a stale retry.
    pub fn parse_bucket(self, body: &[u8], now_unix: i64) -> Result<BucketEntry> {
        if body.len() > BUCKET_LIMIT {
            return Err(INVALID);
        }
        let layout = self.layout();
        let (version, file, checked) = match self.product {
            Codex => self.read_codex(body, &layout)?,
            Claude | Antigravity => self.read_files(body, &layout)?,
        };
        if !self.valid_bucket_version(&version)
            || !lower_hex(&file.sha256, 64)
            || file.key != self.bucket_key(&version, &file.sha256)
            || file.url != format!("{ORIGIN}/{}", file.key)
            || file.content_type != layout.mime
            || file.verification != layout.verification
            || !(10 * MIB..=layout.max_bytes).contains(&file.bytes)
        {
            return Err(INVALID);
        }
        let artifact = Artifact {
            version,
            url: file.url,
            bytes: file.bytes,
            sha256: file.sha256,
            sha512: None,
            content_type: layout.mime,
            packaging: layout.format,
            build: None,
        };
        Ok(BucketEntry {
            target: self,
            artifact,
            stale: self.product != Claude && buckets::stale(&checked, now_unix),
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Resource {
    Manifest,
    Package,
}

/// A single manual-redirect chain. Never pass credentials to these public
/// endpoints. Do not let the HTTP client follow a redirect automatically.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    target: Target,
    visited: Vec<Url>,
    redirects: u8,
    pub kind: Resource,
    pub max_bytes: u64,
    /// Time to headers. For package streams also enforce an idle timeout.
    pub timeout_secs: u64,
}

fn acceptable_release(path: &str) -> bool {
    path.strip_prefix("/releases/").is_some_and(|tail| {
        !tail.is_empty()
            && tail.bytes().all(|b| {
                b.is_ascii_alphanumeric()
                    || matches!(b, b'.' | b'_' | b'~' | b'%' | b'+' | b'-' | b'/')
            })
            && !tail.split('/').any(|part| matches!(part, "." | ".."))
    })
}

impl Request {
    fn new(
        target: Target,
        kind: Resource,
        url: String,
        max_bytes: u64,
        timeout_secs: u64,
    ) -> Result<Self> {
        let initial = Url::parse(&url).map_err(|_| INVALID)?;
        let redirects = match (target.product, target.os) {
            (Codex, Windows) => 2,
            (Claude, Windows) => 3,
            (Antigravity, Windows) => 0,
            (_, Mac) => 5,
        };
        let request = Self {
            target,
            visited: vec![initial],
            redirects,
            kind,
            max_bytes,
            timeout_secs,
        };
        if request.url() != url || !request.allows(request.url()) {
            return Err(INVALID);
        }
        Ok(request)
    }

    pub fn url(&self) -> &str {
        self.visited[self.visited.len() - 1].as_str()
    }

    pub fn remaining_redirects(&self) -> u8 {
        self.redirects
    }

    /// Test the resource allowlist separately from the loop and hop limits.
    pub fn allows(&self, value: &str) -> bool {
        if value.len() > 4096 || value.contains('\\') || value.chars().any(char::is_control) {
            return false;
        }
        let Ok(url) = Url::parse(value) else {
            return false;
        };
        if url.scheme() != "https"
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.as_str() != value
        {
            return false;
        }
        let host = url.host_str().unwrap_or_default();
        let path = url.path();
        let no_query = url.query().is_none();
        match (self.target.product, self.target.os) {
            (Codex | Antigravity, Windows) => url == self.visited[0],
            (Claude, Windows) => {
                no_query
                    && ((host == "claude.ai"
                        && matches!(
                            path,
                            "/api/desktop/win32/x64/msix/latest/redirect"
                                | "/api/desktop/win32/arm64/msix/latest/redirect"
                        ))
                        || (host == "downloads.claude.ai" && acceptable_release(path)))
            }
            (Codex, Mac) => {
                host == "persistent.oaistatic.com"
                    && path.starts_with("/codex-app-prod/")
                    && no_query
            }
            (Claude, Mac) => {
                (host == "api.anthropic.com"
                    && matches!(
                        path,
                        "/api/desktop/darwin/arm64/squirrel/update"
                            | "/api/desktop/darwin/x64/squirrel/update"
                    ))
                    || (host == "downloads.claude.ai"
                        && no_query
                        && [
                            "/releases/darwin/arm64/",
                            "/releases/darwin/x64/",
                            "/releases/darwin/universal/",
                        ]
                        .iter()
                        .any(|prefix| path.starts_with(prefix)))
            }
            (Antigravity, Mac) => {
                no_query
                    && ((Some(host) == AGY_FEEDS.strip_prefix("https://")
                        && matches!(
                            path,
                            "/manifest/latest-x64-mac.yml" | "/manifest/latest-arm64-mac.yml"
                        ))
                        || (host == "storage.googleapis.com"
                            && path.starts_with("/antigravity-public/antigravity-hub/")))
            }
        }
    }

    /// True means issue another request to url(). False leaves the final
    /// response status and size checks to the caller. Empty response URLs
    /// are allowed for transports that do not expose a manual hop's URL.
    pub fn response(
        &mut self,
        status: u16,
        reported_url: Option<&str>,
        location: Option<&str>,
    ) -> Result<bool> {
        if reported_url.is_some_and(|s| !s.is_empty() && s != self.url()) {
            return Err(REDIRECT);
        }
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            return Ok(false);
        }
        let location = location
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 4096
                    && !s.contains('\\')
                    && !s.chars().any(char::is_control)
            })
            .ok_or(REDIRECT)?;
        if self.redirects == 0 {
            return Err(REDIRECT);
        }
        let next = self
            .visited
            .last()
            .ok_or(REDIRECT)?
            .join(location)
            .map_err(|_| REDIRECT)?;
        if !self.allows(next.as_str()) || self.visited.contains(&next) {
            return Err(REDIRECT);
        }
        self.visited.push(next);
        self.redirects -= 1;
        Ok(true)
    }

    /// A ranged Claude MSIX request must stay on the previous landing file.
    pub fn pin_resume(&mut self) {
        self.redirects = 0;
    }
}

fn uuid_v4(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            14 => b == b'4',
            19 => matches!(b, b'8' | b'9' | b'a' | b'b'),
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Release {
    pub package: Request,
    pub version: String,
    pub build: Option<String>,
    pub bytes: Option<u64>,
    pub sha256: Option<String>,
    /// Antigravity's signed installer is also checked against this hash on
    /// Windows. The original Mac path relies on length, Developer ID and Gatekeeper.
    pub sha512: Option<String>,
    pub minimum_system_version: Option<String>,
}

impl Release {
    pub fn newer_than(&self, installed: &str) -> bool {
        self.package.target.newer(&self.version, installed)
    }
}

impl Target {
    fn feed_limit(self) -> usize {
        match (self.product, self.os) {
            (Antigravity, _) => 16 * 1024,
            (Codex, Windows) => 64 * 1024,
            (Claude, Windows) => 0,
            (_, Mac) => 512 * 1024,
        }
    }

    /// For Claude on Mac the caller provides a fresh random UUID v4 per
    /// request, never the machine ID. Windows Claude returns the MSIX entry
    /// directly. All other targets start with a manifest.
    pub fn official(self, macos: Option<&str>, device_id: Option<&str>) -> Result<Request> {
        let chip = self.chip;
        let (url, timeout) = match (self.product, self.os) {
            (Codex, Windows) => (format!("{CODEX}/windows-store-update.json"), 8),
            (Claude, Windows) => {
                return Request::new(
                    self,
                    Resource::Package,
                    format!("https://claude.ai/api/desktop/win32/{chip}/msix/latest/redirect"),
                    MSIX_MAX,
                    20,
                );
            }
            (Antigravity, _) => {
                let (os, timeout) = if self.os == Windows {
                    ("win", 15)
                } else {
                    ("mac", 30)
                };
                (
                    format!("{AGY_FEEDS}/manifest/latest-{chip}-{os}.yml"),
                    timeout,
                )
            }
            (Codex, Mac) => {
                let name = if chip == "x64" {
                    "appcast-x64.xml"
                } else {
                    "appcast.xml"
                };
                (format!("{CODEX}/{name}"), 30)
            }
            (Claude, Mac) => {
                let id = device_id.filter(|s| uuid_v4(s)).ok_or(INVALID)?;
                let os = macos
                    .map(str::trim)
                    .filter(|s| system_version(s).is_some())
                    .ok_or(MAC_VERSION)?;
                (
                    format!(
                        "https://api.anthropic.com/api/desktop/darwin/{chip}/squirrel/update?device_id={id}&os_version={os}"
                    ),
                    30,
                )
            }
        };
        Request::new(
            self,
            Resource::Manifest,
            url,
            self.feed_limit() as u64,
            timeout,
        )
    }

    pub fn parse_official(self, body: &[u8], macos: Option<&str>) -> Result<Release> {
        if body.is_empty() || body.len() > self.feed_limit() {
            return Err(INVALID);
        }
        match (self.product, self.os) {
            (Codex, Windows) => self.codex_windows(body),
            (Claude, Windows) => Err(INVALID),
            (Claude, Mac) => self.claude_mac(body),
            (Codex, Mac) => self.appcast(
                std::str::from_utf8(body).map_err(|_| INVALID)?,
                macos.and_then(system_version).ok_or(MAC_VERSION)?,
            ),
            (Antigravity, _) => self.google(std::str::from_utf8(body).map_err(|_| INVALID)?),
        }
    }

    fn release(self, version: String, url: String, bytes: Option<u64>) -> Result<Release> {
        let max = match (self.product, self.os) {
            (Antigravity, _) => AGY_MAX,
            (Claude, Mac) => 1536 * MIB,
            (Codex, Mac) => MAC_MAX,
            (_, Windows) => MSIX_MAX,
        };
        if bytes.is_some_and(|n| n == 0 || n > max) {
            return Err(INVALID);
        }
        Ok(Release {
            package: Request::new(
                self,
                Resource::Package,
                url,
                bytes.unwrap_or(max),
                if self.os == Windows { 20 } else { 45 },
            )?,
            version,
            build: None,
            bytes,
            sha256: None,
            sha512: None,
            minimum_system_version: None,
        })
    }

    fn codex_windows(self, body: &[u8]) -> Result<Release> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Manifest {
            schema_version: u8,
            store_product_id: String,
            package_identity: String,
            build_version: String,
            #[serde(flatten)]
            _extra: Extra,
        }
        let m: Manifest = serde_json::from_slice(body).map_err(|_| INVALID)?;
        if m.schema_version != 1
            || m.store_product_id != STORE_ID
            || m.package_identity != CODEX_NAME
            || windows_version(&m.build_version).is_none()
        {
            return Err(INVALID);
        }
        self.release(
            m.build_version,
            format!("{CODEX}/ChatGPT-{}.msix", self.chip),
            None,
        )
    }

    fn claude_mac(self, body: &[u8]) -> Result<Release> {
        #[derive(Deserialize)]
        struct Feed {
            #[serde(rename = "currentRelease")]
            current: String,
            releases: Vec<Entry>,
            #[serde(flatten)]
            _extra: Extra,
        }
        #[derive(Deserialize)]
        struct Entry {
            version: String,
            #[serde(rename = "updateTo")]
            update: Option<Update>,
            #[serde(flatten)]
            _extra: Extra,
        }
        #[derive(Deserialize)]
        struct Update {
            version: String,
            url: String,
            size: u64,
            sha256: String,
            #[serde(flatten)]
            _extra: Extra,
        }
        let feed: Feed = serde_json::from_slice(body).map_err(|_| INVALID)?;
        let version = feed.current;
        if !self.valid_bucket_version(&version) {
            return Err(INVALID);
        }
        let mut matches = feed.releases.into_iter().filter(|r| r.version == version);
        let update = matches.next().and_then(|r| r.update).ok_or(INVALID)?;
        if matches.next().is_some()
            || update.version != version
            || !lower_hex(&update.sha256, 64)
            || ![self.chip, "universal"].iter().any(|chip| {
                let prefix =
                    format!("https://downloads.claude.ai/releases/darwin/{chip}/{version}/Claude-");
                update
                    .url
                    .strip_prefix(&prefix)
                    .and_then(|s| s.strip_suffix(".zip"))
                    .is_some_and(|hash| lower_hex(hash, 40))
            })
        {
            return Err(INVALID);
        }
        let mut release = self.release(version, update.url, Some(update.size))?;
        release.sha256 = Some(update.sha256);
        Ok(release)
    }

    fn google(self, text: &str) -> Result<Release> {
        let (top, file) = google_fields(text).ok_or(INVALID)?;
        let version = *top.get("version").ok_or(INVALID)?;
        let url = *file.get("url").ok_or(INVALID)?;
        let size = *file.get("size").ok_or(INVALID)?;
        let digest = *file.get("sha512").ok_or(INVALID)?;
        if !self.valid_bucket_version(version)
            || !digits(size, 16)
            || size.starts_with('0')
            || digest.len() != 88
            || !digest.ends_with("==")
            || top.get("sha512").is_some_and(|s| *s != digest)
        {
            return Err(INVALID);
        }
        let bytes = size.parse::<u64>().map_err(|_| INVALID)?;
        let hash = STANDARD.decode(digest).map_err(|_| INVALID)?;
        if hash.len() != 64
            || STANDARD.encode(&hash) != digest
            || !(16 * MIB..=AGY_MAX).contains(&bytes)
        {
            return Err(INVALID);
        }
        let directory = match (self.os, self.chip) {
            (Windows, "x64") => "windows-x64",
            (Windows, _) => "windows-arm",
            (Mac, "x64") => "darwin-x64",
            (Mac, _) => "darwin-arm",
        };
        let filename = if self.os == Mac {
            "Antigravity.zip".to_owned()
        } else {
            self.bucket_name("")
        };
        let prefix = format!("{AGY_FILES}/{version}-");
        let suffix = format!("/{directory}/{filename}");
        let build = url
            .strip_prefix(&prefix)
            .and_then(|s| s.strip_suffix(&suffix))
            .ok_or(INVALID)?;
        if !digits(build, 25)
            || build.starts_with('0')
            || top.get("path").is_some_and(|s| *s != filename)
        {
            return Err(INVALID);
        }
        let mut release = self.release(version.to_owned(), url.to_owned(), Some(bytes))?;
        release.build = Some(build.to_owned());
        release.sha512 = Some(hash.iter().map(|b| format!("{b:02x}")).collect());
        Ok(release)
    }
}

// electron-updater's single-file shape. Quoted scalars are unwrapped once.
// A second item, repeated key, line continuation or nested collection fails.
type Fields<'a> = HashMap<&'a str, &'a str>;

fn google_fields(text: &str) -> Option<(Fields<'_>, Fields<'_>)> {
    let mut top = Fields::new();
    let mut file = Fields::new();
    let mut in_files = false;
    let mut item = false;
    for raw in text.strip_prefix('\u{feff}').unwrap_or(text).lines() {
        if raw.trim().is_empty() {
            continue;
        }
        let mut line = raw.trim_start_matches([' ', '\t']);
        let nested = raw != line;
        if nested {
            if !in_files {
                return None;
            }
            if let Some(rest) = line.strip_prefix('-') {
                if item || !rest.starts_with([' ', '\t']) {
                    return None;
                }
                item = true;
                line = rest.trim_start_matches([' ', '\t']);
            }
            if !item {
                return None;
            }
        }
        let (key, rest) = line.split_once(':')?;
        if !key.as_bytes().first()?.is_ascii_alphabetic()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric())
            || (!rest.is_empty() && !rest.starts_with([' ', '\t']))
        {
            return None;
        }
        let mut value = rest.trim_matches([' ', '\t']);
        if value.is_empty() != (!nested && key == "files") {
            return None;
        }
        if let Some(first @ ('"' | '\'')) = value.chars().next()
            && let Some(inner) = value
                .strip_prefix(first)
                .and_then(|s| s.strip_suffix(first))
        {
            value = inner;
        }
        let dest = if nested {
            &mut file
        } else {
            in_files = key == "files";
            &mut top
        };
        if dest.insert(key, value).is_some() {
            return None;
        }
    }
    item.then_some((top, file))
}

// Sparkle publishes full enclosures and delta packages together. Only inspect
// the small subset needed to reconstruct an exact full package URL. No XML
// entities, network access, recursion, or expansion of XML-controlled lengths.
fn without_blocks(input: &str, start: &str, end: &str) -> Option<String> {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some((before, after)) = rest.split_once(start) {
        out.push_str(before);
        out.push(' ');
        rest = after.split_once(end)?.1;
    }
    out.push_str(rest);
    Some(out)
}

fn single_element<'a>(item: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let (_, rest) = item.split_once(open)?;
    let (value, tail) = rest.split_once(close)?;
    (!tail.contains(open) && !value.contains('<')).then_some(value.trim())
}

fn attributes(mut s: &str) -> Option<Fields<'_>> {
    let mut attrs = Fields::new();
    loop {
        s = s.trim_start();
        if s.is_empty() || s == "/" {
            return Some(attrs);
        }
        let (key, after) = s.split_once("=\"")?;
        if key.is_empty()
            || !key
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b':' | b'-' | b'_'))
        {
            return None;
        }
        let (value, tail) = after.split_once('"')?;
        if value.contains('<')
            || (!tail.is_empty() && !tail.starts_with(char::is_whitespace) && tail != "/")
            || attrs.insert(key, value).is_some()
        {
            return None;
        }
        s = tail;
    }
}

impl Target {
    fn appcast(self, text: &str, system: [u32; 3]) -> Result<Release> {
        let lower = text.to_ascii_lowercase();
        if lower.contains("<!doctype") || lower.contains("<!entity") {
            return Err(INVALID);
        }
        let xml = without_blocks(text, "<!--", "-->").ok_or(INVALID)?;
        let xml = without_blocks(&xml, "<![CDATA[", "]]>").ok_or(INVALID)?;
        let xml = without_blocks(&xml, "<sparkle:deltas", "</sparkle:deltas>").ok_or(INVALID)?;
        let mut best: Option<(u32, Release)> = None;
        let mut too_old = false;
        for chunk in xml.split("<item").skip(1) {
            if !chunk.starts_with('>') && !chunk.starts_with(char::is_whitespace) {
                continue;
            }
            let Some((_, item)) = chunk.split_once('>') else {
                continue;
            };
            let Some((item, _)) = item.split_once("</item>") else {
                continue;
            };
            let Some(build) = single_element(item, "<sparkle:version>", "</sparkle:version>")
                .filter(|s| digits(s, 9))
                .and_then(|s| s.parse::<u32>().ok())
            else {
                continue;
            };
            let Some(version) = single_element(
                item,
                "<sparkle:shortVersionString>",
                "</sparkle:shortVersionString>",
            )
            .filter(|v| self.valid_bucket_version(v)) else {
                continue;
            };
            if best
                .as_ref()
                .is_some_and(|(previous, _)| *previous >= build)
            {
                continue;
            }
            let minimum = single_element(
                item,
                "<sparkle:minimumSystemVersion>",
                "</sparkle:minimumSystemVersion>",
            );
            if item.contains("<sparkle:minimumSystemVersion>")
                && minimum.and_then(system_version).is_none()
            {
                continue;
            }
            let url = format!("{CODEX}/{}", self.bucket_name(version));
            for tag in item.split("<enclosure").skip(1) {
                if !tag.starts_with(char::is_whitespace) {
                    continue;
                }
                let Some(attrs) = tag.split_once('>').and_then(|(s, _)| attributes(s)) else {
                    continue;
                };
                if attrs.contains_key("sparkle:deltaFrom")
                    || attrs.get("url").copied() != Some(url.as_str())
                {
                    continue;
                }
                let Some(bytes) = attrs
                    .get("length")
                    .filter(|s| digits(s, 16))
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|n| (1..=MAC_MAX).contains(n))
                else {
                    continue;
                };
                if minimum
                    .and_then(system_version)
                    .is_some_and(|required| system < required)
                {
                    too_old = true;
                    break;
                }
                let mut release = self.release(version.to_owned(), url.clone(), Some(bytes))?;
                release.minimum_system_version = minimum.map(str::to_owned);
                release.build = Some(build.to_string());
                best = Some((build, release));
                break;
            }
        }
        best.map(|(_, release)| release).ok_or(if too_old {
            "这台 Mac 的系统版本低于 Codex 桌面端要求，未下载安装包。"
        } else {
            INVALID
        })
    }
}

impl Request {
    /// First complete response only. A ranged continuation must be checked
    /// separately against the immutable file length and saved validator.
    pub fn package_length(
        &self,
        status: u16,
        content_type: &str,
        declared: Option<u64>,
    ) -> Result<u64> {
        if self.kind != Resource::Package || status != 200 {
            return Err(INVALID);
        }
        if self.target.os == Mac {
            // A Mac release pins the extracted stream length via the manifest.
            return Ok(self.max_bytes);
        }
        let bytes = declared.ok_or(INVALID)?;
        if self.target.product == Antigravity {
            return (bytes == self.max_bytes).then_some(bytes).ok_or(INVALID);
        }
        let mime = content_type.to_ascii_lowercase();
        if !(10 * MIB..=self.max_bytes).contains(&bytes)
            || mime.starts_with("text/")
            || ["json", "xml", "html"].iter().any(|bad| mime.contains(bad))
        {
            return Err(INVALID);
        }
        Ok(bytes)
    }
}

/// Native evidence is obtained independently by the host, never from an
/// update feed. An Appx signature entry alone does not establish trust. The
/// Windows deployment engine must enforce package signing during installation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Identity {
    CodexMsix {
        name: &'static str,
        publisher: &'static str,
    },
    ClaudeMsix {
        name: &'static str,
        publisher_id: &'static str,
        signer: &'static str,
    },
    /// Verify Authenticode, then rehash immediately before same-user /S.
    GoogleNsis {
        subject: [&'static str; 5],
        issuer: [&'static str; 2],
    },
    /// Require one plain bundle directory, a deep Developer ID verification
    /// for this bundle ID and team, and a passing Gatekeeper execute assessment.
    MacBundle {
        bundle: &'static str,
        identifier: &'static str,
        team: &'static str,
        /// Only for the Claude bucket PKG. Expand without executing scripts.
        bucket_installer_signer: Option<&'static str>,
    },
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Msix {
    pub name: String,
    pub arch: String,
    pub version: String,
    pub publisher: String,
    pub appx: bool,
    pub auth: bool,
    pub signer: String,
    pub subject: String,
    pub canonical: String,
}

impl Msix {
    pub fn evidence(&self) -> MsixEvidence<'_> {
        MsixEvidence {
            name: &self.name,
            architecture: &self.arch,
            version: &self.version,
            publisher: &self.publisher,
            has_appx_signature: self.appx,
            authenticode_valid: self.auth,
            signer_name: &self.signer,
            signer_subject: &self.subject,
            canonical_publisher: &self.canonical,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MsixMatch {
    Accepted,
    Invalid,
    /// Identity is valid, but the official package is older than the advertised build.
    Outdated {
        version: [u64; 4],
        floor: [u64; 4],
    },
}

#[derive(Debug)]
pub struct MsixEvidence<'a> {
    pub name: &'a str,
    pub architecture: &'a str,
    pub version: &'a str,
    pub publisher: &'a str,
    pub has_appx_signature: bool,
    pub authenticode_valid: bool,
    pub signer_name: &'a str,
    pub signer_subject: &'a str,
    pub canonical_publisher: &'a str,
}

pub fn publisher_id(name: &str) -> String {
    // Windows encodes the first eight SHA-256 bytes of the UTF-16LE publisher
    // in Crockford base32, padding the final group with a single zero bit.
    let mut hasher = Sha256::new();
    for c in name.encode_utf16() {
        hasher.update(c.to_le_bytes());
    }
    let digest = hasher.finalize();
    let value = digest[..8]
        .iter()
        .fold(0u128, |n, &b| (n << 8) | u128::from(b))
        << 1;
    let alphabet = b"0123456789abcdefghjkmnpqrstvwxyz";
    (0..13)
        .rev()
        .map(|i| alphabet[((value >> (i * 5)) & 31) as usize] as char)
        .collect()
}

impl Target {
    pub fn identity(self) -> Identity {
        match (self.product, self.os) {
            (Codex, Windows) => Identity::CodexMsix {
                name: CODEX_NAME,
                publisher: "CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B",
            },
            (Claude, Windows) => Identity::ClaudeMsix {
                name: "Claude",
                publisher_id: "pzs8sxrjxfjjc",
                signer: "Anthropic, PBC",
            },
            (Antigravity, Windows) => Identity::GoogleNsis {
                subject: [
                    "Google LLC",
                    "Google LLC",
                    "Mountain View",
                    "California",
                    "US",
                ],
                issuer: [
                    "DigiCert Trusted G4 Code Signing RSA4096 SHA384 2021 CA1",
                    "DigiCert, Inc.",
                ],
            },
            (Codex, Mac) => Identity::MacBundle {
                bundle: "ChatGPT.app",
                identifier: "com.openai.codex",
                team: "2DC432GLL2",
                bucket_installer_signer: None,
            },
            (Claude, Mac) => Identity::MacBundle {
                bundle: "Claude.app",
                identifier: "com.anthropic.claudefordesktop",
                team: "Q6L2SF6YDW",
                bucket_installer_signer: Some("Developer ID Installer: Anthropic PBC (Q6L2SF6YDW)"),
            },
            (Antigravity, Mac) => Identity::MacBundle {
                bundle: "Antigravity.app",
                identifier: "com.google.antigravity",
                team: "EQHXZ8M8AV",
                bucket_installer_signer: None,
            },
        }
    }

    /// Bind the package to the selected release. OpenAI's direct MSIX may
    /// advance between manifest and package reads. Bucket files never may.
    pub fn accepts_msix(
        self,
        source: Source,
        expected: Option<&str>,
        info: &MsixEvidence<'_>,
    ) -> bool {
        self.msix_match(source, expected, info) == MsixMatch::Accepted
    }

    pub fn msix_match(
        self,
        source: Source,
        expected: Option<&str>,
        info: &MsixEvidence<'_>,
    ) -> MsixMatch {
        use MsixMatch::*;
        if !info.has_appx_signature
            || info.publisher.is_empty()
            || info.publisher.len() > 4096
            || info.version.len() > 4096
            || matches!(source, Source::Winget(_))
            || (source != Source::Official && expected != Some(info.version))
        {
            return Invalid;
        }
        let Some(version) = windows_version(info.version) else {
            return Invalid;
        };
        let native = info.architecture.eq_ignore_ascii_case(self.chip);
        match self.identity() {
            Identity::CodexMsix { name, publisher } => {
                if info.name != name
                    || !info.publisher.trim().eq_ignore_ascii_case(publisher)
                    || !(native || info.architecture.eq_ignore_ascii_case("neutral"))
                {
                    return Invalid;
                }
                match expected.and_then(windows_version) {
                    Some(floor) if version >= floor => Accepted,
                    Some(floor) if source == Source::Official => Outdated { version, floor },
                    _ => Invalid,
                }
            }
            Identity::ClaudeMsix {
                name,
                publisher_id: family,
                signer,
            } => {
                if info.name == name
                    && native
                    && source != Source::StaleBucket
                    && self.valid_bucket_version(info.version)
                    && version.iter().all(|&v| v <= u64::from(u16::MAX))
                    && publisher_id(info.publisher) == family
                    && info.authenticode_valid
                    && info.signer_name == signer
                    && !info.canonical_publisher.is_empty()
                    && info.canonical_publisher.len() <= 4096
                    && info.signer_subject == info.canonical_publisher
                {
                    Accepted
                } else {
                    Invalid
                }
            }
            _ => Invalid,
        }
    }

    pub fn accepts_installer_chain(self, status: &str, chain: &[&str]) -> bool {
        let Identity::MacBundle {
            bucket_installer_signer: Some(signer),
            ..
        } = self.identity()
        else {
            return false;
        };
        matches!(
            status,
            "signed by a certificate trusted by macOS"
                | "signed by a developer certificate issued by Apple for distribution"
        ) && chain
            == [
                signer,
                "Developer ID Certification Authority",
                "Apple Root CA",
            ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_704_153_600; // 2024-01-02T00:00:00Z
    const OLD: &str = "2023-12-31T23:59:59.999Z";
    const UUID: &str = "12345678-1234-4321-9123-000000000123";

    fn target(tool: Tool, os: &str, arch: &str) -> Target {
        Target::new(tool, os, arch).unwrap()
    }

    #[test]
    fn separates_desktop_from_cli_and_uses_exact_winget_arguments() {
        for tool in [
            Tool::Codex,
            Tool::Claude,
            Tool::Grok,
            Tool::AntigravityCli,
            Tool::WorkBuddy,
        ] {
            assert!(Target::new(tool, "windows", "x64").is_none());
        }
        assert!(Target::new(Tool::CodexDesktop, "linux", "x64").is_none());
        assert!(Target::new(Tool::ClaudeDesktop, "windows", "ia32").is_none());
        let codex = target(Tool::CodexDesktop, "win32", "aarch64");
        let claude = target(Tool::ClaudeDesktop, "windows", "x86_64");
        assert_eq!(
            codex.winget().unwrap().argv(),
            [
                "install",
                "--id",
                "9PLM9XGG6VKS",
                "--exact",
                "--source",
                "msstore",
                "--silent",
                "--accept-package-agreements",
                "--accept-source-agreements",
                "--disable-interactivity"
            ]
        );
        assert_eq!(
            claude.winget().unwrap().argv(),
            [
                "install",
                "--id",
                "Anthropic.Claude",
                "--exact",
                "--source",
                "winget",
                "--scope",
                "user",
                "--silent",
                "--accept-package-agreements",
                "--accept-source-agreements",
                "--disable-interactivity"
            ]
        );
        assert!(
            codex
                .winget()
                .unwrap()
                .should_try(Some("1.0.9.0"), Some("1.0.10.0"))
        );
        assert!(
            !codex
                .winget()
                .unwrap()
                .should_try(Some("1.0.10.0"), Some("1.0.9.0"))
        );
        assert_eq!(claude.plan(false, false).current(), Some(Source::Official));
        assert_eq!(
            codex.plan(false, true).current(),
            Some(Source::Winget(Winget::MicrosoftStore))
        );
        assert_eq!(
            target(Tool::AntigravityDesktop, "windows", "x64").winget(),
            None
        );
    }

    #[test]
    fn retries_only_a_deferred_index_and_never_after_cancellation_or_install_rejection() {
        use Failure::*;
        for tool in [
            Tool::CodexDesktop,
            Tool::ClaudeDesktop,
            Tool::AntigravityDesktop,
        ] {
            for os in ["windows", "darwin"] {
                let t = target(tool, os, "arm64");
                for first in [Unavailable, StaleIndex] {
                    let mut plan = t.plan(true, true);
                    assert_eq!(plan.current(), Some(Source::Bucket));
                    let mut next = plan.failed(first);
                    if let Some(winget) = t.winget() {
                        assert_eq!(next, Some(Source::Winget(winget)));
                        next = plan.failed(Unavailable);
                    }
                    assert_eq!(next, Some(Source::Official));
                    let deferred = first == StaleIndex && tool != Tool::ClaudeDesktop;
                    assert_eq!(
                        plan.failed(Unavailable),
                        deferred.then_some(Source::StaleBucket)
                    );
                    assert_eq!(plan.failed(StaleIndex), None);
                }
                for stop in [Cancelled, DiskFull, InstallRejected] {
                    let mut plan = t.plan(true, false);
                    assert_eq!(plan.failed(StaleIndex), Some(Source::Official));
                    assert_eq!(plan.failed(stop), None);
                }
            }
        }
        let mut plan = target(Tool::AntigravityDesktop, "windows", "arm64").plan(true, false);
        assert_eq!(plan.failed(StaleIndex), Some(Source::Official));
        assert_eq!(plan.failed(InvalidSignature), None);
    }

    fn codex_bucket(t: Target) -> Value {
        let win = t.os == Windows;
        let platform = format!("{}-{}", t.family(), t.chip);
        let hash = "ab".repeat(32);
        let key = if win {
            format!("chatgpt/{platform}/26.1003.2.0/ChatGPT-{}.msix", t.chip)
        } else {
            format!(
                "chatgpt/{platform}/sha256-{hash}/ChatGPT-darwin-{}-26.1003.2.zip",
                t.chip
            )
        };
        json!({
            "schemaVersion":1,"product":"chatgpt","checkedAt":"2024-01-02T00:00:00Z",
            "windows":{"packageIdentity":"OpenAI.Codex","buildVersion":"26.1003.10.0"},
            "platforms":{ (platform): {
                "platform":t.family(),"architecture":t.chip,"checkedAt":OLD,
                "format":if win {"msix"} else {"zip"},
                "packageVersion":"26.1003.2.0","appVersion":"26.1003.2",
                "artifact":{"key":key,"url":format!("{ORIGIN}/{key}"),"sha256":hash,
                    "bytes":200*MIB,"contentType":if win {MSIX} else {ZIP},
                    "verification":if win {"windows-authenticode"} else {"official-https-sha256"}}
            }}
        })
    }

    fn parse(t: Target, value: &Value) -> Result<BucketEntry> {
        t.parse_bucket(&serde_json::to_vec(value).unwrap(), NOW)
    }

    #[test]
    fn codex_pins_per_chip_age_version_ceiling_and_verified_object() {
        for os in ["windows", "macos"] {
            for chip in ["x64", "arm64"] {
                let t = target(Tool::CodexDesktop, os, chip);
                assert_eq!(
                    t.bucket_index().url,
                    format!("{ORIGIN}/chatgpt/latest.json")
                );
                let mut root = codex_bucket(t);
                let entry = parse(t, &root).unwrap();
                assert!(entry.stale);
                let key = object_key(&entry.artifact).unwrap();
                assert!(valid_object_key(key));
                assert!(!valid_object_key(&format!("{key}?q-signature=fake")));
                assert!(!valid_object_key(&format!("{key}/extra")));
                let mut plan = t.plan(true, false);
                assert!(!entry.eligible(&plan, None));
                plan.failed(Failure::StaleIndex);
                plan.failed(Failure::Unavailable);
                assert!(entry.eligible(&plan, None));
                assert!(!entry.eligible(&plan, Some(&entry.artifact.version)));
                assert!(!entry.eligible(&plan, Some("unknown")));
                let platform = format!("{os}-{chip}");
                root["platforms"][&platform]["checkedAt"] = json!("2024-01-01T00:00:00Z");
                assert!(!parse(t, &root).unwrap().stale);
                if os == "windows" {
                    root["windows"]["buildVersion"] = json!("26.1003.1.0");
                    assert!(parse(t, &root).is_err());
                    root["windows"]["buildVersion"] = json!("26.1003.2.0");
                }
                root["platforms"][&platform]["artifact"]["url"] =
                    json!(format!("{ORIGIN}/{key}#x"));
                assert!(parse(t, &root).is_err());
                let mut altered = entry.artifact;
                altered.version.push('4');
                assert!(object_key(&altered).is_err());
            }
        }
    }

    #[test]
    fn files_indexes_check_metadata_object_names_and_age_by_product() {
        for tool in [Tool::ClaudeDesktop, Tool::AntigravityDesktop] {
            for os in ["windows", "macos"] {
                for chip in ["x64", "arm64"] {
                    let t = target(tool, os, chip);
                    let spec = t.layout();
                    let is_google = tool == Tool::AntigravityDesktop;
                    let version = if !is_google && os == "windows" {
                        "1.12.34.0"
                    } else {
                        "1.12.34"
                    };
                    let digest = "ce".repeat(32);
                    let key = t.bucket_key(version, &digest);
                    let file = json!({
                        "platformId":spec.platform,"architecture":spec.architecture,"platform":os,
                        "kind":if spec.mime == ZIP {"app-archive"} else {"installer"},
                        "format":spec.format,"fileName":t.bucket_name(version),"verification":spec.verification,
                        "version":version,"key":key,"url":format!("{ORIGIN}/{key}"),"size":16*MIB,
                        "type":spec.mime,"sha256":digest
                    });
                    let mut root = json!({"schemaVersion":1,"product":if is_google {"antigravity-desktop"} else {"claude-desktop"},
                        "checkedAt":OLD,"files":[file]});
                    let entry = parse(t, &root).unwrap();
                    assert_eq!(entry.stale, is_google);
                    assert_eq!(object_key(&entry.artifact).unwrap(), key);
                    if os == "macos" && !is_google {
                        assert_eq!(
                            key,
                            format!(
                                "xingmang/offline/claude/macos-pkg-universal/sha256-{digest}/Claude-universal.pkg"
                            )
                        );
                    }
                    root["files"] = json!([file, file]);
                    assert!(parse(t, &root).is_err());
                    root["files"] = json!([file]);
                    root["files"][0]["sha256"] = json!("00".repeat(32));
                    assert!(parse(t, &root).is_err());
                }
            }
        }
        for bad in [
            "chatgpt/latest.json",
            "chatgpt/windows-x64/1.2.3.4/ChatGPT-arm64.msix",
            "chatgpt/windows-x64/1.2.3.4/ChatGPT-License.xml",
            "xingmang/offline/antigravity-cli/windows.json",
            "chatgpt/windows-x64/../ChatGPT-x64.msix",
        ] {
            assert!(!valid_object_key(bad));
        }
    }

    #[test]
    fn codex_windows_pins_store_identity_and_never_changes_resource() {
        let t = target(Tool::CodexDesktop, "windows", "arm64");
        let mut request = t.official(None, None).unwrap();
        let url = format!("{CODEX}/windows-store-update.json");
        assert_eq!(request.url(), url);
        assert!(request.allows(&url));
        assert!(request.response(302, None, Some(&url)).is_err()); // loop
        assert!(
            request
                .response(307, None, Some("ChatGPT-arm64.msix"))
                .is_err()
        );
        let mut feed = json!({"schemaVersion":1,"storeProductId":"9PLM9XGG6VKS","packageIdentity":"OpenAI.Codex","buildVersion":"2.10.0.0"});
        let parse = |value: &Value| t.parse_official(&serde_json::to_vec(value).unwrap(), None);
        let release = parse(&feed).unwrap();
        assert_eq!(release.package.url(), format!("{CODEX}/ChatGPT-arm64.msix"));
        assert!(release.newer_than("2.9.0.0"));
        assert!(!release.package.allows(&format!("{CODEX}/ChatGPT-x64.msix")));
        feed["packageIdentity"] = json!("OpenAI.CodexBeta");
        assert!(parse(&feed).is_err());
        assert!(t.parse_official(&vec![b' '; 64 * 1024 + 1], None).is_err());
        let mut info = MsixEvidence {
            name: "OpenAI.Codex",
            architecture: "neutral",
            version: "2.10.0.1",
            publisher: "CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B",
            has_appx_signature: true,
            authenticode_valid: false,
            signer_name: "",
            signer_subject: "",
            canonical_publisher: "",
        };
        assert!(t.accepts_msix(Source::Official, Some(&release.version), &info));
        assert!(!t.accepts_msix(Source::Bucket, Some(&release.version), &info));
        info.version = "2.9.91.0";
        assert_eq!(
            t.msix_match(Source::Official, Some(&release.version), &info),
            MsixMatch::Outdated {
                version: [2, 9, 91, 0],
                floor: [2, 10, 0, 0]
            }
        );
        assert!(!t.accepts_msix(Source::Official, Some(&release.version), &info));
        assert_eq!(
            t.msix_match(Source::Bucket, Some(&release.version), &info),
            MsixMatch::Invalid
        );
        info.name = "OpenAI.CodexBeta";
        assert_eq!(
            t.msix_match(Source::Official, Some(&release.version), &info),
            MsixMatch::Invalid
        );
        info.name = "OpenAI.Codex";
        info.version = "2.10.0.1";
        info.has_appx_signature = false;
        assert!(!t.accepts_msix(Source::Official, Some(&release.version), &info));
    }

    #[test]
    fn claude_redirect_limits_response_binding_and_resume() {
        let t = target(Tool::ClaudeDesktop, "windows", "x64");
        let mut req = t.official(None, None).unwrap();
        assert_eq!(
            req.url(),
            "https://claude.ai/api/desktop/win32/x64/msix/latest/redirect"
        );
        assert_eq!(req.kind, Resource::Package);
        for bad in [
            "https://downloads.claude.ai.evil.test/releases/x",
            "https://user@downloads.claude.ai/releases/x",
            "https://downloads.claude.ai:444/releases/x",
            "http://downloads.claude.ai/releases/x",
            "https://downloads.claude.ai/foo",
            "https://downloads.claude.ai/releases/x?foo",
            "https://downloads.claude.ai/releases/x#foo",
        ] {
            assert!(!req.allows(bad));
        }
        let first = "https://downloads.claude.ai/releases/win32/x64/1.0.0/Claude-abc.msix";
        assert!(req.response(200, Some(first), None).is_err());
        assert!(req.response(302, None, Some(first)).unwrap());
        let mut resume = req.clone();
        resume.pin_resume();
        assert!(resume.response(302, None, Some("next.msix")).is_err());
        for name in ["next.msix", "last.msix"] {
            assert!(req.response(307, None, Some(name)).unwrap());
        }
        assert!(req.response(302, None, Some("extra.msix")).is_err());
        assert!(
            req.package_length(200, "text/html", Some(64 * MIB))
                .is_err()
        );
        assert_eq!(req.package_length(200, MSIX, Some(64 * MIB)), Ok(64 * MIB));
        assert_eq!(
            publisher_id(
                "CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US"
            ),
            "8wekyb3d8bbwe"
        );
    }

    #[test]
    fn claude_mac_pins_current_release_arch_and_universal_installer_chain() {
        let t = target(Tool::ClaudeDesktop, "macos", "arm64");
        let req = t.official(Some("15.1"), Some(UUID)).unwrap();
        assert_eq!(
            req.url(),
            format!(
                "https://api.anthropic.com/api/desktop/darwin/arm64/squirrel/update?device_id={UUID}&os_version=15.1"
            )
        );
        assert!(t.official(Some("15.1"), Some("bad&x=1")).is_err());
        let read = |chip: &str, duplicate: bool| {
            let url = format!(
                "https://downloads.claude.ai/releases/darwin/{chip}/2.1.3/Claude-{}.zip",
                "ab".repeat(20)
            );
            let r = json!({"version":"2.1.3","updateTo":{"version":"2.1.3","url":url,"size":22*MIB,"sha256":"ab".repeat(32)}});
            let entries = if duplicate { json!([r, r]) } else { json!([r]) };
            let feed = json!({"currentRelease":"2.1.3","releases":entries});
            t.parse_official(&serde_json::to_vec(&feed).unwrap(), Some("15.1"))
        };
        assert!(read("universal", false).is_ok());
        assert!(read("arm64", false).is_ok());
        assert!(read("x64", false).is_err());
        assert!(read("arm64", true).is_err());
        let chain = [
            "Developer ID Installer: Anthropic PBC (Q6L2SF6YDW)",
            "Developer ID Certification Authority",
            "Apple Root CA",
        ];
        assert!(t.accepts_installer_chain("signed by a certificate trusted by macOS", &chain));
        assert!(!t.accepts_installer_chain("not trusted", &chain));
    }

    #[test]
    fn appcast_picks_highest_compatible_full_package_and_rejects_ambiguous_entries() {
        let t = target(Tool::CodexDesktop, "macos", "arm64");
        let item = |build: u32, min: &str| {
            format!(
                r#"<item>
            <sparkle:version>{build}</sparkle:version>
            <sparkle:shortVersionString>26.12.{build}</sparkle:shortVersionString>
            <sparkle:minimumSystemVersion>{min}</sparkle:minimumSystemVersion>
            <sparkle:deltas><enclosure url="ignored" length="2"/></sparkle:deltas>
            <enclosure url="{CODEX}/ChatGPT-darwin-arm64-26.12.{build}.zip" length="98432324" type="application/octet-stream" />
        </item>"#
            )
        };
        let xml = format!(
            "<rss>{}{}{}<!--{}--></rss>",
            item(3, "15.0"),
            item(1, "13.0"),
            item(2, "13.1"),
            item(4, "12.0")
        );
        let chosen = t.parse_official(xml.as_bytes(), Some("13.1")).unwrap();
        assert_eq!(chosen.version, "26.12.2");
        assert_eq!(chosen.bytes, Some(98432324));
        assert!(matches!(
            t.identity(),
            Identity::MacBundle {
                bundle: "ChatGPT.app",
                identifier: "com.openai.codex",
                ..
            }
        ));
        assert!(t.parse_official(xml.as_bytes(), Some("11.2")).is_err());
        for bad in [
            format!("<!DOCTYPE rss>{xml}"),
            xml.replace("arm64", "x64"),
            xml.replace("<item>", "<item><sparkle:version>5</sparkle:version>"),
            xml.replace("length=", "sparkle:deltaFrom=\"1\" length="),
        ] {
            assert!(t.parse_official(bad.as_bytes(), Some("15.1")).is_err());
        }
    }

    #[test]
    fn google_feed_is_one_file_bound_to_the_hub_build_chip_and_canonical_hash() {
        for (os, chip, dir, name, feed) in [
            (
                "windows",
                "arm64",
                "windows-arm",
                "Antigravity-arm64.exe",
                "latest-arm64-win.yml",
            ),
            (
                "windows",
                "x64",
                "windows-x64",
                "Antigravity-x64.exe",
                "latest-x64-win.yml",
            ),
            (
                "macos",
                "arm64",
                "darwin-arm",
                "Antigravity.zip",
                "latest-arm64-mac.yml",
            ),
            (
                "macos",
                "x64",
                "darwin-x64",
                "Antigravity.zip",
                "latest-x64-mac.yml",
            ),
        ] {
            let t = target(Tool::AntigravityDesktop, os, chip);
            let mut req = t.official(None, None).unwrap();
            assert_eq!(req.url(), format!("{AGY_FEEDS}/manifest/{feed}"));
            let url = format!("{AGY_FILES}/2.34.0-123456/{dir}/{name}");
            let hash = STANDARD.encode([42u8; 64]);
            let body = format!(
                "version: '2.34.0'\nfiles:\n  - url: {url}\n    sha512: {hash}\n    size: 160000000\npath: {name}\nsha512: {hash}\n"
            );
            let release = t.parse_official(body.as_bytes(), None).unwrap();
            assert_eq!(release.sha512, Some("2a".repeat(64)));
            assert_eq!(release.package.url(), url);
            assert_eq!(
                req.remaining_redirects(),
                if os == "windows" { 0 } else { 5 }
            );
            assert!(
                req.response(302, None, Some("https://example.test/foo"))
                    .is_err()
            );
            for bad in [
                body.replace("antigravity-hub", "antigravity-cli"),
                body.replace("-123456", "-0123456"),
                body.replace("160000000", "1000"),
                body.replace(&hash, "aGVsbG8="),
                format!("{body}version: 2.34.0\n"),
                body.replace("    size:", "  - size:"),
                body.replace("path:", "path: extra\npath:"),
            ] {
                assert!(t.parse_official(bad.as_bytes(), None).is_err());
            }
        }
    }
}
