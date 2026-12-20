//! Account calls are bound to one package and one route. A caller receives a
//! checked profile or an opaque in-memory continuation, never an access token.
#![forbid(unsafe_code)]

use crate::transport::{Body, Call, Exchange, Response, Route};
use serde::{Deserialize, Serialize};
use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use xingmang_account_core::{
    AccountId, FactorCode, Failure, Realm, RegistrationPolicy, is_email, normalize_login_account,
    normalize_login_identifier,
};
use xingmang_route_policy::Line;
#[cfg(any(feature = "sample", test))]
mod sample;
mod transport;
use zeroize::Zeroizing;

mod deepseek;
pub mod details;
pub mod filters;
pub mod installation;
pub mod provision;
mod registration;
mod reply;
pub mod reports;
mod subscriptions;
pub use registration::Signup;

pub(crate) struct Bearer {
    pub(crate) account: AccountId,
    pub(crate) token: Zeroizing<String>,
    pub(crate) expires_at_ms: Option<u64>,
}

pub(crate) struct Challenge {
    pub(crate) flow: Zeroizing<String>,
    pub(crate) expires_at_ms: u64,
}

pub(crate) enum Reply {
    Signed(Bearer),
    Factor(Challenge),
}

pub struct Profile {
    pub account: AccountId,
    pub name: String,
    pub email: Option<String>,
    pub balance: Balance,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Balance {
    Xingmang {
        remaining: Option<i64>,
        used: Option<i64>,
        requests: Option<u64>,
    },
    Legacy {
        amount: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Legal {
    Terms,
    Privacy,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

#[derive(Clone)]
pub struct Client {
    route: Route,
    wire: Arc<dyn Exchange>,
}

pub enum Login {
    Verified(Session),
    Factor(SecondStep),
}

/// Tied to its original line. A failed attempt may be retried by the caller
/// until this same deadline. A completed or stale challenge is consumed.
pub struct SecondStep {
    owner: Client,
    challenge: Option<Challenge>,
    deadline: Instant,
}

/// Only borrowed public profile data leaves the service. An in-memory session
/// cannot be cloned, serialized, formatted, or handed to the canvas.
pub struct Session {
    owner: Client,
    auth: Option<Arc<Bearer>>,
    active: Option<Arc<()>>,
    provisioning: Arc<provision::AccountWork>,
    approved_install: Arc<std::sync::Mutex<Option<Instant>>>,
    profile: Profile,
}

fn encode<T: Serialize>(value: &T) -> Result<Body, Failure> {
    serde_json::to_vec(value)
        .map(Zeroizing::new)
        .map_err(|_| Failure::InvalidIdentifier)
}

impl Client {
    #[cfg(feature = "https")]
    pub fn connected(realm: Realm, line: Line) -> Self {
        Self {
            route: Route { realm, line },
            wire: Arc::new(transport::Https),
        }
    }

    #[cfg(any(feature = "sample", test))]
    pub fn sample(realm: Realm) -> Self {
        Self {
            route: Route {
                realm,
                line: Line::preferred(realm),
            },
            wire: Arc::new(sample::Offline),
        }
    }

    pub fn realm(&self) -> Realm {
        self.route.realm
    }
    pub fn host(&self) -> &'static str {
        self.route.host()
    }

    fn request(&self, call: Call<'_>) -> Result<Response, Failure> {
        // Legal text is public and shared by the two packages. Never send a
        // session, user identifier or a callback URL to this common endpoint.
        let route = if matches!(call, Call::Legal(_)) {
            Route {
                realm: Realm::Xingmang,
                line: Line::Primary,
            }
        } else {
            self.route
        };
        call.validate(route)?;
        let limit = call.limit();
        let response = self.wire.send(route, call)?;
        if response.body.len() > limit
            || !(200..600).contains(&response.status)
            || (300..400).contains(&response.status)
        {
            return Err(Failure::Network);
        }
        Ok(response)
    }

    pub fn legal(&self, kind: Legal) -> Result<String, Failure> {
        #[derive(Deserialize)]
        struct Document {
            success: bool,
            data: String,
        }
        let res = self.request(Call::Legal(kind))?;
        if !(200..=299).contains(&res.status) {
            return Err(Failure::Network);
        }
        let doc: Document = serde_json::from_slice(&res.body).map_err(|_| Failure::Network)?;
        if !doc.success {
            return Err(Failure::Network);
        }
        Ok(doc.data.trim().to_owned())
    }

    pub fn registration_status(&self) -> Result<RegistrationPolicy, Failure> {
        let res = self.request(Call::Status)?;
        reply::registration_status(res.status, &res.body)
    }

    pub fn send_code(&self, email: &str, policy: RegistrationPolicy) -> Result<(), Failure> {
        if !self.realm().supports_registration() {
            return Err(Failure::WrongRealm);
        }
        let address = registration::mail_address(email, policy)?;
        let res = self.request(Call::Mail(&address))?;
        registration::receipt(res.status, &res.body, true)
    }

    pub fn signup(
        &self,
        form: &Signup<'_>,
        policy: RegistrationPolicy,
        code_sent: bool,
    ) -> Result<(), Failure> {
        if !self.realm().supports_registration() {
            return Err(Failure::WrongRealm);
        }
        let request = registration::payload(form, policy, code_sent)?;
        let res = self.request(Call::Register(request))?;
        registration::receipt(res.status, &res.body, false)
    }

    /// This is a single explicit password submission. Do not automatically
    /// fail over, re-submit, remember or log an identifier or password.
    pub fn login(&self, login: &str, password: &str, agreed: bool) -> Result<Login, Failure> {
        if !agreed {
            return Err(Failure::InvalidIdentifier);
        }
        let id = normalize_login_account(login);
        if id.is_empty() || password.is_empty() {
            return Err(Failure::MissingLogin);
        }
        normalize_login_identifier(&id)?;
        if password.len() > 16 * 1024 {
            return Err(Failure::InvalidIdentifier);
        }
        #[derive(Serialize)]
        struct Primary<'a> {
            username: &'a str,
            password: &'a str,
        }
        #[derive(Serialize)]
        struct Historical<'a> {
            email: &'a str,
            password: &'a str,
        }
        let body = match self.realm() {
            Realm::Xingmang => encode(&Primary {
                username: &id,
                password,
            })?,
            Realm::Legacy if is_email(&id) => encode(&Historical {
                email: &id,
                password,
            })?,
            Realm::Legacy => return Err(Failure::EmailOnly),
        };
        let res = self.request(Call::Login(body))?;
        let received = now();
        match reply::login(self.realm(), res.status, &res.body, received, false)? {
            Reply::Signed(auth) => self.check(auth).map(Login::Verified),
            Reply::Factor(challenge) => {
                let deadline = Instant::now()
                    + Duration::from_millis(challenge.expires_at_ms.saturating_sub(received));
                Ok(Login::Factor(SecondStep {
                    owner: self.clone(),
                    challenge: Some(challenge),
                    deadline,
                }))
            }
        }
    }

    fn get_profile(&self, auth: &Bearer) -> Result<Profile, Failure> {
        if auth.account.realm() != self.realm() || auth.expires_at_ms.is_some_and(|n| n <= now()) {
            return Err(Failure::SessionLost);
        }
        let res = self.request(Call::User(auth))?;
        let profile = reply::profile(self.realm(), res.status, &res.body)?;
        if profile.account != auth.account || auth.expires_at_ms.is_some_and(|n| n <= now()) {
            return Err(Failure::SessionLost);
        }
        Ok(profile)
    }

    fn check(&self, auth: Bearer) -> Result<Session, Failure> {
        let profile = match self.get_profile(&auth) {
            Ok(profile) => profile,
            Err(e) => {
                self.close(&auth);
                return Err(e);
            }
        };
        Ok(Session {
            owner: self.clone(),
            auth: Some(Arc::new(auth)),
            active: Some(Arc::new(())),
            provisioning: Default::default(),
            approved_install: Default::default(),
            profile,
        })
    }

    fn close(&self, auth: &Bearer) -> bool {
        // The legacy client has local sign-out only.
        if self.realm() == Realm::Legacy {
            return true;
        }
        self.request(Call::Logout(auth)).is_ok_and(|r| {
            if r.status == 204 {
                return true;
            }
            #[derive(Deserialize)]
            struct End {
                success: bool,
            }
            (200..=299).contains(&r.status)
                && serde_json::from_slice::<End>(&r.body).is_ok_and(|r| r.success)
        })
    }
}

impl SecondStep {
    pub fn expired(&self) -> bool {
        self.challenge
            .as_ref()
            .is_none_or(|c| c.expires_at_ms <= now() || Instant::now() >= self.deadline)
    }

