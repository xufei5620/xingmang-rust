//! Decode the account overview without retaining the upstream documents.
//! The plan catalogue supplies names only. Its purchase prices can be in a
//! different currency from the allowance and must never enter a projection.

use crate::Failure;
use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::HashMap;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use xingmang_account_core::Realm;
use xingmang_billing_core::projection::{
    BillingPreference, Period, QuotaPeriod, Subscription, SubscriptionQuota,
};

const MAX_BYTES: usize = 512 * 1024;
const MAX_PLANS: usize = 100;
const MAX_SUBSCRIPTIONS: usize = 200;

pub(crate) struct Subscriptions {
    pub(crate) preference: Option<BillingPreference>,
    entries: Vec<Entry>,
}

struct Entry {
    active: bool,
    group_name: Option<String>,
    plan_name: Option<String>,
    started_at_ms: Option<i64>,
    ends_at_ms: Option<i64>,
    quota: Quota,
}

enum Quota {
    Xingmang {
        total: Option<i64>,
        used: Option<i64>,
        reset: Option<i64>,
    },
    Legacy([QuotaPeriod; 3]),
}

impl Subscriptions {
    pub(crate) fn projections(&self) -> Vec<Subscription<'_>> {
        self.entries
            .iter()
            .map(|entry| Subscription {
                active: entry.active,
                group_name: entry.group_name.as_deref(),
                plan_name: entry.plan_name.as_deref(),
                started_at_ms: entry.started_at_ms,
                ends_at_ms: entry.ends_at_ms,
                quota: match &entry.quota {
                    Quota::Xingmang { total, used, reset } => SubscriptionQuota::Xingmang {
                        total_micro_usd: *total,
                        used_micro_usd: *used,
                        next_reset_at_ms: *reset,
                    },
                    Quota::Legacy(periods) => SubscriptionQuota::Historical(periods),
                },
            })
            .collect()
    }
}

#[derive(Deserialize)]
struct Envelope<'a> {
    success: Option<bool>,
    code: Option<i64>,
    #[serde(borrow)]
    data: &'a RawValue,
}

fn payload(realm: Realm, bytes: &[u8]) -> Option<&RawValue> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let envelope: Envelope<'_> = serde_json::from_slice(bytes).ok()?;
    match (realm, envelope.success, envelope.code) {
        (Realm::Xingmang, Some(true), None) | (Realm::Legacy, None, Some(0)) => Some(envelope.data),
        _ => None,
    }
}

type Object<'a> = HashMap<String, &'a RawValue>;

fn object(raw: &RawValue) -> Option<Object<'_>> {
    serde_json::from_str(raw.get()).ok()
}

fn array(raw: &RawValue) -> Option<Vec<&RawValue>> {
    serde_json::from_str(raw.get()).ok()
}

fn text(row: &Object<'_>, field: &str) -> Option<String> {
    serde_json::from_str(row.get(field)?.get()).ok()
}

fn label(row: &Object<'_>, field: &str, max: usize) -> Option<String> {
    let value = text(row, field)?;
    let value = value.trim();
    if value.is_empty()
        || value.encode_utf16().count() > max
        || value.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    Some(value.to_owned())
}

// Keep the JSON decimal literal intact. Rounding down limits and rounding up
// reported usage avoids crediting spendable fractions of a microdollar.
struct Decimal {
    coefficient: u128,
    exponent: i32,
}

enum Round {
    Exact,
    Down,
    Up,
}

impl Decimal {
    fn parse(raw: &RawValue, strings: bool) -> Option<Self> {
        let literal = raw.get();
        if literal.len() > 128 {
            return None;
        }
        let decoded;
        let value = if strings && literal.starts_with('"') {
            decoded = serde_json::from_str::<String>(literal).ok()?;
            decoded.trim()
        } else {
            literal
        };
        let (base, power) = match value.split_once(['e', 'E']) {
            Some((base, exponent)) => (base, exponent.parse::<i32>().ok()?),
            None => (value, 0),
        };
        let base = base.strip_prefix('+').unwrap_or(base);
        let (whole, fraction) = base.split_once('.').unwrap_or((base, ""));
        if whole.is_empty() && fraction.is_empty() {
            return None;
        }
        let coefficient = whole
            .bytes()
            .chain(fraction.bytes())
            .try_fold(0u128, |n, b| {
                if !b.is_ascii_digit() {
                    return None;
                }
                n.checked_mul(10)?.checked_add(u128::from(b - b'0'))
            })?;
        Some(Self {
            coefficient,
            exponent: power.checked_sub(i32::try_from(fraction.len()).ok()?)?,
        })
    }

