//! Explicit, read-only CLI update checks. Run on a background thread.
//! The caller supplies installation evidence. A release document can describe
//! an upstream version, but cannot add a package to the preview catalog.

use crate::{
    Channel, Result, Spec, Tool,
    npm_flow::{METADATA_LIMIT, METADATA_TIMEOUT, NpmRegistry},
    npm_manifest, probe,
    sources::{self, Release},
    transfer,
};
use std::{
    future::{Future, poll_fn},
    sync::atomic::{AtomicBool, Ordering},
    task::Poll,
    time::Duration,
};
use xingmang_install_core::{
    ExactVersion,
    version_history::{Choice, ChoiceSource},
};

const OFFLINE_BUDGET: Duration = Duration::from_secs(3);
const GOOGLE_LIMIT: usize = 16 * 1024;
const BAD_RELEASE: &str = "官方版本清单无效或与工具、系统不符。";
const UNREACHABLE: &str = "无法读取官方版本清单，请检查网络后重试。";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Installed<'a> {
    Missing,
    /// An installation was detected but its version could not be read.
    Unknown,
    /// An exact version or a native --version banner from a trusted probe.
    Version(&'a str),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    Npm,
    GrokStable,
    GoogleManifest,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Skipped,
    Unsupported,
    Cancelled,
    Unchecked,
    Failed(&'static str),
    UnknownInstalled,
    InstalledAhead,
    Current,
    Newer,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Report {
    pub tool: Tool,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    /// Locally verified candidates. Neither is evidence of the latest release.
    pub recommended: Option<String>,
    pub alternate: Option<String>,
    pub source: Option<Source>,
    pub state: State,
}

impl Report {
    pub fn message(&self) -> &'static str {
        match self.state {
            State::Skipped => "未安装，已跳过查新。",
            State::Unsupported => "当前平台没有适用于此工具的可靠查新来源。",
            State::Cancelled => "已取消查新。",
            State::Unchecked => "当前可能未连接网络，本次未检查最新版本。",
            State::Failed(reason) => reason,
            State::UnknownInstalled => "无法核实已安装的版本，不能判断是否有更新。",
            State::InstalledAhead => "本机版本高于上游，可能来自其他渠道，无法可靠判断更新。",
            State::Current => "本机版本与上游一致。",
            State::Newer => "上游有新版本，预览版可安装的版本以已验证清单为准。",
        }
    }

    /// None means the comparison is inconclusive, including another channel.
    pub fn upstream_newer(&self) -> Option<bool> {
        match self.state {
            State::Newer => Some(true),
            State::Current => Some(false),
            _ => None,
        }
    }

    /// A local version comparison only. Installation policy, source ownership
    /// and signature checks still apply even when this returns Some(true).
    pub fn candidate_upgrade(&self, channel: Channel) -> Option<bool> {
        let version = match channel {
            Channel::Recommended => self.recommended.as_deref(),
            Channel::Alternate => self.alternate.as_deref(),
        }?;
        Some(direction(version, self.installed_version.as_deref())?.is_gt())
    }

    fn finish(&mut self, answer: Result<String>) {
        match answer {
            Ok(version) => {
                self.state = match direction(&version, self.installed_version.as_deref()) {
                    Some(std::cmp::Ordering::Greater) => State::Newer,
                    Some(std::cmp::Ordering::Equal) => State::Current,
                    Some(std::cmp::Ordering::Less) => State::InstalledAhead,
                    None => State::UnknownInstalled,
                };
                self.latest_version = Some(version);
            }
            Err(reason) => self.state = State::Failed(reason),
        }
    }
}

fn direction(version: &str, installed: Option<&str>) -> Option<std::cmp::Ordering> {
    Choice {
        version: ExactVersion::parse(version)?,
        source: ChoiceSource::Latest,
    }
    .direction(installed)
}

fn valid(version: &str) -> bool {
    version.len() <= 256
        && ExactVersion::parse(version).is_some()
        && version.split(['.', '+']).all(|part| !part.is_empty())
        && version
            .split(['-', '+'])
            .next()
            .is_some_and(|core| core.split('.').all(|n| n.len() == 1 || !n.starts_with('0')))
}

fn installed_version(tool: Tool, evidence: Installed<'_>) -> Option<String> {
    let Installed::Version(line) = evidence else {
        return None;
    };
    if line.len() > 512 {
        return None;
    }
    line.split_ascii_whitespace()
        .take(4)
        .map(|v| v.strip_prefix('v').unwrap_or(v))
        .find(|v| valid(v) && probe::matches_version(tool, v, line.as_bytes()))
        .map(str::to_owned)
}

fn npm_url(name: &str) -> String {
    format!(
        "{}/{}/latest",
        NpmRegistry::Official.url(),
        name.replace('/', "%2f")
    )
}

fn npm_version(name: &str, data: &[u8]) -> Result<String> {
    #[derive(serde::Deserialize)]
    struct Latest {
        version: String,
    }
    if data.len() > METADATA_LIMIT {
        return Err(BAD_RELEASE);
    }
    let Latest { version } = serde_json::from_slice(data).map_err(|_| BAD_RELEASE)?;
    if !valid(&version) {
        return Err(BAD_RELEASE);
    }
    // Same package identity, duplicate-key, exact tarball and SRI checks as
    // managed npm. The resulting download location is never used here.
    npm_manifest::release(data, name, &version).map_err(|_| BAD_RELEASE)?;
    Ok(version)
}

fn grok_version(data: &[u8]) -> Result<String> {
    let version = std::str::from_utf8(data).map_err(|_| BAD_RELEASE)?.trim();
    if data.len() > 1024
        || version.len() > 80
        || version.contains('+')
        || version
            .split_once('-')
            .is_some_and(|(_, pre)| pre.len() > 63)
        || !valid(version)
    {
        return Err(BAD_RELEASE);
    }
    Ok(version.to_owned())
}

fn google_version(spec: &Spec, data: &[u8]) -> Result<String> {
    #[derive(serde::Deserialize)]
    struct Manifest<'a> {
        version: &'a str,
        url: &'a str,
        sha512: &'a str,
    }
    const ROOT: &str = "https://storage.googleapis.com/antigravity-public/antigravity-cli/";
    if spec.tool != Tool::AntigravityCli || data.len() > GOOGLE_LIMIT {
        return Err(BAD_RELEASE);
    }
    let item: Manifest = serde_json::from_slice(data).map_err(|_| BAD_RELEASE)?;
    // The fixed catalog knows the exact directory and filename for this CPU.
    // Only a new numeric version and build may vary. Do not fetch item.url.
    let (_, layout) = spec
        .url
        .strip_prefix(ROOT)
        .and_then(|s| s.split_once('/'))
        .ok_or(BAD_RELEASE)?;
    let (release, path) = item
        .url
        .strip_prefix(ROOT)
        .and_then(|s| s.split_once('/'))
        .ok_or(BAD_RELEASE)?;
    let (version, build) = release.split_once('-').ok_or(BAD_RELEASE)?;
    if path != layout
        || version != item.version
        || !valid(version)
        || version.contains('+')
        || version.split('.').any(|part| part.len() > 6)
        || !(1..=25).contains(&build.len())
        || build.starts_with('0')
        || !build.bytes().all(|b| b.is_ascii_digit())
        || item.sha512.len() != 128
        || !item.sha512.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(BAD_RELEASE);
    }
    Ok(version.to_owned())
}

