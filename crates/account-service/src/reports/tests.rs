use super::*;
use crate::{
    Login,
    transport::{Exchange, Response, Route},
};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use xingmang_route_policy::Line;

fn session(realm: Realm) -> Session {
    let client = Client::sample(realm);
    let login = if realm == Realm::Legacy {
        "sample@example.test"
    } else {
        "preview"
    };
    match client.login(login, "example", true).unwrap() {
        Login::Verified(s) => s,
        Login::Factor(_) => panic!("unexpected challenge"),
    }
}
fn calendar() -> Calendar {
    Calendar::in_zone((now() / 1000) as i64, "UTC").unwrap()
}

#[test]
fn current_and_historical_usage_are_not_interchangeable() {
    let clock = calendar();
    for range in UsageRange::ALL {
        let primary = session(Realm::Xingmang);
        let (_task, reader) = primary.reports().unwrap();
        let result = reader.overview_at(range, &clock).unwrap();
        assert_eq!(result.wallet_micro_usd, Some(2_560_000));
        assert_eq!(result.skipped, 0);
        assert!(result.subscription_known);
        let plan = result.plan.unwrap();
        assert_eq!(plan.name.as_deref(), Some("创作月度方案"));
        assert_eq!(plan.total_micro_usd, Some(20_000_000));
        let Spend::Trend(report) = result.spend else {
            panic!("trend required")
        };
        assert_eq!(report.range, range);
        assert_eq!(report.top_models.len(), 5);
        assert_eq!(
            report.bars.iter().map(|b| b.totals.tokens).sum::<u64>(),
            report.totals.tokens
        );
        assert_eq!(report.daily_average.is_none(), range == UsageRange::Hours24);
        assert_eq!(result.estimate.is_some(), range == UsageRange::Days7);

        let old = session(Realm::Legacy);
        let (_task, reader) = old.reports().unwrap();
        let result = reader.overview_at(range, &clock).unwrap();
        assert_eq!(result.wallet_micro_usd, Some(12_500_000));
        assert!(matches!(
            result.spend,
            Spend::AllTime {
                requests: 243,
                tokens: 675879,
                ..
            }
        ));
        assert!(result.estimate.is_none());
    }
}

#[test]
fn cancelling_the_screen_or_losing_the_session_invalidates_a_reader() {
    let s = session(Realm::Xingmang);
    let (task, one) = s.reports().unwrap();
    drop(task);
    assert!(matches!(
        one.overview_at(UsageRange::Days7, &calendar()),
        Err(Failure::Stale)
    ));
    let (_task, two) = s.reports().unwrap();
    let _held = two.validate().unwrap();
    assert!(s.sign_out());
    assert!(matches!(two.validate(), Err(Failure::Stale)));
}