    fn scaled(&self, places: i32, divisor: u64, round: Round) -> Option<i64> {
        if divisor == 0 {
            return None;
        }
        if self.coefficient == 0 {
            return Some(0);
        }
        let shift = self.exponent.checked_add(places)?;
        let factor = 10u128.checked_pow(shift.unsigned_abs());
        let divisor = u128::from(divisor);
        let (n, d) = if shift >= 0 {
            (self.coefficient.checked_mul(factor?)?, divisor)
        } else {
            let Some(d) = factor.and_then(|v| v.checked_mul(divisor)) else {
                // The denominator exceeds every possible positive coefficient.
                return match round {
                    Round::Exact => None,
                    Round::Down => Some(0),
                    Round::Up => Some(1),
                };
            };
            (self.coefficient, d)
        };
        let value = match round {
            Round::Exact if !n.is_multiple_of(d) => return None,
            Round::Up => n.div_ceil(d),
            _ => n / d,
        };
        i64::try_from(value).ok()
    }
}

fn id(row: &Object<'_>, key: &str, realm: Realm) -> Option<i64> {
    let value =
        Decimal::parse(row.get(key)?, realm == Realm::Xingmang)?.scaled(0, 1, Round::Exact)?;
    (1..=9_007_199_254_740_991)
        .contains(&value)
        .then_some(value)
}

fn seconds(row: &Object<'_>, field: &str) -> Option<i64> {
    let ms = Decimal::parse(row.get(field)?, true)?.scaled(3, 1, Round::Down)?;
    (1..=8_640_000_000_000_000).contains(&ms).then_some(ms)
}

fn timestamp(row: &Object<'_>, field: &str) -> Option<i64> {
    let value = text(row, field)?;
    if value.len() > 64 {
        return None;
    }
    let date = OffsetDateTime::parse(&value, &Rfc3339).ok()?;
    i64::try_from(date.unix_timestamp_nanos().div_euclid(1_000_000)).ok()
}

fn plan_name(realm: Realm, raw: &RawValue) -> Option<(i64, String)> {
    let row = object(raw)?;
    match realm {
        Realm::Xingmang => {
            let plan = object(row.get("plan")?)?;
            if !matches!(
                text(&plan, "duration_unit").as_deref(),
                Some("year" | "month" | "day" | "hour" | "custom")
            ) || !matches!(
                text(&plan, "quota_reset_period").as_deref(),
                None | Some("never" | "daily" | "weekly" | "monthly" | "custom")
            ) {
                return None;
            }
            Some((id(&plan, "id", realm)?, label(&plan, "title", 128)?))
        }
        Realm::Legacy => Some((id(&row, "id", realm)?, label(&row, "name", 256)?)),
    }
}

fn amounts(row: &Object<'_>, unit: Option<u64>) -> Option<(i64, i64)> {
    let unit = unit.filter(|v| *v > 0)?;
    let total = Decimal::parse(row.get("amount_total")?, true)?;
    let limit = total.scaled(6, unit, Round::Down)?;
    if limit == 0 && total.coefficient > 0 {
        // A positive sub-micro limit cannot be encoded as the unlimited marker.
        return None;
    }
    let used = match row.get("amount_used") {
        None => 0,
        Some(value) if value.get() == "null" => 0,
        Some(value) => Decimal::parse(value, true)?.scaled(6, unit, Round::Up)?,
    };
    Some((limit, used))
}

fn xingmang(raw: &RawValue, plans: &HashMap<i64, String>, unit: Option<u64>) -> Option<Entry> {
    let wrapper = object(raw)?;
    let row = object(wrapper.get("subscription")?)?;
    id(&row, "id", Realm::Xingmang)?;
    let plan_id = id(&row, "plan_id", Realm::Xingmang)?;
    let (total, used) = amounts(&row, unit).unzip();
    Some(Entry {
        active: text(&row, "status").as_deref() == Some("active"),
        group_name: None,
        plan_name: plans.get(&plan_id).cloned(),
        started_at_ms: seconds(&row, "start_time"),
        ends_at_ms: seconds(&row, "end_time"),
        quota: Quota::Xingmang {
            total,
            used,
            reset: seconds(&row, "next_reset_time"),
        },
    })
}

