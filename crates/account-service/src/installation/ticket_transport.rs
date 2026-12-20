//! One authenticated POST for a checked installer. Only the connected
//! account transport can reach this module. Object downloads never use it.
use super::Answer;
use crate::{
    Bearer, Failure, Realm,
    transport::{Body, bounded, network},
};
use reqwest::{
    blocking::Client,
    header::{ACCEPT, AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, DATE, HeaderMap, HeaderValue},
};
use std::{
    io::Read,
    time::{Duration, Instant},
};
use time::{OffsetDateTime, format_description::well_known::Rfc2822};
use zeroize::Zeroizing;

const TIMEOUT: Duration = Duration::from_secs(10);
const LIMIT: usize = 64 * 1024;

// Re-check the same six object layouts as distribution::tickets before
// borrowing the session. The account service does not depend on the installer.
fn valid_key(key: &str) -> bool {
    if key.len() > 256 {
        return false;
    }
    let mut path = key.split('/');
    let (
        Some("xingmang"),
        Some("offline"),
        Some(product),
        Some(platform),
        Some(hash),
        Some(file),
        None,
    ) = (
        path.next(),
        path.next(),
        path.next(),
        path.next(),
        path.next(),
        path.next(),
        path.next(),
    )
    else {
        return false;
    };
    let Some(digest) = hash.strip_prefix("sha256-") else {
        return false;
    };
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return false;
    }
    let (prefix, suffix) = match (product, platform) {
        ("grok", "windows-x64") => ("grok-", "-windows-x86_64.exe"),
        ("grok", "windows-arm64") => ("grok-", "-windows-aarch64.exe"),
        ("antigravity-cli", "windows-x64") => ("agy-", "-windows-x64.exe"),
        ("antigravity-cli", "windows-arm64") => ("agy-", "-windows-arm64.exe"),
        ("antigravity-cli", "macos-x64") => ("agy-", "-macos-x64.tar.gz"),
        ("antigravity-cli", "macos-arm64") => ("agy-", "-macos-arm64.tar.gz"),
        _ => return false,
    };
    let Some(version) = file
        .strip_prefix(prefix)
        .and_then(|v| v.strip_suffix(suffix))
    else {
        return false;
    };
    if version.len() > 80 {
        return false;
    }
    let grok = product == "grok";
    let core = match version.split_once('-') {
        None => version,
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

struct Prepared {
    url: &'static str,
    headers: HeaderMap,
    body: Vec<u8>,
}

fn prepare(auth: &Bearer, key: &str) -> Result<Prepared, Failure> {
    if !valid_key(key) {
        return Err(Failure::InvalidIdentifier);
    }
    if auth.expires_at_ms.is_some_and(|end| end <= crate::now())
        || auth.token.is_empty()
        || auth.token.len() > 8192
        || !auth.token.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(Failure::SessionLost);
    }
    let mut headers = HeaderMap::new();
    let url = match auth.account.realm() {
        Realm::Xingmang => {
            let mut user = HeaderValue::from(auth.account.user_id());
            user.set_sensitive(true);
            headers.insert("new-api-user", user);
            "https://docs-new.solov.cc/api/bucket-ticket"
        }
        Realm::Legacy => "https://docs-sub.solov.cc/api/bucket-ticket",
    };
    let secret = Zeroizing::new(format!("Bearer {}", auth.token.as_str()));
    let mut bearer =
        HeaderValue::from_bytes(secret.as_bytes()).map_err(|_| Failure::SessionLost)?;
    bearer.set_sensitive(true);
    headers.insert(AUTHORIZATION, bearer);
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    #[derive(serde::Serialize)]
    struct Payload<'a> {
        keys: [&'a str; 1],
    }
    let body =
        serde_json::to_vec(&Payload { keys: [key] }).map_err(|_| Failure::InvalidIdentifier)?;
    Ok(Prepared { url, headers, body })
}

fn date(headers: &HeaderMap) -> Option<i64> {
    let values = headers.get_all(DATE);
    let mut dates = values.iter();
    let raw = dates.next()?.to_str().ok()?;
    if dates.next().is_some() || raw.len() != 29 || !raw.ends_with(" GMT") {
        return None;
    }
    OffsetDateTime::parse(raw, &Rfc2822)
        .ok()?
        .unix_timestamp()
        .checked_mul(1000)
}

fn answer(
    status: u16,
    length: Option<u64>,
    server_ms: Option<i64>,
    reader: impl Read,
    deadline: Instant,
) -> Result<Answer, Failure> {
    if !(200..600).contains(&status) || (300..400).contains(&status) {
        return Err(Failure::Network);
    }
    let read = || {
        if length.is_some_and(|n| n > LIMIT as u64) {
            return Err(Failure::Network);
        }
        let body = bounded(reader, LIMIT, deadline)?;
        if length.is_some_and(|n| n != body.len() as u64) {
            return Err(Failure::Network);
        }
        Ok(body)
    };
    // Denials remain denials even if their explanatory JSON cannot be read.
    // Every other read failure is terminal, never an empty successful reply.
    let body = match read() {
        Ok(body) => body,
        Err(_) if (401..=403).contains(&status) => Body::new(Vec::new()),
        Err(error) => return Err(error),
    };
    Ok(Answer {
        status,
        body,
        server_ms,
    })
}

