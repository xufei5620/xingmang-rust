//! The transport must obtain both release documents and the reference lock
//! independently from registry.npmjs.org. No mirror data may supply a reference.
use crate::{Result, Spec, Tool};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::de::{DeserializeSeed, Deserializer, Error as _, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::fmt;
use xingmang_install_core::ExactVersion;

const MAX_METADATA: usize = 256 * 1024;
const MAX_LOCK: usize = 16 * 1024 * 1024;
const OFFICIAL: &str = "https://registry.npmjs.org";
const MIRROR: &str = "https://registry.npmmirror.com";
const BAD_JSON: &str = "安装清单无效、字段重复或超过限制。";
const BAD_RELEASE: &str = "官方安装清单中的包名、版本、下载地址或 SHA-512 有误。";
const BAD_PLATFORM: &str = "官方安装清单中的平台包与当前工具、版本或系统不匹配。";
const BAD_LOCK: &str = "依赖锁文件中缺少有效的包记录、精确版本或 SHA-512。";
const BAD_DIRECT: &str = "依赖锁文件中的目标工具与官方安装清单不一致。";
const DIFFERENT: &str = "下载源的完整依赖图、版本或 SHA-512 与官方源不一致。";

/// The archive target and the npm selectors must describe the same platform.
/// Grok on Windows is a standalone executable, never an npm distribution.
fn native_parent(spec: &Spec) -> Result<&'static str> {
    let main = match spec.tool {
        Tool::Claude => "@anthropic-ai/claude-code",
        Tool::Codex => "@openai/codex",
        Tool::Grok if spec.os != "win32" => "@xai-official/grok",
        _ => return Err(BAD_PLATFORM),
    };
    let target = match (spec.os, spec.cpu, spec.tool) {
        ("win32", "x64", _) => "x86_64-pc-windows-msvc",
        ("darwin", "x64", _) => "x86_64-apple-darwin",
        ("darwin", "arm64", _) => "aarch64-apple-darwin",
        ("linux", "x64", Tool::Codex) => "x86_64-unknown-linux-musl",
        ("linux", "arm64", Tool::Codex) => "aarch64-unknown-linux-musl",
        ("linux", "x64", _) => "x86_64-unknown-linux-gnu",
        ("linux", "arm64", _) => "aarch64-unknown-linux-gnu",
        _ => return Err(BAD_PLATFORM),
    };
    if spec.target != target {
        return Err(BAD_PLATFORM);
    }
    Ok(main)
}

// Grok's parent lists multiple platforms. Claude and Codex leave these fields
// out. If a list is present, require a positive allowlist including this host.
fn parent_allows(field: Option<&Value>, expected: &str, allowed: &[&str]) -> bool {
    field.is_none_or(|field| {
        field.as_array().is_some_and(|items| {
            items.iter().any(|item| item == expected)
                && items
                    .iter()
                    .all(|item| item.as_str().is_some_and(|s| allowed.contains(&s)))
        })
    })
}

fn single_value(field: &Value, expected: &str) -> bool {
    field
        .as_array()
        .is_some_and(|items| items.as_slice() == [expected])
}

