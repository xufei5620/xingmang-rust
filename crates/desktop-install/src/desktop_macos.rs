//! macOS desktop acquisition and replacement. Run under the installation queue.
//! Only a fresh attempt directory belongs to this module. The trusted native
//! host owns all app paths, transport, process control, backups and config IO.

use sha2::{Digest, Sha256, Sha512};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use tempfile::{Builder, TempDir};
use xingmang_cli_config::post_install as post;
use xingmang_distribution::{
    desktop_sources::{
        BUCKET_INDEX_TIMEOUT_SECS, Failure, Identity, PACKAGE_IDLE_TIMEOUT_SECS, Plan, Request,
        Resource, Source, Target,
    },
    tickets::{self, Reply},
};
use xingmang_install_core::{Block, Mode, Operation, Policy};
use xingmang_tool_planner::Tool;

pub type Result<T> = std::result::Result<T, Failure>;

/// Returned only after validating both application roots and a private,
/// non-reparse staging parent. Use the physical chip even under Rosetta.
pub struct Environment {
    pub os: &'static str,
    pub hardware_arch: &'static str,
    pub macos: String,
    pub staging: PathBuf,
    pub system: PathBuf,
    pub personal: PathBuf,
    pub system_writable: bool,
    /// New for each job. Bind this generation to the final path and version.
    pub install_generation: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BundleEvidence {
    pub bundle: String,
    pub identifier: String,
    pub team: String,
    pub version: String,
    pub arch: String,
    pub codesign_ok: bool,
    pub gatekeeper_ok: bool,
    pub plain_bundle: bool,
    pub minimum_os_met: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Installed {
    pub path: PathBuf,
    pub version: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Running {
    Idle,
    CurrentUser,
    OtherUser,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Zip,
    Pkg,
}

// URLs can contain a short-lived ticket. Neither hop nor response is loggable.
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
    pub body: Box<dyn Read>,
}

/// The host is scoped to one queue job. Never accept paths, identity checks,
/// account scopes or success flags from the UI. Never execute a package.
pub trait Host: post::Host {
    fn environment(&self) -> Result<Environment>;
    fn session(&self) -> (Policy, Option<post::Scope>);
    fn cancelled(&self) -> bool;
    fn now_ms(&self) -> i64;
    /// A fresh random UUID v4 for a Claude feed, never a hardware identifier.
    fn fresh_uuid(&mut self) -> Result<String>;
    /// One hop, no ambient credentials, cookies or automatic redirects. Enforce
    /// the header deadline, bounded headers, stream idle timeout and cancellation.
    fn fetch(&mut self, hop: Hop<'_>) -> Result<Response>;
    /// Use the account service for this exact object and session only.
    fn ticket(&mut self, key: &str, renew: bool, scope: post::Scope) -> Result<Reply>;
    /// Create one exclusive private ordinary file. Flush must surface IO errors.
    fn create_archive(&mut self, path: &Path) -> Result<Box<dyn Write>>;
    fn pkg_chain(&self, path: &Path) -> Result<(String, Vec<String>)>;
    /// Bounded extraction into this attempt only. Reject links escaping the
    /// tree, extra bundles and unexpected entries. Expand PKG without scripts.
    fn extract(&mut self, format: Format, archive: &Path, app: &Path) -> Result<()>;
    /// Inspect the real plist, executable slices, deep Developer ID signature
    /// and Gatekeeper result. Reject symlink roots and unsupported macOS.
    fn inspect_bundle(&self, path: &Path) -> Result<BundleEvidence>;
    /// Exclusive lock held. Resolve interrupted transactions first. Unknown,
    /// conflicting or untrusted occupants are errors, never absence.
    fn find_installed(&self, name: &str) -> Result<Option<Installed>>;
    fn running(&self, app: &Path) -> Running;
    fn confirm_quit(&mut self, tool: Tool) -> bool;
    fn quit(&mut self, app: &Path) -> Result<()>;
    fn reopen(&mut self, app: &Path) -> Result<()>;
    /// Recheck destination identity/version (or absence), process state,
    /// staged identity and cancellation immediately before sealing cancellation.
    /// Swap atomically. Err must leave the original in place. Keep a unique
    /// transaction backup OUTSIDE the disposable staging tree on success.
    fn promote(&mut self, staged: &Path, dest: &Path, old: Option<&Installed>) -> Result<()>;
    /// Commit only after live verification. Otherwise restore the original
    /// (or remove only this transaction's new app). Retain recovery data on error.
    fn finish_replacement(&mut self, commit: bool) -> Result<()>;
    /// Live, read-only detection for post_install. Its Host methods recheck
    /// the scope, install generation and profile before writing and on readback.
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
    RecoveryRequired,
}

#[derive(Debug)]
pub struct Report {
    pub tool: Tool,
    pub install: Install,
    pub app: Option<Installed>,
    pub association: Option<post::Report>,
    pub reopen_failed: bool,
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
            Install::Unchanged => "已保留现有版本，未替换应用。",
            Install::Cancelled => "已取消，原安装保持不变。",
            Install::RecoveryRequired => "安装未能确认，请检查应用并先恢复保留的备份。",
            Install::Failed(Failure::InvalidSignature) => "桌面安装包未通过校验，未写入配置。",
            Install::Failed(Failure::DiskFull) => "磁盘空间不足，未完成安装。",
            Install::Failed(Failure::PermissionDenied) => {
                "无权替换应用，请检查权限和其他用户的进程。"
            }
            Install::Failed(_) => "桌面应用安装未完成，未写入配置。",
            Install::Installed => "已安装。",
            Install::Updated => "已更新。",
        }
    }
}

pub fn mac_target(tool: Tool, os: &str, hardware_arch: &str) -> Option<Target> {
    let target = Target::new(tool, os, hardware_arch)?;
    matches!(target.identity(), Identity::MacBundle { .. }).then_some(target)
}

pub(crate) fn verify_evidence(
    target: Target,
    hardware_arch: &str,
    proof: &BundleEvidence,
    version: &str,
) -> Result<()> {
    let Identity::MacBundle {
        bundle,
        identifier,
        team,
        ..
    } = target.identity()
    else {
        return Err(Failure::InvalidSignature);
    };

    let chip = match hardware_arch {
        "x64" | "x86_64" => "x64",
        "arm64" | "aarch64" => "arm64",
        _ => return Err(Failure::InvalidSignature),
    };
    if proof.bundle != bundle
        || proof.identifier != identifier
        || proof.team != team
        || version.is_empty()
        || proof.version != version
        || (proof.arch != chip && proof.arch != "universal")
        || !proof.codesign_ok
        || !proof.gatekeeper_ok
        || !proof.plain_bundle
        || !proof.minimum_os_met
    {
        return Err(Failure::InvalidSignature);
    }
    Ok(())
}

struct Job {
    tool: Tool,
    target: Target,
    name: &'static str,
    env: Environment,
    scope: Option<post::Scope>,
}

fn active(host: &impl Host) -> Result<()> {
    if host.cancelled() {
        Err(Failure::Cancelled)
    } else {
        Ok(())
    }
}

fn follow(host: &mut impl Host, mut request: Request) -> Result<Response> {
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
    let mut body = Vec::new();
    response
        .body
        .take(limit + 1)
        .read_to_end(&mut body)
        .map_err(|_| Failure::Unavailable)?;
    if body.is_empty() || body.len() as u64 > limit {
        return Err(Failure::Unavailable);
    }
    Ok(body)
}

struct Download {
    version: String,
    bytes: u64,
    sha256: Option<String>,
    sha512: Option<String>,
    format: Format,
    body: Box<dyn Read>,
}

impl Job {
    fn official(&self, host: &mut impl Host, installed: Option<&str>) -> Result<Download> {
        let os = Some(self.env.macos.as_str());
        let uuid = (self.tool == Tool::ClaudeDesktop)
            .then(|| host.fresh_uuid())
            .transpose()?;
        let feed = self
            .target
            .official(os, uuid.as_deref())
            .map_err(|_| Failure::Unavailable)?;
        let limit = feed.max_bytes;
        let body = manifest(follow(host, feed)?, limit)?;
        active(host)?;
        let release = self
            .target
            .parse_official(&body, os)
            .map_err(|_| Failure::Unavailable)?;
        if installed.is_some_and(|old| !release.newer_than(old)) {
            return Err(Failure::NotNewer);
        }
        let bytes = release
            .bytes
            .filter(|&n| n == release.package.max_bytes)
            .ok_or(Failure::Unavailable)?;
        Ok(Download {
            version: release.version,
            bytes,
            sha256: release.sha256,
            sha512: release.sha512,
            format: Format::Zip,
            body: follow(host, release.package)?.body,
        })
    }

