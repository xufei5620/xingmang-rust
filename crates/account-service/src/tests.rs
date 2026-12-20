//! End-to-end service calls against a finite, in-memory transcript. The only
//! values recorded across threads are operation names, never request bodies.
use super::*;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Mutex, mpsc},
    thread,
};
use xingmang_account_core::Realm::{Legacy, Xingmang};
use xingmang_route_policy::Line::{Direct, Primary};

const EMAIL: &str = "Demo@example.test";
const PASSWORD: &str = " mock-pass ";
const SIGNED: &str = r#"{"success":true,"data":{"user":{"id":7,"username":"initial"},"access_token":"demo-current"}}"#;
const ME: &str = r#"{"success":true,"data":{"id":7,"username":"checked","quota":32}}"#;
const OTHER: &str = r#"{"success":true,"data":{"id":8,"username":"other"}}"#;
const OLD_SIGNED: &str = r#"{"code":0,"data":{"user":{"id":7,"status":"active","username":"initial","balance":0},"access_token":"demo-history","token_type":"Bearer","expires_in":3600}}"#;
const OLD_ME: &str =
    r#"{"code":0,"data":{"id":7,"status":"active","username":"checked","balance":2.5}}"#;
const CHALLENGE: &str = r#"{"success":true,"data":{"require_2fa":true,"flow_token":"demo-flow"}}"#;
const SUCCESS: &str = r#"{"success":true}"#;
const LIMIT: &str = r#"{"code":"AUTH_SESSION_LIMIT"}"#;
const ISSUANCE: &str = r#"{"code":"AUTH_SESSION_ISSUANCE_LIMIT"}"#;

#[derive(Debug, PartialEq, Eq)]
enum Operation {
    Password,
    Otp,
    Backup,
    User,
    Logout,
    LateUser,
    LateLogout,
    Status,
    Mail,
    Register,
    Terms,
    Privacy,
}
use Operation::*;

type Outcome = Result<Response, Failure>;

fn http(status: u16, body: &str) -> Outcome {
    Ok(Response {
        status,
        body: Body::new(body.as_bytes().to_vec()),
    })
}

fn ok(body: &str) -> Outcome {
    http(200, body)
}

struct Script {
    route: Route,
    caller: thread::ThreadId,
    observed: mpsc::Sender<Operation>,
    replies: Mutex<VecDeque<Outcome>>,
}

impl Exchange for Script {
    fn send(&self, route: Route, call: Call<'_>) -> Outcome {
        let path = call.path(route.realm)?;
        if matches!(&call, Call::Legal(_)) {
            assert_eq!(
                (route.realm, route.line, route.host()),
                (Xingmang, Primary, "xm.solov.cc")
            );
        } else {
            assert_eq!(
                (route.realm, route.line),
                (self.route.realm, self.route.line)
            );
        }
        let operation = match call {
            Call::Login(body) => {
                let actual: Value = serde_json::from_slice(&body).unwrap();
                let expected = match route.realm {
                    Xingmang => {
                        assert_eq!(path, "/api/user/login");
                        json!({"username":"Demo", "password":PASSWORD})
                    }
                    Legacy => {
                        assert_eq!(path, "/api/v1/auth/login");
                        json!({"email":EMAIL, "password":PASSWORD})
                    }
                };
                assert!(actual == expected);
                Password
            }
            Call::Verify(body) => {
                assert_eq!(path, "/api/user/login/2fa");
                let answer: Value = serde_json::from_slice(&body).unwrap();
                if answer == json!({"code":"123456","flow_token":"demo-flow"}) {
                    Otp
                } else {
                    assert!(answer == json!({"code":"Backup-ABC","flow_token":"demo-flow"}));
                    Backup
                }
            }
            Call::User(auth) => {
                assert_eq!(auth.account, AccountId::new(route.realm, 7).unwrap());
                match (path.as_ref(), auth.token.as_str()) {
                    ("/api/user/self", "demo-current") | ("/api/v1/auth/me", "demo-history") => {
                        User
                    }
                    ("/api/user/self", "demo-late") => LateUser,
                    _ => panic!("wrong self-check identity or endpoint"),
                }
            }
            Call::Logout(auth) => {
                assert_eq!(path, "/api/user/auth/logout");
                assert_eq!(auth.account, AccountId::new(Xingmang, 7).unwrap());
                if auth.token.as_str() == "demo-late" {
                    assert_ne!(thread::current().id(), self.caller);
                    LateLogout
                } else {
                    assert!(auth.token.as_str() == "demo-current");
                    Logout
                }
            }
            Call::Legal(Legal::Terms) => {
                assert_eq!(path, "/api/user-agreement");
                Terms
            }
            Call::Legal(Legal::Privacy) => {
                assert_eq!(path, "/api/privacy-policy");
                Privacy
            }
            Call::Tool(..) | Call::Models(..) => {
                panic!("tool requests require an explicit install or configuration")
            }
            Call::Report(..) => panic!("a dashboard request must be explicitly initiated"),
            Call::Status => {
                assert_eq!(path, "/api/status");
                Status
            }
            Call::Mail(address) => {
                assert_eq!(path, "/api/verification");
                assert_eq!(address, "demo@example.test");
                Mail
            }
            Call::Register(_) => {
                assert_eq!(path, "/api/user/register");
                Register
            }
        };
        self.observed.send(operation).unwrap();
        self.replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected extra request")
    }
}

