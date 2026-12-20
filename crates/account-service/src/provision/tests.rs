use super::*;
use crate::{Login, Session};
use xingmang_cli_config::post_install::Scope;

fn sample(site: Realm) -> Session {
    let client = Client::sample(site);
    let user = if site == Realm::Legacy {
        "preview@example.test"
    } else {
        "preview"
    };
    let result = client.login(user, "preview-test", true).unwrap();
    let Login::Verified(session) = result else {
        panic!("expected practice login")
    };
    session
}

fn request(permit: &Installation, tool: Tool) -> Request {
    Request::installed(
        tool,
        Scope {
            account: permit.account(),
            generation: 1,
        },
        1,
    )
}

#[test]
fn all_four_tools_use_their_sites_models_and_keep_their_files() {
    for site in [Realm::Xingmang, Realm::Legacy] {
        let session = sample(site);
        let permit = session.installation().unwrap();
        for tool in [Tool::Claude, Tool::Codex, Tool::Grok, Tool::AntigravityCli] {
            let dir = tempfile::tempdir().unwrap();
            let stop = AtomicBool::new(false);
            let call = || permit.link(dir.path(), request(&permit, tool), Line::Direct, &stop);
            let first = call();
            assert_eq!(first.problem, None, "{site:?} {tool:?}");
            assert!(first.outcome.report.linked(), "{site:?} {tool:?}");
            let repeat = call();
            assert_eq!(repeat.problem, None);
            assert!(repeat.outcome.report.linked());
            // Hold the new session alive while checking its lack of ownership.
            let later = sample(site);
            let fresh = later.installation().unwrap();
            let refused = fresh.link(dir.path(), request(&fresh, tool), Line::Primary, &stop);
            assert!(matches!(
                refused.outcome.report.link,
                xingmang_cli_config::post_install::Link::Skipped(_)
            ));
        }
    }
}
#[test]
fn groups_and_pages_are_confined_to_the_correct_account_namespace() {
    for site in [Realm::Xingmang, Realm::Legacy] {
        let xm = site == Realm::Xingmang;
        assert_eq!(
            Op::Page(1).query(site),
            [
                (if xm { "p" } else { "page" }, "1".into()),
                ("page_size", "100".into())
            ]
        );
        assert_eq!(
            Op::Detail(142).path(site).unwrap(),
            if xm {
                "/api/token/142/key"
            } else {
                "/api/v1/keys/142"
            }
        );
        assert!(Op::Detail(0).path(site).is_err());
        assert!(Op::Page(1001).path(site).is_err());
        assert!(Op::Page(0).path(site).is_err());
    }
}

use crate::transport::{Exchange, Response, Route};
use Realm::*;
use serde_json::{Value, json};
use std::sync::{Arc, atomic::AtomicUsize};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Success,
    LostReceipt,
    NoWrite,
    ModelsError,
    EmptyModels,
    WrongUser,
    DuplicateId,
    NewTotal,
    Expired,
    Interrupted,
    TwoKeys,
}

struct Server {
    mode: Case,
    creates: AtomicUsize,
    details: AtomicUsize,
    models: AtomicUsize,
    pages: AtomicUsize,
    stop: Arc<AtomicBool>,
}

