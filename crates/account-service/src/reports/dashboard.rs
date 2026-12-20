//! A segment is read in full before it can enter a report. Missing responses
//! never generate empty bars or partial seven-day projections.
use super::{Failure, Reader, ReportKind, Spend, UsageQuery, UsageReport};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use std::thread;
use xingmang_billing_core::usage::{HourBucket, ModelUsage, UsagePart, UsagePlan, UsageTotals};

const MAX_ROWS: usize = 20_000;
const MAX_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Deserialize)]
struct PublicStatus {
    quota_per_unit: u64,
}

pub(super) fn unit(bytes: &[u8]) -> Option<u64> {
    let value = serde_json::from_str::<PublicStatus>(envelope(bytes, false).ok()?.get()).ok()?;
    (1..=MAX_INTEGER)
        .contains(&value.quota_per_unit)
        .then_some(value.quota_per_unit)
}

#[derive(Deserialize)]
struct Envelope<'a> {
    success: Option<bool>,
    code: Option<i64>,
    #[serde(borrow)]
    data: &'a RawValue,
}

fn envelope(bytes: &[u8], historical: bool) -> Result<&RawValue, Failure> {
    let reply: Envelope = serde_json::from_slice(bytes).map_err(|_| Failure::Network)?;
    match (historical, reply.success, reply.code) {
        (true, None, Some(0)) | (false, Some(true), None) => Ok(reply.data),
        _ => Err(Failure::Network),
    }
}

pub(super) fn all_time(bytes: &[u8]) -> Result<Spend, Failure> {
    #[derive(Deserialize)]
    struct Historical {
        total_actual_cost: f64,
        total_requests: u64,
        total_tokens: u64,
    }
    let data: Historical =
        serde_json::from_str(envelope(bytes, true)?.get()).map_err(|_| Failure::Network)?;
    if !data.total_actual_cost.is_finite()
        || !(0.0..=MAX_INTEGER as f64).contains(&data.total_actual_cost)
        || data.total_requests > MAX_INTEGER
        || data.total_tokens > MAX_INTEGER
    {
        return Err(Failure::Network);
    }
    Ok(Spend::AllTime {
        cost_usd: data.total_actual_cost,
        requests: data.total_requests,
        tokens: data.total_tokens,
    })
}

fn counter(value: &Value) -> Option<u64> {
    let v = value
        .as_u64()
        .or_else(|| value.as_str()?.trim().parse::<u64>().ok())?;
    (v <= MAX_INTEGER).then_some(v)
}

fn row(value: &Value, query: UsageQuery) -> Option<(i64, String, UsageTotals)> {
    let when = i64::try_from(counter(&value["created_at"])?).ok()?;
    if !(query.start_secs..=query.end_secs).contains(&when) {
        return None;
    }
    let name = value["model_name"].as_str().unwrap_or_default().trim();
    let model = crate::details::label(name, 128).unwrap_or_else(|| "未知模型".to_owned());
    let totals = UsageTotals {
        requests: counter(&value["count"])?,
        tokens: counter(&value["token_used"])?,
        quota: counter(&value["quota"])?,
    };
    Some((when, model, totals))
}

pub(super) fn segment(query: UsageQuery, bytes: &[u8]) -> Result<(UsagePart, usize), Failure> {
    let records: Vec<&RawValue> =
        serde_json::from_str(envelope(bytes, false)?.get()).map_err(|_| Failure::Network)?;
    let has_data = !records.is_empty();
    let mut part = UsagePart::new(query, UsageTotals::default());
    let mut skipped = records.len().saturating_sub(MAX_ROWS);
    for raw in records.into_iter().take(MAX_ROWS) {
        let value: Value = serde_json::from_str(raw.get()).map_err(|_| Failure::Network)?;
        let Some((time, model, totals)) = row(&value, query) else {
            skipped += 1;
            continue;
        };
        part.totals = part.totals.plus(totals).map_err(|_| Failure::Network)?;
        part.buckets.push(HourBucket {
            timestamp_secs: time,
            totals,
        });
        part.models.push(ModelUsage { model, totals });
    }
    if has_data && part.models.is_empty() {
        return Err(Failure::Network);
    }
    Ok((part, skipped))
}

pub(super) fn trend(
    reader: &Reader,
    plan: UsagePlan,
    unit: Option<u64>,
) -> Result<(UsageReport, usize), Failure> {
    let mut parts = Vec::with_capacity(plan.queries().len());
    let mut skipped = 0;
    // Cap the number of outstanding HTTPS calls and preserve range order.
    // Spawn failures are ordinary errors. Scope joins all children on exit.
    for group in plan.queries().chunks(3) {
        reader.validate()?;
        thread::scope(|scope| -> Result<(), Failure> {
            let mut handles = Vec::new();
            for &query in group {
                handles.push(
                    thread::Builder::new()
                        .name("usage-read".to_owned())
                        .spawn_scoped(scope, move || {
                            segment(query, &reader.read(ReportKind::Segment(query))?)
                        })
                        .map_err(|_| Failure::Network)?,
                );
            }
            let mut error = None;
            for job in handles {
                match job.join().unwrap_or(Err(Failure::Network)) {
                    Ok((part, count)) => {
                        parts.push(part);
                        skipped += count;
                    }
                    Err(e)
                        if error.is_none()
                            || matches!(e, Failure::SessionLost | Failure::Stale) =>
                    {
                        error = Some(e)
                    }
                    _ => {}
                }
            }
            error.map_or(Ok(()), Err)
        })?;
    }
    Ok((
        plan.summarize(&parts, unit).map_err(|_| Failure::Network)?,
        skipped,
    ))
}
