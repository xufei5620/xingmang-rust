//! Decode authenticated account metadata only. Unknown fields, including any
//! upstream key material, are ignored by serde. Never forward server messages.

use serde::{
    Deserialize, Deserializer,
    de::{Error as _, MapAccess, Visitor},
};
use serde_json::value::RawValue;
use std::{
    collections::{HashMap, HashSet},
    fmt,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use xingmang_account_core::{AccountId, Failure, Realm};
use xingmang_cli_config::{
    groups::{GroupCandidate, GroupSubscription, is_managed_cli_group_name},
    key_options::KeyStatus,
    managed::{ManagedLimits, ManagedOwner, ManagedQuota, ManagedRecord},
};

const MAX_BYTES: usize = 512 * 1024;
const MAX_GROUPS: usize = 1_024;
const PAGE_SIZE: usize = 100;
const MAX_TOTAL: usize = 100_000;
const MAX_SECONDS: u64 = 253_402_300_799;

pub(super) struct Groups {
    account: AccountId,
    pub(super) candidates: Vec<GroupCandidate>,
    legacy_names: HashMap<u64, String>,
}

impl Groups {
    pub(super) fn legacy_id(&self, name: &str) -> Option<u64> {
        self.legacy_names
            .iter()
            .find_map(|(&id, n)| (n == name).then_some(id))
    }
}

pub(super) struct Page {
    pub(super) total: usize,
    pub(super) rows: Vec<Row>,
}

pub(super) struct Row {
    pub(super) account: AccountId,
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) suffix: String,
    pub(super) group: String,
    pub(super) group_id: Option<u64>,
    pub(super) status: KeyStatus,
    pub(super) limits: ManagedLimits,
    pub(super) restricted: bool,
}

impl Row {
    /// Only the caller can supply evidence bound to this account and record ID.
    /// In its absence the caller must use Unconfirmed, even for an exact name.
    pub(super) fn managed(&self, owner: ManagedOwner) -> ManagedRecord<'_> {
        ManagedRecord {
            account: self.account,
            id: self.id,
            name: &self.name,
            group: &self.group,
            owner,
            status: self.status,
            limits: self.limits,
            restricted: self.restricted,
        }
    }
}

fn require(valid: bool) -> Result<(), Failure> {
    valid.then_some(()).ok_or(Failure::Network)
}

fn id(value: u64) -> Result<u64, Failure> {
    require((1..1_u64 << 53).contains(&value))?;
    Ok(value)
}

fn owner(account: AccountId, user_id: u64) -> Result<(), Failure> {
    if user_id == account.user_id() {
        Ok(())
    } else {
        Err(Failure::Stale)
    }
}

fn label(value: &str, max: usize) -> bool {
    !value.trim().is_empty()
        && value.encode_utf16().take(max + 1).count() <= max
        && !value.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        && !value.to_ascii_lowercase().contains("bearer ")
        && !value
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .any(|part| part.to_ascii_lowercase().starts_with("sk-"))
        && !value.contains("****")
        && !value.contains("••••")
}

fn read<'a, T: Deserialize<'a>>(raw: &'a RawValue) -> Result<T, Failure> {
    serde_json::from_str(raw.get()).map_err(|_| Failure::Network)
}

fn object<'a, T: Deserialize<'a>>(raw: &'a RawValue) -> Result<T, Failure> {
    require(raw.get().starts_with('{'))?;
    read(raw)
}

// Some wire formats omit fields. When present, an explicit null must not
// bypass an identity check, or turn an invalid page header into an absent one.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

pub(super) fn payload(account: AccountId, bytes: &[u8]) -> Result<&RawValue, Failure> {
    #[derive(Deserialize)]
    struct Envelope<'a> {
        success: Option<bool>,
        code: Option<i64>,
        #[serde(default, deserialize_with = "present")]
        user_id: Option<u64>,
        #[serde(borrow)]
        data: &'a RawValue,
    }
    require(bytes.len() <= MAX_BYTES && bytes.trim_ascii_start().starts_with(b"{"))?;
    let env: Envelope<'_> = serde_json::from_slice(bytes).map_err(|_| Failure::Network)?;
    require(matches!(
        (account.realm(), env.success, env.code),
        (Realm::Xingmang, Some(true), None) | (Realm::Legacy, None, Some(0))
    ))?;
    if let Some(uid) = env.user_id {
        owner(account, uid)?;
    }
    Ok(env.data)
}

// A map collected directly into HashMap would silently accept a repeated group.
struct NamedGroups(Vec<GroupCandidate>);

