use xingmang_account_core::{LoginAction::*, Realm::*, *};

fn account(realm: Realm, id: u64) -> AccountId {
    AccountId::new(realm, id).unwrap()
}

fn login(selected: Option<Realm>) -> LoginInput<'static> {
    LoginInput {
        identifier: "  Sample＠Example。TEST　",
        selected,
        has_password: true,
        agreed: true,
        remember: true,
    }
}

fn flow() -> LoginFlow {
    LoginFlow::new(Package::Compatibility, Storage::Protected)
}

fn submitted(flow: &mut LoginFlow, realm: Realm) -> Ticket {
    let SubmitLogin(ticket, selected) = flow
        .begin(login(Some(realm)), |normalized| {
            assert_eq!(normalized, "sample@example.test");
            Alias(1)
        })
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(selected, realm);
    ticket
}

fn session(flow: &mut LoginFlow, target: AccountId) -> Ticket {
    let ticket = submitted(flow, target.realm());
    let CheckSession(check, pending) = flow
        .login_reply(ticket, Ok(LoginReply::Accepted(target)), 10)
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(pending, target);
    check
}

fn activate(flow: &mut LoginFlow, target: AccountId) {
    let ticket = session(flow, target);
    assert!(
        matches!(flow.session_reply(ticket, Some(target)), Ok(Authenticated { account, .. }) if account == target)
    );
}

fn challenge(flow: &mut LoginFlow) -> Ticket {
    let ticket = submitted(flow, Xingmang);
    let AskFactor(id) = flow
        .login_reply(ticket, Ok(LoginReply::SecondFactor), 20)
        .unwrap()
    else {
        panic!()
    };
    id
}

fn answer_factor(
    flow: &mut LoginFlow,
    prompt: Ticket,
    now_ms: u64,
) -> Result<LoginAction, Failure> {
    let input = FactorCode::parse("００１ ２-３４", false).unwrap();
    flow.submit_factor(prompt, &input, now_ms)
}

#[test]
fn only_the_explicit_history_site_migrates_to_legacy() {
    for old in [
        None,
        Some(""),
        Some("sub2api"),
        Some("solov"),
        Some("unknown"),
        Some("Solov-Api"),
    ] {
        assert_eq!(Realm::from_legacy_site(old), Xingmang);
    }
    assert_eq!(Realm::from_legacy_site(Some("solov-api")), Legacy);
    assert!(Xingmang.supports_video() && Xingmang.supports_registration());
    assert!(!Legacy.supports_video() && !Legacy.supports_registration());
    assert_eq!(Legacy.entry(Entry::Register), Entry::Login);
    assert_eq!(Legacy.entry(Entry::Recover), Entry::Website);
    assert_eq!(Xingmang.entry(Entry::Register), Entry::Register);
    assert_eq!(Xingmang.entry(Entry::Recover), Entry::Recover);
}

#[test]
fn safe_number_ids_are_realm_local_and_redacted() {
    assert_eq!(AccountId::new(Xingmang, 0), None);
    assert_eq!(AccountId::new(Xingmang, 1 << 53), None);
    assert!(AccountId::new(Legacy, (1 << 53) - 1).is_some());
    let a = account(Xingmang, 987651);
    let b = account(Legacy, 987651);
    assert_ne!(a, b);
    assert_eq!(a.user_id(), b.user_id());
    assert!(!format!("{a:?}").contains("987651"));
}