    pub fn verify(&mut self, value: &str, backup: bool) -> Result<Session, Failure> {
        if self.expired() {
            self.challenge = None;
            return Err(Failure::FactorExpired);
        }
        if value.len() > 2048 {
            return Err(Failure::InvalidFactor);
        }
        let code = FactorCode::parse(value, backup)?;
        let Some(challenge) = self.challenge.as_ref() else {
            return Err(Failure::FactorExpired);
        };
        #[derive(Serialize)]
        struct Answer<'a> {
            code: &'a str,
            flow_token: &'a str,
        }
        let body = encode(&Answer {
            code: code.as_str(),
            flow_token: &challenge.flow,
        })?;
        let res = self.owner.request(Call::Verify(body))?;
        match reply::login(self.owner.realm(), res.status, &res.body, now(), true) {
            Ok(Reply::Signed(auth)) => {
                let expired = self.expired();
                self.challenge = None;
                if expired {
                    self.owner.close(&auth);
                    return Err(Failure::FactorExpired);
                }
                self.owner.check(auth)
            }
            Ok(Reply::Factor(_)) => {
                self.challenge = None;
                Err(Failure::FactorExpired)
            }
            Err(e) => {
                if !matches!(
                    e,
                    Failure::IncorrectFactor
                        | Failure::RateLimited
                        | Failure::Offline
                        | Failure::Timeout
                        | Failure::Network
                        | Failure::Dns
                ) {
                    self.challenge = None
                }
                Err(e)
            }
        }
    }
}

