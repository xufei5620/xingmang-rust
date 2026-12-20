use xingmang_route_policy::{
    Action::{self, *},
    Decision,
    Endpoint::*,
    Issue,
    Line::{self, *},
    MediaType::{Html, Json},
    Operation::{self, *},
    Outcome::{self, *},
    PathMemory,
    Preference::{Auto, Fixed},
    Realm::{self, *},
    Report, Route, Routes, Unsent as Cause,
};

const OK: Outcome = Response {
    status: 200,
    media: Json,
};
const PAGE: Outcome = Response {
    status: 200,
    media: Html,
};
const BLOCKED: Outcome = Response {
    status: 404,
    media: Html,
};
const GATEWAY: Outcome = Response {
    status: 503,
    media: Html,
};
const REDIRECT: Outcome = Response {
    status: 302,
    media: Html,
};
const AT: u64 = 1_000;

fn route(realm: Realm, line: Line) -> Route {
    Route {
        realm,
        line,
        preference: Auto,
        settled: true,
    }
}

fn send(line: Line) -> Action {
    Send {
        line,
        cancel_first: false,
    }
}

#[test]
fn method_classification_defaults_to_non_replayable_writes_and_recognizes_streams() {
    for method in ["GET", "head", "OPTIONS"] {
        assert_eq!(Operation::from_method(method, false), Read);
        assert_eq!(Operation::from_method(method, true), StreamingBody);
    }
    for method in ["POST", "PUT", "DELETE", "PATCH", "UNKNOWN", ""] {
        assert_eq!(Operation::from_method(method, false), Write);
        assert_eq!(Operation::from_method(method, true), StreamingBody);
    }
}

#[test]
fn reads_retry_once_on_the_opposite_line_without_switching_the_realm() {
    for realm in [Xingmang, Legacy] {
        for first in [Primary, Direct] {
            for failure in [
                ConnectionLost,
                NoAnswer,
                PAGE,
                REDIRECT,
                GATEWAY,
                Unsent(Cause::NameResolution),
            ] {
                let mut paths = PathMemory::default();
                let mut req = paths.begin(route(realm, first), Other(1), Read, AT);
                assert_eq!(req.first_line(), first);
                let retry = req.observe(&mut paths, first, failure, AT);
                assert_eq!(retry.action, send(first.other()));
                let report = retry.report.unwrap();
                assert_eq!((report.realm, report.line), (realm, first));
                assert_eq!(req.poll(AT + 5_000), Decision::default());
                assert_eq!(
                    req.observe(&mut paths, first, OK, AT + 1),
                    Decision::default()
                );
                let result = req.observe(&mut paths, first.other(), ConnectionLost, AT + 2);
                assert_eq!(result.action, Finish(first.other()));
                assert_eq!(result.report, None);
                assert_eq!(
                    req.observe(&mut paths, first.other(), OK, AT + 3),
                    Decision::default()
                );
            }
        }
    }
}

#[test]
fn service_rejections_and_non_route_errors_are_terminal_without_health_reports() {
    let mut paths = PathMemory::default();
    for operation in [Read, Write] {
        for status in [400, 401, 403, 404, 413, 429, 500, 502, 503, 504] {
            let mut req = paths.begin(route(Xingmang, Direct), Other(1), operation, AT);
            let result = req.observe(
                &mut paths,
                Direct,
                Response {
                    status,
                    media: Json,
                },
                AT,
            );
            assert_eq!(
                result,
                Decision {
                    action: Finish(Direct),
                    report: None
                }
            );
        }
        let mut req = paths.begin(route(Legacy, Primary), Other(1), operation, AT);
        assert_eq!(
            req.observe(&mut paths, Primary, OtherError, AT),
            Decision {
                action: Finish(Primary),
                report: None
            }
        );
    }
}

