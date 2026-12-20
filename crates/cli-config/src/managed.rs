//! Offline decisions for one CLI, one authenticated account and one sync attempt.
//! The host supplies complete public snapshots and keeps this resolver alive through
//! transport failures. A successful create request still needs a separate read-back.

use crate::groups::{
    GroupListing, GroupSource, ResolvedGroup, current_account_group_name,
    is_managed_cli_group_name, managed_cli_profile, managed_key_name,
};
use crate::key_options::KeyStatus;
use std::collections::HashSet;
use xingmang_account_core::{AccountId, Realm};
use xingmang_tool_planner::Tool;

/// Change the revision even on a sign-out followed by a sign-in as the same user.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ManagedSession {
    pub account: AccountId,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManagedOwner {
    /// Affirmative evidence from the authenticated account service, tied to this ID.
    /// A display name, group, local setting or public suffix alone never qualifies.
    Confirmed(Tool),
    /// A personal key, a chat key, or another independently identified purpose.
    Other,
    Unconfirmed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManagedQuota {
    Unlimited,
    /// Exact remaining units, using the host's fixed account scale in both snapshots.
    Remaining(u64),
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ManagedLimits {
    pub quota: ManagedQuota,
    /// Unix seconds. None means explicitly non-expiring. Reject malformed dates upstream.
    pub expires_at: Option<u64>,
}

impl ManagedLimits {
    pub const UNLIMITED: Self = Self {
        quota: ManagedQuota::Unlimited,
        expires_at: None,
    };
}

/// Display metadata only. Do not include a secret, a mask, or a fingerprint.
#[derive(Clone, Copy)]
pub struct ManagedRecord<'a> {
    pub account: AccountId,
    pub id: u64,
    pub name: &'a str,
    pub group: &'a str,
    pub owner: ManagedOwner,
    pub status: KeyStatus,
    pub limits: ManagedLimits,
    pub restricted: bool,
}

pub struct ManagedSnapshot<'a> {
    pub session: ManagedSession,
    /// Resolve for this session. Exclude ambiguous legacy group names before normalization.
    pub groups: &'a GroupListing,
    /// Count before filtering by group, owner, status, or availability.
    pub total: usize,
    pub rows: &'a [ManagedRecord<'a>],
}

#[derive(Clone, Copy)]
pub struct CachedManaged<'a> {
    pub account: AccountId,
    pub tool: Tool,
    pub id: u64,
    pub group: &'a str,
    pub all_tools_cached: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManagedSource {
    Cache,
    Server,
    ReadBack,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ManagedCreation {
    pub tool: Tool,
    pub group: String,
    pub name: String,
    pub limits: ManagedLimits,
}

#[derive(Debug, Eq, PartialEq)]
pub enum ManagedDecision {
    Ready {
        id: u64,
        group: String,
        source: ManagedSource,
    },
    Create(ManagedCreation),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ManagedError {
    UnsupportedTool,
    AccountChanged,
    Incomplete,
    GroupUnavailable,
    Conflict,
    UnknownQuota,
    Exhausted,
    Disabled,
    Expired,
    Restricted,
    AwaitingReadBack,
    Finished,
}

impl ManagedError {
    pub fn message(self, realm: Realm) -> &'static str {
        match self {
            Self::UnsupportedTool => "此工具不支持自动配置。",
            Self::AccountChanged => "账号已切换，已停止本次密钥初始化。",
            Self::Incomplete => "未能核对完整的密钥列表，请刷新后重试。",
            Self::GroupUnavailable => "分组不存在、不可用或名称重复，请确认账号可用分组。",
            Self::Conflict => "密钥归属或设置与本次操作不符，已停止自动配置。",
            Self::UnknownQuota => "未能确认原密钥的额度，暂未自动更换。",
            Self::Exhausted => "该工具的额度已用完，请在密钥管理中调整额度上限后重试。",
            Self::Disabled if realm == Realm::Legacy => "该密钥已停用，请在历史账号官网启用。",
            Self::Expired if realm == Realm::Legacy => {
                "该密钥已到期，请在历史账号官网调整过期时间。"
            }
            Self::Disabled => "该密钥已停用，请在个人中心的密钥管理中启用。",
            Self::Expired => "该密钥已到期，请在个人中心的密钥管理中调整有效期。",
            Self::Restricted => "该密钥限制了模型或访问来源，无法自动配置。",
            Self::AwaitingReadBack => "创建结果尚未确认，请刷新密钥列表，暂勿重复创建。",
            Self::Finished => "本次密钥初始化已结束。",
        }
    }
}

fn valid_id(id: u64) -> bool {
    (1..1_u64 << 53).contains(&id)
}

impl ManagedSnapshot<'_> {
    fn checked_ids(&self) -> Result<HashSet<u64>, ManagedError> {
        if self.total != self.rows.len() || self.total > 100_000 {
            return Err(ManagedError::Incomplete);
        }
        let mut ids = HashSet::with_capacity(self.total);
        for row in self.rows {
            if row.account != self.session.account {
                return Err(ManagedError::AccountChanged);
            }
            if !valid_id(row.id) || !ids.insert(row.id) {
                return Err(ManagedError::Incomplete);
            }
        }
        Ok(ids)
    }

    fn has_group(&self, group: &str) -> bool {
        is_managed_cli_group_name(group)
            && self.groups.names.iter().filter(|s| *s == group).count() == 1
    }
}

