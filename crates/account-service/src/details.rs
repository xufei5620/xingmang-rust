//! Offline customer usage logs. The two responses must belong to the same
//! request scope. Only the fields below can outlive the borrowed JSON.

use serde::Deserialize;
use serde::de::{self, MapAccess, Visitor};
use serde_json::value::RawValue;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use xingmang_account_core::{Failure, Realm};

#[path = "price.rs"]
mod price;
pub use price::{UsageBillingMode, UsageCondition, UsagePricing, UsageTier, UsageUnitPrices};

const MAX_BODY: usize = 512 * 1024;
const MAX_ROWS: usize = 100;
const MAX_SAFE: u64 = (1 << 53) - 1;
const MAX_AMOUNT: f64 = 1_000_000_000_000.0;

#[derive(Debug, Clone, PartialEq)]
pub struct UsagePage {
    pub page: u64,
    pub page_size: u64,
    pub total: u64,
    pub records: Vec<UsageRecord>,
    pub stats: UsageStats,
    pub discarded_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageStats {
    /// Native integer units exist only on the Xingmang site.
    pub quota: Option<u64>,
    pub cost_usd: Option<f64>,
    pub rpm: Option<f64>,
    pub tpm: Option<f64>,
    pub total_requests: Option<u64>,
    pub total_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageRecord {
    pub id: u64,
    pub created_at_unix: Option<i64>,
    pub kind: u8,
    pub status: UsageStatus,
    pub model: Option<String>,
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub quota: Option<u64>,
    /// The list shows spending only. For Legacy, the source of a fallback
    /// amount remains visible in details.costs.total vs details.costs.actual.
    pub cost_usd: Option<f64>,
    pub is_stream: Option<bool>,
    pub key_name: Option<String>,
    pub group: Option<String>,
    pub duration_ms: Option<f64>,
    pub request_id: Option<String>,
    pub upstream_request_id: Option<String>,
    pub failure_reason: Option<&'static str>,
    pub details: UsageDetails,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageStatus {
    Success,
    FailedCharged,
    FailedFree,
    FailedUnknown,
    TopUp,
    Management,
    System,
    Refund,
    Login,
    Unknown,
}

impl UsageStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Success => "成功",
            Self::FailedCharged => "失败，已扣费",
            Self::FailedFree => "失败，未扣费",
            Self::FailedUnknown => "失败，扣费情况未知",
            Self::TopUp => "充值",
            Self::Management => "管理",
            Self::System => "系统",
            Self::Refund => "退款",
            Self::Login => "登录",
            Self::Unknown => "未知",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageDetails {
    pub cache_tokens: Option<u64>,
    pub cache_creation_tokens: Option<u64>,
    pub cache_creation_tokens_5m: Option<u64>,
    pub cache_creation_tokens_1h: Option<u64>,
    pub first_response_time_ms: Option<f64>,
    pub reasoning_effort: Option<String>,
    pub group_ratio: Option<f64>,
    pub user_group_ratio: Option<f64>,
    pub upstream_model: Option<String>,
    pub stream_status: Option<UsageStreamStatus>,
    pub pricing: UsagePricing,
    pub billing_type: Option<UsageBillingType>,
    pub long_context_billing_applied: Option<bool>,
    pub service_tier: Option<String>,
    pub image_input_tokens: Option<u64>,
    pub image_output_tokens: Option<u64>,
    pub image_count: Option<u64>,
    pub image_size: Option<String>,
    pub costs: Option<UsageCosts>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageBillingType {
    Balance,
    Subscription,
}

/// Legacy reports USD components. Image tokens may already be included in
/// the main input/output counts. Never reconstruct the amount by addition.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageCosts {
    pub input: Option<f64>,
    pub output: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_creation: Option<f64>,
    pub image_input: Option<f64>,
    pub image_output: Option<f64>,
    pub total: Option<f64>,
    pub actual: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageStreamStatus {
    pub status: Option<&'static str>,
    pub end_reason: Option<&'static str>,
    pub error_count: Option<u64>,
    pub end_error: Option<&'static str>,
    pub errors: Vec<&'static str>,
}

// The backend also returns arbitrary nested administrator fields and request
// text. Index one object at a time without materializing those values. Reject
// duplicate keys, including differently escaped spellings of the same key.
#[derive(Default)]
struct Fields<'a>(BTreeMap<String, &'a RawValue>);

impl<'de> Deserialize<'de> for Fields<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Object;

        impl<'de> Visitor<'de> for Object {
            type Value = Fields<'de>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a bounded usage object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut fields = Fields::default();
                while let Some(name) = map.next_key::<String>()? {
                    if fields.0.len() >= 256
                        || name.len() > 256
                        || fields.0.insert(name, map.next_value()?).is_some()
                    {
                        return Err(de::Error::custom("invalid usage field"));
                    }
                }
                Ok(fields)
            }
        }

        deserializer.deserialize_map(Object)
    }
}

