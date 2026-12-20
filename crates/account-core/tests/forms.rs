use xingmang_account_core::{FieldError::*, Realm::*, *};

const PRIMARY: Package = Package::Bound(Xingmang);
const LEGACY: Package = Package::Bound(Legacy);
const OPEN: RegistrationPolicy = RegistrationPolicy {
    registration: true,
    password_registration: true,
    browser_check: false,
    email_verification: false,
};

fn draft() -> RegistrationInput<'static> {
    RegistrationInput {
        email: "  sample＠example。test　",
        username: "用户",
        password_utf16_len: 8,
        code_present: false,
        code_sent: false,
        invite: "",
        agreed: false,
    }
}

fn ready(policy: RegistrationPolicy) -> RegistrationFlow {
    let mut form = RegistrationFlow::new(PRIMARY);
    let read = form.reload().unwrap();
    form.status_reply(read, Ok(policy), 0).unwrap();
    form
}

fn submit(form: &mut RegistrationFlow) -> Result<RegistrationAction, RegistrationError> {
    form.submit(&draft(), Alias(1), Alias(2), &mut SpellingCheck::default())
}

fn create(form: &mut RegistrationFlow) -> Ticket {
    let RegistrationAction::AskConsent(id) = submit(form).unwrap() else {
        panic!()
    };
    let RegistrationAction::Create(request) = form.consent(id, true).unwrap() else {
        panic!()
    };
    assert_eq!(form.consent(id, true), Err(Failure::Stale));
    assert_eq!(submit(form), Err(RegistrationError::Failure(Failure::Busy)));
    request
}

#[test]
fn registration_obeys_package_status_and_browser_gates_before_prompting() {
    let mut historical = RegistrationFlow::new(LEGACY);
    assert_eq!(historical.reload(), Err(Failure::WrongRealm));
    assert_eq!(
        submit(&mut historical),
        Err(RegistrationError::Failure(Failure::WrongRealm))
    );
    assert_eq!(
        submit(&mut RegistrationFlow::new(PRIMARY)),
        Err(RegistrationError::Failure(Failure::RegistrationNotReady))
    );
    for (policy, expected) in [
        (
            RegistrationPolicy {
                registration: false,
                ..OPEN
            },
            Failure::RegistrationClosed,
        ),
        (
            RegistrationPolicy {
                password_registration: false,
                ..OPEN
            },
            Failure::RegistrationClosed,
        ),
        (
            RegistrationPolicy {
                browser_check: true,
                ..OPEN
            },
            Failure::RegistrationOnWebsite,
        ),
    ] {
        assert_eq!(
            submit(&mut ready(policy)),
            Err(RegistrationError::Failure(expected))
        );
    }
    let mut checked = ready(RegistrationPolicy {
        email_verification: true,
        ..OPEN
    });
    assert_eq!(
        submit(&mut checked),
        Err(RegistrationError::Fields(vec![RequestCode]))
    );
}

#[test]
fn registration_retries_transients_once_then_waits_for_user_or_reconnect() {
    use RegistrationStatus::*;
    let mut form = RegistrationFlow::new(PRIMARY);
    let old = form.reload().unwrap();
    let now = form.reload().unwrap();
    assert_eq!(form.status_reply(old, Ok(OPEN), 10), Err(Failure::Stale));
    form.status_reply(now, Err(Failure::Timeout), 100).unwrap();
    assert_eq!(form.status(), RetryAt(2100));
    assert!(form.poll(2099, true).is_none());
    let retry = form.poll(2100, true).unwrap();
    assert!(form.poll(2101, true).is_none());
    form.status_reply(retry, Err(Failure::Dns), 2450).unwrap();
    assert_eq!(form.status(), Failed(Failure::Dns));
    assert!(form.poll(80_000, true).is_none());
    let manual = form.reload().unwrap();
    form.status_reply(manual, Err(Failure::Offline), 80_001)
        .unwrap();
    assert_eq!(form.status(), Offline);
    assert!(form.poll(100_000, false).is_none());
    let online = form.poll(100_002, true).unwrap();
    form.status_reply(online, Err(Failure::Restricted), 100_003)
        .unwrap();
    assert!(form.poll(120_000, true).is_none());
}

