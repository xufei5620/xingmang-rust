//! Revocable permission for one user-initiated install. A worker keeps weak
//! references only. Even signing back into the same account invalidates it.
use crate::{
    AccountId, Balance, Bearer, Call, Client, Failure, Session, now, reports::ReportKind,
    subscriptions::subscriptions, transport::Body,
};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use xingmang_billing_core::projection::{SubscriptionState, resolve_usable_subscription};
use xingmang_install_core::Eligibility;

const REUSE: Duration = Duration::from_secs(300);

pub struct Installation {
    pub(crate) owner: Client,
    pub(crate) provisioning: Arc<crate::provision::AccountWork>,
    account: AccountId,
    auth: Weak<Bearer>,
    active: Weak<()>,
    approved: Arc<Mutex<Option<Instant>>>,
    // A failed eligibility lookup may trigger many phase callbacks within
    // this one job. Do not carry an ambiguous result to the next install.
    checked: Mutex<Option<(Instant, Eligibility)>>,
}

pub(crate) struct Answer {
    pub status: u16,
    pub body: Body,
    pub server_ms: Option<i64>,
}

impl Session {
    pub fn installation(&self) -> Result<Installation, Failure> {
        if self.expired() {
            return Err(Failure::SessionLost);
        }
        Ok(Installation {
            owner: self.owner.clone(),
            provisioning: self.provisioning.clone(),
            account: self.profile.account,
            active: Arc::downgrade(self.active.as_ref().ok_or(Failure::SessionLost)?),
            auth: Arc::downgrade(self.auth.as_ref().ok_or(Failure::SessionLost)?),
            approved: self.approved_install.clone(),
            checked: Mutex::new(None),
        })
    }
}

impl Installation {
    pub fn account(&self) -> AccountId {
        self.account
    }
    pub fn line(&self) -> xingmang_route_policy::Line {
        self.owner.route.line
    }
    pub fn current(&self) -> bool {
        self.authorized().is_ok()
    }

    pub(crate) fn authorized(&self) -> Result<Arc<Bearer>, Failure> {
        if self.active.strong_count() == 0 {
            return Err(Failure::Stale);
        }
        let auth = self.auth.upgrade().ok_or(Failure::SessionLost)?;
        if auth.account != self.account
            || self.owner.realm() != auth.account.realm()
            || auth.expires_at_ms.is_some_and(|deadline| deadline <= now())
        {
            return Err(Failure::SessionLost);
        }
        Ok(auth)
    }

    /// Only the background installer calls this, never a GPUI render. The
    /// guard coalesces concurrent checks for this installation. Do not ask for
    /// usage history or plans merely to decide whether to enable the installer.
    pub fn eligibility(&self) -> Eligibility {
        if !self.current() {
            return Eligibility::SignedOut;
        }
        let Ok(mut cached) = self.checked.lock() else {
            return Eligibility::Restoring;
        };
        let Ok(mut approved) = self.approved.lock() else {
            return Eligibility::Restoring;
        };
        if !self.current() {
            return Eligibility::SignedOut;
        }
        if approved.is_some_and(|time| time.elapsed() < REUSE) {
            return Eligibility::Allowed;
        }
        if let Some((time, prior)) = *cached
            && time.elapsed() < Duration::from_secs(10)
        {
            return if self.current() {
                prior
            } else {
                Eligibility::SignedOut
            };
        }
        let result = match self.read() {
            Ok(result) => result,
            Err(
                Failure::SessionLost | Failure::Stale | Failure::Restricted | Failure::WrongRealm,
            ) => Eligibility::SignedOut,
            Err(_) => Eligibility::Unknown,
        };
        if !self.current() {
            return Eligibility::SignedOut;
        }
        if result == Eligibility::Allowed {
            *approved = Some(Instant::now());
            *cached = None;
        } else {
            *approved = None;
            *cached = Some((Instant::now(), result));
        }
        result
    }

    fn read(&self) -> Result<Eligibility, Failure> {
        let auth = self.authorized()?;
        let profile = self.owner.get_profile(&auth)?;
        self.authorized()?;
        let (positive, unit) = match profile.balance {
            Balance::Legacy { amount } if amount.is_finite() => (amount > 0., 1),
            Balance::Xingmang {
                remaining: Some(remaining),
                ..
            } => {
                let response = self.owner.request(Call::Status)?;
                self.authorized()?;
                if response.status != 200 {
                    return Ok(Eligibility::Unknown);
                }
                let Some(unit) = crate::reports::unit(&response.body) else {
                    return Ok(Eligibility::Unknown);
                };
                (remaining > 0, unit)
            }
            _ => return Ok(Eligibility::Unknown),
        };
        if positive {
            return Ok(Eligibility::Allowed);
        }
        let answer = self
            .owner
            .request(Call::Report(&auth, ReportKind::Subscriptions))?;
        self.authorized()?;
        match answer.status {
            200 => (),
            401 | 403 => return Err(Failure::SessionLost),
            _ => return Ok(Eligibility::Unknown),
        }
        let loaded = subscriptions(self.account.realm(), &answer.body, None, Some(unit))?;
        let data = loaded.projections();
        let state = resolve_usable_subscription(Some(&data), loaded.preference, now() as i64);
        Ok(Eligibility::signed_in(
            Some(false),
            match state {
                SubscriptionState::Unknown => None,
                SubscriptionState::Unavailable => Some(false),
                SubscriptionState::Usable { .. } => Some(true),
            },
        ))
    }

    /// The transport is fixed at login. An offline or mocked client never has
    /// access to the HTTPS implementation, even in a combined test build.
    pub fn with_ticket<T>(
        &self,
        key: &str,
        parse: impl FnOnce(u16, &[u8], i64, i64) -> T,
    ) -> Result<T, Failure> {
        if self.eligibility() != Eligibility::Allowed {
            return Err(Failure::Restricted);
        }
        let auth = self.authorized()?;
        let answer = self.owner.wire.ticket(&auth, key)?;
        self.authorized()?;
        if answer.body.len() > 64 * 1024
            || !(200..600).contains(&answer.status)
            || (300..400).contains(&answer.status)
        {
            return Err(Failure::Network);
        }
        let local = now() as i64;
        let result = parse(
            answer.status,
            &answer.body,
            answer.server_ms.unwrap_or(local),
            local,
        );
        self.authorized()?;
        Ok(result)
    }
}

#[cfg(feature = "https")]
mod ticket_transport;
#[cfg(feature = "https")]
impl crate::transport::Https {
    pub(super) fn download_ticket(auth: &Bearer, key: &str) -> Result<Answer, Failure> {
        ticket_transport::request(auth, key)
    }
}
#[cfg(test)]
mod tests;
