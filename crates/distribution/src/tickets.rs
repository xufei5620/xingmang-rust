//! Local checks for one CLI or desktop package. The service issues the ticket. This
//! module never signs, requests or logs an address or any part of its query.
use crate::buckets::Artifact;
use jiff::Timestamp;
use reqwest::Url;
use serde::Deserialize;
use serde::de::{self, IgnoredAny, MapAccess, Visitor};
use std::{collections::HashMap, fmt};

use crate::buckets::ORIGIN;
pub const MAX_RESPONSE_BYTES: usize = 64 * 1024;
const MAX_URL_BYTES: usize = 4096;
const RENEW_MARGIN_MS: i64 = 30 * 60_000;
const INVALID_OBJECT: &str = "存储桶地址与所选安装包不符。";
const INVALID_EXPIRY: &str = "临时下载地址已过期或有效期不正确。";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Denial {
    LoginRequired,
    BalanceEmpty,
    Forbidden,
}

impl Denial {
    pub fn message(self) -> &'static str {
        match self {
            Self::LoginRequired => "临时地址服务未识别当前登录，已停止从存储桶下载。",
            Self::BalanceEmpty => "当前账号余额不足，已停止从存储桶下载。",
            Self::Forbidden => "无法确认临时下载授权，已停止从存储桶下载。",
        }
    }
}

/// Only Unavailable permits the transitional public-object fallback.
/// A rejected ticket can still fall back to an independent official source.
#[must_use]
#[derive(Debug)]
pub enum Reply {
    Issued(Ticket),
    Rejected(Denial),
    Unavailable(&'static str),
}

#[derive(Clone)]
pub struct Ticket {
    url: Url,
    expires_at_ms: i64,
}

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ticket")
            .field("expires_at_ms", &self.expires_at_ms)
            .finish_non_exhaustive()
    }
}

impl Ticket {
    /// Only for the download request. Also discard URLs from transport errors.
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// Local clock, corrected for skew using the service's response time.
    pub fn expires_at_ms(&self) -> i64 {
        self.expires_at_ms
    }

    /// A new ticket may be used immediately. Only reuse cached tickets outside
    /// this window, and only for the same account and object.
    pub fn needs_renewal(&self, now_ms: i64) -> bool {
        self.expires_at_ms.saturating_sub(now_ms) <= RENEW_MARGIN_MS
    }
}

// Match the index grammar even when a caller supplies an untrusted key to
// parse directly. Grok stable versions can include a pre-release suffix.
fn valid_version(version: &str, grok: bool) -> bool {
    if version.len() > 80 {
        return false;
    }
    let core = match version.split_once('-') {
        Some((core, tag))
            if grok
                && tag.len() <= 63
                && tag
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && tag
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')) =>
        {
            core
        }
        Some(_) => return false,
        None => version,
    };
    let mut parts = core.split('.');
    (0..3).all(|_| {
        parts.next().is_some_and(|part| {
            !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_digit())
                && (grok || (part.len() <= 6 && (part.len() == 1 || !part.starts_with('0'))))
        })
    }) && parts.next().is_none()
}

fn key_parts(key: &str) -> Option<(&str, &str)> {
    let mut parts = key.strip_prefix("xingmang/offline/")?.split('/');
    let product = parts.next()?;
    let platform = parts.next()?;
    let digest = parts.next()?.strip_prefix("sha256-")?;
    let name = parts.next()?;
    if parts.next().is_some()
        || digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let (prefix, suffix) = match (product, platform) {
        ("grok", "windows-x64") => ("grok-", "-windows-x86_64.exe"),
        ("grok", "windows-arm64") => ("grok-", "-windows-aarch64.exe"),
        ("antigravity-cli", "windows-x64") => ("agy-", "-windows-x64.exe"),
        ("antigravity-cli", "windows-arm64") => ("agy-", "-windows-arm64.exe"),
        ("antigravity-cli", "macos-x64") => ("agy-", "-macos-x64.tar.gz"),
        ("antigravity-cli", "macos-arm64") => ("agy-", "-macos-arm64.tar.gz"),
        _ => return None,
    };
    let version = name.strip_prefix(prefix)?.strip_suffix(suffix)?;
    valid_version(version, product == "grok").then_some((version, digest))
}