#[test]
fn username_follows_email_by_scalar_until_manual_edit_or_conflict() {
    let mut form = ready(OPEN);
    let local = "🦊".repeat(21);
    assert_eq!(
        form.username_for_email(&format!("　{local}＠example。test")),
        Some("🦊".repeat(20))
    );
    assert_eq!(
        form.username_for_email("另一个名字"),
        Some("另一个名字".into())
    );
    form.username_edited("MyName");
    assert_eq!(form.username_for_email("changed@example.test"), None);
    form.username_edited("　");
    assert_eq!(
        form.username_for_email("fresh@example.test"),
        Some("fresh".into())
    );
    let request = create(&mut form);
    assert!(matches!(
        form.creation_reply(request, Err(Failure::UsernameTaken)),
        Err(Failure::UsernameTaken)
    ));
    assert_eq!(form.username_for_email("changed@example.test"), None);
    let new = create(&mut form);
    assert!(matches!(
        form.creation_reply(new, Err(Failure::EmailTaken)),
        Err(Failure::EmailTaken)
    ));
    assert_eq!(Failure::EmailTaken.remedy(), Remedy::RecoverOrSignIn);
}

#[test]
fn suggestions_are_conservative_and_only_block_once_per_address() {
    let mut check = SpellingCheck::default();
    for (typo, expected) in [
        ("a＠qq。cn", "a@qq.com"),
        ("A@gmial.com", "A@gmail.com"),
        ("abc@163.con", "abc@163.com"),
        ("z@yeah.nte", "z@yeah.net"),
        ("j@outlookk.cm", "j@outlook.com"),
        ("a@htmail.com", "a@hotmail.com"),
    ] {
        assert_eq!(suggest_email_correction(typo).as_deref(), Some(expected));
    }
    for address in [
        "a@126.com",
        "a@127.com",
        "a@company.test",
        "a@sina.cn",
        "a@mail.com",
        "a@email.com",
        "q@qq.com",
        "bad",
    ] {
        assert!(suggest_email_correction(address).is_none());
    }
    let mut form = ready(OPEN);
    let mut input = draft();
    input.email = "test@gmial.com";
    assert_eq!(
        form.submit(&input, Alias(7), Alias(2), &mut check),
        Ok(RegistrationAction::CheckSpelling)
    );
    let mut mail = MailFlow::new(PRIMARY);
    assert!(matches!(
        mail.begin_registration(input.email, Alias(7), &mut check, 0),
        Ok(MailAction::Send(_))
    ));
}

#[test]
fn all_registration_field_problems_are_reported_before_consent() {
    let mut input = draft();
    input.username = "  ";
    input.email = "not an email";
    input.password_utf16_len = 7;
    input.invite = "example.test/register?other=m";
    assert_eq!(
        validate_registration(&input, true),
        [
            Email,
            UsernameRequired,
            PasswordTooShort,
            RequestCode,
            InviteMissing
        ]
    );
    let long = "字".repeat(21);
    let code = "A".repeat(33);
    input.username = &long;
    input.email = "a@b.test";
    input.password_utf16_len = 21;
    input.code_sent = true;
    input.invite = &code;
    assert_eq!(
        validate_registration(&input, true),
        [UsernameTooLong, PasswordTooLong, EnterCode, InviteTooLong]
    );
    let mut input = draft();
    input.code_present = true;
    input.password_utf16_len = 20;
    input.username = "名";
    assert!(validate_registration(&input, true).is_empty());
    assert!(validate_registration(&draft(), false).is_empty());
    assert!(!RequestCode.message().is_empty());
}

#[test]
fn accepts_optional_bare_and_poster_invites_and_limits_decoded_length() {
    assert_eq!(
        invite_code("register").unwrap().as_deref(),
        Some("register")
    );
    assert_eq!(invite_code("  "), Ok(None));
    for text in [
        "  Ab12 ",
        "example.test/sign-up?aff=Ab12&x=2",
        "https://example.test/register?aff=%41b12",
        "aff=Ab12",
    ] {
        assert_eq!(invite_code(text).unwrap().as_deref(), Some("Ab12"));
    }
    assert_eq!(
        invite_code("https://example.test/?aff=+"),
        Err(InviteMissing)
    );
    assert_eq!(invite_code("example.test/register"), Err(InviteMissing));
    assert!(invite_code(&"🦊".repeat(16)).is_ok());
    assert_eq!(invite_code(&"🦊".repeat(17)), Err(InviteTooLong));
}

