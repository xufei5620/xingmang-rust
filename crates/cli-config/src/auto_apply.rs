//! Bridge between the post-install decision and the isolated CLI profile transaction.
//! A previous write is not proof of ownership. Until an authenticated record can
//! bind an account and tool to the exact prior files, preserve even backup-only profiles.

use crate::post_install::{
    self, Host, ReadBack, Report, Request, Snapshot, Source, Status, Target,
};
use crate::{Prepared, PreparedFiles, Relay, Result, Summary, inspect, prepare};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use xingmang_account_core::Realm;
use xingmang_route_policy::Line;
use xingmang_tool_planner::Tool;
use zeroize::Zeroizing;

pub struct Material {
    pub key: Zeroizing<String>,
    pub model: Option<String>,
}

pub struct Outcome {
    pub report: Report,
    pub summary: Option<Summary>,
}

fn supported(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::Claude | Tool::Codex | Tool::Grok | Tool::AntigravityCli
    )
}

/// The caller owns installation verification and the account/installation
/// generation check. `current` must be safe to call under the profile lock.
/// Only the selected CLI may request material, at most once per invocation.
#[must_use]
pub fn sync(
    base: &Path,
    request: Request,
    line: Line,
    current: impl Fn() -> bool,
    cancel: &AtomicBool,
    issue: impl FnOnce() -> Result<Material>,
) -> Outcome {
    let mut host = Local {
        base,
        request,
        line,
        current,
        cancel,
        issue: Some(issue),
        written: None,
        summary: None,
    };
    let initial = host.check();
    let report = post_install::finish(request, initial, &mut host);
    Outcome {
        report,
        summary: host.summary,
    }
}

struct Local<'a, C, I> {
    base: &'a Path,
    request: Request,
    line: Line,
    current: C,
    cancel: &'a AtomicBool,
    issue: Option<I>,
    written: Option<(Prepared, Material)>,
    summary: Option<Summary>,
}

impl<C: Fn() -> bool, I: FnOnce() -> Result<Material>> Local<'_, C, I> {
    fn live(&self) -> bool {
        !self.cancel.load(Ordering::Acquire)
            && (self.current)()
            && !self.cancel.load(Ordering::Acquire)
    }

    fn check(&self) -> Snapshot {
        let request = self.request;
        let (status, source) = if !supported(request.tool) {
            (Status::Untrusted, Source::Unknown)
        } else {
            match inspect(self.base, request.tool) {
                Ok(summary) if summary == Summary::default() => (Status::Verified, Source::Missing),
                Ok(_) => (Status::Verified, Source::Unknown),
                Err(_) => (Status::ConfigurationFailed, Source::Unknown),
            }
        };
        Snapshot {
            tool: request.tool,
            scope: request.scope.filter(|_| self.live()),
            // The signed-out branch is rejected before the site is used.
            site: request.scope.map_or(Realm::Xingmang, |s| s.account.realm()),
            install_generation: request.install_generation,
            status,
            source,
            official_selected: false,
            running: false,
            cancelled: self.cancel.load(Ordering::Acquire),
            revision: 0,
            pristine: false,
            choice: None,
        }
    }

    fn save(&mut self, target: Target) -> Option<(Prepared, Material)> {
        if target.profile != self.request.tool || target.source != Source::Missing || !self.live() {
            return None;
        }
        let before = crate::store(self.base, target.profile)
            .ok()?
            .snapshot()
            .ok()?;
        if Summary::from(&before) != Summary::default() || !self.live() {
            return None;
        }
        let issue = self.issue.take()?;
        let material = issue().ok()?;
        if !self.live() {
            return None;
        }
        let prepared = prepare(
            self.base,
            target.profile,
            target.scope.account.realm(),
            self.line,
            &material.key,
            material.model.as_deref(),
        )
        .ok()?;
        // Issuance can take time. A file created meanwhile, even empty or
        // auth-only, must never become the input of an automatic merge.
        if prepared.expected != before || !self.live() {
            return None;
        }
        let PreparedFiles::Settings { main, auth } = &prepared.files else {
            return None;
        };
        prepared
            .store
            .commit_if(
                &prepared.expected,
                main,
                auth.as_ref().map(|s| s.as_str()),
                || self.live(),
            )
            .ok()?;
        Some((prepared, material))
    }
}