fn legacy(raw: &RawValue, plans: &HashMap<i64, String>) -> Option<Entry> {
    let row = object(raw)?;
    let group = row.get("group").and_then(|g| object(g)).unwrap_or_default();
    let periods = [
        (Period::Daily, "daily"),
        (Period::Weekly, "weekly"),
        (Period::Monthly, "monthly"),
    ]
    .map(|(period, prefix)| QuotaPeriod {
        period,
        // Explicit null and numeric zero mean no cap on this window.
        limit_micro_usd: group
            .get(&format!("{prefix}_limit_usd"))
            .and_then(|raw| Decimal::parse(raw, false))
            .filter(|value| value.coefficient > 0)
            .and_then(|value| value.scaled(6, 1, Round::Down)),
        used_micro_usd: row
            .get(&format!("{prefix}_usage_usd"))
            .and_then(|raw| Decimal::parse(raw, false))
            .and_then(|value| value.scaled(6, 1, Round::Up)),
        window_started_at_ms: timestamp(&row, &format!("{prefix}_window_start")),
    });
    Some(Entry {
        active: text(&row, "status").as_deref() == Some("active"),
        group_name: label(&group, "name", 256),
        plan_name: id(&row, "group_id", Realm::Legacy).and_then(|v| plans.get(&v).cloned()),
        started_at_ms: timestamp(&row, "starts_at"),
        ends_at_ms: timestamp(&row, "expires_at"),
        quota: Quota::Legacy(periods),
    })
}

