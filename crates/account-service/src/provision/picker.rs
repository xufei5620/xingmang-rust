//! Explicit key and model selection. Listing reads public metadata only.
//! Resolve exactly one account record on selection and again on confirmation.
//! Only a manually supplied key can live in an unfinished model menu.
mod launch;
use super::{
    Attempt, Call, Client, Installation, Inventory, ManagedSession, Material, Op, Row, Tool,
    model_choices::{self, ModelChoices},
    now, protocol,
};
pub use launch::{LaunchReview, VerifiedLaunch};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};
use xingmang_account_core::Realm;
use xingmang_cli_config::{
    Summary,
    auto_apply::Selection,
    key_options::{KeyOptions, KeyPage, KeyStatus, KeySummary, PageProgress},
    managed::ManagedQuota,
    post_install::Scope,
};
use xingmang_route_policy::Line;
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, &'static str>;
const STALE: &str = "账号或配置已变化，请重新读取。";
const UNAVAILABLE: &str = "这把密钥的状态或分组有变化，请重新选择。";
const INCOMPLETE: &str = "密钥列表不完整，未使用部分结果。请刷新后再试。";
const MODELS: &str = "没有读到可选型号，请检查这把密钥和线路。";
const REMOVED: &str = "这款型号已不可用，请重新选择。";
const STOP: &str = "已取消。";

struct Account {
    permit: Installation,
    scope: Scope,
}
impl Account {
    fn attempt<'a>(&'a self, target: &Target, stop: &'a AtomicBool) -> Attempt<'a> {
        Attempt {
            permit: &self.permit,
            scope: ManagedSession {
                account: self.scope.account,
                revision: self.scope.generation,
            },
            tool: target.tool,
            line: target.line,
            stop,
            start: Instant::now(),
        }
    }
}
struct Target {
    profile: Selection,
    tool: Tool,
    realm: Realm,
    line: Line,
}
impl Target {
    fn start(base: &Path, tool: Tool, realm: Realm, line: Line) -> Result<Self> {
        let tool = match tool {
            Tool::CodexDesktop => Tool::Codex,
            Tool::AntigravityDesktop => Tool::AntigravityCli,
            other => other,
        };
        Ok(Self {
            profile: Selection::start(base, tool)?,
            tool,
            realm,
            line,
        })
    }
}
pub struct KeyMenu {
    account: Account,
    target: Target,
    options: Vec<KeySummary>,
    current: Option<u64>,
}
enum Source {
    Chosen(Account, KeySummary),
    Manual(Client, Zeroizing<String>),
}
pub struct ModelMenu {
    source: Source,
    target: Target,
    ids: Vec<String>,
}
struct Checked {
    key: Zeroizing<String>,
    ids: Vec<String>,
    agy: Vec<String>,
}

fn available(row: &Row, inv: &Inventory, time: u64) -> bool {
    row.status == KeyStatus::Enabled
        && !row.restricted
        && row.limits.expires_at.is_none_or(|end| end > time)
        && !matches!(
            row.limits.quota,
            ManagedQuota::Unknown | ManagedQuota::Remaining(0)
        )
        && inv.groups.candidates.iter().any(|g| g.name == row.group)
}