pub(super) fn request(auth: &Bearer, key: &str) -> Result<Answer, Failure> {
    if cfg!(test) {
        return Err(Failure::Offline);
    }
    let deadline = Instant::now() + TIMEOUT;
    let parts = prepare(auth, key)?;
    let client = Client::builder()
        .https_only(true)
        .no_proxy()
        .referer(false)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(TIMEOUT)
        .connect_timeout(Duration::from_secs(5))
        .build()
        .map_err(network)?;
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .ok_or(Failure::Timeout)?;
    let response = client
        .post(parts.url)
        .headers(parts.headers)
        .body(parts.body)
        .timeout(remaining)
        .send()
        .map_err(network)?;
    if response.url().as_str() != parts.url {
        return Err(Failure::Network);
    }
    answer(
        response.status().as_u16(),
        response.content_length(),
        date(response.headers()),
        response,
        deadline,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AccountId;

    fn bearer(realm: Realm) -> Bearer {
        Bearer {
            account: AccountId::new(realm, 42).unwrap(),
            token: Zeroizing::new("fixture-only".to_owned()),
            expires_at_ms: None,
        }
    }

    fn key() -> String {
        format!(
            "xingmang/offline/grok/windows-x64/sha256-{}/grok-1.2.3-rc.1-windows-x86_64.exe",
            "ab".repeat(32)
        )
    }

    #[test]
    fn each_realm_has_one_destination_and_only_its_own_headers() {
        let key = key();
        for (realm, url, user) in [
            (
                Realm::Xingmang,
                "https://docs-new.solov.cc/api/bucket-ticket",
                Some("42"),
            ),
            (
                Realm::Legacy,
                "https://docs-sub.solov.cc/api/bucket-ticket",
                None,
            ),
        ] {
            let auth = bearer(realm);
            let parts = prepare(&auth, &key).unwrap();
            assert_eq!(parts.url, url);
            assert_eq!(parts.headers[ACCEPT], "application/json");
            assert_eq!(parts.headers[CONTENT_TYPE], "application/json");
            assert_eq!(parts.headers[CACHE_CONTROL], "no-store");
            assert_eq!(parts.headers[AUTHORIZATION], "Bearer fixture-only");
            assert!(parts.headers[AUTHORIZATION].is_sensitive());
            assert_eq!(
                parts
                    .headers
                    .get("new-api-user")
                    .map(|v| v.to_str().unwrap()),
                user
            );
            assert_eq!(parts.headers.len(), 4 + usize::from(user.is_some()));
            assert_eq!(parts.body, format!(r#"{{"keys":["{key}"]}}"#).into_bytes());
            assert!(matches!(request(&auth, &key), Err(Failure::Offline)));
        }
    }

    #[test]
    fn rejects_ineligible_shapes_and_bad_auth_before_dispatch() {
        let mut auth = bearer(Realm::Xingmang);
        let key = key();
        for bad in [
            key.replace("/grok/", "/other/"),
            key.replace("windows-x64", "windows-arm64"),
            key.replace("sha256-ab", "sha256-AB"),
            key.replace("sha256-ab", "sha256-"),
            key.replace("1.2.3-rc.1", "1.2.3-.."),
            key.replace("1.2.3", "1.2"),
            format!("{key}?next=other"),
            format!("{key}/.."),
            format!("{key}\n{key}"),
        ] {
            assert!(prepare(&auth, &bad).is_err());
        }
        let agy = format!(
            "xingmang/offline/antigravity-cli/macos-arm64/sha256-{}/agy-1.2.3-macos-arm64.tar.gz",
            "ab".repeat(32)
        );
        assert!(prepare(&auth, &agy).is_ok());
        assert!(prepare(&auth, &agy.replace("1.2.3", "1.02.3")).is_err());
        auth.expires_at_ms = Some(0);
        assert!(matches!(prepare(&auth, &key), Err(Failure::SessionLost)));
        auth.expires_at_ms = None;
        auth.token.push('\n');
        assert!(matches!(prepare(&auth, &key), Err(Failure::SessionLost)));
    }

    #[test]
    fn accepts_one_server_date_and_ignores_missing_or_ambiguous_dates() {
        let mut headers = HeaderMap::new();
        assert_eq!(date(&headers), None);
        headers.insert(DATE, HeaderValue::from_static("unusable"));
        assert_eq!(date(&headers), None);
        headers.insert(
            DATE,
            HeaderValue::from_static("Mon, 01 Jan 2024 00:00:00 GMT"),
        );
        assert_eq!(date(&headers), Some(1_704_067_200_000));
        headers.append(
            DATE,
            HeaderValue::from_static("Tue, 02 Jan 2024 00:00:00 GMT"),
        );
        assert_eq!(date(&headers), None);
    }

    #[test]
    fn incomplete_or_oversize_replies_do_not_turn_into_unavailable() {
        let deadline = Instant::now() + TIMEOUT;
        let bytes = vec![0; LIMIT + 1];
        let read = |status, len, body| answer(status, len, None, body, deadline);
        assert_eq!(read(200, None, &bytes[..LIMIT]).unwrap().body.len(), LIMIT);
        assert!(read(200, None, &bytes[..]).is_err());
        assert!(read(200, Some(10), &bytes[..9]).is_err());
        assert!(read(307, None, &bytes[..0]).is_err());
        assert!(answer(503, None, None, &bytes[..1], Instant::now()).is_err());
        for status in 401..=403 {
            for (len, body) in [
                (Some((LIMIT + 1) as u64), &bytes[..0]),
                (None, &bytes[..]),
                (Some(2), &bytes[..1]),
            ] {
                let reply = read(status, len, body).unwrap();
                assert_eq!(reply.status, status);
                assert!(reply.body.is_empty());
            }
            let denied = answer(status, None, None, &bytes[..1], Instant::now()).unwrap();
            assert_eq!(denied.status, status);
            assert!(denied.body.is_empty());
        }
    }
}