impl<'de> Deserialize<'de> for NamedGroups {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Names;
        impl<'de> Visitor<'de> for Names {
            type Value = NamedGroups;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("可用分组对象")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<NamedGroups, A::Error> {
                let mut seen = HashSet::new();
                let mut groups = Vec::new();
                while let Some((name, raw)) = map.next_entry::<String, &RawValue>()? {
                    let name = name.trim().to_owned();
                    if seen.len() == MAX_GROUPS
                        || !seen.insert(name.clone())
                        || !matches!(raw.get().as_bytes()[0], b'{' | b'"' | b'-' | b'0'..=b'9')
                    {
                        return Err(A::Error::custom("分组数据异常或名称重复"));
                    }
                    // A directory can also list groups too long for a CLI key.
                    if !is_managed_cli_group_name(&name) {
                        continue;
                    }
                    if !label(&name, 128) {
                        return Err(A::Error::custom("分组名称异常"));
                    }
                    groups.push(GroupCandidate::new(name));
                }
                Ok(NamedGroups(groups))
            }
        }
        deserializer.deserialize_map(Names)
    }
}

pub(super) fn groups(account: AccountId, bytes: &[u8]) -> Result<Groups, Failure> {
    #[derive(Deserialize)]
    struct LegacyGroup {
        id: u64,
        name: String,
        platform: String,
        status: String,
        #[serde(default, deserialize_with = "present")]
        user_id: Option<u64>,
    }
    let raw = payload(account, bytes)?;
    let mut legacy_names = HashMap::new();
    let candidates = match account.realm() {
        Realm::Xingmang => read::<NamedGroups>(raw)?.0,
        Realm::Legacy => {
            let rows = read::<Vec<&RawValue>>(raw)?;
            require(rows.len() <= MAX_GROUPS)?;
            let mut ids = HashSet::new();
            let mut counts = HashMap::new();
            let mut active = Vec::new();
            for raw in rows {
                let row: LegacyGroup = object(raw)?;
                if let Some(uid) = row.user_id {
                    owner(account, uid)?;
                }
                require(
                    ids.insert(id(row.id)?)
                        && label(&row.name, 256)
                        && label(&row.platform, 64)
                        && label(&row.status, 32),
                )?;
                let name = row.name.trim().to_owned();
                if row.status.trim() == "active" && is_managed_cli_group_name(&name) {
                    *counts.entry(name.clone()).or_insert(0usize) += 1;
                    active.push((
                        row.id,
                        GroupCandidate {
                            name,
                            platform: Some(row.platform.trim().to_owned()),
                        },
                    ));
                }
            }
            // Exclude *all* ambiguous names before the CLI normalizes candidates.
            active
                .into_iter()
                .filter_map(|(id, group)| {
                    if counts[&group.name] != 1 {
                        return None;
                    }
                    legacy_names.insert(id, group.name.clone());
                    Some(group)
                })
                .collect()
        }
    };
    Ok(Groups {
        account,
        candidates,
        legacy_names,
    })
}

fn timestamp(raw: &str) -> Result<u64, Failure> {
    let when = OffsetDateTime::parse(raw, &Rfc3339).map_err(|_| Failure::Network)?;
    let seconds = u64::try_from(when.unix_timestamp()).map_err(|_| Failure::Network)?;
    require(seconds <= MAX_SECONDS)?;
    Ok(seconds)
}

pub(super) fn subscriptions(
    account: AccountId,
    groups: &Groups,
    bytes: &[u8],
) -> Result<Vec<GroupSubscription>, Failure> {
    #[derive(Deserialize)]
    struct Current<'a> {
        #[serde(default, deserialize_with = "present")]
        user_id: Option<u64>,
        #[serde(borrow)]
        subscriptions: Option<Vec<&'a RawValue>>,
    }
    #[derive(Deserialize)]
    struct Wrapper<'a> {
        #[serde(default, deserialize_with = "present")]
        user_id: Option<u64>,
        #[serde(borrow)]
        subscription: &'a RawValue,
    }
    // Only new-api subscription fields use the wire form accepted by
    // finiteNumberFromWire. Never apply string coercion to account or key IDs.
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum WireInteger {
        Number(u64),
        Text(String),
    }
    impl WireInteger {
        fn value(self) -> Result<u64, Failure> {
            match self {
                Self::Number(n) => Ok(n),
                Self::Text(text) => text.trim().parse().map_err(|_| Failure::Network),
            }
        }
    }
    #[derive(Deserialize)]
    struct CurrentEntry {
        id: WireInteger,
        #[serde(default, deserialize_with = "present")]
        user_id: Option<u64>,
        status: String,
        end_time: Option<WireInteger>,
    }
    #[derive(Deserialize)]
    struct LegacyEntry<'a> {
        id: u64,
        #[serde(default, deserialize_with = "present")]
        user_id: Option<u64>,
        status: String,
        group_id: u64,
        #[serde(borrow)]
        group: Option<&'a RawValue>,
        expires_at: Option<String>,
    }
    #[derive(Deserialize)]
    struct GroupRef {
        #[serde(default, deserialize_with = "present")]
        id: Option<u64>,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
    }
    if account != groups.account {
        return Err(Failure::Stale);
    }
    let data = payload(account, bytes)?;
    let entries: Vec<&RawValue> = match account.realm() {
        Realm::Xingmang => {
            let root: Current<'_> = object(data)?;
            if let Some(uid) = root.user_id {
                owner(account, uid)?;
            }
            root.subscriptions.unwrap_or_default()
        }
        Realm::Legacy => read(data)?,
    };
    require(entries.len() <= 200)?;
    let mut seen = HashSet::new();
    let mut subscriptions = Vec::new();
    for entry in entries {
        let (row_id, user_id, status, group_name, end) = match account.realm() {
            Realm::Xingmang => {
                let wrap: Wrapper<'_> = object(entry)?;
                if let Some(uid) = wrap.user_id {
                    owner(account, uid)?;
                }
                let row: CurrentEntry = object(wrap.subscription)?;
                // A plan ID on this site is not a routing group.
                let end = row
                    .end_time
                    .map(WireInteger::value)
                    .transpose()?
                    .filter(|&n| n > 0);
                (row.id.value()?, row.user_id, row.status, None, end)
            }
            Realm::Legacy => {
                let row: LegacyEntry<'_> = object(entry)?;
                let group_id = id(row.group_id)?;
                let mut name = None;
                if let Some(raw) = row.group {
                    let reference: GroupRef = object(raw)?;
                    require(reference.id.is_none_or(|id| id == group_id))?;
                    // Older subscriptions can have quota information but no
                    // group name. Only an explicit, matching name selects a group.
                    if let Some(given) = reference.name {
                        let available = groups.legacy_names.get(&group_id);
                        require(
                            label(&given, 256)
                                && available.is_none_or(|n| n == given.trim())
                                && groups
                                    .legacy_id(given.trim())
                                    .is_none_or(|id| id == group_id),
                        )?;
                        name = available.cloned();
                    }
                }
                (
                    row.id,
                    row.user_id,
                    row.status,
                    name,
                    row.expires_at.as_deref().map(timestamp).transpose()?,
                )
            }
        };
        if let Some(uid) = user_id {
            owner(account, uid)?;
        }
        require(
            seen.insert(id(row_id)?) && label(&status, 32) && end.is_none_or(|n| n <= MAX_SECONDS),
        )?;
        subscriptions.push(GroupSubscription {
            status,
            group_name,
            ends_at: end,
        });
    }
    Ok(subscriptions)
}

