//! Stage a manufacturer package for inspection. The caller supplies neither
//! the URL nor an output filename. Nothing from the archive is executed.
use super::{BAD_SOURCE, NO_TRUST, OFFLINE, SAVE, get, run, same_hex};
use crate::desktop_sources::{Identity, PACKAGE_IDLE_TIMEOUT_SECS, Request, Resource, Target};
use crate::{Result, running};
use sha2::{Digest, Sha256, Sha512};
use std::{
    fs::{File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};
use tempfile::{Builder, TempDir};
use tokio::time::timeout;
use xingmang_storage::tools;

pub struct DesktopArchive {
    work: TempDir,
    target: Target,
    sha512: Option<String>,
    package: PathBuf,
    pub version: Option<String>,
    pub bytes: u64,
    pub sha256: [u8; 32],
}
impl DesktopArchive {
    pub fn target(&self) -> Target {
        self.target
    }
    pub fn sha512(&self) -> Option<&str> {
        self.sha512.as_deref()
    }
    pub fn path(&self) -> &Path {
        &self.package
    }
    pub fn directory(&self) -> &Path {
        self.work.path()
    }
    pub fn close(self) -> Result<()> {
        self.work
            .close()
            .map_err(|_| "临时目录清理失败，文件可能正在被占用。")
    }
}

// Reuse the same bounded, one-hop redirect policy for metadata and installers.
pub(super) async fn response(req: &mut Request) -> Result<reqwest::Response> {
    let budget = Duration::from_secs(req.timeout_secs);
    timeout(budget, async {
        loop {
            // Only headers consume the short budget. Control the body separately.
            let lifetime = if req.kind == Resource::Manifest {
                budget
            } else {
                Duration::from_secs(1200)
            };
            let response = get(req.url(), lifetime, "*/*").await?;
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
                return Ok(response);
            }
        }
    })
    .await
    .map_err(|_| OFFLINE)?
}

const INVALID: &str = "桌面安装包与厂商版本清单不一致。";
struct Sink {
    file: File,
    bytes: u64,
    expected: u64,
    sha: Sha256,
    large: Option<Sha512>,
}
impl Sink {
    fn push(&mut self, chunk: &[u8]) -> Result<()> {
        let next = self
            .bytes
            .checked_add(chunk.len() as u64)
            .filter(|n| *n <= self.expected)
            .ok_or(INVALID)?;
        self.file.write_all(chunk).map_err(|_| SAVE)?;
        self.sha.update(chunk);
        if let Some(hash) = self.large.as_mut() {
            hash.update(chunk);
        }
        self.bytes = next;
        Ok(())
    }
    fn finish(mut self, hash: Option<&str>, large: Option<&str>) -> Result<[u8; 32]> {
        let digest: [u8; 32] = self.sha.finalize().into();
        if self.bytes != self.expected
            || hash.is_some_and(|expected| !same_hex(&digest, expected))
            || !match (self.large, large) {
                (None, None) => true,
                (Some(hash), Some(expected)) => same_hex(&hash.finalize(), expected),
                _ => false,
            }
        {
            return Err(INVALID);
        }
        self.file.flush().map_err(|_| SAVE)?;
        self.file.sync_all().map_err(|_| SAVE)?;
        Ok(digest)
    }
}