/// Claude and Grok use separately named packages. Codex's npm dependency is
/// an alias for the parent package with a platform-specific release suffix.
pub(super) fn verify_native(spec: &Spec, parent: &[u8], native: &[u8]) -> Result<()> {
    let main = native_parent(spec)?;
    let dependency = format!("{main}-{}-{}", spec.os, spec.cpu);
    let selector = if spec.tool == Tool::Codex {
        let version = format!("{}-{}-{}", spec.version, spec.os, spec.cpu);
        if spec.package != main || spec.package_version != version {
            return Err(BAD_PLATFORM);
        }
        format!("npm:{main}@{version}")
    } else {
        if spec.package != dependency || spec.package_version != spec.version {
            return Err(BAD_PLATFORM);
        }
        spec.version.clone()
    };

    let parent = release(parent, main, &spec.version)?;
    if parent["dist"]["integrity"] != spec.parent_integrity().ok_or(BAD_RELEASE)? {
        return Err(BAD_RELEASE);
    }
    if parent["optionalDependencies"][dependency.as_str()] != selector
        || parent["dependencies"].get(dependency.as_str()).is_some()
        || !parent_allows(parent.get("os"), spec.os, &["darwin", "linux", "win32"])
        || !parent_allows(parent.get("cpu"), spec.cpu, &["arm64", "x64"])
        || parent.get("libc").is_some()
    {
        return Err(BAD_PLATFORM);
    }

    let native = release(native, &spec.package, &spec.package_version)?;
    // Only Claude's pinned GNU release declares libc in registry metadata.
    // Codex (musl) and Grok (GNU) pin their ABI through the target and SRI.
    let libc_matches = if spec.os == "linux" && spec.tool == Tool::Claude {
        single_value(&native["libc"], "glibc")
    } else {
        native.get("libc").is_none()
    };
    if !single_value(&native["os"], spec.os)
        || !single_value(&native["cpu"], spec.cpu)
        || !libc_matches
        || native["dist"]["integrity"] != spec.integrity
        || native["dist"]["tarball"] != spec.url
    {
        return Err(BAD_PLATFORM);
    }
    Ok(())
}

pub(super) fn release(input: &[u8], name: &str, version: &str) -> Result<Value> {
    let document = parse(input, MAX_METADATA)?;
    if !package_name(name)
        || ExactVersion::parse(version).is_none()
        || document["name"] != name
        || document["version"] != version
        || !sha512(&document["dist"]["integrity"])
        || document["dist"]["tarball"] != tarball(OFFICIAL, name, version)
    {
        return Err(BAD_RELEASE);
    }
    Ok(document)
}

fn sha512(value: &Value) -> bool {
    value
        .as_str()
        .and_then(|s| s.strip_prefix("sha512-"))
        .is_some_and(|s| s.len() == 88 && STANDARD.decode(s).is_ok_and(|bytes| bytes.len() == 64))
}

fn package_name(name: &str) -> bool {
    fn part(s: &str) -> bool {
        !s.is_empty()
            && !s.starts_with('.')
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
    }
    name.len() <= 214
        && match name.strip_prefix('@') {
            Some(scoped) => scoped
                .split_once('/')
                .is_some_and(|(scope, base)| part(scope) && part(base)),
            None => part(name),
        }
}

// Exact string equality also excludes redirects encoded into query parameters,
// credentials, non-default ports, dot segments and URL parser normalization.
fn tarball(registry: &str, name: &str, version: &str) -> String {
    let base = name.rsplit_once('/').map_or(name, |(_, base)| base);
    format!("{registry}/{name}/-/{base}-{version}.tgz")
}

/// Check a managed npm resolution before fetching packages. The caller supplies
/// the exact requested package, the official version document, an independent
/// official lock, and a candidate lock generated in a separate empty directory.
/// Passing this check never replaces checking the downloaded bytes against SRI.
pub fn verify_package_locks(
    package: &str,
    version: &str,
    official_metadata: &[u8],
    official_lock: &[u8],
    candidate_lock: &[u8],
) -> Result<()> {
    let reference = release(official_metadata, package, version)?;
    let canonical = |bytes, allow_mirror| {
        checked_lock(
            bytes,
            package,
            version,
            &reference["dist"]["integrity"],
            allow_mirror,
        )
    };
    let official = canonical(official_lock, false)?;
    let candidate = canonical(candidate_lock, true)?;
    if official != candidate {
        return Err(DIFFERENT);
    }
    Ok(())
}