// The upstream list normally includes a masked key. Never forward a whole
// or unmasked value if a service sends a different shape.
fn masked_suffix(raw: Option<&RawValue>) -> String {
    let Some(mask) = raw.and_then(|value| serde_json::from_str::<&str>(value.get()).ok()) else {
        return String::new();
    };
    let Some((_, suffix)) = mask.rsplit_once("****") else {
        return String::new();
    };
    if suffix.len() > 4
        || !suffix
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        return String::new();
    }
    suffix.to_owned()
}
fn current_row(account: AccountId, raw: &RawValue) -> Result<Row, Failure> {
    #[derive(Deserialize)]
    struct CurrentRow<'a> {
        #[serde(borrow)]
        key: Option<&'a RawValue>,
        id: u64,
        #[serde(default, deserialize_with = "present")]
        user_id: Option<u64>,
        name: String,
        #[serde(default)]
        group: String,
        #[serde(default, deserialize_with = "present")]
        status: Option<u8>,
        #[serde(default, deserialize_with = "present")]
        expired_time: Option<i64>,
        unlimited_quota: Option<bool>,
        remain_quota: Option<i64>,
        #[serde(default)]
        model_limits_enabled: bool,
        allow_ips: Option<String>,
    }
    let row: CurrentRow<'_> = object(raw)?;
    if let Some(uid) = row.user_id {
        owner(account, uid)?;
    }
    require(label(&row.name, 256) && (row.group.is_empty() || label(&row.group, 256)))?;
    let status = match row.status {
        Some(1) => KeyStatus::Enabled,
        Some(2) => KeyStatus::Disabled,
        Some(3) => KeyStatus::Expired,
        Some(4) => KeyStatus::Exhausted,
        // A create/read-back listing may contain only id and name. Retain the
        // row for uniqueness checks without treating it as an enabled key.
        None => KeyStatus::Disabled,
        _ => return Err(Failure::Network),
    };
    let expires_at = match row.expired_time {
        None | Some(-1) => None,
        Some(n) if (0..=MAX_SECONDS as i64).contains(&n) => Some(n as u64),
        _ => return Err(Failure::Network),
    };
    let quota = match (row.unlimited_quota, row.remain_quota) {
        (Some(true), _) => ManagedQuota::Unlimited,
        (Some(false), Some(n)) => ManagedQuota::Remaining(n.max(0) as u64),
        _ => ManagedQuota::Unknown,
    };
    let restricted = row.status.is_none()
        || row.group.is_empty()
        || row.model_limits_enabled
        || row.allow_ips.is_some_and(|ips| !ips.trim().is_empty());
    Ok(Row {
        account,
        id: id(row.id)?,
        name: row.name,
        suffix: masked_suffix(row.key),
        group: row.group,
        group_id: None,
        status,
        limits: ManagedLimits { quota, expires_at },
        restricted,
    })
}