pub fn download_desktop(
    target: Target,
    macos: Option<&str>,
    request_id: Option<&str>,
    staging: &Path,
    cancel: &AtomicBool,
    mut tick: impl FnMut(u64, u64),
) -> Result<DesktopArchive> {
    running(cancel)?;
    tools::check_directory(staging)?;
    let request = target.official(macos, request_id)?;
    let (mut package, version, sha256, sha512) = match request.kind {
        Resource::Manifest => {
            let release = super::desktop_release(target, macos, request_id, cancel)?;
            (
                release.package,
                Some(release.version),
                release.sha256,
                release.sha512,
            )
        }
        Resource::Package => (request, None, None, None),
    };
    let (prefix, name, extra) = match target.identity() {
        Identity::GoogleNsis { .. } => ("xm-desktop-", "setup.exe", 0),
        Identity::CodexMsix { .. } | Identity::ClaudeMsix { .. } => {
            ("xm-desktop-", "package.msix", 0)
        }
        Identity::MacBundle { .. } => ("xm-mac-", "package.zip", 6_u64 * 1024 * 1024 * 1024),
    };
    crate::space::preflight_archive(staging, package.max_bytes.saturating_add(extra))?;
    let mut builder = Builder::new();
    builder.prefix(prefix);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let work = builder.tempdir_in(staging).map_err(|_| SAVE)?;
    tools::check_directory(work.path())?;
    let path = work.path().join(name);
    let (bytes, digest) = run(cancel, async {
        let mut stream = response(&mut package).await?;
        let mime = stream
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .map(|v| v.to_str().map_err(|_| BAD_SOURCE))
            .transpose()?
            .unwrap_or_default();
        let expected =
            package.package_length(stream.status().as_u16(), mime, stream.content_length())?;
        if stream.content_length().is_some_and(|n| n != expected)
            || stream
                .headers()
                .get(reqwest::header::CONTENT_ENCODING)
                .is_some_and(|v| !v.as_bytes().eq_ignore_ascii_case(b"identity"))
        {
            return Err(INVALID);
        }
        running(cancel)?;
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .map_err(|_| SAVE)?;
        let mut sink = Sink {
            file,
            bytes: 0,
            expected,
            sha: Sha256::new(),
            large: sha512.as_ref().map(|_| Sha512::new()),
        };
        tick(0, expected);
        let idle = Duration::from_secs(PACKAGE_IDLE_TIMEOUT_SECS);
        loop {
            let block = timeout(idle, stream.chunk())
                .await
                .map_err(|_| OFFLINE)?
                .map_err(|_| OFFLINE)?;
            let Some(chunk) = block else { break };
            running(cancel)?;
            sink.push(&chunk)?;
            tick(sink.bytes, expected);
        }
        running(cancel)?;
        tools::same_file(&path, &sink.file)?;
        Ok((
            sink.bytes,
            sink.finish(sha256.as_deref(), sha512.as_deref())?,
        ))
    })?;
    Ok(DesktopArchive {
        work,
        target,
        sha512,
        package: path,
        version,
        bytes,
        sha256: digest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sink() -> Sink {
        Sink {
            file: tempfile::tempfile().unwrap(),
            bytes: 0,
            expected: 3,
            sha: Sha256::new(),
            large: Some(Sha512::new()),
        }
    }
    #[test]
    fn reject_truncated_extended_or_wrong_release_before_inspection() {
        let mut truncated = sink();
        truncated.push(b"ab").unwrap();
        assert_eq!(truncated.finish(None, None), Err(INVALID));
        let mut extra = sink();
        assert_eq!(extra.push(b"abcd"), Err(INVALID));
        assert_eq!(extra.file.metadata().unwrap().len(), 0);
        let mut wrong = sink();
        wrong.push(b"abc").unwrap();
        assert_eq!(wrong.finish(None, Some("zero")), Err(INVALID));
        let mut mismatch = sink();
        mismatch.push(b"abc").unwrap();
        assert_eq!(mismatch.finish(None, None), Err(INVALID));
    }
    #[test]
    fn complete_release_matches_both_digests() {
        let mut valid = sink();
        valid.push(b"ab").unwrap();
        valid.push(b"c").unwrap();
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let small = Sha256::digest(b"abc");
        let big = Sha512::digest(b"abc");
        let result = valid.finish(Some(&hex(&small)), Some(&hex(&big))).unwrap();
        assert_eq!(&result[..], &small[..]);
    }
    #[test]
    fn cancellation_before_start_leaves_staging_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let t = Target::new(crate::Tool::CodexDesktop, "windows", "x64").unwrap();
        let stopped = AtomicBool::new(true);
        assert!(matches!(
            download_desktop(t, None, None, dir.path(), &stopped, |_, _| panic!()),
            Err(crate::CANCELLED)
        ));
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
}
