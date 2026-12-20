//! Pure selection from the two CLI bucket indexes. The caller still checks
//! download length, digests and publisher before accepting any executable.
use jiff::Timestamp;
use serde::{Deserialize, de::IgnoredAny};
use std::collections::{HashMap, HashSet};
use xingmang_tool_planner::Tool;

pub(super) const ORIGIN: &str =
    "https://xingmang-downloads-1342302199.cos.ap-shanghai.myqcloud.com";
const GROK: &str = "xingmang/offline/grok";
const AGY: &str = "xingmang/offline/antigravity-cli";
const GOOGLE: &str = "https://storage.googleapis.com/antigravity-public/antigravity-cli";
const MIB: u64 = 1024 * 1024;
const INVALID: &str = "下载清单与所需的命令行安装包不符。";
const STALE: &str = "下载清单已超过 24 小时未核对。";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Index {
    pub url: String,
    pub max_bytes: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Artifact {
    pub version: String,
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
    pub sha512: Option<String>,
    pub content_type: &'static str,
    pub packaging: &'static str,
    pub build: Option<String>,
}

enum Source {
    Grok(&'static str),
    Agy(&'static str, &'static str),
}

struct Layout {
    family: &'static str,
    chip: &'static str,
    source: Source,
}

fn layout(tool: Tool, os: &str, arch: &str) -> Option<Layout> {
    let family = match os {
        "windows" | "win32" => "windows",
        "macos" | "darwin" => "macos",
        _ => return None,
    };
    let chip = match arch {
        "x86_64" | "x64" => "x64",
        "aarch64" | "arm64" => "arm64",
        _ => return None,
    };
    let source = match (tool, family, chip) {
        (Tool::Grok, "windows", "x64") => Source::Grok("windows-x86_64"),
        (Tool::Grok, "windows", "arm64") => Source::Grok("windows-aarch64"),
        (Tool::AntigravityCli, "windows", "x64") => {
            Source::Agy("windows_amd64", "windows-x64/cli_windows_x64.exe")
        }
        (Tool::AntigravityCli, "windows", "arm64") => {
            Source::Agy("windows_arm64", "windows-arm/cli_windows_arm64.exe")
        }
        (Tool::AntigravityCli, "macos", "x64") => {
            Source::Agy("darwin_amd64", "darwin-x64/cli_mac_x64.tar.gz")
        }
        (Tool::AntigravityCli, "macos", "arm64") => {
            Source::Agy("darwin_arm64", "darwin-arm/cli_mac_arm64.tar.gz")
        }
        _ => return None,
    };
    Some(Layout {
        family,
        chip,
        source,
    })
}

impl Layout {
    fn index(&self) -> Index {
        match self.source {
            Source::Grok(_) => Index {
                url: format!("{ORIGIN}/{GROK}/latest.json"),
                max_bytes: 256 * 1024,
            },
            Source::Agy(..) => Index {
                url: format!("{ORIGIN}/{AGY}/{}.json", self.family),
                max_bytes: 128 * 1024,
            },
        }
    }
}

pub fn index(tool: Tool, os: &str, arch: &str) -> Option<Index> {
    Some(layout(tool, os, arch)?.index())
}

// Typed deserialization rejects repeated security-sensitive keys. Flatten
// ignores sync metadata (e.g. cosEtag) while requiring objects, not tuples.
type Metadata = HashMap<String, IgnoredAny>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u8,
    product: String,
    family: Option<String>,
    stable: Option<Stable>,
    #[serde(default)]
    checked_at: serde_json::Value,
    releases: Vec<Release>,
    #[serde(flatten)]
    _metadata: Metadata,
}

#[derive(Deserialize)]
struct Stable {
    version: String,
    #[serde(flatten)]
    _metadata: Metadata,
}

#[derive(Deserialize)]
struct Release {
    version: String,
    build: Option<String>,
    files: Vec<File>,
    #[serde(flatten)]
    _metadata: Metadata,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    platform_id: String,
    platform: String,
    architecture: String,
    key: String,
    url: String,
    bytes: u64,
    sha256: String,
    sha512: Option<String>,
    content_type: String,
    verification: String,
    manifest: Option<String>,
    source_url: Option<String>,
    #[serde(flatten)]
    _metadata: Metadata,
}

fn digits(s: &str, limit: usize) -> bool {
    !s.is_empty() && s.len() <= limit && s.bytes().all(|b| b.is_ascii_digit())
}

fn digest(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// Compare digit counts first to support xAI's long stable components without
// a machine-integer limit. A named Grok version has at most six digits per part.
fn numbers(version: &str, limit: usize, canonical: bool) -> Option<[(usize, &str); 3]> {
    let mut parts = version.split('.');
    let mut result = [(0, ""); 3];
    for item in &mut result {
        let s = parts.next()?;
        if !digits(s, limit) || (canonical && s.len() > 1 && s.starts_with('0')) {
            return None;
        }
        let normalized = s.trim_start_matches('0');
        *item = (normalized.len(), normalized);
    }
    parts.next().is_none().then_some(result)
}

fn grok_version<'a>(root: &'a Manifest, wanted: Option<&'a str>) -> Result<&'a str> {
    let stable = root.stable.as_ref().ok_or(INVALID)?.version.trim();
    if stable.len() > 80 {
        return Err(INVALID);
    }
    let (core, suffix) = stable
        .split_once('-')
        .map_or((stable, None), |(v, tag)| (v, Some(tag)));
    if let Some(tag) = suffix
        && (tag.len() > 63
            || !tag
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            || !tag
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')))
    {
        return Err(INVALID);
    }
    let ceiling = numbers(core, 80, false).ok_or(INVALID)?;
    let Some(wanted) = wanted else {
        return Ok(stable);
    };
    let named = numbers(wanted, 6, false).ok_or("指定的 Grok 版本号无效。")?;
    if named > ceiling || (named == ceiling && suffix.is_some()) {
        return Err(INVALID);
    }
    Ok(wanted)
}

// Earlier indexes have no usable checkedAt. Only the sync job's exact UTC
// format participates in the age test, never generatedAt or a local offset.
pub(super) fn stale(value: &serde_json::Value, now_unix: i64) -> bool {
    let Some(s) = value.as_str() else {
        return false;
    };
    let b = s.as_bytes();
    if !matches!(b.len(), 20 | 22..=24)
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[17] > b'5'
        || !s.ends_with('Z')
        || (b.len() > 20 && b[19] != b'.')
        || b.iter().enumerate().any(|(i, byte)| {
            !matches!(i, 4 | 7 | 10 | 13 | 16 | 19) && i + 1 != b.len() && !byte.is_ascii_digit()
        })
    {
        return false;
    }
    s.parse::<Timestamp>().is_ok_and(|checked| {
        i128::from(now_unix) * 1000 - i128::from(checked.as_millisecond()) > 86_400_000
    })
}

/// Pass the bucket's HTTP Date in Unix seconds, using the local clock only
/// when that header is unavailable. A failure permits the official fallback.
pub fn parse(
    tool: Tool,
    os: &str,
    arch: &str,
    body: &[u8],
    requested: Option<&str>,
    now_unix: i64,
) -> Result<Artifact> {
    let layout = layout(tool, os, arch).ok_or(INVALID)?;
    if body.len() > layout.index().max_bytes {
        return Err(INVALID);
    }
    let root: Manifest = serde_json::from_slice(body).map_err(|_| INVALID)?;
    let wanted = requested
        .map(str::trim)
        .filter(|s| !matches!(*s, "" | "latest"));
    let (product, max_releases) = match layout.source {
        Source::Grok(_) => ("grok-cli", 32),
        Source::Agy(..) => ("antigravity-cli", 16),
    };
    if root.schema_version != 1 || root.product != product || root.releases.len() > max_releases {
        return Err(INVALID);
    }
    let mut versions = HashSet::new();
    for release in &root.releases {
        let mut platforms = HashSet::new();
        if !versions.insert(&release.version)
            || release
                .files
                .iter()
                .any(|file| !platforms.insert(&file.platform_id))
        {
            return Err(INVALID);
        }
    }
    let release = match layout.source {
        Source::Grok(_) => {
            let version = grok_version(&root, wanted)?;
            root.releases
                .iter()
                .find(|r| r.version == version)
                .ok_or(INVALID)?
        }
        Source::Agy(..) => {
            // The sync writes newest first. Never hide a broken first entry
            // by choosing a previous version from this index.
            let first = root.releases.first().ok_or(INVALID)?;
            if root.family.as_deref() != Some(layout.family)
                || numbers(&first.version, 6, true).is_none()
                || wanted.is_some_and(|v| v != first.version)
            {
                return Err(INVALID);
            }
            first
        }
    };
    let artifact = validate(&layout, release)?;
    if (tool != Tool::Grok || wanted.is_none()) && stale(&root.checked_at, now_unix) {
        return Err(STALE);
    }
    Ok(artifact)
}

fn validate(layout: &Layout, release: &Release) -> Result<Artifact> {
    let platform_id = format!("{}-{}", layout.family, layout.chip);
    let file = release
        .files
        .iter()
        .find(|f| f.platform_id == platform_id)
        .ok_or(INVALID)?;
    let windows = layout.family == "windows";
    let (extension, content_type, packaging) = if windows {
        ("exe", "application/octet-stream", "executable")
    } else {
        ("tar.gz", "application/gzip", "tar.gz")
    };
    if file.platform != layout.family
        || file.architecture != layout.chip
        || file.content_type != content_type
        || !(MIB..=512 * MIB).contains(&file.bytes)
        || !digest(&file.sha256, 64)
    {
        return Err(INVALID);
    }
    let version = &release.version;
    let (prefix, name, verification, build, sha512) = match layout.source {
        Source::Grok(artifact) => (
            GROK,
            format!("grok-{version}-{artifact}.exe"),
            "windows-authenticode-xai",
            None,
            None,
        ),
        Source::Agy(manifest, path) => {
            let build = release.build.as_deref().ok_or(INVALID)?;
            let hash = file.sha512.as_deref().ok_or(INVALID)?;
            if !digits(build, 25)
                || build.starts_with('0')
                || !digest(hash, 128)
                || file.manifest.as_deref() != Some(manifest)
            {
                return Err(INVALID);
            }
            let source = format!("{GOOGLE}/{version}-{build}/{path}");
            if file.source_url.as_deref() != Some(source.as_str()) {
                return Err(INVALID);
            }
            let verification = if windows {
                "windows-authenticode-google"
            } else {
                "macos-developer-id-google"
            };
            (
                AGY,
                format!("agy-{version}-{platform_id}.{extension}"),
                verification,
                Some(build.to_owned()),
                Some(hash.to_owned()),
            )
        }
    };
    let key = format!("{prefix}/{platform_id}/sha256-{}/{name}", file.sha256);
    let url = format!("{ORIGIN}/{key}");
    if file.key != key || file.url != url || file.verification != verification {
        return Err(INVALID);
    }
    Ok(Artifact {
        version: version.clone(),
        url,
        bytes: file.bytes,
        sha256: file.sha256.clone(),
        sha512,
        content_type,
        packaging,
        build,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const NOW: i64 = 1_704_153_600; // 2024-01-02T00:00:00Z
    const BUILD: &str = "5514532022517760";

    fn grok_release(version: &str) -> Value {
        let files = [("x64", "x86_64"), ("arm64", "aarch64")].map(|(chip, artifact)| {
            let hash = "ab".repeat(32);
            let key = format!(
                "xingmang/offline/grok/windows-{chip}/sha256-{hash}/grok-{version}-windows-{artifact}.exe"
            );
            json!({
                "platformId":format!("windows-{chip}"), "platform":"windows", "architecture":chip,
                "key":key, "url":format!("{ORIGIN}/{key}"), "bytes":160 * MIB, "sha256":hash,
                "contentType":"application/octet-stream", "verification":"windows-authenticode-xai",
                "sourceUrl":format!("https://x.ai/cli/grok-{version}-windows-{artifact}.exe"),
                "cosEtag":"unused"
            })
        });
        json!({"version":version,"files":files})
    }

    fn grok() -> Value {
        json!({
            "schemaVersion":1, "product":"grok-cli", "generatedAt":"2023-01-01T00:00:00Z",
            "stable":{"version":"1.0.52","url":"https://x.ai/cli/stable"},
            "releases":[grok_release("1.0.46"),grok_release("1.0.52")]
        })
    }

    fn agy(family: &str) -> Value {
        let windows = family == "windows";
        let (platform, file, extension, mime, verification) = if windows {
            (
                "windows",
                "windows",
                "exe",
                "application/octet-stream",
                "windows-authenticode-google",
            )
        } else {
            (
                "darwin",
                "mac",
                "tar.gz",
                "application/gzip",
                "macos-developer-id-google",
            )
        };
        let releases = ["1.5.15", "1.5.14"].map(|version| {
            let files = [("x64", "amd64", "x64"), ("arm64", "arm64", "arm")].map(
                |(chip, manifest, directory)| {
                    let hash = "ab".repeat(32);
                    let id = format!("{family}-{chip}");
                    let key = format!(
                        "xingmang/offline/antigravity-cli/{id}/sha256-{hash}/agy-{version}-{id}.{extension}"
                    );
                    json!({
                        "platformId":id,"platform":family,"architecture":chip,"key":key,
                        "manifest":format!("{platform}_{manifest}"),"url":format!("{ORIGIN}/{key}"),
                        "bytes":235 * MIB,"sha256":hash,"sha512":"ef".repeat(64),
                        "contentType":mime,"verification":verification,"cosEtag":"unused",
                        "sourceUrl":format!("https://storage.googleapis.com/antigravity-public/antigravity-cli/{version}-{BUILD}/{platform}-{directory}/cli_{file}_{chip}.{extension}")
                    })
                }
            );
            json!({"version":version,"build":BUILD,"files":files})
        });
        json!({"schemaVersion":1,"product":"antigravity-cli","family":family,"releases":releases})
    }

    fn read(tool: Tool, root: &Value, requested: Option<&str>) -> Result<Artifact> {
        parse(
            tool,
            "windows",
            "x64",
            &serde_json::to_vec(root).unwrap(),
            requested,
            NOW,
        )
    }

    #[test]
    fn pins_supported_families_and_architectures() {
        assert_eq!(
            ORIGIN,
            "https://xingmang-downloads-1342302199.cos.ap-shanghai.myqcloud.com"
        );
        let windows = index(Tool::Grok, "windows", "x86_64").unwrap();
        assert_eq!(
            windows.url,
            format!("{ORIGIN}/xingmang/offline/grok/latest.json")
        );
        assert_eq!(windows.max_bytes, 256 * 1024);
        for (tool, os, arch) in [
            (Tool::Grok, "macos", "x64"),
            (Tool::Grok, "windows", "ia32"),
            (Tool::AntigravityCli, "linux", "arm64"),
            (Tool::AntigravityDesktop, "windows", "x64"),
        ] {
            assert!(index(tool, os, arch).is_none());
        }
        for (os, packaging) in [("windows", "executable"), ("macos", "tar.gz")] {
            for (arch, chip) in [("x86_64", "x64"), ("aarch64", "arm64")] {
                let meta = index(Tool::AntigravityCli, os, arch).unwrap();
                assert_eq!(meta.max_bytes, 128 * 1024);
                assert_eq!(
                    meta.url,
                    format!("{ORIGIN}/xingmang/offline/antigravity-cli/{os}.json")
                );
                let body = serde_json::to_vec(&agy(os)).unwrap();
                let artifact = parse(Tool::AntigravityCli, os, arch, &body, None, NOW).unwrap();
                assert_eq!(artifact.version, "1.5.15");
                assert_eq!(artifact.build.as_deref(), Some(BUILD));
                assert_eq!(artifact.packaging, packaging);
                assert!(artifact.url.contains(&format!("/{os}-{chip}/")));
                assert_eq!(artifact.sha512, Some("ef".repeat(64)));
                assert_eq!(artifact.sha256, "ab".repeat(32));
                assert_eq!(artifact.bytes, 235 * MIB);
            }
        }
    }

    #[test]
    fn grok_finds_stable_by_version_and_never_substitutes_a_requested_release() {
        let mut root = grok();
        let latest = read(Tool::Grok, &root, Some(" latest ")).unwrap();
        assert_eq!(latest.version, "1.0.52");
        assert_eq!(latest.content_type, "application/octet-stream");
        assert!(latest.url.ends_with("/grok-1.0.52-windows-x86_64.exe"));
        assert!(latest.sha512.is_none());
        let pinned = parse(
            Tool::Grok,
            "win32",
            "arm64",
            &serde_json::to_vec(&root).unwrap(),
            Some(" 1.0.46 "),
            NOW,
        )
        .unwrap();
        assert!(pinned.url.ends_with("/grok-1.0.46-windows-aarch64.exe"));
        root["releases"][0] = grok_release("1.0.100");
        for version in [
            "1.0.100",
            "1.0.40",
            "1.0.52-pre",
            "1.0.52 && calc",
            "1.0.1000000",
        ] {
            assert!(read(Tool::Grok, &root, Some(version)).is_err());
        }
        root["stable"]["version"] = json!("1.0.52-rc.1");
        root["releases"][0] = grok_release("1.0.52-rc.1");
        assert_eq!(
            read(Tool::Grok, &root, None).unwrap().version,
            "1.0.52-rc.1"
        );
        assert!(read(Tool::Grok, &root, Some("1.0.52")).is_err());
    }

    #[test]
    fn only_named_grok_releases_ignore_a_stale_check() {
        for (tool, mut root) in [(Tool::Grok, grok()), (Tool::AntigravityCli, agy("windows"))] {
            for stamp in [
                "2024-01-01T00:00:00Z",
                "2024-01-01T00:00:00.000Z",
                "2024-01-02T00:00:05Z",
                "2023-01-01T10:00:00+08:00",
                "2023-01-01T10:00:00.0000Z",
                "2023-13-40T99:00:00Z",
                "2023-01-01",
            ] {
                root["checkedAt"] = json!(stamp);
                assert!(read(tool, &root, None).is_ok(), "{stamp}");
            }
            for stamp in ["2023-12-31T23:59:59.999Z", "2023-12-31T23:59:59Z"] {
                root["checkedAt"] = json!(stamp);
                assert_eq!(read(tool, &root, Some(" latest ")), Err(STALE));
                assert_eq!(read(tool, &root, None), Err(STALE));
            }
            if tool == Tool::Grok {
                assert!(read(tool, &root, Some("1.0.46")).is_ok());
            } else {
                assert!(read(tool, &root, Some("1.5.15")).is_err());
            }
        }
    }

    #[test]
    fn invalid_or_missing_newest_agy_file_never_selects_an_old_build() {
        let tool = Tool::AntigravityCli;
        let root = agy("windows");
        assert!(read(tool, &root, Some("1.5.14")).is_err());
        assert!(read(tool, &agy("macos"), None).is_err());
        for (field, bad) in [
            ("version", "1.05.15"),
            ("version", "1.5.15-rc"),
            ("build", "../5514"),
            ("build", "0"),
            ("build", "0123"),
            ("build", "10000000000000000000000000"),
        ] {
            let mut invalid = root.clone();
            invalid["releases"][0][field] = json!(bad);
            assert!(read(tool, &invalid, None).is_err());
        }
        let mut invalid = root;
        invalid["releases"][0]["files"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        assert!(read(tool, &invalid, None).is_err());
    }

    #[test]
    fn rejects_changed_file_metadata_even_with_an_otherwise_valid_index() {
        for (tool, root, idx) in [
            (Tool::Grok, grok(), 1),
            (Tool::AntigravityCli, agy("windows"), 0),
        ] {
            for (key, bad) in [
                ("architecture", json!("arm64")),
                ("platform", json!("macos")),
                ("key", json!("elsewhere")),
                ("url", json!("https://example.org/other")),
                ("contentType", json!("text/html")),
                ("verification", json!("none")),
                ("sha256", json!("AB".repeat(32))),
                ("sha256", json!("ab".repeat(31))),
                ("sha256", json!("cd".repeat(32))),
                ("bytes", json!(MIB - 1)),
                ("bytes", json!(512 * MIB + 1)),
                ("bytes", json!(1234567.5)),
                ("bytes", json!("1234567")),
            ] {
                let mut invalid = root.clone();
                invalid["releases"][idx]["files"][0][key] = bad;
                assert!(read(tool, &invalid, None).is_err(), "{key}");
            }
            for bytes in [MIB, 512 * MIB] {
                let mut valid = root.clone();
                valid["releases"][idx]["files"][0]["bytes"] = json!(bytes);
                assert!(read(tool, &valid, None).is_ok());
            }
        }
        for (key, bad) in [
            ("manifest", json!("windows_arm64")),
            ("sha512", json!("EF".repeat(64))),
            ("sha512", json!("ab".repeat(32))),
            ("sha512", Value::Null),
            (
                "sourceUrl",
                json!(
                    "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.15-1234/windows-x64/cli_windows_x64.exe"
                ),
            ),
        ] {
            let mut invalid = agy("windows");
            invalid["releases"][0]["files"][0][key] = bad;
            assert!(read(Tool::AntigravityCli, &invalid, None).is_err(), "{key}");
        }
    }

    #[test]
    fn rejects_ambiguous_json_or_entries_and_caps_index_bytes_and_release_count() {
        for (tool, root, count) in [
            (Tool::Grok, grok(), 32),
            (Tool::AntigravityCli, agy("windows"), 16),
        ] {
            let check = |body: &[u8]| parse(tool, "windows", "x64", body, None, NOW);
            let mut body = serde_json::to_vec(&root).unwrap();
            let cap = index(tool, "windows", "x64").unwrap().max_bytes;
            body.resize(cap, b' ');
            assert!(check(&body).is_ok());
            body.push(b' ');
            assert!(check(&body).is_err());
            for text in ["", "{", "[]", "null"] {
                assert!(check(text.as_bytes()).is_err());
            }
            let repeated = root.to_string().replacen(
                r#""schemaVersion":1"#,
                r#""schemaVersion":2,"schemaVersion":1"#,
                1,
            );
            assert!(check(repeated.as_bytes()).is_err());
            let mut releases = root.clone();
            releases["releases"][0] = root["releases"][1].clone();
            assert!(read(tool, &releases, None).is_err());
            let mut files = root.clone();
            for entry in files["releases"].as_array_mut().unwrap() {
                entry["files"][1] = entry["files"][0].clone();
            }
            assert!(read(tool, &files, None).is_err());
            let mut excessive = root.clone();
            for i in 2..=count {
                let mut entry = root["releases"][1].clone();
                entry["version"] = json!(format!("0.0.{i}"));
                excessive["releases"].as_array_mut().unwrap().push(entry);
            }
            assert!(read(tool, &excessive, None).is_err());
        }
    }
}