#[test]
fn writes_and_get_mail_never_race_or_replay_a_possibly_delivered_operation() {
    for (endpoint, kind) in [
        (Other(1), Write),
        (SendVerification, Read),
        (SendPasswordReset, Read),
    ] {
        for failure in [ConnectionLost, NoAnswer, GATEWAY, PAGE] {
            let mut paths = PathMemory::default();
            let mut req = paths.begin(route(Xingmang, Direct), endpoint, kind, AT);
            assert_eq!(req.hedge_deadline(), None);
            assert_eq!(req.poll(AT + 10_000), Decision::default());
            assert_eq!(
                req.route_changed(route(Xingmang, Primary)),
                Decision::default()
            );
            let result = req.observe(&mut paths, Direct, failure, AT + 10_001);
            assert_eq!(result.action, Finish(Direct));
            assert!(result.report.is_some());
            assert_eq!(
                req.observe(
                    &mut paths,
                    Direct,
                    Unsent(Cause::ConnectionRefused),
                    AT + 10_002
                ),
                Decision::default()
            );
        }
    }
}

#[test]
fn confirmed_pre_delivery_failures_allow_exactly_one_write_retry() {
    for (endpoint, kind) in [
        (Other(1), Write),
        (SendVerification, Read),
        (SendPasswordReset, Read),
    ] {
        for failure in [
            Unsent(Cause::NameResolution),
            Unsent(Cause::ConnectionRefused),
            Unsent(Cause::ConnectionTimeout),
            Unsent(Cause::CertificateRejected),
            Unsent(Cause::Unreachable),
            BLOCKED,
            REDIRECT,
            OpaqueRedirect,
        ] {
            let mut paths = PathMemory::default();
            let mut req = paths.begin(route(Xingmang, Direct), endpoint, kind, AT);
            let retry = req.observe(&mut paths, Direct, failure, AT);
            assert_eq!(retry.action, send(Primary));
            assert_eq!(retry.report.is_none(), failure == BLOCKED);
            let result = req.observe(&mut paths, Primary, Unsent(Cause::NameResolution), AT + 1);
            assert_eq!(result.action, Finish(Primary));
            assert_eq!(req.poll(AT + 5_000), Decision::default());
        }
    }
}

#[test]
fn fixed_preferences_and_streams_bypass_all_retry_and_reporting() {
    let mut paths = PathMemory::default();
    for line in [Primary, Direct] {
        for (preference, kind) in [
            (Fixed(line), Read),
            (Fixed(line), Write),
            (Auto, StreamingBody),
        ] {
            let mut req = paths.begin(
                Route {
                    preference,
                    ..route(Legacy, line)
                },
                Other(1),
                kind,
                AT,
            );
            assert_eq!(req.hedge_deadline(), None);
            assert_eq!(
                req.route_changed(route(Legacy, line.other())),
                Decision::default()
            );
            assert_eq!(
                req.observe(&mut paths, line, Unsent(Cause::NameResolution), AT),
                Decision {
                    action: Finish(line),
                    report: None
                }
            );
            assert!(req.body_interrupted().is_none());
        }
    }
}

#[test]
fn hedging_waits_four_seconds_sends_once_and_selects_the_actual_winner() {
    for winner in [Direct, Primary] {
        let mut paths = PathMemory::default();
        let mut req = paths.begin(route(Xingmang, Direct), Other(1), Read, AT);
        assert_eq!(req.hedge_deadline(), Some(AT + 4_000));
        assert_eq!(req.poll(AT + 3_999).action, Wait);
        assert_eq!(req.poll(AT + 4_000).action, send(Primary));
        assert_eq!(req.poll(AT + 4_001).action, Wait);
        let result = req.observe(&mut paths, winner, OK, AT + 4_002);
        assert_eq!(result.action, Finish(winner));
        assert_eq!(
            result.report,
            (winner == Primary).then_some(Report {
                realm: Xingmang,
                line: Direct,
                issue: Issue::NoAnswer
            })
        );
        assert_eq!(
            req.observe(&mut paths, winner.other(), OK, AT + 4_003),
            Decision::default()
        );
    }
}

#[test]
fn unusable_hedged_responses_leave_the_original_request_running() {
    for bad in [GATEWAY, PAGE, ConnectionLost, NoAnswer, REDIRECT] {
        for (original, served) in [(OK, Direct), (ConnectionLost, Primary)] {
            let mut paths = PathMemory::default();
            let mut req = paths.begin(route(Xingmang, Direct), Other(1), Read, AT);
            assert_eq!(req.poll(AT + 4_000).action, send(Primary));
            assert_eq!(
                req.observe(&mut paths, Primary, bad, AT + 4_100),
                Decision::default()
            );
            assert_eq!(
                req.observe(&mut paths, Direct, original, AT + 4_200).action,
                Finish(served)
            );
        }
    }
}