fn scenario(
    realm: Realm,
    line: Line,
    steps: impl IntoIterator<Item = (Operation, Outcome)>,
    run: impl FnOnce(Client),
) {
    let route = Route { realm, line };
    let (expected, replies): (Vec<_>, VecDeque<_>) = steps.into_iter().unzip();
    let (observed, calls) = mpsc::channel();
    let wire = Arc::new(Script {
        route,
        caller: thread::current().id(),
        observed,
        replies: Mutex::new(replies),
    });
    run(Client { route, wire });
    // The sender goes away only after the last client, including any worker
    // releasing a late session, has gone away. A missing or extra call fails.
    let wait = Duration::from_secs(5);
    for operation in expected {
        assert_eq!(calls.recv_timeout(wait), Ok(operation));
    }
    assert_eq!(
        calls.recv_timeout(wait),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}

fn submit(client: &Client) -> Result<Login, Failure> {
    let identifier = match client.realm() {
        Xingmang => " Demo ",
        Legacy => " Demo＠example。test ",
    };
    client.login(identifier, PASSWORD, true)
}

fn signed_in(client: &Client) -> Session {
    let Login::Verified(session) = submit(client).unwrap() else {
        panic!("expected a checked session")
    };
    session
}

fn prompt(client: &Client) -> SecondStep {
    let Login::Factor(step) = submit(client).unwrap() else {
        panic!("expected an authenticator prompt")
    };
    step
}

#[test]
fn both_packages_display_only_the_checked_profile_on_the_selected_line() {
    for line in [Primary, Direct] {
        scenario(
            Xingmang,
            line,
            [
                (Password, ok(SIGNED)),
                (User, ok(ME)),
                (Logout, http(204, "")),
            ],
            |client| {
                let session = signed_in(&client);
                assert!(!session.expired());
                assert_eq!(session.profile().name, "checked");
                assert_eq!(session.profile().account.realm(), Xingmang);
                assert!(matches!(
                    session.profile().balance,
                    Balance::Xingmang {
                        remaining: Some(32),
                        ..
                    }
                ));
                assert!(session.sign_out());
            },
        );
        scenario(
            Legacy,
            line,
            [(Password, ok(OLD_SIGNED)), (User, ok(OLD_ME))],
            |client| {
                let session = signed_in(&client);
                assert!(!session.expired());
                assert_eq!(session.profile().name, "checked");
                assert_eq!(session.profile().account.realm(), Legacy);
                assert!(session.profile().balance == Balance::Legacy { amount: 2.5 });
                assert!(session.sign_out());
            },
        );
    }
}

#[test]
fn failed_self_check_closes_only_the_issued_session_and_preserves_the_cause() {
    for (outcome, failure) in [
        (ok(OTHER), Failure::SessionLost),
        (Err(Failure::Timeout), Failure::Timeout),
    ] {
        scenario(
            Xingmang,
            Direct,
            [
                (Password, ok(SIGNED)),
                (User, outcome),
                (Logout, Err(Failure::Network)),
            ],
            |client| {
                assert_eq!(submit(&client).err(), Some(failure));
            },
        );
    }
    scenario(
        Legacy,
        Primary,
        [(Password, ok(OLD_SIGNED)), (User, Err(Failure::Timeout))],
        |client| {
            assert_eq!(submit(&client).err(), Some(Failure::Timeout));
        },
    );
}

#[test]
fn consent_and_realm_checks_precede_any_exchange() {
    for realm in [Xingmang, Legacy] {
        scenario(realm, Primary, [], |client| {
            assert_eq!(
                client.login(EMAIL, PASSWORD, false).err(),
                Some(Failure::InvalidIdentifier)
            );
            assert_eq!(
                client.login(EMAIL, "", true).err(),
                Some(Failure::MissingLogin)
            );
            if realm == Legacy {
                assert_eq!(
                    client.login("Demo", PASSWORD, true).err(),
                    Some(Failure::EmailOnly)
                );
            }
            let other = if realm == Legacy { Xingmang } else { Legacy };
            let foreign = Bearer {
                account: AccountId::new(other, 7).unwrap(),
                token: Zeroizing::new("demo-foreign".to_owned()),
                expires_at_ms: None,
            };
            for call in [Call::User(&foreign), Call::Logout(&foreign)] {
                assert_eq!(client.request(call).err(), Some(Failure::WrongRealm));
            }
        });
    }
}

#[test]
fn transient_factor_errors_keep_one_deadline_and_success_consumes_the_flow() {
    scenario(
        Xingmang,
        Direct,
        [
            (Password, ok(CHALLENGE)),
            (Otp, ok(r#"{"success":false,"message":"incorrect code"}"#)),
            (Otp, http(429, "")),
            (Otp, Err(Failure::Timeout)),
            (Backup, ok(SIGNED)),
            (User, ok(ME)),
            (Logout, ok(SUCCESS)),
        ],
        |client| {
            let mut step = prompt(&client);
            let deadline = step.deadline;
            assert_eq!(
                step.verify("000", false).err(),
                Some(Failure::InvalidFactor)
            );
            assert_eq!(step.verify(" ", true).err(), Some(Failure::InvalidBackup));
            for failure in [
                Failure::IncorrectFactor,
                Failure::RateLimited,
                Failure::Timeout,
            ] {
                assert_eq!(step.verify("１２３-456", false).err(), Some(failure));
                assert!(!step.expired());
                assert_eq!(step.deadline, deadline);
            }
            let session = step.verify(" Backup-ABC ", true).unwrap();
            assert_eq!(session.profile().name, "checked");
            assert!(step.expired());
            assert_eq!(
                step.verify("123456", false).err(),
                Some(Failure::FactorExpired)
            );
            assert!(session.sign_out());
        },
    );
}

#[test]
fn either_clock_can_expire_a_prompt_before_the_next_call() {
    for monotonic in [true, false] {
        scenario(Xingmang, Primary, [(Password, ok(CHALLENGE))], |client| {
            let mut step = prompt(&client);
            if monotonic {
                step.deadline = Instant::now();
            } else {
                step.challenge.as_mut().unwrap().expires_at_ms = 0;
            }
            assert!(step.expired());
            assert_eq!(
                step.verify("123456", false).err(),
                Some(Failure::FactorExpired)
            );
            assert!(step.challenge.is_none());
        });
    }
}

#[test]
fn terminal_factor_errors_never_repeat_verification_or_issue_a_session() {
    for (result, expected) in [
        (http(401, ""), Failure::FactorExpired),
        (http(403, ""), Failure::Restricted),
        (http(409, LIMIT), Failure::SessionLimit),
        (http(429, ISSUANCE), Failure::IssuanceLimit),
        (ok(CHALLENGE), Failure::WebsiteRequired),
    ] {
        scenario(
            Xingmang,
            Primary,
            [(Password, ok(CHALLENGE)), (Otp, result)],
            |client| {
                let mut step = prompt(&client);
                assert_eq!(step.verify("123456", false).err(), Some(expected));
                assert!(step.expired());
                assert_eq!(
                    step.verify("123456", false).err(),
                    Some(Failure::FactorExpired)
                );
            },
        );
    }
}

#[test]
fn a_completed_factor_cannot_be_replayed_after_the_self_check_fails() {
    scenario(
        Xingmang,
        Direct,
        [
            (Password, ok(CHALLENGE)),
            (Otp, ok(SIGNED)),
            (User, ok(OTHER)),
            (Logout, ok(SUCCESS)),
        ],
        |client| {
            let mut step = prompt(&client);
            assert_eq!(
                step.verify("123456", false).err(),
                Some(Failure::SessionLost)
            );
            assert_eq!(
                step.verify("123456", false).err(),
                Some(Failure::FactorExpired)
            );
        },
    );
}

#[test]
fn password_limits_are_bound_to_status_and_realm_and_never_auto_retry() {
    for (realm, result, expected) in [
        (Xingmang, http(409, LIMIT), Failure::SessionLimit),
        (Xingmang, http(429, ISSUANCE), Failure::IssuanceLimit),
        (Xingmang, http(429, LIMIT), Failure::RateLimited),
        (Xingmang, http(429, ""), Failure::RateLimited),
        (Xingmang, http(409, ISSUANCE), Failure::Network),
        (Legacy, http(409, LIMIT), Failure::Network),
        (Legacy, http(429, ISSUANCE), Failure::RateLimited),
        (Legacy, Err(Failure::Timeout), Failure::Timeout),
        (Xingmang, http(307, SIGNED), Failure::Network),
    ] {
        scenario(realm, Direct, [(Password, result)], |client| {
            assert_eq!(submit(&client).err(), Some(expected));
        });
    }
}

#[test]
fn only_transient_refresh_failures_leave_the_session_usable() {
    let update = r#"{"success":true,"data":{"id":7,"username":"updated"}}"#;
    for (result, expected) in [
        (http(401, ""), Failure::SessionLost),
        (http(403, ""), Failure::Restricted),
        (ok(OTHER), Failure::SessionLost),
    ] {
        scenario(
            Xingmang,
            Direct,
            [
                (Password, ok(SIGNED)),
                (User, ok(ME)),
                (User, Err(Failure::Timeout)),
                (User, ok(update)),
                (User, result),
                (Logout, Err(Failure::Timeout)),
            ],
            |client| {
                let mut session = signed_in(&client);
                assert_eq!(session.refresh_profile(), Err(Failure::Timeout));
                assert!(!session.expired());
                assert_eq!(session.profile().name, "checked");
                session.refresh_profile().unwrap();
                assert_eq!(session.profile().name, "updated");
                assert_eq!(session.refresh_profile(), Err(expected));
                assert_eq!(session.profile().name, "updated");
                assert!(session.expired());
                assert_eq!(session.refresh_profile(), Err(Failure::SessionLost));
            },
        );
    }
}

#[test]
fn locally_expired_sessions_cannot_query_a_profile() {
    scenario(
        Xingmang,
        Primary,
        [
            (Password, ok(SIGNED)),
            (User, ok(ME)),
            (Logout, ok(SUCCESS)),
        ],
        |client| {
            let mut session = signed_in(&client);
            Arc::get_mut(session.auth.as_mut().unwrap())
                .unwrap()
                .expires_at_ms = Some(u64::MAX);
            assert!(session.remaining().unwrap() > std::time::Duration::from_secs(60));
            Arc::get_mut(session.auth.as_mut().unwrap())
                .unwrap()
                .expires_at_ms = Some(0);
            assert_eq!(session.remaining(), Some(std::time::Duration::ZERO));
            assert!(session.expired());
            assert_eq!(session.refresh_profile(), Err(Failure::SessionLost));
            assert!(session.auth.is_none());
        },
    );
    scenario(
        Legacy,
        Direct,
        [
            (Password, ok(OLD_SIGNED)),
            (User, ok(OLD_ME)),
            (User, http(401, "")),
        ],
        |client| {
            let mut session = signed_in(&client);
            assert_eq!(session.refresh_profile(), Err(Failure::SessionLost));
            assert!(session.expired());
            assert_eq!(session.refresh_profile(), Err(Failure::SessionLost));
            assert!(session.sign_out());
        },
    );
}

fn form() -> Signup<'static> {
    Signup {
        email: EMAIL,
        username: "Demo",
        password: PASSWORD,
        verification_code: "001234",
        invite: "",
        agreed: true,
    }
}

const OPEN: RegistrationPolicy = RegistrationPolicy {
    registration: true,
    password_registration: true,
    browser_check: false,
    email_verification: true,
};

#[test]
fn registering_requires_consent_and_never_starts_an_implicit_login() {
    let enabled = r#"{"success":true,"data":{"register_enabled":true,"password_register_enabled":true,"email_verification":true}}"#;
    scenario(
        Xingmang,
        Direct,
        [
            (Status, ok(enabled)),
            (Mail, ok(SUCCESS)),
            (Register, ok(SIGNED)),
        ],
        |client| {
            let policy = client.registration_status().unwrap();
            assert_eq!(policy, OPEN);
            client.send_code(EMAIL, policy).unwrap();
            let pending = Signup {
                agreed: false,
                ..form()
            };
            assert_eq!(
                client.signup(&pending, policy, true),
                Err(Failure::InvalidIdentifier)
            );
            client.signup(&form(), policy, true).unwrap();
        },
    );
}

#[test]
fn ambiguous_delivery_and_creation_failures_are_not_replayed() {
    scenario(
        Xingmang,
        Primary,
        [
            (Mail, Err(Failure::Timeout)),
            (Register, Err(Failure::Network)),
        ],
        |client| {
            assert_eq!(client.send_code(EMAIL, OPEN), Err(Failure::Timeout));
            assert_eq!(client.signup(&form(), OPEN, true), Err(Failure::Network));
        },
    );
}

#[test]
fn legacy_package_cannot_initiate_registration_even_with_an_open_policy() {
    for line in [Primary, Direct] {
        scenario(Legacy, line, [], |client| {
            assert_eq!(client.registration_status(), Err(Failure::WrongRealm));
            assert_eq!(client.send_code(EMAIL, OPEN), Err(Failure::WrongRealm));
            assert_eq!(client.signup(&form(), OPEN, true), Err(Failure::WrongRealm));
            assert_eq!(
                client.request(Call::Verify(Body::new(vec![1]))).err(),
                Some(Failure::WrongRealm)
            );
        });
    }
}

#[test]
fn legal_documents_are_anonymous_on_the_public_origin_and_do_not_rebind_login() {
    let terms = r#"{"success":true,"data":" terms "}"#;
    let privacy = r#"{"success":true,"data":"privacy"}"#;
    for realm in [Xingmang, Legacy] {
        for line in [Primary, Direct] {
            scenario(
                realm,
                line,
                [
                    (Terms, ok(terms)),
                    (Privacy, ok(privacy)),
                    (Password, http(401, "")),
                ],
                |client| {
                    assert_eq!(client.legal(Legal::Terms).unwrap(), "terms");
                    assert_eq!(client.legal(Legal::Privacy).unwrap(), "privacy");
                    assert_eq!(submit(&client).err(), Some(Failure::Credentials));
                },
            );
            for kind in [Legal::Terms, Legal::Privacy] {
                let allowed = if realm == Xingmang && line == Primary {
                    Ok(())
                } else {
                    Err(Failure::WrongRealm)
                };
                assert_eq!(Call::Legal(kind).validate(Route { realm, line }), allowed);
            }
        }
    }
}

#[test]
fn oversized_and_redirected_documents_are_rejected_without_a_second_request() {
    let oversized = format!(r#"{{"success":true,"data":"{}"}}"#, "a".repeat(512 * 1024));
    for result in [
        http(302, r#"{"success":true,"data":"other"}"#),
        ok(&oversized),
    ] {
        scenario(Legacy, Direct, [(Terms, result)], |client| {
            assert_eq!(client.legal(Legal::Terms), Err(Failure::Network));
        });
    }
}

#[test]
fn explicit_sign_out_does_not_schedule_a_second_attempt_on_drop() {
    for result in [
        Err(Failure::Timeout),
        ok(r#"{"success":false}"#),
        http(500, SUCCESS),
    ] {
        scenario(
            Xingmang,
            Primary,
            [(Password, ok(SIGNED)), (User, ok(ME)), (Logout, result)],
            |client| {
                assert!(!signed_in(&client).sign_out());
            },
        );
    }
}

#[test]
fn discarded_result_releases_its_own_session_on_a_worker_and_never_logs_out_legacy() {
    let late = r#"{"success":true,"data":{"user":{"id":7,"username":"initial"},"access_token":"demo-late"}}"#;
    scenario(
        Xingmang,
        Direct,
        [
            (Password, ok(late)),
            (LateUser, ok(ME)),
            (Password, ok(SIGNED)),
            (User, ok(ME)),
            (Logout, ok(SUCCESS)),
            (LateLogout, ok(SUCCESS)),
        ],
        |client| {
            let discarded = signed_in(&client);
            let current = signed_in(&client);
            assert!(current.sign_out());
            drop(discarded);
        },
    );
    scenario(
        Legacy,
        Direct,
        [(Password, ok(OLD_SIGNED)), (User, ok(OLD_ME))],
        |client| {
            drop(signed_in(&client));
        },
    );
}

#[test]
fn sample_clients_support_both_offline_entry_points() {
    let xm = Client::sample(Xingmang);
    let old = Client::sample(Legacy);
    let mut step = prompt(&xm);
    let current = step.verify("123456", false).unwrap();
    let history = signed_in(&old);
    assert_eq!(current.profile().account.realm(), Xingmang);
    assert_eq!(history.profile().account.realm(), Legacy);
    assert_ne!(current.profile().account, history.profile().account);
    assert!(current.sign_out());
    assert!(history.sign_out());
}
