//! Windows desktop installation, scoped to one job in the installation queue.
//! Only the attempt's private TempDir belongs to this module. The native host
//! owns platform discovery, signature inspection, deployment and profile IO.

use sha2::{Digest, Sha256, Sha512};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use tempfile::{Builder, TempDir};
use xingmang_cli_config::post_install as post;
use xingmang_distribution::{
    desktop_sources::{
        BUCKET_INDEX_TIMEOUT_SECS, Failure, Identity, PACKAGE_IDLE_TIMEOUT_SECS, Plan, Release,
        Request, Resource, Source, Target, Winget,
    },
    tickets::{self, Reply},
};
use xingmang_install_core::{Block, Mode, Operation, Policy};
use xingmang_storage::tools::check_directory;
use xingmang_tool_planner::Tool;

pub type Result<T> = std::result::Result<T, Failure>;

pub struct Environment {
    pub os: &'static str,
    pub hardware_arch: &'static str,
    pub elevated: bool,
    /// Private ACL, no reparse components, held stable for the whole job.
    pub staging: PathBuf,
    pub install_generation: u64,
}

pub use xingmang_distribution::desktop_sources::Msix;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Nsis {
    pub auth: bool,
    pub subject: [String; 5],
    pub issuer: [String; 2],
    pub arch: String,
    pub version: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Evidence {
    Msix(Msix),
    Nsis(Nsis),
    /// A trusted, unpackaged Claude.exe can be found after winget. It is
    /// never an acceptable replacement for a downloaded MSIX.
    ClaudeExe {
        version: String,
        signer: String,
        auth: bool,
    },
}

impl Evidence {
    pub(crate) fn version(&self) -> &str {
        match self {
            Self::Msix(m) => &m.version,
            Self::Nsis(n) => &n.version,
            Self::ClaudeExe { version, .. } => version,
        }
    }
}

// Ticket URLs and transport bodies must never appear in a report or log.
pub struct Hop<'a> {
    pub url: &'a str,
    pub kind: Resource,
    pub max_bytes: u64,
    pub timeout_secs: u64,
}

pub struct Response {
    pub status: u16,
    pub url: String,
    pub location: Option<String>,
    pub date_unix: Option<i64>,
    pub content_type: String,
    pub length: Option<u64>,
    pub body: Box<dyn Read>,
}

pub struct Package<'a> {
    pub target: Target,
    pub path: &'a Path,
    pub bytes: u64,
    pub sha256: [u8; 32],
    pub version: &'a str,
    pub previous: Option<&'a str>,
}

/// One trusted, same-user queue job. All evidence and paths are local host
/// results, never UI parameters. Check the owner, ACLs and disk budget first.
pub trait Host: post::Host {
    fn environment(&self) -> Result<Environment>;
    fn session(&self) -> (Policy, Option<post::Scope>);
    fn cancelled(&self) -> bool;
    fn now_ms(&self) -> i64;
    /// One manual hop only, no ambient credentials, cookies or redirects.
    /// Enforce header size/deadline, stream idle timeout and cancellation.
    fn fetch(&mut self, hop: Hop<'_>) -> Result<Response>;
    fn ticket(&mut self, key: &str, renew: bool, scope: post::Scope) -> Result<Reply>;
    /// Create one private, exclusive ordinary file. Reject links and aliases.
    fn create_archive(&mut self, path: &Path) -> Result<Box<dyn Write>>;
    /// Return the evidence and SHA-256 of the SAME ordinary file. Recheck its
    /// identity, length, single link and signature under a deny-write lock.
    fn inspect(&mut self, target: Target, path: &Path, bytes: u64) -> Result<(Evidence, [u8; 32])>;
    /// Missing means confirmed absent. Ambiguous occupants, unreadable or
    /// untrusted locations, invalid live executables and stale probes are errors.
    fn probe(&mut self, target: Target) -> Result<Option<Evidence>>;
    fn trusted_winget(&self, source: Winget) -> bool;
    /// Only the verified Microsoft App Installer, fixed argv, clean environment,
    /// bounded output. Return every process exit code, including nonzero ones.
    fn add_winget(
        &mut self,
        source: Winget,
        argv: &[&str],
        timeout_secs: u64,
        previous: Option<&str>,
    ) -> Result<i32>;
    /// Both deployment methods must recheck the occupant and seal cancellation
    /// before mutation. Rehash this file under lock immediately before use.
    /// Enforce AppX signing for MSIX or same-user /S for Google's NSIS only.
    /// Return after all children have exited and handles have been released.
    fn deploy(&mut self, package: Package<'_>) -> Result<()>;
    /// Fresh profile state tied to the verified installation and job generation.
    fn snapshot(&mut self, tool: Tool) -> post::Snapshot;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Install {
    Installed,
    Updated,
    Unchanged,
    Blocked(Block),
    Cancelled,
    Failed(Failure),
}

#[derive(Debug)]
pub struct Report {
    pub tool: Tool,
    pub install: Install,
    pub source: Option<Source>,
    pub version: Option<String>,
    pub association: Option<post::Report>,
}

impl Report {
    pub fn message(&self) -> &'static str {
        if let Some(report) = &self.association {
            return report.message();
        }
        match self.install {
            Install::Blocked(Block::SignIn) => "请先登录账号。",
            Install::Blocked(Block::Recharge) => "当前账号余额不足，请先充值。",
            Install::Blocked(Block::WaitForSession) => "正在恢复登录，请稍后重试。",
            Install::Blocked(Block::Unsupported) => "当前系统或处理器不支持此桌面应用。",
            Install::Blocked(_) => "当前暂时无法安装工具。",
            Install::Cancelled => "已取消安装。",
            Install::Unchanged => "已保留现有版本，未替换应用。",
            Install::Failed(Failure::PermissionDenied) => "请以普通用户身份运行并检查安装权限。",
            Install::Failed(Failure::DiskFull) => "磁盘空间不足，未完成安装。",
            Install::Failed(Failure::FirewallOff) => "请启用 Windows 防火墙后重试。",
            Install::Failed(Failure::InvalidSignature) => "桌面安装包未通过校验，未写入配置。",
            Install::Failed(_) => "未能确认桌面应用安装成功，未写入配置。",
            Install::Installed => "已安装。",
            Install::Updated => "已更新。",
        }
    }
}

pub fn windows_target(tool: Tool, os: &str, hardware_arch: &str) -> Option<Target> {
    let target = Target::new(tool, os, hardware_arch)?;
    (!matches!(target.identity(), Identity::MacBundle { .. })).then_some(target)
}

fn active(host: &impl Host) -> Result<()> {
    if host.cancelled() {
        return Err(Failure::Cancelled);
    }
    Ok(())
}

fn staging_error(error: std::io::Error) -> Failure {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Failure::DiskFull,
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => Failure::PermissionDenied,
        _ => Failure::InstallRejected,
    }
}

fn follow(host: &mut impl Host, request: &mut Request) -> Result<Response> {
    loop {
        active(host)?;
        let response = host.fetch(Hop {
            url: request.url(),
            kind: request.kind,
            max_bytes: request.max_bytes,
            timeout_secs: request.timeout_secs,
        })?;
        active(host)?;
        if response.url != request.url() {
            return Err(Failure::Unavailable);
        }
        if request
            .response(
                response.status,
                Some(&response.url),
                response.location.as_deref(),
            )
            .map_err(|_| Failure::Unavailable)?
        {
            continue;
        }
        if response.status != 200 {
            return Err(Failure::Unavailable);
        }
        return Ok(response);
    }
}

fn manifest(response: Response, limit: u64) -> Result<Vec<u8>> {
    if response.length.is_some_and(|n| n > limit) {
        return Err(Failure::Unavailable);
    }
    let mut bytes = Vec::new();
    response
        .body
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::Unavailable)?;
    let size = bytes.len() as u64;
    if size == 0 || size > limit || response.length.is_some_and(|n| n != size) {
        return Err(Failure::Unavailable);
    }
    Ok(bytes)
}