#[test]
fn a_blocked_direct_fallback_preserves_the_original_failure_in_both_orders() {
    for blocked_first in [false, true] {
        let mut paths = PathMemory::default();
        let mut req = paths.begin(route(Legacy, Primary), Other(3), Read, AT);
        assert_eq!(req.poll(AT + 4_000).action, send(Direct));
        let order = if blocked_first {
            [(Direct, BLOCKED), (Primary, GATEWAY)]
        } else {
            [(Primary, GATEWAY), (Direct, BLOCKED)]
        };
        assert_eq!(
            req.observe(&mut paths, order[0].0, order[0].1, AT + 4_100)
                .action,
            Wait
        );
        assert_eq!(
            req.observe(&mut paths, order[1].0, order[1].1, AT + 4_200)
                .action,
            Finish(Primary)
        );
        assert_eq!(
            paths
                .begin(route(Legacy, Direct), Other(3), Read, AT + 4_300)
                .first_line(),
            Primary
        );
    }
}

#[test]
fn header_handover_never_replays_partial_output_and_cancellation_is_not_an_interruption() {
    for operation in [Read, Write] {
        let mut paths = PathMemory::default();
        let mut req = paths.begin(route(Xingmang, Direct), Other(1), operation, AT);
        assert_eq!(
            req.observe(&mut paths, Direct, OK, AT).action,
            Finish(Direct)
        );
        assert_eq!(req.poll(AT + 9_000), Decision::default());
        assert_eq!(req.body_interrupted().unwrap().issue, Issue::Body);
        assert_eq!(req.body_interrupted(), None);
        let mut cancelled = paths.begin(route(Xingmang, Direct), Other(1), operation, AT);
        cancelled.observe(&mut paths, Direct, OK, AT);
        assert_eq!(cancelled.cancel(true), Decision::default());
        assert_eq!(cancelled.body_interrupted(), None);
    }
}

#[test]
fn cancellation_before_headers_only_reports_a_known_deadline() {
    for deadline in [true, false] {
        let mut paths = PathMemory::default();
        let mut req = paths.begin(route(Xingmang, Direct), Other(1), Read, AT);
        req.poll(AT + 4_000);
        let decision = req.cancel(deadline);
        assert_eq!(decision.action, Cancel);
        assert_eq!(
            decision.report.map(|r| r.issue),
            deadline.then_some(Issue::NoAnswer)
        );
        assert_eq!(
            req.observe(&mut paths, Primary, OK, AT + 4_100),
            Decision::default()
        );
        assert_eq!(
            req.observe(&mut paths, Direct, OK, AT + 4_100),
            Decision::default()
        );
    }
}

#[test]
fn route_changes_retarget_a_pending_read_only_once_and_only_in_its_own_realm() {
    for hedged in [true, false] {
        let mut paths = PathMemory::default();
        let mut req = paths.begin(route(Legacy, Primary), Other(1), Read, AT);
        assert_eq!(
            req.route_changed(route(Xingmang, Direct)),
            Decision::default()
        );
        if hedged {
            assert_eq!(req.poll(AT + 4_000).action, send(Direct));
        }
        let changed = req.route_changed(route(Legacy, Direct));
        assert_eq!(
            changed.action,
            if hedged {
                CancelFirst
            } else {
                Send {
                    line: Direct,
                    cancel_first: true,
                }
            }
        );
        assert_eq!(changed.report, None);
        assert_eq!(
            req.route_changed(route(Legacy, Direct)),
            Decision::default()
        );
        assert_eq!(
            req.observe(&mut paths, Primary, OK, AT + 4_100),
            Decision::default()
        );
        assert_eq!(
            req.observe(&mut paths, Direct, OK, AT + 4_200).action,
            Finish(Direct)
        );
    }
}