/// Shared with the authenticated ticket service. Keep object layouts
/// identical for requesting a ticket and accepting its reply.
pub fn valid_object_key(key: &str) -> bool {
    key.len() <= 256 && (key_parts(key).is_some() || crate::desktop_sources::valid_object_key(key))
}

/// Check the original bytes before URL normalization can remove path segments.
/// No query, credentials, port, escapes or fragment are legal in a manifest URL.
pub fn object_key(artifact: &Artifact) -> Result<&str, &'static str> {
    let key = artifact
        .url
        .strip_prefix(ORIGIN)
        .and_then(|s| s.strip_prefix('/'))
        .ok_or(INVALID_OBJECT)?;
    if crate::desktop_sources::valid_object_key(key) {
        return crate::desktop_sources::object_key(artifact);
    }
    if key_parts(key) != Some((artifact.version.as_str(), artifact.sha256.as_str())) {
        return Err(INVALID_OBJECT);
    }
    Ok(key)
}

fn signed_url(value: &str, key: &str) -> Option<Url> {
    let (target, _) = value.split_once('?')?;
    if target.strip_prefix(ORIGIN)?.strip_prefix('/')? != key {
        return None;
    }
    let url = Url::parse(value).ok()?;
    if url.as_str() != value
        || url.scheme() != "https"
        || url.host_str() != ORIGIN.strip_prefix("https://")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.path().strip_prefix('/')? != key
    {
        return None;
    }
    // Keep the service's exact query. Do not decode and re-serialize it.
    let mut algorithm = false;
    let mut signature = false;
    for (name, value) in url.query_pairs() {
        let seen = match name.as_ref() {
            "q-sign-algorithm" => &mut algorithm,
            "q-signature" => &mut signature,
            _ => continue,
        };
        if *seen || value.trim().is_empty() || value.chars().any(char::is_control) {
            return None;
        }
        *seen = true;
    }
    (algorithm && signature).then_some(url)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Payload {
    code: Option<String>,
    expires_at: Option<String>,
    urls: Option<Urls>,
    #[serde(flatten)]
    _metadata: HashMap<String, IgnoredAny>,
}

// A normal map silently keeps the last value on duplicate keys. Reject
// ambiguous mappings, including JSON-escaped spellings of the same key.
struct Urls(HashMap<String, String>);

impl<'de> Deserialize<'de> for Urls {
    fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Objects;

        impl<'de> Visitor<'de> for Objects {
            type Value = Urls;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a ticket URL map")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Urls, A::Error> {
                let mut urls = HashMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    if urls.insert(key, map.next_value()?).is_some() {
                        return Err(de::Error::custom("duplicate object"));
                    }
                }
                Ok(Urls(urls))
            }
        }
        d.deserialize_map(Objects)
    }
}