impl Server {
    fn new(mode: Case) -> Arc<Self> {
        Arc::new(Self {
            mode,
            creates: 0.into(),
            details: 0.into(),
            models: 0.into(),
            pages: 0.into(),
            stop: Default::default(),
        })
    }
    fn login(self: &Arc<Self>, site: Realm) -> Session {
        let mut s = sample(site);
        s.owner.wire = self.clone();
        s
    }
    fn entry(&self, site: Realm, id: u64) -> Value {
        let user = if self.mode == Case::WrongUser { 72 } else { 71 };
        let mut item = if site == Realm::Xingmang {
            json!({"id":id,"name":"海边工作室-GPT","group":"GPT","user_id":user,"status":1,
                "unlimited_quota":true,"expired_time":-1})
        } else {
            json!({"id":id,"name":"xingmang-desktop-codex","group_id":42,"user_id":user,
                "status":"active","quota":0,"expires_at":null})
        };
        if self.mode == Case::Expired {
            if site == Xingmang {
                item["expired_time"] = json!(1000)
            } else {
                item["expires_at"] = json!("2000-01-01T00:00:00Z")
            }
        }
        item
    }
}
impl Exchange for Server {
    fn send(&self, route: Route, call: Call<'_>) -> std::result::Result<Response, Failure> {
        let site = route.realm;
        let xm = site == Xingmang;
        let wrap = |data: Value| {
            if xm {
                json!({"success":true,"data":data})
            } else {
                json!({"code":0,"data":data})
            }
        };
        if !matches!(call, Call::Models(..)) {
            assert_eq!(route.line, Line::preferred(site));
        }
        let reply = match call {
            Call::User(_) | Call::Report(_, _) | Call::Logout(_) => {
                return crate::sample::Offline.send(route, call);
            }
            Call::Tool(auth, op) => {
                assert_eq!(auth.account.realm(), site);
                assert_eq!(auth.account.user_id(), 71);
                match op {
                    Op::Groups if xm => wrap(json!({"GPT":1})),
                    Op::Groups => wrap(
                        json!([{"name":"Codex_pro","platform":"openai","status":"active","id":42}]),
                    ),
                    Op::Page(page) => {
                        self.pages.fetch_add(1, Ordering::SeqCst);
                        match self.mode {
                            Case::DuplicateId | Case::NewTotal => {
                                let id = if self.mode == Case::NewTotal {
                                    page as u64
                                } else {
                                    9
                                };
                                let total = if page == 2 && self.mode == Case::NewTotal {
                                    3
                                } else {
                                    2
                                };
                                wrap(json!({"total":total,"items":[self.entry(site,id)]}))
                            }
                            Case::WrongUser | Case::Expired => {
                                wrap(json!({"total":1,"items":[self.entry(site,7)]}))
                            }
                            _ if self.creates.load(Ordering::SeqCst) == 0
                                || self.mode == Case::NoWrite =>
                            {
                                wrap(json!({"total":0,"items":[]}))
                            }
                            Case::TwoKeys => wrap(
                                json!({"total":2,"items":[self.entry(site,9),self.entry(site,10)]}),
                            ),
                            _ => wrap(json!({"total":1,"items":[self.entry(site,9)]})),
                        }
                    }
                    Op::Create(realm, body) => {
                        assert_eq!(site, realm);
                        let data: Value = serde_json::from_slice(&body).unwrap();
                        let expected = if xm {
                            json!({"name":"海边工作室-GPT","group":"GPT","remain_quota":0,"unlimited_quota":true,"expired_time":-1})
                        } else {
                            json!({"name":"xingmang-desktop-codex","group_id":42,"quota":0})
                        };
                        assert_eq!(data, expected);
                        assert_eq!(self.creates.fetch_add(1, Ordering::SeqCst), 0);
                        if matches!(self.mode, Case::LostReceipt | Case::NoWrite) {
                            return Err(Failure::Timeout);
                        }
                        if xm {
                            json!({"success":true})
                        } else {
                            wrap(self.entry(site, 9))
                        }
                    }
                    Op::Detail(id) => {
                        self.details.fetch_add(1, Ordering::SeqCst);
                        assert_eq!(id, 9);
                        if xm {
                            wrap(json!("local-tool-example"))
                        } else {
                            let mut item = self.entry(site, id);
                            item["key"] = json!("legacy-example-key");
                            wrap(item)
                        }
                    }
                    Op::EndTime(..) => panic!("should not change a non-expiring entry"),
                }
            }
            Call::Models(owner, key) => {
                self.models.fetch_add(1, Ordering::SeqCst);
                assert_eq!(owner, site);
                assert!(
                    key == if xm {
                        "sk-local-tool-example"
                    } else {
                        "legacy-example-key"
                    }
                );
                assert_eq!(route.line, Line::Primary);
                match self.mode {
                    Case::Interrupted => self.stop.store(true, Ordering::Release),
                    Case::ModelsError => return Err(Failure::Network),
                    _ => {}
                }
                if self.mode == Case::EmptyModels {
                    json!({"data":[]})
                } else {
                    json!({"data":[{"id":"gpt-6.3-astra"}]})
                }
            }
            _ => panic!("unexpected operation"),
        };
        Ok(Response {
            status: 200,
            body: Body::new(serde_json::to_vec(&reply).unwrap()),
        })
    }
}

#[test]
fn a_retried_confirmation_recovers_a_lost_receipt_without_repeating_a_write() {
    for site in [Xingmang, Legacy] {
        for mode in [Case::Success, Case::LostReceipt, Case::NoWrite] {
            let service = Server::new(mode);
            let session = service.login(site);
            let root = tempfile::tempdir().unwrap();
            let execute = || {
                let permit = session.installation().unwrap();
                let line = if site == Xingmang {
                    Line::Primary
                } else {
                    Line::Direct
                };
                permit.link(
                    root.path(),
                    request(&permit, Tool::Codex),
                    line,
                    &service.stop,
                )
            };
            let first = execute();
            let complete = if mode == Case::Success {
                first
            } else {
                assert_eq!(first.problem, Some(Problem::Unconfirmed));
                assert_eq!(service.details.load(Ordering::SeqCst), 0);
                execute()
            };
            if mode == Case::NoWrite {
                assert_eq!(
                    complete.problem,
                    Some(Problem::Selection(ManagedError::AwaitingReadBack))
                );
                assert_eq!(service.details.load(Ordering::SeqCst), 0);
                assert!(!root.path().join("profiles/codex/auth.json").exists());
            } else {
                assert_eq!(complete.problem, None);
                assert!(complete.outcome.report.linked());
                assert_eq!(service.details.load(Ordering::SeqCst), 1);
                assert_eq!(service.models.load(Ordering::SeqCst), 1);
                let config =
                    std::fs::read_to_string(root.path().join("profiles/codex/config.toml"))
                        .unwrap();
                assert!(config.contains(if site == Xingmang {
                    "https://xm.solov.cc/v1"
                } else {
                    "https://api.solov.cc/v1"
                }));
                assert!(!config.contains("example-key") && !config.contains("local-tool-example"));
            }
            assert_eq!(service.creates.load(Ordering::SeqCst), 1);
        }
    }
}