#[test]
fn creation_requires_a_single_confirmation_then_an_independent_session_check() {
    let mut form = ready(OPEN);
    let RegistrationAction::AskConsent(cancel) = submit(&mut form).unwrap() else {
        panic!()
    };
    assert_eq!(
        form.consent(cancel, false),
        Ok(RegistrationAction::Cancelled)
    );
    assert_eq!(form.consent(cancel, true), Err(Failure::Stale));
    let request = create(&mut form);
    let handoff = form.creation_reply(request, Ok(())).unwrap();
    assert!(matches!(
        form.creation_reply(request, Ok(())),
        Err(Failure::Stale)
    ));
    let mut login = LoginFlow::new(PRIMARY, Storage::Protected);
    let LoginAction::SubmitLogin(ticket, Xingmang) = login.begin_created(handoff).unwrap() else {
        panic!()
    };
    let target = AccountId::new(Xingmang, 1).unwrap();
    let LoginAction::CheckSession(check, _) = login
        .login_reply(ticket, Ok(LoginReply::Accepted(target)), 0)
        .unwrap()
    else {
        panic!()
    };
    assert!(login.active().is_none());
    assert_eq!(
        login.session_reply(check, Some(target)),
        Ok(LoginAction::Authenticated {
            account: target,
            remember: Remember::LeaveUnchanged
        })
    );
    assert_eq!(login.hint_owner(Alias(2)), Some(target));
    assert_eq!(login.hint_owner(Alias(1)), None);
}

#[test]
fn failed_auto_login_never_replays_creation_or_claims_success() {
    let mut form = ready(OPEN);
    let request = create(&mut form);
    let handoff = form.creation_reply(request, Ok(())).unwrap();
    let mut login = LoginFlow::new(PRIMARY, Storage::Protected);
    let LoginAction::SubmitLogin(ticket, _) = login.begin_created(handoff).unwrap() else {
        panic!()
    };
    assert_eq!(
        login.login_reply(ticket, Err(Failure::Offline), 0),
        Err(Failure::AutoLoginFailed)
    );
    assert_eq!(
        submit(&mut form),
        Err(RegistrationError::Failure(Failure::Busy))
    );
    assert!(login.active().is_none());
    assert!(Failure::AutoLoginFailed.message().contains("账号已创建"));
}

#[test]
fn fullwidth_factor_input_is_exact_and_backup_text_only_loses_edge_spaces() {
    assert_eq!(
        FactorCode::parse(" １２３ ４-５６ ", false)
            .unwrap()
            .as_str(),
        "123456"
    );
    for text in ["", "12a345", "12345", "1234567", "12.3456"] {
        assert!(matches!(
            FactorCode::parse(text, false),
            Err(Failure::InvalidFactor)
        ));
    }
    assert!(matches!(
        FactorCode::parse("　", true),
        Err(Failure::InvalidBackup)
    ));
    assert_eq!(
        FactorCode::parse("  Ab - c D　", true).unwrap().as_str(),
        "Ab - c D"
    );
}

#[test]
fn otp_paste_and_edit_keep_the_last_character_in_a_full_field() {
    assert_eq!(normalize_email_code(" Ａ１Ｂ ２Ｃ－３ "), "a1b2c3");
    assert_eq!(normalize_email_code("K８m\u{200b}2X９"), "K8m2X9");
    for (text, code) in [
        ("验证码：３ＦＡ ９Ｃ１，稍后失效", "3fa9c1"),
        ("Please enter 123456 to continue", "123456"),
        ("验证码：123-456，10 分钟内有效", "123456"),
        ("A1b2C3", "a1b2c3"),
    ] {
        assert_eq!(pasted_email_code(text).as_deref(), Some(code));
    }
    assert!(pasted_email_code("a1b2c3d4").is_none());
    assert!(pasted_email_code("a1b").is_none());
    assert_eq!(
        edit_email_code("3fa9c1", "3efa9c1", 2),
        ("3ea9c1".into(), 2)
    );
    assert_eq!(
        edit_email_code("3fa9c1", "xy3fa9c1", 2),
        ("xya9c1".into(), 2)
    );
    assert_eq!(
        edit_email_code("3fa9c1", "3fa9c1x", 7),
        ("3fa9c1".into(), 6)
    );
    assert_eq!(edit_email_code("3fa9c", "3efa9c", 2), ("3efa9c".into(), 2));
}

