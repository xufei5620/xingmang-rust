//! Decode account responses without retaining upstream error text or exposing
//! parser diagnostics. The caller checks the profile against the signed account.

use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use xingmang_account_core::{AccountId, Failure, Realm, RegistrationPolicy};
use zeroize::Zeroizing;

use crate::{Balance, Bearer, Challenge, Profile, Reply};

#[derive(Clone, Copy)]
enum Endpoint {
    Password,
    Factor,
    Profile,
    Registration,
}

#[derive(Deserialize)]
struct Envelope<T> {
    success: Option<bool>,
    code: Option<i64>,
    data: T,
}

#[derive(Deserialize)]
struct Rejection {
    success: bool,
    message: Option<PrivateText>,
}

// Only these fixed password refusals mean the credentials did not match.
// Other HTTP 200 refusals include service and verification failures.
fn rejection(endpoint: Endpoint, bytes: &[u8]) -> Failure {
    let Ok(Rejection {
        success: false,
        message,
    }) = serde_json::from_slice(bytes)
    else {
        return Failure::Network;
    };
    let Some(PrivateText(mut message)) = message else {
        return Failure::Unknown;
    };
    match endpoint {
        Endpoint::Password => match message.as_str() {
            "user.username_or_password_error"
            | "用户名或密码错误，或用户已被封禁"
            | "Username or password is incorrect, or user has been banned"
            | "使用者名或密碼錯誤，或使用者已被封禁" => Failure::Credentials,
            _ => Failure::Unknown,
        },
        Endpoint::Factor => {
            message.make_ascii_lowercase();
            let mentions = |words: &[&str]| words.iter().any(|word| message.contains(*word));
            if mentions(&["过期", "重新登录", "expired"]) {
                Failure::FactorExpired
            } else if mentions(&["锁定", "频繁", "locked", "too many"]) {
                Failure::RateLimited
            } else if mentions(&["验证码", "备用码", "code"]) {
                Failure::IncorrectFactor
            } else {
                Failure::Unknown
            }
        }
        _ => Failure::Unknown,
    }
}

fn data<T: DeserializeOwned>(
    realm: Realm,
    endpoint: Endpoint,
    status: u16,
    bytes: &[u8],
) -> Result<T, Failure> {
    if realm == Realm::Xingmang
        && matches!(endpoint, Endpoint::Password | Endpoint::Factor)
        && matches!(status, 409 | 429)
    {
        #[derive(Deserialize)]
        struct Limit<'a> {
            code: &'a str,
        }
        let code = serde_json::from_slice::<Limit<'_>>(bytes)
            .ok()
            .map(|v| v.code);
        match (status, code) {
            (409, Some("AUTH_SESSION_LIMIT")) => return Err(Failure::SessionLimit),
            (429, Some("AUTH_SESSION_ISSUANCE_LIMIT")) => return Err(Failure::IssuanceLimit),
            _ => {}
        }
    }
    match status {
        200..=299 => {}
        401 => {
            return Err(match endpoint {
                Endpoint::Password => Failure::Credentials,
                Endpoint::Factor => Failure::FactorExpired,
                Endpoint::Profile => Failure::SessionLost,
                Endpoint::Registration => Failure::RegistrationNotReady,
            });
        }
        403 => return Err(Failure::Restricted),
        408 | 504 => return Err(Failure::Timeout),
        429 => return Err(Failure::RateLimited),
        _ => return Err(Failure::Network),
    }

    // Keep the two success markers mutually exclusive. A login must never
    // change the selected realm based on the shape of an unexpected response.
    if let Ok(envelope) = serde_json::from_slice::<Envelope<T>>(bytes) {
        match (realm, envelope.success, envelope.code) {
            (Realm::Xingmang, Some(true), None) | (Realm::Legacy, None, Some(0)) => {
                return Ok(envelope.data);
            }
            _ => {}
        }
    }
    Err(match realm {
        Realm::Xingmang => rejection(endpoint, bytes),
        Realm::Legacy => Failure::Network,
    })
}