#[test]
fn changed_inventory_and_stopped_keys_are_not_replaced() {
    for site in [Xingmang, Legacy] {
        for mode in [
            Case::WrongUser,
            Case::DuplicateId,
            Case::NewTotal,
            Case::Expired,
        ] {
            let service = Server::new(mode);
            let s = service.login(site);
            let permit = s.installation().unwrap();
            let root = tempfile::tempdir().unwrap();
            let result = permit.link(
                root.path(),
                request(&permit, Tool::Codex),
                Line::Primary,
                &service.stop,
            );
            assert!(result.problem.is_some());
            assert!(!result.outcome.report.linked());
            assert_eq!(service.creates.load(Ordering::SeqCst), 0);
            assert_eq!(service.details.load(Ordering::SeqCst), 0);
            assert_eq!(service.models.load(Ordering::SeqCst), 0);
            assert_eq!(
                service.pages.load(Ordering::SeqCst),
                if matches!(mode, Case::DuplicateId | Case::NewTotal) {
                    2
                } else {
                    1
                }
            );
        }
    }
}
#[test]
fn responses_that_cannot_be_bound_to_one_key_never_reach_the_model_service() {
    let service = Server::new(Case::TwoKeys);
    let s = service.login(Xingmang);
    let permit = s.installation().unwrap();
    let root = tempfile::tempdir().unwrap();
    let result = permit.link(
        root.path(),
        request(&permit, Tool::Codex),
        Line::Primary,
        &service.stop,
    );
    assert_eq!(
        result.problem,
        Some(Problem::Selection(ManagedError::Conflict))
    );
    assert_eq!(service.details.load(Ordering::SeqCst), 0);
    assert_eq!(service.models.load(Ordering::SeqCst), 0);
}

#[test]
fn failed_model_checks_and_cancellation_leave_no_configuration_or_backup() {
    for site in [Xingmang, Legacy] {
        for mode in [Case::Interrupted, Case::EmptyModels, Case::ModelsError] {
            let service = Server::new(mode);
            let s = service.login(site);
            let permit = s.installation().unwrap();
            let root = tempfile::tempdir().unwrap();
            let result = permit.link(
                root.path(),
                request(&permit, Tool::Codex),
                Line::Primary,
                &service.stop,
            );
            assert!(!result.outcome.report.linked());
            assert_eq!(service.models.load(Ordering::SeqCst), 1);
            assert_eq!(
                xingmang_cli_config::inspect(root.path(), Tool::Codex).unwrap(),
                Default::default()
            );
        }
    }
}

#[test]
fn legacy_limits_preserve_exact_dollars_and_correct_the_initial_day_range() {
    use xingmang_cli_config::managed::{ManagedLimits, ManagedQuota};
    let id = AccountId::new(Legacy, 71).unwrap();
    let groups=decode::groups(id,br#"{"code":0,"data":[{"id":42,"name":"Codex_pro","platform":"openai","status":"active"}]}"#).unwrap();
    let now = 1_000_000;
    let request = ManagedCreation {
        tool: Tool::Codex,
        name: "checked".into(),
        group: "Codex_pro".into(),
        limits: ManagedLimits {
            quota: ManagedQuota::Remaining(12_654_321),
            expires_at: Some(now + 86401),
        },
    };
    let Op::Create(_, body) = protocol::create(Legacy, &groups, &request, now).unwrap() else {
        panic!()
    };
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({"group_id":42,"name":"checked","quota":12.654321,"expires_in_days":2})
    );
    let reply=br#"{"code":0,"data":{"id":20,"user_id":71,"name":"checked","group_id":42,"status":"active","quota":12.654321,"quota_used":0,"expires_at":"1999-01-01T00:00:00Z"}}"#;
    let row = protocol::legacy_receipt(id, &groups, reply).unwrap();
    let Some(Op::EndTime(20, body)) = protocol::end_time(&row, &request, now).unwrap() else {
        panic!()
    };
    let actual: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(actual["expires_at"], "1970-01-13T13:46:41Z");
    assert_eq!(actual["quota"], 12.654321);
    assert!(protocol::create(Legacy, &groups, &request, now + 86401).is_err());
}