impl ManagedRecord<'_> {
    fn check(self, now: u64) -> Result<(), ManagedError> {
        match self.status {
            KeyStatus::Disabled => return Err(ManagedError::Disabled),
            KeyStatus::Expired => return Err(ManagedError::Expired),
            KeyStatus::Exhausted => return Err(ManagedError::Exhausted),
            KeyStatus::Enabled => {}
        }
        if self.limits.expires_at.is_some_and(|until| until <= now) {
            return Err(ManagedError::Expired);
        }
        match self.limits.quota {
            ManagedQuota::Unknown => Err(ManagedError::UnknownQuota),
            ManagedQuota::Remaining(0) => Err(ManagedError::Exhausted),
            _ if self.restricted => Err(ManagedError::Restricted),
            _ => Ok(()),
        }
    }

    fn ready(self, source: ManagedSource) -> ManagedDecision {
        ManagedDecision::Ready {
            id: self.id,
            group: self.group.into(),
            source,
        }
    }
}

struct Pending {
    request: ManagedCreation,
    before: HashSet<u64>,
    created_id: Option<u64>,
}

enum Phase {
    Selecting,
    Pending(Pending),
    Finished,
    Cancelled,
}

/// Serialize attempts per account and tool in the host. Keep this non-cloneable state
/// for a retry, including a timeout immediately after dispatching a creation.
pub struct ManagedResolver {
    session: ManagedSession,
    tool: Tool,
    username: String,
    fixed_name: &'static str,
    phase: Phase,
}

impl ManagedResolver {
    pub fn new(session: ManagedSession, tool: Tool, username: &str) -> Result<Self, ManagedError> {
        // Antigravity shares the historical Gemini key, but it must never join the
        // login-time batch. Only the host's explicit Antigravity flow requests it.
        if tool != Tool::AntigravityCli && !crate::TOOLS.contains(&tool) {
            return Err(ManagedError::UnsupportedTool);
        }
        let profile = managed_cli_profile(tool, session.account.realm())
            .ok_or(ManagedError::UnsupportedTool)?;
        Ok(Self {
            session,
            tool,
            username: username.to_owned(),
            fixed_name: profile.key_name,
            phase: Phase::Selecting,
        })
    }

    fn guard(
        &mut self,
        current: Option<ManagedSession>,
        snapshot: &ManagedSnapshot<'_>,
    ) -> Result<(), ManagedError> {
        if current != Some(self.session)
            || snapshot.session != self.session
            || matches!(self.phase, Phase::Cancelled)
        {
            self.phase = Phase::Cancelled;
            return Err(ManagedError::AccountChanged);
        }
        if matches!(self.phase, Phase::Finished) {
            return Err(ManagedError::Finished);
        }
        Ok(())
    }

