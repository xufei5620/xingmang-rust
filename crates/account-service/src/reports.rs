//! Explicit, read-only account queries. An in-flight report cannot keep a
//! session active, switch accounts, renew credentials or change server state.
use crate::{
    AccountId, Balance, Bearer, Call, Client, Failure, Profile, Realm, Session,
    details::UsagePage,
    filters::{Filters, LogQuery},
    now,
    subscriptions::subscriptions,
    transport::Body,
};
use std::{
    sync::{Arc, Weak},
    time::{Duration, Instant},
};
use xingmang_billing_core::{
    calendar::Calendar,
    projection::{self, BalanceRunway, BillingPreference, RunwayInput, SubscriptionState},
    usage::{UsageCost, UsageQuery, UsageRange, UsageReport},
};

mod dashboard;
pub(crate) use dashboard::unit;
#[cfg(any(test, feature = "sample"))]
mod practice;
#[cfg(any(test, feature = "sample"))]
pub(super) use practice::{sample, sample_profile};
#[cfg(test)]
mod tests;

#[derive(Clone)]
pub(crate) enum ReportKind {
    Segment(UsageQuery),
    Logs(Arc<LogQuery>, bool),
    Total,
    Subscriptions,
    Plans,
}

impl ReportKind {
    pub(crate) fn path(&self, realm: Realm) -> Result<&'static str, Failure> {
        use Realm::*;
        Ok(match (realm, self) {
            (_, Self::Logs(q, _)) if q.realm() != realm => return Err(Failure::WrongRealm),
            (Xingmang, Self::Logs(_, false)) => "/api/log/self",
            (Xingmang, Self::Logs(_, true)) => "/api/log/self/stat",
            (Legacy, Self::Logs(_, false)) => "/api/v1/usage",
            (Legacy, Self::Logs(_, true)) => "/api/v1/usage/stats",
            (Xingmang, Self::Segment(q))
                if q.start_secs > 0
                    && q.end_secs <= 32_503_680_000
                    && q.start_secs <= q.end_secs
                    && q.end_secs - q.start_secs <= 30 * 86400 =>
            {
                "/api/data/self"
            }
            (Xingmang, Self::Segment(_)) => return Err(Failure::InvalidUsageFilter),
            (Legacy, Self::Total) => "/api/v1/usage/dashboard/stats",
            (Xingmang, Self::Subscriptions) => "/api/subscription/self",
            (Legacy, Self::Subscriptions) => "/api/v1/subscriptions",
            (Xingmang, Self::Plans) => "/api/subscription/plans",
            (Legacy, Self::Plans) => "/api/v1/payment/plans",
            _ => return Err(Failure::WrongRealm),
        })
    }

    #[cfg(any(test, feature = "https"))]
    pub(crate) fn pairs(&self) -> Vec<(&'static str, String)> {
        match self {
            Self::Segment(q) => vec![
                ("start_timestamp", q.start_secs.to_string()),
                ("end_timestamp", q.end_secs.to_string()),
            ],
            Self::Logs(q, stats) => q.pairs(*stats),
            _ => Vec::new(),
        }
    }
}

/// Keep this handle only for the current screen and request. Replacing it
/// prevents later batches and rejects results already in transit.
pub struct ReadHandle {
    _live: Arc<()>,
}

pub struct Reader {
    owner: Client,
    auth: Weak<Bearer>,
    session: Weak<()>,
    request: Weak<()>,
    deadline: Instant,
}

pub enum Spend {
    Trend(Box<UsageReport>),
    AllTime {
        cost_usd: f64,
        requests: u64,
        tokens: u64,
    },
}

pub struct Entries {
    pub owner: AccountId,
    pub filters: Filters,
    pub clock: Calendar,
    pub page: UsagePage,
}

pub struct Plan {
    pub name: Option<String>,
    pub ends_at: String,
    pub used_micro_usd: Option<i64>,
    pub total_micro_usd: Option<i64>,
    pub short: bool,
}

pub struct Overview {
    pub owner: AccountId,
    pub wallet_micro_usd: Option<i64>,
    pub spend: Spend,
    pub loaded_at: String,
    pub subscription_known: bool,
    pub plan: Option<Plan>,
    pub preference: Option<BillingPreference>,
    pub estimate: Option<BalanceRunway>,
    pub skipped: usize,
}

impl Session {
    pub fn reports(&self) -> Result<(ReadHandle, Reader), Failure> {
        if self.expired() {
            return Err(Failure::SessionLost);
        }
        let live = Arc::new(());
        let reader = Reader {
            owner: self.owner.clone(),
            auth: Arc::downgrade(self.auth.as_ref().ok_or(Failure::SessionLost)?),
            session: Arc::downgrade(self.active.as_ref().ok_or(Failure::SessionLost)?),
            request: Arc::downgrade(&live),
            deadline: Instant::now() + Duration::from_secs(20),
        };
        Ok((ReadHandle { _live: live }, reader))
    }
}

impl Reader {
    fn validate(&self) -> Result<Arc<Bearer>, Failure> {
        if self.request.strong_count() == 0 || self.session.strong_count() == 0 {
            return Err(Failure::Stale);
        }
        if Instant::now() >= self.deadline {
            return Err(Failure::Timeout);
        }
        let auth = self.auth.upgrade().ok_or(Failure::SessionLost)?;
        if auth.expires_at_ms.is_some_and(|at| at <= now())
            || self.owner.realm() != auth.account.realm()
        {
            return Err(Failure::SessionLost);
        }
        Ok(auth)
    }