    fn bucket_scope(&self, host: &impl Host) -> Result<post::Scope> {
        active(host)?;
        let (policy, scope) = host.session();
        scope
            .filter(|s| policy.allows_bucket() && Some(*s) == self.scope)
            .ok_or(Failure::Unavailable)
    }

    fn bucket(
        &self,
        host: &mut impl Host,
        plan: &Plan,
        installed: Option<&str>,
    ) -> Result<Download> {
        self.bucket_scope(host)?;
        let index = self.target.bucket_index();
        let limit = index.max_bytes as u64;
        let response = host.fetch(Hop {
            url: &index.url,
            kind: Resource::Manifest,
            max_bytes: limit,
            timeout_secs: BUCKET_INDEX_TIMEOUT_SECS,
        })?;
        if response.status != 200 || response.location.is_some() || response.url != index.url {
            return Err(Failure::Unavailable);
        }
        let now = response
            .date_unix
            .unwrap_or_else(|| host.now_ms().div_euclid(1000));
        let entry = self
            .target
            .parse_bucket(&manifest(response, limit)?, now)
            .map_err(|_| Failure::Unavailable)?;
        if entry.stale && plan.current() == Some(Source::Bucket) {
            return Err(Failure::StaleIndex);
        }
        if !entry.eligible(plan, installed) {
            return Err(Failure::NotNewer);
        }
        let file = entry.artifact;
        let key = tickets::object_key(&file).map_err(|_| Failure::Unavailable)?;
        for attempt in 0..=2 {
            let scope = self.bucket_scope(host)?;
            let ticket = host.ticket(key, attempt != 0, scope)?;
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
            if response.location.is_some() || response.url != url {
                return Err(Failure::Unavailable);
            }
            if matches!(response.status, 401 | 403) && matches!(ticket, Reply::Issued(_)) {
                continue;
            }
            if response.status != 200 {
                return Err(Failure::Unavailable);
            }
            return Ok(Download {
                version: file.version,
                bytes: file.bytes,
                sha256: Some(file.sha256),
                sha512: file.sha512,
                format: if file.packaging == "pkg" {
                    Format::Pkg
                } else {
                    Format::Zip
                },
                body: response.body,
            });
        }
        Err(Failure::Unavailable)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn staging_error(error: std::io::Error) -> Failure {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Failure::DiskFull,
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => Failure::PermissionDenied,
        _ => Failure::InstallRejected,
    }
}

fn write_archive(host: &mut impl Host, file: &mut Download, path: &Path) -> Result<()> {
    let mut writer = host.create_archive(path)?;
    let mut sha256 = file.sha256.as_ref().map(|_| Sha256::new());
    let mut sha512 = file.sha512.as_ref().map(|_| Sha512::new());
    let mut left = file.bytes;
    let mut buf = [0; 64 * 1024];
    loop {
        active(host)?;
        let count = file.body.read(&mut buf).map_err(|_| Failure::Unavailable)?;
        if count == 0 {
            break;
        }
        left = left
            .checked_sub(count as u64)
            .ok_or(Failure::InvalidSignature)?;
        let chunk = &buf[..count];
        writer.write_all(chunk).map_err(staging_error)?;
        if let Some(hash) = &mut sha256 {
            hash.update(chunk);
        }
        if let Some(hash) = &mut sha512 {
            hash.update(chunk);
        }
    }
    writer.flush().map_err(staging_error)?;
    if left != 0
        || sha256.map(|hash| hex(&hash.finalize())) != file.sha256
        || sha512.map(|hash| hex(&hash.finalize())) != file.sha512
    {
        return Err(Failure::InvalidSignature);
    }
    active(host)
}

struct Staged {
    _work: TempDir,
    app: PathBuf,
    version: String,
}

impl Job {
    fn verify(&self, host: &impl Host, app: &Path, version: &str) -> Result<()> {
        verify_evidence(
            self.target,
            self.env.hardware_arch,
            &host.inspect_bundle(app)?,
            version,
        )
    }

