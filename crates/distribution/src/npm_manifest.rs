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

/// npm's platform dependency is a real package for Claude, but an alias for
/// Codex. Only the actual name and version identify the archive on the registry.
pub(super) fn verify_native(spec: &Spec, parent: &[u8], native: &[u8]) -> Result<()> {
    if (spec.os, spec.cpu, spec.target) != ("win32", "x64", "x86_64-pc-windows-msvc") {
        return Err(BAD_PLATFORM);
    }
    let (main, dependency, package, version, selector) = match spec.tool {
        Tool::Claude => {
            let name = "@anthropic-ai/claude-code-win32-x64";
            (
                "@anthropic-ai/claude-code",
                name,
                name,
                spec.version.clone(),
                spec.version.clone(),
            )
        }
        Tool::Codex => {
            let name = "@openai/codex";
            let version = format!("{}-win32-x64", spec.version);
            let selector = format!("npm:{name}@{version}");
            (name, "@openai/codex-win32-x64", name, version, selector)
        }
        _ => return Err(BAD_PLATFORM),
    };
    if spec.package != package || spec.package_version != version {
        return Err(BAD_PLATFORM);
    }
    let parent = release(parent, main, &spec.version)?;
    if spec
        .parent_integrity()
        .is_some_and(|pin| parent["dist"]["integrity"] != pin)
    {
        return Err(BAD_RELEASE);
    }
    if parent["optionalDependencies"][dependency].as_str() != Some(selector.as_str()) {
        return Err(BAD_PLATFORM);
    }
    let native = release(native, package, &version)?;
    if native["os"]
        .as_array()
        .is_none_or(|os| os.as_slice() != [spec.os])
        || native["cpu"]
            .as_array()
            .is_none_or(|cpu| cpu.as_slice() != [spec.cpu])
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