struct Download {
    version: Option<String>,
    bytes: u64,
    sha256: Option<String>,
    sha512: Option<String>,
    body: Box<dyn Read>,
}

struct Staged {
    _work: TempDir,
    path: PathBuf,
    bytes: u64,
    sha256: [u8; 32],
    version: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn write_archive(host: &mut impl Host, file: &mut Download, path: &Path) -> Result<[u8; 32]> {
    let mut writer = host.create_archive(path)?;
    let mut sha256 = Sha256::new();
    let mut sha512 = file.sha512.as_ref().map(|_| Sha512::new());
    let mut left = file.bytes;
    let mut buf = [0; 64 * 1024];
    loop {
        active(host)?;
        let limit = (left + 1).min(buf.len() as u64) as usize;
        let count = file
            .body
            .read(&mut buf[..limit])
            .map_err(|_| Failure::Unavailable)?;
        if count == 0 {
            break;
        }
        left = left
            .checked_sub(count as u64)
            .ok_or(Failure::InvalidSignature)?;
        let chunk = &buf[..count];
        writer.write_all(chunk).map_err(staging_error)?;
        sha256.update(chunk);
        if let Some(hash) = &mut sha512 {
            hash.update(chunk);
        }
    }
    writer.flush().map_err(staging_error)?;
    let digest: [u8; 32] = sha256.finalize().into();
    if left != 0
        || file
            .sha256
            .as_ref()
            .is_some_and(|expected| *expected != hex(&digest))
        || sha512.map(|h| hex(&h.finalize())) != file.sha512
    {
        return Err(Failure::InvalidSignature);
    }
    active(host)?;
    Ok(digest)
}

// The same comparison covers AppX's four numeric components and Google's
// three-component product version. Never order those strings lexically.
fn numeric(version: &str, count: usize) -> Option<[u64; 4]> {
    let mut parts = version.split('.');
    let mut result = [0; 4];
    for n in result.iter_mut().take(count) {
        let part = parts.next()?;
        if part.is_empty() || part.len() > 4096 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *n = part.parse().ok()?;
    }
    parts.next().is_none().then_some(result)
}

struct Job {
    tool: Tool,
    target: Target,
    env: Environment,
    scope: post::Scope,
    bucket_version: Option<String>,
    official_release: Option<Release>,
}

pub(crate) fn accepts(
    target: Target,
    hardware_arch: &str,
    evidence: &Evidence,
    source: Option<Source>,
    expected: Option<&str>,
) -> bool {
    match (target.identity(), evidence) {
        (Identity::CodexMsix { .. } | Identity::ClaudeMsix { .. }, Evidence::Msix(m)) => target
            .accepts_msix(
                source.unwrap_or(Source::Official),
                if source.is_none() {
                    Some(&m.version)
                } else {
                    expected
                },
                &m.evidence(),
            ),
        (Identity::GoogleNsis { subject, issuer }, Evidence::Nsis(n)) => {
            let arch = match hardware_arch {
                "x86_64" => "x64",
                "aarch64" => "arm64",
                other => other,
            };
            n.auth
                && n.arch.eq_ignore_ascii_case(arch)
                && numeric(&n.version, 3).is_some()
                && expected.is_none_or(|v| v == n.version)
                && n.subject
                    .iter()
                    .zip(subject)
                    .chain(n.issuer.iter().zip(issuer))
                    .all(|(got, pinned)| got.eq_ignore_ascii_case(pinned))
        }
        (
            Identity::ClaudeMsix { signer, .. },
            Evidence::ClaudeExe {
                version,
                signer: got,
                auth,
            },
        ) => {
            source.is_none()
                && *auth
                && got == signer
                && (numeric(version, 3).is_some() || numeric(version, 4).is_some())
        }
        _ => false,
    }
}

impl Job {
    fn current(&self, host: &mut impl Host) -> Result<Option<Evidence>> {
        let found = host.probe(self.target)?;
        if found
            .as_ref()
            .is_some_and(|e| !accepts(self.target, self.env.hardware_arch, e, None, None))
        {
            return Err(Failure::InvalidSignature);
        }
        Ok(found)
    }