impl<C: Fn() -> bool, I: FnOnce() -> Result<Material>> Host for Local<'_, C, I> {
    fn recheck(&mut self, target: Target) -> Option<Snapshot> {
        (target.tool == self.request.tool).then(|| self.check())
    }

    fn write(&mut self, target: Target) -> bool {
        self.written = self.save(target);
        self.written.is_some()
    }

    fn read_back(&mut self, target: Target) -> Option<ReadBack> {
        let (prepared, material) = self.written.take()?;
        if !self.live() {
            return None;
        }
        let actual = prepared.store.snapshot().ok()?;
        let main = actual.main()?;
        let tool = target.profile;
        let key = crate::normalized_key(&material.key).ok()?;
        let relay = Relay {
            base_url: crate::endpoint(tool, target.scope.account.realm(), self.line).ok()?,
            key: &key,
            model: Some(
                material
                    .model
                    .as_deref()
                    .unwrap_or(crate::default_model(tool).ok()?),
            ),
        };
        // Each verifier checks the effective credential and endpoint together,
        // including the provider actually selected by Codex and Grok.
        let verified = match tool {
            Tool::Claude => crate::claude::verify(main, &relay),
            Tool::Codex => crate::codex::verify(main, actual.auth()?, &relay),
            Tool::Grok => crate::grok::verify(main, &relay),
            Tool::AntigravityCli => crate::agy::verify(main, &relay),
            _ => return None,
        };
        let has_model = crate::previous_model(tool, Some(main)).ok()?.as_deref() == relay.model;
        let exact = prepared.files.matches(&actual);
        if !self.live() {
            return None;
        }
        let source = if verified && has_model && exact {
            Source::Managed(target.scope.account)
        } else {
            Source::Changed
        };
        Some(ReadBack {
            snapshot: Snapshot::fresh(target.tool, target.scope, target.install_generation, source),
            has_key: verified,
            relay_matches: verified,
            has_model,
            ready: exact,
        })
    }

    fn force_refresh(&mut self, tool: Tool) -> bool {
        self.summary = if supported(tool) && tool == self.request.tool {
            inspect(self.base, tool).ok()
        } else {
            None
        };
        self.summary.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::post_install::{Install, Link, Refresh, Scope, Skip};
    use std::cell::Cell;
    use std::fs;
    use tempfile::tempdir;
    use xingmang_account_core::AccountId;

    const CLI: [Tool; 4] = [Tool::Claude, Tool::Codex, Tool::Grok, Tool::AntigravityCli];

    fn request(tool: Tool) -> Request {
        Request::installed(
            tool,
            Scope {
                account: AccountId::new(Realm::Legacy, 17).unwrap(),
                generation: 3,
            },
            8,
        )
    }

    fn material(tool: Tool) -> Material {
        Material {
            key: Zeroizing::new("synthetic-cli-only".to_owned()),
            model: (tool == Tool::AntigravityCli).then(|| "gemini-4-carbon".to_owned()),
        }
    }

    fn run(base: &Path, req: Request, issue: impl FnOnce() -> Result<Material>) -> Outcome {
        sync(
            base,
            req,
            Line::Direct,
            || true,
            &AtomicBool::new(false),
            issue,
        )
    }

    fn forbidden() -> Result<Material> {
        panic!("unexpected material request")
    }

    fn fixture(base: &Path, name: &str, text: &str) {
        let path = base.join("profiles").join(name);
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .recursive(true)
            .create(path.parent().unwrap())
            .unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn only_the_installed_cli_is_written_and_the_real_profile_is_refreshed() {
        for tool in CLI {
            let dir = tempdir().unwrap();
            let base = dir.path();
            let outcome = run(base, request(tool), || Ok(material(tool)));
            assert!(outcome.report.installed && outcome.report.linked());
            assert_eq!(outcome.report.refresh, Refresh::Complete);
            assert_eq!(
                outcome.summary,
                Some(Summary {
                    has_main: true,
                    has_auth: tool == Tool::Codex,
                    has_backup: true,
                })
            );
            for other in CLI.into_iter().filter(|other| *other != tool) {
                assert_eq!(inspect(base, other).unwrap(), Summary::default());
            }
            let store = crate::store(base, tool).unwrap();
            let written = store.snapshot().unwrap();
            let expected = crate::endpoint(tool, Realm::Legacy, Line::Direct).unwrap();
            assert!(written.main().unwrap().contains(expected));
            let mut again = request(tool);
            again.outcome = Install::Reinstalled;
            let preserved = run(base, again, forbidden);
            assert_eq!(
                preserved.report.link,
                Link::Skipped(Skip::Preserve(Source::Unknown))
            );
            assert!(store.snapshot().unwrap() == written);
            let undone = crate::prepare_restore(base, tool).unwrap().apply().unwrap();
            assert!(!undone.has_main && !undone.has_auth && undone.has_backup);
            let after_restore = run(base, again, forbidden);
            assert_eq!(after_restore.summary, Some(undone));
        }
    }

    #[test]
    fn manual_official_empty_unknown_and_auth_only_are_untouched_before_issuance() {
        for (tool, path, text) in [
            (Tool::Codex, "codex/auth.json", r#"{"auth_mode":"chatgpt"}"#),
            (Tool::Codex, "codex/config.toml", "model = 'my-model'"),
            (
                Tool::Claude,
                "claude/settings.json",
                r#"{"model":"manual"}"#,
            ),
            (Tool::AntigravityCli, "antigravity/config.json", "invalid"),
            (Tool::Grok, "grok/config.toml", ""),
        ] {
            let dir = tempdir().unwrap();
            let base = dir.path();
            fixture(base, path, text);
            let store = crate::store(base, tool).unwrap();
            let before = store.snapshot().unwrap();
            let outcome = run(base, request(tool), forbidden);
            assert_eq!(
                outcome.report.link,
                Link::Skipped(Skip::Preserve(Source::Unknown))
            );
            assert!(before == store.snapshot().unwrap());
            assert_eq!(outcome.summary, Some(Summary::from(&before)));
        }
    }

    #[test]
    fn desktop_requests_install_failure_and_inactive_sessions_never_issue() {
        let dir = tempdir().unwrap();
        let base = dir.path();
        for tool in [
            Tool::CodexDesktop,
            Tool::AntigravityDesktop,
            Tool::ClaudeDesktop,
            Tool::WorkBuddy,
        ] {
            assert!(!run(base, request(tool), forbidden).report.linked());
        }
        let mut req = request(Tool::Codex);
        for outcome in [
            Install::Cancelled,
            Install::CancelledAfterInstall,
            Install::Failed,
        ] {
            req.outcome = outcome;
            let result = run(base, req, forbidden);
            assert_eq!(
                result.report.installed,
                outcome == Install::CancelledAfterInstall
            );
        }
        let req = request(Tool::Codex);
        let signed_out = run(base, Request { scope: None, ..req }, forbidden);
        assert_eq!(signed_out.report.link, Link::Skipped(Skip::SignedOut));
        for (current, cancelled, skip) in [
            (false, false, Skip::AccountChanged),
            (true, true, Skip::Cancelled),
        ] {
            let result = sync(
                base,
                req,
                Line::Primary,
                || current,
                &AtomicBool::new(cancelled),
                forbidden,
            );
            assert_eq!(result.report.link, Link::Skipped(skip));
        }
        assert!(!base.join("profiles").exists());
    }

    #[test]
    fn changes_during_issuance_stop_the_write_and_leave_the_installation_intact() {
        for cancellation in [true, false] {
            let dir = tempdir().unwrap();
            let current = Cell::new(true);
            let cancel = AtomicBool::new(false);
            let result = sync(
                dir.path(),
                request(Tool::Codex),
                Line::Primary,
                || current.get(),
                &cancel,
                || {
                    cancel.store(cancellation, Ordering::Release);
                    current.set(cancellation);
                    Ok(material(Tool::Codex))
                },
            );
            assert!(result.report.installed && !result.report.linked());
            assert_eq!(result.summary, Some(Summary::default()));
            assert!(!dir.path().join("profiles").exists());
        }
        let dir = tempdir().unwrap();
        let base = dir.path();
        let result = run(base, request(Tool::Codex), || {
            fixture(base, "codex/auth.json", "{}");
            Ok(material(Tool::Codex))
        });
        assert!(result.report.installed && !result.report.linked());
        let actual = crate::store(base, Tool::Codex).unwrap().snapshot().unwrap();
        assert!(!actual.has_backup() && actual.main().is_none() && actual.auth() == Some("{}"));
        assert_eq!(result.summary, Some(Summary::from(&actual)));
    }

    #[test]
    fn revocation_between_codex_replacements_rolls_back_the_entire_change() {
        for cancellation in [true, false] {
            let dir = tempdir().unwrap();
            let main = dir.path().join("profiles/codex/config.toml");
            let interrupted = Cell::new(false);
            let cancel = AtomicBool::new(false);
            let result = sync(
                dir.path(),
                request(Tool::Codex),
                Line::Primary,
                || {
                    if main.exists() {
                        interrupted.set(true);
                        cancel.store(cancellation, Ordering::Release);
                        return cancellation;
                    }
                    true
                },
                &cancel,
                || Ok(material(Tool::Codex)),
            );
            assert!(interrupted.get());
            assert!(result.report.installed && !result.report.linked());
            assert_eq!(result.summary, Some(Summary::default()));
            assert!(!main.exists() && !main.with_file_name("auth.json").exists());
        }
    }

    #[test]
    fn failed_issuance_or_invalid_material_does_not_retry_or_report_success() {
        let dir = tempdir().unwrap();
        let base = dir.path();
        for issued in [
            Err("synthetic-private-error"),
            Ok(Material {
                key: Zeroizing::new("masked***".to_owned()),
                model: Some("gemini-4-neon".to_owned()),
            }),
            Ok(material(Tool::Claude)),
        ] {
            let result = run(base, request(Tool::AntigravityCli), || issued);
            assert!(result.report.installed && !result.report.linked());
            assert_eq!(result.report.link, Link::WriteFailed);
            assert!(!result.report.message().contains("synthetic-private-error"));
            assert_eq!(result.summary, Some(Summary::default()));
        }
        assert!(!base.join("profiles").exists());
        let missing = base.join("missing");
        let result = run(&missing, request(Tool::Claude), forbidden);
        assert_eq!(result.report.refresh, Refresh::Failed);
        assert!(result.summary.is_none() && result.report.installed);
    }

    #[test]
    fn read_back_rejects_post_commit_changes_to_credentials_model_and_relay() {
        for from in ["synthetic-cli-only", "grok-4.6", "api-direct.solov.cc"] {
            let dir = tempdir().unwrap();
            let main = dir.path().join("profiles/grok/config.toml");
            let edited = Cell::new(false);
            let result = sync(
                dir.path(),
                request(Tool::Grok),
                Line::Direct,
                || {
                    if main.exists() && !edited.replace(true) {
                        let text = fs::read_to_string(&main).unwrap();
                        assert!(text.contains(from));
                        fs::write(&main, text.replace(from, "other-value")).unwrap();
                    }
                    true
                },
                &AtomicBool::new(false),
                || Ok(material(Tool::Grok)),
            );
            assert!(edited.get() && result.report.installed);
            assert_eq!(result.report.link, Link::VerificationFailed);
            assert!(result.summary.unwrap().has_main);
        }
    }
}