fn options(inv: &Inventory, known: Option<u64>, scope: Scope) -> Result<Vec<KeySummary>> {
    let time = now() / 1000;
    let summaries = inv
        .rows
        .iter()
        .filter(|row| available(row, inv, time))
        .map(|row| {
            if row.account != scope.account {
                return Err(STALE);
            }
            KeySummary::new(
                row.account,
                row.id,
                &row.name,
                &row.group,
                &row.suffix,
                row.status,
                row.limits.expires_at,
            )
            .ok_or(INCOMPLETE)
        })
        .collect::<Result<Vec<_>>>()?;
    let current = summaries.iter().find(|k| Some(k.id()) == known).cloned();
    let mut picker = KeyOptions::new(scope.account, current, time);
    let mut request = picker.begin_refresh().ok_or(INCOMPLETE)?;
    let total = summaries.len();
    let mut iter = summaries.into_iter();
    loop {
        let page = KeyPage {
            page: request.page,
            page_size: 100,
            total,
            rows: iter.by_ref().take(100).collect(),
        };
        match picker.accept_page(&request, page, time) {
            PageProgress::More => request = picker.pending().ok_or(INCOMPLETE)?,
            PageProgress::Complete => break,
            _ => return Err(INCOMPLETE),
        }
    }
    Ok(picker
        .current()
        .into_iter()
        .chain(picker.alternatives(time))
        .cloned()
        .collect())
}
impl Installation {
    pub fn key_menu(
        self,
        base: &Path,
        tool: Tool,
        generation: u64,
        line: Line,
        stop: &AtomicBool,
    ) -> Result<KeyMenu> {
        if !self.current() || stop.load(Ordering::Acquire) {
            return Err(STALE);
        }
        let scope = Scope {
            account: self.account(),
            generation,
        };
        let site = scope.account.realm();
        let line = if site == Realm::Legacy {
            self.line()
        } else {
            line
        };
        let target = Target::start(base, tool, site, line)?;
        let account = Account {
            permit: self,
            scope,
        };
        let op = account.attempt(&target, stop);
        let list = op.list().map_err(|e| e.message(site))?;
        let known = target
            .profile
            .known_id(&account.permit.provisioning.1, scope)?;
        let options = options(&list, known, scope)?;
        op.check().map_err(|_| STALE)?;
        let current = known.filter(|id| options.first().is_some_and(|k| k.id() == *id));
        Ok(KeyMenu {
            account,
            target,
            options,
            current,
        })
    }
}

impl KeyMenu {
    pub fn keys(&self) -> &[KeySummary] {
        &self.options
    }
    pub fn current(&self) -> Option<u64> {
        self.current
    }
    pub fn active(&self) -> bool {
        self.account.permit.current()
    }
    pub fn choose(self, id: u64, stop: &AtomicBool) -> Result<ModelMenu> {
        let summary = self
            .options
            .into_iter()
            .find(|row| row.id() == id)
            .ok_or(UNAVAILABLE)?;
        let source = Source::Chosen(self.account, summary);
        ModelMenu::load(self.target, source, stop)
    }
}
impl Client {
    /// The manual input goes only to the selected site's model directory,
    /// never to key-management endpoints. All UI text fields are discarded
    /// before opening the read-only result menu.
    pub fn manual_models(
        &self,
        base: &Path,
        tool: Tool,
        line: Line,
        key: &str,
        stop: &AtomicBool,
    ) -> Result<ModelMenu> {
        let key = xingmang_cli_config::normalized_key(key)?;
        let target = Target::start(base, tool, self.realm(), line)?;
        ModelMenu::load(target, Source::Manual(self.clone(), key), stop)
    }
}
impl Source {
    fn active(&self) -> bool {
        match self {
            Self::Chosen(a, _) => a.permit.current(),
            Self::Manual(..) => true,
        }
    }

