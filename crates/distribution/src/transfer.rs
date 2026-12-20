//! No automatic redirects, registry overrides, cookies or package scripts.
//! Only exact, independently constructed redirects can be followed.
//! The same byte limit and pinned SHA-512 apply to local and network input.
use crate::{Result, Spec, running};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::Client;
use sha2::{Digest, Sha256, Sha512};
use std::fs::File;
use std::future::Future;
use std::io::{Read, Seek, Write};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use xingmang_storage::tools;

const INVALID: &str = "安装包大小或 SHA-512 校验值不符，请选择对应版本的完整官方包。";
const OFFLINE: &str = "无法读取安装包，请检查文件或网络后重试。";
pub(super) const SAVE: &str = "无法写入临时文件，请检查空间和文件权限。";

pub(super) fn download(
    source: Option<&Path>,
    temp_root: &Path,
    spec: &Spec,
    cancel: &AtomicBool,
    tick: &mut dyn FnMut(u64),
) -> Result<File> {
    running(cancel)?;
    let file = tempfile::tempfile_in(temp_root).map_err(|_| SAVE)?;
    if let Some(path) = source {
        let input = tools::open_source(path)?;
        if input.metadata().map_err(|_| OFFLINE)?.len() != spec.bytes {
            return Err(INVALID);
        }
        return copy(input, file, spec, cancel, tick);
    }
    Err("未指定本地安装包。")
}

pub(super) fn run<T>(cancel: &AtomicBool, future: impl Future<Output = Result<T>>) -> Result<T> {
    running(cancel)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| OFFLINE)?;
    let result = runtime.block_on(wait_for_transfer(cancel, future));
    runtime.shutdown_timeout(Duration::from_millis(200));
    result
}

async fn wait_for_transfer<T>(
    cancel: &AtomicBool,
    future: impl Future<Output = Result<T>>,
) -> Result<T> {
    let mut future = std::pin::pin!(future);
    loop {
        running(cancel)?;
        // Timeouts borrow the same pinned request. They never issue another GET.
        if let Ok(result) = tokio::time::timeout(Duration::from_millis(120), future.as_mut()).await
        {
            running(cancel)?;
            return result;
        }
    }
}

pub(super) const DENIED: &str = "临时下载地址已失效。";
const BAD_SOURCE: &str = "下载源没有返回完整的安装包，已保留当前版本。";
const NO_TRUST: &str = "下载地址与本次选择的安装包不一致。";

fn url_for_request(raw: &str) -> Result<reqwest::Url> {
    let url = reqwest::Url::parse(raw).map_err(|_| NO_TRUST)?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || url.port().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || raw != url.as_str()
    {
        return Err(NO_TRUST);
    }
    Ok(url)
}

/// Inputs are private to the installer: fixed origin, validated ticket or a
/// pinned registry URL. Never return a service error or URL to a log or user.
async fn get(raw: &str, budget: Duration, accept: &'static str) -> Result<reqwest::Response> {
    let url = url_for_request(raw)?;
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .connect_timeout(Duration::from_secs(15).min(budget))
        .timeout(budget)
        .build()
        .map_err(|_| OFFLINE)?;
    let response = client
        .get(url.clone())
        .header(reqwest::header::ACCEPT, accept)
        .header(reqwest::header::CACHE_CONTROL, "no-cache")
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(|_| OFFLINE)?;
    if response.url() != &url {
        return Err(NO_TRUST);
    }
    Ok(response)
}

fn redirect<'a>(response: &'a reqwest::Response, allowed: &[&str]) -> Result<&'a str> {
    if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
        return Err(NO_TRUST);
    }
    let value = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|s| s.to_str().ok())
        .ok_or(NO_TRUST)?;
    allowed_redirect(value, allowed)
}

fn allowed_redirect<'a>(value: &'a str, allowed: &[&str]) -> Result<&'a str> {
    if !allowed.contains(&value) {
        return Err(NO_TRUST);
    }
    url_for_request(value)?;
    Ok(value)
}

async fn body(mut response: reqwest::Response, max: usize) -> Result<Vec<u8>> {
    if response.status() != reqwest::StatusCode::OK
        || response.content_length().is_some_and(|n| n > max as u64)
    {
        return Err(OFFLINE);
    }
    let mut data = Vec::new();
    while let Some(bytes) = response.chunk().await.map_err(|_| OFFLINE)? {
        if bytes.len() > max - data.len() {
            return Err(OFFLINE);
        }
        data.extend_from_slice(&bytes);
    }
    Ok(data)
}