    fn stage(&self, host: &mut impl Host, mut file: Download, bucket: bool) -> Result<Staged> {
        active(host)?;
        xingmang_storage::tools::check_directory(&self.env.staging)
            .map_err(|_| Failure::PermissionDenied)?;
        let work = Builder::new()
            .prefix("xm-mac-")
            .tempdir_in(&self.env.staging)
            .map_err(staging_error)?;
        let archive = work.path().join(match file.format {
            Format::Zip => "package.zip",
            Format::Pkg => "package.pkg",
        });
        write_archive(host, &mut file, &archive)?;
        if bucket {
            self.bucket_scope(host)?;
        }
        if file.format == Format::Pkg {
            let (status, chain) = host.pkg_chain(&archive)?;
            let chain: Vec<_> = chain.iter().map(String::as_str).collect();
            if !self.target.accepts_installer_chain(&status, &chain) {
                return Err(Failure::InvalidSignature);
            }
        }
        active(host)?;
        let app = work.path().join(self.name);
        host.extract(file.format, &archive, &app)?;
        active(host)?;
        self.verify(host, &app, &file.version)?;
        Ok(Staged {
            _work: work,
            app,
            version: file.version,
        })
    }

    fn acquire(&self, host: &mut impl Host, installed: Option<&str>) -> Result<Staged> {
        let mut plan = self.target.plan(self.bucket_scope(host).is_ok(), false);
        while let Some(source) = plan.current() {
            active(host)?;
            let download = match source {
                Source::Bucket | Source::StaleBucket => self.bucket(host, &plan, installed),
                Source::Official => self.official(host, installed),
                Source::Winget(_) => return Err(Failure::InstallRejected),
            };
            match download.and_then(|file| self.stage(host, file, source != Source::Official)) {
                Ok(ready) => return Ok(ready),
                Err(reason) => {
                    active(host)?;
                    if plan.failed(reason).is_none() {
                        return Err(reason);
                    }
                }
            }
        }
        Err(Failure::Unavailable)
    }

    fn current(&self, host: &impl Host) -> Result<Option<Installed>> {
        let found = host.find_installed(self.name)?;
        if let Some(app) = &found {
            if app.path != self.env.system.join(self.name)
                && app.path != self.env.personal.join(self.name)
            {
                return Err(Failure::InstallRejected);
            }
            self.verify(host, &app.path, &app.version)?;
        }
        Ok(found)
    }

    fn unchanged(&self, host: &impl Host, old: Option<&Installed>) -> Result<()> {
        active(host)?;
        let now = self.current(host)?;
        if now.as_ref() != old {
            return Err(
                if now.is_some() && now.as_ref().map(|a| &a.path) == old.map(|a| &a.path) {
                    Failure::NotNewer
                } else {
                    Failure::InstallRejected
                },
            );
        }
        Ok(())
    }

    fn place(
        &self,
        host: &mut impl Host,
        old: Option<&Installed>,
        staged: &Staged,
        closed: &mut bool,
    ) -> std::result::Result<Installed, Install> {
        let dest = match old {
            Some(old) => old.path.clone(),
            None => {
                let root = if self.env.system_writable {
                    &self.env.system
                } else {
                    &self.env.personal
                };
                root.join(self.name)
            }
        };
        self.unchanged(host, old)?;
        if old.is_some() {
            match host.running(&dest) {
                Running::Idle => {}
                Running::CurrentUser => {
                    if !host.confirm_quit(self.tool) {
                        return Err(Install::Cancelled);
                    }
                    self.unchanged(host, old)?;
                    active(host)?;
                    match host.running(&dest) {
                        Running::CurrentUser => {
                            host.quit(&dest)?;
                            *closed = true;
                        }
                        Running::Idle => {}
                        Running::OtherUser | Running::Unknown => {
                            return Err(Install::Failed(Failure::PermissionDenied));
                        }
                    }
                }
                Running::OtherUser | Running::Unknown => {
                    return Err(Install::Failed(Failure::PermissionDenied));
                }
            }
            self.unchanged(host, old)?;
            if host.running(&dest) != Running::Idle {
                return Err(Install::Failed(Failure::PermissionDenied));
            }
        }
        active(host)?;
        host.promote(&staged.app, &dest, old)?;
        // Cancellation is sealed. Always finish or roll back, even on an IO error.
        let checked = self.verify(host, &dest, &staged.version);
        host.finish_replacement(checked.is_ok())
            .map_err(|_| Install::RecoveryRequired)?;
        checked.map_err(Install::Failed)?;
        Ok(Installed {
            path: dest,
            version: staged.version.clone(),
        })
    }

