use super::*;
use serde_json::Value;

const OPEN: RegistrationPolicy = RegistrationPolicy {
    registration: true,
    password_registration: true,
    browser_check: false,
    email_verification: true,
};

fn form() -> Signup<'static> {
    Signup {
        email: " \u{feff}Test＠EXAMPLE。invalid ",
        username: " \u{feff}Alice ",
        password: " \"a\\bcde ",
        verification_code: " \u{feff}000123 ",
        invite: " https://example.invalid/register?aff=A%2BB&other=ignored ",
        agreed: true,
    }
}

#[test]
fn body_has_only_wire_fields_and_preserves_password_and_code() {
    let signup = form();
    let bytes = payload(&signup, OPEN, true).unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body.as_object().unwrap().len(), 5);
    assert!(body["email"] == "Test@EXAMPLE.invalid");
    assert!(body["username"] == "Alice");
    assert!(body["password"] == signup.password);
    assert!(body["verification_code"] == "000123");
    assert!(body["aff_code"] == "A+B");
    assert!(mail_address(signup.email, OPEN).unwrap() == "test@example.invalid");
}

#[test]
fn disabled_verification_omits_previous_code_and_prevents_sending() {
    let policy = RegistrationPolicy {
        email_verification: false,
        ..OPEN
    };
    let signup = Signup {
        invite: " \u{feff} ",
        ..form()
    };
    let bytes = payload(&signup, policy, false).unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body.as_object().unwrap().len(), 3);
    assert!(body.get("verification_code").is_none());
    assert!(body.get("aff_code").is_none());
    assert_eq!(
        mail_address(signup.email, policy).err(),
        Some(Failure::RegistrationNotReady)
    );
}

#[test]
fn policy_applies_to_both_operations_before_processing_form_data() {
    for (policy, reason) in [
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
        assert_eq!(payload(&form(), policy, true).err(), Some(reason));
        assert_eq!(mail_address("invalid", policy).err(), Some(reason));
    }
}

#[test]
fn rejects_invalid_or_unconfirmed_input_locally() {
    for signup in [
        Signup {
            agreed: false,
            ..form()
        },
        Signup {
            username: "\u{feff} ",
            ..form()
        },
        Signup {
            username: &"名".repeat(21),
            ..form()
        },
        Signup {
            password: "1234567",
            ..form()
        },
        Signup {
            password: &"😀".repeat(11),
            ..form()
        },
        Signup {
            invite: "https://example.invalid/register",
            ..form()
        },
        Signup {
            invite: &"a".repeat(33),
            ..form()
        },
    ] {
        assert_eq!(
            payload(&signup, OPEN, true).err(),
            Some(Failure::InvalidIdentifier)
        );
    }

    let invalid = Signup {
        email: "a@@example.invalid",
        ..form()
    };
    assert_eq!(
        payload(&invalid, OPEN, true).err(),
        Some(Failure::InvalidEmail)
    );
    assert_eq!(
        mail_address(invalid.email, OPEN).err(),
        Some(Failure::InvalidEmail)
    );
}

#[test]
fn uses_core_length_units_and_requires_code_regardless_of_send_state() {
    let mut signup = Signup {
        username: &"😀".repeat(20),
        password: &"😀".repeat(10),
        invite: &"a".repeat(32),
        ..form()
    };
    assert!(payload(&signup, OPEN, true).is_ok());
    signup.password = "😀😀😀😀";
    assert!(payload(&signup, OPEN, false).is_ok());
    signup.verification_code = " \u{feff} ";
    for code_sent in [false, true] {
        assert_eq!(
            payload(&signup, OPEN, code_sent).err(),
            Some(Failure::InvalidIdentifier)
        );
    }
}

#[test]
fn only_an_explicit_object_success_on_a_successful_http_status_is_accepted() {
    for mail in [false, true] {
        for json in [
            r#"{"success":true,"message":""}"#,
            " \n{\"success\":true,\"data\":{\"irrelevant\":true}}",
        ] {
            assert_eq!(receipt(200, json.as_bytes(), mail), Ok(()));
        }
        for invalid in [
            "",
            "<html>not JSON</html>",
            "[true,null,null]",
            r#"{"message":"ok"}"#,
            r#"{"success":"true"}"#,
            r#"{"success":1}"#,
            r#"{"success":true,"success":false}"#,
            r#"{"success":true} trailing"#,
            r#"{"success":false,"data":{"success":true}}"#,
        ] {
            assert!(receipt(200, invalid.as_bytes(), mail).is_err());
        }
        for status in [301, 400, 403, 409, 500] {
            assert!(receipt(status, br#"{"success":true}"#, mail).is_err());
        }
        assert_eq!(receipt(429, b"", mail), Err(Failure::RateLimited));
        assert_eq!(
            receipt(429, br#"{"success":true}"#, mail),
            Err(Failure::RateLimited)
        );
    }
}

#[test]
fn failure_reasons_are_local_and_do_not_echo_untrusted_text() {
    for (json, expected) in [
        (
            r#"{"success":false,"message_key":"Username already exists","message":"other"}"#,
            Failure::UsernameTaken,
        ),
        (
            r#"{"success":false,"message":"user.exists"}"#,
            Failure::UsernameTaken,
        ),
        (
            r#"{"success":false,"message":"该用户名已被占用"}"#,
            Failure::UsernameTaken,
        ),
        (
            r#"{"success":false,"message":"The email address has already been registered"}"#,
            Failure::EmailTaken,
        ),
        (
            r#"{"success":false,"message":"该邮箱已被注册"}"#,
            Failure::EmailTaken,
        ),
        (
            r#"{"success":false,"message":"Turnstile verification failed"}"#,
            Failure::RegistrationOnWebsite,
        ),
        (
            r#"{"success":false,"message":"请求过于频繁，请稍后重试"}"#,
            Failure::RateLimited,
        ),
        (
            r#"{"success":false,"message":"Registration is disabled"}"#,
            Failure::RegistrationClosed,
        ),
    ] {
        for mail in [false, true] {
            assert_eq!(receipt(200, json.as_bytes(), mail), Err(expected));
        }
    }
    let rejection = br#"{"success":false,"message":"untrusted-secret-sentinel"}"#;
    assert_eq!(receipt(200, rejection, false), Err(Failure::Unknown));
    assert_eq!(receipt(200, rejection, true), Err(Failure::MailRejected));
}