/// Query manufacturer version metadata only. Construct the request here so
/// that callers cannot turn a manifest lookup into an arbitrary package fetch.
pub fn desktop_release(
    target: crate::desktop_sources::Target,
    os_version: Option<&str>,
    request_id: Option<&str>,
    cancel: &AtomicBool,
) -> Result<crate::desktop_sources::Release> {
    let mut req = target.official(os_version, request_id)?;
    if req.kind != crate::desktop_sources::Resource::Manifest {
        return Err("厂商未提供可单独查询的版本清单。");
    }
    let budget = Duration::from_secs(req.timeout_secs);
    let max = usize::try_from(req.max_bytes).map_err(|_| OFFLINE)?;
    run(cancel, async {
        let reply = tokio::time::timeout(budget, async {
            loop {
                let response = get(req.url(), budget, "*/*").await?;
                let mut locations = response.headers().get_all(reqwest::header::LOCATION).iter();
                let location = locations
                    .next()
                    .map(|v| v.to_str().map_err(|_| NO_TRUST))
                    .transpose()?;
                if locations.next().is_some() {
                    return Err(NO_TRUST);
                }
                if !req.response(
                    response.status().as_u16(),
                    Some(response.url().as_str()),
                    location,
                )? {
                    return body(response, max).await;
                }
            }
        })
        .await
        .map_err(|_| OFFLINE)??;
        target.parse_official(&reply, os_version)
    })
}

pub(super) async fn metadata(
    raw: &str,
    max: usize,
    budget: Duration,
    accept: &'static str,
) -> Result<Vec<u8>> {
    body(get(raw, budget, accept).await?, max).await
}

pub(super) async fn stable(urls: [&'static str; 2], start: usize) -> Result<(Vec<u8>, usize)> {
    let mut next = start;
    for step in 0..=2 {
        let response = get(urls[next], Duration::from_secs(6), "text/plain").await?;
        if response.status().is_redirection() {
            if step == 2 {
                return Err(NO_TRUST);
            }
            let url = redirect(&response, &urls)?;
            next = usize::from(url == urls[1]);
        } else {
            return Ok((body(response, 1024).await?, next));
        }
    }
    Err(NO_TRUST)
}

/// Only the pinned mirror path may have one CDN hop. A ticket never
/// follows a redirect and its query cannot reach a second origin.
pub(super) struct Remote<'a> {
    pub url: &'a str,
    pub cdn: Option<&'a str>,
    pub sha256: Option<&'a str>,
}

pub(super) async fn fetch(
    source: Remote<'_>,
    root: &Path,
    spec: &Spec,
    cancel: &AtomicBool,
    tick: &mut dyn FnMut(u64),
) -> Result<File> {
    running(cancel)?;
    let budget = Duration::from_secs(300);
    let mut response = get(source.url, budget, "*/*").await?;
    if let Some(cdn) = source.cdn
        && response.status().is_redirection()
    {
        redirect(&response, &[cdn])?;
        drop(response);
        response = get(cdn, budget, "*/*").await?;
    }
    if response.status() == reqwest::StatusCode::FORBIDDEN {
        return Err(DENIED);
    }
    if response.status() != reqwest::StatusCode::OK {
        return Err(BAD_SOURCE);
    }
    if response
        .content_length()
        .is_some_and(|len| len != spec.bytes)
    {
        return Err(INVALID);
    }
    running(cancel)?;
    let mut out = Sink::new(tempfile::tempfile_in(root).map_err(|_| SAVE)?, spec)?;
    let mut bucket_hash = source.sha256.map(|_| Sha256::new());
    loop {
        let block = tokio::time::timeout(Duration::from_secs(30), response.chunk())
            .await
            .map_err(|_| "下载长时间没有进度。")?
            .map_err(|_| OFFLINE)?;
        let Some(bytes) = block else { break };
        running(cancel)?;
        if let Some(h) = bucket_hash.as_mut() {
            h.update(&bytes);
        }
        tick(out.push(&bytes)?);
    }
    running(cancel)?;
    if let (Some(hash), Some(expected)) = (bucket_hash, source.sha256)
        && !same_hex(&hash.finalize(), expected)
    {
        return Err(INVALID);
    }
    out.finish()
}

pub(super) fn same_hex(bytes: &[u8], hex: &str) -> bool {
    hex.len() == bytes.len() * 2
        && hex
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .zip(bytes)
            .all(|(pair, byte)| {
                pair.iter().all(u8::is_ascii_hexdigit)
                    && std::str::from_utf8(pair)
                        .ok()
                        .and_then(|z| u8::from_str_radix(z, 16).ok())
                        == Some(*byte)
            })
}

