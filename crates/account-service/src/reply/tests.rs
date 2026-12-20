use super::*;
use xingmang_account_core::Realm::{Legacy, Xingmang};

const XM: &[u8] = br#"{"success":true,"data":{
    "user":{"id":7,"username":"demo"},"access_token":"one","access_expires_at":60}}"#;
const OLD: &[u8] = br#"{"code":0,"data":{
    "user":{"id":7,"status":"active","email":"a@example.test","balance":2.5},
    "access_token":"two","token_type":"Bearer","expires_in":60}}"#;

fn signed(realm: Realm, bytes: &[u8], factor: bool) -> Bearer {
    let Reply::Signed(bearer) = login(realm, 200, bytes, 1_000, factor).unwrap() else {
        panic!("unexpected verification challenge");
    };
    bearer
}

#[test]
fn sign_in_keeps_realm_and_distinguishes_absolute_from_relative_expiry() {
    let xm = signed(Xingmang, XM, false);
    let old = signed(Legacy, OLD, false);
    assert_eq!(xm.account, AccountId::new(Xingmang, 7).unwrap());
    assert_eq!(old.account, AccountId::new(Legacy, 7).unwrap());
    assert_ne!(old.account, xm.account);
    assert_eq!(xm.expires_at_ms, Some(60_000));
    assert_eq!(old.expires_at_ms, Some(61_000));
    assert!(xm.token.as_str() == "one" && old.token.as_str() == "two");
    assert!(login(Legacy, 200, XM, 1_000, false).is_err());
    assert!(login(Xingmang, 200, OLD, 1_000, false).is_err());
}

#[test]
fn factor_completion_uses_the_same_login_shape_and_accepts_rfc3339() {
    let reply = br#"{"success":true,"data":{"user":{"id":7,"username":"demo"},
        "access_token":"stub","access_expires_at":"1970-01-01T01:01:00.123+01:00"}}"#;
    let result = signed(Xingmang, reply, true);
    assert_eq!(result.account, signed(Xingmang, XM, false).account);
    assert_eq!(result.expires_at_ms, Some(60_123));
    let no_expiry =
        br#"{"success":true,"data":{"user":{"id":7,"username":"demo"},"access_token":"stub"}}"#;
    assert_eq!(signed(Xingmang, no_expiry, false).expires_at_ms, None);
    assert_eq!(
        login(Xingmang, 200, XM, 60_000, false).err(),
        Some(Failure::SessionLost)
    );
    assert!(login(Legacy, 200, OLD, u64::MAX, false).is_err());
}

#[test]
fn challenge_supports_both_shapes_and_honours_the_shorter_deadline() {
    let classic =
        br#"{"success":true,"data":{"require_2fa":true,"flow_token":"test","expires_at":4}}"#;
    let current = br#"{"success":true,"data":{"require_verification":true,
        "methods":[{"method":"email"},{"method":"2fa","available":true}],
        "flow_token":"test","expires_at":9000}}"#;
    let no_expiry = br#"{"success":true,"data":{"require_2fa":true,"flow_token":"test"}}"#;
    for (bytes, deadline) in [
        (classic.as_slice(), 4_000),
        (current.as_slice(), 301_000),
        (no_expiry.as_slice(), 301_000),
    ] {
        let Reply::Factor(factor) = login(Xingmang, 200, bytes, 1_000, false).unwrap() else {
            panic!("missing verification challenge");
        };
        assert_eq!(factor.expires_at_ms, deadline);
        assert!(factor.flow.as_str() == "test");
    }
    assert_eq!(
        login(Xingmang, 200, classic, 4_000, false).err(),
        Some(Failure::FactorExpired)
    );
    assert!(login(Xingmang, 200, classic, 1_000, true).is_err());
}