#[test]
fn bound_packages_refuse_restore_switch_and_implicit_or_explicit_foreign_login() {
    for (here, elsewhere) in [(Xingmang, Legacy), (Legacy, Xingmang)] {
        let mut flow = LoginFlow::new(Package::Bound(here), Storage::Protected);
        let foreign = account(elsewhere, 5);
        let own = account(here, 5);
        flow.add_saved(foreign).unwrap();
        flow.load_binding(Alias(1), foreign);
        assert!(flow.visible_accounts().next().is_none());
        assert_eq!(flow.begin_saved(foreign), Err(Failure::WrongRealm));
        assert_eq!(flow.active(), None);
        for choice in [None, Some(elsewhere)] {
            assert_eq!(
                flow.begin(login(choice), |_| Alias(1)),
                Err(Failure::WrongRealm)
            );
        }
        activate(&mut flow, own);
        assert_eq!(flow.begin_saved(foreign), Err(Failure::WrongRealm));
        assert_eq!(flow.active(), Some(own));
        assert_eq!(flow.visible_accounts().collect::<Vec<_>>(), [own]);
        // The foreign record still occupies one slot; nothing was deleted.
        for n in 6..20 {
            flow.add_saved(account(here, n)).unwrap();
        }
        assert_eq!(
            flow.add_saved(account(here, 20)),
            Err(Failure::AccountsFull)
        );
    }
}

#[test]
fn matching_numbers_and_emails_never_merge_profiles_or_mutate_hints_on_restore() {
    let mut flow = flow();
    let primary = account(Xingmang, 42);
    let legacy = account(Legacy, 42);
    activate(&mut flow, primary);
    activate(&mut flow, legacy);
    assert_eq!(flow.visible_accounts().count(), 2);
    flow.sign_out();
    for target in [primary, legacy] {
        let CheckSession(id, _) = flow.begin_saved(target).unwrap() else {
            panic!()
        };
        assert_eq!(
            flow.session_reply(id, Some(target)),
            Ok(Authenticated {
                account: target,
                remember: Remember::LeaveUnchanged
            })
        );
        assert_eq!(flow.hint_owner(Alias(1)), Some(legacy));
        assert_eq!(flow.active(), Some(target));
    }
    let SubmitLogin(id, Legacy) = flow.begin(login(None), |_| Alias(1)).unwrap() else {
        panic!()
    };
    assert_eq!(
        flow.login_reply(id, Err(Failure::Credentials), 10),
        Err(Failure::Credentials)
    );
    assert_eq!(flow.hint_owner(Alias(1)), Some(legacy));
    assert_eq!(flow.active(), Some(legacy));
    assert_eq!(
        flow.login_reply(id, Ok(LoginReply::Accepted(primary)), 20),
        Err(Failure::Stale)
    );
}

#[test]
fn failed_or_missing_live_session_never_commits_a_hint_or_remember_choice() {
    let mut flow = flow();
    let expected = account(Xingmang, 4);
    for live in [None, Some(account(Legacy, 4)), Some(account(Xingmang, 5))] {
        let check = session(&mut flow, expected);
        assert_eq!(flow.session_reply(check, live), Err(Failure::SessionLost));
        assert_eq!(flow.active(), None);
        assert!(flow.latest_hint().is_none());
        assert_eq!(
            flow.session_reply(check, Some(expected)),
            Err(Failure::Stale)
        );
    }
    let id = submitted(&mut flow, Legacy);
    assert_eq!(
        flow.login_reply(id, Ok(LoginReply::Accepted(expected)), 1),
        Err(Failure::SessionLost)
    );
    assert_eq!(flow.active(), None);
}

#[test]
fn failed_switch_retains_the_old_identity_but_explicitly_lost_login_does_not() {
    let mut flow = flow();
    let old = account(Xingmang, 1);
    let new = account(Xingmang, 2);
    activate(&mut flow, old);
    flow.add_saved(new).unwrap();
    let CheckSession(check, _) = flow.begin_saved(new).unwrap() else {
        panic!()
    };
    assert_eq!(
        flow.session_reply(check, Some(old)),
        Err(Failure::SessionLost)
    );
    assert_eq!(flow.active(), Some(old));
    let check = session(&mut flow, new);
    assert_eq!(flow.session_reply(check, None), Err(Failure::SessionLost));
    assert_eq!(flow.active(), None);
    assert_eq!(flow.hint_owner(Alias(1)), Some(old));
}

#[test]
fn cached_hints_evict_only_the_least_recent_successful_alias() {
    let mut flow = flow();
    let first = account(Xingmang, 7);
    for index in 0..64 {
        flow.load_binding(Alias(index), first);
    }
    flow.load_binding(Alias(0), account(Legacy, 7));
    flow.load_binding(Alias(64), first);
    assert_eq!(flow.hint_owner(Alias(1)), None);
    assert_eq!(flow.hint_owner(Alias(0)), Some(account(Legacy, 7)));
    assert!(matches!(flow.latest_hint(), Some((Alias(64), _))));
}