impl<'a> Fields<'a> {
    fn raw(&self, name: &str) -> Option<&'a str> {
        self.0.get(name).copied().map(RawValue::get)
    }

    fn get<T: Deserialize<'a>>(&self, name: &str) -> Option<T> {
        serde_json::from_str(self.raw(name)?).ok()
    }

    fn count(&self, name: &str) -> Option<u64> {
        self.get::<u64>(name).filter(|n| *n <= MAX_SAFE)
    }

    fn flexible_count(&self, name: &str) -> Option<u64> {
        self.count(name).or_else(|| {
            let text = self.get::<String>(name)?;
            text.trim().parse::<u64>().ok().filter(|n| *n <= MAX_SAFE)
        })
    }

    fn amount(&self, name: &str) -> Option<f64> {
        amount(self.raw(name)?)
    }

    fn flexible_amount(&self, name: &str) -> Option<f64> {
        self.amount(name)
            .or_else(|| amount(self.get::<String>(name)?.trim()))
    }

    fn label(&self, name: &str, max: usize) -> Option<String> {
        label(&self.get::<String>(name)?, max)
    }

    fn request_id(&self, name: &str, max: usize) -> Option<String> {
        // A copied ID must be exact. Never truncate, rewrite or expose a URL.
        let id = self.get::<String>(name)?;
        let id = id.trim();
        (!id.is_empty()
            && id.len() <= max
            && !sensitive(id)
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
        .then(|| id.to_owned())
    }
}

fn amount(raw: &str) -> Option<f64> {
    if raw.len() > 64 || !raw.as_bytes().first()?.is_ascii_digit() {
        return None;
    }
    let value = raw.parse::<f64>().ok()?;
    // An exponent below the representable range must not become free usage.
    if value == 0.0
        && raw
            .split(['e', 'E'])
            .next()?
            .bytes()
            .any(|b| matches!(b, b'1'..=b'9'))
    {
        return None;
    }
    bounded(value)
}

fn bounded(value: f64) -> Option<f64> {
    (0.0..=MAX_AMOUNT).contains(&value).then_some(value)
}

fn sensitive(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    [
        "sk-",
        "sk_",
        "bearer",
        "authorization",
        "api_key",
        "apikey",
        "api-key",
        "access_token",
        "refresh_token",
        "password",
        "cookie",
        "github_pat_",
        "ghp_",
        "eyj",
        "www.",
        "//",
        "..",
    ]
    .iter()
    .any(|pattern| lower.contains(pattern))
}

pub(crate) fn label(value: &str, max: usize) -> Option<String> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > max * 4
        || value.chars().count() > max
        || sensitive(value)
        || value.starts_with('/')
        || !value.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '\u{3400}'..='\u{9fff}' | '\u{20000}'..='\u{2fa1f}')
                || " ·_-+/.()（）【】%×".contains(c)
        })
    {
        return None;
    }
    // Model revisions use decimal points. Domain names and IPs are not labels.
    for part in value.split([' ', '/', '(', ')', '（', '）']) {
        if part.split('.').count() == 4 && part.split('.').all(|s| s.parse::<u8>().is_ok()) {
            return None;
        }
        if part
            .split('.')
            .skip(1)
            .any(|s| s.bytes().take_while(u8::is_ascii_alphabetic).count() >= 2)
        {
            return None;
        }
        if part
            .split(['.', '_', '-'])
            .any(|s| s.is_ascii() && s.len() > 40)
        {
            return None;
        }
    }
    Some(value.to_owned())
}