    fn newer(&self, version: &str, old: &str) -> bool {
        let parts = if self.tool == Tool::AntigravityDesktop {
            3
        } else {
            4
        };
        matches!((numeric(version, parts), numeric(old, parts)), (Some(a), Some(b)) if a > b)
    }

    fn stage(&self, host: &mut impl Host, source: Source, mut file: Download) -> Result<Staged> {
        active(host)?;
        check_directory(&self.env.staging).map_err(|_| Failure::PermissionDenied)?;
        let work = Builder::new()
            .prefix("xm-desktop-")
            .tempdir_in(&self.env.staging)
            .map_err(staging_error)?;
        check_directory(work.path()).map_err(|_| Failure::PermissionDenied)?;
        let name = if self.tool == Tool::AntigravityDesktop {
            "setup.exe"
        } else {
            "package.msix"
        };
        let path = work.path().join(name);
        let sha256 = write_archive(host, &mut file, &path)?;
        let (evidence, actual) = host.inspect(self.target, &path, file.bytes)?;
        active(host)?;
        if actual != sha256
            || !accepts(
                self.target,
                self.env.hardware_arch,
                &evidence,
                Some(source),
                file.version.as_deref(),
            )
        {
            return Err(Failure::InvalidSignature);
        }
        Ok(Staged {
            _work: work,
            path,
            bytes: file.bytes,
            sha256,
            version: evidence.version().to_owned(),
        })
    }
}

impl Job {
    fn bucket_scope(&self, host: &impl Host) -> Result<()> {
        active(host)?;
        let (policy, scope) = host.session();
        if !policy.allows_bucket() || scope != Some(self.scope) {
            return Err(Failure::Unavailable);
        }
        Ok(())
    }

    fn bucket(&mut self, host: &mut impl Host, plan: &Plan, old: Option<&str>) -> Result<Download> {
        self.bucket_scope(host)?;
        let index = self.target.bucket_index();
        let limit = index.max_bytes as u64;
        let response = host.fetch(Hop {
            url: &index.url,
            kind: Resource::Manifest,
            max_bytes: limit,
            timeout_secs: BUCKET_INDEX_TIMEOUT_SECS,
        })?;
        self.bucket_scope(host)?;
        if response.status != 200 || response.url != index.url || response.location.is_some() {
            return Err(Failure::Unavailable);
        }
        let now = response
            .date_unix
            .unwrap_or_else(|| host.now_ms().div_euclid(1000));
        let entry = self
            .target
            .parse_bucket(&manifest(response, limit)?, now)
            .map_err(|_| Failure::Unavailable)?;
        self.bucket_version = Some(entry.artifact.version.clone());
        if entry.stale && plan.current() == Some(Source::Bucket) {
            return Err(Failure::StaleIndex);
        }
        let file = &entry.artifact;
        if !entry.eligible(plan, old) || old.is_some_and(|v| !self.newer(&file.version, v)) {
            return Err(Failure::NotNewer);
        }
        let key = tickets::object_key(file).map_err(|_| Failure::Unavailable)?;
        for attempt in 0..=2 {
            self.bucket_scope(host)?;
            let ticket = host.ticket(key, attempt != 0, self.scope)?;
            self.bucket_scope(host)?;
            let url = match &ticket {
                Reply::Issued(t)
                    if t.expires_at_ms() > host.now_ms()
                        && t.url().as_str().split_once('?').map(|s| s.0)
                            == Some(file.url.as_str()) =>
                {
                    t.url().as_str()
                }
                Reply::Unavailable(_) if attempt == 0 => file.url.as_str(),
                _ => return Err(Failure::Unavailable),
            };
            let response = host.fetch(Hop {
                url,
                kind: Resource::Package,
                max_bytes: file.bytes,
                timeout_secs: PACKAGE_IDLE_TIMEOUT_SECS,
            })?;
            self.bucket_scope(host)?;
            if response.url != url || response.location.is_some() {
                return Err(Failure::Unavailable);
            }
            if matches!(response.status, 401 | 403) && matches!(ticket, Reply::Issued(_)) {
                continue;
            }
            if response.status != 200 || response.length.is_some_and(|n| n != file.bytes) {
                return Err(Failure::Unavailable);
            }
            return Ok(Download {
                version: Some(file.version.clone()),
                bytes: file.bytes,
                sha256: Some(file.sha256.clone()),
                sha512: None,
                body: response.body,
            });
        }
        Err(Failure::Unavailable)
    }

    fn release(&self, host: &mut impl Host, mut feed: Request) -> Result<Release> {
        let response = follow(host, &mut feed)?;
        let body = manifest(response, feed.max_bytes)?;
        active(host)?;
        self.target
            .parse_official(&body, None)
            .map_err(|_| Failure::Unavailable)
    }

    fn official(&mut self, host: &mut impl Host, old: Option<&str>) -> Result<Download> {
        let request = self
            .target
            .official(None, None)
            .map_err(|_| Failure::Unavailable)?;
        let (mut package, version, sha512) = if request.kind == Resource::Manifest {
            let release = match self.official_release.take() {
                Some(release) => release,
                None => self.release(host, request)?,
            };
            if old.is_some_and(|v| !self.newer(&release.version, v)) {
                return Err(Failure::NotNewer);
            }
            (release.package, Some(release.version), release.sha512)
        } else {
            // Claude Windows returns a direct MSIX, not a version manifest.
            (request, None, None)
        };
        let response = follow(host, &mut package)?;
        let bytes = package
            .package_length(response.status, &response.content_type, response.length)
            .map_err(|_| Failure::Unavailable)?;
        Ok(Download {
            version,
            bytes,
            sha256: None,
            sha512,
            body: response.body,
        })
    }