#[test]
fn user_names_and_email_addresses_have_distinct_normalization_rules() {
    for text in ["  A＠Example。Test　", "A﹫Example｡Test", "A@Example．Test"] {
        assert_eq!(normalize_login_account(text), "A@Example.Test");
        assert_eq!(normalize_login_identifier(text).unwrap(), "a@example.test");
    }
    for name in [
        "A。B",
        "Alias＠NoDomain",
        "A@not-a-domain",
        "One Two",
        "用户。名",
    ] {
        assert_eq!(
            normalize_login_identifier(&format!("  {name}  ")).unwrap(),
            name
        );
    }
    assert_ne!(
        normalize_login_identifier("Case"),
        normalize_login_identifier("case")
    );
    assert!(normalize_login_identifier(&"x".repeat(257)).is_err());
    assert!(normalize_login_identifier(&"🦊".repeat(129)).is_err());
    assert!(normalize_login_identifier("one\ntwo").is_err());
    for value in ["a@@example.test", "a@.net", "@a.b", "a@e.", "a@ ex.test"] {
        assert!(!is_email(value));
    }
    assert!(is_email("用@例.测试"));
}

#[test]
fn validates_before_consent_and_submits_only_once() {
    let mut flow = flow();
    let mut input = login(Some(Legacy));
    input.identifier = " nickname ";
    input.has_password = false;
    assert_eq!(flow.begin(input, |_| panic!()), Err(Failure::MissingLogin));
    let mut input = login(Some(Legacy));
    input.identifier = " nickname ";
    assert_eq!(flow.begin(input, |_| Alias(3)), Err(Failure::EmailOnly));
    let mut input = login(Some(Xingmang));
    input.identifier = "　 ";
    assert_eq!(flow.begin(input, |_| panic!()), Err(Failure::MissingLogin));
    let mut input = login(Some(Xingmang));
    input.agreed = false;
    input.identifier = "NickName";
    let AskConsent(cancel) = flow.begin(input, |_| Alias(3)).unwrap() else {
        panic!()
    };
    assert_eq!(flow.consent(cancel, false), Ok(Cancelled));
    assert_eq!(flow.consent(cancel, true), Err(Failure::Stale));
    assert!(flow.active().is_none());
    let mut input = login(Some(Xingmang));
    input.agreed = false;
    let AskConsent(accept) = flow.begin(input, |_| Alias(3)).unwrap() else {
        panic!()
    };
    assert!(matches!(
        flow.consent(accept, true),
        Ok(SubmitLogin(_, Xingmang))
    ));
    assert_eq!(flow.consent(accept, true), Err(Failure::Stale));
    assert_eq!(flow.begin(login(None), |_| Alias(3)), Err(Failure::Busy));
}

#[test]
fn independent_forms_cannot_accept_each_others_out_of_order_callbacks() {
    let (mut first, mut second) = (flow(), flow());
    let target = account(Xingmang, 4);
    let old = session(&mut first, target);
    let current = session(&mut second, target);
    assert_eq!(second.session_reply(old, Some(target)), Err(Failure::Stale));
    first.sign_out();
    assert_eq!(first.session_reply(old, Some(target)), Err(Failure::Stale));
    assert!(matches!(
        second.session_reply(current, Some(target)),
        Ok(Authenticated { .. })
    ));
}