// Work from the JSON number, never a binary float. Round caps down and usage
// up so a sub-microdollar fraction can never add spendable quota. Only a
// literal zero cap means unlimited, including when the cap rounds down to zero.
fn micros(raw: &RawValue, usage: bool) -> Result<(u64, bool), Failure> {
    let text = raw.get();
    require(text.len() <= 64)?;
    let (base, exponent) = match text.split_once(['e', 'E']) {
        Some((base, exp)) => (base, exp.parse::<i32>().map_err(|_| Failure::Network)?),
        None => (text, 0),
    };
    let (whole, fraction) = base.split_once('.').unwrap_or((base, ""));
    let mantissa = whole
        .bytes()
        .chain(fraction.bytes())
        .try_fold(0u128, |n, digit| {
            require(digit.is_ascii_digit())?;
            n.checked_mul(10)
                .and_then(|v| v.checked_add(u128::from(digit - b'0')))
                .ok_or(Failure::Network)
        })?;
    if mantissa == 0 {
        return Ok((0, true));
    }
    let shift = exponent
        .checked_add(6)
        .and_then(|n| n.checked_sub(fraction.len() as i32))
        .ok_or(Failure::Network)?;
    let factor = 10u128.checked_pow(shift.unsigned_abs());
    let amount = if shift >= 0 {
        factor
            .and_then(|n| n.checked_mul(mantissa))
            .ok_or(Failure::Network)?
    } else if let Some(divisor) = factor {
        if usage {
            mantissa.div_ceil(divisor)
        } else {
            mantissa / divisor
        }
    } else {
        u128::from(usage)
    };
    Ok((u64::try_from(amount).map_err(|_| Failure::Network)?, false))
}

pub(super) fn legacy_row(
    account: AccountId,
    groups: &Groups,
    raw: &RawValue,
) -> Result<Row, Failure> {
    #[derive(Deserialize)]
    struct LegacyRow<'a> {
        #[serde(borrow)]
        key: Option<&'a RawValue>,
        id: u64,
        user_id: u64,
        name: String,
        status: String,
        #[serde(borrow)]
        group_id: &'a RawValue,
        expires_at: Option<String>,
        #[serde(borrow)]
        quota: Option<&'a RawValue>,
        #[serde(borrow)]
        quota_used: Option<&'a RawValue>,
        ip_whitelist: Option<Vec<serde::de::IgnoredAny>>,
        ip_blacklist: Option<Vec<serde::de::IgnoredAny>>,
    }
    if account != groups.account || account.realm() != Realm::Legacy {
        return Err(Failure::Stale);
    }
    let row: LegacyRow<'_> = object(raw)?;
    owner(account, row.user_id)?;
    require(label(&row.name, 256))?;
    let status = match row.status.as_str() {
        "active" => KeyStatus::Enabled,
        "inactive" => KeyStatus::Disabled,
        "expired" => KeyStatus::Expired,
        "quota_exhausted" => KeyStatus::Exhausted,
        _ => return Err(Failure::Network),
    };
    let group_id = read::<Option<u64>>(row.group_id)?.map(id).transpose()?;
    let group = group_id
        .and_then(|id| groups.legacy_names.get(&id))
        .cloned()
        .unwrap_or_default();
    let expires_at = row.expires_at.as_deref().map(timestamp).transpose()?;
    let cap = row.quota.map(|v| micros(v, false)).transpose()?;
    let used = row.quota_used.map(|v| micros(v, true)).transpose()?;
    let quota = match (cap, used) {
        (Some((_, true)), _) => ManagedQuota::Unlimited,
        (Some((cap, false)), Some((used, _))) => ManagedQuota::Remaining(cap.saturating_sub(used)),
        _ => ManagedQuota::Unknown,
    };
    Ok(Row {
        account,
        id: id(row.id)?,
        name: row.name,
        suffix: masked_suffix(row.key),
        restricted: group.is_empty()
            || row.ip_whitelist.is_some_and(|v| !v.is_empty())
            || row.ip_blacklist.is_some_and(|v| !v.is_empty()),
        group,
        group_id,
        status,
        limits: ManagedLimits { quota, expires_at },
    })
}

