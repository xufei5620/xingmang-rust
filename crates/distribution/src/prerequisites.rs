//! Git and Python policy from snapshot 79806382. Only the host can probe,
//! download, verify Authenticode or run a queued installer. Report observations
//! for one job in order. Never deserialize observations from a UI or a server.
use crate::{Order, transfer::same_hex};
use reqwest::Url;
use serde_json::Value;
use std::{collections::VecDeque, time::Duration};
use xingmang_install_core::{Outcome, Platform, Tool};
use xingmang_tool_planner::Runtime;

const MIB: u64 = 1024 * 1024;
pub const GIT_VERSION: &str = "2.55.0.5";
pub const GIT_TAG: &str = "v2.55.0.windows.5";
pub const GIT_BYTES: std::ops::RangeInclusive<u64> = 20 * MIB..=200 * MIB;
pub const PYTHON_BYTES: std::ops::RangeInclusive<u64> = 10 * MIB..=80 * MIB;
pub const PYTHON_INDEX: &str =
    "https://www.python.org/api/v2/downloads/release/?version=3&is_published=true";
const RELEASE_ROOT: &str = "https://www.python.org/api/v2/downloads/release/";
pub const INDEX_LIMIT: usize = 512 * 1024;
pub const FILES_LIMIT: usize = 256 * 1024;
pub const METADATA_TIMEOUT: Duration = Duration::from_secs(30);
pub const DOWNLOAD_STALL: Duration = Duration::from_secs(180);
pub const DOWNLOAD_CEILING: Duration = Duration::from_secs(1800);
pub const INSTALL_AWAKE_TIMEOUT: Duration = Duration::from_secs(900);
pub const SIGNATURE_TIMEOUT: Duration = Duration::from_secs(60);
pub const PYTHON_USER_ENTRY: &str = r"Programs\Python\Python312\python.exe";
pub const LINUX_GIT_GUIDANCE: &str = "sudo apt install -y git";
pub const MAC_REQUEST: (&str, &[&str]) = ("/usr/bin/xcode-select", &["--install"]);
pub const MAC_POLL_INTERVAL: Duration = Duration::from_secs(5);
pub const WINGET_ARGS: &[&str] = &[
    "install",
    "--id",
    "Python.Python.3.12",
    "--exact",
    "--source",
    "winget",
    "--scope",
    "user",
    "--silent",
    "--accept-package-agreements",
    "--accept-source-agreements",
    "--disable-interactivity",
];
pub const PYTHON_ARGS: &[&str] = &[
    "/quiet",
    "InstallAllUsers=0",
    "PrependPath=1",
    "Include_launcher=1",
    "InstallLauncherAllUsers=0",
    "Include_pip=1",
    "Include_test=0",
    "Shortcuts=0",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Architecture {
    X64,
    Arm64,
}

impl Architecture {
    pub fn parse(arch: &str) -> Option<Self> {
        match arch {
            "x64" | "x86_64" => Some(Self::X64),
            "arm64" | "aarch64" => Some(Self::Arm64),
            _ => None,
        }
    }
}

pub enum GitScope<'a> {
    TrustedOnly,
    SameUser { local_app_data: &'a str },
}

/// Never put a user-writable directory on the machine PATH at high integrity.
/// The host resolves both the staging directory and LocalAppData independently.
pub fn git_args(scope: GitScope<'_>) -> Result<Vec<String>, Failure> {
    let mut args = [
        "/VERYSILENT",
        "/SUPPRESSMSGBOXES",
        "/NORESTART",
        "/NOCANCEL",
        "/SP-",
    ]
    .map(String::from)
    .to_vec();
    if let GitScope::SameUser { local_app_data } = scope {
        let path = local_app_data.trim().replace('/', "\\");
        let path = path.trim_end_matches('\\');
        if !path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            || !path.get(1..).is_some_and(|s| s.starts_with(":\\"))
            || path[3..].split('\\').any(|part| {
                part.is_empty()
                    || part.ends_with(['.', ' '])
                    || part.contains([':', '"', '\0', '\r', '\n'])
            })
        {
            return Err(Failure::InvalidUserDirectory);
        }
        args.push(format!(r"/DIR={path}\Programs\Git"));
    }
    Ok(args)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GitSource {
    Mirror,
    Official,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GitPackage {
    pub arch: Architecture,
    pub source: GitSource,
}

impl GitPackage {
    pub fn ordered(arch: Architecture, order: Order) -> [Self; 2] {
        use GitSource::*;
        let sources = if order == Order::OfficialFirst {
            [Official, Mirror]
        } else {
            [Mirror, Official]
        };
        sources.map(|source| Self { arch, source })
    }

    pub fn file_name(self) -> String {
        let suffix = match self.arch {
            Architecture::X64 => "64-bit",
            Architecture::Arm64 => "arm64",
        };
        format!("Git-{GIT_VERSION}-{suffix}.exe")
    }

    pub fn staging_name(self) -> String {
        let prefix = match self.source {
            GitSource::Mirror => "npmmirror",
            GitSource::Official => "official",
        };
        format!("{prefix}-{}", self.file_name())
    }

    pub fn url(self) -> String {
        let root = match self.source {
            GitSource::Mirror => "https://npmmirror.com/mirrors/git-for-windows",
            GitSource::Official => "https://github.com/git-for-windows/git/releases/download",
        };
        format!("{root}/{GIT_TAG}/{}", self.file_name())
    }

    pub fn sha256(self) -> &'static str {
        match self.arch {
            Architecture::X64 => "d065a4e23c3d9a6b5073d609b5be0830227ec3ca053c083ba385061ddfaf94c6",
            Architecture::Arm64 => {
                "c955de342b1465bc637f0e71fddf4e28e8d0b829668ec1866ab32a839303e8e3"
            }
        }
    }

    /// Create a fresh chain on every attempt, including a resumed request.
    pub fn request(self) -> GitRequest {
        GitRequest {
            package: self,
            current: Url::parse(&self.url()).expect("static Git release URL"),
            previous: Vec::new(),
        }
    }
}

// Signed redirects are short-lived. Neither logging nor the receipt should retain them.
pub struct GitRequest {
    package: GitPackage,
    current: Url,
    previous: Vec<Url>,
}

#[derive(Debug)]
pub struct GitLanding(GitPackage);

fn allowed_git_url(url: &Url) -> bool {
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    let prefix = match url.host_str() {
        Some("objects.githubusercontent.com" | "release-assets.githubusercontent.com") => {
            return true;
        }
        Some("npmmirror.com") => "/mirrors/git-for-windows/",
        Some("cdn.npmmirror.com") => "/binaries/git-for-windows/",
        Some("registry.npmmirror.com") => "/-/binary/git-for-windows/",
        Some("github.com") => "/git-for-windows/git/releases/download/",
        _ => return false,
    };
    url.path().starts_with(prefix) && url.query().is_none()
}

impl GitRequest {
    pub fn url(&self) -> &str {
        self.current.as_str()
    }

    /// With automatic redirects disabled, check the reported URL before
    /// interpreting each response. None means fetch the new url() manually.
    pub fn response(
        &mut self,
        status: u16,
        actual: &str,
        location: Option<&str>,
    ) -> Result<Option<GitLanding>, Failure> {
        if Url::parse(actual).ok().as_ref() != Some(&self.current) {
            return Err(Failure::UnexpectedUrl);
        }
        match status {
            200..=299 => Ok(Some(GitLanding(self.package))),
            301 | 302 | 303 | 307 | 308 if self.previous.len() < 5 => {
                let next = location
                    .filter(|s| !s.is_empty() && !s.contains('\\'))
                    .and_then(|s| self.current.join(s).ok())
                    .filter(|u| {
                        allowed_git_url(u) && u != &self.current && !self.previous.contains(u)
                    })
                    .ok_or(Failure::UnexpectedUrl)?;
                self.previous
                    .push(std::mem::replace(&mut self.current, next));
                Ok(None)
            }
            301 | 302 | 303 | 307 | 308 => Err(Failure::UnexpectedUrl),
            _ => Err(Failure::Download),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PythonRelease {
    version: String,
    id: u64,
}

impl PythonRelease {
    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn files_url(&self) -> String {
        format!(
            "https://www.python.org/api/v2/downloads/release_file/?os=1&release={}",
            self.id
        )
    }

    pub fn asset(&self, arch: Architecture, files: &[u8]) -> Option<PythonAsset> {
        if files.len() > FILES_LIMIT {
            return None;
        }
        let entries: Vec<Value> = serde_json::from_slice(files).ok()?;
        let (name, suffix) = match arch {
            Architecture::X64 => ("Windows installer (64-bit)", "amd64"),
            Architecture::Arm64 => ("Windows installer (ARM64)", "arm64"),
        };
        let release = format!("{RELEASE_ROOT}{}/", self.id);
        let file_name = format!("python-{}-{suffix}.exe", self.version);
        let url = format!(
            "https://www.python.org/ftp/python/{}/{file_name}",
            self.version
        );
        let mut matches = entries.iter().filter_map(|entry| {
            let size = entry.get("filesize")?.as_u64()?;
            (entry.get("name")?.as_str()? == name
                && entry.get("release")?.as_str()? == release
                && entry.get("url")?.as_str()? == url
                && PYTHON_BYTES.contains(&size))
            .then_some(size)
        });
        let size = matches.next()?;
        matches.next().is_none().then(|| PythonAsset {
            release: self.clone(),
            arch,
            file_name,
            url,
            size,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PythonAsset {
    pub release: PythonRelease,
    pub arch: Architecture,
    pub file_name: String,
    pub url: String,
    pub size: u64,
}

/// Some newer security-only releases have no Windows EXE. Request file
/// lists newest first and retain the feed order when versions compare equal.
pub fn python_releases(index: &[u8]) -> Vec<PythonRelease> {
    if index.len() > INDEX_LIMIT {
        return Vec::new();
    }
    let Ok(entries) = serde_json::from_slice::<Vec<Value>>(index) else {
        return Vec::new();
    };
    let mut releases: Vec<_> = entries
        .iter()
        .filter_map(|entry| {
            if !entry.get("is_published")?.as_bool()?
                || entry.get("pre_release").and_then(Value::as_bool) == Some(true)
            {
                return None;
            }
            let patch = entry
                .get("name")?
                .as_str()?
                .trim()
                .strip_prefix("Python 3.12.")?;
            let id = entry
                .get("resource_uri")?
                .as_str()?
                .trim()
                .strip_prefix(RELEASE_ROOT)?
                .strip_suffix('/')?;
            if patch.is_empty()
                || !patch.bytes().all(|c| c.is_ascii_digit())
                || (patch.len() > 1 && patch.starts_with('0'))
                || !id.bytes().all(|c| c.is_ascii_digit())
            {
                return None;
            }
            let id = id.parse().ok()?;
            (1..=9_007_199_254_740_991)
                .contains(&id)
                .then(|| PythonRelease {
                    version: format!("3.12.{patch}"),
                    id,
                })
        })
        .collect();
    releases.sort_by(|a, b| {
        b.version
            .len()
            .cmp(&a.version.len())
            .then_with(|| b.version.cmp(&a.version))
    });
    releases
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Probe,
    Architecture,
    InvalidUserDirectory,
    UnexpectedUrl,
    Download,
    NoRelease,
    NoAsset,
    Size,
    Digest,
    FileChanged,
    Publisher,
    Install,
    GitMissingAfterInstall,
    PythonMissingAfterInstall,
    LicensePending,
    AppleRequest,
    AppleToolsMissing,
}

/// SHA-256 and size computed by the host once while streaming and again
/// from the same regular file just before use. Content-Length is optional.
pub struct FileProof {
    pub declared: Option<u64>,
    pub bytes: u64,
    pub sha256: [u8; 32],
    pub regular_file: bool,
    pub disk_bytes: u64,
    pub disk_sha256: [u8; 32],
}

impl FileProof {
    fn check(&self, expected: std::ops::RangeInclusive<u64>) -> Result<(), Failure> {
        if !expected.contains(&self.bytes) || self.declared.is_some_and(|n| n != self.bytes) {
            return Err(Failure::Size);
        }
        if !self.regular_file || self.disk_bytes != self.bytes || self.disk_sha256 != self.sha256 {
            return Err(Failure::FileChanged);
        }
        Ok(())
    }
}

pub struct Signature<'a> {
    pub status: &'a str,
    pub subject: &'a str,
}

impl Signature<'_> {
    pub fn python_foundation(&self) -> bool {
        let cn = self.subject.split(',').find_map(|field| {
            let (key, value) = field.trim().split_once('=')?;
            key.eq_ignore_ascii_case("CN").then(|| value.trim())
        });
        self.status.eq_ignore_ascii_case("valid") && cn == Some("Python Software Foundation")
    }
}

pub fn is_python_312(version: &str) -> bool {
    let text = version.trim();
    let core = match text.split_once(char::is_whitespace) {
        Some((prefix, rest)) if prefix.eq_ignore_ascii_case("python") => rest.trim_start(),
        _ => text,
    };
    core == "3.12" || core.starts_with("3.12.")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    Git(GitSource),
    Winget,
    PythonOrg,
    Apple,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pending {
    Unconfirmed,
    TimedOut,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Completion {
    Unchanged(Option<String>),
    Installed {
        source: Source,
        version: Option<String>,
    },
    LinuxGitGuidance,
    UserManagedPython,
    Pending(Pending),
    Cancelled,
    Failed(Failure),
}

impl Completion {
    pub fn path_refresh_required(&self) -> bool {
        matches!(self, Self::Installed { source, .. } if *source != Source::Apple)
    }

    pub fn refresh_grok_hooks(&self) -> bool {
        matches!(
            self,
            Self::Installed {
                source: Source::Git(_),
                ..
            }
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Step {
    DownloadGit(GitPackage),
    InstallGit(GitPackage),
    RecheckGit(GitSource),
    ResolveSystemWinget,
    InstallWithWinget,
    PythonIndex,
    PythonFiles(PythonRelease),
    DownloadPython(PythonAsset),
    InstallPython(PythonAsset),
    RecheckPython(Source),
    AppleShim,
    RequestAppleTools,
    RecheckAppleTools,
    PollAppleTools,
    FinalAppleCheck,
    Done(Completion),
}

impl Step {
    /// The host holds the download route only while resolving and fetching
    /// the python.org fallback. Winget manages its own network access.
    pub fn needs_python_route(&self) -> bool {
        matches!(
            self,
            Self::PythonIndex | Self::PythonFiles(_) | Self::DownloadPython(_)
        )
    }
}

pub enum Probe<'a> {
    Found(Option<&'a str>),
    Missing,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppleReply {
    Prompted,
    AlreadyInstalled,
    Failed,
}

impl AppleReply {
    pub fn from_exit(code: i32, output: &str) -> Self {
        if code == 0 {
            Self::Prompted
        } else if output.to_ascii_lowercase().contains("already installed") {
            Self::AlreadyInstalled
        } else {
            Self::Failed
        }
    }
}

pub struct ApplePoll<'a> {
    pub elapsed: Duration,
    /// None means the shim is not usable. Some(None) is usable, version unknown.
    pub git: Option<Option<&'a str>>,
    /// None means the host could not observe the installer process.
    pub running: Option<bool>,
}

/// All network observations refer to successful manual HTTP requests.
/// A transport error (including any redirect from python.org) is Failed.
/// Report a Git download failure only after exhausting same-source resumes.
pub enum Event<'a> {
    Failed,
    Cancelled,
    GitFile(GitLanding, FileProof),
    Exit(i32),
    GitProbe(Probe<'a>),
    /// Only a protected Microsoft App Installer package, resolved to its
    /// canonical regular winget.exe under WindowsApps. Never search PATH.
    SystemWingetVerified,
    Metadata {
        url: &'a str,
        bytes: &'a [u8],
    },
    PythonFile {
        url: &'a str,
        proof: FileProof,
        signature: Signature<'a>,
    },
    PythonProbe {
        /// The host matched the canonical regular file under LocalAppData
        /// against PYTHON_USER_ENTRY, without using the WindowsApps alias.
        canonical_user_entry: bool,
        version: &'a str,
        signature: Signature<'a>,
    },
    AppleShim {
        license_pending: bool,
    },
    AppleReply(AppleReply),
    ApplePoll(ApplePoll<'a>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReportError {
    Stale,
    UnexpectedEvent,
}

pub struct Workflow {
    step: Step,
    revision: u64,
    arch: Option<Architecture>,
    alternate: Option<GitPackage>,
    releases: VecDeque<PythonRelease>,
    seen_apple_installer: bool,
    missing_polls: u8,
}

fn installed(source: Source, version: Option<&str>) -> Step {
    Step::Done(Completion::Installed {
        source,
        version: version.map(str::to_owned),
    })
}

fn failed(reason: Failure) -> Step {
    Step::Done(Completion::Failed(reason))
}

impl Workflow {
    /// Only an actual runtime probe can skip an install. A candidate file
    /// from tool-planner's detection is insufficient. None delegates Node/npm.
    pub fn start(
        platform: Platform,
        runtime: Runtime,
        arch: &str,
        order: Order,
        probe: Probe<'_>,
    ) -> Option<Self> {
        use Platform::*;
        use Runtime::*;
        let arch = Architecture::parse(arch);
        let mut alternate = None;
        let step = match (runtime, platform, probe) {
            (Node | Npm, _, _) => return None,
            (_, _, Probe::Failed) => failed(Failure::Probe),
            (Git, _, Probe::Found(version)) => {
                Step::Done(Completion::Unchanged(version.map(str::to_owned)))
            }
            (Python, _, Probe::Found(Some(version))) if !version.trim().is_empty() => {
                Step::Done(Completion::Unchanged(Some(version.to_owned())))
            }
            (Python, Linux | Mac, _) => Step::Done(Completion::UserManagedPython),
            (Git, Linux, _) => Step::Done(Completion::LinuxGitGuidance),
            (Git, Mac, _) => Step::AppleShim,
            (_, Windows, _) if arch.is_none() => failed(Failure::Architecture),
            (Python, Windows, _) => Step::ResolveSystemWinget,
            (Git, Windows, _) => {
                let [first, second] = GitPackage::ordered(arch?, order);
                alternate = Some(second);
                Step::DownloadGit(first)
            }
        };
        Some(Self {
            step,
            revision: 0,
            arch,
            alternate,
            releases: VecDeque::new(),
            seen_apple_installer: false,
            missing_polls: 0,
        })
    }

    pub fn current(&self) -> (u64, &Step) {
        (self.revision, &self.step)
    }

    /// macOS serializes only the request, not the subsequent hour of polling.
    /// Windows holds its runtime job until completion.
    pub fn needs_queue(&self) -> bool {
        !matches!(
            self.step,
            Step::AppleShim
                | Step::RecheckAppleTools
                | Step::PollAppleTools
                | Step::FinalAppleCheck
                | Step::Done(_)
        )
    }

    fn retry_git(&mut self, reason: Failure) -> Step {
        self.alternate
            .take()
            .map_or_else(|| failed(reason), Step::DownloadGit)
    }

    fn next_release(&mut self) -> Step {
        self.releases
            .pop_front()
            .map_or_else(|| failed(Failure::NoAsset), Step::PythonFiles)
    }

    fn apple_poll(&mut self, poll: ApplePoll<'_>) -> Step {
        if let Some(version) = poll.git {
            return installed(Source::Apple, version);
        }
        match poll.running {
            Some(true) => {
                self.seen_apple_installer = true;
                self.missing_polls = 0;
            }
            Some(false) if self.seen_apple_installer => {
                self.missing_polls += 1;
                if self.missing_polls >= 2 {
                    // A successful installation also closes Apple's window.
                    return Step::FinalAppleCheck;
                }
            }
            _ => {}
        }
        if !self.seen_apple_installer && poll.elapsed >= Duration::from_secs(60) {
            Step::Done(Completion::Pending(Pending::Unconfirmed))
        } else if poll.elapsed >= Duration::from_secs(3600) {
            Step::Done(Completion::Pending(Pending::TimedOut))
        } else {
            Step::PollAppleTools
        }
    }

    /// A late reply from the previous mirror or a previous Python release
    /// cannot satisfy the next step. A rejected event leaves the job intact.
    pub fn report(&mut self, revision: u64, event: Event<'_>) -> Result<&Step, ReportError> {
        if revision != self.revision {
            return Err(ReportError::Stale);
        }
        use Step::*;
        let next = match (&self.step, event) {
            (Done(_), _) => return Err(ReportError::UnexpectedEvent),
            (_, Event::Cancelled) => Done(Completion::Cancelled),

            (DownloadGit(pkg), Event::GitFile(landing, proof)) if landing.0 == *pkg => {
                match proof.check(GIT_BYTES) {
                    Err(reason) => self.retry_git(reason),
                    Ok(()) if !same_hex(&proof.sha256, pkg.sha256()) => {
                        self.retry_git(Failure::Digest)
                    }
                    Ok(()) => InstallGit(*pkg),
                }
            }
            (DownloadGit(_), Event::Failed) => self.retry_git(Failure::Download),
            (InstallGit(pkg), Event::Exit(0)) => RecheckGit(pkg.source),
            (InstallGit(_), Event::Exit(_) | Event::Failed) => self.retry_git(Failure::Install),
            (RecheckGit(source), Event::GitProbe(Probe::Found(version))) => {
                installed(Source::Git(*source), version.or(Some(GIT_VERSION)))
            }
            // A second installer cannot repair a policy that blocked the first.
            (RecheckGit(_), Event::GitProbe(_) | Event::Failed) => {
                failed(Failure::GitMissingAfterInstall)
            }

            (ResolveSystemWinget, Event::SystemWingetVerified) => InstallWithWinget,
            (ResolveSystemWinget, Event::Failed) => PythonIndex,
            (InstallWithWinget, Event::Exit(0)) => RecheckPython(Source::Winget),
            (InstallWithWinget, Event::Exit(_) | Event::Failed) => PythonIndex,
            (PythonIndex, Event::Metadata { url, bytes }) => {
                if url != PYTHON_INDEX {
                    failed(Failure::UnexpectedUrl)
                } else {
                    self.releases = python_releases(bytes).into();
                    if self.releases.is_empty() {
                        failed(Failure::NoRelease)
                    } else {
                        self.next_release()
                    }
                }
            }
            (PythonFiles(release), Event::Metadata { url, bytes }) => {
                if url != release.files_url() {
                    failed(Failure::UnexpectedUrl)
                } else if bytes.len() > FILES_LIMIT {
                    failed(Failure::Size)
                } else if let Some(asset) =
                    release.asset(self.arch.expect("Windows architecture"), bytes)
                {
                    DownloadPython(asset)
                } else {
                    self.next_release()
                }
            }
            (PythonIndex | PythonFiles(_) | DownloadPython(_), Event::Failed) => {
                failed(Failure::Download)
            }
            (
                DownloadPython(asset),
                Event::PythonFile {
                    url,
                    proof,
                    signature,
                },
            ) => {
                if url != asset.url {
                    failed(Failure::UnexpectedUrl)
                } else if let Err(reason) = proof.check(asset.size..=asset.size) {
                    failed(reason)
                } else if !signature.python_foundation() {
                    failed(Failure::Publisher)
                } else {
                    InstallPython(asset.clone())
                }
            }
            (InstallPython(_), Event::Exit(0)) => RecheckPython(Source::PythonOrg),
            (InstallPython(_), Event::Exit(_) | Event::Failed) => failed(Failure::Install),
            (
                RecheckPython(source),
                Event::PythonProbe {
                    canonical_user_entry: true,
                    version,
                    signature,
                },
            ) if is_python_312(version) && signature.python_foundation() => {
                installed(*source, Some("Python 3.12"))
            }
            (RecheckPython(Source::Winget), Event::PythonProbe { .. } | Event::Failed) => {
                PythonIndex
            }
            (RecheckPython(_), Event::PythonProbe { .. } | Event::Failed) => {
                failed(Failure::PythonMissingAfterInstall)
            }

            (
                AppleShim,
                Event::AppleShim {
                    license_pending: true,
                },
            ) => failed(Failure::LicensePending),
            (
                AppleShim,
                Event::AppleShim {
                    license_pending: false,
                },
            ) => RequestAppleTools,
            (AppleShim, Event::Failed) => failed(Failure::Probe),
            (RequestAppleTools, Event::AppleReply(AppleReply::Prompted)) => PollAppleTools,
            (RequestAppleTools, Event::AppleReply(AppleReply::AlreadyInstalled)) => {
                RecheckAppleTools
            }
            (RequestAppleTools, Event::AppleReply(AppleReply::Failed) | Event::Failed) => {
                failed(Failure::AppleRequest)
            }
            (RecheckAppleTools, Event::GitProbe(Probe::Found(version))) => {
                Done(Completion::Unchanged(version.map(str::to_owned)))
            }
            (RecheckAppleTools, Event::GitProbe(_) | Event::Failed) => {
                failed(Failure::AppleToolsMissing)
            }
            (PollAppleTools, Event::ApplePoll(poll)) => self.apple_poll(poll),
            (FinalAppleCheck, Event::GitProbe(Probe::Found(version))) => {
                installed(Source::Apple, version)
            }
            (FinalAppleCheck, Event::GitProbe(Probe::Missing)) => Done(Completion::Cancelled),
            (PollAppleTools | FinalAppleCheck, Event::Failed | Event::GitProbe(Probe::Failed)) => {
                failed(Failure::Probe)
            }
            _ => return Err(ReportError::UnexpectedEvent),
        };
        self.step = next;
        self.revision += 1;
        Ok(&self.step)
    }
}

/// Start only after the CLI job has left the queue. Do not hold the npm slot
/// or forward a late CLI cancellation to this separate optional Git job.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClaudeGit {
    cli: Outcome,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GitNotice {
    AlreadyPresent,
    InstalledAlongside,
    RetryGit,
}

impl ClaudeGit {
    pub fn after_install(platform: Platform, tool: Tool, cli: Outcome) -> Option<Self> {
        (platform == Platform::Windows
            && tool == Tool::Claude
            && matches!(cli, Outcome::Installed { .. }))
        .then_some(Self { cli })
    }

    /// Even a failed Git probe preserves the original CLI cleanup status.
    pub fn finish(self, git: &Completion) -> (Outcome, GitNotice) {
        let notice = match git {
            Completion::Installed {
                source: Source::Git(_),
                ..
            } => GitNotice::InstalledAlongside,
            Completion::Unchanged(_) => GitNotice::AlreadyPresent,
            _ => GitNotice::RetryGit,
        };
        (self.cli, notice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Architecture::*;
    use Platform::*;
    use Runtime::{Git, Python};
    use Step::*;
    use serde_json::json;

    fn start(platform: Platform, runtime: Runtime) -> Workflow {
        Workflow::start(platform, runtime, "x86_64", Order::Auto, Probe::Missing).unwrap()
    }

    fn advance(job: &mut Workflow, event: Event<'_>) -> Step {
        job.report(job.current().0, event).unwrap().clone()
    }

    fn proof(bytes: u64, sha256: [u8; 32]) -> FileProof {
        FileProof {
            declared: None,
            bytes,
            sha256,
            regular_file: true,
            disk_bytes: bytes,
            disk_sha256: sha256,
        }
    }

    fn git_file(pkg: GitPackage) -> Event<'static> {
        let digest = std::array::from_fn(|i| {
            u8::from_str_radix(&pkg.sha256()[2 * i..2 * i + 2], 16).unwrap()
        });
        let receipt = pkg
            .request()
            .response(200, &pkg.url(), None)
            .unwrap()
            .unwrap();
        Event::GitFile(receipt, proof(20 * MIB, digest))
    }

    #[test]
    fn probes_distinguish_existing_versions_errors_and_user_managed_tools() {
        let plan = |runtime, probe| {
            Workflow::start(Windows, runtime, "x64", Order::Auto, probe)
                .unwrap()
                .step
        };
        assert_eq!(
            plan(Git, Probe::Found(None)),
            Done(Completion::Unchanged(None))
        );
        assert_eq!(
            plan(Python, Probe::Found(Some("3.11.2"))),
            Done(Completion::Unchanged(Some("3.11.2".into())))
        );
        assert_eq!(plan(Python, Probe::Found(Some(" "))), ResolveSystemWinget);
        assert_eq!(plan(Git, Probe::Failed), failed(Failure::Probe));
        assert_eq!(start(Linux, Git).step, Done(Completion::LinuxGitGuidance));
        assert_eq!(LINUX_GIT_GUIDANCE, "sudo apt install -y git");
        for platform in [Mac, Linux] {
            assert_eq!(
                start(platform, Python).step,
                Done(Completion::UserManagedPython)
            );
        }
        assert_eq!(
            Workflow::start(Windows, Git, "ia32", Order::Auto, Probe::Missing)
                .unwrap()
                .step,
            failed(Failure::Architecture)
        );
        assert!(
            Workflow::start(Windows, Runtime::Node, "x64", Order::Auto, Probe::Missing).is_none()
        );
    }

    #[test]
    fn git_order_names_and_user_scope_are_pinned() {
        let [mirror, official] = GitPackage::ordered(X64, Order::Auto);
        assert_eq!(
            GitPackage::ordered(X64, Order::MirrorFirst),
            [mirror, official]
        );
        assert_eq!(
            GitPackage::ordered(X64, Order::OfficialFirst),
            [official, mirror]
        );
        assert_eq!(
            mirror.url(),
            "https://npmmirror.com/mirrors/git-for-windows/v2.55.0.windows.5/Git-2.55.0.5-64-bit.exe"
        );
        assert_ne!(official.staging_name(), mirror.staging_name());
        let arm = GitPackage::ordered(Arm64, Order::OfficialFirst)[0];
        assert_eq!(
            arm.url(),
            "https://github.com/git-for-windows/git/releases/download/v2.55.0.windows.5/Git-2.55.0.5-arm64.exe"
        );
        assert_ne!(arm.sha256(), mirror.sha256());
        assert_eq!(
            git_args(GitScope::TrustedOnly).unwrap(),
            [
                "/VERYSILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
                "/NOCANCEL",
                "/SP-"
            ]
        );
        let user = |local_app_data| git_args(GitScope::SameUser { local_app_data });
        assert_eq!(
            user("C:/Test User/Local").unwrap().last().unwrap(),
            r"/DIR=C:\Test User\Local\Programs\Git"
        );
        for bad in ["", "relative", r"C:tmp", r"C:\tmp\..\bad", "C:\\tmp\0"] {
            assert_eq!(user(bad), Err(Failure::InvalidUserDirectory));
        }
    }

    #[test]
    fn git_checks_each_hop_including_signed_assets_and_rejects_auto_redirects() {
        let [mirror, official] = GitPackage::ordered(X64, Order::Auto);
        let cdn = "https://cdn.npmmirror.com/binaries/git-for-windows/file.exe";
        for bad in [
            "https://example.invalid/",
            "http://cdn.npmmirror.com/binaries/git-for-windows/x",
            "https://github.com/user/repo",
            "https://cdn.npmmirror.com/binaries/git-for-windows/x?key=y",
            "https://cdn.npmmirror.com/binaries/git-for-windows/../x",
            "https://user@objects.githubusercontent.com/x",
            "https://objects.githubusercontent.com:444/x",
            "https://objects.githubusercontent.com/x#fragment",
        ] {
            assert!(
                mirror
                    .request()
                    .response(302, &mirror.url(), Some(bad))
                    .is_err()
            );
        }
        let mut req = mirror.request();
        assert!(req.response(200, cdn, None).is_err());
        assert!(
            req.response(302, &mirror.url(), Some(cdn))
                .unwrap()
                .is_none()
        );
        assert!(req.response(302, cdn, Some(&mirror.url())).is_err());
        let mut req = official.request();
        for n in 0..5 {
            let next = format!("https://release-assets.githubusercontent.com/file?part={n}");
            let previous = req.url().to_owned();
            assert!(req.response(307, &previous, Some(&next)).unwrap().is_none());
        }
        let last = req.url().to_owned();
        assert!(req.response(302, &last, Some(cdn)).is_err());
        assert!(req.response(200, &last, None).unwrap().is_some());
    }

    #[test]
    fn git_digest_mismatch_falls_back_once_but_a_failed_recheck_stops() {
        let [first, second] = GitPackage::ordered(X64, Order::Auto);
        let mut job = start(Windows, Git);
        let Event::GitFile(receipt, _) = git_file(first) else {
            unreachable!()
        };
        assert_eq!(
            advance(&mut job, Event::GitFile(receipt, proof(20 * MIB, [0; 32]))),
            DownloadGit(second)
        );
        assert_eq!(job.report(0, git_file(first)), Err(ReportError::Stale));
        assert_eq!(
            job.report(1, git_file(first)),
            Err(ReportError::UnexpectedEvent)
        );
        assert_eq!(advance(&mut job, git_file(second)), InstallGit(second));
        assert_eq!(advance(&mut job, Event::Exit(1)), failed(Failure::Install));

        let mut job = start(Windows, Git);
        advance(&mut job, git_file(first));
        assert_eq!(advance(&mut job, Event::Exit(0)), RecheckGit(first.source));
        assert_eq!(
            advance(&mut job, Event::GitProbe(Probe::Missing)),
            failed(Failure::GitMissingAfterInstall)
        );
        let mut job = start(Windows, Git);
        advance(&mut job, git_file(first));
        advance(&mut job, Event::Exit(0));
        let actual = "git version 2.55.0.windows.5";
        let done = advance(&mut job, Event::GitProbe(Probe::Found(Some(actual))));
        assert_eq!(done, installed(Source::Git(first.source), Some(actual)));
        let Done(result) = done else { unreachable!() };
        assert!(result.path_refresh_required() && result.refresh_grok_hooks());
    }

    #[test]
    fn only_a_successful_windows_claude_install_adds_optional_git() {
        let installed = Outcome::Installed {
            cleanup_pending: true,
        };
        let job = ClaudeGit::after_install(Windows, Tool::Claude, installed).unwrap();
        assert_eq!(
            job.finish(&Completion::Failed(Failure::Digest)),
            (installed, GitNotice::RetryGit)
        );
        assert_eq!(
            job.finish(&Completion::Unchanged(None)),
            (installed, GitNotice::AlreadyPresent)
        );
        for tool in xingmang_tool_planner::TOOLS {
            assert_eq!(
                ClaudeGit::after_install(Windows, tool, installed).is_some(),
                tool == Tool::Claude
            );
            assert!(ClaudeGit::after_install(Mac, tool, installed).is_none());
            assert!(ClaudeGit::after_install(Linux, tool, installed).is_none());
        }
        assert!(ClaudeGit::after_install(Windows, Tool::Claude, Outcome::Cancelled).is_none());
    }

    fn release(patch: &str, id: u64) -> Value {
        json!({"name":format!("Python 3.12.{patch}"), "resource_uri":format!("{RELEASE_ROOT}{id}/"),
            "is_published":true, "pre_release":false})
    }

    fn psf() -> Signature<'static> {
        Signature {
            status: "Valid",
            subject: "O=Python Software Foundation, CN=Python Software Foundation, C=US",
        }
    }

    fn python_probe(version: &str) -> Event<'_> {
        Event::PythonProbe {
            canonical_user_entry: true,
            version,
            signature: psf(),
        }
    }

    #[test]
    fn python_index_is_bounded_stable_and_sorted_without_numeric_overflow() {
        let mut pre = release("11", 3);
        pre["pre_release"] = json!(true);
        let mut draft = release("12", 4);
        draft["is_published"] = json!(false);
        let doc = json!([
            release("9", 1),
            release("10", 2),
            pre,
            draft,
            release("01", 5),
            release("10", 6),
            release("99999999999999999999", 7),
            release("0", 8),
            release("11", 0),
            release("12", u64::MAX),
            null
        ]);
        let releases = python_releases(doc.to_string().as_bytes());
        assert_eq!(
            releases.iter().map(|r| r.id).collect::<Vec<_>>(),
            [7, 2, 6, 1, 8]
        );
        assert!(python_releases(&vec![b' '; INDEX_LIMIT + 1]).is_empty());
        assert!(is_python_312("PYTHON 3.12.9"));
        assert!(!is_python_312("Python 3.120.0"));
        assert!(
            !Signature {
                status: "valid",
                subject: "CN=Python Software Foundation Clone"
            }
            .python_foundation()
        );
        assert!(
            !Signature {
                status: "UnknownError",
                ..psf()
            }
            .python_foundation()
        );
    }

    fn asset_row(arch: Architecture) -> Value {
        let (name, suffix) = match arch {
            X64 => ("Windows installer (64-bit)", "amd64"),
            Arm64 => ("Windows installer (ARM64)", "arm64"),
        };
        json!({"name": name, "release":format!("{RELEASE_ROOT}1/"),
            "url":format!("https://www.python.org/ftp/python/3.12.9/python-3.12.9-{suffix}.exe"), "filesize":10*MIB})
    }

    #[test]
    fn python_assets_require_one_exact_architecture_release_url_and_size() {
        let doc = json!([release("9", 1)]).to_string();
        let release = &python_releases(doc.as_bytes())[0];
        for arch in [X64, Arm64] {
            let row = asset_row(arch);
            let valid = json!([row]).to_string();
            let asset = release.asset(arch, valid.as_bytes()).unwrap();
            assert_eq!(asset.arch, arch);
            assert_eq!(asset.size, 10 * MIB);
            assert!(
                release
                    .asset(arch, json!([row, row]).to_string().as_bytes())
                    .is_none()
            );
            for (key, value) in [
                ("filesize", json!(80 * MIB + 1)),
                ("filesize", json!(10 * MIB - 1)),
                ("release", json!(format!("{RELEASE_ROOT}2/"))),
                ("url", json!(format!("{}?download", asset.url))),
            ] {
                let mut bad = row.clone();
                bad[key] = value;
                assert!(
                    release
                        .asset(arch, json!([bad]).to_string().as_bytes())
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn winget_is_user_scoped_and_must_recheck_the_actual_user_install() {
        assert_eq!(
            WINGET_ARGS,
            &[
                "install",
                "--id",
                "Python.Python.3.12",
                "--exact",
                "--source",
                "winget",
                "--scope",
                "user",
                "--silent",
                "--accept-package-agreements",
                "--accept-source-agreements",
                "--disable-interactivity"
            ]
        );
        let mut job = start(Windows, Python);
        assert_eq!(
            advance(&mut job, Event::SystemWingetVerified),
            InstallWithWinget
        );
        assert_eq!(
            advance(&mut job, Event::Exit(0)),
            RecheckPython(Source::Winget)
        );
        assert_eq!(
            advance(&mut job, python_probe("3.12.10")),
            installed(Source::Winget, Some("Python 3.12"))
        );
        assert!(!job.step.needs_python_route());
        let mut job = start(Windows, Python);
        advance(&mut job, Event::SystemWingetVerified);
        advance(&mut job, Event::Exit(0));
        assert_eq!(
            advance(
                &mut job,
                Event::PythonProbe {
                    canonical_user_entry: false,
                    version: "3.12",
                    signature: psf()
                }
            ),
            PythonIndex
        );
    }

    fn python_fallback() -> (Workflow, PythonAsset) {
        let mut job = start(Windows, Python);
        assert_eq!(advance(&mut job, Event::Failed), PythonIndex);
        let doc = json!([release("9", 1), release("10", 2)]).to_string();
        advance(
            &mut job,
            Event::Metadata {
                url: PYTHON_INDEX,
                bytes: doc.as_bytes(),
            },
        );
        for (id, body) in [
            (2, "[]".to_owned()),
            (1, json!([asset_row(X64)]).to_string()),
        ] {
            let PythonFiles(r) = &job.step else {
                unreachable!()
            };
            assert_eq!(r.id, id);
            let url = r.files_url();
            advance(
                &mut job,
                Event::Metadata {
                    url: &url,
                    bytes: body.as_bytes(),
                },
            );
        }
        let DownloadPython(asset) = job.step.clone() else {
            unreachable!()
        };
        assert_eq!(asset.release.version(), "3.12.9");
        assert!(job.step.needs_python_route());
        (job, asset)
    }

    #[test]
    fn official_install_rechecks_the_digest_after_signature_then_verifies_python_again() {
        let (mut job, asset) = python_fallback();
        let send = |job: &mut Workflow, proof, signature| {
            advance(
                job,
                Event::PythonFile {
                    url: &asset.url,
                    proof,
                    signature,
                },
            )
        };
        let mut changed = proof(asset.size, [7; 32]);
        changed.disk_sha256[0] ^= 1;
        assert_eq!(send(&mut job, changed, psf()), failed(Failure::FileChanged));
        let (mut job, _) = python_fallback();
        assert_eq!(
            send(
                &mut job,
                proof(asset.size, [7; 32]),
                Signature {
                    subject: "CN=Other",
                    ..psf()
                }
            ),
            failed(Failure::Publisher)
        );
        let (mut job, _) = python_fallback();
        assert_eq!(
            send(&mut job, proof(asset.size, [7; 32]), psf()),
            InstallPython(asset.clone())
        );
        assert!(!job.step.needs_python_route());
        assert_eq!(
            advance(&mut job, Event::Exit(0)),
            RecheckPython(Source::PythonOrg)
        );
        assert_eq!(
            advance(&mut job, python_probe("3.13.0")),
            failed(Failure::PythonMissingAfterInstall)
        );
        let (mut job, _) = python_fallback();
        assert_eq!(
            advance(
                &mut job,
                Event::PythonFile {
                    url: "https://www.python.org/wrong",
                    proof: proof(asset.size, [0; 32]),
                    signature: psf()
                }
            ),
            failed(Failure::UnexpectedUrl)
        );
    }

    fn mac_waiting() -> Workflow {
        let mut job = start(Mac, Git);
        assert!(!job.needs_queue());
        advance(
            &mut job,
            Event::AppleShim {
                license_pending: false,
            },
        );
        assert!(job.needs_queue());
        advance(&mut job, Event::AppleReply(AppleReply::Prompted));
        assert!(!job.needs_queue());
        job
    }

    fn poll(job: &mut Workflow, seconds: u64, running: Option<bool>) -> Step {
        advance(
            job,
            Event::ApplePoll(ApplePoll {
                elapsed: Duration::from_secs(seconds),
                git: None,
                running,
            }),
        )
    }

    #[test]
    fn apple_disappearance_requires_two_misses_and_a_final_git_probe() {
        for found in [true, false] {
            let mut job = mac_waiting();
            assert_eq!(poll(&mut job, 0, Some(true)), PollAppleTools);
            assert_eq!(poll(&mut job, 5, Some(false)), PollAppleTools);
            assert_eq!(poll(&mut job, 10, Some(true)), PollAppleTools);
            assert_eq!(poll(&mut job, 15, Some(false)), PollAppleTools);
            assert_eq!(poll(&mut job, 20, Some(false)), FinalAppleCheck);
            let (probe, expected) = if found {
                (Probe::Found(None), installed(Source::Apple, None))
            } else {
                (Probe::Missing, Done(Completion::Cancelled))
            };
            assert_eq!(advance(&mut job, Event::GitProbe(probe)), expected);
        }
    }

    #[test]
    fn apple_license_existing_tools_and_uncertain_results_are_distinct() {
        let mut job = start(Mac, Git);
        assert_eq!(
            advance(
                &mut job,
                Event::AppleShim {
                    license_pending: true
                }
            ),
            failed(Failure::LicensePending)
        );
        let mut job = start(Mac, Git);
        advance(
            &mut job,
            Event::AppleShim {
                license_pending: false,
            },
        );
        let reply = AppleReply::from_exit(1, "Command line tools are already installed");
        assert_eq!(
            advance(&mut job, Event::AppleReply(reply)),
            RecheckAppleTools
        );
        assert_eq!(
            advance(&mut job, Event::GitProbe(Probe::Missing)),
            failed(Failure::AppleToolsMissing)
        );
        assert_eq!(
            poll(&mut mac_waiting(), 60, None),
            Done(Completion::Pending(Pending::Unconfirmed))
        );
        assert_eq!(
            poll(&mut mac_waiting(), 3600, Some(true)),
            Done(Completion::Pending(Pending::TimedOut))
        );
    }
}