#[test]
fn pending_second_factor_never_replaces_the_active_account_or_hint() {
    let mut flow = flow();
    let old = account(Legacy, 4);
    let next = account(Xingmang, 4);
    activate(&mut flow, old);
    let id = challenge(&mut flow);
    assert_eq!(flow.active(), Some(old));
    assert_eq!(flow.hint_owner(Alias(1)), Some(old));
    let SubmitFactor(request) = answer_factor(&mut flow, id, 21).unwrap() else {
        panic!()
    };
    assert_eq!(
        flow.factor_reply(request, Err(Failure::IncorrectFactor), 23),
        Err(Failure::IncorrectFactor)
    );
    let retry = flow.factor_prompt().unwrap();
    assert_ne!(retry, id);
    assert_eq!(answer_factor(&mut flow, id, 24), Err(Failure::Stale));
    let SubmitFactor(request) = answer_factor(&mut flow, retry, 24).unwrap() else {
        panic!()
    };
    let CheckSession(check, _) = flow.factor_reply(request, Ok(next), 25).unwrap() else {
        panic!()
    };
    assert_eq!(flow.active(), Some(old));
    assert_eq!(
        flow.session_reply(check, Some(next)),
        Ok(Authenticated {
            account: next,
            remember: Remember::Save
        })
    );
    assert_eq!(flow.active(), Some(next));
    assert_eq!(flow.hint_owner(Alias(1)), Some(next));
}

#[test]
fn expired_superseded_and_legacy_challenges_never_activate() {
    let mut flow = flow();
    let id = challenge(&mut flow);
    assert_eq!(
        answer_factor(&mut flow, id, 300_020),
        Err(Failure::FactorExpired)
    );
    let id = challenge(&mut flow);
    let SubmitFactor(request) = answer_factor(&mut flow, id, 300_019).unwrap() else {
        panic!()
    };
    assert_eq!(
        flow.factor_reply(request, Err(Failure::FactorExpired), 300_019),
        Err(Failure::FactorExpired)
    );
    assert_eq!(flow.factor_prompt(), None);
    let superseded = challenge(&mut flow);
    let legacy = submitted(&mut flow, Legacy);
    assert_eq!(
        answer_factor(&mut flow, superseded, 22),
        Err(Failure::Stale)
    );
    assert_eq!(
        flow.login_reply(legacy, Ok(LoginReply::SecondFactor), 23),
        Err(Failure::WebsiteRequired)
    );
    assert_eq!(flow.factor_prompt(), None);
    assert!(flow.active().is_none());
}

#[test]
fn protected_storage_and_session_only_modes_emit_different_instructions() {
    for (storage, remember, expected) in [
        (Storage::Protected, false, Remember::Clear),
        (Storage::Protected, true, Remember::Save),
        (Storage::SessionOnly, true, Remember::LeaveUnchanged),
        (Storage::SessionOnly, false, Remember::LeaveUnchanged),
    ] {
        let mut flow = LoginFlow::new(Package::Bound(Xingmang), storage);
        assert_eq!(flow.remember_available(), storage == Storage::Protected);
        let mut input = login(None);
        input.remember = remember;
        let SubmitLogin(id, _) = flow.begin(input, |_| Alias(1)).unwrap() else {
            panic!()
        };
        let target = account(Xingmang, 1);
        let CheckSession(check, _) = flow
            .login_reply(id, Ok(LoginReply::Accepted(target)), 10)
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(
            flow.session_reply(check, Some(target)),
            Ok(Authenticated {
                account: target,
                remember: expected
            })
        );
    }
}

#[test]
fn typed_failures_offer_localized_actions_and_never_echo_input() {
    use Failure::*;
    for (reason, remedy, zh) in [
        (Credentials, Remedy::RecoverOrSignIn, "密码"),
        (RateLimited, Remedy::RetryAfterSeconds(60), "1 分钟"),
        (Offline, Remedy::AwaitConnection, "联网"),
        (Timeout, Remedy::Retry, "网络"),
        (Restricted, Remedy::ContactSupport, "客服"),
        (AccountsFull, Remedy::RemoveSavedAccount, "16"),
        (DiskFull, Remedy::FreeSpace, "空间"),
        (KeychainDenied, Remedy::ReopenAndAuthorize, "钥匙串"),
        (WebsiteRequired, Remedy::OpenWebsite, "官网"),
    ] {
        assert_eq!(reason.remedy(), remedy);
        assert!(reason.to_string().contains(zh));
        assert!(!reason.to_string().contains("Sample"));
    }
}