/// HTTP success is checked by the caller. Plan lookup is optional, while an
/// unreadable subscription response cannot prove absence of an active plan.
pub(crate) fn subscriptions(
    realm: Realm,
    body: &[u8],
    plans: Option<&[u8]>,
    quota_per_unit: Option<u64>,
) -> Result<Subscriptions, Failure> {
    let names = plans
        .and_then(|bytes| payload(realm, bytes))
        .and_then(array)
        .unwrap_or_default()
        .into_iter()
        .take(MAX_PLANS)
        .filter_map(|raw| plan_name(realm, raw))
        .collect();
    let data = payload(realm, body).ok_or(Failure::Network)?;
    let (preference, rows) = match realm {
        Realm::Xingmang => {
            let owner = object(data).ok_or(Failure::Network)?;
            let preference = match text(&owner, "billing_preference").as_deref() {
                Some("subscription_only") => BillingPreference::SubscriptionOnly,
                Some("wallet_first") => BillingPreference::WalletFirst,
                Some("wallet_only") => BillingPreference::WalletOnly,
                _ => BillingPreference::SubscriptionFirst,
            };
            // all_subscriptions includes historical purchases. Only the active
            // collection participates in the overview and runway.
            let rows = match owner.get("subscriptions").copied() {
                None => Vec::new(),
                Some(value) if value.get() == "null" => Vec::new(),
                Some(value) => array(value).ok_or(Failure::Network)?,
            };
            (Some(preference), rows)
        }
        Realm::Legacy => (None, array(data).ok_or(Failure::Network)?),
    };
    let entries = rows
        .into_iter()
        .take(MAX_SUBSCRIPTIONS)
        .filter_map(|raw| match realm {
            Realm::Xingmang => xingmang(raw, &names, quota_per_unit),
            Realm::Legacy => legacy(raw, &names),
        })
        .collect();
    Ok(Subscriptions {
        preference,
        entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use xingmang_billing_core::projection::{
        SubscriptionState, resolve_usable_subscription, subscription_overview,
    };

    const XM: &[u8] = br#"{"success":true,"data":{
        "billing_preference":"wallet_only",
        "subscriptions":[
            {"subscription":{"id":0,"plan_id":3,"status":"active"}},
            {"subscription":{"id":"1","plan_id":3,"status":"active",
              "start_time":"10","end_time":"1000000","next_reset_time":999,
              "amount_total":"10000001","amount_used":1}}
        ],
        "all_subscriptions":[{"subscription":{"id":2,"plan_id":3,"status":"active",
          "end_time":2000000}}]
    }}"#;
    const PLANS: &[u8] = br#"{"success":true,"data":[
        {"plan":{"id":"3","title":" Standard ","duration_unit":"month",
          "price_amount":49,"currency":"CNY"}}
    ]}"#;

    #[test]
    fn xm_projects_active_collection_and_keeps_the_wallet_only_overview() {
        let data = subscriptions(Realm::Xingmang, XM, Some(PLANS), Some(3)).unwrap();
        let plans = data.projections();
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].started_at_ms, Some(10_000));
        assert_eq!(
            plans[0].quota,
            SubscriptionQuota::Xingmang {
                total_micro_usd: Some(3_333_333_666_666),
                used_micro_usd: Some(333_334),
                next_reset_at_ms: Some(999_000),
            }
        );
        let summary = subscription_overview(&plans, data.preference, 12_000).unwrap();
        assert_eq!(summary.name, Some("Standard"));
        assert_eq!(summary.ends_at_ms, 1_000_000_000);
        assert_eq!(
            resolve_usable_subscription(Some(&plans), data.preference, 12_000),
            SubscriptionState::Unavailable
        );
    }

    #[test]
    fn missing_unit_or_catalog_does_not_fabricate_amounts_or_hide_expiration() {
        for unit in [None, Some(0)] {
            let data = subscriptions(Realm::Xingmang, XM, Some(b"broken"), unit).unwrap();
            let plans = data.projections();
            let summary = subscription_overview(&plans, data.preference, 12_000).unwrap();
            assert_eq!(summary.name, None);
            assert_eq!(summary.used_micro_usd, None);
            assert_eq!(summary.total_micro_usd, None);
            assert_eq!(summary.ends_at_ms, 1_000_000_000);
        }
    }

    #[test]
    fn legacy_keeps_exact_usd_windows_and_resolves_explicit_offsets_only() {
        let body = br#"{"code":0,"data":[{"id":4,"group_id":7,"status":"active",
            "group":{"name":"Team","daily_limit_usd":0,"weekly_limit_usd":10.0000009,
                     "monthly_limit_usd":9007199254.740993},
            "daily_usage_usd":300,"weekly_usage_usd":3.0000001,"monthly_usage_usd":1e-7,
            "starts_at":"1970-01-01T08:00:01.456+08:00",
            "weekly_window_start":"1970-01-01T00:00:01Z",
            "expires_at":"1970-02-01T00:00:00Z"},
            {"status":"active","group_id":7,"expires_at":"2099-01-01T00:00:00"}]}"#;
        let catalog =
            br#"{"code":0,"data":[{"id":7,"name":"Fallback","price":180,"currency":"CNY"}]}"#;
        let data = subscriptions(Realm::Legacy, body, Some(catalog), Some(500_000)).unwrap();
        let plans = data.projections();
        assert_eq!(data.preference, None);
        assert_eq!(plans[0].started_at_ms, Some(1_456));
        assert_eq!(plans[1].ends_at_ms, None);
        assert_eq!(plans[1].plan_name, Some("Fallback"));
        let SubscriptionQuota::Historical(periods) = plans[0].quota else {
            panic!("expected legacy windows");
        };
        assert_eq!(periods[0].limit_micro_usd, None);
        assert_eq!(periods[1].window_started_at_ms, Some(1_000));
        assert_eq!(periods[2].limit_micro_usd, Some(9_007_199_254_740_993));
        assert_eq!(periods[2].used_micro_usd, Some(1));
        let summary = subscription_overview(&plans, data.preference, 12_000).unwrap();
        assert_eq!(summary.name, Some("Team"));
        assert_eq!(summary.total_micro_usd, Some(10_000_000));
        assert_eq!(summary.used_micro_usd, Some(3_000_001));
    }

    #[test]
    fn malformed_or_cross_realm_envelopes_never_count_as_empty() {
        for body in [
            br#"{"code":0,"data":[]}"#.as_slice(),
            br#"{"success":true,"code":0,"data":{}}"#,
            br#"{"success":false,"data":{}}"#,
            br#"{"success":true,"data":{"subscriptions":{}}}"#,
        ] {
            assert!(matches!(
                subscriptions(Realm::Xingmang, body, None, None),
                Err(Failure::Network)
            ));
        }
        assert!(subscriptions(Realm::Legacy, XM, None, None).is_err());
        assert!(subscriptions(Realm::Legacy, &vec![b' '; MAX_BYTES + 1], None, None).is_err());
    }

    #[test]
    fn caps_are_applied_before_invalid_rows_are_skipped() {
        let plans = format!(
            r#"{{"success":true,"data":[{}{{"plan":{{"id":3,"title":"Late","duration_unit":"day"}}}}]}}"#,
            "null,".repeat(MAX_PLANS)
        );
        let data = subscriptions(Realm::Xingmang, XM, Some(plans.as_bytes()), Some(1)).unwrap();
        assert_eq!(data.projections()[0].plan_name, None);
        let body = format!(
            r#"{{"code":0,"data":[{}{{"status":"active"}}]}}"#,
            "null,".repeat(MAX_SUBSCRIPTIONS)
        );
        let data = subscriptions(Realm::Legacy, body.as_bytes(), None, None).unwrap();
        assert!(data.projections().is_empty());
    }

    #[test]
    fn invalid_text_numbers_and_oversized_limits_stay_unknown() {
        let body = br#"{"code":0,"data":[{"group":{"name":"bad\nname",
            "daily_limit_usd":"12","weekly_limit_usd":1e100,"monthly_limit_usd":-1},
            "daily_usage_usd":-1,"weekly_usage_usd":true,"monthly_usage_usd":null}]}"#;
        let data = subscriptions(Realm::Legacy, body, None, None).unwrap();
        let plans = data.projections();
        assert!(plans[0].group_name.is_none());
        let SubscriptionQuota::Historical(periods) = plans[0].quota else {
            panic!("expected legacy windows");
        };
        assert!(
            periods
                .iter()
                .all(|p| p.limit_micro_usd.is_none() && p.used_micro_usd.is_none())
        );
    }
}