/// Times are Unix milliseconds. Pass local_now_ms for server_now_ms when the
/// service did not send a usable Date. Preserve denial statuses even if body
/// reading failed, including an empty, truncated or oversized response.
pub fn parse(status: u16, key: &str, body: &[u8], server_now_ms: i64, local_now_ms: i64) -> Reply {
    if !valid_object_key(key) {
        return Reply::Rejected(Denial::Forbidden);
    }
    let payload = (body.len() <= MAX_RESPONSE_BYTES)
        .then(|| serde_json::from_slice::<Payload>(body).ok())
        .flatten();
    let code = payload.as_ref().and_then(|p| p.code.as_deref());
    match (status, code) {
        (401, Some("login-required")) => return Reply::Rejected(Denial::LoginRequired),
        (402, Some("balance-empty")) => return Reply::Rejected(Denial::BalanceEmpty),
        (401..=403, _) | (_, Some("login-required" | "balance-empty")) => {
            return Reply::Rejected(Denial::Forbidden);
        }
        (200, _) => {}
        _ => return Reply::Unavailable("临时下载地址服务暂时不可用。"),
    }
    let Some(payload) = payload else {
        return Reply::Unavailable("临时下载地址服务返回的数据无效。");
    };
    let Some(expires_at_ms) = payload
        .expires_at
        .and_then(|s| s.parse::<Timestamp>().ok())
        .and_then(|stamp| stamp.as_millisecond().checked_sub(server_now_ms))
        .filter(|ttl| *ttl > 0)
        .and_then(|ttl| local_now_ms.checked_add(ttl))
    else {
        return Reply::Unavailable(INVALID_EXPIRY);
    };
    let Some(value) = payload
        .urls
        .as_ref()
        .and_then(|urls| urls.0.get(key))
        .filter(|value| value.len() <= MAX_URL_BYTES)
    else {
        return Reply::Unavailable("临时下载地址服务未返回所需文件。");
    };
    match signed_url(value, key) {
        Some(url) => Reply::Issued(Ticket { url, expires_at_ms }),
        None => Reply::Rejected(Denial::Forbidden),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use xingmang_tool_planner::Tool;

    const NOW: i64 = 1_704_067_200_000; // 2024-01-01T00:00:00Z
    const HOUR: i64 = 3_600_000;
    const LATER: &str = "2024-01-01T06:00:00.000Z";
    const QUERY: &str = "q-sign-algorithm=fixture&q-sign-time=1%3B2&q-signature=sample-only";

    fn artifact(product: &str, platform: &str, file: &str) -> Artifact {
        let sha256 = "ab".repeat(32);
        let key = format!("xingmang/offline/{product}/{platform}/sha256-{sha256}/{file}");
        Artifact {
            version: "1.2.3".into(),
            url: format!("{ORIGIN}/{key}"),
            bytes: 2 * 1024 * 1024,
            sha256,
            sha512: None,
            content_type: "application/octet-stream",
            packaging: "executable",
            build: None,
        }
    }

    fn grok() -> Artifact {
        artifact("grok", "windows-x64", "grok-1.2.3-windows-x86_64.exe")
    }

    fn body(key: &str, signed: &str, expiry: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "expiresAt":expiry, "urls":{(key):signed,"other":"ignored"}
        }))
        .unwrap()
    }

    #[test]
    fn accepts_only_the_six_cli_object_layouts_on_the_index_origin() {
        let index = crate::buckets::index(Tool::Grok, "windows", "x64").unwrap();
        assert_eq!(
            index.url,
            format!("{ORIGIN}/xingmang/offline/grok/latest.json")
        );
        for (product, platform, file) in [
            ("grok", "windows-x64", "grok-1.2.3-windows-x86_64.exe"),
            ("grok", "windows-arm64", "grok-1.2.3-windows-aarch64.exe"),
            (
                "antigravity-cli",
                "windows-x64",
                "agy-1.2.3-windows-x64.exe",
            ),
            (
                "antigravity-cli",
                "windows-arm64",
                "agy-1.2.3-windows-arm64.exe",
            ),
            ("antigravity-cli", "macos-x64", "agy-1.2.3-macos-x64.tar.gz"),
            (
                "antigravity-cli",
                "macos-arm64",
                "agy-1.2.3-macos-arm64.tar.gz",
            ),
        ] {
            let artifact = artifact(product, platform, file);
            let key = object_key(&artifact).unwrap();
            assert_eq!(artifact.url, format!("{ORIGIN}/{key}"));
            let signed = format!("{}?{QUERY}", artifact.url);
            let reply = parse(200, key, &body(key, &signed, LATER), NOW, NOW);
            assert!(!format!("{reply:?}").contains("sample-only"));
            let Reply::Issued(ticket) = reply else {
                panic!("expected ticket")
            };
            assert_eq!(ticket.url().as_str(), signed.as_str());
        }
    }

    #[test]
    fn rejects_changes_to_manifest_identity_even_if_the_url_would_normalize() {
        let mut package = grok();
        let original = package.url.clone();
        for (from, to) in [
            ("https://", "http://"),
            ("https://", "https://user@"),
            ("/xingmang/", ":443/xingmang/"),
            ("/xingmang/", "/gone/../xingmang/"),
            ("/xingmang/", "/%2e/xingmang/"),
            ("/grok/", "/claude/"),
            ("windows-x64", "windows-arm64"),
            ("x86_64", "arm64"),
            ("1.2.3", "1.2.4"),
            ("sha256-ab", "sha256-cd"),
            (".exe", ".exe?query"),
            (".exe", ".exe#part"),
            (".exe", ".exe/other"),
        ] {
            package.url = original.replace(from, to);
            assert_eq!(object_key(&package), Err(INVALID_OBJECT));
        }
        package.url = original.replace("1.2.3", "1.2.3-rc.1");
        package.version = "1.2.3-rc.1".into();
        assert!(object_key(&package).is_ok());
        for invalid in ["1.2.3-", "1.2.3-..", "1.2", "1.2.3/x", "1.2.3%2f"] {
            package.url = original.replace("1.2.3", invalid);
            package.version = invalid.into();
            assert!(object_key(&package).is_err());
        }
        let mut agy = artifact(
            "antigravity-cli",
            "macos-x64",
            "agy-1.02.3-macos-x64.tar.gz",
        );
        agy.version = "1.02.3".into();
        assert!(object_key(&agy).is_err());
        for key in ["", "../other", "xingmang/offline/grok/latest.json"] {
            let signed = format!("{ORIGIN}/{key}?{QUERY}");
            assert!(matches!(
                parse(200, key, &body(key, &signed, LATER), NOW, NOW),
                Reply::Rejected(_)
            ));
        }
    }

    #[test]
    fn refuses_public_fallback_for_denials_even_with_bad_response_bodies() {
        let package = grok();
        let key = object_key(&package).unwrap();
        let read = |status, body: &[u8]| parse(status, key, body, NOW, NOW);
        assert!(matches!(
            read(401, br#"{"code":"login-required"}"#),
            Reply::Rejected(Denial::LoginRequired)
        ));
        assert!(matches!(
            read(402, br#"{"code":"balance-empty"}"#),
            Reply::Rejected(Denial::BalanceEmpty)
        ));
        for status in [401, 402, 403] {
            assert!(matches!(read(status, b""), Reply::Rejected(_)));
            assert!(matches!(
                read(status, &vec![b' '; MAX_RESPONSE_BYTES + 1]),
                Reply::Rejected(_)
            ));
            assert!(matches!(
                read(status, br#"{"code":"other"}"#),
                Reply::Rejected(_)
            ));
        }
        for status in [200, 302, 404, 429, 503] {
            assert!(matches!(read(status, b"{}"), Reply::Unavailable(_)));
            assert!(matches!(
                read(status, br#"{"code":"balance-empty"}"#),
                Reply::Rejected(_)
            ));
        }
    }

    #[test]
    fn uses_the_server_clock_then_renews_on_the_local_clock() {
        let package = grok();
        let key = object_key(&package).unwrap();
        let signed = format!("{}?{QUERY}", package.url);
        let read =
            |expiry, server, local| parse(200, key, &body(key, &signed, expiry), server, local);
        for local in [NOW - 8 * HOUR, NOW + 8 * HOUR] {
            let Reply::Issued(ticket) = read(LATER, NOW, local) else {
                panic!("expected ticket")
            };
            let end = local + 6 * HOUR;
            assert_eq!(ticket.expires_at_ms(), end);
            assert!(!ticket.needs_renewal(end - RENEW_MARGIN_MS - 1));
            assert!(ticket.needs_renewal(end - RENEW_MARGIN_MS));
            assert!(ticket.needs_renewal(end));
            assert!(matches!(
                read(LATER, NOW + 6 * HOUR, local),
                Reply::Unavailable(_)
            ));
            assert!(matches!(
                read(LATER, NOW + 7 * HOUR, local),
                Reply::Unavailable(_)
            ));
        }
        let Reply::Issued(short) = read("2024-01-01T00:00:00.001Z", NOW, NOW) else {
            panic!("expected ticket")
        };
        assert!(short.needs_renewal(NOW));
        for (server, local) in [(NOW, i64::MAX), (i64::MIN, NOW)] {
            assert!(matches!(read(LATER, server, local), Reply::Unavailable(_)));
        }
        for invalid in ["2024-13-40T00:00:00Z", "today", ""] {
            assert!(matches!(read(invalid, NOW, NOW), Reply::Unavailable(_)));
        }
    }

    #[test]
    fn rejects_swapped_addresses_and_ambiguous_queries_without_disclosing_them() {
        let package = grok();
        let key = object_key(&package).unwrap();
        let signed = format!("{}?{QUERY}", package.url);
        for bad in [
            signed.replace("https:", "http:"),
            signed.replace(ORIGIN, "https://invalid.example"),
            signed.replace(ORIGIN, &format!("{ORIGIN}.invalid.example")),
            signed.replace(ORIGIN, &format!("{ORIGIN}:443")),
            signed.replace("https://", "https://a:b@"),
            signed.replace("/xingmang/", "/old/../xingmang/"),
            signed.replace("1.2.3", "1.2.4"),
            signed.replace("q-signature", "signature"),
            signed.replace("q-sign-algorithm", "algorithm"),
            signed.replace("sample-only", ""),
            signed.replace("sample-only", "%0A"),
            format!("{signed}&q-signature=again"),
            format!("{signed}&q-sign-%61lgorithm=again"),
            format!("{signed}#"),
            format!("{signed}#part"),
            package.url.clone(),
        ] {
            let reply = parse(200, key, &body(key, &bad, LATER), NOW, NOW);
            assert!(matches!(reply, Reply::Rejected(Denial::Forbidden)));
            let display = format!("{reply:?}");
            assert!(!display.contains("sample-only") && !display.contains(ORIGIN));
        }
    }

    #[test]
    fn bounds_the_body_and_url_and_rejects_duplicate_or_missing_keys() {
        let package = grok();
        let key = object_key(&package).unwrap();
        let mut signed = format!("{}?{QUERY}&pad=", package.url);
        signed.push_str(&"a".repeat(MAX_URL_BYTES - signed.len()));
        let read = |bytes: &[u8]| parse(200, key, bytes, NOW, NOW);
        let mut bytes = body(key, &signed, LATER);
        bytes.resize(MAX_RESPONSE_BYTES, b' ');
        assert!(matches!(read(&bytes), Reply::Issued(_)));
        bytes.push(b' ');
        assert!(matches!(read(&bytes), Reply::Unavailable(_)));
        signed.push('a');
        assert!(matches!(
            read(&body(key, &signed, LATER)),
            Reply::Unavailable(_)
        ));
        let signed = format!("{}?{QUERY}", package.url);
        assert!(matches!(
            read(&body("another-key", &signed, LATER)),
            Reply::Unavailable(_)
        ));
        let duplicate_key = key.replacen('x', r"\u0078", 1);
        let duplicate = format!(
            r#"{{"expiresAt":"{LATER}","urls":{{"{key}":"bad","{duplicate_key}":"{signed}"}}}}"#
        );
        let repeated =
            format!(r#"{{"expiresAt":"bad","expiresAt":"{LATER}","urls":{{"{key}":"{signed}"}}}}"#);
        for bad in ["", "{", "[]", "null", &duplicate, &repeated] {
            assert!(matches!(read(bad.as_bytes()), Reply::Unavailable(_)));
        }
    }
}
