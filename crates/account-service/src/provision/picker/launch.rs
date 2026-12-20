//! An explicit user gesture creates a single-use review. Only the second step
//! contacts the model directory. This code never creates or updates a key.
use super::{
    Account, AtomicBool, Installation, Ordering, Path, REMOVED, Result, STALE, Scope, Source, Tool,
    UNAVAILABLE,
};
use std::path::PathBuf;
use xingmang_account_core::Realm;
use xingmang_cli_config::auto_apply::launch::{self, HomePlan, LaunchProfile, TerminalHome};
use xingmang_route_policy::Line;
const CHANGED: &str = "配置或密钥已变化，请重新关联当前账号再打开。";

struct State {
    base: PathBuf,
    identity: LaunchProfile,
    home: Option<HomePlan>,
    account: Account,
}
impl State {
    fn check(&self) -> Result<()> {
        let permit = &self.account.permit;
        if !permit.current() || permit.account() != self.account.scope.account {
            return Err(STALE);
        }
        if let Some(home) = &self.home {
            home.check()?;
        }
        self.identity
            .still_owned(self.account.scope, &permit.provisioning.1)
    }
}
pub struct LaunchReview(State);
pub struct VerifiedLaunch(State);
impl Installation {
    pub fn review_launch(self, base: &Path, tool: Tool, generation: u64) -> Result<LaunchReview> {
        if !self.current() {
            return Err(STALE);
        }
        let scope = Scope {
            account: self.account(),
            generation,
        };
        let identity = launch::capture(base, tool, scope, &self.provisioning.1)?;
        if identity.key_id().is_none()
            || identity.realm() != scope.account.realm()
            || (identity.realm() == Realm::Legacy && self.line() != identity.line())
        {
            return Err(CHANGED);
        }
        let home = self
            .owner
            .wire
            .online()
            .then(|| HomePlan::capture(&identity, base))
            .transpose()?;
        Ok(LaunchReview(State {
            base: base.to_owned(),
            identity,
            home,
            account: Account {
                permit: self,
                scope,
            },
        }))
    }
}
impl LaunchReview {
    pub fn realm(&self) -> Realm {
        self.0.identity.realm()
    }
    pub fn has_instructions(&self) -> bool {
        self.0.home.as_ref().is_some_and(HomePlan::has_instructions)
    }
    pub fn line(&self) -> Line {
        self.0.identity.line()
    }
    pub fn model(&self) -> &str {
        self.0.identity.model()
    }
    pub fn online(&self) -> bool {
        self.0.account.permit.owner.wire.online()
    }
    pub fn verify(self, stop: &AtomicBool) -> Result<VerifiedLaunch> {
        self.0.check()?;
        let State {
            base,
            identity,
            account,
            home,
        } = self.0;
        let id = identity.key_id().ok_or(CHANGED)?;
        let menu = account.permit.key_menu(
            &base,
            identity.tool(),
            account.scope.generation,
            identity.line(),
            stop,
        )?;
        if menu.current() != Some(id) {
            return Err(UNAVAILABLE);
        }
        let row = menu
            .options
            .into_iter()
            .find(|row| row.id() == id)
            .ok_or(UNAVAILABLE)?;
        let source = Source::Chosen(menu.account, row);
        let checked = source.resolve(&menu.target, stop)?;
        if !checked.ids.iter().any(|model| model == identity.model()) {
            return Err(REMOVED);
        }
        if !identity.matches_key(&checked.key)? {
            return Err(CHANGED);
        }
        let Source::Chosen(account, _) = source else {
            return Err(STALE);
        };
        let launch = VerifiedLaunch(State {
            base,
            identity,
            account,
            home,
        });
        launch.check()?;
        if stop.load(Ordering::Acquire) {
            return Err(STALE);
        }
        Ok(launch)
    }
}
impl VerifiedLaunch {
    pub fn prepare_home(&self, stop: &AtomicBool) -> Result<TerminalHome> {
        self.check()?;
        let plan = self.0.home.as_ref().ok_or("示例账号只能使用本机试运行。")?;
        let home = plan.prepare(&self.0.identity, &self.0.base, || {
            !stop.load(Ordering::Acquire) && self.check().is_ok()
        })?;
        self.check()?;
        Ok(home)
    }
    pub fn online(&self) -> bool {
        self.0.account.permit.owner.wire.online()
    }
    pub fn check(&self) -> Result<()> {
        self.0.check()
    }
    pub fn session_current(&self) -> bool {
        self.0.account.permit.current()
    }
    pub fn tool(&self) -> Tool {
        self.0.identity.tool()
    }
    pub fn realm(&self) -> Realm {
        self.0.identity.realm()
    }
    pub fn line(&self) -> Line {
        self.0.identity.line()
    }
    pub fn model(&self) -> &str {
        self.0.identity.model()
    }
    pub fn matches(&self, base: &Path) -> bool {
        self.0.base == base
    }
}