fn masked_name(name: Option<String>) -> Option<String> {
    let name = name?;
    let mut chars = name.chars();
    if chars.clone().count() < 5 {
        return Some("•••".into());
    }
    Some(format!("{}•••{}", chars.next()?, chars.next_back()?))
}

// Free-form upstream messages can contain prompts, URLs and secrets. Emit
// only stable classifications, even for errors nested inside stream_status.
fn reason(text: &str) -> &'static str {
    let lower = text.to_ascii_lowercase();
    let has = |patterns: &[&str]| patterns.iter().any(|s| lower.contains(s));
    if has(&["timeout", "timed out", "deadline exceeded", "超时"]) {
        "响应超时"
    } else if has(&[
        "rate limit",
        "rate_limit",
        "too many requests",
        "限流",
        "请求过于频繁",
    ]) {
        "请求过于频繁"
    } else if has(&["insufficient", "quota", "余额不足", "额度不足"]) {
        "余额或额度不足"
    } else if has(&["context_length", "context length", "上下文过长"]) {
        "上下文过长"
    } else if has(&["cancel", "取消"]) {
        "请求取消"
    } else if has(&[
        "disconnect",
        "connection reset",
        "unexpected eof",
        "连接中断",
    ]) {
        "连接中断"
    } else if has(&["overload", "unavailable", "服务不可用", "服务繁忙"]) {
        "服务暂不可用"
    } else {
        "未提供可显示的错误原因"
    }
}

fn stream_status(stream: Fields<'_>) -> UsageStreamStatus {
    let status = stream.get::<String>("status").map(|s| match s.as_str() {
        "success" | "normal" | "completed" | "ok" => "正常",
        "error" | "failed" | "abnormal" | "interrupted" => "异常",
        _ => "未知",
    });
    let end_reason = stream
        .get::<String>("end_reason")
        .map(|s| match s.as_str() {
            "stop" | "done" | "completed" | "end_turn" => "正常结束",
            "length" | "max_tokens" => "达到长度上限",
            "content_filter" => "内容受限",
            "error" => "异常结束",
            _ => reason(&s),
        });
    let errors = stream
        .get::<Vec<&RawValue>>("errors")
        .unwrap_or_default()
        .iter()
        .filter_map(|value| serde_json::from_str::<String>(value.get()).ok())
        .filter(|s| !s.trim().is_empty())
        .take(8)
        .map(|text| reason(&text))
        .collect();
    UsageStreamStatus {
        status,
        end_reason,
        error_count: stream.flexible_count("error_count"),
        end_error: stream
            .get::<String>("end_error")
            .filter(|s| !s.trim().is_empty())
            .map(|s| reason(&s)),
        errors,
    }
}

fn stats_data(realm: Realm, data: Fields<'_>, unit: Option<u64>) -> Result<UsageStats, Failure> {
    let (quota, cost_usd, rpm, tpm) = match realm {
        Realm::Xingmang => {
            let quota = data.flexible_count("quota").ok_or(Failure::Unknown)?;
            (
                Some(quota),
                converted(quota, unit),
                data.flexible_amount("rpm"),
                data.flexible_amount("tpm"),
            )
        }
        Realm::Legacy => (
            None,
            Some(data.amount("total_actual_cost").ok_or(Failure::Unknown)?),
            data.amount("rpm"),
            data.amount("tpm"),
        ),
    };
    Ok(UsageStats {
        quota,
        cost_usd,
        rpm,
        tpm,
        total_requests: data.count("total_requests"),
        total_tokens: data.count("total_tokens"),
    })
}