#[test]
fn unavailable_or_invalid_challenges_never_yield_a_signed_account() {
    for bytes in [
        r#"{"success":true,"data":{"require_verification":true,"flow_token":"x","methods":[{"method":"2fa","available":false}]}}"#,
        r#"{"success":true,"data":{"require_verification":true,"methods":[{"method":"email"}],"flow_token":"x"}}"#,
        r#"{"success":true,"data":{"require_2fa":true,"flow_token":"a b"}}"#,
        r#"{"success":true,"data":{"require_2fa":true,"access_token":"one","user":{"id":7,"username":"demo"}}}"#,
    ] {
        assert_eq!(
            login(Xingmang, 200, bytes.as_bytes(), 1_000, false).err(),
            Some(Failure::WebsiteRequired)
        );
    }
    let old = br#"{"code":0,"data":{"requires_2fa":true}}"#;
    assert_eq!(
        login(Legacy, 200, old, 0, false).err(),
        Some(Failure::WebsiteRequired)
    );
    assert_eq!(
        login(Legacy, 200, OLD, 0, true).err(),
        Some(Failure::WebsiteRequired)
    );
}

#[test]
fn malformed_login_never_returns_credentials() {
    for bytes in [
        r#"{"success":true,"data":{"user":{"id":3,"username":"test"}}}"#,
        r#"{"success":true,"data":{"access_token":"one"}}"#,
        r#"{"success":true,"data":{"access_token":"one","user":{"id":0,"username":"demo"}}}"#,
        r#"{"success":true,"data":{"access_token":"one\n","user":{"id":7,"username":"demo"}}}"#,
        r#"{"success":true,"data":{"access_token":"one","user":{"id":7,"username":"demo"},"access_expires_at":"bad"}}"#,
        r#"{"success":true,"code":0,"data":{"access_token":"one","user":{"id":7,"username":"demo"}}}"#,
        r#"{"success":false,"success":true,"data":{"access_token":"one","user":{"id":7,"username":"demo"}}}"#,
    ] {
        assert!(login(Xingmang, 200, bytes.as_bytes(), 0, false).is_err());
    }
    let missing_type = br#"{"code":0,"data":{"user":{"id":7,"status":"active",
        "username":"demo","balance":1},"access_token":"one"}}"#;
    assert!(login(Legacy, 200, missing_type, 0, false).is_err());
}

#[test]
fn http_errors_take_precedence_and_unauthorized_is_endpoint_specific() {
    for (status, expected) in [
        (302, Failure::Network),
        (401, Failure::Credentials),
        (403, Failure::Restricted),
        (429, Failure::RateLimited),
        (503, Failure::Network),
        (504, Failure::Timeout),
    ] {
        assert_eq!(login(Xingmang, status, XM, 0, false).err(), Some(expected));
        assert_eq!(login(Legacy, status, OLD, 0, false).err(), Some(expected));
    }
    assert_eq!(profile(Legacy, 401, b"").err(), Some(Failure::SessionLost));
    assert_eq!(
        login(Xingmang, 401, b"", 0, true).err(),
        Some(Failure::FactorExpired)
    );
    assert_eq!(
        registration_status(429, b"").err(),
        Some(Failure::RateLimited)
    );
}

