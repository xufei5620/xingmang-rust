use xingmang_route_policy::{
    ChangeReason, Conclusions,
    Health::{self, *},
    Hold, Issue,
    Line::{self, *},
    Preference::{self, *},
    Probe,
    Realm::{self, *},
    Recheck, Report, Routes,
};

const START: u64 = 1_000_000;
const MINUTE: u64 = 60_000;

fn one(routes: &mut Routes, at: u64, realm: Realm, line: Line) -> Probe {
    let probes = routes.poll(at);
    assert_eq!(probes.len(), 1, "{probes:?}");
    assert_eq!((probes[0].realm(), probes[0].line()), (realm, line));
    probes[0]
}

fn pair(routes: &mut Routes, at: u64, realm: Realm, current: Line) -> [Probe; 2] {
    let probes: [Probe; 2] = routes.poll(at).try_into().unwrap();
    assert_eq!(probes.map(Probe::realm), [realm; 2]);
    assert_eq!(probes.map(Probe::line), [current, current.other()]);
    probes
}

fn check(routes: &mut Routes, at: u64, realm: Realm, line: Line, result: Health) {
    let probe = one(routes, at, realm, line);
    assert!(routes.observe(probe, result, at));
}

fn both(routes: &mut Routes, at: u64, realm: Realm, line: Line, current: Health, other: Health) {
    let [a, b] = pair(routes, at, realm, line);
    assert!(routes.observe(b, other, at));
    assert!(routes.observe(a, current, at));
}

fn confirmed(realm: Realm) -> Routes {
    let mut routes = Routes::default();
    routes.watch(realm, START);
    if realm == Xingmang {
        both(&mut routes, START, realm, Direct, Up, Up);
    } else {
        check(&mut routes, START, realm, Primary, Up);
    }
    let save = routes.take_save().unwrap();
    routes.finish_save(save, true);
    routes
}

fn backup() -> Routes {
    let mut routes = Routes::default();
    routes.watch(Xingmang, START);
    both(&mut routes, START, Xingmang, Direct, Down, Up);
    assert_eq!(routes.route(Xingmang).line, Primary);
    routes
}

fn report(routes: &mut Routes, realm: Realm, issue: Issue, at: u64) {
    routes.report(
        Report {
            realm,
            line: routes.route(realm).line,
            issue,
        },
        at,
    );
}

#[test]
fn settings_are_strict_and_saving_a_preference_requires_restart() {
    assert_eq!(Preference::parse(None), Some(Auto));
    assert_eq!(Preference::parse(Some("auto")), Some(Auto));
    for line in [Primary, Direct] {
        assert_eq!(Preference::parse(Some(line.name())), Some(Fixed(line)));
        assert_eq!(Fixed(line).name(), line.name());
    }
    for bad in ["", "old", "direct-hk", " primary", "AUTO"] {
        assert_eq!(Preference::parse(Some(bad)), None);
    }
    let running = Routes::default();
    assert!(running.route(Xingmang).restart_required(Fixed(Primary)));
    assert_eq!(running.route(Xingmang).line, Direct);
    let restarted = Routes::new(Fixed(Primary), Auto, Conclusions::default());
    assert!(!restarted.route(Xingmang).restart_required(Fixed(Primary)));
    assert_eq!(restarted.route(Xingmang).line, Primary);
}