fn converted(quota: u64, unit: Option<u64>) -> Option<f64> {
    let unit = unit.filter(|n| (1..=MAX_SAFE).contains(n))?;
    bounded(quota as f64 / unit as f64)
}

fn xingmang_details(row: &Fields<'_>) -> UsageDetails {
    let Some(raw) = row.raw("other").filter(|s| s.len() <= 256 * 1024) else {
        return UsageDetails::default();
    };
    let decoded;
    let json = if raw.starts_with('"') {
        let Ok(text) = serde_json::from_str::<String>(raw) else {
            return UsageDetails::default();
        };
        decoded = text;
        decoded.as_str()
    } else {
        raw
    };
    let Ok(other) = serde_json::from_str::<Fields<'_>>(json) else {
        return UsageDetails::default();
    };
    UsageDetails {
        cache_tokens: other.flexible_count("cache_tokens"),
        cache_creation_tokens: other.flexible_count("cache_creation_tokens"),
        cache_creation_tokens_5m: other.flexible_count("cache_creation_tokens_5m"),
        cache_creation_tokens_1h: other.flexible_count("cache_creation_tokens_1h"),
        first_response_time_ms: other.amount("frt"),
        reasoning_effort: other.label("reasoning_effort", 32),
        group_ratio: other.amount("group_ratio"),
        user_group_ratio: other.amount("user_group_ratio"),
        upstream_model: other.label("upstream_model_name", 128),
        stream_status: other.get("stream_status").map(stream_status),
        pricing: price::pricing(&other),
        ..UsageDetails::default()
    }
}

fn xingmang_record(id: u64, row: Fields<'_>, unit: Option<u64>) -> UsageRecord {
    let quota = row.count("quota");
    let kind = row.get::<u8>("type").unwrap_or(0);
    let status = match (kind, quota) {
        (1, _) => UsageStatus::TopUp,
        (2, _) => UsageStatus::Success,
        (3, _) => UsageStatus::Management,
        (4, _) => UsageStatus::System,
        (5, Some(0)) => UsageStatus::FailedFree,
        (5, Some(_)) => UsageStatus::FailedCharged,
        (5, None) => UsageStatus::FailedUnknown,
        (6, _) => UsageStatus::Refund,
        (7, _) => UsageStatus::Login,
        _ => UsageStatus::Unknown,
    };
    let cost_usd = match status {
        UsageStatus::Success | UsageStatus::FailedCharged => quota.and_then(|q| converted(q, unit)),
        _ => None,
    };
    let created_at_unix = row
        .get::<i64>("created_at")
        .filter(|n| *n >= 0 && OffsetDateTime::from_unix_timestamp(*n).is_ok());
    let failure_reason = if kind == 5 {
        row.get::<String>("content")
            .filter(|s| !s.trim().is_empty())
            .map(|s| reason(&s))
    } else {
        None
    };
    UsageRecord {
        id,
        created_at_unix,
        kind,
        status,
        model: row.label("model_name", 128),
        prompt_tokens: row.count("prompt_tokens"),
        completion_tokens: row.count("completion_tokens"),
        quota,
        cost_usd,
        is_stream: row.get("is_stream"),
        key_name: masked_name(row.label("token_name", 128)),
        group: row.label("group", 128),
        duration_ms: row
            .flexible_amount("use_time")
            .and_then(|s| bounded(s * 1000.0)),
        request_id: row.request_id("request_id", 128),
        upstream_request_id: row.request_id("upstream_request_id", 256),
        failure_reason,
        details: xingmang_details(&row),
    }
}