/// The caller must still verify a constant total and distinct IDs across pages.
pub(super) fn page(
    account: AccountId,
    groups: &Groups,
    expected_page: usize,
    bytes: &[u8],
) -> Result<Page, Failure> {
    #[derive(Default, Deserialize)]
    struct Batch<'a> {
        #[serde(default, deserialize_with = "present")]
        user_id: Option<u64>,
        #[serde(default, deserialize_with = "present")]
        page: Option<usize>,
        #[serde(default, deserialize_with = "present")]
        page_size: Option<usize>,
        #[serde(default, deserialize_with = "present")]
        total: Option<usize>,
        #[serde(borrow, default, deserialize_with = "present")]
        items: Option<Vec<&'a RawValue>>,
        #[serde(
            borrow,
            default,
            deserialize_with = "present",
            alias = "tokens",
            alias = "data"
        )]
        records: Option<Vec<&'a RawValue>>,
    }
    if account != groups.account {
        return Err(Failure::Stale);
    }
    let data = payload(account, bytes)?;
    let batch: Batch<'_> = if account.realm() == Realm::Xingmang && data.get().starts_with('[') {
        Batch {
            items: Some(read(data)?),
            ..Batch::default()
        }
    } else {
        object(data)?
    };
    if let Some(uid) = batch.user_id {
        owner(account, uid)?;
    }
    let items = match (batch.items, batch.records, account.realm()) {
        (Some(rows), None, _) | (None, Some(rows), Realm::Xingmang) => rows,
        _ => return Err(Failure::Network),
    };
    let count = items.len();
    let total = match batch.total {
        Some(n) => n,
        // Older new-api responses are sometimes just a collection. A full
        // page with no total cannot prove there is no existing key on page 2.
        None if account.realm() == Realm::Xingmang && expected_page == 1 && count < PAGE_SIZE => {
            count
        }
        None => return Err(Failure::Network),
    };
    require(
        (1..=MAX_TOTAL.div_ceil(PAGE_SIZE)).contains(&expected_page)
            && batch.page.is_none_or(|page| page == expected_page)
            && total <= MAX_TOTAL
            && count <= PAGE_SIZE
            && (count > 0 || (total == 0 && expected_page == 1)),
    )?;
    if let Some(size) = batch.page_size {
        require(size == PAGE_SIZE)?;
        let offset = (expected_page - 1) * PAGE_SIZE;
        require(count == total.saturating_sub(offset).min(PAGE_SIZE))?;
    } else {
        // Without a declared width, earlier pages may have been short. Each
        // contributed at least one item. The caller checks the cumulative count.
        require(expected_page - 1 + count <= total)?;
    }
    let mut seen = HashSet::new();
    let mut rows = Vec::with_capacity(count);
    for raw in items {
        let row = match account.realm() {
            Realm::Xingmang => current_row(account, raw)?,
            Realm::Legacy => legacy_row(account, groups, raw)?,
        };
        require(seen.insert(row.id))?;
        rows.push(row);
    }
    Ok(Page { total, rows })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use xingmang_account_core::Realm::{Legacy, Xingmang};

    fn account(realm: Realm) -> AccountId {
        AccountId::new(realm, 7).unwrap()
    }

    fn directory(realm: Realm) -> Groups {
        let body = match realm {
            Xingmang => json!({"success":true, "data":{"GPT":{"ratio":1}}}),
            Legacy => json!({"code":0, "data":[
                {"id":3, "name":"GPT", "platform":"openai", "status":"active"},
                {"id":4, "name":"GPT", "platform":"openai", "status":"inactive"},
                {"id":5, "name":"多组", "platform":"openai", "status":"active"},
                {"id":6, "name":" 多组 ", "platform":"grok", "status":"active"}
            ]}),
        };
        groups(account(realm), body.to_string().as_bytes()).unwrap()
    }

    fn current() -> Value {
        json!({
            "id":2,"user_id":7,"name":"xingmang-desktop-codex","group":"GPT",
            "status":1,"expired_time":-1,"unlimited_quota":false,"remain_quota":22,
            "model_limits_enabled":false,"allow_ips":null
        })
    }

    fn legacy() -> Value {
        json!({
            "id":2,"user_id":7,"name":"示例","group_id":3,
            "status":"active","expires_at":"1970-01-01T08:01:40+08:00",
            "quota":1.0025,"quota_used":0.0025
        })
    }

    fn one(realm: Realm, item: Value) -> Result<Row, Failure> {
        let data = json!({"page":1,"page_size":100,"total":1,"items":[item]});
        let body = match realm {
            Xingmang => json!({"success":true,"data":data}),
            Legacy => json!({"code":0,"data":data}),
        };
        let mut batch = page(
            account(realm),
            &directory(realm),
            1,
            body.to_string().as_bytes(),
        )?;
        assert_eq!(batch.total, 1);
        Ok(batch.rows.pop().unwrap())
    }

    #[test]
    fn accepts_native_listings_without_page_headers_and_keeps_identity_checks() {
        for realm in [Xingmang, Legacy] {
            let dir = directory(realm);
            let decode = |expected, data: Value| {
                let envelope = match realm {
                    Xingmang => json!({"success":true,"data":data}),
                    Legacy => json!({"code":0,"data":data}),
                };
                page(
                    account(realm),
                    &dir,
                    expected,
                    envelope.to_string().as_bytes(),
                )
            };
            let key = match realm {
                Xingmang => json!({"id":8,"name":"tester-GPT","group":"GPT","status":1,
                                   "remain_quota":500,"unlimited_quota":false,"expired_time":-1}),
                Legacy => json!({"id":4,"user_id":7,"name":"CLI","group_id":3,"status":"active"}),
            };
            let first = decode(1, json!({"items":[key],"total":2})).unwrap();
            assert_eq!(first.total, 2);
            assert_eq!(first.rows[0].group, "GPT");
            assert_eq!(first.rows[0].limits.expires_at, None);
            assert_eq!(
                first.rows[0].limits.quota,
                match realm {
                    Xingmang => ManagedQuota::Remaining(500),
                    Legacy => ManagedQuota::Unknown,
                }
            );
            let last = decode(2, json!({"items":[key],"total":2})).unwrap();
            assert_eq!(last.rows.len(), 1);
            assert_eq!(decode(1, json!({"items":[],"total":0})).unwrap().total, 0);
            for bad in [
                json!({"items":[key],"total":0}),
                json!({"items":[key],"total":null}),
                json!({"items":[key],"total":1,"user_id":8}),
                json!({"items":[key],"total":1,"page":null}),
                json!({"items":[key],"total":1,"page":2}),
                json!({"items":[key],"total":1,"page_size":99}),
                json!({"items":[key,key],"total":2}),
                json!({"items":[key],"records":[key],"total":1}),
            ] {
                assert!(decode(1, bad).is_err());
            }
            if realm == Legacy {
                let mut missing = key.clone();
                missing.as_object_mut().unwrap().remove("user_id");
                assert!(decode(1, json!({"items":[missing],"total":1})).is_err());
                assert!(decode(1, json!({"items":[key]})).is_err());
                assert!(decode(1, json!({"records":[key],"total":1})).is_err());
                assert!(decode(1, json!([key])).is_err());
            }
        }
    }

    #[test]
    fn short_new_api_collections_can_omit_total_but_do_not_prove_reuse() {
        let dir = directory(Xingmang);
        let decode = |expected, data: Value| {
            let envelope = json!({"success":true,"data":data});
            page(
                account(Xingmang),
                &dir,
                expected,
                envelope.to_string().as_bytes(),
            )
        };
        let sparse = json!({"id":99,"name":"tester-GPT"});
        for data in [
            json!([sparse]),
            json!({"items":[sparse]}),
            json!({"records":[sparse]}),
            json!({"tokens":[sparse]}),
            json!({"data":[sparse]}),
        ] {
            let batch = decode(1, data).unwrap();
            assert_eq!(batch.total, 1);
            let row = &batch.rows[0];
            assert_eq!(row.id, 99);
            assert_eq!(row.limits.quota, ManagedQuota::Unknown);
            assert!(row.restricted && row.group.is_empty());
            assert_eq!(
                row.managed(ManagedOwner::Unconfirmed).owner,
                ManagedOwner::Unconfirmed
            );
        }
        let full: Vec<_> = (1..=100).map(|id| json!({"id":id,"name":"CLI"})).collect();
        assert!(decode(1, json!({"items":full})).is_err());
        assert!(decode(1, json!(full)).is_err());
        assert_eq!(
            decode(1, json!({"items":full,"total":100})).unwrap().total,
            100
        );
        assert!(decode(2, json!({"items":[sparse]})).is_err());
        assert!(decode(1, json!({"total":0})).is_err());
        assert!(decode(1, json!({"items":null})).is_err());
    }

    #[test]
    fn compatible_subscription_fields_do_not_create_a_routing_group() {
        let dir = directory(Legacy);
        let body = br#"{"code":0,"data":[
            {"id":1,"group_id":3,"status":"active","group":{"name":"GPT","monthly_limit_usd":60}},
            {"id":2,"group_id":3,"status":"expired","group":{"daily_limit_usd":null}},
            {"id":3,"group_id":3,"status":"active"}
        ]}"#;
        let rows = subscriptions(account(Legacy), &dir, body).unwrap();
        assert_eq!(rows[0].group_name.as_deref(), Some("GPT"));
        assert!(rows.iter().all(|row| row.ends_at.is_none()));
        assert!(rows[1..].iter().all(|row| row.group_name.is_none()));
        let dir = directory(Xingmang);
        let empty = br#"{"success":true,"data":{"billing_preference":"subscription"}}"#;
        assert!(
            subscriptions(account(Xingmang), &dir, empty)
                .unwrap()
                .is_empty()
        );
        let body = br#"{"success":true,"data":{"subscriptions":[
            {"subscription":{"id":"4","plan_id":3,"status":"active","end_time":"100"}},
            {"subscription":{"id":5,"plan_id":3,"status":"active"}}
        ]}}"#;
        let rows = subscriptions(account(Xingmang), &dir, body).unwrap();
        assert_eq!(rows[0].ends_at, Some(100));
        assert_eq!(rows[1].ends_at, None);
        assert!(rows.iter().all(|row| row.group_name.is_none()));
    }

    #[test]
    fn directories_accept_native_values_and_omit_unusable_cli_names() {
        let body = json!({"success":true,"data":{
            " GPT ":{"ratio":"auto"}, "default":"默认分组", "auto":1, ("x".repeat(129)):1
        }});
        let dir = groups(account(Xingmang), body.to_string().as_bytes()).unwrap();
        assert_eq!(dir.candidates.len(), 3);
        for name in ["GPT", "default", "auto"] {
            assert!(
                dir.candidates
                    .iter()
                    .any(|candidate| candidate.name == name)
            );
        }
        let body = json!({"code":0,"data":[
            {"id":21,"name":" MAX 专线 ","platform":" anthropic ","status":" active "}
        ]});
        let dir = groups(account(Legacy), body.to_string().as_bytes()).unwrap();
        assert_eq!(dir.legacy_id("MAX 专线"), Some(21));
        assert_eq!(dir.candidates[0].platform.as_deref(), Some("anthropic"));
    }

    #[test]
    fn optional_fields_still_reject_ill_typed_values_and_cross_account_results() {
        for field in ["expired_time", "model_limits_enabled", "status", "group"] {
            let mut broken = current();
            broken[field] = Value::Null;
            assert!(one(Xingmang, broken).is_err());
        }
        let dir = directory(Legacy);
        let raw = br#"{"code":0,"data":{"id":4,"user_id":7,"name":"CLI","group_id":3,"status":"active"}}"#;
        let item = payload(account(Legacy), raw).unwrap();
        let row = legacy_row(account(Legacy), &dir, item).unwrap();
        assert_eq!(row.limits.quota, ManagedQuota::Unknown);
        assert!(matches!(
            legacy_row(account(Legacy), &directory(Xingmang), item),
            Err(Failure::Stale)
        ));
        assert!(matches!(
            legacy_row(account(Xingmang), &directory(Xingmang), item),
            Err(Failure::Stale)
        ));
        for bad in [Value::Null, json!(8), json!("7")] {
            let body = json!({"success":true,"user_id":bad,"data":{}});
            assert!(payload(account(Xingmang), body.to_string().as_bytes()).is_err());
            let body = json!({"success":true,"data":{"subscriptions":[
                {"user_id":bad,"subscription":{"id":1,"plan_id":3,"status":"active"}}
            ]}});
            assert!(
                subscriptions(
                    account(Xingmang),
                    &directory(Xingmang),
                    body.to_string().as_bytes()
                )
                .is_err()
            );
            let body = json!({"code":0,"data":[
                {"id":1,"group_id":3,"status":"active","user_id":bad}
            ]});
            assert!(subscriptions(account(Legacy), &dir, body.to_string().as_bytes()).is_err());
        }
    }

    #[test]
    fn group_names_are_unique_before_selection() {
        let groups_legacy = directory(Legacy);
        assert_eq!(groups_legacy.candidates.len(), 1);
        assert_eq!(groups_legacy.legacy_id("GPT"), Some(3));
        assert_eq!(groups_legacy.legacy_id("多组"), None);
        for bad in [
            r#"{"success":true,"data":{"GPT":1,"G\u0050T":2}}"#,
            r#"{"success":false,"data":{"GPT":1}}"#,
            r#"{"success":true,"code":0,"data":{"GPT":1}}"#,
            r#"{"success":true,"data":{"sk-invalid":1}}"#,
            r#"{"success":true,"data":{"GPT":false}}"#,
        ] {
            assert!(groups(account(Xingmang), bad.as_bytes()).is_err());
        }
        let duplicate = br#"{"code":0,"data":[
            {"id":3,"name":"A","platform":"openai","status":"active"},
            {"id":3,"name":"B","platform":"grok","status":"inactive"}]}"#;
        assert!(groups(account(Legacy), duplicate).is_err());
    }

    #[test]
    fn rejects_wrong_account_and_malformed_records_without_dropping_rows() {
        for (realm, item) in [(Xingmang, current()), (Legacy, legacy())] {
            for (field, invalid) in [
                ("id", json!(0)),
                ("id", json!(1_u64 << 53)),
                ("status", json!("unknown")),
                ("name", json!("sk-private")),
                ("name", json!("abc**********xyz")),
                ("name", json!("bad\nname")),
                ("user_id", json!("7")),
                ("user_id", Value::Null),
            ] {
                let mut bad = item.clone();
                bad[field] = invalid;
                assert!(one(realm, bad).is_err(), "{field}");
            }
            let mut wrong = item;
            wrong["user_id"] = json!(8);
            assert!(matches!(one(realm, wrong), Err(Failure::Stale)));
        }
        assert!(matches!(
            page(account(Legacy), &directory(Xingmang), 1, b"{}"),
            Err(Failure::Stale)
        ));
    }

    #[test]
    fn pages_have_exact_shape_even_on_a_short_final_page() {
        let dir = directory(Xingmang);
        for (expected, actual, size, total, count, ok) in [
            (1, 1, 100, 0, 0, true),
            (2, 2, 100, 101, 1, true),
            (0, 0, 100, 0, 0, false),
            (1, 2, 100, 101, 1, false),
            (1, 1, 99, 1, 1, false),
            (1, 1, 100, 101, 1, false),
            (2, 2, 100, 100, 0, false),
            (1, 1, 100, 0, 1, false),
            (1, 1, 100, 2, 2, false),
            (1, 1, 100, 100_001, 1, false),
        ] {
            let body = json!({"success":true,"data":{
                "page":actual,"page_size":size,"total":total,"items":vec![current();count]
            }});
            assert_eq!(
                page(
                    account(Xingmang),
                    &dir,
                    expected,
                    body.to_string().as_bytes()
                )
                .is_ok(),
                ok
            );
        }
    }

    #[test]
    fn ignores_private_fields_and_never_infers_ownership_from_a_name() {
        for opaque in [
            json!("fixture-only"),
            json!("abcd**********wxyz"),
            json!({"ignored":true}),
        ] {
            let mut item = current();
            item["key"] = opaque;
            item["owner"] = json!("confirmed");
            let row = one(Xingmang, item).unwrap();
            let record = row.managed(ManagedOwner::Unconfirmed);
            assert_eq!(record.owner, ManagedOwner::Unconfirmed);
            assert_eq!(record.name, "xingmang-desktop-codex");
            assert_eq!(record.group, "GPT");
            assert_eq!(record.limits.quota, ManagedQuota::Remaining(22));
            assert_eq!(record.limits.expires_at, None);
            assert!(!record.restricted);
        }
    }

    #[test]
    fn checks_status_expiry_restrictions_and_group_identity() {
        for (code, text, status) in [
            (1, "active", KeyStatus::Enabled),
            (2, "inactive", KeyStatus::Disabled),
            (3, "expired", KeyStatus::Expired),
            (4, "quota_exhausted", KeyStatus::Exhausted),
        ] {
            let mut a = current();
            a["status"] = json!(code);
            a["expired_time"] = json!(100);
            a["allow_ips"] = json!("127.0.0.1");
            let mut b = legacy();
            b["status"] = json!(text);
            b["ip_blacklist"] = json!(["127.0.0.1"]);
            for row in [one(Xingmang, a).unwrap(), one(Legacy, b).unwrap()] {
                assert_eq!(row.status, status);
                assert_eq!(row.limits.expires_at, Some(100));
                assert!(row.restricted);
            }
        }
        let mut a = current();
        a["model_limits_enabled"] = json!(true);
        assert!(one(Xingmang, a.clone()).unwrap().restricted);
        a["expired_time"] = json!(-2);
        assert!(one(Xingmang, a).is_err());
        let mut b = legacy();
        b["group_id"] = json!(5);
        b["expires_at"] = Value::Null;
        let row = one(Legacy, b.clone()).unwrap();
        assert_eq!(row.group_id, Some(5));
        assert!(row.restricted && row.group.is_empty() && row.limits.expires_at.is_none());
        b["expires_at"] = json!("no-date");
        assert!(one(Legacy, b).is_err());
    }

    #[test]
    fn preserves_native_units_and_never_invents_unlimited_credit() {
        use ManagedQuota::{Remaining, Unknown, Unlimited};
        for (cap, used, expected) in [
            (json!(0), Value::Null, Unlimited),
            (json!(1.0025), json!(0.0025), Remaining(1_000_000)),
            (json!(1.0000009), json!(0.0000001), Remaining(999_999)),
            (json!(1e-7), json!(0), Remaining(0)),
            (json!(1), json!(2), Remaining(0)),
            (json!(4), Value::Null, Unknown),
            (Value::Null, json!(0), Unknown),
        ] {
            let mut item = legacy();
            item["quota"] = cap;
            item["quota_used"] = used;
            assert_eq!(one(Legacy, item).unwrap().limits.quota, expected);
        }
        for amount in [json!(-1), json!(1e30), json!("10")] {
            let mut item = legacy();
            item["quota"] = amount;
            assert!(one(Legacy, item).is_err());
        }
        let mut item = current();
        item["remain_quota"] = Value::Null;
        assert_eq!(one(Xingmang, item.clone()).unwrap().limits.quota, Unknown);
        item["unlimited_quota"] = json!(true);
        assert_eq!(one(Xingmang, item).unwrap().limits.quota, Unlimited);
    }

    #[test]
    fn subscriptions_cannot_turn_an_unrelated_group_or_plan_into_a_target() {
        let legacy = directory(Legacy);
        for (uid, gid, name, ok) in [
            (7, 3, "GPT", true),
            (8, 3, "GPT", false),
            (7, 3, "Other", false),
            (7, 9, "GPT", false),
        ] {
            let body = json!({"code":0,"data":[{
                "id":5,"group_id":gid,"user_id":uid,"group":{"name":name},
                "status":"active","expires_at":"1970-01-01T00:01:40Z"
            }]});
            let rows = subscriptions(account(Legacy), &legacy, body.to_string().as_bytes());
            assert_eq!(rows.is_ok(), ok);
            if ok {
                let rows = rows.unwrap();
                assert_eq!(rows[0].group_name.as_deref(), Some("GPT"));
                assert_eq!(rows[0].ends_at, Some(100));
            }
        }
        let body = br#"{"success":true,"data":{"subscriptions":[{"subscription":{
            "id":4,"user_id":7,"plan_id":3,"status":"active","end_time":100
        }}]}}"#;
        let rows = subscriptions(account(Xingmang), &directory(Xingmang), body).unwrap();
        assert_eq!(rows[0].group_name, None);
    }
}