struct PrivateText(Zeroizing<String>);

impl<'de> Deserialize<'de> for PrivateText {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(|text| Self(Zeroizing::new(text)))
    }
}

impl PrivateText {
    fn opaque(self, max: usize) -> Option<Zeroizing<String>> {
        (!self.0.is_empty() && self.0.len() <= max && self.0.bytes().all(|b| b.is_ascii_graphic()))
            .then_some(self.0)
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Expiry {
    Seconds(u64),
    Timestamp(String),
}

impl Expiry {
    fn millis(self) -> Result<u64, Failure> {
        match self {
            Self::Seconds(seconds) => seconds.checked_mul(1000).ok_or(Failure::Network),
            Self::Timestamp(value) => OffsetDateTime::parse(&value, &Rfc3339)
                .ok()
                .and_then(|time| (time.unix_timestamp_nanos() / 1_000_000).try_into().ok())
                .ok_or(Failure::Network),
        }
    }
}

#[derive(Deserialize)]
struct Method {
    method: String,
    available: Option<bool>,
}

#[derive(Deserialize)]
struct XingmangLogin {
    #[serde(default)]
    require_2fa: bool,
    #[serde(default)]
    require_verification: bool,
    methods: Option<Vec<Method>>,
    flow_token: Option<PrivateText>,
    expires_at: Option<u64>,
    user: Option<XingmangUser>,
    access_token: Option<PrivateText>,
    access_expires_at: Option<Expiry>,
}

impl XingmangLogin {
    fn challenge(self, now_ms: u64) -> Result<Reply, Failure> {
        if !self.require_2fa
            && self.methods.is_some_and(|methods| {
                !methods
                    .iter()
                    .any(|m| m.method == "2fa" && m.available != Some(false))
            })
        {
            return Err(Failure::WebsiteRequired);
        }
        let flow = self
            .flow_token
            .and_then(|text| text.opaque(512))
            .ok_or(Failure::WebsiteRequired)?;
        let limit = now_ms.saturating_add(5 * 60_000);
        let expires_at_ms = self
            .expires_at
            .map_or(limit, |seconds| seconds.saturating_mul(1000).min(limit));
        if expires_at_ms <= now_ms {
            return Err(Failure::FactorExpired);
        }
        Ok(Reply::Factor(Challenge {
            flow,
            expires_at_ms,
        }))
    }
}

#[derive(Deserialize)]
struct LegacyLogin {
    #[serde(default)]
    requires_2fa: bool,
    user: Option<LegacyUser>,
    access_token: Option<PrivateText>,
    token_type: Option<String>,
    expires_in: Option<u64>,
}

pub(crate) fn login(
    realm: Realm,
    status: u16,
    bytes: &[u8],
    now_ms: u64,
    factor: bool,
) -> Result<Reply, Failure> {
    let (profile, token, expires_at_ms) = match realm {
        Realm::Xingmang => {
            let endpoint = if factor {
                Endpoint::Factor
            } else {
                Endpoint::Password
            };
            let reply: XingmangLogin = data(realm, endpoint, status, bytes)?;
            if reply.require_2fa || reply.require_verification {
                if factor {
                    return Err(Failure::WebsiteRequired);
                }
                return reply.challenge(now_ms);
            }
            (
                reply.user.ok_or(Failure::Network)?.profile()?,
                reply.access_token,
                reply.access_expires_at.map(Expiry::millis).transpose()?,
            )
        }
        Realm::Legacy => {
            if factor {
                return Err(Failure::WebsiteRequired);
            }
            let reply: LegacyLogin = data(realm, Endpoint::Password, status, bytes)?;
            if reply.requires_2fa {
                return Err(Failure::WebsiteRequired);
            }
            if !reply
                .token_type
                .is_some_and(|kind| kind.eq_ignore_ascii_case("bearer"))
            {
                return Err(Failure::Network);
            }
            let expires_at_ms = match reply.expires_in {
                None => None,
                Some(0) => return Err(Failure::Network),
                Some(seconds) => Some(
                    seconds
                        .checked_mul(1000)
                        .and_then(|duration| now_ms.checked_add(duration))
                        .ok_or(Failure::Network)?,
                ),
            };
            (
                reply.user.ok_or(Failure::Network)?.profile()?,
                reply.access_token,
                expires_at_ms,
            )
        }
    };
    let token = token
        .and_then(|text| text.opaque(8192))
        .ok_or(Failure::Network)?;
    if expires_at_ms.is_some_and(|expiry| expiry <= now_ms) {
        return Err(Failure::SessionLost);
    }
    Ok(Reply::Signed(Bearer {
        account: profile.account,
        token,
        expires_at_ms,
    }))
}

fn field(value: Option<String>, limit: usize) -> Result<Option<String>, Failure> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.encode_utf16().count() > limit || value.chars().any(char::is_control) {
        return Err(Failure::Network);
    }
    let text = value.trim();
    Ok((!text.is_empty()).then(|| text.to_owned()))
}

// Missing and explicitly zero mean different things. An explicitly
// malformed counter must still reject the response.
fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
struct XingmangUser {
    id: u64,
    username: String,
    email: Option<String>,
    #[serde(default, deserialize_with = "present")]
    quota: Option<i64>,
    #[serde(default, deserialize_with = "present")]
    used_quota: Option<i64>,
    #[serde(default, deserialize_with = "present")]
    request_count: Option<u64>,
}

impl XingmangUser {
    fn profile(self) -> Result<Profile, Failure> {
        Ok(Profile {
            account: AccountId::new(Realm::Xingmang, self.id).ok_or(Failure::Network)?,
            name: field(Some(self.username), 256)?.ok_or(Failure::Network)?,
            email: field(self.email, 320)?,
            balance: Balance::Xingmang {
                remaining: self.quota,
                used: self.used_quota,
                requests: self.request_count,
            },
        })
    }
}

#[derive(Deserialize)]
struct LegacyUser {
    id: u64,
    status: String,
    username: Option<String>,
    email: Option<String>,
    balance: f64,
}

impl LegacyUser {
    fn profile(self) -> Result<Profile, Failure> {
        if self.status != "active" {
            return Err(Failure::Restricted);
        }
        if !self.balance.is_finite() || self.balance.abs() > 9_007_199_254_740_991.0 {
            return Err(Failure::Network);
        }
        let email = field(self.email, 320)?;
        let name = field(self.username, 256)?
            .or_else(|| email.clone())
            .filter(|name| name.encode_utf16().count() <= 256)
            .ok_or(Failure::Network)?;
        Ok(Profile {
            account: AccountId::new(Realm::Legacy, self.id).ok_or(Failure::Network)?,
            name,
            email,
            balance: Balance::Legacy {
                amount: self.balance,
            },
        })
    }
}

pub(crate) fn profile(realm: Realm, status: u16, bytes: &[u8]) -> Result<Profile, Failure> {
    match realm {
        Realm::Xingmang => data::<XingmangUser>(realm, Endpoint::Profile, status, bytes)?.profile(),
        Realm::Legacy => data::<LegacyUser>(realm, Endpoint::Profile, status, bytes)?.profile(),
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Registration {
    register_enabled: bool,
    password_register_enabled: bool,
    turnstile_check: bool,
    email_verification: bool,
}

pub(crate) fn registration_status(
    status: u16,
    bytes: &[u8],
) -> Result<RegistrationPolicy, Failure> {
    let flags: Registration = data(Realm::Xingmang, Endpoint::Registration, status, bytes)?;
    Ok(RegistrationPolicy {
        registration: flags.register_enabled,
        password_registration: flags.password_register_enabled,
        browser_check: flags.turnstile_check,
        email_verification: flags.email_verification,
    })
}

#[cfg(test)]
mod tests;
