//! Managed npm only. The host owns one fresh transaction, a trusted Node/npm
//! runtime and the filesystem. No registry or package name comes from the UI.
use crate::{Tool, npm_manifest};
use std::{
    fmt,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use xingmang_install_core::ExactVersion;

pub const METADATA_TIMEOUT: Duration = Duration::from_secs(10);
pub const METADATA_LIMIT: usize = 256 * 1024;
pub const LOCK_LIMIT: usize = 16 * 1024 * 1024;
pub const OUTPUT_LIMIT: usize = 8 * 1024 * 1024;
pub const STALL_TIMEOUT: Duration = Duration::from_secs(180);
pub const PROGRESS_INTERVAL: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NpmRegistry {
    Official,
    Mirror,
}

impl NpmRegistry {
    pub fn url(self) -> &'static str {
        match self {
            Self::Official => "https://registry.npmjs.org",
            Self::Mirror => "https://registry.npmmirror.com",
        }
    }

    fn other(self) -> Self {
        match self {
            Self::Official => Self::Mirror,
            Self::Mirror => Self::Official,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NpmScope {
    Reference,
    Candidate(NpmRegistry),
}

impl NpmScope {
    pub fn directory(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Candidate(NpmRegistry::Official) => "official",
            Self::Candidate(NpmRegistry::Mirror) => "mirror",
        }
    }

    pub fn registry(self) -> NpmRegistry {
        match self {
            Self::Reference => NpmRegistry::Official,
            Self::Candidate(registry) => registry,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NpmVersion<'a> {
    Recommended,
    Latest,
    Exact(&'a str),
}

pub struct NpmRequest<'a> {
    pub tool: Tool,
    pub os: &'a str,
    pub arch: &'a str,
    pub version: NpmVersion<'a>,
    /// Resolve region once. Unknown and mainland networks prefer the mirror.
    pub first: NpmRegistry,
}

#[derive(Debug, Eq, PartialEq)]
pub struct NpmInstalled {
    pub version: String,
    pub registry: NpmRegistry,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NpmFailure {
    Unsupported,
    Version,
    Official,
    ReferenceLock,
    CandidateLock,
    Source,
    MissingNative,
    Machine,
    Cancelled,
    Staged,
    Commit,
    Recovery,
}

impl NpmFailure {
    pub fn message(self) -> &'static str {
        match self {
            Self::Unsupported => "当前工具或系统不支持通过 npm 安装。",
            Self::Version => "安装版本号无效，请选择推荐版或指定精确版本。",
            Self::Official => "无法核对 npm 官方版本和完整性信息，请检查网络或重新选择版本。",
            Self::ReferenceLock => "无法核对 npm 官方依赖清单，安装已停止。",
            Self::CandidateLock => "下载源的依赖清单与 npm 官方源不一致，安装已停止。",
            Self::Source => "无法从 npm 下载完整安装包，请检查网络后重试。",
            Self::MissingNative => "安装包缺少当前系统的主程序，请更换网络后重试。",
            Self::Machine => "本机无法完成安装，请检查磁盘空间、文件占用和目录权限。",
            Self::Cancelled => "安装已取消。",
            Self::Staged => "暂存的主程序或版本校验失败，未替换现有工具。",
            Self::Commit => "安装未能完成，请检查工具目录和现有版本。",
            Self::Recovery => "安装未完成，已保留备份和临时目录，请先恢复原版本。",
        }
    }

    fn official(self, replacement: Self) -> Self {
        match self {
            Self::Source | Self::CandidateLock | Self::MissingNative => replacement,
            _ => self,
        }
    }
}

impl fmt::Display for NpmFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for NpmFailure {}

pub type NpmResult<T> = std::result::Result<T, NpmFailure>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NpmStep {
    Resolve,
    Download,
    Offline,
}

/// Only this module can build or advance a command. The working directory is
/// <transaction>/<scope>/resolution. All paths below are relative to that cwd.
pub struct NpmCommand<'a> {
    pub scope: NpmScope,
    pub tool: Tool,
    pub package: &'static str,
    pub version: &'a str,
    pub os: &'static str,
    pub cpu: &'static str,
    step: NpmStep,
}

impl NpmCommand<'_> {
    pub fn step(&self) -> NpmStep {
        self.step
    }

    pub fn timeout(&self) -> Duration {
        Duration::from_secs(match self.step {
            NpmStep::Resolve => 600,
            NpmStep::Download => 1800,
            NpmStep::Offline => 300,
        })
    }

    pub fn argv(&self) -> Vec<String> {
        let mut args: Vec<String> = match self.step {
            NpmStep::Resolve => vec!["install".into(), "--package-lock-only".into()],
            NpmStep::Download => vec!["ci".into(), "--replace-registry-host=always".into()],
            NpmStep::Offline if self.tool == Tool::Grok => vec!["ci".into(), "--offline".into()],
            NpmStep::Offline => vec![
                "install".into(),
                "--global".into(),
                "--prefix=../staged-prefix".into(),
                "--package-lock=false".into(),
                format!("{}@{}", self.package, self.version),
                "--offline".into(),
            ],
        };
        args.push(format!("--registry={}", self.scope.registry().url()));
        args.extend(
            [
                "--ignore-scripts",
                "--omit=dev",
                "--cache=../cache",
                "--userconfig=../npmrc",
                "--globalconfig=../global-npmrc",
                "--audit=false",
                "--fund=false",
            ]
            .map(String::from),
        );
        args
    }
}

/// Use a new isolated root for each scope, even for two official resolutions.
/// Create empty npmrc and global-npmrc files, clear inherited npm settings, and
/// use a trusted runtime. Bound reads and reject metadata redirects. Keep the
/// exact verified lock and private cache together through download and staging.
/// Disallow scripts throughout. Stage any native payload with host code.
pub trait NpmHost {
    fn official_metadata(&mut self, url: &str, cancel: &AtomicBool) -> NpmResult<Vec<u8>>;

    fn resolve_lock(
        &mut self,
        command: &NpmCommand<'_>,
        manifest: &[u8],
        cancel: &AtomicBool,
    ) -> NpmResult<Vec<u8>>;

    fn download(
        &mut self,
        command: &NpmCommand<'_>,
        lock: &[u8],
        cancel: &AtomicBool,
    ) -> NpmResult<()>;

    /// Check the actual downloaded bytes and platform payload, even after exit 0.
    fn verify_download(
        &mut self,
        command: &NpmCommand<'_>,
        lock: &[u8],
        cancel: &AtomicBool,
    ) -> NpmResult<()>;

    /// Only write inside this candidate. No live prefix writes are allowed.
    fn install_offline(
        &mut self,
        command: &NpmCommand<'_>,
        lock: &[u8],
        cancel: &AtomicBool,
    ) -> NpmResult<()>;

    /// Verify the installed dependencies and native executable against the
    /// checked lock and return the observed version from the staged package.
    fn verify_staged(
        &mut self,
        command: &NpmCommand<'_>,
        lock: &[u8],
        cancel: &AtomicBool,
    ) -> NpmResult<String>;

    /// Seal cancellation immediately before atomic promotion. Verify the live
    /// version, roll back on failure and return Recovery if recovery is pending.
    fn commit(&mut self, command: &NpmCommand<'_>, cancel: &AtomicBool) -> NpmResult<()>;

    /// Best effort, idempotent, only for this transaction's temporary scope.
    fn cleanup(&mut self, scope: NpmScope);
}

fn active(cancel: &AtomicBool) -> NpmResult<()> {
    if cancel.load(Ordering::Acquire) {
        Err(NpmFailure::Cancelled)
    } else {
        Ok(())
    }
}

fn cancellable<T>(cancel: &AtomicBool, operation: impl FnOnce() -> NpmResult<T>) -> NpmResult<T> {
    active(cancel)?;
    let result = operation();
    if !matches!(result, Err(NpmFailure::Recovery)) {
        active(cancel)?;
    }
    result
}

fn prepare_candidate(
    host: &mut impl NpmHost,
    command: &mut NpmCommand<'_>,
    manifest: &[u8],
    metadata: &[u8],
    reference: &[u8],
    cancel: &AtomicBool,
) -> NpmResult<Vec<u8>> {
    command.step = NpmStep::Resolve;
    let lock = cancellable(cancel, || host.resolve_lock(command, manifest, cancel))?;
    npm_manifest::verify_package_locks(
        command.package,
        command.version,
        metadata,
        reference,
        &lock,
    )
    .map_err(|_| NpmFailure::CandidateLock)?;
    command.step = NpmStep::Download;
    cancellable(cancel, || host.download(command, &lock, cancel))?;
    cancellable(cancel, || host.verify_download(command, &lock, cancel))?;
    Ok(lock)
}

fn finish_candidate(
    host: &mut impl NpmHost,
    command: &mut NpmCommand<'_>,
    lock: &[u8],
    cancel: &AtomicBool,
) -> NpmResult<()> {
    command.step = NpmStep::Offline;
    cancellable(cancel, || host.install_offline(command, lock, cancel))?;
    let installed = cancellable(cancel, || host.verify_staged(command, lock, cancel))?;
    if installed != command.version {
        return Err(NpmFailure::Staged);
    }
    active(cancel)?;
    // The commit result is authoritative. Late cancellation cannot undo it.
    host.commit(command, cancel)
}

pub fn run_npm_install(
    host: &mut impl NpmHost,
    request: NpmRequest<'_>,
    cancel: &AtomicBool,
) -> NpmResult<NpmInstalled> {
    active(cancel)?;
    let os = match request.os {
        "windows" => "win32",
        "macos" => "darwin",
        "linux" => "linux",
        _ => return Err(NpmFailure::Unsupported),
    };
    let cpu = match request.arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return Err(NpmFailure::Unsupported),
    };
    let (package, recommended) = match request.tool {
        Tool::Claude => ("@anthropic-ai/claude-code", "2.1.347"),
        Tool::Codex => ("@openai/codex", "0.177.4"),
        Tool::Grok if os != "win32" => ("@xai-official/grok", "1.0.112"),
        _ => return Err(NpmFailure::Unsupported),
    };
    let selector = match request.version {
        NpmVersion::Recommended => recommended,
        NpmVersion::Latest => "latest",
        NpmVersion::Exact(v) if ExactVersion::parse(v).is_some() => v,
        NpmVersion::Exact(_) => return Err(NpmFailure::Version),
    };
    let url = format!(
        "{}/{}/{}",
        NpmRegistry::Official.url(),
        package.replace('/', "%2f"),
        selector.replace('+', "%2B"),
    );
    let metadata = cancellable(cancel, || host.official_metadata(&url, cancel))
        .map_err(|e| e.official(NpmFailure::Official))?;
    if metadata.len() > METADATA_LIMIT {
        return Err(NpmFailure::Official);
    }
    #[derive(serde::Deserialize)]
    struct Published {
        version: String,
    }
    let Published { version } =
        serde_json::from_slice(&metadata).map_err(|_| NpmFailure::Official)?;
    if selector != "latest" && selector != version {
        return Err(NpmFailure::Official);
    }
    // Validate the whole release before any npm command, including duplicate
    // fields, exact version, canonical tarball URL and SHA-512.
    npm_manifest::release(&metadata, package, &version).map_err(|_| NpmFailure::Official)?;
    let manifest = serde_json::to_vec(&serde_json::json!({
        "name": "xingmang-cli-resolution", "version": "1.0.0", "private": true,
        "dependencies": { (package): version },
    }))
    .map_err(|_| NpmFailure::Version)?;
    let mut command = NpmCommand {
        tool: request.tool,
        package,
        version: &version,
        os,
        cpu,
        scope: NpmScope::Reference,
        step: NpmStep::Resolve,
    };
    let reference = cancellable(cancel, || host.resolve_lock(&command, &manifest, cancel));
    if !matches!(reference, Err(NpmFailure::Recovery)) {
        host.cleanup(NpmScope::Reference);
    }
    let reference = reference.map_err(|e| e.official(NpmFailure::ReferenceLock))?;
    // Fail a malformed official graph before contacting either candidate.
    npm_manifest::verify_package_locks(package, &version, &metadata, &reference, &reference)
        .map_err(|_| NpmFailure::ReferenceLock)?;

    for registry in [request.first, request.first.other()] {
        active(cancel)?;
        command.scope = NpmScope::Candidate(registry);
        let prepared =
            prepare_candidate(host, &mut command, &manifest, &metadata, &reference, cancel);
        // Only retry source failures before any installation. A failed or
        // uncertain local write must never be replayed on the second route.
        let retry = matches!(
            prepared,
            Err(NpmFailure::Source | NpmFailure::MissingNative | NpmFailure::CandidateLock)
        );
        let result = prepared.and_then(|lock| finish_candidate(host, &mut command, &lock, cancel));
        if !matches!(result, Err(NpmFailure::Recovery)) {
            host.cleanup(command.scope);
        }
        if retry && registry == request.first {
            continue;
        }
        result?;
        return Ok(NpmInstalled { version, registry });
    }
    Err(NpmFailure::Source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde_json::{Value, json};

    const REFERENCE: NpmScope = NpmScope::Reference;
    const MIRROR: NpmScope = NpmScope::Candidate(NpmRegistry::Mirror);
    const OFFICIAL: NpmScope = NpmScope::Candidate(NpmRegistry::Official);

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Event {
        Metadata,
        Resolve(NpmScope),
        Download(NpmScope),
        Native(NpmScope),
        Offline(NpmScope),
        Staged(NpmScope),
        Commit(NpmScope),
        Clean(NpmScope),
    }
    use Event::*;

    #[derive(Default)]
    struct Fake {
        events: Vec<Event>,
        cancel_at: Option<Event>,
        fail: Option<(Event, NpmFailure)>,
        corrupt: Option<NpmScope>,
        wrong_release: bool,
        wrong_stage: bool,
        lock: Vec<u8>,
    }

    fn sri(n: u8) -> String {
        format!("sha512-{}", STANDARD.encode([n; 64]))
    }

    impl Fake {
        fn event(&mut self, event: Event, cancel: &AtomicBool) -> NpmResult<()> {
            self.events.push(event);
            if self.cancel_at == Some(event) {
                cancel.store(true, Ordering::Release);
            }
            if let Some((at, error)) = self.fail
                && at == event
            {
                return Err(error);
            }
            Ok(())
        }

        fn run(&mut self, request: NpmRequest<'_>) -> NpmResult<NpmInstalled> {
            run_npm_install(self, request, &AtomicBool::new(false))
        }
    }

    fn request() -> NpmRequest<'static> {
        NpmRequest {
            tool: Tool::Codex,
            os: "windows",
            arch: "x86_64",
            version: NpmVersion::Recommended,
            first: NpmRegistry::Mirror,
        }
    }

    impl NpmHost for Fake {
        fn official_metadata(&mut self, url: &str, cancel: &AtomicBool) -> NpmResult<Vec<u8>> {
            self.event(Metadata, cancel)?;
            let path = url.strip_prefix("https://registry.npmjs.org/").unwrap();
            let (name, selector) = path.split_once('/').unwrap();
            let name = name.replace("%2f", "/");
            let base = name.split_once('/').unwrap().1;
            let version = if selector == "latest" || self.wrong_release {
                "2.3.4"
            } else {
                selector
            };
            let tarball = format!("https://registry.npmjs.org/{name}/-/{base}-{version}.tgz");
            Ok(json!({
                "name": name, "version": version,
                "dist": {"integrity": sri(1), "tarball": tarball}
            })
            .to_string()
            .into_bytes())
        }

        fn resolve_lock(
            &mut self,
            cmd: &NpmCommand<'_>,
            manifest: &[u8],
            cancel: &AtomicBool,
        ) -> NpmResult<Vec<u8>> {
            self.event(Resolve(cmd.scope), cancel)?;
            let parsed: Value = serde_json::from_slice(manifest).unwrap();
            assert_eq!(parsed["dependencies"], json!({(cmd.package): cmd.version}));
            assert_eq!(cmd.step(), NpmStep::Resolve);
            let args = cmd.argv();
            assert!(args.contains(&"--package-lock-only".into()));
            assert!(args.contains(&"--ignore-scripts".into()));
            assert!(args.contains(&format!("--registry={}", cmd.scope.registry().url())));
            let direct = format!("node_modules/{}", cmd.package);
            let corrupt = self.corrupt == Some(cmd.scope);
            self.lock = json!({
                "lockfileVersion": 3,
                "packages": {
                    "": parsed,
                    (direct): {
                        "version": cmd.version,
                        "integrity": sri(if corrupt && cmd.scope == REFERENCE { 9 } else { 1 }),
                        "dependencies": { "test-dependency": "1.0.0" }
                    },
                    "node_modules/test-dependency": {
                        "version": "1.0.0", "integrity": sri(if corrupt { 8 } else { 2 })
                    }
                }
            })
            .to_string()
            .into_bytes();
            Ok(self.lock.clone())
        }

        fn download(
            &mut self,
            cmd: &NpmCommand<'_>,
            lock: &[u8],
            cancel: &AtomicBool,
        ) -> NpmResult<()> {
            self.event(Download(cmd.scope), cancel)?;
            assert_eq!(cmd.step(), NpmStep::Download);
            assert_eq!(self.lock, lock);
            let args = cmd.argv();
            assert_eq!(args[0], "ci");
            assert!(args.contains(&"--ignore-scripts".into()));
            assert!(args.contains(&"--replace-registry-host=always".into()));
            Ok(())
        }

        fn verify_download(
            &mut self,
            cmd: &NpmCommand<'_>,
            lock: &[u8],
            cancel: &AtomicBool,
        ) -> NpmResult<()> {
            assert_eq!(self.lock, lock);
            self.event(Native(cmd.scope), cancel)
        }

        fn install_offline(
            &mut self,
            cmd: &NpmCommand<'_>,
            lock: &[u8],
            cancel: &AtomicBool,
        ) -> NpmResult<()> {
            self.event(Offline(cmd.scope), cancel)?;
            assert_eq!(self.lock, lock);
            assert_eq!(cmd.step(), NpmStep::Offline);
            let args = cmd.argv();
            for flag in ["--ignore-scripts", "--offline", "--cache=../cache"] {
                assert!(args.iter().any(|arg| arg == flag));
            }
            if cmd.tool == Tool::Grok {
                assert_eq!(args[0], "ci");
                assert!(!args.contains(&"--global".into()));
            } else {
                assert!(args.contains(&format!("{}@{}", cmd.package, cmd.version)));
                assert!(args.contains(&"--prefix=../staged-prefix".into()));
            }
            Ok(())
        }

        fn verify_staged(
            &mut self,
            cmd: &NpmCommand<'_>,
            lock: &[u8],
            cancel: &AtomicBool,
        ) -> NpmResult<String> {
            self.event(Staged(cmd.scope), cancel)?;
            assert_eq!(self.lock, lock);
            let version = if self.wrong_stage {
                "0.0.1"
            } else {
                cmd.version
            };
            Ok(version.into())
        }

        fn commit(&mut self, cmd: &NpmCommand<'_>, cancel: &AtomicBool) -> NpmResult<()> {
            self.event(Commit(cmd.scope), cancel)
        }

        fn cleanup(&mut self, scope: NpmScope) {
            self.events.push(Clean(scope));
        }
    }

    #[test]
    fn resolves_the_official_release_and_two_independent_locks_even_if_official_first() {
        for (tool, os, version, expected) in [
            (Tool::Codex, "windows", NpmVersion::Recommended, "0.177.4"),
            (Tool::Claude, "macos", NpmVersion::Latest, "2.3.4"),
            (Tool::Grok, "linux", NpmVersion::Exact("1.2.3"), "1.2.3"),
        ] {
            let mut host = Fake::default();
            let result = host.run(NpmRequest {
                tool,
                os,
                version,
                first: NpmRegistry::Official,
                ..request()
            });
            assert_eq!(result.unwrap().version, expected);
            assert_eq!(
                host.events,
                [
                    Metadata,
                    Resolve(REFERENCE),
                    Clean(REFERENCE),
                    Resolve(OFFICIAL),
                    Download(OFFICIAL),
                    Native(OFFICIAL),
                    Offline(OFFICIAL),
                    Staged(OFFICIAL),
                    Commit(OFFICIAL),
                    Clean(OFFICIAL),
                ]
            );
        }
    }

    #[test]
    fn rejects_invalid_requests_before_any_host_operation() {
        let mut host = Fake::default();
        for invalid in ["latest", "1", "^1.2.3", "1.2.3 --global", "file:x", "../x"] {
            let mut input = request();
            input.version = NpmVersion::Exact(invalid);
            assert_eq!(host.run(input), Err(NpmFailure::Version));
        }
        for tool in [Tool::Grok, Tool::AntigravityCli] {
            let input = NpmRequest { tool, ..request() };
            assert_eq!(host.run(input), Err(NpmFailure::Unsupported));
        }
        for (os, arch) in [("linux", "x86"), ("android", "aarch64")] {
            let input = NpmRequest {
                os,
                arch,
                ..request()
            };
            assert_eq!(host.run(input), Err(NpmFailure::Unsupported));
        }
        assert!(host.events.is_empty());
    }

    #[test]
    fn never_uses_a_mirror_as_the_reference() {
        let mut host = Fake {
            wrong_release: true,
            ..Fake::default()
        };
        assert_eq!(host.run(request()), Err(NpmFailure::Official));
        assert_eq!(host.events, [Metadata]);
        let mut host = Fake {
            corrupt: Some(REFERENCE),
            ..Fake::default()
        };
        assert_eq!(host.run(request()), Err(NpmFailure::ReferenceLock));
        assert_eq!(
            host.events,
            [Metadata, Resolve(REFERENCE), Clean(REFERENCE)]
        );
    }

    #[test]
    fn cleans_before_switching_and_never_downloads_a_different_transitive_graph() {
        let mut host = Fake {
            corrupt: Some(MIRROR),
            ..Fake::default()
        };
        assert_eq!(host.run(request()).unwrap().registry, NpmRegistry::Official);
        assert_eq!(
            host.events[3..6],
            [Resolve(MIRROR), Clean(MIRROR), Resolve(OFFICIAL)]
        );
        let mut host = Fake {
            fail: Some((Native(MIRROR), NpmFailure::MissingNative)),
            corrupt: Some(OFFICIAL),
            ..Fake::default()
        };
        assert_eq!(host.run(request()), Err(NpmFailure::CandidateLock));
        assert!(!host.events.contains(&Offline(MIRROR)));
        assert!(!host.events.contains(&Download(OFFICIAL)));
        assert_eq!(host.events.last(), Some(&Clean(OFFICIAL)));
    }

    #[test]
    fn honors_cancellation_between_every_step_but_never_replays_a_completed_commit() {
        for at in [
            Metadata,
            Resolve(REFERENCE),
            Resolve(MIRROR),
            Download(MIRROR),
            Native(MIRROR),
            Offline(MIRROR),
            Staged(MIRROR),
        ] {
            let mut host = Fake {
                cancel_at: Some(at),
                ..Fake::default()
            };
            assert_eq!(host.run(request()), Err(NpmFailure::Cancelled));
            host.events.retain(|e| !matches!(e, Clean(_)));
            assert_eq!(host.events.last(), Some(&at));
        }
        let mut host = Fake {
            cancel_at: Some(Commit(MIRROR)),
            ..Fake::default()
        };
        assert!(host.run(request()).is_ok());
    }

    #[test]
    fn local_failures_staging_and_uncertain_commits_are_terminal() {
        for (at, reason) in [
            (Download(MIRROR), NpmFailure::Machine),
            (Offline(MIRROR), NpmFailure::Source),
            (Commit(MIRROR), NpmFailure::Recovery),
        ] {
            let mut host = Fake {
                fail: Some((at, reason)),
                ..Fake::default()
            };
            assert_eq!(host.run(request()), Err(reason));
            assert!(!host.events.contains(&Resolve(OFFICIAL)));
            assert_eq!(
                host.events.contains(&Clean(MIRROR)),
                reason != NpmFailure::Recovery
            );
        }
        let mut host = Fake {
            wrong_stage: true,
            ..Fake::default()
        };
        assert_eq!(host.run(request()), Err(NpmFailure::Staged));
        assert!(!host.events.contains(&Commit(MIRROR)));
    }
}