fn checked_lock(
    input: &[u8],
    package: &str,
    version: &str,
    integrity: &Value,
    allow_mirror: bool,
) -> Result<Value> {
    let mut lock = parse(input, MAX_LOCK)?;
    let packages = lock
        .get_mut("packages")
        .and_then(Value::as_object_mut)
        .ok_or(BAD_LOCK)?;
    let root = packages.get("").ok_or(BAD_LOCK)?;
    let direct = packages
        .get(&format!("node_modules/{package}"))
        .ok_or(BAD_DIRECT)?;
    if root["dependencies"][package] != version
        || direct["version"] != version
        || &direct["integrity"] != integrity
        || direct.get("name").is_some_and(|name| name != package)
    {
        return Err(BAD_DIRECT);
    }
    for (location, entry) in packages {
        if location.is_empty() {
            continue;
        }
        let mut path = location
            .strip_prefix("node_modules/")
            .ok_or(BAD_LOCK)?
            .rsplit("/node_modules/");
        let installed_as = path.next().ok_or(BAD_LOCK)?;
        if !package_name(installed_as) || !path.all(package_name) {
            return Err(BAD_LOCK);
        }
        let record = entry.as_object_mut().ok_or(BAD_LOCK)?;
        // Ignore only the package's download location, never a dependency whose
        // actual package name happens to be "resolved".
        let resolved = record.remove("resolved");
        let name = match record.get("name") {
            Some(name) => name
                .as_str()
                .filter(|name| package_name(name))
                .ok_or(BAD_LOCK)?,
            None => installed_as,
        };
        let version = record
            .get("version")
            .and_then(Value::as_str)
            .ok_or(BAD_LOCK)?;
        if ExactVersion::parse(version).is_none()
            || !record.get("integrity").is_some_and(sha512)
            || record.contains_key("link")
        {
            return Err(BAD_LOCK);
        }
        if let Some(url) = resolved
            && url != tarball(OFFICIAL, name, version)
            && !(allow_mirror && url == tarball(MIRROR, name, version))
        {
            return Err(BAD_LOCK);
        }
    }
    Ok(lock)
}

// serde_json::Value normally keeps the last duplicate key. Reject duplicates
// at every depth, including escaped spellings, before comparing either graph.
// Count nodes as well as bytes to bound allocations for dense arrays/objects.
fn parse(input: &[u8], limit: usize) -> Result<Value> {
    if input.is_empty() || input.len() > limit {
        return Err(BAD_JSON);
    }
    let mut reader = serde_json::Deserializer::from_slice(input);
    let mut budget = 262_144;
    let document = Json {
        budget: &mut budget,
        depth: 0,
    }
    .deserialize(&mut reader)
    .map_err(|_| BAD_JSON)?;
    reader.end().map_err(|_| BAD_JSON)?;
    if !document.is_object() {
        return Err(BAD_JSON);
    }
    Ok(document)
}

struct Json<'a> {
    budget: &'a mut usize,
    depth: u8,
}

