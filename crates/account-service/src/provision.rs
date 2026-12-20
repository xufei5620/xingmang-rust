//! Account-bound CLI setup. Workers can request a link but never obtain the
//! login or tool credential as an API result. Sample and HTTPS clients run
//! the same selection, usage-limit, model and file checks.
use crate::{
    AccountId, Call, Client, Failure, Line, Realm, installation::Installation, now,
    reports::ReportKind, transport::Body,
};
use decode::{Groups, Row};
use std::{
    collections::HashSet,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use xingmang_cli_config::{
    auto_apply::{self, Material},
    groups::{GroupListing, managed_cli_profile, managed_key_name, resolve_group_listing},
    managed::{
        CachedManaged, ManagedCreation, ManagedDecision, ManagedError, ManagedOwner, ManagedRecord,
        ManagedResolver, ManagedSession, ManagedSnapshot,
    },
    model_choices::{self, ModelChoices},
    post_install::Request,
};
use xingmang_install_core::Tool;

mod decode;
mod picker;
mod protocol;
pub use picker::{KeyMenu, LaunchReview, ModelMenu, VerifiedLaunch};
pub(crate) use protocol::Op;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct AccountWork(Mutex<Ledger>, auto_apply::Ownership);

#[derive(Default)]
struct Ledger {
    // Only public references are cached. Every use re-reads server metadata.
    cache: Vec<Reference>,
    pending: Vec<Pending>,
}
struct Reference {
    tool: Tool,
    id: u64,
    group: String,
}
struct Pending {
    tool: Tool,
    resolver: ManagedResolver,
    issued: Option<u64>,
}
struct Inventory {
    groups: Groups,
    listing: GroupListing,
    rows: Vec<Row>,
}
struct Attempt<'a> {
    permit: &'a Installation,
    scope: ManagedSession,
    tool: Tool,
    line: Line,
    stop: &'a AtomicBool,
    start: Instant,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Problem {
    Account(Failure),
    Selection(ManagedError),
    Models,
    Unconfirmed,
}

impl Problem {
    pub fn message(self, realm: Realm) -> &'static str {
        match self {
            Self::Models => "未能核对这把密钥的可用型号，未写入配置。请检查线路和分组。",
            Self::Unconfirmed => "密钥创建结果待核对，请稍后重新检查。不会再提交一次创建。",
            Self::Selection(err) => err.message(realm),
            Self::Account(Failure::SessionLost | Failure::Stale | Failure::WrongRealm) => {
                "登录已改变，请重新确认当前账号。"
            }
            Self::Account(Failure::Restricted) => "账号或所选密钥暂不可用，未写入工具配置。",
            Self::Account(Failure::Busy) => "账号工具配置正在同步，请稍后再试。",
            Self::Account(_) => "没有读到完整账号数据，未修改工具配置。请稍后重试。",
        }
    }
}
impl From<Failure> for Problem {
    fn from(f: Failure) -> Self {
        Self::Account(f)
    }
}
impl From<ManagedError> for Problem {
    fn from(e: ManagedError) -> Self {
        Self::Selection(e)
    }
}
type Result<T> = std::result::Result<T, Problem>;

pub struct LinkResult {
    pub outcome: auto_apply::Outcome,
    pub problem: Option<Problem>,
}

impl Installation {
    /// Change only a verified tool's route, without any account API writes.
    pub fn follow_profile(
        &self,
        root: &Path,
        tool: Tool,
        scope: xingmang_cli_config::post_install::Scope,
        line: Line,
        stop: &AtomicBool,
    ) -> std::result::Result<Option<xingmang_cli_config::Summary>, &'static str> {
        let current =
            || self.current() && self.account() == scope.account && !stop.load(Ordering::Acquire);
        let line = if self.account().realm() == Realm::Legacy {
            self.line()
        } else {
            line
        };
        self.provisioning.1.follow(root, scope, tool, line, current)
    }

    /// Only call after an explicit confirmation for this account and tool.
    /// A pre-existing, unowned profile stops the operation before any network I/O.
    pub fn link(&self, root: &Path, request: Request, line: Line, stop: &AtomicBool) -> LinkResult {
        let mut problem = None;
        let current =
            || request.scope.is_some_and(|s| s.account == self.account()) && self.current();
        let line = if self.account().realm() == Realm::Legacy {
            self.line()
        } else {
            line
        };
        let outcome = self
            .provisioning
            .1
            .sync(root, request, line, current, stop, || {
                let scope = request.scope.ok_or("请先登录。")?;
                let attempt = Attempt {
                    permit: self,
                    scope: ManagedSession {
                        account: scope.account,
                        revision: scope.generation,
                    },
                    tool: request.tool,
                    line,
                    stop,
                    start: Instant::now(),
                };
                attempt.material().map_err(|e| {
                    problem = Some(e);
                    e.message(self.account().realm())
                })
            });
        LinkResult { outcome, problem }
    }
}