    fn read(&self, kind: ReportKind) -> Result<Body, Failure> {
        let auth = self.validate()?;
        let r = self.owner.request(Call::Report(&auth, kind))?;
        self.validate()?;
        match r.status {
            200..=299 => Ok(r.body),
            401 => Err(Failure::SessionLost),
            403 => Err(Failure::Restricted),
            408 | 504 => Err(Failure::Timeout),
            429 => Err(Failure::RateLimited),
            _ => Err(Failure::Network),
        }
    }

    fn unit(&self) -> Result<Option<u64>, Failure> {
        self.validate()?;
        if self.owner.realm() == Realm::Legacy {
            return Ok(Some(1));
        }
        let r = self.owner.request(Call::Status);
        self.validate()?;
        Ok(r.ok()
            .filter(|v| (200..=299).contains(&v.status))
            .and_then(|s| dashboard::unit(&s.body)))
    }

    fn profile(&self) -> Result<Profile, Failure> {
        let auth = self.validate()?;
        let profile = self.owner.get_profile(&auth)?;
        self.validate()?;
        Ok(profile)
    }

    fn plan(
        &self,
        unit: Option<u64>,
    ) -> Result<Option<crate::subscriptions::Subscriptions>, Failure> {
        // Lack of catalogue data must not invisibly turn into a zero limit.
        let body = match self.read(ReportKind::Subscriptions) {
            Ok(body) => body,
            Err(e @ (Failure::Stale | Failure::SessionLost)) => return Err(e),
            Err(_) => return Ok(None),
        };
        let catalog = match self.read(ReportKind::Plans) {
            Ok(body) => Some(body),
            Err(e @ (Failure::Stale | Failure::SessionLost)) => return Err(e),
            Err(_) => None,
        };
        Ok(subscriptions(
            self.owner.realm(),
            &body,
            catalog.as_ref().map(|b| b.as_slice()),
            unit,
        )
        .ok())
    }

    pub fn entries(
        self,
        filters: Filters,
        range: UsageRange,
        page: u64,
        size: u64,
    ) -> Result<Entries, Failure> {
        let owner = self.validate()?.account;
        let clock =
            Calendar::local((now() / 1000) as i64).map_err(|_| Failure::InvalidUsageFilter)?;
        let realm = self.owner.realm();
        let filters = filters.applied(realm, &clock)?;
        let query = Arc::new(filters.resolve(realm, range, &clock, page, size)?);
        let unit = self.unit()?;
        let rows = self.read(ReportKind::Logs(query.clone(), false))?;
        let stats = self.read(ReportKind::Logs(query, true))?;
        let result = crate::details::details(realm, &rows, &stats, unit)?;
        if page != result.page || result.records.len() > size as usize {
            return Err(Failure::Stale);
        }
        self.validate()?;
        Ok(Entries {
            owner,
            filters,
            clock,
            page: result,
        })
    }

    pub fn overview(self, range: UsageRange) -> Result<Overview, Failure> {
        let clock =
            Calendar::local((now() / 1000) as i64).map_err(|_| Failure::InvalidUsageFilter)?;
        self.overview_at(range, &clock)
    }

    fn overview_at(&self, range: UsageRange, clock: &Calendar) -> Result<Overview, Failure> {
        let profile = self.profile()?;
        let unit = self.unit()?;
        let wallet_micro_usd = match profile.balance {
            Balance::Legacy { amount } => legacy_micro(amount),
            Balance::Xingmang { remaining, .. } => remaining.and_then(|v| {
                let abs = UsageCost::from_quota(v.unsigned_abs(), unit)?.checked_microusd()?;
                Some(if v < 0 { -abs } else { abs })
            }),
        };
        let (spend, skipped) = match self.owner.realm() {
            Realm::Xingmang => {
                let plan = clock.plan(range).map_err(|_| Failure::InvalidUsageFilter)?;
                let (usage, skipped) = dashboard::trend(self, plan, unit)?;
                (Spend::Trend(Box::new(usage)), skipped)
            }
            Realm::Legacy => (dashboard::all_time(&self.read(ReportKind::Total)?)?, 0),
        };
        let data = self.plan(unit)?;
        let timestamp = clock.now() * 1000;
        let preference = data.as_ref().and_then(|s| s.preference);
        let views = data.as_ref().map(|d| d.projections());
        let status =
            projection::resolve_usable_subscription(views.as_deref(), preference, timestamp);
        let plan = views
            .as_ref()
            .and_then(|v| projection::subscription_overview(v, preference, timestamp))
            .map(|p| Plan {
                name: p.name.map(str::to_owned),
                ends_at: clock
                    .date(p.ends_at_ms / 1000)
                    .unwrap_or_else(|| "—".into()),
                used_micro_usd: p.used_micro_usd,
                total_micro_usd: p.total_micro_usd,
                short: p.short,
            });
        // Only a complete seven-day series may inform the runway.
        let estimate = match &spend {
            Spend::Trend(r)
                if skipped == 0
                    && range == UsageRange::Days7
                    && status != SubscriptionState::Unknown
                    && unit.is_some() =>
            {
                projection::build_balance_runway(RunwayInput {
                    wallet_micro_usd,
                    week_usage_micro_usd: r.cost.and_then(UsageCost::checked_microusd),
                    subscription: status,
                    preference: preference.unwrap_or_default(),
                    now_ms: timestamp,
                })
            }
            _ => None,
        };
        self.validate()?;
        Ok(Overview {
            owner: profile.account,
            spend,
            wallet_micro_usd,
            loaded_at: clock.local_time(clock.now()).unwrap_or_default(),
            subscription_known: data.is_some(),
            plan,
            preference,
            estimate,
            skipped,
        })
    }
}

fn legacy_micro(amount: f64) -> Option<i64> {
    let scaled = (amount * 1_000_000.).round();
    (scaled.is_finite() && scaled.abs() < i64::MAX as f64).then_some(scaled as i64)
}