#[test]
fn known_refusals_are_typed_and_upstream_messages_are_never_displayed() {
    for (factor, message, failure) in [
        (
            false,
            "user.username_or_password_error",
            Failure::Credentials,
        ),
        (false, "https://example.test", Failure::Unknown),
        (true, "会话已过期", Failure::FactorExpired),
        (true, "locked", Failure::RateLimited),
        (true, "备用码错误", Failure::IncorrectFactor),
        (
            true,
            "bad code https://example.test",
            Failure::IncorrectFactor,
        ),
    ] {
        let body = format!(r#"{{"success":false,"message":"{message}"}}"#);
        let error = login(Xingmang, 200, body.as_bytes(), 0, factor)
            .err()
            .unwrap();
        assert_eq!(error, failure);
        assert!(!error.message().contains("example.test"));
    }
}

#[test]
fn profiles_use_the_returned_id_and_keep_the_two_balance_units_separate() {
    let body = br#"{"success":true,"data":{"id":8,"username":" demo ","quota":-3,
        "used_quota":4,"request_count":5,"email":"a@example.test"}}"#;
    let xm = profile(Xingmang, 200, body).unwrap();
    assert_eq!(xm.account, AccountId::new(Xingmang, 8).unwrap());
    assert_eq!(xm.name, "demo");
    assert_eq!(xm.email.as_deref(), Some("a@example.test"));
    assert!(matches!(
        xm.balance,
        Balance::Xingmang {
            remaining: Some(-3),
            used: Some(4),
            requests: Some(5)
        }
    ));
    let old =
        br#"{"code":0,"data":{"id":7,"status":"active","email":"a@example.test","balance":-1.25}}"#;
    let user = profile(Legacy, 200, old).unwrap();
    assert_eq!(user.name, "a@example.test");
    assert!(matches!(user.balance, Balance::Legacy { amount } if amount == -1.25));
    assert!(profile(Legacy, 200, body).is_err());
    assert!(profile(Xingmang, 200, old).is_err());
}

#[test]
fn zero_quota_is_not_missing() {
    let body = br#"{"success":true,"data":{"id":1,"username":"sample","quota":0}}"#;
    let user = profile(Xingmang, 200, body).unwrap();
    assert!(matches!(
        user.balance,
        Balance::Xingmang {
            remaining: Some(0),
            used: None,
            requests: None
        }
    ));
}

#[test]
fn self_keeps_missing_counters_unknown_and_rejects_invalid_values() {
    let minimal = br#"{"success":true,"data":{"id":1,"username":"demo"}}"#;
    let user = profile(Xingmang, 200, minimal).unwrap();
    assert!(matches!(
        user.balance,
        Balance::Xingmang {
            remaining: None,
            used: None,
            requests: None
        }
    ));
    for extra in [
        r#""quota":null"#,
        r#""used_quota":"3""#,
        r#""request_count":-1"#,
        r#""email":"a\n@example.test""#,
    ] {
        let body = format!(r#"{{"success":true,"data":{{"id":1,"username":"demo",{extra}}}}}"#);
        assert!(profile(Xingmang, 200, body.as_bytes()).is_err());
    }
    for (name, email) in [
        ("a".repeat(257), String::new()),
        ("demo".to_owned(), "a".repeat(321)),
        ("demo\u{7f}".to_owned(), String::new()),
    ] {
        let body =
            serde_json::json!({"success":true,"data":{"id":1,"username":name,"email":email}});
        assert!(profile(Xingmang, 200, body.to_string().as_bytes()).is_err());
    }
    for bytes in [
        r#"{"code":0,"data":{"id":7,"status":"inactive","username":"demo","balance":0}}"#,
        r#"{"code":0,"data":{"id":7,"status":"active","username":"demo"}}"#,
        r#"{"code":0,"data":{"id":7,"status":"active","username":"demo","balance":1e30}}"#,
        r#"{"code":1,"data":{"id":7,"status":"active","username":"demo","balance":0}}"#,
    ] {
        assert!(profile(Legacy, 200, bytes.as_bytes()).is_err());
    }
}

#[test]
fn registration_policy_uses_explicit_flags_and_defaults_closed() {
    let body = br#"{"success":true,"data":{"register_enabled":true,
        "password_register_enabled":true,"turnstile_check":true,"email_verification":true}}"#;
    let flags = registration_status(200, body).unwrap();
    assert!(flags.email_verification);
    assert_eq!(flags.check(), Err(Failure::RegistrationOnWebsite));
    let missing = registration_status(200, br#"{"success":true,"data":{}}"#).unwrap();
    assert_eq!(missing.check(), Err(Failure::RegistrationClosed));
    assert!(registration_status(200, br#"{"code":0,"data":{}}"#).is_err());
    assert!(registration_status(200, br#"{"success":true,"data":{"turnstile_check":1}}"#).is_err());
}
