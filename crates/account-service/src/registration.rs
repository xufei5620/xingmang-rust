//! Wire format for a single, user-initiated signup. No session is issued here.
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use xingmang_account_core::{
    Failure, FieldError, RegistrationInput, RegistrationPolicy, invite_code, is_email,
    normalize_email, validate_registration,
};
use zeroize::Zeroizing;

/// Borrow secrets from the form. Neither this nor the wire body implements Debug.
pub struct Signup<'a> {
    pub email: &'a str,
    pub username: &'a str,
    pub password: &'a str,
    pub verification_code: &'a str,
    pub invite: &'a str,
    pub agreed: bool,
}

#[derive(Serialize)]
struct RegistrationBody<'a> {
    username: &'a str,
    password: &'a str,
    email: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    verification_code: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    aff_code: Option<&'a str>,
}

fn trim_field(value: &str) -> &str {
    // Match account-core's form whitespace, including a pasted BOM.
    value.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

pub(crate) fn payload(
    form: &Signup<'_>,
    policy: RegistrationPolicy,
    code_sent: bool,
) -> Result<Zeroizing<Vec<u8>>, Failure> {
    policy.check()?;
    if !form.agreed {
        return Err(Failure::InvalidIdentifier);
    }

    let code = trim_field(form.verification_code);
    let input = RegistrationInput {
        email: form.email,
        username: form.username,
        password_utf16_len: form.password.encode_utf16().count(),
        code_present: !code.is_empty(),
        code_sent,
        invite: form.invite,
        agreed: form.agreed,
    };
    // The form presents core's per-field errors. Never forward user-entered
    // values or a server message to explain a rejected service call.
    if let Some(error) = validate_registration(&input, policy.email_verification).first() {
        return Err(match error {
            FieldError::Email => Failure::InvalidEmail,
            _ => Failure::InvalidIdentifier,
        });
    }

    let email = normalize_email(form.email);
    let invite = invite_code(form.invite).map_err(|_| Failure::InvalidIdentifier)?;
    let body = RegistrationBody {
        username: trim_field(form.username),
        password: form.password,
        email: &email,
        verification_code: policy.email_verification.then_some(code),
        aff_code: invite.as_deref(),
    };
    let mut bytes = Zeroizing::new(Vec::new());
    serde_json::to_writer(&mut *bytes, &body).map_err(|_| Failure::Unknown)?;
    Ok(bytes)
}

pub(crate) fn mail_address(email: &str, policy: RegistrationPolicy) -> Result<String, Failure> {
    policy.check()?;
    if !policy.email_verification {
        return Err(Failure::RegistrationNotReady);
    }
    let email = normalize_email(email);
    if !is_email(&email) {
        return Err(Failure::InvalidEmail);
    }
    // The existing verification endpoint lowercases the address. The
    // registration endpoint receives the normalized spelling as submitted.
    Ok(email.to_lowercase())
}

#[derive(Deserialize)]
struct Envelope<'a> {
    success: bool,
    #[serde(borrow)]
    message_key: Option<Cow<'a, str>>,
    #[serde(borrow)]
    message: Option<Cow<'a, str>>,
}

pub(crate) fn receipt(status: u16, bytes: &[u8], mail: bool) -> Result<(), Failure> {
    if status == 429 {
        // CriticalRateLimit can return an empty body.
        return Err(Failure::RateLimited);
    }
    if status >= 500 {
        return Err(Failure::Network);
    }
    // A derived struct can also deserialize a positional JSON array. Only
    // accept the API's object envelope, with a literal boolean success field.
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(Failure::Network);
    }
    let response: Envelope<'_> = serde_json::from_slice(bytes).map_err(|_| Failure::Unknown)?;
    if response.success {
        return if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(Failure::Unknown)
        };
    }

    // Older servers send a translated message. Newer ones also include an
    // English message_key. Never interpret message_params or data as a session.
    for text in [response.message_key, response.message]
        .into_iter()
        .flatten()
    {
        if let Some(reason) = rejection(&text) {
            return Err(reason);
        }
    }
    Err(if mail {
        Failure::MailRejected
    } else {
        Failure::Unknown
    })
}

fn rejection(text: &str) -> Option<Failure> {
    let text = text.trim().to_ascii_lowercase();
    let has = |terms: &[&str]| terms.iter().any(|term| text.contains(term));
    if has(&[
        "turnstile",
        "captcha",
        "人机验证",
        "人機驗證",
        "安全验证",
        "安全驗證",
    ]) {
        return Some(Failure::RegistrationOnWebsite);
    }
    if has(&[
        "too many requests",
        "rate limit",
        "too frequent",
        "过于频繁",
        "過於頻繁",
        "限流",
    ]) {
        return Some(Failure::RateLimited);
    }
    if has(&[
        "registration is disabled",
        "registration is closed",
        "关闭了注册",
        "未开放注册",
    ]) {
        return Some(Failure::RegistrationClosed);
    }
    let taken = has(&[
        "already registered",
        "already been registered",
        "already exists",
        "already in use",
        "already taken",
        "已注册",
        "已被注册",
        "已被註冊",
        "已註冊",
        "已存在",
        "已被占用",
        "已被佔用",
    ]);
    if text == "user.exists" || (taken && has(&["username", "user name", "用户名", "用戶名"]))
    {
        return Some(Failure::UsernameTaken);
    }
    if taken && has(&["email", "e-mail", "邮箱", "郵箱", "信箱"]) {
        return Some(Failure::EmailTaken);
    }
    None
}

#[cfg(test)]
mod tests;