impl Session {
    pub fn profile(&self) -> &Profile {
        &self.profile
    }
    pub fn expired(&self) -> bool {
        self.auth
            .as_ref()
            .is_none_or(|a| a.expires_at_ms.is_some_and(|limit| limit <= now()))
    }
    /// None if the service gave no deadline. A closed session always has
    /// zero remaining time. The caller must still recheck on each request.
    pub fn remaining(&self) -> Option<Duration> {
        match &self.auth {
            None => Some(Duration::ZERO),
            Some(auth) => auth
                .expires_at_ms
                .map(|limit| Duration::from_millis(limit.saturating_sub(now()))),
        }
    }
    pub fn refresh_profile(&mut self) -> Result<(), Failure> {
        let auth = self.auth.as_ref().ok_or(Failure::SessionLost)?;
        match self.owner.get_profile(auth) {
            Ok(profile) => {
                self.profile = profile;
                Ok(())
            }
            Err(e @ (Failure::SessionLost | Failure::Restricted)) => {
                self.active = None;
                if let Some(stale) = self.auth.take() {
                    self.owner.close(&stale);
                }
                Err(e)
            }
            Err(e) => Err(e),
        }
    }
    /// Consume the local state even if a server-side logout cannot be confirmed.
    pub fn sign_out(mut self) -> bool {
        self.active = None;
        self.auth.take().is_none_or(|a| self.owner.close(&a))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // A login completed after the window closed. Never block the GPUI
        // thread on network I/O and never close a newer account's session.
        self.active = None;
        if let Some(auth) = self.auth.take()
            && auth.account.realm() == Realm::Xingmang
        {
            let owner = self.owner.clone();
            let _ = std::thread::Builder::new()
                .name("account-close".into())
                .spawn(move || owner.close(&auth));
        }
    }
}

#[cfg(test)]
mod tests;