async fn query(spec: Spec, source: Release, cancel: &AtomicBool) -> Result<String> {
    match source {
        Release::Npm(name) => {
            let data = transfer::metadata(
                &npm_url(name),
                METADATA_LIMIT,
                METADATA_TIMEOUT,
                "application/json",
            )
            .await
            .map_err(|_| UNREACHABLE)?;
            npm_version(name, &data)
        }
        Release::Google { manifest, .. } => {
            let data = transfer::metadata(
                &manifest,
                GOOGLE_LIMIT,
                METADATA_TIMEOUT,
                "application/json",
            )
            .await
            .map_err(|_| UNREACHABLE)?;
            google_version(&spec, &data)
        }
        Release::GrokWindows => {
            let mut error = UNREACHABLE;
            for start in [0, 1] {
                crate::running(cancel)?;
                // Bound the complete chain including the two allowed redirects.
                if let Ok(Ok((data, _))) = tokio::time::timeout(
                    Duration::from_secs(6),
                    transfer::stable(sources::STABLE, start),
                )
                .await
                {
                    match grok_version(&data) {
                        Ok(version) => return Ok(version),
                        Err(reason) => error = reason,
                    }
                }
            }
            Err(error)
        }
    }
}

/// Compare a freshly identified preview with published metadata. Never run a
/// local command, create an installation directory, or adopt a pending switch.
pub fn check_preview(root: &std::path::Path, tool: Tool, cancel: &AtomicBool) -> Result<Report> {
    let known = crate::slots::read_version(root, tool, cancel)?;
    let evidence = match &known {
        None => Installed::Missing,
        Some((_, Some(v))) => Installed::Version(v),
        Some((_, None)) => Installed::Unknown,
    };
    let report = check(tool, evidence, cancel);
    crate::running(cancel)?;
    if known != crate::slots::read_version(root, tool, cancel)? {
        return Err("查询期间安装版本已变化，请重新检查。");
    }
    Ok(report)
}

