use super::*;
use crate::transport::{Exchange, Response, Route};
use crate::{Line, Profile, Realm};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Script {
    realm: Realm,
    quota: Option<i64>,
    unit: Option<u64>,
    plan: Option<serde_json::Value>,
    reads: AtomicUsize,
    plan_reads: AtomicUsize,
    replies: AtomicUsize,
}
impl Exchange for Script {
    fn send(&self, route: Route, call: Call<'_>) -> Result<Response, Failure> {
        assert_eq!(self.realm, route.realm);
        let value = match call {
            Call::User(_) => {
                self.reads.fetch_add(1, Ordering::SeqCst);
                match self.realm {
                    Realm::Xingmang => {
                        json!({"success":true,"data":{"id":7,"username":"trial","quota":self.quota}})
                    }
                    Realm::Legacy => {
                        json!({"code":0,"data":{"id":7,"status":"active","username":"trial","balance":self.quota}})
                    }
                }
            }
            Call::Status => {
                assert_eq!(self.realm, Realm::Xingmang);
                json!({"success":true,"data":{"quota_per_unit":self.unit}})
            }
            Call::Report(_, ReportKind::Subscriptions) => {
                self.plan_reads.fetch_add(1, Ordering::SeqCst);
                self.plan.clone().ok_or(Failure::Timeout)?
            }
            Call::Logout(_) => json!({"success":true}),
            _ => panic!("unexpected account request"),
        };
        Ok(Response {
            status: 200,
            body: Body::new(serde_json::to_vec(&value).unwrap()),
        })
    }
    fn ticket(&self, auth: &Bearer, key: &str) -> Result<Answer, Failure> {
        assert_eq!(auth.account.realm(), self.realm);
        assert_eq!(key, "object");
        self.replies.fetch_add(1, Ordering::SeqCst);
        Ok(Answer {
            status: 402,
            body: Body::new(vec![]),
            server_ms: Some(42),
        })
    }
}

fn setup(
    realm: Realm,
    quota: Option<i64>,
    unit: Option<u64>,
    plan: Option<serde_json::Value>,
) -> (Session, Arc<Script>) {
    let service = Arc::new(Script {
        realm,
        quota,
        unit,
        plan,
        reads: 0.into(),
        plan_reads: 0.into(),
        replies: 0.into(),
    });
    let account = AccountId::new(realm, 7).unwrap();
    let owner = Client {
        route: Route {
            realm,
            line: Line::preferred(realm),
        },
        wire: service.clone(),
    };
    let session = Session {
        owner,
        profile: Profile {
            account,
            name: "trial".into(),
            email: None,
            balance: Balance::Legacy { amount: 0. },
        },
        auth: Some(Arc::new(Bearer {
            account,
            token: zeroize::Zeroizing::new("synthetic".into()),
            expires_at_ms: None,
        })),
        active: Some(Arc::new(())),
        provisioning: Default::default(),
        approved_install: Default::default(),
    };
    (session, service)
}

#[test]
fn a_balance_needs_no_subscription_and_parallel_checks_share_one_scope() {
    for realm in [Realm::Xingmang, Realm::Legacy] {
        let (session, script) = setup(realm, Some(1), Some(500000), None);
        let gate = session.installation().unwrap();
        assert_eq!(gate.line(), Line::preferred(realm));
        assert_eq!(gate.account(), session.profile().account);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| assert_eq!(gate.eligibility(), Eligibility::Allowed));
            }
        });
        assert_eq!(script.reads.load(Ordering::SeqCst), 1);
        assert_eq!(script.plan_reads.load(Ordering::SeqCst), 0);
        assert_eq!(
            gate.with_ticket("object", |status, _, server, _| (status, server)),
            Ok((402, 42))
        );
        assert_eq!(script.replies.load(Ordering::SeqCst), 1);
        let second = session.installation().unwrap();
        assert_eq!(second.eligibility(), Eligibility::Allowed);
        assert_eq!(script.reads.load(Ordering::SeqCst), 1);
        *gate.approved.lock().unwrap() = Some(Instant::now() - REUSE);
        assert_eq!(gate.eligibility(), Eligibility::Allowed);
        assert_eq!(script.reads.load(Ordering::SeqCst), 2);
        session.sign_out();
        assert!(!gate.current());
        assert_eq!(gate.eligibility(), Eligibility::SignedOut);
        assert_eq!(
            gate.with_ticket("object", |_, _, _, _| ()),
            Err(Failure::Restricted)
        );
        assert_eq!(script.replies.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn zero_needs_an_active_unspent_subscription_and_wallet_only_is_respected() {
    let t = now() / 1000;
    for (preference, end, used, expected) in [
        ("subscription_first", t + 3600, 10, Eligibility::Allowed),
        ("subscription_first", t + 3600, 100, Eligibility::Empty),
        ("subscription_first", t - 1, 10, Eligibility::Empty),
        ("wallet_only", t + 3600, 10, Eligibility::Empty),
    ] {
        let account = json!({"success":true,"data":{"billing_preference":preference,"subscriptions":[{"subscription":{
            "id":9,"plan_id":8,"status":"active","start_time":t-7200,"end_time":end,"amount_total":100,"amount_used":used
        }}]}});
        let (s, script) = setup(Realm::Xingmang, Some(0), Some(500000), Some(account));
        assert_eq!(s.installation().unwrap().eligibility(), expected);
        assert_eq!(script.plan_reads.load(Ordering::SeqCst), 1);
        s.sign_out();
    }
}

#[test]
fn unreadable_data_can_never_issue_a_ticket_or_be_displayed_as_known_empty() {
    for (quota, unit) in [
        (Some(0), Some(100)),
        (None, Some(100)),
        (Some(10), Some(0)),
        (Some(2), None),
    ] {
        let (s, script) = setup(Realm::Xingmang, quota, unit, None);
        let gate = s.installation().unwrap();
        assert_eq!(gate.eligibility(), Eligibility::Unknown);
        assert_eq!(
            gate.with_ticket("object", |_, _, _, _| ()),
            Err(Failure::Restricted)
        );
        assert_eq!(script.replies.load(Ordering::SeqCst), 0);
        let reads = script.reads.load(Ordering::SeqCst);
        assert_eq!(
            s.installation().unwrap().eligibility(),
            Eligibility::Unknown
        );
        assert_eq!(script.reads.load(Ordering::SeqCst), reads + 1);
        s.sign_out();
    }
    let (s, script) = setup(
        Realm::Legacy,
        Some(0),
        None,
        Some(json!({"code":0,"data":[]})),
    );
    assert_eq!(s.installation().unwrap().eligibility(), Eligibility::Empty);
    assert_eq!(script.plan_reads.load(Ordering::SeqCst), 1);
    s.sign_out();
}

#[test]
fn same_account_relogin_does_not_revalidate_a_background_worker() {
    let (s, _) = setup(Realm::Xingmang, Some(1), Some(100), None);
    let prior = s.installation().unwrap();
    s.sign_out();
    let (s, _) = setup(Realm::Xingmang, Some(1), Some(100), None);
    let live = s.installation().unwrap();
    assert_eq!(prior.account(), live.account());
    assert!(!prior.current());
    assert!(live.current());
    s.sign_out();
}