#[test]
fn video_redirects_are_expected_and_notices_can_retry_without_reporting() {
    let mut paths = PathMemory::default();
    let mut video = paths.begin(route(Xingmang, Direct), VideoContent(1), Read, AT);
    assert_eq!(
        video.observe(&mut paths, Direct, REDIRECT, AT),
        Decision {
            action: Finish(Direct),
            report: None
        }
    );
    for endpoint in [Notice, Other(2)] {
        let mut req = paths.begin(route(Xingmang, Direct), endpoint, Read, AT);
        if endpoint != Notice {
            req.suppress_reports();
        }
        assert_eq!(
            req.observe(&mut paths, Direct, NoAnswer, AT),
            Decision {
                action: send(Primary),
                report: None
            }
        );
    }
}

#[test]
fn pricing_is_primary_only_on_xingmang_even_when_direct_was_pinned() {
    let mut paths = PathMemory::default();
    for preference in [Auto, Fixed(Direct)] {
        let original = Route {
            preference,
            ..route(Xingmang, Direct)
        };
        let mut req = paths.begin(original, Pricing, Read, AT);
        assert_eq!(req.first_line(), Primary);
        assert_eq!(
            req.observe(&mut paths, Primary, ConnectionLost, AT),
            Decision {
                action: Finish(Primary),
                report: None
            }
        );
        assert_eq!(
            paths.begin(original, Other(2), Read, AT).first_line(),
            Direct
        );
        assert_eq!(
            paths
                .begin(
                    Route {
                        realm: Legacy,
                        ..original
                    },
                    Pricing,
                    Read,
                    AT
                )
                .first_line(),
            Direct
        );
    }
}

#[test]
fn blocked_paths_are_local_to_the_site_and_expire_at_half_an_hour() {
    let mut paths = PathMemory::default();
    let current = route(Xingmang, Direct);
    let mut req = paths.begin(current, Other(1), Write, AT);
    assert_eq!(
        req.observe(&mut paths, Direct, BLOCKED, AT),
        Decision {
            action: send(Primary),
            report: None
        }
    );
    assert_eq!(
        paths.begin(current, Other(2), Read, AT).first_line(),
        Direct
    );
    assert_eq!(
        paths
            .begin(route(Legacy, Direct), Other(1), Read, AT)
            .first_line(),
        Direct
    );
    assert_eq!(
        paths
            .begin(current, Other(1), Read, AT + 1_799_999)
            .first_line(),
        Primary
    );
    assert_eq!(
        paths
            .begin(current, Other(1), Read, AT + 1_800_000)
            .first_line(),
        Direct
    );
}

#[test]
fn blocked_path_memory_is_bounded_and_handles_clock_rollback() {
    let mut paths = PathMemory::default();
    let current = route(Xingmang, Direct);
    for id in 0..65 {
        let mut req = paths.begin(current, Other(id), Read, AT + id);
        req.observe(&mut paths, Direct, BLOCKED, AT + id);
    }
    assert_eq!(
        paths.begin(current, Other(0), Read, AT + 65).first_line(),
        Direct
    );
    assert_eq!(
        paths.begin(current, Other(1), Read, AT + 65).first_line(),
        Primary
    );
    assert_eq!(
        paths.begin(current, Other(1), Read, AT - 1).first_line(),
        Direct
    );
}

#[test]
fn using_a_fallback_for_one_read_only_requests_a_check_of_the_original_line() {
    let mut routes = Routes::default();
    let mut paths = PathMemory::default();
    routes.watch(Xingmang, AT);
    let first = routes.poll(AT)[0];
    routes.observe(first, xingmang_route_policy::Health::Up, AT);
    let mut req = paths.begin(routes.route(Xingmang), Other(1), Read, AT);
    let decision = req.observe(&mut paths, Direct, GATEWAY, AT + 1);
    routes.report(decision.report.unwrap(), AT + 1);
    assert_eq!(
        req.observe(&mut paths, Primary, OK, AT + 2).action,
        Finish(Primary)
    );
    assert_eq!(routes.route(Xingmang).line, Direct);
    let checks = routes.poll(AT + 2);
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].line(), Direct);
}