#[cfg(test)]
mod local_tests {
    use super::{State, Tool, check_preview};
    use std::{fs, sync::atomic::AtomicBool};

    #[test]
    fn unrecognized_active_bundle_remains_installed_with_unknown_version() {
        let dir = tempfile::tempdir().unwrap();
        let Ok(spec) = crate::Spec::current(Tool::Codex) else {
            return;
        };
        let slot = dir.path().join("apps").join(spec.id());
        let id = "version-abcde01234567890";
        let bundle = slot.join(id);
        fs::create_dir_all(&bundle).unwrap();
        fs::write(bundle.join("other"), b"not from the catalog").unwrap();
        xingmang_storage::tools::switch(&slot, None, id.as_bytes()).unwrap();
        assert_eq!(
            crate::slots::read_version(dir.path(), Tool::Codex, &AtomicBool::new(false)).unwrap(),
            Some((id.to_owned(), None))
        );
        assert_eq!(
            xingmang_storage::tools::marker(&slot).unwrap().as_deref(),
            Some(id.as_bytes())
        );
    }

    #[test]
    fn missing_tools_do_not_create_a_profile_or_recover_a_partial_install() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("empty");
        let cancel = AtomicBool::new(false);
        if crate::package(Tool::Codex).is_err() {
            return;
        }
        let report = check_preview(&root, Tool::Codex, &cancel).unwrap();
        assert_eq!(report.state, State::Skipped);
        assert!(report.latest_version.is_none() && !root.exists());
        fs::create_dir(&root).unwrap();
        assert_eq!(
            check_preview(&root, Tool::Codex, &cancel).unwrap().state,
            State::Skipped
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        let slot = root
            .join("apps")
            .join(crate::Spec::current(Tool::Codex).unwrap().id());
        fs::create_dir_all(&slot).unwrap();
        xingmang_storage::tools::switch(
            &slot,
            None,
            b"XM-SWITCH-1\nversion-abcde01234567890\ndisabled\n",
        )
        .unwrap();
        let pending = xingmang_storage::tools::marker(&slot).unwrap();
        assert!(check_preview(&root, Tool::Codex, &cancel).is_err());
        assert_eq!(xingmang_storage::tools::marker(&slot).unwrap(), pending);
    }
}

/// A manual refresh always uses the normal per-source timeout.
pub fn check(tool: Tool, installed: Installed<'_>, cancel: &AtomicBool) -> Report {
    scan(
        &[(tool, installed)],
        std::env::consts::OS,
        std::env::consts::ARCH,
        None,
        cancel,
        |spec, source| query(spec, source, cancel),
    )
    .remove(0)
}