    fn resolve(&self, target: &Target, stop: &AtomicBool) -> Result<Checked> {
        if stop.load(Ordering::Acquire) {
            return Err(STOP);
        }
        target.profile.current()?;
        let (mut client, key) = match self {
            Self::Manual(c, key) => (c.clone(), key.clone()),
            Self::Chosen(a, summary) => {
                let op = a.attempt(target, stop);
                let auth = a.permit.authorized().map_err(|_| STALE)?;
                if !summary.available(now() / 1000) {
                    return Err(UNAVAILABLE);
                }
                let info = op.client().get_profile(&auth).map_err(|_| STALE)?;
                if info.account != a.scope.account {
                    return Err(STALE);
                }
                let inv = op.list().map_err(|e| e.message(target.realm))?;
                let row = inv
                    .rows
                    .iter()
                    .find(|r| {
                        r.id == summary.id()
                            && r.name == summary.name()
                            && r.group == summary.group()
                            && r.account == a.scope.account
                            && available(r, &inv, now() / 1000)
                    })
                    .ok_or(UNAVAILABLE)?;
                let raw = op
                    .op(Op::Detail(row.id))
                    .map_err(|e| e.message(target.realm))?;
                let key = protocol::credential(&inv.groups, row, &raw, now() / 1000)
                    .map_err(|_| UNAVAILABLE)?;
                if key.trim_start_matches("sk-") == auth.token.trim_start_matches("sk-") {
                    return Err(UNAVAILABLE);
                }
                (op.client().clone(), key)
            }
        };
        if !self.active() || stop.load(Ordering::Acquire) {
            return Err(STALE);
        }
        client.route.line = target.line;
        let reply = client
            .request(Call::Models(target.realm, &key))
            .map_err(|_| MODELS)?;
        if !self.active() || stop.load(Ordering::Acquire) {
            return Err(STALE);
        }
        target.profile.current()?;
        match reply.status {
            200..=299 => (),
            401 | 403 => return Err("密钥验证未通过，请核对密钥和分组。"),
            402 => return Err("当前额度不足，未改配置。"),
            429 => return Err("请求太频繁，请稍后再试。"),
            _ => return Err(MODELS),
        }
        let (ids, agy) = if target.tool == Tool::AntigravityCli {
            let menu = model_choices::antigravity_menu(&reply.body).map_err(|_| MODELS)?;
            // Antigravity derives its default and companion models together.
            (vec![menu.first().ok_or(MODELS)?.clone()], menu)
        } else {
            let choices = ModelChoices::parse(target.tool, &reply.body).map_err(|_| MODELS)?;
            let mut ids = choices.interactive_ids();
            let recommended = choices.recommended();
            if let Some(index) = ids.iter().position(|s| Some(s.as_str()) == recommended) {
                ids[..=index].rotate_right(1);
            }
            (ids, Vec::new())
        };
        let secret = key.strip_prefix("sk-").unwrap_or(&key);
        if ids.is_empty()
            || ids
                .iter()
                .chain(&agy)
                .any(|s| s.contains(key.as_str()) || (!secret.is_empty() && s.contains(secret)))
        {
            return Err(MODELS);
        }
        Ok(Checked { key, ids, agy })
    }
}
impl ModelMenu {
    fn load(target: Target, source: Source, stop: &AtomicBool) -> Result<Self> {
        let ids = source.resolve(&target, stop)?.ids;
        Ok(Self {
            source,
            target,
            ids,
        })
    }
    pub fn ids(&self) -> &[String] {
        &self.ids
    }
    pub fn chosen(&self) -> Option<&KeySummary> {
        match &self.source {
            Source::Chosen(_, summary) => Some(summary),
            _ => None,
        }
    }
    pub fn active(&self) -> bool {
        self.source.active()
    }
    pub fn before(&self) -> Summary {
        self.target.profile.before()
    }
    pub fn line(&self) -> Line {
        self.target.line
    }
    pub fn confirm(self, model: &str, stop: &AtomicBool) -> Result<Summary> {
        if !self.ids.iter().any(|id| id == model) {
            return Err(REMOVED);
        }
        let checked = self.source.resolve(&self.target, stop)?;
        if !checked.ids.iter().any(|id| id == model) {
            return Err(REMOVED);
        }
        let identity = match &self.source {
            Source::Chosen(account, _) => Some((&account.permit.provisioning.1, account.scope)),
            Source::Manual(..) => None,
        };
        let material = Material {
            key: checked.key,
            key_id: self.chosen().map(KeySummary::id),
            model: Some(model.to_owned()),
            menu: checked.agy,
        };
        self.target.profile.apply(
            identity,
            self.target.realm,
            self.target.line,
            material,
            || !stop.load(Ordering::Acquire) && self.source.active(),
        )
    }
}