#[test]
fn cooldown_starts_only_on_current_success_and_is_independent_for_each_purpose() {
    use MailPurpose::{Recovery, Registration};
    let mut flow = MailFlow::new(PRIMARY);
    let mut check = SpellingCheck::default();
    let email = "a＠example。test";
    let MailAction::Send(first) = flow
        .begin_registration(email, Alias(1), &mut check, 0)
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        flow.begin_registration(email, Alias(1), &mut check, 1),
        Err(Failure::Busy)
    );
    assert_eq!(
        flow.reply(Registration, first, Err(Failure::MailRejected), 2),
        Err(Failure::MailRejected)
    );
    assert!(!flow.sent(Registration));
    let MailAction::Send(second) = flow
        .begin_registration(email, Alias(1), &mut check, 3)
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        flow.reply(Registration, first, Ok(()), 4),
        Err(Failure::Stale)
    );
    assert_eq!(flow.remaining(Registration, 5), 0);
    flow.reply(Registration, second, Ok(()), 100).unwrap();
    assert_eq!(flow.remaining(Registration, 100), 60);
    assert_eq!(flow.remaining(Registration, 1101), 59);
    assert_eq!(flow.remaining(Registration, 60_099), 1);
    let MailAction::Send(reset) = flow.begin_recovery(Xingmang, email, 150).unwrap() else {
        panic!()
    };
    assert_eq!(
        flow.reply(Registration, reset, Ok(()), 160),
        Err(Failure::Stale)
    );
    flow.reply(Recovery, reset, Ok(()), 200).unwrap();
    assert_eq!(
        flow.begin_recovery(Xingmang, email, 60_100),
        Ok(MailAction::CoolingDown(1))
    );
    assert_eq!(flow.remaining(Registration, 60_100), 0);
    assert_eq!(flow.remaining(Recovery, 900_000), 0);
    let MailAction::Send(old) = flow.begin_recovery(Xingmang, email, 900_001).unwrap() else {
        panic!()
    };
    flow.cancel(Recovery);
    assert_eq!(
        flow.reply(Recovery, old, Ok(()), 900_002),
        Err(Failure::Stale)
    );
}

#[test]
fn historical_recovery_is_website_only_and_never_routes_to_primary_mail() {
    let mut flow = MailFlow::new(LEGACY);
    let email = "a@example.test";
    assert_eq!(
        flow.begin_recovery(Xingmang, email, 0),
        Err(Failure::WrongRealm)
    );
    assert_eq!(
        flow.begin_recovery(Legacy, email, 0),
        Err(Failure::WebsiteRequired)
    );
    assert_eq!(
        flow.begin_registration(email, Alias(2), &mut SpellingCheck::default(), 0),
        Err(Failure::WrongRealm)
    );
    assert_eq!(
        MailFlow::new(PRIMARY).begin_recovery(Xingmang, "nick", 0),
        Err(Failure::InvalidRecoveryEmail)
    );
    assert_eq!(recovery_email("  a＠example。test "), Some(email.into()));
    assert_eq!(recovery_email("nick"), None);
}

#[test]
fn reset_input_requires_the_exact_origin_and_one_nonempty_decoded_value() {
    let validate = |text| validate_recovery_code(text, "https://account.example.test");
    assert_eq!(validate("  sample-code  "), Ok(RecoverySource::Code));
    assert_eq!(
        validate("https://ACCOUNT.example.test:443/reset?token=x%2By"),
        Ok(RecoverySource::Link)
    );
    for bad in [
        "",
        "x y",
        "x\ny",
        "file:///tmp?token=x",
        "javascript:invalid",
        "//other.test/?token=x",
        "https://other.test/reset?token=x",
        "http://account.example.test/reset?token=x",
        "https://account.example.test.other.test/reset?token=x",
        "https://account.example.test@other.test/?token=x",
        "https://account.example.test/?token=x&%74oken=y",
        "https://account.example.test/?token=+",
        "https://account.example.test/reset",
        "https://account.example.test/#?token=x",
        "https://account.example.test/?token=%20",
        "https://account.example.test/?token=",
        "https://account.example.test/?token=x&token=y",
    ] {
        assert!(validate(bad).is_err());
    }
}