struct Sink {
    file: File,
    hash: Sha512,
    expected: Vec<u8>,
    length: u64,
    total: u64,
}

impl Sink {
    fn new(file: File, spec: &Spec) -> Result<Self> {
        if !(1..=spec.limit()).contains(&spec.bytes) {
            return Err(INVALID);
        }
        let expected = STANDARD
            .decode(spec.integrity.strip_prefix("sha512-").ok_or(INVALID)?)
            .map_err(|_| INVALID)?;
        if expected.len() != 64 {
            return Err(INVALID);
        }
        Ok(Self {
            file,
            hash: Sha512::new(),
            expected,
            length: spec.bytes,
            total: 0,
        })
    }

    fn push(&mut self, bytes: &[u8]) -> Result<u64> {
        if bytes.len() as u64 > self.length - self.total {
            return Err(INVALID);
        }
        self.hash.update(bytes);
        self.file.write_all(bytes).map_err(|_| SAVE)?;
        self.total += bytes.len() as u64;
        Ok(self.total)
    }

    fn finish(mut self) -> Result<File> {
        if self.total != self.length || self.hash.finalize().as_slice() != self.expected {
            return Err(INVALID);
        }
        self.file.rewind().map_err(|_| SAVE)?;
        Ok(self.file)
    }
}

fn copy(
    mut from: impl Read,
    file: File,
    spec: &Spec,
    cancel: &AtomicBool,
    tick: &mut dyn FnMut(u64),
) -> Result<File> {
    let mut out = Sink::new(file, spec)?;
    let mut buffer = vec![0; 128 * 1024];
    loop {
        running(cancel)?;
        let n = from.read(&mut buffer).map_err(|_| OFFLINE)?;
        if n == 0 {
            break;
        }
        tick(out.push(&buffer[..n])?);
    }
    running(cancel)?;
    out.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tool;

    #[test]
    fn redirects_are_only_for_the_exact_expected_artifact() {
        let expected = "https://cdn.npmmirror.com/packages/tool.tgz";
        assert_eq!(allowed_redirect(expected, &[expected]), Ok(expected));
        for target in [
            "https://cdn.npmmirror.com.test.invalid/packages/tool.tgz",
            "https://cdn.npmmirror.com/packages/other.tgz",
            "https://cdn.npmmirror.com/packages/tool.tgz?next=1",
            "https://cdn.npmmirror.com/packages/tool.tgz#fragment",
            "https://cdn.npmmirror.com/packages/../packages/tool.tgz",
        ] {
            assert!(allowed_redirect(target, &[expected]).is_err());
        }
    }

    #[test]
    fn cancellation_releases_a_stalled_request_without_restarting_it() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let stop = AtomicBool::new(false);
        let starts = std::cell::Cell::new(0);
        let slow = async {
            starts.set(starts.get() + 1);
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            std::future::pending::<Result<()>>().await
        };
        let outcome = rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), wait_for_transfer(&stop, slow)).await
        });
        assert_eq!(outcome.unwrap(), Err(crate::CANCELLED));
        assert_eq!(starts.get(), 1);
    }

    #[test]
    fn a_response_spanning_multiple_polls_completes_only_once() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let starts = std::cell::Cell::new(0);
        let task = async {
            starts.set(starts.get() + 1);
            tokio::time::sleep(Duration::from_millis(255)).await;
            Ok(15)
        };
        assert_eq!(
            rt.block_on(wait_for_transfer(&AtomicBool::new(false), task)),
            Ok(15)
        );
        assert_eq!(starts.get(), 1);
    }

    #[test]
    fn size_corruption_missing_bytes_and_cancellation_abort_before_extract() {
        let mut spec = Spec::for_platform(Tool::Codex, "windows", "x86_64").unwrap();
        spec.bytes = 3;
        spec.integrity = "sha512-3a81oZNherrMQXNJriBBMRLm+k6JqX6iCp7u5ktV05ohkpkqJ0/BqDa6PCOj/uu9RU1EI2Q86A4qmslPpUyknw==";
        let go = |b: &[u8], stop: bool| {
            let out = tempfile::tempfile().unwrap();
            copy(b, out, &spec, &AtomicBool::new(stop), &mut |_| {})
        };
        let mut file = go(b"abc", false).unwrap();
        let mut contents = Vec::new();
        file.read_to_end(&mut contents).unwrap();
        assert_eq!(contents, b"abc");
        for data in [b"abcd".as_slice(), b"ab", b"abd"] {
            assert!(go(data, false).is_err());
        }
        assert!(go(b"abc", true).is_err());
    }
}
