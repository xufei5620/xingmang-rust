//! Synthetic data with ordinary envelopes. Never read a real customer's data.
use super::{Failure, Realm, ReportKind, now};
use serde_json::{Value, json};
use time::OffsetDateTime;
use xingmang_billing_core::calendar::Calendar;

const NAMES: [&str; 6] = [
    "星图 · 对话",
    "长风 · 编程",
    "湖畔 · 图像",
    "星图 · 轻量",
    "远山 · 推理",
    "夜航 · 绘图",
];

struct Event {
    id: usize,
    stamp: i64,
    model: &'static str,
    quota: u64,
    tokens: u64,
    kind: u8,
    stream: bool,
}
fn events(realm: Realm, current: i64) -> impl Iterator<Item = Event> {
    let count = if realm == Realm::Legacy { 243 } else { 360 };
    (0..count).map(move |i| {
        let failed = realm == Realm::Xingmang && i % 9 == 1;
        let quota = if failed && i % 2 == 1 {
            0
        } else if i == 2 {
            1
        } else {
            500 + (i * 397 % 2200) as u64
        };
        Event {
            id: count - i,
            stamp: current.div_euclid(3600) * 3600 - i as i64 * 7200,
            model: NAMES[(i + i / 13) % NAMES.len()],
            kind: if failed { 5 } else { 2 },
            stream: i % 4 != 0,
            tokens: (250 + i * 743 % 5100) as u64,
            quota,
        }
    })
}
pub(crate) fn sample_profile() -> String {
    let used = events(Realm::Xingmang, 0).map(|r| r.quota).sum::<u64>();
    json!({"id":71,"username":"海边工作室","email":"preview@example.test","quota":1280000,"used_quota":used,"request_count":360}).to_string()
}