#[test]
fn segment_bounds_and_realm_are_checked_before_read() {
    let q = UsageQuery {
        start_secs: 4,
        end_secs: 30,
    };
    let call = ReportKind::Segment(q);
    assert!(call.path(Realm::Legacy).is_err());
    assert!(ReportKind::Total.path(Realm::Xingmang).is_err());
    assert_eq!(
        call.pairs(),
        [
            ("start_timestamp", "4".into()),
            ("end_timestamp", "30".into())
        ]
    );
    for (start_secs, end_secs) in [(0, 1), (32, 31), (1, 2_592_002), (1, i64::MAX)] {
        assert!(
            ReportKind::Segment(UsageQuery {
                start_secs,
                end_secs
            })
            .path(Realm::Xingmang)
            .is_err()
        );
    }
}
#[test]
fn malformed_and_out_of_window_rows_never_become_zero_charges() {
    let q = UsageQuery {
        start_secs: 2,
        end_secs: 5,
    };
    let row = json!({"created_at":"2","model_name":"demo","count":1,"quota":3,"token_used":"10"});
    let mut wrong = row.clone();
    wrong["created_at"] = json!(6);
    let mut missing = row.clone();
    missing["quota"] = Value::Null;
    let bytes = serde_json::to_vec(&json!({"success":true,"data":[row,wrong,missing]})).unwrap();
    let (part, skipped) = dashboard::segment(q, &bytes).unwrap();
    assert_eq!((part.totals.quota, part.totals.tokens, skipped), (3, 10, 2));
    assert!(dashboard::segment(q, br#"{"success":true,"data":[{}]}"#).is_err());
    assert!(dashboard::segment(q, br#"{"success":true,"data":"oops"}"#).is_err());
    assert_eq!(
        dashboard::segment(q, br#"{"success":true,"data":[]}"#)
            .unwrap()
            .0
            .totals
            .requests,
        0
    );
    assert!(
        dashboard::all_time(br#"{"code":0,"data":{"total_requests":0,"total_tokens":0}}"#).is_err()
    );
    assert!(
        dashboard::all_time(
            br#"{"code":0,"data":{"total_requests":0,"total_tokens":0,"total_actual_cost":0}}"#
        )
        .is_ok()
    );
}

use serde_json::Value;
struct NoUnit(AtomicUsize);
impl Exchange for NoUnit {
    fn send(&self, route: Route, call: Call<'_>) -> Result<Response, Failure> {
        assert_eq!(route.realm, Realm::Xingmang);
        if matches!(call, Call::Status) {
            self.0.fetch_add(1, Ordering::Relaxed);
            return Ok(Response {
                status: 200,
                body: Body::new(br#"{"success":true,"data":{"quota_per_unit":0}}"#.to_vec()),
            });
        }
        if matches!(call, Call::Report(_, ReportKind::Subscriptions)) {
            return Err(Failure::Timeout);
        }
        crate::sample::Offline.send(route, call)
    }
}
#[test]
fn no_status_or_subscription_is_not_a_zero_balance() {
    let wire = Arc::new(NoUnit(AtomicUsize::new(0)));
    let client = Client {
        route: Route {
            realm: Realm::Xingmang,
            line: Line::Direct,
        },
        wire: wire.clone(),
    };
    let Login::Verified(account) = client.login("preview", "demo", true).unwrap() else {
        panic!()
    };
    let (_task, reader) = account.reports().unwrap();
    let result = reader.overview_at(UsageRange::Days7, &calendar()).unwrap();
    assert!(
        !result.subscription_known
            && result.wallet_micro_usd.is_none()
            && result.estimate.is_none()
    );
    let Spend::Trend(report) = result.spend else {
        panic!()
    };
    assert!(report.cost.is_none() && report.totals.requests > 0);
    assert_eq!(wire.0.load(Ordering::Relaxed), 1);
}

#[test]
fn selected_calls_match_the_unfiltered_summary_and_do_not_duplicate_pages() {
    for realm in [Realm::Xingmang, Realm::Legacy] {
        let s = session(realm);
        let read = |page, size, filters| {
            let (_task, reader) = s.reports().unwrap();
            reader
                .entries(filters, UsageRange::Days7, page, size)
                .unwrap()
                .page
        };
        let page = read(1, 20, Filters::default());
        assert!(page.total > 20 && page.records.len() == 20 && page.discarded_count == 0);
        let next = read(2, 20, Filters::default());
        assert!(
            !next
                .records
                .iter()
                .any(|r| page.records.iter().any(|p| p.id == r.id))
        );
        let exact = page.records[0].model.clone().unwrap();
        let matches = read(
            1,
            10,
            Filters {
                model_name: exact.clone(),
                ..Filters::default()
            },
        );
        assert!(matches.total > 0 && matches.total < page.total);
        assert!(
            matches
                .records
                .iter()
                .all(|r| r.model.as_ref() == Some(&exact))
        );
        assert_eq!(
            read(
                1,
                10,
                Filters {
                    model_name: "not a sample model".into(),
                    ..Filters::default()
                }
            )
            .total,
            0
        );
        if realm == Realm::Xingmang {
            let (_task, reader) = s.reports().unwrap();
            let report = reader.overview(UsageRange::Days7).unwrap();
            let Spend::Trend(r) = report.spend else {
                panic!()
            };
            assert_eq!(page.stats.quota, Some(r.totals.quota));
            assert_eq!(page.stats.total_tokens, Some(r.totals.tokens));
            assert_eq!(r.totals.requests, page.total);
            let failed = read(
                1,
                20,
                Filters {
                    log_type: "5".into(),
                    ..Filters::default()
                },
            );
            assert!(failed.total > 0 && failed.records.iter().all(|r| r.kind == 5));
        }
    }
}
#[test]
fn detail_queries_keep_origins_separate() {
    let clock = calendar();
    let query = Filters::default()
        .resolve(Realm::Xingmang, UsageRange::Days30, &clock, 1, 10)
        .unwrap();
    let kind = ReportKind::Logs(Arc::new(query), false);
    assert!(kind.path(Realm::Legacy).is_err());
    assert_eq!(kind.path(Realm::Xingmang), Ok("/api/log/self"));
}