impl<'de> DeserializeSeed<'de> for Json<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(mut self, d: D) -> std::result::Result<Value, D::Error> {
        if self.depth >= 32 || *self.budget == 0 {
            return Err(D::Error::custom(BAD_JSON));
        }
        self.depth += 1;
        *self.budget -= 1;
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Json<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a bounded npm JSON document")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(A::Error::custom(BAD_JSON));
            }
            let value = map.next_value_seed(Json {
                budget: self.budget,
                depth: self.depth,
            })?;
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Value, A::Error> {
        let mut list = Vec::new();
        while let Some(value) = seq.next_element_seed(Json {
            budget: self.budget,
            depth: self.depth,
        })? {
            list.push(value);
        }
        Ok(Value::Array(list))
    }

    fn visit_str<E>(self, s: &str) -> std::result::Result<Value, E> {
        Ok(Value::from(s))
    }

    fn visit_bool<E>(self, b: bool) -> std::result::Result<Value, E> {
        Ok(Value::Bool(b))
    }

    fn visit_unit<E>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_u64<E>(self, n: u64) -> std::result::Result<Value, E> {
        Ok(Value::from(n))
    }

    fn visit_i64<E>(self, n: i64) -> std::result::Result<Value, E> {
        Ok(Value::from(n))
    }

    fn visit_f64<E>(self, n: f64) -> std::result::Result<Value, E> {
        Ok(Value::from(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CODEX: &str = "@openai/codex";
    const PIN: &str = "0.177.4";
    const ALIAS: &str = "@openai/codex-win32-x64";
    const NATIVE: &str = "0.177.4-win32-x64";
    const CLAUDE: &str = "@anthropic-ai/claude-code";
    const CLAUDE_WIN: &str = "@anthropic-ai/claude-code-win32-x64";

    fn sri(byte: u8) -> String {
        format!("sha512-{}", STANDARD.encode([byte; 64]))
    }

    fn bytes(doc: &Value) -> Vec<u8> {
        serde_json::to_vec(doc).unwrap()
    }

    fn documents(tool: Tool) -> (Spec, Value, Value) {
        let spec = Spec::for_platform(tool, "windows", "x86_64").unwrap();
        let (name, version, alias, selector, actual, archive_version, url) = match tool {
            Tool::Claude => (
                CLAUDE,
                "2.1.347",
                CLAUDE_WIN,
                "2.1.347",
                CLAUDE_WIN,
                "2.1.347",
                "https://registry.npmjs.org/@anthropic-ai/claude-code-win32-x64/-/claude-code-win32-x64-2.1.347.tgz",
            ),
            Tool::Codex => (
                CODEX,
                PIN,
                ALIAS,
                "npm:@openai/codex@0.177.4-win32-x64",
                CODEX,
                NATIVE,
                "https://registry.npmjs.org/@openai/codex/-/codex-0.177.4-win32-x64.tgz",
            ),
            _ => unreachable!(),
        };
        assert_eq!(spec.version, version);
        assert_eq!(spec.package, actual);
        assert_eq!(spec.package_version, archive_version);
        assert_eq!(spec.url, url);
        let parent_integrity = spec
            .parent_integrity()
            .map(str::to_owned)
            .unwrap_or_else(|| sri(1));
        let parent = json!({
            "name": name, "version": version,
            "dist": { "integrity": parent_integrity, "tarball": tarball(OFFICIAL, name, version) },
            "optionalDependencies": { (alias): selector, "other-platform": version },
        });
        let native = json!({
            "name": actual, "version": archive_version, "os": ["win32"], "cpu": ["x64"],
            "dist": { "integrity": spec.integrity, "tarball": url },
        });
        (spec, parent, native)
    }

    #[test]
    fn accepts_the_pinned_windows_package_and_codex_alias_only() {
        for tool in [Tool::Claude, Tool::Codex] {
            let (mut spec, parent, native) = documents(tool);
            let verify = |spec: &Spec| verify_native(spec, &bytes(&parent), &bytes(&native));
            verify(&spec).unwrap();
            spec.package_version.push_str("-other");
            assert!(verify(&spec).is_err());
            spec.package_version = native["version"].as_str().unwrap().into();
            spec.cpu = "arm64";
            assert!(verify(&spec).is_err());
        }
    }

    #[test]
    fn rejects_an_unrelated_or_unpinned_platform_release() {
        let (spec, parent, native) = documents(Tool::Codex);
        for (key, value) in [
            ("name", json!(ALIAS)),
            ("version", json!("latest")),
            ("optionalDependencies", json!({})),
            ("optionalDependencies", json!({(ALIAS): NATIVE})),
            (
                "optionalDependencies",
                json!({(ALIAS): "npm:@other/codex@0.177.4-win32-x64"}),
            ),
            (
                "optionalDependencies",
                json!({(ALIAS): "npm:@openai/codex@0.177.5-win32-x64"}),
            ),
        ] {
            let mut changed = parent.clone();
            changed[key] = value;
            assert!(verify_native(&spec, &bytes(&changed), &bytes(&native)).is_err());
        }
        for (key, value) in [
            ("name", json!(ALIAS)),
            ("version", json!(PIN)),
            ("cpu", json!(["x64", "arm64"])),
            ("os", json!("win32")),
            ("os", json!(["darwin"])),
        ] {
            let mut changed = native.clone();
            changed[key] = value;
            assert!(verify_native(&spec, &bytes(&parent), &bytes(&changed)).is_err());
        }
        let (spec, mut parent, native) = documents(Tool::Claude);
        parent["optionalDependencies"][CLAUDE_WIN] = json!("^2.1.347");
        assert!(verify_native(&spec, &bytes(&parent), &bytes(&native)).is_err());
    }

    #[test]
    fn requires_canonical_official_urls_and_pinned_native_integrity() {
        let (spec, parent, native) = documents(Tool::Claude);
        for (key, value) in [
            ("integrity", json!("sha1-AAAA")),
            (
                "integrity",
                json!(format!("sha512-{}", STANDARD.encode([0; 63]))),
            ),
            ("integrity", json!(format!("{} {}", sri(1), sri(2)))),
            ("tarball", json!(tarball(MIRROR, CLAUDE, "2.1.347"))),
            ("tarball", json!(tarball(OFFICIAL, CLAUDE, "2.1.346"))),
            ("tarball", json!(format!("{}?from=other", spec.url))),
            ("tarball", Value::Null),
        ] {
            let mut changed = parent.clone();
            changed["dist"][key] = value.clone();
            assert!(verify_native(&spec, &bytes(&changed), &bytes(&native)).is_err());
            let mut changed = native.clone();
            changed["dist"][key] = value;
            assert!(verify_native(&spec, &bytes(&parent), &bytes(&changed)).is_err());
        }
        if spec.parent_integrity().is_some() {
            let mut changed = parent.clone();
            changed["dist"]["integrity"] = json!(sri(8));
            assert!(verify_native(&spec, &bytes(&changed), &bytes(&native)).is_err());
        }
        let mut changed = native;
        changed["dist"]["integrity"] = json!(sri(9));
        assert!(verify_native(&spec, &bytes(&parent), &bytes(&changed)).is_err());
    }

    fn unix_documents(tool: Tool, os: &str, cpu: &str) -> (Spec, Value, Value) {
        let platform = if os == "darwin" { "macos" } else { "linux" };
        let arch = if cpu == "arm64" { "aarch64" } else { "x86_64" };
        let spec = Spec::for_platform(tool, platform, arch).unwrap();
        let (name, version) = match tool {
            Tool::Claude => (CLAUDE, "2.1.347"),
            Tool::Codex => (CODEX, PIN),
            Tool::Grok => ("@xai-official/grok", "1.0.112"),
            _ => unreachable!(),
        };
        let dependency = format!("{name}-{os}-{cpu}");
        let selector = if tool == Tool::Codex {
            format!("npm:@openai/codex@0.177.4-{os}-{cpu}")
        } else {
            version.to_owned()
        };
        let mut parent = json!({
            "name": name, "version": version,
            "dist": {
                "integrity": spec.parent_integrity().unwrap(),
                "tarball": tarball(OFFICIAL, name, version)
            },
            "optionalDependencies": { (dependency): selector }
        });
        if tool == Tool::Grok {
            parent["os"] = json!(["darwin", "linux", "win32"]);
            parent["cpu"] = json!(["arm64", "x64"]);
            parent["dependencies"] = json!({"@iarna/toml": "^3.0.0"});
        }
        let mut native = json!({
            "name": spec.package, "version": spec.package_version, "os": [os], "cpu": [cpu],
            "dist": { "integrity": spec.integrity, "tarball": spec.url }
        });
        if tool == Tool::Claude && os == "linux" {
            native["libc"] = json!(["glibc"]);
        }
        (spec, parent, native)
    }

    fn check(spec: &Spec, parent: &Value, native: &Value) -> Result<()> {
        verify_native(spec, &bytes(parent), &bytes(native))
    }

    #[test]
    fn accepts_all_pinned_unix_targets_and_checks_both_release_digests() {
        for tool in [Tool::Claude, Tool::Codex, Tool::Grok] {
            for os in ["darwin", "linux"] {
                for cpu in ["x64", "arm64"] {
                    let (mut spec, parent, native) = unix_documents(tool, os, cpu);
                    check(&spec, &parent, &native).unwrap();
                    let mut changed = parent.clone();
                    changed["dist"]["integrity"] = json!(sri(3));
                    assert_eq!(check(&spec, &changed, &native), Err(BAD_RELEASE));
                    let mut changed = native.clone();
                    changed["dist"]["integrity"] = json!(sri(4));
                    assert_eq!(check(&spec, &parent, &changed), Err(BAD_PLATFORM));
                    spec.target = match (os, cpu, tool) {
                        ("linux", "x64", Tool::Codex) => "x86_64-unknown-linux-gnu",
                        ("linux", _, Tool::Codex) => "aarch64-unknown-linux-gnu",
                        ("linux", "x64", _) => "x86_64-unknown-linux-musl",
                        ("linux", _, _) => "aarch64-unknown-linux-musl",
                        (_, "x64", _) => "aarch64-apple-darwin",
                        _ => "x86_64-apple-darwin",
                    };
                    assert_eq!(check(&spec, &parent, &native), Err(BAD_PLATFORM));
                }
            }
        }
        let standalone = Spec::for_platform(Tool::Grok, "windows", "x86_64").unwrap();
        assert_eq!(verify_native(&standalone, b"", b""), Err(BAD_PLATFORM));
    }

    #[test]
    fn checks_libc_presence_and_exact_single_platform_selectors() {
        for tool in [Tool::Claude, Tool::Codex, Tool::Grok] {
            for os in ["linux", "darwin"] {
                let (spec, parent, native) = unix_documents(tool, os, "arm64");
                for (key, value) in [
                    ("os", json!([os, "win32"])),
                    ("cpu", json!(["x64"])),
                    ("libc", json!(["musl"])),
                    ("libc", json!(["glibc", "musl"])),
                    ("libc", json!("glibc")),
                    ("libc", Value::Null),
                ] {
                    let mut changed = native.clone();
                    changed[key] = value;
                    assert_eq!(check(&spec, &parent, &changed), Err(BAD_PLATFORM));
                }
                let mut changed = native;
                if os == "linux" && tool == Tool::Claude {
                    changed.as_object_mut().unwrap().remove("libc");
                } else {
                    changed["libc"] = json!(["glibc"]);
                }
                assert_eq!(check(&spec, &parent, &changed), Err(BAD_PLATFORM));
            }
        }
    }

    #[test]
    fn rejects_wrong_unix_dependency_names_aliases_versions_and_parent_constraints() {
        for (tool, dependency, bad_selector) in [
            (
                Tool::Claude,
                "@anthropic-ai/claude-code-linux-x64",
                "npm:@anthropic-ai/claude-code-linux-x64@2.1.347",
            ),
            (
                Tool::Codex,
                "@openai/codex-linux-x64",
                "npm:@openai/codex@0.177.4-linux-arm64",
            ),
            (Tool::Grok, "@xai-official/grok-linux-x64", "1.0.113"),
        ] {
            let (spec, parent, native) = unix_documents(tool, "linux", "x64");
            let selector = &parent["optionalDependencies"][dependency];
            for (key, value) in [
                ("os", json!(["darwin", "win32"])),
                ("cpu", json!(["x64", "!x64"])),
                ("libc", json!(["musl"])),
                ("dependencies", json!({(dependency): "latest"})),
                ("optionalDependencies", json!({(dependency): bad_selector})),
                (
                    "optionalDependencies",
                    json!({(format!("{dependency}-musl")): selector}),
                ),
            ] {
                let mut changed = parent.clone();
                changed[key] = value;
                assert_eq!(check(&spec, &changed, &native), Err(BAD_PLATFORM));
            }
            for (key, value) in [("name", json!(CLAUDE_WIN)), ("version", json!("0.0.1"))] {
                let mut changed = native.clone();
                changed[key] = value;
                assert_eq!(check(&spec, &parent, &changed), Err(BAD_RELEASE));
            }
        }
    }

    #[test]
    fn rejects_a_validly_encoded_but_unpinned_parent_version() {
        let (mut spec, mut parent, native) = unix_documents(Tool::Grok, "darwin", "x64");
        spec.version = "99.99.99".into();
        spec.package_version = spec.version.clone();
        parent["version"] = json!(spec.version);
        parent["dist"]["tarball"] = json!(tarball(OFFICIAL, "@xai-official/grok", &spec.version));
        parent["optionalDependencies"][spec.package.as_str()] = json!(spec.version);
        assert!(spec.parent_integrity().is_none());
        assert_eq!(check(&spec, &parent, &native), Err(BAD_RELEASE));
    }

    fn lock(registry: &str) -> Value {
        let (_, parent, _) = documents(Tool::Codex);
        json!({
            "lockfileVersion": 3,
            "requires": true,
            "packages": {
                "": { "dependencies": { (CODEX): PIN } },
                "node_modules/@openai/codex": {
                    "version": PIN, "integrity": parent["dist"]["integrity"], "resolved": tarball(registry, CODEX, PIN),
                    "optionalDependencies": { (ALIAS): "npm:@openai/codex@0.177.4-win32-x64" },
                    "dependencies": { "resolved": "1.0.0" }
                },
                "node_modules/@openai/codex-win32-x64": {
                    "name": CODEX, "version": NATIVE, "integrity": sri(2),
                    "resolved": tarball(registry, CODEX, NATIVE),
                    "os": ["win32"], "cpu": ["x64"], "optional": true
                },
                "node_modules/@openai/codex/node_modules/resolved": {
                    "version": "1.0.0", "integrity": sri(3),
                    "resolved": tarball(registry, "resolved", "1.0.0")
                }
            }
        })
    }

    #[test]
    fn allows_only_registry_locations_to_differ_across_the_entire_graph() {
        let (_, parent, _) = documents(Tool::Codex);
        let official = bytes(&lock(OFFICIAL));
        let mirror = lock(MIRROR);
        let check = |candidate: &Value| {
            verify_package_locks(CODEX, PIN, &bytes(&parent), &official, &bytes(candidate))
        };
        check(&mirror).unwrap();
        assert!(
            verify_package_locks(CODEX, PIN, &bytes(&parent), &bytes(&mirror), &official).is_err()
        );
        for (pointer, value) in [
            ("/lockfileVersion", json!(2)),
            ("/packages//dependencies/@openai~1codex", json!("^0.177.4")),
            (
                "/packages/node_modules~1@openai~1codex/dependencies/resolved",
                json!("2.0.0"),
            ),
            (
                "/packages/node_modules~1@openai~1codex-win32-x64/os",
                json!(["linux"]),
            ),
            (
                "/packages/node_modules~1@openai~1codex-win32-x64/integrity",
                json!(sri(4)),
            ),
            (
                "/packages/node_modules~1@openai~1codex-win32-x64/resolved",
                json!("https://other.invalid/pkg.tgz"),
            ),
        ] {
            let mut changed = mirror.clone();
            *changed.pointer_mut(pointer).unwrap() = value;
            assert!(check(&changed).is_err(), "{pointer}");
        }
        let mut changed = mirror;
        changed["packages"]
            .as_object_mut()
            .unwrap()
            .remove("node_modules/@openai/codex-win32-x64");
        assert!(check(&changed).is_err());
    }

    #[test]
    fn matching_bad_locks_cannot_override_the_official_metadata() {
        let (_, parent, _) = documents(Tool::Codex);
        for (location, key, value) in [
            ("node_modules/@openai/codex", "integrity", json!(sri(5))),
            ("node_modules/@openai/codex", "name", json!(ALIAS)),
            ("node_modules/@openai/codex", "version", json!("0.177.5")),
            (
                "node_modules/@openai/codex-win32-x64",
                "integrity",
                Value::Null,
            ),
            (
                "node_modules/@openai/codex-win32-x64",
                "version",
                json!("latest"),
            ),
        ] {
            let mut changed = lock(OFFICIAL);
            changed["packages"][location][key] = value;
            let invalid = bytes(&changed);
            assert!(verify_package_locks(CODEX, PIN, &bytes(&parent), &invalid, &invalid).is_err());
        }
    }

    #[test]
    fn rejects_duplicate_escaped_fields_excess_depth_trailing_data_and_oversize_inputs() {
        for invalid in [
            br#"{"name":0,"na\u006de":1}"#.as_slice(),
            br#"{"packages":{"":{},"":{}}}"#,
            br#"{}{}"#,
            br#"[]"#,
            b"\xff",
        ] {
            assert!(parse(invalid, MAX_METADATA).is_err());
        }
        let deep = format!("{}0{}", r#"{"a":"#.repeat(40), "}".repeat(40));
        assert!(parse(deep.as_bytes(), MAX_METADATA).is_err());
        let mut oversized = b"{}".to_vec();
        oversized.resize(MAX_METADATA + 1, b' ');
        assert!(parse(&oversized, MAX_METADATA).is_err());
        oversized.resize(MAX_LOCK + 1, b' ');
        assert!(parse(&oversized, MAX_LOCK).is_err());
    }
}