    fn try_winget(
        &mut self,
        host: &mut impl Host,
        winget: Winget,
        old: Option<&str>,
    ) -> Result<()> {
        if old.is_some() && winget == Winget::MicrosoftStore {
            let feed = self
                .target
                .official(None, None)
                .map_err(|_| Failure::Unavailable)?;
            self.official_release = match self.release(host, feed) {
                Ok(release) => Some(release),
                Err(Failure::Unavailable) => None,
                Err(reason) => return Err(reason),
            };
        }
        // Include a valid but deferred bucket entry when picking the Store ceiling.
        let latest = self
            .official_release
            .as_ref()
            .map(|r| r.version.as_str())
            .into_iter()
            .chain(self.bucket_version.as_deref())
            .max_by_key(|v| numeric(v, 4));
        if !winget.should_try(old, latest) {
            return Err(Failure::NotNewer);
        }
        Ok(())
    }

    fn prepare(
        &mut self,
        host: &mut impl Host,
        plan: &Plan,
        source: Source,
        old: Option<&str>,
    ) -> Result<Method> {
        let file = match source {
            Source::Winget(winget) => {
                self.try_winget(host, winget, old)?;
                return Ok(Method::Winget(winget));
            }
            Source::Bucket | Source::StaleBucket => self.bucket(host, plan, old)?,
            Source::Official => self.official(host, old)?,
        };
        let package = self.stage(host, source, file)?;
        if old.is_some_and(|v| !self.newer(&package.version, v)) {
            return Err(Failure::NotNewer);
        }
        Ok(Method::Package(package))
    }
}

enum Method {
    Winget(Winget),
    Package(Staged),
}

impl Method {
    fn deploy(&self, host: &mut impl Host, target: Target, previous: Option<&str>) -> Result<()> {
        match self {
            Self::Winget(w) => {
                if !host.trusted_winget(*w) {
                    return Err(Failure::Unavailable);
                }
                // A nonzero exit can still leave the right app installed. A
                // transport or launch error, on the other hand, is not an exit.
                host.add_winget(*w, w.argv(), Winget::TIMEOUT_SECS, previous)?;
                Ok(())
            }
            Self::Package(file) => host.deploy(Package {
                target,
                path: &file.path,
                bytes: file.bytes,
                sha256: file.sha256,
                version: &file.version,
                previous,
            }),
        }
    }

    fn matches(&self, live: &Evidence) -> bool {
        match self {
            Self::Winget(_) => true,
            Self::Package(file) => {
                !matches!(live, Evidence::ClaudeExe { .. }) && live.version() == file.version
            }
        }
    }
}

impl Job {
    fn complete(
        &self,
        host: &mut impl Host,
        report: &mut Report,
        cancelled: bool,
        update: bool,
    ) -> Install {
        let request = post::Request {
            tool: self.tool,
            scope: Some(self.scope),
            install_generation: self.env.install_generation,
            outcome: if cancelled {
                post::Install::CancelledAfterInstall
            } else if update {
                post::Install::Updated
            } else {
                post::Install::Installed
            },
        };
        let mut snapshot = host.snapshot(self.tool);
        if host.session().1 != Some(self.scope) {
            snapshot.scope = None;
        }
        snapshot.cancelled |= host.cancelled();
        report.association = Some(post::finish(request, snapshot, host));
        if update {
            Install::Updated
        } else {
            Install::Installed
        }
    }