#[test]
fn fixed_sites_ignore_every_signal_and_do_not_overwrite_auto_conclusions() {
    let saved = Conclusions::decode(br#"{"version":1,"lines":{"solov":"direct"},"changes":{"solov":{"from":"primary","to":"direct","reason":"recovered","at":123}}}"#);
    let mut routes = Routes::new(Fixed(Primary), Fixed(Direct), saved);
    for realm in [Xingmang, Legacy] {
        routes.watch(realm, START);
        assert!(routes.route(realm).settled);
        assert!(routes.last_change(realm).is_none());
        assert_eq!(routes.hold_direct(realm, START), Hold::Fixed);
        for issue in [
            Issue::NoAnswer,
            Issue::Body,
            Issue::NoAnswer,
            Issue::Network,
        ] {
            report(&mut routes, realm, issue, START);
        }
    }
    for reason in [Recheck::Network, Recheck::Resume, Recheck::Manual] {
        routes.recheck(reason, START);
        assert!(routes.poll(START + MINUTE).is_empty());
    }
    assert_eq!(routes.next_deadline(), None);
    assert!(routes.take_save().is_none());
    assert_eq!(routes.route(Xingmang).tool_line(Direct), Some(Primary));
    assert_eq!(routes.route(Legacy).tool_line(Primary), Some(Direct));
}

#[test]
fn startup_and_tool_routes_are_realm_specific() {
    let mut routes = Routes::default();
    assert_eq!(routes.route(Xingmang).line, Direct);
    assert!(routes.route(Xingmang).settled);
    assert_eq!(routes.route(Xingmang).tool_line(Primary), Some(Primary));
    assert_eq!(routes.route(Xingmang).line, Direct);
    assert_eq!(routes.route(Legacy).line, Primary);
    assert_eq!(routes.route(Legacy).tool_line(Direct), None);
    routes.watch(Legacy, START);
    check(&mut routes, START, Legacy, Primary, Up);
    assert_eq!(routes.route(Legacy).tool_line(Direct), Some(Primary));
    let save = routes.take_save().unwrap();
    assert_eq!(save.snapshot.line(Legacy), Some(Primary));
    assert_eq!(save.snapshot.line(Xingmang), None);
    assert_eq!(
        save.snapshot.last_change(Legacy).unwrap().reason,
        ChangeReason::Startup
    );
}

#[test]
fn new_machine_prefers_direct_in_the_grace_period_regardless_of_completion_order() {
    for direct_first in [false, true] {
        let mut routes = Routes::default();
        routes.watch(Xingmang, START);
        let [direct, primary] = pair(&mut routes, START, Xingmang, Direct);
        if !direct_first {
            assert!(routes.observe(primary, Up, START + 200));
            assert_eq!(routes.next_deadline(), Some(START + 1_500));
            assert!(routes.poll(START + 1_499).is_empty());
        }
        assert!(routes.observe(direct, Up, START + 1_499));
        assert!(!routes.observe(primary, Up, START + 1_500));
        assert_eq!(routes.route(Xingmang).line, Direct);
        assert!(routes.last_change(Xingmang).is_none());
        assert_eq!(
            routes.take_save().unwrap().snapshot.line(Xingmang),
            Some(Direct)
        );
    }
}

#[test]
fn grace_expiry_keeps_the_first_fallback_despite_late_success() {
    for timer_fired in [true, false] {
        let mut routes = Routes::default();
        routes.watch(Xingmang, START);
        let [direct, primary] = pair(&mut routes, START, Xingmang, Direct);
        assert!(routes.observe(primary, Up, START + 10));
        assert!(!routes.observe(primary, Down, START + 20));
        if timer_fired {
            assert!(routes.poll(START + 1_500).is_empty());
        }
        assert!(!routes.observe(direct, Up, START + 1_501));
        assert_eq!(routes.route(Xingmang).line, Primary);
        let change = routes.last_change(Xingmang).unwrap();
        assert_eq!(change.reason, ChangeReason::HealthFailed);
        assert_eq!(change.trigger.as_deref(), Some("first-launch"));
    }
}

#[test]
fn both_unreachable_never_persists_an_unverified_default_and_times_out_silent_probes() {
    let mut routes = Routes::default();
    routes.watch(Xingmang, START);
    let probes = pair(&mut routes, START, Xingmang, Direct);
    assert_eq!(routes.next_deadline(), Some(START + 10_000));
    assert!(routes.poll(START + 10_000).is_empty());
    assert!(!routes.observe(probes[0], Up, START + 10_001));
    let second = START + 10_000 + 5 * MINUTE;
    both(&mut routes, second, Xingmang, Direct, Down, Down);
    assert_eq!(routes.route(Xingmang).line, Direct);
    assert!(routes.take_save().is_none());
    both(&mut routes, second + 5 * MINUTE, Xingmang, Direct, Down, Up);
    assert_eq!(routes.route(Xingmang).line, Primary);
}

#[test]
fn legacy_waits_for_three_failed_primary_probes_then_only_moves_when_backup_works() {
    for other in [Up, Down] {
        let mut routes = Routes::default();
        routes.watch(Legacy, START);
        for i in 0..3 {
            let at = START + i * 15_000;
            assert!(routes.poll(at - 1).is_empty());
            check(&mut routes, at, Legacy, Primary, Down);
            assert_eq!(routes.route(Legacy).tool_line(Direct), None);
        }
        check(&mut routes, START + 30_000, Legacy, Direct, other);
        assert_eq!(
            routes.route(Legacy).tool_line(Primary),
            (other == Up).then_some(Direct)
        );
        assert_eq!(routes.take_save().is_some(), other == Up);
    }
}

#[test]
fn scheduled_failures_are_consecutive_and_require_a_reachable_alternative() {
    for realm in [Xingmang, Legacy] {
        let line = Line::preferred(realm);
        let mut routes = confirmed(realm);
        let first = START + 5 * MINUTE;
        check(&mut routes, first, realm, line, Down);
        check(&mut routes, first + 15_000, realm, line, Up);
        for (i, backup) in [Down, Up].into_iter().enumerate() {
            let at = first + 15_000 + 5 * MINUTE + i as u64 * (30_000 + 5 * MINUTE);
            for step in 0..3 {
                check(&mut routes, at + step * 15_000, realm, line, Down);
                assert_eq!(routes.route(realm).line, line);
            }
            check(&mut routes, at + 30_000, realm, line.other(), backup);
            if backup == Down {
                assert_eq!(routes.route(realm).line, line);
                assert!(routes.take_save().is_none());
            }
        }
        assert_eq!(routes.route(realm).line, line.other());
        let change = routes.last_change(realm).unwrap();
        assert_eq!(change.trigger.as_deref(), Some("scheduled"));
        assert_eq!(change.reason, ChangeReason::HealthFailed);
    }
}

#[test]
fn recovery_needs_six_successes_spanning_ten_minutes_and_restarts_on_failure() {
    let mut routes = backup();
    for i in 1..=12 {
        let at = START + i * 2 * MINUTE;
        assert_eq!(routes.next_deadline(), Some(at));
        assert_eq!(routes.route(Xingmang).line, Primary);
        check(
            &mut routes,
            at,
            Xingmang,
            Direct,
            if i == 6 { Down } else { Up },
        );
    }
    assert_eq!(routes.route(Xingmang).line, Direct);
    assert_eq!(
        routes.last_change(Xingmang).unwrap().reason,
        ChangeReason::Recovered
    );
}

#[test]
fn restart_checks_both_and_only_counts_startup_toward_recovery() {
    let saved = backup().take_save().unwrap().snapshot;
    let mut routes = Routes::new(Auto, Auto, saved);
    routes.watch(Xingmang, START);
    both(&mut routes, START, Xingmang, Primary, Up, Up);
    for i in 1..=5 {
        let at = START + i * 2 * MINUTE;
        routes.recheck(Recheck::Manual, at - 1);
        both(&mut routes, at - 1, Xingmang, Primary, Up, Up);
        assert_eq!(routes.route(Xingmang).line, Primary);
        check(&mut routes, at, Xingmang, Direct, Up);
    }
    assert_eq!(routes.route(Xingmang).line, Direct);
}

#[test]
fn failing_backup_is_rechecked_after_the_switch_gap_without_a_ten_minute_wait() {
    let mut routes = backup();
    report(&mut routes, Xingmang, Issue::Network, START + 1);
    both(&mut routes, START + 1, Xingmang, Primary, Down, Up);
    check(&mut routes, START + 4_001, Xingmang, Primary, Down);
    assert_eq!(routes.next_deadline(), Some(START + 5 * MINUTE));
    let due = START + 5 * MINUTE;
    both(&mut routes, due, Xingmang, Primary, Down, Up);
    check(&mut routes, due + 4_000, Xingmang, Primary, Down);
    assert_eq!(routes.route(Xingmang).line, Direct);
    assert_eq!(
        routes.last_change(Xingmang).unwrap().reason,
        ChangeReason::LineDown
    );
}

#[test]
fn clock_rollback_rebases_the_switch_gap_once() {
    let mut routes = backup();
    let earlier = START - MINUTE;
    routes.recheck(Recheck::Manual, earlier);
    both(&mut routes, earlier, Xingmang, Primary, Down, Up);
    check(&mut routes, earlier + 4_000, Xingmang, Primary, Down);
    assert_eq!(routes.next_deadline(), Some(earlier + 4_000 + 5 * MINUTE));
}

#[test]
fn rechecks_coalesce_after_network_changes_and_invalidate_old_results() {
    let mut routes = confirmed(Xingmang);
    routes.recheck(Recheck::Manual, START + 1);
    let old = pair(&mut routes, START + 1, Xingmang, Direct);
    routes.recheck(Recheck::Resume, START + 2);
    routes.recheck(Recheck::Network, START + 500);
    assert!(!routes.observe(old[0], Down, START + 600));
    assert!(routes.poll(START + 8_499).is_empty());
    both(&mut routes, START + 8_500, Xingmang, Direct, Down, Up);
    assert!(routes.poll(START + 12_499).is_empty());
    check(&mut routes, START + 12_500, Xingmang, Direct, Down);
    assert_eq!(routes.route(Xingmang).line, Primary);
    assert_eq!(
        routes.last_change(Xingmang).unwrap().trigger.as_deref(),
        Some("network")
    );
}

#[test]
fn confirmation_distinguishes_network_uncertainty_from_a_second_failure() {
    for (confirmation, expected) in [(Up, Direct), (Uncertain, Direct), (Down, Primary)] {
        let mut routes = confirmed(Xingmang);
        routes.recheck(Recheck::Manual, START);
        both(&mut routes, START, Xingmang, Direct, Uncertain, Up);
        check(&mut routes, START + 4_000, Xingmang, Direct, confirmation);
        assert_eq!(routes.route(Xingmang).line, expected);
    }
}

#[test]
fn resume_resets_recovery_and_cannot_fast_forward_by_time_alone() {
    let mut routes = backup();
    for i in 1..=5 {
        check(&mut routes, START + i * 2 * MINUTE, Xingmang, Direct, Up);
    }
    let wake = START + 24 * 60 * MINUTE;
    routes.recheck(Recheck::Resume, wake);
    both(&mut routes, wake + 8_000, Xingmang, Primary, Up, Up);
    check(&mut routes, wake + 8_000 + 2 * MINUTE, Xingmang, Direct, Up);
    assert_eq!(routes.route(Xingmang).line, Primary);
}

#[test]
fn manual_recheck_queues_once_behind_an_active_probe_and_can_replace_retry_wait() {
    let mut routes = Routes::default();
    routes.watch(Legacy, START);
    let first = one(&mut routes, START, Legacy, Primary);
    routes.recheck(Recheck::Manual, START + 1);
    routes.recheck(Recheck::Manual, START + 2);
    assert!(routes.poll(START + 2).is_empty());
    assert!(routes.observe(first, Down, START + 3));
    both(&mut routes, START + 3, Legacy, Primary, Up, Down);
    assert!(routes.route(Legacy).settled);
    assert!(routes.poll(START + 4).is_empty());
    report(&mut routes, Legacy, Issue::Network, START + 5);
    check(&mut routes, START + 5, Legacy, Primary, Down);
    routes.recheck(Recheck::Manual, START + 6);
    both(&mut routes, START + 6, Legacy, Primary, Up, Up);
}

#[test]
fn only_enabled_sites_are_watched_and_late_activation_is_idempotent() {
    let mut routes = Routes::default();
    routes.watch(Xingmang, START);
    both(&mut routes, START, Xingmang, Direct, Up, Down);
    routes.recheck(Recheck::Network, START);
    both(&mut routes, START + 8_000, Xingmang, Direct, Up, Up);
    routes.recheck(Recheck::Manual, START + 9_000);
    both(&mut routes, START + 9_000, Xingmang, Direct, Up, Up);
    assert!(!routes.route(Legacy).settled);
    routes.watch(Legacy, START + 10_000);
    routes.watch(Legacy, START + 10_001);
    check(&mut routes, START + 10_001, Legacy, Primary, Up);
    routes.watch(Legacy, START + 10_002);
    assert!(routes.poll(START + 10_002).is_empty());
}

#[test]
fn only_broken_bodies_and_missing_answers_count_even_when_health_is_good() {
    for realm in [Xingmang, Legacy] {
        let mut routes = confirmed(realm);
        let line = Line::preferred(realm);
        let at = START + 5 * MINUTE;
        report(&mut routes, realm, Issue::NoAnswer, at);
        check(&mut routes, at, realm, line, Up);
        for issue in [
            Issue::Network,
            Issue::Gateway,
            Issue::Intercepted,
            Issue::Body,
        ] {
            report(&mut routes, realm, issue, at + 1);
            assert!(routes.poll(at + 1).is_empty());
        }
        report(&mut routes, realm, Issue::NoAnswer, at + 2);
        check(&mut routes, at + 2, realm, line.other(), Up);
        assert_eq!(routes.route(realm).line, line.other());
        assert_eq!(
            routes.last_change(realm).unwrap().trigger.as_deref(),
            Some("request-failures")
        );
        routes.report(
            Report {
                realm,
                line,
                issue: Issue::Body,
            },
            at + MINUTE,
        );
        assert!(routes.poll(at + MINUTE).is_empty());
    }
}

#[test]
fn interruption_window_excludes_exactly_five_minutes_and_resets_after_backup_failure() {
    let mut routes = confirmed(Xingmang);
    report(&mut routes, Xingmang, Issue::Body, START);
    check(&mut routes, START, Xingmang, Direct, Up);
    let at = START + 5 * MINUTE;
    report(&mut routes, Xingmang, Issue::Body, at);
    check(&mut routes, at, Xingmang, Direct, Up);
    report(&mut routes, Xingmang, Issue::NoAnswer, at + 1);
    assert!(routes.poll(at + 1).is_empty());
    report(&mut routes, Xingmang, Issue::Body, at + 2);
    check(&mut routes, at + 2, Xingmang, Primary, Down);
    assert_eq!(routes.route(Xingmang).line, Direct);
    report(&mut routes, Xingmang, Issue::Body, at + 3);
    assert!(routes.poll(at + 3).is_empty());
}

#[test]
fn request_bursts_wait_for_the_active_check_and_can_preempt_the_retry_gap() {
    let mut routes = confirmed(Xingmang);
    report(&mut routes, Xingmang, Issue::Body, START);
    let first = one(&mut routes, START, Xingmang, Direct);
    for delta in 1..=3 {
        report(&mut routes, Xingmang, Issue::NoAnswer, START + delta);
        assert!(routes.poll(START + delta).is_empty());
    }
    assert!(routes.observe(first, Down, START + 4));
    report(&mut routes, Xingmang, Issue::Body, START + 5);
    check(&mut routes, START + 5, Xingmang, Primary, Up);
    assert_eq!(routes.route(Xingmang).line, Primary);
}

#[test]
fn payload_hold_survives_restart_but_does_not_keep_a_dead_line() {
    let mut routes = confirmed(Legacy);
    let Hold::Check(probe) = routes.hold_direct(Legacy, START + 1) else {
        panic!()
    };
    assert_eq!(routes.hold_direct(Legacy, START + 2), Hold::Pending);
    assert!(routes.observe(probe, Up, START + 3));
    assert_eq!(routes.route(Legacy).line, Direct);
    assert_eq!(
        routes.last_change(Legacy).unwrap().reason,
        ChangeReason::PayloadTooLarge
    );
    assert_eq!(routes.hold_direct(Legacy, START + 4), Hold::AlreadyDirect);
    let cache = routes.take_save().unwrap().snapshot.encode();
    let mut restored = Routes::new(Auto, Auto, Conclusions::decode(&cache));
    restored.watch(Legacy, START + MINUTE);
    both(&mut restored, START + MINUTE, Legacy, Direct, Up, Up);
    assert_eq!(restored.next_deadline(), Some(START + 4 + 24 * 60 * MINUTE));
    restored.recheck(Recheck::Manual, START + 2 * MINUTE);
    both(&mut restored, START + 2 * MINUTE, Legacy, Direct, Down, Up);
    check(
        &mut restored,
        START + 2 * MINUTE + 4_000,
        Legacy,
        Direct,
        Down,
    );
    assert_eq!(restored.route(Legacy).line, Primary);
    let bytes = restored.take_save().unwrap().snapshot.encode();
    assert!(!String::from_utf8(bytes).unwrap().contains("holds"));
}

#[test]
fn failed_payload_probe_never_forces_an_unverified_switch() {
    let mut routes = confirmed(Legacy);
    let Hold::Check(probe) = routes.hold_direct(Legacy, START) else {
        panic!()
    };
    assert!(routes.observe(probe, Down, START + 1));
    assert_eq!(routes.route(Legacy).line, Primary);
    assert!(routes.take_save().is_none());
}

#[test]
fn a_failed_request_can_expedite_unconfirmed_startup_but_not_network_settling() {
    let mut routes = Routes::default();
    routes.watch(Xingmang, START);
    both(&mut routes, START, Xingmang, Direct, Down, Down);
    assert_eq!(routes.next_deadline(), Some(START + 5 * MINUTE));
    report(&mut routes, Xingmang, Issue::Network, START + 1);
    both(&mut routes, START + 1, Xingmang, Direct, Down, Down);
    routes.recheck(Recheck::Network, START + MINUTE);
    report(&mut routes, Xingmang, Issue::Network, START + MINUTE + 1);
    assert!(routes.poll(START + MINUTE + 1).is_empty());
    both(
        &mut routes,
        START + MINUTE + 8_000,
        Xingmang,
        Direct,
        Down,
        Up,
    );
    assert_eq!(routes.route(Xingmang).line, Primary);
}

#[test]
fn repeated_manual_checks_cannot_cancel_a_pending_confirmation() {
    let mut routes = confirmed(Xingmang);
    routes.recheck(Recheck::Manual, START + 1);
    both(&mut routes, START + 1, Xingmang, Direct, Down, Up);
    routes.recheck(Recheck::Manual, START + 2);
    routes.recheck(Recheck::Manual, START + 3);
    assert!(routes.poll(START + 4_000).is_empty());
    check(&mut routes, START + 4_001, Xingmang, Direct, Down);
    assert_eq!(routes.route(Xingmang).line, Primary);
    both(&mut routes, START + 4_001, Xingmang, Primary, Up, Up);
    assert!(routes.poll(START + 4_002).is_empty());
}

#[test]
fn payload_expiry_only_begins_the_full_recovery_streak() {
    let mut routes = confirmed(Legacy);
    let Hold::Check(probe) = routes.hold_direct(Legacy, START) else {
        panic!()
    };
    assert!(routes.observe(probe, Up, START + 1));
    let expiry = START + 1 + 24 * 60 * MINUTE;
    assert!(routes.poll(expiry - 1).is_empty());
    for i in 0..6 {
        assert_eq!(routes.route(Legacy).line, Direct);
        check(&mut routes, expiry + i * 2 * MINUTE, Legacy, Primary, Up);
    }
    assert_eq!(routes.route(Legacy).line, Primary);
    assert_eq!(
        routes.last_change(Legacy).unwrap().reason,
        ChangeReason::Recovered
    );
}