fn logs(
    realm: Realm,
    query: &crate::filters::LogQuery,
    stats: bool,
    current: i64,
) -> Result<Value, Failure> {
    let pairs = query.pairs(stats);
    let param = |key: &str| {
        pairs
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, value)| value.as_str())
    };
    let matches = |key: &str, v: &str| {
        param(key).is_none_or(|s| v.to_lowercase().contains(&s.to_lowercase()))
    };
    let exact = |key: &str, v: &str| param(key).is_none_or(|s| v == s);
    let window = param("timezone")
        .map(|tz| Calendar::in_zone(current, tz))
        .transpose()
        .map_err(|_| Failure::InvalidUsageFilter)?;
    let start = param("start_timestamp")
        .and_then(|p| p.parse::<i64>().ok())
        .unwrap_or(0);
    let end = param("end_timestamp")
        .and_then(|p| p.parse::<i64>().ok())
        .unwrap_or(current);
    let mut spent = 0;
    let mut tokens = 0;
    let mut total = 0;
    let mut items = Vec::new();
    let offset = (query.page() - 1) * query.page_size();
    for e in events(realm, current) {
        if let Some(calendar) = &window {
            let date = calendar.date(e.stamp).ok_or(Failure::InvalidUsageFilter)?;
            if param("start_date").is_some_and(|s| s > date.as_str())
                || param("end_date").is_some_and(|s| s < date.as_str())
            {
                continue;
            }
        }
        let group = if e.id % 2 == 1 { "创作" } else { "编程" };
        let label = if e.id % 2 == 1 { "画布" } else { "工作台" };
        let rid = format!("demo-{:04}", e.id);
        let upstream = format!("upstream-{:04}", e.id);
        if e.stamp < start
            || e.stamp > end
            || !matches("model", e.model)
            || !matches("model_name", e.model)
            || !matches("token_name", label)
            || !exact("group", group)
            || !exact("request_id", &rid)
            || !exact("upstream_request_id", &upstream)
            || !exact("group_id", &(e.id % 2 + 1).to_string())
            || !exact("api_key_id", &(e.id % 2 + 1).to_string())
            || !exact("billing_type", &(e.id % 2).to_string())
            || !(exact("type", "0") || exact("type", &e.kind.to_string()))
        {
            continue;
        }
        tokens += e.tokens;
        spent += e.quota;
        total += 1_u64;
        if stats || total <= offset || total > offset + query.page_size() {
            continue;
        }
        let input = e.tokens * 2 / 3;
        let output = e.tokens - input;
        items.push(if realm==Realm::Xingmang{
            json!({"id":e.id,"model_name":e.model,"request_id":rid,"upstream_request_id":upstream,
                "type":e.kind,"created_at":e.stamp,"prompt_tokens":input,"completion_tokens":output,"quota":e.quota,
                "is_stream":e.stream,"token_name":label,"group":group,"use_time":1+e.id%12,
                "content":if e.kind==5{"timeout"}else{""},
                "other":{"cache_tokens":input/3,"frt":218,"group_ratio":1.0,"model_ratio":1.5,"completion_ratio":2.0}})
        }else{
            let t=OffsetDateTime::from_unix_timestamp(e.stamp).map_err(|_|Failure::InvalidUsageFilter)?;
            let at=format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",t.year(),t.month() as u8,t.day(),t.hour(),t.minute(),t.second());
            let cost=e.quota as f64/100000.;
            json!({"id":e.id,"model":e.model,"request_id":rid,"input_tokens":input,"output_tokens":output,
                "created_at":at,"stream":e.stream,"api_key":{"name":label},"group":{"name":group},
                "actual_cost":cost,"total_cost":cost,"input_cost":cost*0.6,"output_cost":cost*0.4,
                "duration_ms":320+e.id*18,"billing_type":e.id%2})
        });
    }
    Ok(match (stats, realm) {
        (false, _) => {
            json!({"page":query.page(),"page_size":query.page_size(),"total":total,"items":items})
        }
        (true, Realm::Xingmang) => {
            json!({"quota":spent,"total_requests":total,"total_tokens":tokens})
        }
        (true, Realm::Legacy) => {
            json!({"total_actual_cost":spent as f64/100000.,"total_requests":total,"total_tokens":tokens})
        }
    })
}
pub(crate) fn sample(kind: ReportKind, realm: Realm) -> Result<String, Failure> {
    kind.path(realm)?;
    let current = now() / 1000;
    let data = match (realm, kind) {
        (_, ReportKind::Logs(query, stats)) => logs(realm, &query, stats, current as i64)?,
        (Realm::Xingmang, ReportKind::Segment(q)) => {
            let rows:Vec<_>=events(realm,current as i64).filter(|e|(q.start_secs..=q.end_secs).contains(&e.stamp))
                .map(|e|json!({"created_at":e.stamp,"count":1,"token_used":e.tokens,"quota":e.quota,"model_name":e.model})).collect();
            json!(rows)
        }
        (Realm::Xingmang, ReportKind::Subscriptions) => json!({
            "billing_preference":"subscription_first",
            "subscriptions":[{"subscription":{"id":2,"plan_id":3,"status":"active",
                "start_time":current.saturating_sub(7*86400),"end_time":current+23*86400,
                "amount_total":10_000_000,"amount_used":2_150_000,"next_reset_time":0}}]
        }),
        (Realm::Xingmang, ReportKind::Plans) => {
            json!([{"plan":{"id":3,"title":"创作月度方案","duration_unit":"month","quota_reset_period":"never"}}])
        }
        (Realm::Legacy, ReportKind::Total) => {
            let mut tokens = 0;
            let mut spent = 0;
            for e in events(realm, current as i64) {
                tokens += e.tokens;
                spent += e.quota;
            }
            json!({"total_actual_cost":spent as f64/100000.,"total_requests":243,"total_tokens":tokens})
        }
        (Realm::Legacy, ReportKind::Subscriptions | ReportKind::Plans) => json!([]),
        _ => return Err(Failure::WrongRealm),
    };
    Ok(match realm {
        Realm::Xingmang => json!({"success":true,"data":data}),
        Realm::Legacy => json!({"code":0,"data":data}),
    }
    .to_string())
}