fn legacy_record(id: u64, row: Fields<'_>) -> UsageRecord {
    let costs = UsageCosts {
        input: row.amount("input_cost"),
        output: row.amount("output_cost"),
        cache_read: row.amount("cache_read_cost"),
        cache_creation: row.amount("cache_creation_cost"),
        image_input: row.amount("image_input_cost"),
        image_output: row.amount("image_output_cost"),
        total: row.amount("total_cost"),
        actual: row.amount("actual_cost"),
    };
    let created_at_unix = row
        .get::<String>("created_at")
        .filter(|s| s.len() <= 64)
        .and_then(|s| OffsetDateTime::parse(&s, &Rfc3339).ok())
        .map(|stamp| stamp.unix_timestamp())
        .filter(|n| *n >= 0);
    let name = |field| row.get::<Fields<'_>>(field)?.label("name", 256);
    UsageRecord {
        id,
        created_at_unix,
        kind: 2,
        status: UsageStatus::Success,
        model: row.label("model", 256),
        prompt_tokens: row.count("input_tokens"),
        completion_tokens: row.count("output_tokens"),
        quota: None,
        cost_usd: costs.actual.or(costs.total),
        is_stream: row.get("stream"),
        key_name: masked_name(name("api_key")),
        group: name("group"),
        duration_ms: row.amount("duration_ms"),
        request_id: row.request_id("request_id", 512),
        upstream_request_id: None,
        failure_reason: None,
        details: UsageDetails {
            cache_tokens: row.count("cache_read_tokens"),
            cache_creation_tokens: row.count("cache_creation_tokens"),
            cache_creation_tokens_5m: row.count("cache_creation_5m_tokens"),
            cache_creation_tokens_1h: row.count("cache_creation_1h_tokens"),
            first_response_time_ms: row.amount("first_token_ms"),
            reasoning_effort: row.label("reasoning_effort", 32),
            group_ratio: row.amount("rate_multiplier"),
            billing_type: match row.get::<u8>("billing_type") {
                Some(0) => Some(UsageBillingType::Balance),
                Some(1) => Some(UsageBillingType::Subscription),
                _ => None,
            },
            pricing: UsagePricing {
                mode: UsageBillingMode::parse(row.get::<String>("billing_mode").as_deref()),
                ..UsagePricing::default()
            },
            long_context_billing_applied: row.get("long_context_billing_applied"),
            service_tier: row.label("service_tier", 64),
            image_input_tokens: row.count("image_input_tokens"),
            image_output_tokens: row.count("image_output_tokens"),
            image_count: row.count("image_count"),
            image_size: row.label("image_size", 64),
            costs: Some(costs),
            ..UsageDetails::default()
        },
    }
}

fn envelope(realm: Realm, body: &[u8]) -> Result<Fields<'_>, Failure> {
    if body.len() > MAX_BODY {
        return Err(Failure::Unknown);
    }
    let root: Fields<'_> = serde_json::from_slice(body).map_err(|_| Failure::Unknown)?;
    let success = match realm {
        Realm::Xingmang => root.get::<bool>("success") == Some(true) && root.raw("code").is_none(),
        Realm::Legacy => root.get::<u64>("code") == Some(0) && root.raw("success").is_none(),
    };
    if !success {
        return Err(Failure::Unknown);
    }
    root.get("data").ok_or(Failure::Unknown)
}