    fn run(&mut self, host: &mut impl Host, update: bool, report: &mut Report) -> Result<Install> {
        let before = self.current(host)?;
        active(host)?;
        let old = before.as_ref().map(Evidence::version);
        if update && old.is_none() {
            return Err(Failure::InstallRejected);
        }
        if old.is_some() && (!update || self.tool == Tool::ClaudeDesktop) {
            report.version = old.map(str::to_owned);
            return Ok(Install::Unchanged);
        }
        let winget = self.target.winget().is_some_and(|w| host.trusted_winget(w));
        let mut plan = self.target.plan(self.bucket_scope(host).is_ok(), winget);
        let mut previous_failure = None;
        while let Some(source) = plan.current() {
            active(host)?;
            let reason = match self.prepare(host, &plan, source, old) {
                Err(error) => error,
                Ok(method) => {
                    active(host)?;
                    // A different process may have changed the app during download.
                    if self.current(host)? != before {
                        return Err(Failure::InstallRejected);
                    }
                    active(host)?;
                    let result = method.deploy(host, self.target, old);
                    // Never retry a mutation unless we can prove the occupant is
                    // unchanged. Store exit codes alone do not establish success.
                    let after = self.current(host)?;
                    if after != before {
                        let live = after.ok_or(Failure::InstallRejected)?;
                        if !method.matches(&live)
                            || old.is_some_and(|v| !self.newer(live.version(), v))
                        {
                            return Err(Failure::InstallRejected);
                        }
                        let cancelled = match result {
                            Ok(()) => host.cancelled(),
                            Err(Failure::Cancelled) => true,
                            Err(error) => return Err(error),
                        };
                        drop(method);
                        report.source = Some(source);
                        report.version = Some(live.version().to_owned());
                        return Ok(self.complete(host, report, cancelled, update));
                    }
                    result.err().unwrap_or(Failure::InstallRejected)
                }
            };
            active(host)?;
            if reason != Failure::NotNewer && reason != Failure::StaleIndex {
                previous_failure = Some(reason);
            }
            if plan.failed(reason).is_none() {
                if reason == Failure::NotNewer && old.is_some() {
                    if self
                        .bucket_version
                        .as_deref()
                        .zip(old)
                        .is_some_and(|(v, old)| self.newer(v, old))
                        && let Some(failure) = previous_failure
                    {
                        return Err(failure);
                    }
                    if self.current(host)? != before {
                        return Err(Failure::InstallRejected);
                    }
                    report.version = old.map(str::to_owned);
                    return Ok(Install::Unchanged);
                }
                return Err(reason);
            }
        }
        Err(Failure::Unavailable)
    }
}

/// Install one selected desktop under the installation queue. A successful
/// installation is never replayed to fix a failed association or refresh.
#[must_use]
pub fn install(host: &mut impl Host, tool: Tool, update: bool) -> Report {
    let mut report = Report {
        tool,
        install: Install::Cancelled,
        source: None,
        version: None,
        association: None,
    };
    if host.cancelled() {
        return report;
    }
    let (policy, scope) = host.session();
    if let Err(reason) = policy.check(&Operation::Install {
        requested: None,
        mode: Mode::Native,
    }) {
        report.install = Install::Blocked(reason);
        return report;
    }
    let Some(scope) = scope else {
        report.install = Install::Blocked(Block::SignIn);
        return report;
    };
    let env = match host.environment() {
        Ok(env) => env,
        Err(reason) => {
            report.install = Install::from(reason);
            return report;
        }
    };
    let Some(target) = windows_target(tool, env.os, env.hardware_arch) else {
        report.install = Install::Blocked(Block::Unsupported);
        return report;
    };
    if env.elevated || !env.staging.is_absolute() {
        report.install = Install::Failed(Failure::PermissionDenied);
        return report;
    }
    let mut job = Job {
        tool,
        target,
        env,
        scope,
        bucket_version: None,
        official_release: None,
    };
    report.install = job
        .run(host, update, &mut report)
        .unwrap_or_else(Install::from);
    report
}

impl From<Failure> for Install {
    fn from(reason: Failure) -> Self {
        match reason {
            Failure::Cancelled => Self::Cancelled,
            _ => Self::Failed(reason),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::VecDeque;
    use std::io::{Cursor, repeat, sink};
    use xingmang_account_core::{AccountId, Realm};
    use xingmang_install_core::Eligibility;
    use xingmang_tool_planner::Tool::{AntigravityDesktop, ClaudeDesktop, CodexDesktop};

    const VERSION: &str = "26.1003.2.0";
    const OLD: &str = "26.999.9.0";
    const DN: &str = concat!(
        "CN=\"Anthropic, PBC\", O=\"Anthropic, PBC\", L=San Francisco, S=California, C=US, ",
        "SERIALNUMBER=4860621, OID.2.5.4.15=Private Organization, ",
        "OID.1.3.6.1.4.1.311.60.2.1.2=Delaware, OID.1.3.6.1.4.1.311.60.2.1.3=US"
    );
    const MSIX_SIZE: u64 = 10 * 1024 * 1024;
    const EXE_SIZE: u64 = 16 * 1024 * 1024;
    // SHA-256 and SHA-512 of finite synthetic streams of zeroes.
    const MSIX_SHA: &str = "e5b844cc57f57094ea4585e235f36c78c1cd222262bb89d53c94dcb4d6b3e55d";
    const EXE_SHA: &str = "080acf35a507ac9849cfcba47dc2ad83e01b75663a516279c8b9d243b719643e";
    const EXE_SHA512: &str =
        "fiCLU+XFQbI5Bu+O2PXhLk8bRw+9DT6Qex/AwLjXjrG7+1p33P2VNaz2+kf0q5VtGIt3A1LBOwq34BYGkLrolg==";

    fn sha(bytes: u64) -> [u8; 32] {
        let s = match bytes {
            MSIX_SIZE => MSIX_SHA,
            EXE_SIZE => EXE_SHA,
            _ => panic!("unexpected package length"),
        };
        std::array::from_fn(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
    }

    fn codex(version: &str) -> Evidence {
        Evidence::Msix(Msix {
            name: "OpenAI.Codex".into(),
            arch: "x64".into(),
            version: version.into(),
            publisher: "CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B".into(),
            appx: true,
            ..Msix::default()
        })
    }

    fn response(url: &str, bytes: Vec<u8>) -> Response {
        Response {
            status: 200,
            url: url.into(),
            location: None,
            date_unix: None,
            content_type: "application/octet-stream".into(),
            length: Some(bytes.len() as u64),
            body: Box::new(Cursor::new(bytes)),
        }
    }

    fn package(url: &str, size: u64) -> Response {
        Response {
            length: Some(size),
            body: Box::new(repeat(0).take(size)),
            ..response(url, vec![])
        }
    }

    struct Fake {
        root: TempDir,
        tool: Tool,
        proof: Evidence,
        live: Option<Evidence>,
        policy: Policy,
        snapshot: post::Snapshot,
        elevated: bool,
        cancelled: bool,
        queue: VecDeque<Response>,
        requests: Vec<Resource>,
        attempts: Vec<PathBuf>,
        winget: Option<(i32, bool)>,
        invoked: Vec<Winget>,
        deployed: usize,
        rejected: Option<Failure>,
        on_ticket: Option<fn(&mut Fake)>,
        on_inspect: Option<fn(&mut Fake)>,
        on_deploy: Option<fn(&mut Fake)>,
        bad_write: bool,
        bad_read: bool,
        writes: Vec<Tool>,
        reads: Vec<Tool>,
        refreshes: Vec<Tool>,
    }

    impl Fake {
        fn new(tool: Tool) -> Self {
            let scope = post::Scope {
                account: AccountId::new(Realm::Xingmang, 7).unwrap(),
                generation: 1,
            };
            let mut snapshot = post::Snapshot::fresh(tool, scope, 9, post::Source::Missing);
            let proof = match tool {
                ClaudeDesktop => {
                    snapshot.pristine = true;
                    snapshot.choice = Some(post::Choice {
                        scope,
                        credential: post::Credential::Configured(Tool::Claude),
                        model: Some(post::Model::CurrentClaude),
                    });
                    Evidence::Msix(Msix {
                        name: "Claude".into(),
                        arch: "x64".into(),
                        version: "1.12.34.0".into(),
                        publisher: DN.into(),
                        appx: true,
                        auth: true,
                        signer: "Anthropic, PBC".into(),
                        subject: DN.into(),
                        canonical: DN.into(),
                    })
                }
                AntigravityDesktop => Evidence::Nsis(Nsis {
                    auth: true,
                    subject: [
                        "Google LLC",
                        "Google LLC",
                        "Mountain View",
                        "California",
                        "US",
                    ]
                    .map(str::to_owned),
                    issuer: [
                        "DigiCert Trusted G4 Code Signing RSA4096 SHA384 2021 CA1",
                        "DigiCert, Inc.",
                    ]
                    .map(str::to_owned),
                    arch: "x64".into(),
                    version: "1.12.34".into(),
                }),
                _ => codex(VERSION),
            };
            Self {
                root: tempfile::tempdir().unwrap(),
                tool,
                proof,
                live: None,
                policy: Policy {
                    install_enabled: true,
                    launch_enabled: true,
                    eligibility: Eligibility::Unknown,
                },
                snapshot,
                elevated: false,
                cancelled: false,
                queue: VecDeque::new(),
                requests: vec![],
                attempts: vec![],
                winget: None,
                invoked: vec![],
                deployed: 0,
                rejected: None,
                on_ticket: None,
                on_inspect: None,
                on_deploy: None,
                bad_write: false,
                bad_read: false,
                writes: vec![],
                reads: vec![],
                refreshes: vec![],
            }
        }

        fn target(&self) -> Target {
            windows_target(self.tool, "windows", "x64").unwrap()
        }

        fn run(&mut self, update: bool) -> Report {
            let tool = self.tool;
            let report = install(self, tool, update);
            assert!(self.root.path().is_dir());
            assert!(self.attempts.iter().all(|p| !p.exists()));
            report
        }

        fn official(&mut self) {
            let t = self.target();
            let feed = t.official(None, None).unwrap();
            if self.tool == ClaudeDesktop {
                let landing = "https://downloads.claude.ai/releases/win32/x64/Claude.msix";
                self.queue.push_back(Response {
                    status: 302,
                    location: Some(landing.into()),
                    ..response(feed.url(), vec![])
                });
                self.queue.push_back(package(landing, MSIX_SIZE));
                return;
            }
            let body = if self.tool == AntigravityDesktop {
                format!("version: '1.12.34'\nfiles:\n  - url: https://storage.googleapis.com/antigravity-public/antigravity-hub/1.12.34-1/windows-x64/Antigravity-x64.exe\n    sha512: {EXE_SHA512}\n    size: {EXE_SIZE}\n").into_bytes()
            } else {
                serde_json::to_vec(&json!({
                    "schemaVersion": 1, "storeProductId": "9PLM9XGG6VKS",
                    "packageIdentity": "OpenAI.Codex", "buildVersion": VERSION
                }))
                .unwrap()
            };
            let release = t.parse_official(&body, None).unwrap();
            self.queue.push_back(response(feed.url(), body));
            self.queue.push_back(package(
                release.package.url(),
                release.bytes.unwrap_or(MSIX_SIZE),
            ));
        }

        fn bucket(&mut self, version: &str, stale: bool) {
            self.policy.eligibility = Eligibility::Allowed;
            let index = self.target().bucket_index();
            let key = format!("chatgpt/windows-x64/{version}/ChatGPT-x64.msix");
            let url = format!(
                "{}/{key}",
                index.url.strip_suffix("/chatgpt/latest.json").unwrap()
            );
            let checked = if stale {
                "2023-12-01T00:00:00Z"
            } else {
                "2024-01-02T00:00:00Z"
            };
            let body = json!({
                "schemaVersion": 1, "product": "chatgpt",
                "windows": {"packageIdentity": "OpenAI.Codex", "buildVersion": version},
                "platforms": {"windows-x64": {
                    "platform":"windows", "architecture":"x64", "format":"msix",
                    "packageVersion":version, "checkedAt":checked,
                    "artifact":{"key":key, "url":url, "sha256":MSIX_SHA,
                        "bytes":MSIX_SIZE, "contentType":"application/vnd.ms-appx",
                        "verification":"windows-authenticode"}
                }}
            });
            self.queue
                .push_back(response(&index.url, serde_json::to_vec(&body).unwrap()));
            if !stale {
                self.queue.push_back(package(&url, MSIX_SIZE));
            }
        }
    }

    impl post::Host for Fake {
        fn recheck(&mut self, target: post::Target) -> Option<post::Snapshot> {
            assert_eq!(target.tool, self.tool);
            Some(self.snapshot)
        }

        fn write(&mut self, target: post::Target) -> bool {
            assert_eq!(target.tool, self.tool);
            self.writes.push(target.profile);
            !self.bad_write
        }

        fn read_back(&mut self, target: post::Target) -> Option<post::ReadBack> {
            self.reads.push(target.profile);
            Some(post::ReadBack {
                snapshot: post::Snapshot {
                    source: post::Source::Managed(target.scope.account),
                    ..self.snapshot
                },
                has_key: true,
                relay_matches: !self.bad_read,
                has_model: true,
                ready: true,
            })
        }

        fn force_refresh(&mut self, tool: Tool) -> bool {
            self.refreshes.push(tool);
            true
        }
    }

    impl Host for Fake {
        fn environment(&self) -> Result<Environment> {
            Ok(Environment {
                os: "windows",
                hardware_arch: "x86_64",
                elevated: self.elevated,
                staging: self.root.path().to_owned(),
                install_generation: 9,
            })
        }

        fn session(&self) -> (Policy, Option<post::Scope>) {
            (self.policy, self.snapshot.scope)
        }

        fn cancelled(&self) -> bool {
            self.cancelled
        }

        fn now_ms(&self) -> i64 {
            1_704_153_600_000
        }

        fn fetch(&mut self, hop: Hop<'_>) -> Result<Response> {
            self.requests.push(hop.kind);
            assert!(hop.max_bytes > 0 && hop.timeout_secs > 0);
            let response = self.queue.pop_front().ok_or(Failure::Unavailable)?;
            assert_eq!(response.url, hop.url);
            Ok(response)
        }

        fn ticket(&mut self, key: &str, renew: bool, scope: post::Scope) -> Result<Reply> {
            assert_eq!(Some(scope), self.snapshot.scope);
            assert!(!renew && tickets::valid_object_key(key));
            if let Some(f) = self.on_ticket {
                f(self);
            }
            Ok(Reply::Unavailable("offline fixture"))
        }

        fn create_archive(&mut self, path: &Path) -> Result<Box<dyn Write>> {
            let attempt = path.parent().unwrap();
            assert_eq!(attempt.parent(), Some(self.root.path()));
            assert!(attempt.is_dir() && !self.attempts.iter().any(|p| p == attempt));
            self.attempts.push(attempt.into());
            Ok(Box::new(sink()))
        }

        fn inspect(
            &mut self,
            target: Target,
            path: &Path,
            bytes: u64,
        ) -> Result<(Evidence, [u8; 32])> {
            assert_eq!(target, self.target());
            assert!(path.starts_with(self.root.path()));
            if let Some(f) = self.on_inspect {
                f(self);
            }
            Ok((self.proof.clone(), sha(bytes)))
        }

        fn probe(&mut self, target: Target) -> Result<Option<Evidence>> {
            assert_eq!(target, self.target());
            Ok(self.live.clone())
        }

        fn trusted_winget(&self, source: Winget) -> bool {
            assert_eq!(self.target().winget(), Some(source));
            self.winget.is_some()
        }

        fn add_winget(
            &mut self,
            source: Winget,
            argv: &[&str],
            timeout: u64,
            previous: Option<&str>,
        ) -> Result<i32> {
            self.invoked.push(source);
            assert_eq!(argv, source.argv());
            assert_eq!(timeout, 900);
            assert_eq!(previous, self.live.as_ref().map(Evidence::version));
            let (code, changed) = self.winget.unwrap();
            if changed {
                self.live = Some(self.proof.clone());
                if let Some(f) = self.on_deploy {
                    f(self);
                }
            }
            Ok(code)
        }

        fn deploy(&mut self, file: Package<'_>) -> Result<()> {
            self.deployed += 1;
            assert_eq!(file.target, self.target());
            assert!(file.path.starts_with(self.root.path()));
            assert_eq!(file.previous, self.live.as_ref().map(Evidence::version));
            assert_eq!(file.sha256, sha(file.bytes));
            assert_eq!(file.version, self.proof.version());
            if let Some(error) = self.rejected.take() {
                return Err(error);
            }
            self.live = Some(self.proof.clone());
            if let Some(f) = self.on_deploy {
                f(self);
            }
            Ok(())
        }

        fn snapshot(&mut self, tool: Tool) -> post::Snapshot {
            assert_eq!(tool, self.tool);
            self.snapshot
        }
    }

    #[test]
    fn only_supported_desktops_and_eligible_sessions_can_start() {
        for tool in [
            Tool::Grok,
            Tool::Claude,
            Tool::Codex,
            Tool::AntigravityCli,
            Tool::WorkBuddy,
        ] {
            assert!(windows_target(tool, "windows", "x64").is_none());
        }
        assert!(windows_target(CodexDesktop, "darwin", "x64").is_none());
        assert!(windows_target(CodexDesktop, "windows", "x86").is_none());
        assert!(windows_target(CodexDesktop, "win32", "aarch64").is_some());
        let mut h = Fake::new(CodexDesktop);
        h.policy.eligibility = Eligibility::Empty;
        assert_eq!(h.run(false).install, Install::Blocked(Block::Recharge));
        h.policy.eligibility = Eligibility::Allowed;
        h.elevated = true;
        assert_eq!(
            h.run(false).install,
            Install::Failed(Failure::PermissionDenied)
        );
        h.elevated = false;
        h.cancelled = true;
        assert_eq!(h.run(false).install, Install::Cancelled);
        assert!(h.requests.is_empty() && h.writes.is_empty());
    }

    #[test]
    fn verified_official_packages_link_and_read_only_the_requested_profile() {
        for (tool, profile) in [
            (CodexDesktop, Tool::Codex),
            (ClaudeDesktop, ClaudeDesktop),
            (AntigravityDesktop, Tool::AntigravityCli),
        ] {
            let mut h = Fake::new(tool);
            h.official();
            let report = h.run(false);
            assert_eq!(report.install, Install::Installed);
            assert_eq!(report.source, Some(Source::Official));
            assert!(report.association.unwrap().linked());
            assert_eq!(h.writes, [profile]);
            assert_eq!(h.reads, [profile]);
            assert_eq!(h.refreshes, [tool]);
            assert_eq!(h.deployed, 1);
        }
    }

    #[test]
    fn bucket_wins_and_stale_retry_uses_a_fresh_index_and_object() {
        let mut h = Fake::new(CodexDesktop);
        h.bucket(VERSION, false);
        h.winget = Some((0, true));
        assert_eq!(h.run(false).source, Some(Source::Bucket));
        assert!(h.invoked.is_empty());
        assert_eq!(h.requests, [Resource::Manifest, Resource::Package]);
        let mut h = Fake::new(CodexDesktop);
        h.bucket(OLD, true);
        let feed = h.target().official(None, None).unwrap();
        h.queue.push_back(response(feed.url(), b"invalid".to_vec()));
        h.bucket(VERSION, false);
        let report = h.run(false);
        assert_eq!(report.source, Some(Source::StaleBucket));
        assert_eq!(report.version.as_deref(), Some(VERSION));
        assert!(h.queue.is_empty());
    }

    #[test]
    fn bucket_expiration_and_redirects_never_authorize_an_object() {
        for switched in [true, false] {
            let mut h = Fake::new(CodexDesktop);
            h.bucket(VERSION, false);
            h.queue.pop_back();
            if switched {
                h.on_ticket = Some(|h| h.snapshot.scope.as_mut().unwrap().generation += 1);
            } else {
                h.queue[0].location = Some("https://example.invalid/other".into());
                h.queue[0].status = 302;
            }
            h.winget = Some((0, true));
            let report = h.run(false);
            assert_eq!(report.source, Some(Source::Winget(Winget::MicrosoftStore)));
            assert_eq!(h.requests, [Resource::Manifest]);
            assert_eq!(report.association.unwrap().linked(), !switched);
        }
    }

    #[test]
    fn winget_exit_code_never_substitutes_for_live_identity_or_version() {
        for tool in [CodexDesktop, ClaudeDesktop] {
            let mut h = Fake::new(tool);
            h.winget = Some((1, true));
            let report = h.run(false);
            assert_eq!(report.source, h.target().winget().map(Source::Winget));
            assert_eq!(h.invoked.len(), 1);
            assert!(h.requests.is_empty());
        }
        let mut h = Fake::new(CodexDesktop);
        h.live = Some(codex(OLD));
        h.winget = Some((0, false));
        h.official();
        let report = h.run(true);
        assert_eq!(report.install, Install::Updated);
        assert_eq!(report.source, Some(Source::Official));
        assert_eq!(h.invoked, [Winget::MicrosoftStore]);
        assert_eq!(h.requests, [Resource::Manifest, Resource::Package]);
        let mut h = Fake::new(CodexDesktop);
        h.winget = Some((0, true));
        h.on_deploy = Some(|h| {
            if let Some(Evidence::Msix(m)) = &mut h.live {
                m.name = "OpenAI.CodexBeta".into();
            }
        });
        assert_eq!(
            h.run(false).install,
            Install::Failed(Failure::InvalidSignature)
        );
        assert!(h.requests.is_empty() && h.writes.is_empty());
    }

    #[test]
    fn equal_or_older_versions_do_not_download_or_claim_an_update() {
        let mut h = Fake::new(CodexDesktop);
        h.live = Some(codex(VERSION));
        h.winget = Some((0, true));
        h.official();
        assert_eq!(h.run(true).install, Install::Unchanged);
        assert_eq!(h.requests, [Resource::Manifest]);
        assert!(h.invoked.is_empty() && h.writes.is_empty());
        let mut h = Fake::new(CodexDesktop);
        h.proof = codex(OLD);
        h.official();
        assert_eq!(
            h.run(false).install,
            Install::Failed(Failure::InvalidSignature)
        );
        assert_eq!(h.deployed, 0);
    }

    #[test]
    fn rejects_bad_signatures_hashes_and_streams_before_deployment() {
        let mut h = Fake::new(CodexDesktop);
        h.official();
        if let Evidence::Msix(m) = &mut h.proof {
            m.appx = false;
        }
        assert_eq!(
            h.run(false).install,
            Install::Failed(Failure::InvalidSignature)
        );
        assert_eq!(h.deployed, 0);
        let mut h = Fake::new(AntigravityDesktop);
        h.official();
        h.queue[1].body = Box::new(repeat(1).take(EXE_SIZE));
        assert_eq!(
            h.run(false).install,
            Install::Failed(Failure::InvalidSignature)
        );
        assert_eq!(h.deployed, 0);
        let mut h = Fake::new(ClaudeDesktop);
        h.official();
        h.queue[1].body = Box::new(repeat(0).take(10));
        assert_eq!(
            h.run(false).install,
            Install::Failed(Failure::InvalidSignature)
        );
        assert!(h.writes.is_empty());
        let mut h = Fake::new(ClaudeDesktop);
        h.official();
        h.queue[0].location = Some("https://example.invalid/untrusted.msix".into());
        assert_eq!(h.run(false).install, Install::Failed(Failure::Unavailable));
        assert!(h.attempts.is_empty());
    }

    #[test]
    fn cancellation_and_rejected_installations_do_not_replay_mutations() {
        let mut h = Fake::new(CodexDesktop);
        h.bucket(VERSION, false);
        h.on_inspect = Some(|h| h.cancelled = true);
        h.winget = Some((0, true));
        assert_eq!(h.run(false).install, Install::Cancelled);
        assert!(h.invoked.is_empty() && h.writes.is_empty());
        assert_eq!(h.deployed, 0);
        let mut h = Fake::new(CodexDesktop);
        h.official();
        h.rejected = Some(Failure::InstallRejected);
        assert_eq!(
            h.run(false).install,
            Install::Failed(Failure::InstallRejected)
        );
        assert_eq!(h.deployed, 1);
        assert!(h.writes.is_empty());
        let mut h = Fake::new(CodexDesktop);
        h.bucket(VERSION, false);
        h.rejected = Some(Failure::FirewallOff);
        h.winget = Some((0, true));
        assert_eq!(h.run(false).install, Install::Failed(Failure::FirewallOff));
        assert!(h.invoked.is_empty());
    }

    #[test]
    fn changed_account_wrong_target_cancellation_and_official_profiles_skip_writes() {
        use post::Skip;
        type Hook = fn(&mut Fake);
        let cases: [(Hook, Skip); 5] = [
            (
                |h| h.snapshot.scope.as_mut().unwrap().generation += 1,
                Skip::AccountChanged,
            ),
            (|h| h.snapshot.tool = Tool::Codex, Skip::WrongTool),
            (|h| h.snapshot.install_generation += 1, Skip::InstallChanged),
            (
                |h| h.snapshot.source = post::Source::Official,
                Skip::Preserve(post::Source::Official),
            ),
            (|h| h.cancelled = true, Skip::Cancelled),
        ];
        for (hook, reason) in cases {
            let mut h = Fake::new(CodexDesktop);
            h.winget = Some((0, true));
            h.on_deploy = Some(hook);
            let report = h.run(false);
            assert_eq!(report.install, Install::Installed);
            assert_eq!(
                report.association.unwrap().link,
                post::Link::Skipped(reason)
            );
            assert!(h.writes.is_empty() && h.reads.is_empty());
            assert_eq!(h.refreshes, [CodexDesktop]);
        }
    }

    #[test]
    fn configuration_failure_never_reinstalls_or_reports_a_verified_link() {
        for bad_write in [true, false] {
            let mut h = Fake::new(ClaudeDesktop);
            h.winget = Some((0, true));
            h.bad_write = bad_write;
            h.bad_read = !bad_write;
            let report = h.run(false);
            assert_eq!(report.install, Install::Installed);
            let expected = if bad_write {
                post::Link::WriteFailed
            } else {
                post::Link::VerificationFailed
            };
            assert_eq!(report.association.unwrap().link, expected);
            assert_eq!(h.writes, [ClaudeDesktop]);
            assert_eq!(h.reads.is_empty(), bad_write);
            assert_eq!(h.invoked, [Winget::UserRepository]);
            assert_eq!(h.refreshes, [ClaudeDesktop]);
        }
    }
}