    fn target<'a>(
        &self,
        snapshot: &'a ManagedSnapshot<'_>,
        cached: Option<CachedManaged<'a>>,
    ) -> Result<&'a str, ManagedError> {
        let realm = self.session.account.realm();
        let ResolvedGroup { group, source, .. } = match self.tool {
            Tool::Claude => &snapshot.groups.claude,
            Tool::Codex => &snapshot.groups.codex,
            Tool::Grok => &snapshot.groups.grok,
            Tool::AntigravityCli => &snapshot.groups.antigravity,
            _ => return Err(ManagedError::UnsupportedTool),
        };
        let mut target = group.as_str();
        if let Some(cache) = cached {
            if cache.account != self.session.account
                || cache.tool != self.tool
                || !valid_id(cache.id)
                || !is_managed_cli_group_name(cache.group)
            {
                return Err(ManagedError::Conflict);
            }
            let previous = current_account_group_name(realm, cache.group);
            // Antigravity has its own cache slot on both sites. A confirmed key
            // there does not depend on login having cached the other three tools.
            // An active subscription or an explicit default still takes precedence.
            let protect_cached_group = if self.tool == Tool::AntigravityCli {
                snapshot
                    .rows
                    .iter()
                    .any(|row| row.id == cache.id && row.group == previous)
            } else {
                realm == Realm::Xingmang && cache.all_tools_cached
            };
            if *source == GroupSource::Fallback
                || (protect_cached_group
                    && matches!(source, GroupSource::Alias | GroupSource::Detected)
                    && snapshot.has_group(previous))
            {
                target = previous;
            }
        } else if *source == GroupSource::Fallback {
            return Err(ManagedError::GroupUnavailable);
        }
        snapshot
            .has_group(target)
            .then_some(target)
            .ok_or(ManagedError::GroupUnavailable)
    }

    /// Decisions refer only to the supplied account. A cache hit is a hint until
    /// reconfirmed by ID in the complete server snapshot.
    pub fn resolve(
        &mut self,
        current: Option<ManagedSession>,
        snapshot: &ManagedSnapshot<'_>,
        cached: Option<CachedManaged<'_>>,
        now: u64,
    ) -> Result<ManagedDecision, ManagedError> {
        self.guard(current, snapshot)?;
        if matches!(self.phase, Phase::Pending(_)) {
            return Err(ManagedError::AwaitingReadBack);
        }
        let before = snapshot.checked_ids()?;
        let realm = self.session.account.realm();
        let group = self.target(snapshot, cached)?;
        let name = managed_key_name(self.tool, realm, &self.username, group)
            .ok_or(ManagedError::UnsupportedTool)?;
        let owner = ManagedOwner::Confirmed(self.tool);
        let previous = cached.and_then(|cache| snapshot.rows.iter().find(|r| r.id == cache.id));
        if let Some(row) = previous {
            if row.owner != owner {
                return Err(ManagedError::Conflict);
            }
            row.check(now)?;
        }
        let limits = previous
            .filter(|row| row.group != group)
            .map_or(ManagedLimits::UNLIMITED, |row| row.limits);
        // A regrouped, capped or time-limited key must get its own replacement.
        // Taking an unlimited sibling would silently lift a customer-set limit.
        let fresh = limits != ManagedLimits::UNLIMITED;
        let in_group = snapshot.rows.iter().filter(|r| r.group == group);
        let matches_name = |label: &str| label == self.fixed_name || label == name;
        let mut newest = None;
        let mut last_stop = None;
        let mut last_cap = 0;
        for row in in_group {
            let exact = matches_name(row.name);
            if exact && row.owner == ManagedOwner::Unconfirmed {
                return Err(ManagedError::Conflict);
            }
            if row.owner != owner {
                continue;
            }
            let cached_id = cached.is_some_and(|cache| cache.id == row.id);
            let historical = realm == Realm::Xingmang && row.name.starts_with("xingmang-desktop-");
            if !exact && !cached_id && !historical {
                continue;
            }
            match row.check(now) {
                Ok(()) if !fresh => {
                    if newest.is_none_or(|other: &ManagedRecord<'_>| other.id < row.id) {
                        newest = Some(row);
                    }
                }
                Err(ManagedError::Exhausted) if exact => last_cap = last_cap.max(row.id),
                Err(error @ (ManagedError::Disabled | ManagedError::Expired)) if exact => {
                    if last_stop.is_none_or(|(id, _)| id < row.id) {
                        last_stop = Some((row.id, error));
                    }
                }
                Err(ManagedError::UnknownQuota) => return Err(ManagedError::UnknownQuota),
                _ => {}
            }
        }
        // The username-group name may be shared. Only a newer tool-specific
        // fixed name can demonstrate that a previously exhausted cap was reset.
        let reset = newest
            .filter(|row| row.name == self.fixed_name)
            .map_or(0, |r| r.id);
        if limits.quota == ManagedQuota::Unlimited && last_cap > reset {
            return Err(ManagedError::Exhausted);
        }
        if !fresh
            && let Some((id, error)) = last_stop
            && newest.is_none_or(|r| r.id < id)
        {
            return Err(error);
        }
        let cached_row = previous.filter(|r| {
            r.group == group && r.id > last_cap && last_stop.is_none_or(|(id, _)| id < r.id)
        });
        if let Some(row) = cached_row.or(newest) {
            self.phase = Phase::Finished;
            return Ok(row.ready(if cached_row.is_some() {
                ManagedSource::Cache
            } else {
                ManagedSource::Server
            }));
        }
        let request = ManagedCreation {
            tool: self.tool,
            name,
            group: group.into(),
            limits,
        };
        self.phase = Phase::Pending(Pending {
            request: request.clone(),
            before,
            created_id: None,
        });
        Ok(ManagedDecision::Create(request))
    }

    /// Pass an ID only when the service returned it for this creation. If the
    /// response was lost, a single newly confirmed record must match all fields.
    /// A failed or incomplete read never reopens the create path.
    pub fn read_back(
        &mut self,
        current: Option<ManagedSession>,
        snapshot: &ManagedSnapshot<'_>,
        created_id: Option<u64>,
        now: u64,
    ) -> Result<ManagedDecision, ManagedError> {
        self.guard(current, snapshot)?;
        let Phase::Pending(pending) = &mut self.phase else {
            return Err(ManagedError::Conflict);
        };
        if let Some(id) = created_id {
            if !valid_id(id)
                || pending.before.contains(&id)
                || pending.created_id.is_some_and(|expected| expected != id)
            {
                return Err(ManagedError::Conflict);
            }
            // Keep a known ID even when the accompanying page is incomplete.
            pending.created_id = Some(id);
        }
        snapshot.checked_ids()?;
        let request = &pending.request;
        if !snapshot.has_group(&request.group) {
            return Err(ManagedError::GroupUnavailable);
        }
        let mut matches = snapshot.rows.iter().filter(|row| {
            !pending.before.contains(&row.id)
                && match pending.created_id {
                    Some(id) => row.id == id,
                    None => row.name == request.name && row.group == request.group,
                }
        });
        let row = matches.next().ok_or(ManagedError::AwaitingReadBack)?;
        if matches.next().is_some()
            || row.owner != ManagedOwner::Confirmed(self.tool)
            || row.name != request.name
            || row.group != request.group
        {
            return Err(ManagedError::Conflict);
        }
        row.check(now)?;
        if row.limits != request.limits {
            return Err(ManagedError::Conflict);
        }
        self.phase = Phase::Finished;
        Ok(row.ready(ManagedSource::ReadBack))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::{GroupCandidate, GroupSubscription, resolve_group_listing};
    use ManagedDecision::{Create, Ready};
    use ManagedError::*;
    use Realm::{Legacy, Xingmang};
    use Tool::{AntigravityCli, Claude, Codex};

    const FIXED: &str = "xingmang-desktop-codex";
    const NOW: u64 = 100;

    fn session(realm: Realm) -> ManagedSession {
        ManagedSession {
            account: AccountId::new(realm, 7).unwrap(),
            revision: 1,
        }
    }

    fn resolver(s: ManagedSession) -> ManagedResolver {
        ManagedResolver::new(s, Codex, "demo").unwrap()
    }

    fn listing(s: ManagedSession, names: &[&str]) -> GroupListing {
        let groups: Vec<_> = names.iter().map(|&n| GroupCandidate::new(n)).collect();
        let realm = s.account.realm();
        let subscriptions = [GroupSubscription {
            status: "active".into(),
            group_name: Some("GPT 月付".into()),
            ends_at: Some(NOW + 1),
        }];
        resolve_group_listing(realm, realm, Some(&groups), Some(&subscriptions), None, NOW).unwrap()
    }

    fn row(s: ManagedSession, id: u64) -> ManagedRecord<'static> {
        ManagedRecord {
            account: s.account,
            id,
            name: FIXED,
            group: "GPT",
            owner: ManagedOwner::Confirmed(Codex),
            status: KeyStatus::Enabled,
            limits: ManagedLimits::UNLIMITED,
            restricted: false,
        }
    }

    fn cache(s: ManagedSession, group: &str) -> CachedManaged<'_> {
        CachedManaged {
            account: s.account,
            tool: Codex,
            id: 5,
            group,
            all_tools_cached: true,
        }
    }

    fn snapshot<'a>(
        session: ManagedSession,
        groups: &'a GroupListing,
        rows: &'a [ManagedRecord<'a>],
    ) -> ManagedSnapshot<'a> {
        ManagedSnapshot {
            session,
            groups,
            total: rows.len(),
            rows,
        }
    }

    #[test]
    fn uses_the_confirmed_cached_id_and_never_a_manual_chat_or_other_tool_key() {
        let s = session(Xingmang);
        let groups = listing(s, &["GPT"]);
        let mut rows = [row(s, 5), row(s, 8), row(s, 10), row(s, 11), row(s, 12)];
        rows[1].name = "demo-GPT";
        rows[2].owner = ManagedOwner::Confirmed(Claude);
        rows[3].name = "demo-GPT-对话";
        rows[4].owner = ManagedOwner::Other;
        let list = snapshot(s, &groups, &rows);
        let cached = Some(cache(s, "GPT-中转/订阅"));
        assert!(matches!(
            resolver(s).resolve(Some(s), &list, cached, NOW),
            Ok(Ready {
                id: 5,
                source: ManagedSource::Cache,
                ..
            })
        ));
        assert!(matches!(
            resolver(s).resolve(Some(s), &list, None, NOW),
            Ok(Ready {
                id: 8,
                source: ManagedSource::Server,
                ..
            })
        ));
        rows[0].owner = ManagedOwner::Unconfirmed;
        let list = snapshot(s, &groups, &rows);
        assert_eq!(
            resolver(s).resolve(Some(s), &list, cached, NOW),
            Err(Conflict)
        );
        assert_eq!(
            resolver(s).resolve(Some(s), &list, None, NOW),
            Err(Conflict)
        );
    }

    #[test]
    fn only_a_newer_fixed_name_resets_an_exhausted_tool_cap() {
        for realm in [Xingmang, Legacy] {
            let s = session(realm);
            let groups = listing(s, &["GPT"]);
            let mut rows = [row(s, 2), row(s, 6), row(s, 9)];
            rows[1].limits.quota = ManagedQuota::Remaining(0);
            rows[2].name = "demo-GPT";
            let decide = |rows: &[ManagedRecord<'_>]| {
                resolver(s).resolve(Some(s), &snapshot(s, &groups, rows), None, NOW)
            };
            assert_eq!(decide(&rows), Err(Exhausted));
            rows[2].name = FIXED;
            assert!(matches!(decide(&rows), Ok(Ready { id: 9, .. })));
            rows[2].restricted = true;
            assert_eq!(decide(&rows), Err(Exhausted));
            rows[1].limits.quota = ManagedQuota::Unknown;
            assert_eq!(decide(&rows), Err(UnknownQuota));
        }
    }

    #[test]
    fn a_later_stop_prevents_using_older_rows_or_issuing_another_key() {
        for realm in [Xingmang, Legacy] {
            let s = session(realm);
            let groups = listing(s, &["GPT"]);
            for (status, expiry, expected) in [
                (KeyStatus::Enabled, Some(NOW), Expired),
                (KeyStatus::Disabled, None, Disabled),
                (KeyStatus::Expired, None, Expired),
                (KeyStatus::Exhausted, None, Exhausted),
            ] {
                let mut rows = [row(s, 5), row(s, 9)];
                rows[1].status = status;
                rows[1].limits.expires_at = expiry;
                let list = snapshot(s, &groups, &rows);
                assert_eq!(
                    resolver(s).resolve(Some(s), &list, Some(cache(s, "GPT")), NOW),
                    Err(expected)
                );
                assert!(!expected.message(realm).is_empty());
            }
        }
    }

    #[test]
    fn creates_only_for_an_available_group_and_obeys_each_realms_naming_rule() {
        for (realm, name) in [(Xingmang, "demo-GPT"), (Legacy, FIXED)] {
            let s = session(realm);
            let mut groups = listing(s, &["GPT"]);
            let decide =
                |g: &GroupListing| resolver(s).resolve(Some(s), &snapshot(s, g, &[]), None, NOW);
            assert!(matches!(decide(&groups), Ok(Create(c)) if c.name == name && c.group == "GPT"));
            groups.names.push("GPT".into());
            assert_eq!(decide(&groups), Err(GroupUnavailable));
            assert_eq!(decide(&listing(s, &[])), Err(GroupUnavailable));
            assert!(matches!(
                ManagedResolver::new(s, Tool::AntigravityDesktop, "demo"),
                Err(UnsupportedTool)
            ));
        }
    }

    const GEMINI_FIXED: &str = "xingmang-desktop-gemini";

    fn antigravity_row(s: ManagedSession, id: u64) -> ManagedRecord<'static> {
        ManagedRecord {
            name: GEMINI_FIXED,
            group: "Gemini",
            owner: ManagedOwner::Confirmed(AntigravityCli),
            ..row(s, id)
        }
    }

    fn antigravity_cache(s: ManagedSession, group: &str) -> CachedManaged<'_> {
        CachedManaged {
            tool: AntigravityCli,
            all_tools_cached: false,
            ..cache(s, group)
        }
    }

    #[test]
    fn antigravity_is_on_demand_and_reuses_only_confirmed_gemini_keys() {
        assert!(!crate::TOOLS.contains(&AntigravityCli));
        for (realm, expected_name) in [(Xingmang, "demo-Gemini"), (Legacy, GEMINI_FIXED)] {
            let s = session(realm);
            let groups = listing(s, &["GPT", "Gemini"]);
            let start = || ManagedResolver::new(s, AntigravityCli, "demo").unwrap();
            let empty = snapshot(s, &groups, &[]);
            assert!(matches!(
                start().resolve(Some(s), &empty, None, NOW),
                Ok(Create(c)) if c.tool == AntigravityCli
                    && c.group == "Gemini" && c.name == expected_name
            ));
            let missing = listing(s, &["default", "GPT"]);
            assert_eq!(
                start().resolve(Some(s), &snapshot(s, &missing, &[]), None, NOW),
                Err(GroupUnavailable)
            );
            let cached = Some(antigravity_cache(s, "Gemini"));
            let mut rows = [antigravity_row(s, 5)];
            let list = snapshot(s, &groups, &rows);
            assert!(matches!(
                start().resolve(Some(s), &list, cached, NOW),
                Ok(Ready {
                    id: 5,
                    source: ManagedSource::Cache,
                    ..
                })
            ));
            assert!(matches!(
                start().resolve(Some(s), &list, None, NOW),
                Ok(Ready {
                    id: 5,
                    source: ManagedSource::Server,
                    ..
                })
            ));
            for owner in [ManagedOwner::Confirmed(Codex), ManagedOwner::Unconfirmed] {
                rows[0].owner = owner;
                assert_eq!(
                    start().resolve(Some(s), &snapshot(s, &groups, &rows), cached, NOW),
                    Err(Conflict)
                );
            }
        }
    }

    #[test]
    fn antigravity_keeps_a_listed_cached_group_over_a_guess_on_either_site() {
        for realm in [Xingmang, Legacy] {
            let s = session(realm);
            let rows = [ManagedRecord {
                group: "原组",
                ..antigravity_row(s, 5)
            }];
            let decide = |names: &[&str]| {
                let groups = listing(s, names);
                ManagedResolver::new(s, AntigravityCli, "demo")
                    .unwrap()
                    .resolve(
                        Some(s),
                        &snapshot(s, &groups, &rows),
                        Some(antigravity_cache(s, "原组")),
                        NOW,
                    )
            };
            assert!(matches!(
                decide(&["原组", "Gemini 备用"]),
                Ok(Ready {
                    id: 5,
                    source: ManagedSource::Cache,
                    ..
                })
            ));
            assert!(matches!(decide(&["原组", "Gemini"]), Ok(Create(c)) if c.group == "Gemini"));
            assert!(matches!(decide(&["Gemini 备用"]), Ok(Create(c)) if c.group == "Gemini 备用"));
        }
    }

    #[test]
    fn antigravity_never_replaces_a_used_up_or_unknown_cap_with_an_unlimited_key() {
        for realm in [Xingmang, Legacy] {
            let s = session(realm);
            let groups = listing(s, &["Gemini", "Gemini 旧"]);
            for (quota, expected) in [
                (ManagedQuota::Remaining(0), Exhausted),
                (ManagedQuota::Unknown, UnknownQuota),
            ] {
                let mut rows = [antigravity_row(s, 5), antigravity_row(s, 9)];
                rows[0].limits.quota = quota;
                rows[1].name = "demo-Gemini";
                let start = || ManagedResolver::new(s, AntigravityCli, "demo").unwrap();
                assert_eq!(
                    start().resolve(Some(s), &snapshot(s, &groups, &rows), None, NOW),
                    Err(expected)
                );
                rows[0].group = "Gemini 旧";
                rows[1].name = GEMINI_FIXED;
                assert_eq!(
                    start().resolve(
                        Some(s),
                        &snapshot(s, &groups, &rows),
                        Some(antigravity_cache(s, "Gemini 旧")),
                        NOW,
                    ),
                    Err(expected)
                );
            }
        }
    }

    #[test]
    fn a_gemini_subscription_move_preserves_quota_and_expiry_through_read_back() {
        let s = session(Legacy);
        let candidates = [
            GroupCandidate::new("Gemini"),
            GroupCandidate::new("Gemini 月付"),
        ];
        let subs = [GroupSubscription {
            status: "active".into(),
            group_name: Some("Gemini 月付".into()),
            ends_at: Some(NOW + 1),
        }];
        let groups =
            resolve_group_listing(Legacy, Legacy, Some(&candidates), Some(&subs), None, NOW)
                .unwrap();
        let mut rows = [
            antigravity_row(s, 5),
            antigravity_row(s, 7),
            antigravity_row(s, 8),
        ];
        rows[0].limits = ManagedLimits {
            quota: ManagedQuota::Remaining(500),
            expires_at: Some(NOW + 20),
        };
        rows[1].group = "Gemini 月付";
        rows[2].group = "Gemini 月付";
        let mut flow = ManagedResolver::new(s, AntigravityCli, "demo").unwrap();
        let result = flow.resolve(
            Some(s),
            &snapshot(s, &groups, &rows[..2]),
            Some(antigravity_cache(s, "Gemini")),
            NOW,
        );
        assert!(matches!(
            result, Ok(Create(c)) if c.group == "Gemini 月付"
                && c.name == GEMINI_FIXED && c.limits == rows[0].limits
        ));
        assert_eq!(
            flow.read_back(Some(s), &snapshot(s, &groups, &rows), Some(8), NOW),
            Err(Conflict)
        );
        rows[2].limits = rows[0].limits;
        assert!(matches!(
            flow.read_back(Some(s), &snapshot(s, &groups, &rows), None, NOW),
            Ok(Ready {
                id: 8,
                source: ManagedSource::ReadBack,
                ..
            })
        ));
    }

    #[test]
    fn a_still_listed_cached_group_survives_a_guess_but_not_an_explicit_mapping() {
        let s = session(Xingmang);
        let mut groups = listing(s, &["原组", "GPT 备用"]);
        let mut rows = [row(s, 5)];
        rows[0].group = "原组";
        let decide = |g: &GroupListing| {
            resolver(s).resolve(Some(s), &snapshot(s, g, &rows), Some(cache(s, "原组")), NOW)
        };
        assert_eq!(groups.codex.source, GroupSource::Detected);
        assert!(matches!(decide(&groups), Ok(Ready { id: 5, .. })));
        groups.codex.source = GroupSource::Mapped;
        assert!(matches!(decide(&groups), Ok(Create(c)) if c.group == "GPT 备用"));
    }

    #[test]
    fn a_legacy_subscription_inherits_exact_limits_instead_of_an_unlimited_sibling() {
        let s = session(Legacy);
        let groups = listing(s, &["GPT", "GPT 月付"]);
        assert_eq!(groups.codex.source, GroupSource::Subscription);
        let mut rows = [row(s, 5), row(s, 7)];
        rows[0].limits = ManagedLimits {
            quota: ManagedQuota::Remaining(157),
            expires_at: Some(NOW + 9),
        };
        rows[1].group = "GPT 月付";
        let mut flow = resolver(s);
        let list = snapshot(s, &groups, &rows);
        let result = flow.resolve(Some(s), &list, Some(cache(s, "GPT")), NOW);
        assert!(
            matches!(result, Ok(Create(c)) if c.group == "GPT 月付" && c.limits == rows[0].limits)
        );
        let mut after = [rows[0], rows[1], rows[1]];
        after[2].id = 8;
        let list = snapshot(s, &groups, &after);
        assert_eq!(flow.read_back(Some(s), &list, Some(8), NOW), Err(Conflict));
        after[2].limits = rows[0].limits;
        let list = snapshot(s, &groups, &after);
        assert!(matches!(
            flow.read_back(Some(s), &list, None, NOW),
            Ok(Ready {
                id: 8,
                source: ManagedSource::ReadBack,
                ..
            })
        ));
    }

    #[test]
    fn retry_only_reads_and_keeps_an_acknowledged_id_even_after_an_incomplete_page() {
        let s = session(Xingmang);
        let groups = listing(s, &["GPT"]);
        let mut flow = resolver(s);
        let before = snapshot(s, &groups, &[]);
        assert!(matches!(
            flow.resolve(Some(s), &before, None, NOW),
            Ok(Create(_))
        ));
        for _ in 0..2 {
            assert_eq!(
                flow.resolve(Some(s), &before, None, NOW),
                Err(AwaitingReadBack)
            );
            assert_eq!(
                flow.read_back(Some(s), &before, None, NOW),
                Err(AwaitingReadBack)
            );
        }
        let mut incomplete = snapshot(s, &groups, &[]);
        incomplete.total = 2;
        assert_eq!(
            flow.read_back(Some(s), &incomplete, Some(6), NOW),
            Err(Incomplete)
        );
        let mut rows = [row(s, 6), row(s, 7)];
        rows[0].name = "demo-GPT";
        rows[1].name = "demo-GPT";
        let full = snapshot(s, &groups, &rows);
        assert_eq!(flow.read_back(Some(s), &full, Some(7), NOW), Err(Conflict));
        assert!(matches!(
            flow.read_back(Some(s), &full, None, NOW),
            Ok(Ready { id: 6, .. })
        ));
        assert_eq!(flow.resolve(Some(s), &before, None, NOW), Err(Finished));
    }

    #[test]
    fn a_lost_ack_requires_one_new_unambiguous_server_confirmed_record() {
        let s = session(Xingmang);
        let groups = listing(s, &["GPT", "旧组"]);
        let mut flow = resolver(s);
        let mut rows = [row(s, 3), row(s, 5), row(s, 8)];
        for row in &mut rows {
            row.name = "demo-GPT";
        }
        rows[0].owner = ManagedOwner::Other;
        let before = snapshot(s, &groups, &rows[..1]);
        assert!(matches!(
            flow.resolve(Some(s), &before, None, NOW),
            Ok(Create(_))
        ));
        let read = |flow: &mut ManagedResolver, rows: &[ManagedRecord<'_>]| {
            flow.read_back(Some(s), &snapshot(s, &groups, rows), None, NOW)
        };
        assert_eq!(read(&mut flow, &rows[..1]), Err(AwaitingReadBack));
        assert_eq!(read(&mut flow, &rows), Err(Conflict));
        rows[2].group = "旧组";
        rows[1].owner = ManagedOwner::Unconfirmed;
        assert_eq!(read(&mut flow, &rows), Err(Conflict));
        rows[1].owner = ManagedOwner::Confirmed(Codex);
        rows[1].limits.expires_at = Some(NOW);
        assert_eq!(read(&mut flow, &rows), Err(Expired));
        rows[1].limits.expires_at = None;
        assert!(matches!(read(&mut flow, &rows), Ok(Ready { id: 5, .. })));
    }

    #[test]
    fn account_switch_logout_and_same_account_relogin_cancel_the_attempt_permanently() {
        let s = session(Xingmang);
        let groups = listing(s, &["GPT"]);
        let before = snapshot(s, &groups, &[]);
        for current in [
            None,
            Some(session(Legacy)),
            Some(ManagedSession { revision: 2, ..s }),
            Some(ManagedSession {
                account: AccountId::new(Xingmang, 8).unwrap(),
                ..s
            }),
        ] {
            let mut flow = resolver(s);
            assert!(matches!(
                flow.resolve(Some(s), &before, None, NOW),
                Ok(Create(_))
            ));
            assert_eq!(
                flow.read_back(current, &before, None, NOW),
                Err(AccountChanged)
            );
            assert_eq!(
                flow.read_back(Some(s), &before, None, NOW),
                Err(AccountChanged)
            );
        }
    }

    #[test]
    fn rejects_duplicate_invalid_cross_account_and_incomplete_rows_before_creation() {
        let s = session(Legacy);
        let groups = listing(s, &["GPT"]);
        let mut rows = [row(s, 5), row(s, 5)];
        for id in [0, 5, 1_u64 << 53] {
            rows[1].id = id;
            let list = snapshot(s, &groups, &rows);
            assert_eq!(
                resolver(s).resolve(Some(s), &list, None, NOW),
                Err(Incomplete)
            );
        }
        rows[1] = row(session(Xingmang), 6);
        let list = snapshot(s, &groups, &rows);
        assert_eq!(
            resolver(s).resolve(Some(s), &list, None, NOW),
            Err(AccountChanged)
        );
        let mut list = snapshot(s, &groups, &[]);
        list.total = 1;
        assert_eq!(
            resolver(s).resolve(Some(s), &list, None, NOW),
            Err(Incomplete)
        );
    }
}