    fn run(
        &self,
        host: &mut impl Host,
        update: bool,
        report: &mut Report,
    ) -> std::result::Result<Install, Install> {
        let old = self.current(host)?;
        if update && old.is_none() {
            return Err(Install::Failed(Failure::InstallRejected));
        }
        if !update && old.is_some() {
            report.app = old;
            return Ok(Install::Unchanged);
        }
        let staged = self.acquire(host, old.as_ref().map(|app| app.version.as_str()))?;
        let mut closed = false;
        let placed = self.place(host, old.as_ref(), &staged, &mut closed);
        drop(staged);
        if let Ok(app) = &placed {
            report.app = Some(app.clone());
            let request = post::Request {
                tool: self.tool,
                scope: self.scope,
                install_generation: self.env.install_generation,
                outcome: if update {
                    post::Install::Updated
                } else {
                    post::Install::Installed
                },
            };
            let mut snapshot = host.snapshot(self.tool);
            if host.session().1 != self.scope {
                snapshot.scope = None;
            }
            snapshot.cancelled |= host.cancelled();
            report.association = Some(post::finish(request, snapshot, host));
        }
        // Keep Claude closed during configuration. Reopen only the exact verified
        // version we installed or restored, never an unknown replacement.
        if closed && !matches!(placed, Err(Install::RecoveryRequired)) {
            let expected = placed.as_ref().ok().or(old.as_ref());
            report.reopen_failed = match (expected, self.current(host)) {
                (Some(app), Ok(Some(found))) if *app == found => host.reopen(&app.path).is_err(),
                _ => true,
            };
        }
        placed?;
        Ok(if update {
            Install::Updated
        } else {
            Install::Installed
        })
    }
}

impl From<Failure> for Install {
    fn from(reason: Failure) -> Self {
        match reason {
            Failure::Cancelled => Self::Cancelled,
            Failure::NotNewer => Self::Unchanged,
            _ => Self::Failed(reason),
        }
    }
}

/// Install exactly one selected desktop tool. A failed link never retries a
/// completed installation. A fresh install never silently upgrades an occupant.
#[must_use]
pub fn install(host: &mut impl Host, tool: Tool, update: bool) -> Report {
    let mut report = Report {
        tool,
        install: Install::Cancelled,
        app: None,
        association: None,
        reopen_failed: false,
    };
    let start = || -> std::result::Result<Job, Install> {
        active(host)?;
        let (policy, scope) = host.session();
        policy
            .check(&Operation::Install {
                requested: None,
                mode: Mode::Native,
            })
            .map_err(Install::Blocked)?;
        let env = host.environment()?;
        let target = mac_target(tool, env.os, env.hardware_arch)
            .ok_or(Install::Blocked(Block::Unsupported))?;
        let Identity::MacBundle { bundle: name, .. } = target.identity() else {
            return Err(Install::Blocked(Block::Unsupported));
        };
        if ![&env.system, &env.personal, &env.staging]
            .iter()
            .all(|p| p.is_absolute())
        {
            return Err(Install::Failed(Failure::PermissionDenied));
        }
        Ok(Job {
            tool,
            target,
            name,
            env,
            scope,
        })
    };
    let job = match start() {
        Ok(job) => job,
        Err(stop) => {
            report.install = stop;
            return report;
        }
    };
    report.install = job
        .run(host, update, &mut report)
        .unwrap_or_else(|stop| stop);
    if report.install == Install::Unchanged && report.app.is_none() {
        match job.current(host) {
            Ok(Some(app)) => report.app = Some(app),
            _ => report.install = Install::Failed(Failure::InstallRejected),
        }
    }
    report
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

    const UUID: &str = concat!("12345678-1234-4321-", "9123-000000000123");
    const VERSION: &str = "26.12.3";
    const OLD: &str = "26.12.2";
    const SIZE: u64 = 10 * 1024 * 1024;

    fn response(url: &str, bytes: Vec<u8>) -> Response {
        Response {
            status: 200,
            url: url.to_owned(),
            location: None,
            date_unix: None,
            body: Box::new(Cursor::new(bytes)),
        }
    }

    struct Fake {
        root: TempDir,
        tool: Tool,
        policy: Policy,
        snapshot: post::Snapshot,
        proof: BundleEvidence,
        queue: VecDeque<(String, Response)>,
        requests: Vec<Resource>,
        live: Option<Installed>,
        backup: Option<Installed>,
        running: Running,
        confirm: bool,
        cancelled: bool,
        cancel_on_extract: bool,
        switch_on_commit: bool,
        switch_on_ticket: bool,
        advance_on_quit: bool,
        bad_live: bool,
        bad_chain: bool,
        bad_read: bool,
        write_error: bool,
        rollback_error: bool,
        reopened: bool,
        finishes: Vec<bool>,
        extractions: Vec<Format>,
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
            if tool == ClaudeDesktop {
                snapshot.pristine = true;
                snapshot.choice = Some(post::Choice {
                    scope,
                    credential: post::Credential::Configured(Tool::Claude),
                    model: Some(post::Model::CurrentClaude),
                });
            }
            let Identity::MacBundle {
                bundle,
                identifier,
                team,
                ..
            } = mac_target(tool, "macos", "arm64").unwrap().identity()
            else {
                unreachable!()
            };
            Self {
                root: tempfile::tempdir().unwrap(),
                tool,
                policy: Policy {
                    install_enabled: true,
                    launch_enabled: true,
                    eligibility: Eligibility::Unknown,
                },
                snapshot,
                proof: BundleEvidence {
                    bundle: bundle.into(),
                    identifier: identifier.into(),
                    team: team.into(),
                    version: VERSION.into(),
                    arch: "arm64".into(),
                    codesign_ok: true,
                    gatekeeper_ok: true,
                    plain_bundle: true,
                    minimum_os_met: true,
                },
                queue: VecDeque::new(),
                requests: vec![],
                live: None,
                backup: None,
                running: Running::Idle,
                confirm: true,
                cancelled: false,
                cancel_on_extract: false,
                switch_on_commit: false,
                switch_on_ticket: false,
                advance_on_quit: false,
                bad_live: false,
                bad_chain: false,
                bad_read: false,
                write_error: false,
                rollback_error: false,
                reopened: false,
                finishes: vec![],
                extractions: vec![],
                writes: vec![],
                reads: vec![],
                refreshes: vec![],
            }
        }

        fn prepare_update(&mut self) {
            self.live = Some(Installed {
                path: self.root.path().join("personal").join(&self.proof.bundle),
                version: OLD.into(),
            });
            self.running = Running::CurrentUser;
        }

        fn feed(&self) -> String {
            mac_target(self.tool, "macos", "arm64")
                .unwrap()
                .official(Some("15.1"), Some(UUID))
                .unwrap()
                .url()
                .into()
        }

        fn reply(&mut self, url: &str, body: Vec<u8>) {
            self.queue.push_back((url.to_owned(), response(url, body)));
        }

        fn official(&mut self) {
            let (url, feed) = match self.tool {
                CodexDesktop => {
                    let url = format!(
                        "https://persistent.oaistatic.com/codex-app-prod/ChatGPT-darwin-arm64-{VERSION}.zip"
                    );
                    let xml = format!(
                        r#"<rss><item>
                        <sparkle:version>12</sparkle:version>
                        <sparkle:shortVersionString>{VERSION}</sparkle:shortVersionString>
                        <sparkle:minimumSystemVersion>13.0</sparkle:minimumSystemVersion>
                        <enclosure url="{url}" length="4" type="application/octet-stream" />
                        </item></rss>"#
                    );
                    (url, xml)
                }
                ClaudeDesktop => {
                    let url = format!(
                        "https://downloads.claude.ai/releases/darwin/arm64/{VERSION}/Claude-{}.zip",
                        "ab".repeat(20)
                    );
                    let feed = json!({"currentRelease": VERSION, "releases":[{"version": VERSION, "updateTo": {
                        "version":VERSION, "url":url, "size":4, "sha256": hex(&Sha256::digest(b"test"))
                    }}]});
                    (url, feed.to_string())
                }
                _ => unreachable!(),
            };
            self.reply(&self.feed(), feed.into_bytes());
            self.reply(&url, b"test".to_vec());
        }

        fn bucket(&mut self, stale: bool, package: bool) {
            self.policy.eligibility = Eligibility::Allowed;
            let index = mac_target(self.tool, "macos", "arm64")
                .unwrap()
                .bucket_index()
                .url;
            let origin = index.split('/').take(3).collect::<Vec<_>>().join("/");
            let checked = if stale {
                "2023-12-31T00:00:00Z"
            } else {
                "2024-01-02T00:00:00Z"
            };
            let digest = if package {
                hex(&Sha256::digest(vec![0; SIZE as usize]))
            } else {
                "ab".repeat(32)
            };
            let (key, mime, verification) = match self.tool {
                CodexDesktop => (
                    format!(
                        "chatgpt/macos-arm64/sha256-{digest}/ChatGPT-darwin-arm64-{VERSION}.zip"
                    ),
                    "application/zip",
                    "official-https-sha256",
                ),
                ClaudeDesktop => (
                    format!(
                        "xingmang/offline/claude/macos-pkg-universal/sha256-{digest}/Claude-universal.pkg"
                    ),
                    "application/vnd.apple.installer+xml",
                    "macos-installer-signature",
                ),
                _ => unreachable!(),
            };
            let url = format!("{origin}/{key}");
            let body = if self.tool == CodexDesktop {
                json!({"schemaVersion":1, "product":"chatgpt", "platforms":{"macos-arm64":{
                    "platform":"macos","architecture":"arm64","format":"zip","checkedAt":checked,"appVersion":VERSION,
                    "artifact":{"key":key,"url":url,"sha256":digest,"bytes":SIZE,"contentType":mime,"verification":verification}
                }}})
            } else {
                json!({"schemaVersion":1,"product":"claude-desktop","checkedAt":checked,"files":[{
                    "platformId":"macos-pkg-universal","platform":"macos","architecture":"universal",
                    "format":"pkg","kind":"installer","fileName":"Claude-universal.pkg","version":VERSION,
                    "key":key,"url":url,"size":SIZE,"type":mime,"verification":verification,"sha256":digest
                }]})
            };
            self.reply(&index, body.to_string().into_bytes());
            if package {
                let mut artifact = response(&url, vec![]);
                artifact.body = Box::new(repeat(0).take(SIZE));
                self.queue.push_back((url, artifact));
            }
        }

        fn run(&mut self, update: bool) -> Report {
            let tool = self.tool;
            let report = install(self, tool, update);
            assert_eq!(self.root.path().read_dir().unwrap().count(), 0);
            report
        }
    }