impl Attempt<'_> {
    fn check(&self) -> Result<()> {
        if self.stop.load(Ordering::Acquire)
            || self.scope.account != self.permit.account()
            || !self.permit.current()
        {
            return Err(Failure::Stale.into());
        }
        if self.start.elapsed() > Duration::from_secs(90) {
            return Err(Failure::Timeout.into());
        }
        Ok(())
    }
    fn client(&self) -> &Client {
        &self.permit.owner
    }
    fn account(&self) -> AccountId {
        self.scope.account
    }
    fn realm(&self) -> Realm {
        self.account().realm()
    }
    fn send(&self, client: &Client, call: Call<'_>) -> Result<Body> {
        self.check()?;
        let response = client.request(call)?;
        self.check()?;
        match response.status {
            200..=299 => Ok(response.body),
            401 => Err(Failure::SessionLost.into()),
            402 | 403 => Err(Failure::Restricted.into()),
            429 => Err(Failure::RateLimited.into()),
            _ => Err(Failure::Network.into()),
        }
    }
    fn op(&self, operation: Op) -> Result<Body> {
        let auth = self.permit.authorized()?;
        self.send(self.client(), Call::Tool(&auth, operation))
    }

    fn list(&self) -> Result<Inventory> {
        let account = self.account();
        let groups = decode::groups(account, &self.op(Op::Groups)?)?;
        let plans = if self.realm() == Realm::Legacy {
            let auth = self.permit.authorized()?;
            decode::subscriptions(
                account,
                &groups,
                &self.send(
                    self.client(),
                    Call::Report(&auth, ReportKind::Subscriptions),
                )?,
            )?
        } else {
            Vec::new()
        };
        let listing = resolve_group_listing(
            self.realm(),
            self.client().realm(),
            Some(&groups.candidates),
            Some(&plans),
            None,
            now() / 1000,
        )
        .ok_or(ManagedError::GroupUnavailable)?;
        let mut rows = Vec::new();
        let mut ids = HashSet::new();
        let mut total = None;
        for n in 1..=1000 {
            let page = decode::page(account, &groups, n, &self.op(Op::Page(n))?)?;
            if total.replace(page.total).is_some_and(|t| t != page.total)
                || page.rows.iter().any(|r| !ids.insert(r.id))
                || rows.len() + page.rows.len() > page.total
                || (page.rows.is_empty() && page.total > rows.len())
            {
                return Err(ManagedError::Incomplete.into());
            }
            rows.extend(page.rows);
            if rows.len() == page.total {
                self.check()?;
                return Ok(Inventory {
                    groups,
                    listing,
                    rows,
                });
            }
        }
        Err(ManagedError::Incomplete.into())
    }

    fn records<'a>(
        &self,
        inv: &'a Inventory,
        user: &str,
        cache: Option<CachedManaged<'_>>,
    ) -> Result<Vec<ManagedRecord<'a>>> {
        let realm = self.realm();
        let profile = managed_cli_profile(self.tool, realm).ok_or(ManagedError::UnsupportedTool)?;
        let mut result = Vec::with_capacity(inv.rows.len());
        for row in &inv.rows {
            // Match only records from this account's authenticated listing.
            // Never classify a chat key, a mask, or a value from disk as managed.
            if row.account != self.account() {
                return Err(Failure::Stale.into());
            }
            let matching = managed_key_name(self.tool, realm, user, &row.group);
            let fixed = row.name == profile.key_name;
            let name = matching.as_ref() == Some(&row.name);
            let prior = cache.is_some_and(|c| c.id == row.id && c.group == row.group);
            let legacy = realm == Realm::Legacy;
            let owned = if legacy {
                fixed && row.group_id.is_some() && row.group_id == inv.groups.legacy_id(&row.group)
            } else {
                fixed || name || prior
            };
            let owner = if owned {
                ManagedOwner::Confirmed(self.tool)
            } else if fixed || name {
                ManagedOwner::Unconfirmed
            } else {
                ManagedOwner::Other
            };
            result.push(row.managed(owner));
        }
        Ok(result)
    }

    fn select(&self, inv: &Inventory, user: &str, ledger: &mut Ledger) -> Result<ManagedDecision> {
        let cache = ledger
            .cache
            .iter()
            .find(|entry| entry.tool == self.tool)
            .map(|entry| CachedManaged {
                account: self.account(),
                tool: self.tool,
                id: entry.id,
                group: &entry.group,
                all_tools_cached: xingmang_cli_config::TOOLS
                    .iter()
                    .all(|tool| ledger.cache.iter().any(|c| c.tool == *tool)),
            });
        if let Some(old) = cache
            && !inv.rows.iter().any(|r| r.id == old.id)
        {
            return Err(ManagedError::Incomplete.into());
        }
        let records = self.records(inv, user, cache)?;
        let snapshot = ManagedSnapshot {
            session: self.scope,
            groups: &inv.listing,
            total: inv.rows.len(),
            rows: &records,
        };
        self.check()?;
        if let Some(index) = ledger.pending.iter().position(|op| op.tool == self.tool) {
            let pending = &mut ledger.pending[index];
            let result = pending.resolver.read_back(
                Some(self.scope),
                &snapshot,
                pending.issued,
                now() / 1000,
            )?;
            ledger.pending.swap_remove(index);
            return Ok(result);
        }
        let mut resolver = ManagedResolver::new(self.scope, self.tool, user)?;
        let decision = resolver.resolve(Some(self.scope), &snapshot, cache, now() / 1000)?;
        if let ManagedDecision::Create(request) = &decision {
            let op = protocol::create(self.realm(), &inv.groups, request, now() / 1000)?;
            self.check()?;
            // Retain a pending read-back even on a timeout or disconnect. A
            // second click must not automatically create another paid key.
            ledger.pending.push(Pending {
                tool: self.tool,
                resolver,
                issued: None,
            });
            let slot = ledger.pending.last_mut().ok_or(Problem::Unconfirmed)?;
            self.issue(op, request, inv, slot)
                .map_err(|_| Problem::Unconfirmed)?;
        }
        Ok(decision)
    }

    fn issue(
        &self,
        op: Op,
        request: &ManagedCreation,
        inv: &Inventory,
        slot: &mut Pending,
    ) -> Result<()> {
        let raw = self.op(op)?;
        if self.realm() == Realm::Xingmang {
            return Ok(protocol::new_receipt(self.account(), &raw)?);
        }
        let row = protocol::legacy_receipt(self.account(), &inv.groups, &raw)?;
        if row.name != request.name
            || row.group != request.group
            || row.restricted
            || row.limits.quota != request.limits.quota
            || inv.rows.iter().any(|r| r.id == row.id)
        {
            return Err(ManagedError::Conflict.into());
        }
        slot.issued = Some(row.id);
        if let Some(op) = protocol::end_time(&row, request, now() / 1000)? {
            let updated = protocol::legacy_receipt(self.account(), &inv.groups, &self.op(op)?)?;
            if updated.id != row.id
                || updated.group_id != row.group_id
                || updated.name != row.name
                || updated.limits != request.limits
                || updated.restricted
            {
                return Err(ManagedError::Conflict.into());
            }
        }
        Ok(())
    }
    fn material(&self) -> Result<Material> {
        self.check()?;
        let mut ledger = self
            .permit
            .provisioning
            .0
            .lock()
            .map_err(|_| Failure::Busy)?;
        self.check()?;
        let auth = self.permit.authorized()?;
        let profile = self.client().get_profile(&auth)?;
        if profile.account != self.account() {
            return Err(Failure::Stale.into());
        }
        let mut inv = self.list()?;
        let mut decision = self.select(&inv, &profile.name, &mut ledger)?;
        if matches!(decision, ManagedDecision::Create(_)) {
            inv = self.list()?;
            decision = self.select(&inv, &profile.name, &mut ledger)?;
        }
        let ManagedDecision::Ready { id, group, .. } = decision else {
            return Err(Problem::Unconfirmed);
        };
        let row = inv
            .rows
            .iter()
            .find(|r| r.id == id && r.group == group)
            .ok_or(ManagedError::Incomplete)?;
        let raw = self.op(Op::Detail(id))?;
        let key = protocol::credential(&inv.groups, row, &raw, now() / 1000)?;
        // Never use a login bearer as a model credential, even if repeated
        // by a malformed key-detail response with or without the sk- prefix.
        let raw_key = key.strip_prefix("sk-").unwrap_or(&key);
        let login = auth.token.strip_prefix("sk-").unwrap_or(&auth.token);
        if raw_key == login {
            return Err(Failure::Restricted.into());
        }
        // Keep only an ID/group hint. It must still be revalidated on next use.
        ledger.cache.retain(|r| r.tool != self.tool);
        ledger.cache.push(Reference {
            tool: self.tool,
            id,
            group,
        });
        let mut client = self.client().clone();
        client.route.line = self.line;
        let body = self
            .send(&client, Call::Models(self.realm(), &key))
            .map_err(|_| Problem::Models)?;
        let (model, menu) = if self.tool == Tool::AntigravityCli {
            let menu = model_choices::antigravity_menu(&body).map_err(|_| Problem::Models)?;
            (menu.first().cloned(), menu)
        } else {
            let choices = ModelChoices::parse(self.tool, &body).map_err(|_| Problem::Models)?;
            (choices.recommended().map(str::to_owned), Vec::new())
        };
        let model = model.ok_or(Problem::Models)?;
        if model.contains(&*key) || menu.iter().any(|m| m.contains(&*key)) {
            return Err(Problem::Models);
        }
        self.check()?;
        Ok(Material {
            key_id: Some(id),
            key,
            model: Some(model),
            menu,
        })
    }
}
