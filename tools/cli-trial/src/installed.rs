//! A product-facing rehearsal. Verify the installed program against its
//! selected release, then use the exact saved settings in a disposable home.
//! Only a locally reproduced example can reach the loopback fixture.
use super::*;
use std::sync::atomic::Ordering;
use xingmang_account_service::provision::VerifiedLaunch;
use xingmang_distribution::{Channel, package_for, with_active};

const REFUSED: &str = "本机演练只接受示例账号的原始配置，请先关联示例账号。";
const STOP: &str = "已取消本机演练，工具和配置未改动。";

pub struct Receipt {
    pub version: String,
    pub model: &'static str,
    pub http: usize,
    pub websocket: usize,
}

impl Case {
    fn checked(launch: &VerifiedLaunch, root: &Path) -> Result<Self> {
        if launch.online() || !launch.matches(root) {
            return Err(REFUSED);
        }
        launch.check()?;
        let mut case = Self::new(launch.tool(), launch.realm())?;
        let default = case.model;
        case.model = match (launch.tool(), launch.model()) {
            (_, label) if label == default => default,
            (Tool::Codex, "gpt-6-astra") => "gpt-6-astra",
            (Tool::Claude, "claude-sonnet-5") => "claude-sonnet-5",
            _ => return Err(REFUSED),
        };
        Ok(case)
    }
    fn compare_and_stage(
        &self,
        launch: &VerifiedLaunch,
        root: &Path,
        staging: &Path,
        home: &Path,
        origin: &str,
        stop: &AtomicBool,
    ) -> Result<()> {
        if !is_local(origin) || launch.online() || !launch.matches(root) {
            return Err(REFUSED);
        }
        launch.check()?;
        let site = self.realm;
        let login = if site == Realm::Legacy {
            "preview@example.test"
        } else {
            "preview"
        };
        let Login::Verified(session) = Client::sample(site)
            .login(login, "preview-test", true)
            .map_err(|_| REFUSED)?
        else {
            return Err(REFUSED);
        };
        let line = launch.line();
        let menu = session
            .installation()
            .map_err(|_| REFUSED)?
            .key_menu(staging, self.tool, 1, line, stop)?;
        let id = self
            .key
            .rsplit_once('-')
            .and_then(|(_, s)| s.parse::<u64>().ok())
            .ok_or(REFUSED)?;
        menu.choose(id, stop)?.confirm(self.model, stop)?;
        let reference = ConfigStore::new(staging.to_owned(), self.kind).snapshot()?;
        let actual = ConfigStore::new(root.to_owned(), self.kind).snapshot()?;
        if actual.main() != reference.main() || actual.auth() != reference.auth() {
            return Err(REFUSED);
        }
        launch.check()?;
        self.stage(&actual, line, home, origin)
    }
}

pub fn run_installed(
    root: &Path,
    channel: Channel,
    launch: VerifiedLaunch,
    stop: &AtomicBool,
) -> Result<Receipt> {
    if stop.load(Ordering::Acquire) {
        return Err(STOP);
    }
    let case = Case::checked(&launch, root)?;
    let pkg = package_for(case.tool, channel)?;
    let temp = Trial::new(root).map_err(|_| SETUP)?;
    let run = || {
        let staging = temp.path();
        tools::ensure_private(&staging)?;
        let home = staging.join("home");
        let work = staging.join("work");
        tools::ensure_private(&home)?;
        tools::ensure_private(&work)?;
        let server = relay::Relay::start(case.clone())?;
        case.compare_and_stage(&launch, root, &staging, &home, &server.origin(), stop)?;
        let current = || !stop.load(Ordering::Acquire) && launch.session_current();
        let outcome = with_active(root, case.tool, channel, stop, |exe| {
            launch.check()?;
            process::run(exe, &home, &work, case.tool, &current)
        });
        let counts = server.finish();
        outcome?;
        let counts = counts?;
        launch.check()?;
        if stop.load(Ordering::Acquire) {
            return Err(STOP);
        }
        Ok(Receipt {
            version: pkg.version,
            model: case.model,
            http: counts.http,
            websocket: counts.websocket,
        })
    };
    let result = run();
    temp.close()
        .map_err(|_| "本次演练的临时目录未能完全清理，请关闭工具后重试。")?;
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reproducible_settings_for_both_accounts_include_explicit_model_selection() {
        for (tool, _) in TOOLS {
            for site in [Realm::Xingmang, Realm::Legacy] {
                let tmp = tempfile::tempdir().unwrap();
                let root = tmp.path();
                let login = if site == Realm::Legacy {
                    "preview@example.test"
                } else {
                    "preview"
                };
                let Login::Verified(session) = Client::sample(site)
                    .login(login, "preview-test", true)
                    .unwrap()
                else {
                    panic!()
                };
                let stop = AtomicBool::new(false);
                let permit = session.installation().unwrap();
                let scope = Scope {
                    account: permit.account(),
                    generation: 1,
                };
                let result = permit.link(
                    root,
                    Request::installed(tool, scope, 1),
                    Line::Primary,
                    &stop,
                );
                assert!(result.outcome.report.linked());
                for choose in [false, true] {
                    if choose {
                        let keys = session
                            .installation()
                            .unwrap()
                            .key_menu(root, tool, 1, Line::Primary, &stop)
                            .unwrap();
                        let id = keys.current().unwrap();
                        let selected = keys.choose(id, &stop).unwrap();
                        let last = selected.ids().last().unwrap().to_owned();
                        selected.confirm(&last, &stop).unwrap();
                    }
                    let granted = session
                        .installation()
                        .unwrap()
                        .review_launch(root, tool, 1)
                        .unwrap()
                        .verify(&stop)
                        .unwrap();
                    let case = Case::checked(&granted, root).unwrap();
                    let stage = tempfile::tempdir().unwrap();
                    let home = stage.path().join("home");
                    tools::ensure_private(&home).unwrap();
                    assert!(Case::checked(&granted, stage.path()).is_err());
                    case.compare_and_stage(
                        &granted,
                        root,
                        stage.path(),
                        &home,
                        "http://127.0.0.1:18200",
                        &stop,
                    )
                    .unwrap();
                    let config =
                        std::fs::read_to_string(home.join(case.dir).join(case.file)).unwrap();
                    assert!(config.contains(case.model) && !config.contains("solov.cc"));
                }
            }
        }
    }
}