    impl post::Host for Fake {
        fn recheck(&mut self, _: post::Target) -> Option<post::Snapshot> {
            Some(self.snapshot)
        }
        fn write(&mut self, target: post::Target) -> bool {
            self.writes.push(target.profile);
            !self.write_error
        }
        fn read_back(&mut self, target: post::Target) -> Option<post::ReadBack> {
            self.reads.push(target.profile);
            Some(post::ReadBack {
                snapshot: post::Snapshot {
                    source: post::Source::Managed(target.scope.account),
                    ..self.snapshot
                },
                has_key: true,
                has_model: true,
                relay_matches: !self.bad_read,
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
                os: "darwin",
                hardware_arch: "aarch64",
                macos: "15.1".into(),
                staging: self.root.path().into(),
                system: self.root.path().join("system"),
                personal: self.root.path().join("personal"),
                system_writable: true,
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
        fn fresh_uuid(&mut self) -> Result<String> {
            Ok(UUID.into())
        }
        fn fetch(&mut self, hop: Hop<'_>) -> Result<Response> {
            self.requests.push(hop.kind);
            assert!(hop.max_bytes > 0 && hop.timeout_secs > 0);
            let Some((expected, response)) = self.queue.pop_front() else {
                return Err(Failure::Unavailable);
            };
            assert_eq!(hop.url, expected);
            Ok(response)
        }
        fn ticket(&mut self, key: &str, renew: bool, _: post::Scope) -> Result<Reply> {
            assert!(!renew && tickets::valid_object_key(key));
            if self.switch_on_ticket {
                self.snapshot.scope.as_mut().unwrap().generation += 1;
            }
            Ok(Reply::Unavailable("offline fixture"))
        }
        fn create_archive(&mut self, path: &Path) -> Result<Box<dyn Write>> {
            assert!(path.starts_with(self.root.path()));
            Ok(Box::new(sink()))
        }
        fn pkg_chain(&self, _: &Path) -> Result<(String, Vec<String>)> {
            Ok((
                "signed by a certificate trusted by macOS".into(),
                vec![
                    if self.bad_chain {
                        "Wrong signer"
                    } else {
                        "Developer ID Installer: Anthropic PBC (Q6L2SF6YDW)"
                    }
                    .into(),
                    "Developer ID Certification Authority".into(),
                    "Apple Root CA".into(),
                ],
            ))
        }
        fn extract(&mut self, format: Format, archive: &Path, app: &Path) -> Result<()> {
            assert!(app.starts_with(self.root.path()) && app.ends_with(&self.proof.bundle));
            assert_eq!(app.parent(), archive.parent());
            self.extractions.push(format);
            self.cancelled = self.cancel_on_extract;
            Ok(())
        }
        fn inspect_bundle(&self, path: &Path) -> Result<BundleEvidence> {
            let mut proof = self.proof.clone();
            if let Some(live) = &self.live
                && path == live.path
            {
                proof.version.clone_from(&live.version);
                if self.bad_live && live.version == VERSION {
                    proof.codesign_ok = false;
                }
            }
            Ok(proof)
        }
        fn find_installed(&self, _: &str) -> Result<Option<Installed>> {
            Ok(self.live.clone())
        }
        fn running(&self, _: &Path) -> Running {
            self.running
        }
        fn confirm_quit(&mut self, _: Tool) -> bool {
            self.confirm
        }
        fn quit(&mut self, _: &Path) -> Result<()> {
            self.running = Running::Idle;
            if self.advance_on_quit {
                self.live.as_mut().unwrap().version = "27.1.1".into();
            }
            Ok(())
        }
        fn reopen(&mut self, _: &Path) -> Result<()> {
            self.reopened = true;
            Ok(())
        }
        fn promote(&mut self, staged: &Path, dest: &Path, old: Option<&Installed>) -> Result<()> {
            assert!(staged.starts_with(self.root.path()) && dest.starts_with(self.root.path()));
            assert_eq!(self.live.as_ref(), old);
            self.backup = self.live.replace(Installed {
                path: dest.into(),
                version: VERSION.into(),
            });
            Ok(())
        }
        fn finish_replacement(&mut self, commit: bool) -> Result<()> {
            self.finishes.push(commit);
            if !commit {
                if self.rollback_error {
                    return Err(Failure::InstallRejected);
                }
                self.live = self.backup.take();
            }
            if self.switch_on_commit {
                self.snapshot.scope.as_mut().unwrap().generation += 1;
            }
            Ok(())
        }
        fn snapshot(&mut self, _: Tool) -> post::Snapshot {
            self.snapshot
        }
    }

    #[test]
    fn hardware_selects_the_feed_and_only_supported_desktops_are_allowed() {
        assert!(mac_target(Tool::Codex, "macos", "arm64").is_none());
        assert!(mac_target(CodexDesktop, "windows", "arm64").is_none());
        assert!(mac_target(CodexDesktop, "linux", "arm64").is_none());
        for (arch, feed) in [("aarch64", "/appcast.xml"), ("x86_64", "/appcast-x64.xml")] {
            let target = mac_target(CodexDesktop, "darwin", arch).unwrap();
            assert!(
                target
                    .official(Some("15.1"), None)
                    .unwrap()
                    .url()
                    .ends_with(feed)
            );
        }
    }

    #[test]
    fn verified_zip_links_and_reads_back_only_the_target_profile() {
        for (tool, profile, name) in [
            (CodexDesktop, Tool::Codex, "ChatGPT.app"),
            (ClaudeDesktop, ClaudeDesktop, "Claude.app"),
        ] {
            let mut fake = Fake::new(tool);
            fake.official();
            let report = fake.run(false);
            assert_eq!(report.install, Install::Installed);
            assert_eq!(report.association.unwrap().link, post::Link::Linked);
            assert_eq!(
                report.app.unwrap().path,
                fake.root.path().join("system").join(name)
            );
            assert_eq!(fake.writes, [profile]);
            assert_eq!(fake.reads, [profile]);
            assert_eq!(fake.refreshes, [tool]);
            assert_eq!(fake.extractions, [Format::Zip]);
        }
    }

    #[test]
    fn cancellation_and_blocked_accounts_never_write() {
        let mut fake = Fake::new(CodexDesktop);
        fake.policy.eligibility = Eligibility::SignedOut;
        assert_eq!(fake.run(false).install, Install::Blocked(Block::SignIn));
        fake.policy.eligibility = Eligibility::Empty;
        assert_eq!(fake.run(false).install, Install::Blocked(Block::Recharge));
        fake.cancelled = true;
        assert_eq!(fake.run(false).install, Install::Cancelled);
        assert!(fake.requests.is_empty());

        let mut fake = Fake::new(CodexDesktop);
        fake.official();
        fake.cancel_on_extract = true;
        assert_eq!(fake.run(false).install, Install::Cancelled);
        assert!(fake.live.is_none() && fake.writes.is_empty());
    }

    #[test]
    fn rejects_wrong_team_arch_and_invalid_streams_before_placement() {
        for bad in 0..6 {
            let mut fake = Fake::new(CodexDesktop);
            fake.official();
            match bad {
                0 => fake.proof.team = "OTHER".into(),
                1 => fake.proof.arch = "x64".into(),
                2 => fake.proof.gatekeeper_ok = false,
                3 => fake.proof.plain_bundle = false,
                4 => fake.proof.minimum_os_met = false,
                _ => fake.queue.back_mut().unwrap().1.body = Box::new(repeat(0).take(5)),
            }
            assert_eq!(
                fake.run(false).install,
                Install::Failed(Failure::InvalidSignature)
            );
            assert!(fake.writes.is_empty() && fake.live.is_none());
        }
    }

    #[test]
    fn account_or_tool_changes_skip_writes_and_config_failure_preserves_install() {
        for (case, link) in [
            (0, post::Link::Skipped(post::Skip::AccountChanged)),
            (1, post::Link::Skipped(post::Skip::WrongTool)),
            (2, post::Link::WriteFailed),
            (3, post::Link::VerificationFailed),
            (4, post::Link::Skipped(post::Skip::InstallChanged)),
        ] {
            let mut fake = Fake::new(CodexDesktop);
            fake.official();
            match case {
                0 => fake.switch_on_commit = true,
                1 => fake.snapshot.tool = ClaudeDesktop,
                2 => fake.write_error = true,
                3 => fake.bad_read = true,
                _ => fake.snapshot.install_generation += 1,
            }
            let report = fake.run(false);
            assert_eq!(report.install, Install::Installed);
            assert_eq!(report.association.unwrap().link, link);
            assert_eq!(
                fake.writes.is_empty(),
                matches!(link, post::Link::Skipped(_))
            );
            assert_eq!(fake.reads.is_empty(), case != 3);
            assert_eq!(fake.finishes, [true]);
        }
    }

    #[test]
    fn running_update_requires_consent_and_keeps_the_original_location() {
        for state in [Running::OtherUser, Running::Unknown, Running::CurrentUser] {
            let mut fake = Fake::new(CodexDesktop);
            fake.prepare_update();
            fake.official();
            fake.running = state;
            fake.confirm = false;
            let report = fake.run(true);
            assert_eq!(
                report.install,
                if state == Running::CurrentUser {
                    Install::Cancelled
                } else {
                    Install::Failed(Failure::PermissionDenied)
                }
            );
            assert!(fake.writes.is_empty() && fake.finishes.is_empty());
        }
        let mut fake = Fake::new(CodexDesktop);
        fake.prepare_update();
        fake.official();
        let report = fake.run(true);
        assert_eq!(report.install, Install::Updated);
        assert!(fake.reopened && !report.reopen_failed);
        assert_eq!(
            report.app.unwrap().path,
            fake.root.path().join("personal/ChatGPT.app")
        );
    }

    #[test]
    fn does_not_replace_an_updated_copy_or_a_bundle_in_another_directory() {
        let mut fake = Fake::new(CodexDesktop);
        fake.prepare_update();
        fake.official();
        fake.advance_on_quit = true;
        let report = fake.run(true);
        assert_eq!(report.install, Install::Unchanged);
        assert_eq!(report.app.unwrap().version, "27.1.1");
        assert!(fake.finishes.is_empty() && fake.writes.is_empty());

        let mut fake = Fake::new(CodexDesktop);
        fake.prepare_update();
        fake.live.as_mut().unwrap().path = fake.root.path().join("other/ChatGPT.app");
        assert_eq!(
            fake.run(true).install,
            Install::Failed(Failure::InstallRejected)
        );
        assert!(fake.requests.is_empty());
    }

    #[test]
    fn rejects_changed_live_signature_and_distinguishes_pending_recovery() {
        for rollback_error in [false, true] {
            let mut fake = Fake::new(CodexDesktop);
            fake.prepare_update();
            fake.official();
            fake.bad_live = true;
            fake.rollback_error = rollback_error;
            let report = fake.run(true);
            assert_eq!(fake.finishes, [false]);
            assert!(fake.writes.is_empty());
            if rollback_error {
                assert_eq!(report.install, Install::RecoveryRequired);
                assert!(fake.backup.is_some() && !fake.reopened);
            } else {
                assert_eq!(report.install, Install::Failed(Failure::InvalidSignature));
                assert_eq!(fake.live.unwrap().version, OLD);
                assert!(fake.reopened);
            }
        }
    }

    #[test]
    fn rejects_foreign_redirects_and_does_not_download_an_equal_version() {
        let mut denied = Fake::new(CodexDesktop);
        denied.official();
        let redirect = &mut denied.queue.front_mut().unwrap().1;
        redirect.status = 302;
        redirect.location = Some("https://invalid.example/release.zip".into());
        assert_eq!(
            denied.run(false).install,
            Install::Failed(Failure::Unavailable)
        );
        assert_eq!(denied.requests, [Resource::Manifest]);
        assert!(denied.writes.is_empty());

        let mut current = Fake::new(CodexDesktop);
        current.prepare_update();
        current.live.as_mut().unwrap().version = VERSION.into();
        current.official();
        assert_eq!(current.run(true).install, Install::Unchanged);
        assert_eq!(current.requests, [Resource::Manifest]);
        assert_eq!(current.running, Running::CurrentUser);
        assert!(current.writes.is_empty() && current.finishes.is_empty());
    }

    #[test]
    fn distinguishes_storage_permission_and_other_write_failures() {
        use std::io::ErrorKind;
        for (kind, error) in [
            (ErrorKind::StorageFull, Failure::DiskFull),
            (ErrorKind::QuotaExceeded, Failure::DiskFull),
            (ErrorKind::PermissionDenied, Failure::PermissionDenied),
            (ErrorKind::ReadOnlyFilesystem, Failure::PermissionDenied),
            (ErrorKind::WriteZero, Failure::InstallRejected),
        ] {
            assert_eq!(staging_error(kind.into()), error);
        }
    }

    #[test]
    fn stale_retry_rereads_the_index_and_uses_the_new_object() {
        let mut fake = Fake::new(CodexDesktop);
        fake.bucket(true, false);
        fake.reply(&fake.feed(), vec![]);
        fake.bucket(true, true);
        let report = fake.run(false);
        assert_eq!(report.install, Install::Installed);
        assert_eq!(
            fake.requests,
            [
                Resource::Manifest,
                Resource::Manifest,
                Resource::Manifest,
                Resource::Package
            ]
        );
        assert_eq!(fake.extractions, [Format::Zip]);
    }

    #[test]
    fn rejects_bucket_redirects_and_rechecks_scope_before_the_object() {
        for change in [true, false] {
            let mut fake = Fake::new(CodexDesktop);
            fake.bucket(false, false);
            fake.switch_on_ticket = change;
            if !change {
                let reply = &mut fake.queue.front_mut().unwrap().1;
                reply.status = 302;
                reply.location = Some("/not-allowed".into());
            }
            fake.official();
            let report = fake.run(false);
            assert_eq!(report.install, Install::Installed);
            assert_eq!(
                fake.requests,
                [Resource::Manifest, Resource::Manifest, Resource::Package]
            );
            assert_eq!(fake.writes.is_empty(), change);
        }
    }

    #[test]
    fn claude_pkg_requires_the_pinned_installer_chain_before_expansion() {
        for bad in [false, true] {
            let mut fake = Fake::new(ClaudeDesktop);
            fake.bucket(false, true);
            fake.bad_chain = bad;
            if bad {
                fake.official();
            }
            assert_eq!(fake.run(false).install, Install::Installed);
            assert_eq!(
                fake.extractions,
                [if bad { Format::Zip } else { Format::Pkg }]
            );
        }
    }

    #[test]
    fn antigravity_sha512_mismatch_stops_before_extraction() {
        let mut fake = Fake::new(AntigravityDesktop);
        let package = "https://storage.googleapis.com/antigravity-public/antigravity-hub/2.34.0-123456/darwin-arm/Antigravity.zip";
        let size = 16 * 1024 * 1024;
        let hash = format!("{}==", "A".repeat(86));
        let feed = format!(
            "version: '2.34.0'\nfiles:\n  - url: {package}\n    sha512: {hash}\n    size: {size}\npath: Antigravity.zip\nsha512: {hash}\n"
        );
        fake.reply(&fake.feed(), feed.into_bytes());
        let mut artifact = response(package, vec![]);
        artifact.body = Box::new(repeat(0).take(size));
        fake.queue.push_back((package.into(), artifact));
        assert_eq!(
            fake.run(false).install,
            Install::Failed(Failure::InvalidSignature)
        );
        assert!(fake.extractions.is_empty() && fake.writes.is_empty());
    }
}
