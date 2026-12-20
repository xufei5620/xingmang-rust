//! No redirects, package scripts, registry overrides, or credentials.
//! The same byte limit and pinned SHA-512 apply to local and network input.
use crate::{Result, Spec, running};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use reqwest::Client;
use sha2::{Digest, Sha512};
use std::fs::File;
use std::future::Future;
use std::io::{Read, Seek, Write};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use xingmang_storage::tools;

const INVALID: &str = "安装包大小或 SHA-512 校验值不符，请选择对应版本的完整官方包。";
const OFFLINE: &str = "无法读取安装包，请检查文件或网络后重试。";
const SAVE: &str = "无法写入临时文件，请检查空间和文件权限。";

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
    let url = reqwest::Url::parse(spec.url).map_err(|_| INVALID)?;
    if url.scheme() != "https"
        || url.host_str() != Some(spec.origin())
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(INVALID);
    }
    // One short-lived runtime per install. Poll cancellation even if DNS,
    // the first response, or a subsequent body chunk never makes progress.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| OFFLINE)?;
    let result = runtime.block_on(wait_for_transfer(
        cancel,
        fetch(url, file, spec, cancel, tick),
    ));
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

async fn fetch(
    url: reqwest::Url,
    file: File,
    spec: &Spec,
    cancel: &AtomicBool,
    tick: &mut dyn FnMut(u64),
) -> Result<File> {
    let mut out = Sink::new(file, spec)?;
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|_| OFFLINE)?;
    let mut response = client
        .get(url.clone())
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(|_| OFFLINE)?;
    if response.status() != reqwest::StatusCode::OK || response.url() != &url {
        return Err("官方源未返回完整安装包，可稍后重试或选择本地包。");
    }
    if response
        .content_length()
        .is_some_and(|len| len != spec.bytes)
    {
        return Err(INVALID);
    }
    while let Some(block) = response.chunk().await.map_err(|_| OFFLINE)? {
        running(cancel)?;
        tick(out.push(&block)?);
    }
    running(cancel)?;
    out.finish()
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
