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

#[test]
fn picking_keeps_the_exact_record_and_model_separate_from_automatic_installation() {
    let stop = AtomicBool::new(false);
    for site in [Xingmang, Legacy] {
        let session = sample(site);
        for (tool, id, model) in [
            (Tool::Claude, 100, "claude-sonnet-5"),
            (Tool::CodexDesktop, 101, "gpt-6-astra"),
            (Tool::Grok, 102, "grok-4.6"),
            (Tool::AntigravityDesktop, 103, "gemini-4-neon"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let menu = || {
                session
                    .installation()
                    .unwrap()
                    .key_menu(dir.path(), tool, 1, Line::Primary, &stop)
                    .unwrap()
            };
            assert_eq!(menu().current(), None);
            let keys = menu();
            assert!(
                keys.keys()
                    .iter()
                    .all(|k| k.masked().starts_with("••••••••") && !k.masked().contains("sample"))
            );
            let selected = keys.choose(id, &stop).unwrap();
            assert_eq!(selected.chosen().unwrap().id(), id);
            assert!(selected.ids().iter().any(|s| s == model));
            assert_eq!(selected.before(), Default::default());
            let actual = selected.confirm(model, &stop).unwrap();
            assert!(actual.has_main && actual.has_backup);
            // The initial backup records the absence of files. No automatic
            // change may replace that recovery point.
            let before = xingmang_cli_config::auto_apply::Selection::start(
                dir.path(),
                match tool {
                    Tool::CodexDesktop => Tool::Codex,
                    Tool::AntigravityDesktop => Tool::AntigravityCli,
                    other => other,
                },
            )
            .unwrap();
            assert_eq!(menu().current(), Some(id));
            let canonical = match tool {
                Tool::CodexDesktop => Tool::Codex,
                Tool::AntigravityDesktop => Tool::AntigravityCli,
                t => t,
            };
            let permit = session.installation().unwrap();
            let report = permit.link(
                dir.path(),
                request(&permit, canonical),
                Line::Primary,
                &stop,
            );
            assert!(matches!(
                report.outcome.report.link,
                xingmang_cli_config::post_install::Link::Skipped(_)
            ));
            before.current().unwrap();
            if site == Xingmang {
                let changed = permit
                    .follow_profile(
                        dir.path(),
                        canonical,
                        request(&permit, canonical).scope.unwrap(),
                        Line::Direct,
                        &stop,
                    )
                    .unwrap()
                    .unwrap();
                assert!(changed.has_backup);
                assert_eq!(menu().current(), Some(id));
            }
            assert_eq!(
                sample(site)
                    .installation()
                    .unwrap()
                    .key_menu(dir.path(), tool, 1, Line::Primary, &stop)
                    .unwrap()
                    .current(),
                None
            );
        }
    }
}

#[test]
fn automatic_installation_is_identified_only_for_the_same_files_and_login() {
    let stop = AtomicBool::new(false);
    let dir = tempfile::tempdir().unwrap();
    let session = sample(Xingmang);
    let permit = session.installation().unwrap();
    let tool = Tool::Claude;
    let report = permit.link(dir.path(), request(&permit, tool), Line::Direct, &stop);
    assert!(report.outcome.report.linked());
    let menu = |rev| {
        session
            .installation()
            .unwrap()
            .key_menu(dir.path(), tool, rev, Line::Direct, &stop)
            .unwrap()
    };
    assert_eq!(menu(1).current(), Some(100));
    assert_eq!(menu(2).current(), None);
    let pending = menu(1).choose(100, &stop).unwrap();
    xingmang_cli_config::prepare(
        dir.path(),
        tool,
        Xingmang,
        Line::Direct,
        "test-manual-only",
        None,
    )
    .unwrap()
    .apply()
    .unwrap();
    assert_eq!(menu(1).current(), None);
    assert!(pending.confirm("claude-sonnet-5", &stop).is_err());
    assert_eq!(menu(1).current(), None);
}

#[test]
fn explicit_lookup_uses_a_live_account_and_never_creates_a_replacement_key() {
    let stop = AtomicBool::new(false);
    let dir = tempfile::tempdir().unwrap();
    let session = sample(Xingmang);
    let menu = || {
        session
            .installation()
            .unwrap()
            .key_menu(dir.path(), Tool::Codex, 1, Line::Direct, &stop)
            .unwrap()
    };
    assert!(menu().choose(9999, &stop).is_err());
    let lookup = menu();
    let pending = menu().choose(101, &stop).unwrap();
    let also = menu().choose(101, &stop).unwrap();
    assert!(also.confirm("not-listed", &stop).is_err());
    let _ = session.sign_out();
    let _fresh = sample(Xingmang);
    assert!(!lookup.active() && !pending.active());
    assert!(lookup.choose(101, &stop).is_err());
    assert!(pending.confirm("gpt-6-astra", &stop).is_err());
    assert_eq!(
        xingmang_cli_config::inspect(dir.path(), Tool::Codex).unwrap(),
        Default::default()
    );
}

struct ChangedMenu {
    state: AtomicUsize,
    details: AtomicUsize,
    lookups: AtomicUsize,
}
impl Exchange for ChangedMenu {
    fn send(&self, route: Route, call: Call<'_>) -> std::result::Result<Response, Failure> {
        let change = self.state.load(Ordering::Acquire);
        let page = matches!(call, Call::Tool(_, Op::Page(_)));
        assert!(!matches!(
            call,
            Call::Tool(_, Op::Create(..) | Op::EndTime(..))
        ));
        if matches!(call, Call::Tool(_, Op::Detail(_))) {
            self.details.fetch_add(1, Ordering::Relaxed);
        }
        let models = matches!(call, Call::Models(..));
        if models {
            self.lookups.fetch_add(1, Ordering::Relaxed);
        }
        let mut result = crate::sample::Offline.send(route, call)?;
        if page && change == 1 {
            let mut body: Value = serde_json::from_slice(&result.body).unwrap();
            body["data"]["items"][1]["group"] = json!("new-group");
            result.body = Body::new(serde_json::to_vec(&body).unwrap());
        }
        if models && change == 2 {
            result.body = Body::new(br#"{"data":["gpt-6.3-astra"]}"#.to_vec());
        }
        if models && change == 3 {
            result.body = Body::new(br#"{"data":["sample-xm-local-101"]}"#.to_vec());
        }
        if models && change == 4 {
            result.body = Body::new(br#"{"data":["codex-auto-review","image-1"]}"#.to_vec());
        }
        Ok(result)
    }
}
#[test]
fn confirm_rechecks_the_selected_group_and_fresh_model_list_before_any_file_write() {
    let stop = AtomicBool::new(false);
    for state in 1..=4 {
        let dir = tempfile::tempdir().unwrap();
        let mut session = sample(Xingmang);
        let wire = Arc::new(ChangedMenu {
            state: 0.into(),
            details: 0.into(),
            lookups: 0.into(),
        });
        session.owner.wire = wire.clone();
        let menu = session
            .installation()
            .unwrap()
            .key_menu(dir.path(), Tool::Codex, 1, Line::Direct, &stop)
            .unwrap();
        assert_eq!(wire.details.load(Ordering::Relaxed), 0);
        let pending = menu.choose(101, &stop).unwrap();
        wire.state.store(state, Ordering::Release);
        assert!(pending.confirm("gpt-6-astra", &stop).is_err());
        let n = if state == 1 { 1 } else { 2 };
        assert_eq!(wire.lookups.load(Ordering::Relaxed), n);
        assert_eq!(wire.details.load(Ordering::Relaxed), n);
        assert_eq!(
            xingmang_cli_config::inspect(dir.path(), Tool::Codex).unwrap(),
            Default::default()
        );
    }
}

#[test]
fn manual_model_check_has_no_account_key_operations_and_cannot_be_reused_after_cancel() {
    let stop = AtomicBool::new(false);
    let dir = tempfile::tempdir().unwrap();
    let client = Client::sample(Xingmang);
    let preview =
        |key: &str| client.manual_models(dir.path(), Tool::Codex, Line::Primary, key, &stop);
    assert!(preview("****masked").is_err());
    assert!(preview("wrong-local-key").is_err());
    let menu = preview(" preview-manual ").unwrap();
    assert!(menu.chosen().is_none());
    stop.store(true, Ordering::Release);
    assert!(menu.confirm("gpt-6-astra", &stop).is_err());
    assert_eq!(
        xingmang_cli_config::inspect(dir.path(), Tool::Codex).unwrap(),
        Default::default()
    );
    stop.store(false, Ordering::Release);
    let result = preview("preview-manual")
        .unwrap()
        .confirm("gpt-6-astra", &stop)
        .unwrap();
    assert!(result.has_main && result.has_auth && result.has_backup);
    let restored = xingmang_cli_config::prepare_restore(dir.path(), Tool::Codex)
        .unwrap()
        .apply()
        .unwrap();
    assert!(!restored.has_main && !restored.has_auth);
}

#[test]
fn launch_revalidates_every_linked_tool_and_revokes_old_logins() {
    for site in [Xingmang, Legacy] {
        for tool in [Tool::Claude, Tool::Codex, Tool::Grok, Tool::AntigravityCli] {
            let dir = tempfile::tempdir().unwrap();
            let base = dir.path();
            let stop = AtomicBool::new(false);
            let session = sample(site);
            let permit = session.installation().unwrap();
            let review = |generation| {
                session
                    .installation()
                    .unwrap()
                    .review_launch(base, tool, generation)
            };
            assert!(review(1).is_err());
            assert!(
                permit
                    .link(base, request(&permit, tool), Line::Direct, &stop)
                    .outcome
                    .report
                    .linked()
            );
            assert!(review(2).is_err());
            let candidate = review(1).unwrap();
            assert!(!candidate.online());
            let granted = candidate.verify(&stop).unwrap();
            assert_eq!(granted.tool(), tool);
            assert!(!granted.online());
            assert!(granted.matches(base));
            assert!(granted.check().is_ok());
            assert!(review(1).unwrap().verify(&AtomicBool::new(true)).is_err());
            let pending = review(1).unwrap();
            drop(session);
            assert!(granted.check().is_err());
            assert!(pending.verify(&stop).is_err());
        }
    }
}
#[test]
fn handpicked_model_is_not_replaced_and_changes_after_review_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    let stop = AtomicBool::new(false);
    let session = sample(Xingmang);
    let permit = || session.installation().unwrap();
    let choose = |id: &str| {
        permit()
            .key_menu(base, Tool::Codex, 7, Line::Primary, &stop)
            .unwrap()
            .choose(101, &stop)
            .unwrap()
            .confirm(id, &stop)
            .unwrap()
    };
    choose("gpt-6-astra");
    let review = || permit().review_launch(base, Tool::Codex, 7).unwrap();
    let verified = review().verify(&stop).unwrap();
    assert_eq!(verified.model(), "gpt-6-astra");
    assert_eq!(verified.line(), Line::Primary);
    let pending = review();
    choose("gpt-6.3-astra");
    assert!(verified.check().is_err());
    assert!(pending.verify(&stop).is_err());
    assert_eq!(review().model(), "gpt-6.3-astra");
}