#[test]
fn password_checks_only_consume_length_and_comparison_results() {
    assert_eq!(
        validate_new_password(7, Confirmation::Empty),
        [NewPasswordTooShort, ConfirmRequired]
    );
    assert_eq!(
        validate_new_password(21, Confirmation::Different),
        [NewPasswordTooLong, ConfirmMismatch]
    );
    for len in [8, 20] {
        assert!(validate_new_password(len, Confirmation::Matches).is_empty());
    }
}

#[test]
fn recovery_requires_the_current_delivered_email_before_reset_and_password_steps() {
    let mut flow = MailFlow::new(PRIMARY);
    let address = "student@example.test";
    let origin = "https://account.example.test";
    let MailAction::Send(first) = flow.begin_recovery(Xingmang, address, 0).unwrap() else {
        panic!()
    };
    assert_eq!(flow.recovery_step(), RecoveryStep::Email);
    assert_eq!(
        flow.begin_reset(first, "sample", origin),
        Err(ResetError::Failure(Failure::Stale))
    );
    assert_eq!(
        flow.reply(MailPurpose::Recovery, first, Err(Failure::Offline), 5),
        Err(Failure::Offline)
    );
    assert_eq!(flow.recovery_step(), RecoveryStep::Email);
    let MailAction::Send(delivered) = flow.begin_recovery(Xingmang, address, 10).unwrap() else {
        panic!()
    };
    flow.reply(MailPurpose::Recovery, delivered, Ok(()), 15)
        .unwrap();
    assert_eq!(flow.recovery_step(), RecoveryStep::Code(delivered));
    assert_eq!(
        flow.begin_reset(delivered, "two words", origin),
        Err(ResetError::Input(RecoveryError::Whitespace))
    );
    let MailAction::Send(resend) = flow.begin_recovery(Xingmang, address, 60_015).unwrap() else {
        panic!()
    };
    assert_eq!(
        flow.begin_reset(delivered, "sample", origin),
        Err(ResetError::Failure(Failure::Busy))
    );
    flow.reply(MailPurpose::Recovery, resend, Ok(()), 60_020)
        .unwrap();
    assert_eq!(
        flow.begin_reset(delivered, "sample", origin),
        Err(ResetError::Failure(Failure::Stale))
    );
    let request = flow.begin_reset(resend, "sample", origin).unwrap();
    assert_eq!(
        flow.reset_reply(request, Err(Failure::Timeout)),
        Err(Failure::Timeout)
    );
    assert_eq!(flow.recovery_step(), RecoveryStep::Code(resend));
    let retry = flow.begin_reset(resend, "sample", origin).unwrap();
    assert_eq!(flow.reset_reply(request, Ok(())), Err(Failure::Stale));
    flow.reset_reply(retry, Ok(())).unwrap();
    assert_eq!(flow.recovery_step(), RecoveryStep::NewPassword);
    assert_eq!(flow.reset_reply(retry, Ok(())), Err(Failure::Stale));
    flow.restart_recovery();
    assert_eq!(flow.recovery_step(), RecoveryStep::Email);
    assert_eq!(flow.remaining(MailPurpose::Recovery, 60_021), 60);
}

#[test]
fn leaving_the_reset_form_ignores_an_in_flight_success() {
    let mut flow = MailFlow::new(PRIMARY);
    let MailAction::Send(ticket) = flow
        .begin_recovery(Xingmang, "test@example.test", 1)
        .unwrap()
    else {
        panic!()
    };
    flow.reply(MailPurpose::Recovery, ticket, Ok(()), 2)
        .unwrap();
    let request = flow
        .begin_reset(ticket, "sample", "https://account.example.test")
        .unwrap();
    flow.restart_recovery();
    assert_eq!(flow.reset_reply(request, Ok(())), Err(Failure::Stale));
    assert_eq!(flow.recovery_step(), RecoveryStep::Email);
}