pub(crate) fn details(
    realm: Realm,
    rows: &[u8],
    stats: &[u8],
    quota_per_unit: Option<u64>,
) -> Result<UsagePage, Failure> {
    let stats = stats_data(realm, envelope(realm, stats)?, quota_per_unit)?;
    let data = envelope(realm, rows)?;
    let items: Vec<&RawValue> = data.get("items").ok_or(Failure::Unknown)?;
    if items.len() > MAX_ROWS {
        return Err(Failure::Unknown);
    }
    let mut records = Vec::with_capacity(items.len());
    let mut ids = BTreeSet::new();
    for item in &items {
        let Ok(row) = serde_json::from_str::<Fields<'_>>(item.get()) else {
            continue;
        };
        let Some(id) = row.count("id").filter(|n| *n > 0 && ids.insert(*n)) else {
            continue;
        };
        records.push(match realm {
            Realm::Xingmang => xingmang_record(id, row, quota_per_unit),
            Realm::Legacy => legacy_record(id, row),
        });
    }
    if records.is_empty() && !items.is_empty() {
        return Err(Failure::Unknown);
    }
    let default_size = if realm == Realm::Xingmang { 10 } else { 20 };
    let page_size = data
        .count("page_size")
        .filter(|n| (1..=100).contains(n))
        .unwrap_or(default_size)
        .max(records.len() as u64);
    let page = data
        .count("page")
        .filter(|n| (1..=MAX_SAFE / page_size).contains(n))
        .unwrap_or(1);
    let minimum_total = if records.is_empty() {
        0
    } else {
        (page - 1) * page_size + records.len() as u64
    };
    Ok(UsagePage {
        page,
        page_size,
        total: data
            .count("total")
            .unwrap_or(minimum_total)
            .max(minimum_total),
        discarded_count: items.len() - records.len(),
        records,
        stats,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Realm::{Legacy, Xingmang};
    use serde_json::{Value, json};

    fn reply(realm: Realm, data: Value) -> Vec<u8> {
        let envelope = match realm {
            Xingmang => json!({"success": true, "data": data}),
            Legacy => json!({"code": 0, "data": data}),
        };
        serde_json::to_vec(&envelope).unwrap()
    }

    fn read(realm: Realm, rows: Value, stats: Value) -> UsagePage {
        details(
            realm,
            &reply(realm, rows),
            &reply(realm, stats),
            Some(500_000),
        )
        .unwrap()
    }

    #[test]
    fn parses_xingmang_rows_without_turning_refunds_or_missing_prices_into_charges() {
        let rows = json!({"page": 2, "page_size": 10, "total": 23, "items": [
            {"id": 8, "created_at": 1754784000, "model_name": "gpt-5.6-sol",
             "type": 2, "quota": 1, "prompt_tokens": 800, "completion_tokens": 40,
             "group": "GPT-中转/订阅", "token_name": "desktop-codex", "use_time": "1.25",
             "is_stream": true, "request_id": "req_42", "upstream_request_id": "trace-42",
             "other": json!({"frt": 220, "cache_tokens": "430", "model_price": 0,
                 "model_ratio": 1.5, "completion_ratio": 5, "group_ratio": 0.25}).to_string()},
            {"id": 7, "type": 5, "quota": 8, "content": "upstream timeout"},
            {"id": 6, "type": 5, "quota": 0},
            {"id": 5, "type": 5},
            {"id": 4, "type": 6, "quota": 2500},
            {"id": 3, "type": 2, "quota": 0},
            {"id": 2, "type": 2, "quota": -1},
            {"id": 1, "type": 2, "other": "invalid"}
        ]});
        let stats = json!({"quota": "83500", "rpm": 0, "tpm": "40"});
        let page = read(Xingmang, rows.clone(), stats.clone());
        assert_eq!((page.page, page.page_size, page.total), (2, 10, 23));
        assert_eq!(page.stats.cost_usd, Some(0.167));
        assert_eq!(page.stats.rpm, Some(0.0));
        assert_eq!(page.stats.tpm, Some(40.0));
        let records = &page.records;
        let row = &records[0];
        assert_eq!(row.created_at_unix, Some(1_754_784_000));
        assert_eq!(row.model.as_deref(), Some("gpt-5.6-sol"));
        assert_eq!(row.group.as_deref(), Some("GPT-中转/订阅"));
        assert_eq!(row.key_name.as_deref(), Some("d•••x"));
        assert_eq!(row.request_id.as_deref(), Some("req_42"));
        assert_eq!(row.upstream_request_id.as_deref(), Some("trace-42"));
        assert_eq!(row.duration_ms, Some(1250.0));
        assert_eq!(row.details.cache_tokens, Some(430));
        assert_eq!(row.details.first_response_time_ms, Some(220.0));
        assert_eq!(row.details.pricing.unit_prices.unwrap().output, Some(15.0));
        assert_eq!(row.cost_usd, Some(0.000002));
        assert_eq!(records[1].status, UsageStatus::FailedCharged);
        assert_eq!(records[1].cost_usd, Some(0.000016));
        assert_eq!(records[1].failure_reason, Some("响应超时"));
        assert_eq!(records[2].status, UsageStatus::FailedFree);
        assert_eq!(records[3].status, UsageStatus::FailedUnknown);
        assert_eq!(records[4].status, UsageStatus::Refund);
        assert!(records[2..=4].iter().all(|r| r.cost_usd.is_none()));
        assert_eq!(records[5].cost_usd, Some(0.0));
        assert!(records[6..].iter().all(|r| r.cost_usd.is_none()));
        for unit in [None, Some(0), Some(u64::MAX)] {
            let page = details(
                Xingmang,
                &reply(Xingmang, rows.clone()),
                &reply(Xingmang, stats.clone()),
                unit,
            )
            .unwrap();
            assert_eq!(page.stats.cost_usd, None);
            assert_eq!(page.records[1].status, UsageStatus::FailedCharged);
            assert_eq!(page.records[1].cost_usd, None);
        }
    }

    #[test]
    fn legacy_preserves_components_without_double_counting_or_inventing_unit_prices() {
        let page = read(
            Legacy,
            json!({"items": [
                {"id": 42, "created_at": "2025-08-10T08:00:00+08:00", "model": "claude-opus",
                 "input_tokens": 1400, "output_tokens": 2000, "image_input_tokens": 1000, "image_output_tokens": 1800,
                 "input_cost": 0.014, "output_cost": 0.04, "image_input_cost": 0.01, "image_output_cost": 0.036,
                 "total_cost": 0.1, "actual_cost": 0.05, "billing_mode": "image", "billing_type": 1,
                 "image_count": 2, "image_size": "1024x1536", "duration_ms": 16321, "first_token_ms": 0,
                 "api_key": {"name": "desktop-claude", "key": "private-value"}, "group": {"name": "Claude-MAX(不限客户端)"},
                 "request_id": "request-42", "stream": true, "rate_multiplier": 0.5,
                 "account": {"name": "private-account"}, "upstream_request_id": "private-upstream",
                 "upstream_model": "private-model", "billing_tier": "private-tier", "model_ratio": 999},
                {"id": 41, "total_cost": 0.25, "actual_cost": 0, "image_input_tokens": 1},
                {"id": 40, "total_cost": 0.125},
                {"id": 39, "actual_cost": "0", "total_cost": -1, "input_cost": true, "billing_type": "0"}
            ]}),
            json!({"total_actual_cost": 0, "total_cost": 999, "total_tokens": 3400}),
        );
        assert_eq!(page.stats.cost_usd, Some(0.0));
        assert_eq!(page.stats.rpm, None);
        assert_eq!(page.stats.total_tokens, Some(3400));
        let row = &page.records[0];
        assert_eq!(row.created_at_unix, Some(1_754_784_000));
        assert_eq!(row.prompt_tokens, Some(1400));
        assert_eq!(row.details.image_input_tokens, Some(1000));
        assert_eq!(row.details.first_response_time_ms, Some(0.0));
        assert_eq!(row.duration_ms, Some(16321.0));
        assert_eq!(
            row.details.billing_type,
            Some(UsageBillingType::Subscription)
        );
        assert_eq!(row.details.pricing.mode, UsageBillingMode::Image);
        assert_eq!(row.details.pricing.unit_prices, None);
        let costs = row.details.costs.as_ref().unwrap();
        assert_eq!((costs.input, costs.image_input), (Some(0.014), Some(0.01)));
        assert_eq!((costs.total, costs.actual), (Some(0.1), Some(0.05)));
        assert_eq!(row.cost_usd, Some(0.05));
        assert_eq!(page.records[1].cost_usd, Some(0.0));
        assert_eq!(
            page.records[1].details.costs.as_ref().unwrap().image_input,
            None
        );
        assert_eq!(page.records[2].cost_usd, Some(0.125));
        assert_eq!(page.records[2].details.costs.as_ref().unwrap().actual, None);
        assert_eq!(page.records[3].cost_usd, None);
        assert_eq!(page.records[3].details.billing_type, None);
        assert!(!format!("{page:?}").contains("private-"));
    }

    #[test]
    fn does_not_export_free_form_text_urls_keys_or_internal_metadata() {
        let page = read(
            Xingmang,
            json!({"items": [{
                "id": 1, "type": 5, "content": "timeout while sending PRIVATE prompt",
                "request_id": "sk-PRIVATE", "upstream_request_id": "https://PRIVATE.test/",
                "token_name": "Bearer PRIVATE", "model_name": "www.PRIVATE.test",
                "group": "PRIVATE\u{202e}grp", "other": {
                    "admin_info": {"key": "PRIVATE"}, "upstream_model_name": "sk-PRIVATE",
                    "stream_status": {"status": "error", "end_reason": "timeout PRIVATE",
                        "end_error": "Bearer PRIVATE", "error_count": 12, "errors": vec!["PRIVATE"; 12]}
                }
            }]}),
            json!({"quota": 0}),
        );
        let row = &page.records[0];
        assert!(row.request_id.is_none() && row.upstream_request_id.is_none());
        let stream = row.details.stream_status.as_ref().unwrap();
        assert_eq!(stream.status, Some("异常"));
        assert_eq!(stream.end_reason, Some("响应超时"));
        assert_eq!(stream.error_count, Some(12));
        assert_eq!(stream.errors.len(), 8);
        assert!(!format!("{page:?}").contains("PRIVATE"));
    }

    #[test]
    fn refuses_invalid_envelopes_all_bad_pages_and_unavailable_totals() {
        let rows = reply(Legacy, json!({"items": []}));
        let stats = reply(Legacy, json!({"total_actual_cost": 0}));
        for invalid in [
            br#"{"code":1,"data":{"items":[]}}"#.as_slice(),
            br#"{"code":1,"code":0,"data":{"items":[]}}"#,
            br#"{"code":0,"success":true,"data":{"items":[]}}"#,
            br#"{"code":0,"data":{"items":{}}}"#,
            br#"{"code":0,"data":{"items":[null,{"id":0}]}}"#,
            br#"{"code":0,"data":{"items":[{"id":1,"actual_cost":1,"actual_cost":0}]}}"#,
        ] {
            assert!(details(Legacy, invalid, &stats, None).is_err());
        }
        for invalid in [
            br#"{"code":0,"data":{"total_cost":0}}"#.as_slice(),
            br#"{"code":0,"data":{"total_actual_cost":1e-500}}"#,
            br#"{"code":0,"data":{"total_actual_cost":1e90}}"#,
            br#"{"code":0,"data":{"total_actual_cost":"0"}}"#,
            br#"{"success":true,"data":{"quota":0}}"#,
        ] {
            assert!(details(Legacy, &rows, invalid, None).is_err());
        }
        assert!(details(Legacy, &vec![b' '; MAX_BODY + 1], &stats, None).is_err());
        let huge = reply(
            Legacy,
            json!({"items": vec![json!({"id": 1}); MAX_ROWS + 1]}),
        );
        assert!(details(Legacy, &huge, &stats, None).is_err());
        assert!(details(Xingmang, &rows, &stats, None).is_err());
        assert!(
            details(
                Xingmang,
                &reply(Xingmang, json!({"items": []})),
                &reply(Xingmang, json!({})),
                Some(1)
            )
            .is_err()
        );
    }

    #[test]
    fn isolated_bad_rows_do_not_hide_valid_usage_or_fabricate_zero_values() {
        let page = read(
            Xingmang,
            json!({"items": [null, {"id": -1}, {"id": 9,
            "quota": 0, "created_at": 999999999999999_u64}, {"id": 9}]}),
            json!({"quota": 0}),
        );
        assert_eq!((page.page, page.page_size, page.total), (1, 10, 1));
        assert_eq!(page.discarded_count, 3);
        assert_eq!(page.records[0].created_at_unix, None);
        assert_eq!(page.records[0].status, UsageStatus::Unknown);
        assert_eq!(page.records[0].prompt_tokens, None);
    }
}