/// Pass true only if region detection failed AND no region is known.
/// Results retain input order. The entire batch shares one offline deadline.
pub fn check_many(
    items: &[(Tool, Installed<'_>)],
    offline_suspected: bool,
    cancel: &AtomicBool,
) -> Result<Vec<Report>> {
    if items.len() > 4
        || items
            .iter()
            .enumerate()
            .any(|(index, (tool, _))| items[..index].iter().any(|(other, _)| other == tool))
    {
        return Err("一次最多查询四个不同的命令行工具。");
    }
    Ok(scan(
        items,
        std::env::consts::OS,
        std::env::consts::ARCH,
        offline_suspected.then_some(OFFLINE_BUDGET),
        cancel,
        |spec, source| query(spec, source, cancel),
    ))
}

fn scan<F: Future<Output = Result<String>>>(
    items: &[(Tool, Installed<'_>)],
    os: &str,
    arch: &str,
    budget: Option<Duration>,
    cancel: &AtomicBool,
    mut fetch: impl FnMut(Spec, Release) -> F,
) -> Vec<Report> {
    let mut reports = Vec::with_capacity(items.len());
    let mut pending = Vec::new();
    for &(tool, installed) in items {
        let mut report = Report {
            tool,
            installed_version: installed_version(tool, installed),
            latest_version: None,
            recommended: None,
            alternate: None,
            source: None,
            state: State::Unsupported,
        };
        if let Ok(spec) = Spec::for_platform(tool, os, arch)
            && let Ok(source) = sources::release(&spec)
        {
            report.recommended = Some(spec.version.clone());
            report.alternate = Spec::target_spec(tool, os, arch, Channel::Alternate)
                .ok()
                .map(|candidate| candidate.version)
                .filter(|version| version != &spec.version);
            report.source = Some(match source {
                Release::Npm(_) => Source::Npm,
                Release::GrokWindows => Source::GrokStable,
                Release::Google { .. } => Source::GoogleManifest,
            });
            report.state = if installed == Installed::Missing {
                State::Skipped
            } else if cancel.load(Ordering::Relaxed) {
                State::Cancelled
            } else {
                pending.push((reports.len(), Box::pin(fetch(spec, source))));
                State::Unchecked
            };
        }
        reports.push(report);
    }
    if pending.is_empty() {
        return reports;
    }

    // Poll at most four requests on the same cancellable transfer runtime.
    // Remove completed futures immediately so a later timeout or cancellation
    // cannot erase, repeat or overwrite their results.
    let result = transfer::run(cancel, async {
        let all = poll_fn(|cx| {
            pending.retain_mut(|(index, future)| {
                if cancel.load(Ordering::Relaxed) {
                    return true;
                }
                if let Poll::Ready(answer) = future.as_mut().poll(cx) {
                    if cancel.load(Ordering::Relaxed) {
                        reports[*index].state = State::Cancelled;
                    } else {
                        reports[*index].finish(answer);
                    }
                    return false;
                }
                true
            });
            if pending.is_empty() || cancel.load(Ordering::Relaxed) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        });
        if let Some(limit) = budget {
            let _ = tokio::time::timeout(limit, all).await;
        } else {
            all.await;
        }
        Ok(())
    });
    for (index, _) in pending {
        reports[index].state = if cancel.load(Ordering::Relaxed) {
            State::Cancelled
        } else if result.is_err() {
            State::Failed(UNREACHABLE)
        } else {
            State::Unchecked
        };
    }
    reports
}

#[cfg(test)]
mod tests {
    use super::*;
    use Installed::{Missing, Unknown, Version};
    use std::future::{pending, ready};

    fn sample(tool: Tool, current: Installed<'_>, latest: &str) -> Report {
        scan(
            &[(tool, current)],
            "windows",
            "x86_64",
            None,
            &AtomicBool::new(false),
            |_, _| ready(Ok(latest.to_owned())),
        )
        .remove(0)
    }

    #[test]
    fn compares_upstream_independently_from_each_preview_candidate() {
        let pin = Spec::for_platform(Tool::Codex, "windows", "x86_64").unwrap();
        let banner = format!("codex-cli {}\r\n", pin.version);
        let r = sample(Tool::Codex, Version(&banner), "9.10.0");
        assert_eq!(r.installed_version.as_deref(), Some(pin.version.as_str()));
        assert_eq!(r.latest_version.as_deref(), Some("9.10.0"));
        assert_eq!(r.state, State::Newer);
        assert_eq!(r.upstream_newer(), Some(true));
        assert_eq!(r.candidate_upgrade(Channel::Recommended), Some(false));
        assert_eq!(r.candidate_upgrade(Channel::Alternate), Some(true));
        assert_ne!(r.latest_version, r.alternate);
        let agy = sample(Tool::AntigravityCli, Version("agy 1.0.0"), "1.0.0");
        assert_eq!(agy.upstream_newer(), Some(false));
        assert_eq!(agy.alternate, None);
        assert_eq!(agy.source, Some(Source::GoogleManifest));
    }

    #[test]
    fn no_comparison_when_installed_version_is_unknown_malformed_or_ahead() {
        for evidence in [Unknown, Version("other 1.2.3"), Version("1.2.3\nerror")] {
            let r = sample(Tool::Claude, evidence, "1.2.3");
            assert_eq!(r.state, State::UnknownInstalled);
            assert_eq!(r.installed_version, None);
            assert_eq!(r.latest_version.as_deref(), Some("1.2.3"));
            assert_eq!(r.upstream_newer(), None);
            assert_eq!(r.candidate_upgrade(Channel::Recommended), None);
        }
        let ahead = sample(Tool::Grok, Version("grok v1.10.0"), "1.9.99");
        assert_eq!(ahead.source, Some(Source::GrokStable));
        assert_eq!(ahead.state, State::InstalledAhead);
        assert_eq!(ahead.upstream_newer(), None);
        let rc = sample(Tool::Claude, Version("1.0.0-rc.9 (Claude Code)"), "1.0.0");
        assert_eq!(rc.state, State::Newer);
    }

    #[test]
    fn skip_unsupported_missing_and_cancelled_without_creating_requests() {
        let rows = scan(
            &[
                (Tool::Claude, Missing),
                (Tool::Grok, Version("1.0.0")),
                (Tool::CodexDesktop, Unknown),
                (Tool::AntigravityCli, Unknown),
            ],
            "linux",
            "x86_64",
            None,
            &AtomicBool::new(true),
            |_, _| -> std::future::Ready<Result<String>> { panic!("unexpected request") },
        );
        assert_eq!(rows[0].state, State::Skipped);
        assert_eq!(rows[1].state, State::Cancelled);
        assert_eq!(rows[1].source, Some(Source::Npm));
        assert_eq!(rows[2].state, State::Unsupported);
        assert_eq!(rows[3].state, State::Unsupported);
        assert!(rows.iter().all(|r| r.upstream_newer().is_none()));
        let cancel = AtomicBool::new(false);
        assert!(check_many(&[(Tool::Claude, Missing); 2], false, &cancel).is_err());
        assert!(check_many(&[(Tool::Claude, Missing); 5], false, &cancel).is_err());
    }

    #[test]
    fn one_offline_deadline_preserves_completed_results_and_failure_reasons() {
        let items = [
            (Tool::Grok, Version("1.0.0")),
            (Tool::Claude, Version("2.1.1")),
            (Tool::Codex, Unknown),
            (Tool::AntigravityCli, Missing),
        ];
        let rows = scan(
            &items,
            "windows",
            "x86_64",
            Some(Duration::from_millis(5)),
            &AtomicBool::new(false),
            |spec, _| async move {
                match spec.tool {
                    Tool::Grok => pending().await,
                    Tool::Claude => Ok("2.1.2".into()),
                    Tool::Codex => Err(BAD_RELEASE),
                    _ => unreachable!(),
                }
            },
        );
        assert_eq!(rows[0].state, State::Unchecked);
        assert_eq!(rows[0].installed_version.as_deref(), Some("1.0.0"));
        assert_eq!(rows[0].latest_version, None);
        assert_eq!(rows[1].state, State::Newer);
        assert_eq!(rows[2].state, State::Failed(BAD_RELEASE));
        assert_eq!(rows[2].latest_version, None);
        assert_eq!(rows[2].upstream_newer(), None);
        assert_eq!(rows[3].state, State::Skipped);
    }

    #[test]
    fn normal_batch_waits_and_cancellation_preserves_only_completed_results() {
        let items = [(Tool::Codex, Version("1.0.0")), (Tool::Claude, Unknown)];
        let cancel = AtomicBool::new(false);
        let rows = scan(&items, "macos", "aarch64", None, &cancel, |spec, _| {
            let cancel = &cancel;
            async move {
                if spec.tool == Tool::Claude {
                    tokio::time::sleep(Duration::from_millis(2)).await;
                    cancel.store(true, Ordering::Relaxed);
                }
                Ok("1.0.0".into())
            }
        });
        assert_eq!(rows[0].state, State::Current);
        assert_eq!(rows[1].state, State::Cancelled);
        assert_eq!(rows[1].latest_version, None);
    }

    #[test]
    fn npm_requires_the_exact_parent_package_and_validates_the_full_document() {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let name = "@openai/codex";
        assert_eq!(
            npm_url(name),
            "https://registry.npmjs.org/@openai%2fcodex/latest"
        );
        let doc = serde_json::json!({
            "name": name, "version": "0.181.0",
            "dist": {
                "integrity": format!("sha512-{}", STANDARD.encode([1; 64])),
                "tarball": "https://registry.npmjs.org/@openai/codex/-/codex-0.181.0.tgz",
            },
        })
        .to_string();
        assert_eq!(npm_version(name, doc.as_bytes()).unwrap(), "0.181.0");
        for bad in [
            doc.replace("@openai/codex", "@openai/other"),
            doc.replace("0.181.0", "latest"),
            doc.replace("sha512-", "sha256-"),
            doc.replace("registry.npmjs.org", "registry.npmjs.org.invalid"),
            doc.replacen('{', r#"{"version":"0.181.0","#, 1),
            " ".repeat(METADATA_LIMIT + 1),
        ] {
            assert_eq!(npm_version(name, bad.as_bytes()), Err(BAD_RELEASE));
        }
    }

    #[test]
    fn grok_accepts_only_bounded_exact_stable_feed_text() {
        assert_eq!(grok_version(b"1.2.3-rc.1\n").unwrap(), "1.2.3-rc.1");
        for bad in [
            "1.2.3 other",
            "1.2.3+build",
            "1.2.3\n4",
            "1.2.3-rc..1",
            "1.2",
        ] {
            assert_eq!(grok_version(bad.as_bytes()), Err(BAD_RELEASE));
        }
        assert!(grok_version(&[b'0'; 1025]).is_err());
    }

    #[test]
    fn google_matches_the_requested_platform_build_version_and_digest_shape() {
        let mac = Spec::for_platform(Tool::AntigravityCli, "macos", "aarch64").unwrap();
        let win = Spec::for_platform(Tool::AntigravityCli, "windows", "x86_64").unwrap();
        let doc = serde_json::json!({
            "version": "1.7.0",
            "url": "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.7.0-123/darwin-arm/cli_mac_arm64.tar.gz",
            "sha512": "f".repeat(128),
        })
        .to_string();
        assert_eq!(google_version(&mac, doc.as_bytes()).unwrap(), "1.7.0");
        assert!(google_version(&win, doc.as_bytes()).is_err());
        for bad in [
            doc.replace("storage.googleapis.com", "storage.googleapis.com.invalid"),
            doc.replace("-123/", "-0123/"),
            doc.replace("1.7.0-123", "1.7.1-123"),
            doc.replace(".tar.gz", ".tar.gz?another=1"),
            doc.replace("ffff", "gggg"),
            doc.replace("darwin-arm", "darwin-x64"),
        ] {
            assert_eq!(google_version(&mac, bad.as_bytes()), Err(BAD_RELEASE));
        }
    }
}
