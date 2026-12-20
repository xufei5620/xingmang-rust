//! 账户余额与订阅的只读推算。金额均为整数微美元，时间均为 Unix 毫秒。
//! 调用方负责站点单位换算、日期解析和套餐名查询。这里不读取系统时间。

pub const MICRO_USD_PER_DOLLAR: i64 = 1_000_000;
pub const LOW_BALANCE_MICRO_USD: i64 = 5 * MICRO_USD_PER_DOLLAR;
pub const LOW_RUNWAY_DAYS: u64 = 7;
pub const SUBSCRIPTION_EXPIRING_DAYS: i64 = 3;
const DAY_MS: i64 = 86_400_000;
const WEEK_MS: i64 = 7 * DAY_MS;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BillingPreference {
    #[default]
    SubscriptionFirst,
    SubscriptionOnly,
    WalletFirst,
    WalletOnly,
}

/// 历史站的月额度按连续 30 天恢复。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    Daily,
    Weekly,
    Monthly,
}

/// 仅在服务端明确报告 limited 时传入上限。未读、未知或不限额用 None。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuotaPeriod {
    pub period: Period,
    pub limit_micro_usd: Option<i64>,
    pub used_micro_usd: Option<i64>,
    pub window_started_at_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubscriptionQuota<'a> {
    /// 总额为零表示不限额。缺失已用金额按星芒站约定视为零。
    Xingmang {
        total_micro_usd: Option<i64>,
        used_micro_usd: Option<i64>,
        next_reset_at_ms: Option<i64>,
    },
    /// 同一方案的日、周、月窗口同时约束消费。
    Historical(&'a [QuotaPeriod]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Subscription<'a> {
    pub active: bool,
    pub group_name: Option<&'a str>,
    pub plan_name: Option<&'a str>,
    pub started_at_ms: Option<i64>,
    /// 无法解析的到期时间传 None，该方案不参与选择。
    pub ends_at_ms: Option<i64>,
    pub quota: SubscriptionQuota<'a>,
}

/// 个人中心按实际持有的订阅展示，即使当前设置为只扣钱包。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubscriptionOverview<'a> {
    pub name: Option<&'a str>,
    pub ends_at_ms: i64,
    pub used_micro_usd: Option<i64>,
    pub total_micro_usd: Option<i64>,
    /// 三天内到期，或剩余不足五美元。
    pub short: bool,
    pub preference: Option<BillingPreference>,
}

/// 续航只计目前能扣费的那一份。未读时不能把钱包为零解释为耗尽。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SubscriptionState {
    #[default]
    Unknown,
    Unavailable,
    Usable {
        /// 不限额或无法核实额度时传 None。
        remaining_micro_usd: Option<i64>,
        ends_at_ms: i64,
        /// 只有在方案到期前会再次恢复的额度才提供此时间。
        resets_at_ms: Option<i64>,
    },
}

#[derive(Clone, Copy)]
struct Usage {
    total: i64,
    used: i64,
}

impl Usage {
    fn left(self) -> i64 {
        (self.total - self.used).max(0)
    }
}

impl QuotaPeriod {
    fn usage(self) -> Option<Usage> {
        let total = self.limit_micro_usd?;
        let used = self.used_micro_usd?;
        (total >= 0 && used >= 0).then_some(Usage { total, used })
    }

    fn reset(self, plan: Subscription<'_>) -> Option<i64> {
        let start = self.window_started_at_ms?;
        match self.period {
            Period::Daily => {
                let ends = plan.ends_at_ms?;
                if plan
                    .started_at_ms
                    .is_some_and(|at| ends.saturating_sub(at) <= DAY_MS)
                {
                    return None;
                }
                start.checked_add(DAY_MS)
            }
            Period::Weekly | Period::Monthly => {
                // 较早的记录用开通当日零点作为首个窗口起点。
                let anchor = plan
                    .started_at_ms
                    .filter(|&at| at > start && at.saturating_sub(start) < DAY_MS)
                    .unwrap_or(start);
                let days = if self.period == Period::Weekly { 7 } else { 30 };
                anchor.checked_add(days * DAY_MS)
            }
        }
    }
}

impl<'a> Subscription<'a> {
    fn usage(self) -> Option<Usage> {
        match self.quota {
            SubscriptionQuota::Xingmang {
                total_micro_usd,
                used_micro_usd,
                ..
            } => {
                let total = total_micro_usd?;
                let used = used_micro_usd.unwrap_or(0);
                (total > 0 && used >= 0).then_some(Usage { total, used })
            }
            SubscriptionQuota::Historical(periods) => periods
                .iter()
                .filter_map(|p| p.usage())
                .filter(|u| u.total > 0)
                .min_by_key(|u| u.total - u.used),
        }
    }

    fn remaining(self) -> Option<i64> {
        match self.quota {
            SubscriptionQuota::Xingmang { .. } => self.usage().map(Usage::left),
            // 换算后不足一微美元的受限窗口无可用额，概览跳过零分母。
            SubscriptionQuota::Historical(periods) => periods
                .iter()
                .filter_map(|p| p.usage())
                .map(Usage::left)
                .min(),
        }
    }

    fn name(self) -> Option<&'a str> {
        [self.group_name, self.plan_name]
            .into_iter()
            .flatten()
            .map(str::trim)
            .find(|s| !s.is_empty())
    }
}

/// 只返回当前时刻之后且早于到期的重置。多个最紧窗口要等到全部恢复。
pub fn subscription_reset_at(plan: &Subscription<'_>, now_ms: i64) -> Option<i64> {
    let end = plan.ends_at_ms?;
    if !plan.active || end <= now_ms {
        return None;
    }
    let upcoming = |at: &i64| now_ms < *at && *at < end;
    match plan.quota {
        SubscriptionQuota::Xingmang {
            next_reset_at_ms, ..
        } => {
            plan.usage()?;
            next_reset_at_ms.filter(upcoming)
        }
        SubscriptionQuota::Historical(periods) => {
            let tightest = plan.remaining()?;
            let mut reset = None;
            for p in periods {
                if p.usage().map(Usage::left) == Some(tightest) {
                    let at = p.reset(*plan).filter(upcoming)?;
                    reset = Some(at.max(reset.unwrap_or(at)));
                }
            }
            reset
        }
    }
}

// 同一到期时间保留输入顺序。概览允许已用完的方案，续航跳过它们。
fn latest<'a>(
    plans: &[Subscription<'a>],
    now_ms: i64,
    usable_only: bool,
) -> Option<(Subscription<'a>, i64)> {
    let mut best = None;
    let mut latest_end = now_ms;
    for &plan in plans {
        let Some(end) = plan.ends_at_ms else { continue };
        if !plan.active || end <= latest_end || (usable_only && plan.remaining() == Some(0)) {
            continue;
        }
        latest_end = end;
        best = Some((plan, end));
    }
    best
}

/// 返回有效且到期最晚的方案。历史站选剩余金额最少的窗口，超用时用量封顶。
pub fn subscription_overview<'a>(
    plans: &[Subscription<'a>],
    preference: Option<BillingPreference>,
    now_ms: i64,
) -> Option<SubscriptionOverview<'a>> {
    let (plan, end) = latest(plans, now_ms, false)?;
    let usage = plan.usage();
    Some(SubscriptionOverview {
        name: plan.name(),
        ends_at_ms: end,
        used_micro_usd: usage.map(|u| u.used.min(u.total)),
        total_micro_usd: usage.map(|u| u.total),
        short: end.saturating_sub(now_ms) <= SUBSCRIPTION_EXPIRING_DAYS * DAY_MS
            || usage.is_some_and(|u| u.left() < LOW_BALANCE_MICRO_USD),
        preference,
    })
}

/// None 表示订阅读取尚未完成或失败。Some(&[]) 才表示确认没有订阅。
pub fn resolve_usable_subscription(
    plans: Option<&[Subscription<'_>]>,
    preference: Option<BillingPreference>,
    now_ms: i64,
) -> SubscriptionState {
    let Some(plans) = plans else {
        return SubscriptionState::Unknown;
    };
    if preference == Some(BillingPreference::WalletOnly) {
        return SubscriptionState::Unavailable;
    }
    let Some((plan, end)) = latest(plans, now_ms, true) else {
        return SubscriptionState::Unavailable;
    };
    SubscriptionState::Usable {
        remaining_micro_usd: plan.remaining(),
        ends_at_ms: end,
        resets_at_ms: subscription_reset_at(&plan, now_ms),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RunwayInput {
    pub wallet_micro_usd: Option<i64>,
    /// 过去七天的总消费。缺失、零或负值都不能作为日均消费。
    pub week_usage_micro_usd: Option<i64>,
    pub subscription: SubscriptionState,
    pub preference: BillingPreference,
    pub now_ms: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BalanceRunway {
    /// 账面可用金额。到期可能使实际可消费的金额更少。
    pub usable_micro_usd: Option<i64>,
    /// 向下取整的可用天数，超出范围时封顶为 u64::MAX。未知或不宜估算时留空。
    pub days: Option<u64>,
    pub low: bool,
    /// 已确认无可扣订阅且钱包耗尽。无消费记录时也能独立判断。
    pub empty: bool,
}

/// 以“毫秒 × 周消费额”为单位比较预算和有效期，最后只做一次整除。
/// 这样两段各可用半天时不会少算一天，恰好七天也不会被误报为不足七天。
fn estimate(
    wallet: i64,
    quota: i64,
    week: i64,
    lifetime_ms: i128,
    preference: BillingPreference,
) -> (u64, bool) {
    let wallet = i128::from(wallet) * i128::from(WEEK_MS);
    let quota = i128::from(quota) * i128::from(WEEK_MS);
    let until_expiry = lifetime_ms * i128::from(week);
    let (budget, expiry_limited) = match preference {
        BillingPreference::SubscriptionOnly => (quota.min(until_expiry), quota > until_expiry),
        BillingPreference::WalletOnly => (wallet, false),
        BillingPreference::WalletFirst if wallet >= until_expiry => (wallet, false),
        BillingPreference::WalletFirst => {
            let combined = wallet + quota;
            (combined.min(until_expiry), combined > until_expiry)
        }
        BillingPreference::SubscriptionFirst => (wallet + quota.min(until_expiry), false),
    };
    let days = budget / (i128::from(DAY_MS) * i128::from(week));
    (u64::try_from(days).unwrap_or(u64::MAX), expiry_limited)
}

/// 钱包未读返回 None。额度不确定、将周期性恢复、只扣订阅却无可用方案时，
/// 返回中性结果，避免误报低余额。负钱包按零计，金额相加溢出时保持中性。
pub fn build_balance_runway(input: RunwayInput) -> Option<BalanceRunway> {
    let wallet = input.wallet_micro_usd?.max(0);
    let neutral = Some(BalanceRunway::default());
    let (wallet, quota, lifetime_ms, preference) = match input.subscription {
        SubscriptionState::Unknown => return neutral,
        SubscriptionState::Usable {
            remaining_micro_usd,
            ends_at_ms,
            resets_at_ms,
        } if input.preference != BillingPreference::WalletOnly
            && ends_at_ms > input.now_ms
            && remaining_micro_usd != Some(0) =>
        {
            let Some(quota) = remaining_micro_usd else {
                return neutral;
            };
            if quota < 0 || resets_at_ms.is_some_and(|at| input.now_ms < at && at < ends_at_ms) {
                return neutral;
            }
            let wallet = if input.preference == BillingPreference::SubscriptionOnly {
                0
            } else {
                wallet
            };
            (
                wallet,
                quota,
                i128::from(ends_at_ms) - i128::from(input.now_ms),
                input.preference,
            )
        }
        _ if input.preference == BillingPreference::SubscriptionOnly => return neutral,
        _ => (wallet, 0, 0, BillingPreference::WalletOnly),
    };
    let Some(usable) = wallet.checked_add(quota) else {
        return neutral;
    };
    let (days, low) = match input.week_usage_micro_usd {
        Some(week) if week > 0 => {
            let (days, expiry_limited) = estimate(wallet, quota, week, lifetime_ms, preference);
            (Some(days), days < LOW_RUNWAY_DAYS && !expiry_limited)
        }
        _ => (None, usable < LOW_BALANCE_MICRO_USD),
    };
    Some(BalanceRunway {
        usable_micro_usd: Some(usable),
        days,
        low,
        empty: usable == 0,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BalanceTier {
    Neutral,
    Zero,
    Bad,
    Warn,
    Ok,
}

/// 钱包金额档位与按天数判断的低余额提示相互独立。传入当前可扣订阅状态。
pub fn balance_tier(wallet_micro_usd: Option<i64>, subscription: SubscriptionState) -> BalanceTier {
    if matches!(subscription, SubscriptionState::Usable { .. }) {
        return BalanceTier::Ok;
    }
    let Some(wallet) = wallet_micro_usd else {
        return BalanceTier::Neutral;
    };
    if wallet >= 20 * MICRO_USD_PER_DOLLAR {
        BalanceTier::Ok
    } else if subscription == SubscriptionState::Unknown {
        BalanceTier::Neutral
    } else if wallet <= 0 {
        BalanceTier::Zero
    } else if wallet < LOW_BALANCE_MICRO_USD {
        BalanceTier::Bad
    } else {
        BalanceTier::Warn
    }
}

/// 三十天为满量程，四舍五入后最少保留 6%。
pub fn balance_runway_meter(days: u64) -> u8 {
    let percent = (days.min(30) * 100 + 15) / 30;
    u8::try_from(percent.max(6)).unwrap_or(100)
}

/// 对应预计使用时长的四种提示。低余额标记单独由 BalanceRunway::low 决定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunwayHint {
    Empty,
    UnderOneDay,
    Days(u64),
    OverOneYear,
}

impl BalanceRunway {
    /// 没有天数时留空，避免把缺少用量数据误写成“不足一天”。
    pub fn hint(self) -> Option<RunwayHint> {
        Some(match self.days? {
            0 if self.empty => RunwayHint::Empty,
            0 => RunwayHint::UnderOneDay,
            366.. => RunwayHint::OverOneYear,
            days => RunwayHint::Days(days),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use BillingPreference::*;
    use SubscriptionState::{Unavailable, Unknown, Usable};

    const USD: i64 = MICRO_USD_PER_DOLLAR;
    const DAY: i64 = DAY_MS;

    fn input(wallet: i64, week: i64) -> RunwayInput {
        RunwayInput {
            wallet_micro_usd: Some(wallet),
            week_usage_micro_usd: Some(week),
            subscription: Unavailable,
            ..RunwayInput::default()
        }
    }

    fn plan_input(
        wallet: i64,
        quota: i64,
        life: i64,
        preference: BillingPreference,
    ) -> RunwayInput {
        RunwayInput {
            preference,
            subscription: Usable {
                remaining_micro_usd: Some(quota),
                ends_at_ms: life,
                resets_at_ms: None,
            },
            ..input(wallet, 7 * USD)
        }
    }

    fn plan(total: i64, used: i64, end: i64) -> Subscription<'static> {
        Subscription {
            active: true,
            group_name: None,
            plan_name: Some(" 月卡 "),
            started_at_ms: Some(0),
            ends_at_ms: Some(end),
            quota: SubscriptionQuota::Xingmang {
                total_micro_usd: Some(total),
                used_micro_usd: Some(used),
                next_reset_at_ms: None,
            },
        }
    }

    fn period(period: Period, total: i64, used: i64) -> QuotaPeriod {
        QuotaPeriod {
            period,
            limit_micro_usd: Some(total),
            used_micro_usd: Some(used),
            window_started_at_ms: Some(0),
        }
    }

    #[test]
    fn wallet_uses_seven_day_average_and_exact_thresholds() {
        for (wallet, week, days, low) in [
            (30 * USD, 14 * USD, 15, false),
            (60 * USD, 70 * USD, 6, true),
            (3 * USD, 700_000, 30, false),
            (7 * USD - 1, 7 * USD, 6, true),
            (7 * USD, 7 * USD, 7, false),
            (1, 1, 7, false),
        ] {
            let result = build_balance_runway(input(wallet, week)).unwrap();
            assert_eq!(result.usable_micro_usd, Some(wallet));
            assert_eq!((result.days, result.low), (Some(days), low));
        }
        for week in [None, Some(0), Some(-1)] {
            for (wallet, low) in [(5 * USD - 1, true), (5 * USD, false)] {
                let r = build_balance_runway(RunwayInput {
                    week_usage_micro_usd: week,
                    ..input(wallet, 0)
                })
                .unwrap();
                assert_eq!((r.days, r.low, r.hint()), (None, low, None));
            }
        }
    }

    #[test]
    fn expiry_caps_only_the_time_during_which_the_plan_can_pay() {
        for (preference, wallet, quota, life, days, low) in [
            (SubscriptionOnly, 100, 56, 10 * DAY, 10, false),
            (SubscriptionOnly, 100, 3, 10 * DAY, 3, true),
            (SubscriptionOnly, 100, 56, DAY / 2, 0, false),
            (SubscriptionOnly, 0, 3, 3 * DAY, 3, true),
            (SubscriptionFirst, 5, 56, 10 * DAY, 15, false),
            (SubscriptionFirst, 5, 6, 10 * DAY, 11, false),
            (SubscriptionFirst, 1, 56, 3 * DAY, 4, true),
            (WalletFirst, 20, 56, 10 * DAY, 20, false),
            (WalletFirst, 3, 56, 10 * DAY, 10, false),
            (WalletFirst, 3, 56, 5 * DAY, 5, false),
            (WalletFirst, 3, 4, 10 * DAY, 7, false),
            (WalletOnly, 3, 56, 10 * DAY, 3, true),
        ] {
            let r = build_balance_runway(plan_input(wallet * USD, quota * USD, life, preference))
                .unwrap();
            assert_eq!((r.days, r.low, r.empty), (Some(days), low, false));
            let available = match preference {
                SubscriptionOnly => quota,
                WalletOnly => wallet,
                _ => wallet + quota,
            };
            assert_eq!(r.usable_micro_usd, Some(available * USD));
        }
        let half = plan_input(USD / 2, 5 * USD, DAY / 2, SubscriptionFirst);
        assert_eq!(build_balance_runway(half).unwrap().days, Some(1));
    }

    #[test]
    fn unread_unlimited_or_renewing_quota_does_not_trigger_an_alert() {
        let absent_wallet = RunwayInput {
            wallet_micro_usd: None,
            ..plan_input(0, USD, DAY, SubscriptionOnly)
        };
        assert_eq!(build_balance_runway(absent_wallet), None);
        for subscription in [
            Unknown,
            Usable {
                remaining_micro_usd: None,
                ends_at_ms: DAY,
                resets_at_ms: None,
            },
            Usable {
                remaining_micro_usd: Some(USD),
                ends_at_ms: DAY,
                resets_at_ms: Some(DAY / 2),
            },
        ] {
            for preference in [SubscriptionFirst, SubscriptionOnly, WalletFirst] {
                let data = RunwayInput {
                    subscription,
                    preference,
                    ..input(0, 56 * USD)
                };
                assert_eq!(build_balance_runway(data), Some(BalanceRunway::default()));
            }
        }
        for data in [
            RunwayInput {
                preference: SubscriptionOnly,
                ..input(100 * USD, 7 * USD)
            },
            plan_input(100 * USD, 0, DAY, SubscriptionOnly),
            plan_input(100 * USD, USD, 0, SubscriptionOnly),
        ] {
            assert_eq!(build_balance_runway(data), Some(BalanceRunway::default()));
        }
    }

    #[test]
    fn spent_wallet_is_distinct_from_a_fractional_day_and_unread_usage() {
        for (wallet, expected) in [
            (-1, RunwayHint::Empty),
            (0, RunwayHint::Empty),
            (1, RunwayHint::UnderOneDay),
            (365 * USD, RunwayHint::Days(365)),
            (366 * USD, RunwayHint::OverOneYear),
        ] {
            assert_eq!(
                build_balance_runway(input(wallet, 7 * USD)).unwrap().hint(),
                Some(expected)
            );
        }
        let empty = build_balance_runway(input(0, 0)).unwrap();
        assert!(empty.empty && empty.low && empty.hint().is_none());
        let plan = plan_input(0, USD / 10, DAY, SubscriptionFirst);
        assert_eq!(
            build_balance_runway(plan).unwrap().hint(),
            Some(RunwayHint::UnderOneDay)
        );
        assert_eq!(
            [0, 2, 15, 30, u64::MAX].map(balance_runway_meter),
            [6, 7, 50, 100, 100]
        );
    }

    #[test]
    fn wallet_tier_is_independent_of_usage_and_waits_for_subscription() {
        use BalanceTier::*;
        for (wallet, tier) in [
            (-1, Zero),
            (0, Zero),
            (5 * USD - 1, Bad),
            (5 * USD, Warn),
            (20 * USD - 1, Warn),
            (20 * USD, Ok),
        ] {
            assert_eq!(balance_tier(Some(wallet), Unavailable), tier);
            assert_eq!(
                balance_tier(Some(wallet), Unknown),
                if tier == Ok { Ok } else { Neutral }
            );
        }
        assert_eq!(balance_tier(None, Unavailable), Neutral);
        assert_eq!(
            balance_tier(None, plan_input(0, USD, DAY, WalletFirst).subscription),
            Ok
        );
    }

    #[test]
    fn overview_shows_last_active_plan_even_when_spent_or_wallet_only() {
        let earlier = plan(20 * USD, 5 * USD, 10 * DAY);
        let later = Subscription {
            group_name: Some("  专享  "),
            ..plan(10 * USD, 11 * USD, 20 * DAY)
        };
        let invalid = [
            Subscription {
                active: false,
                ..plan(10 * USD, 0, 40 * DAY)
            },
            Subscription {
                ends_at_ms: None,
                ..earlier
            },
            plan(10 * USD, 0, 0),
        ];
        assert!(subscription_overview(&invalid, None, 0).is_none());
        let plans = [earlier, later, plan(USD, 0, 20 * DAY), invalid[0]];
        let overview = subscription_overview(&plans, Some(WalletOnly), 0).unwrap();
        assert_eq!(overview.name, Some("专享"));
        assert_eq!(overview.preference, Some(WalletOnly));
        assert_eq!(overview.ends_at_ms, 20 * DAY);
        assert_eq!(overview.used_micro_usd, Some(10 * USD));
        assert!(overview.short);
        assert_eq!(
            resolve_usable_subscription(Some(&plans), Some(WalletOnly), 0),
            Unavailable
        );
        assert_eq!(
            resolve_usable_subscription(Some(&plans[..2]), None, 0),
            Usable {
                remaining_micro_usd: Some(15 * USD),
                ends_at_ms: 10 * DAY,
                resets_at_ms: None,
            }
        );
        assert_eq!(resolve_usable_subscription(None, None, 0), Unknown);
        assert_eq!(resolve_usable_subscription(Some(&[]), None, 0), Unavailable);
    }

    #[test]
    fn renewal_thresholds_include_three_days_but_exclude_five_dollars() {
        for (left, life, short) in [
            (5 * USD, 3 * DAY, true),
            (5 * USD, 3 * DAY + 1, false),
            (5 * USD - 1, 4 * DAY, true),
        ] {
            let s = Subscription {
                group_name: Some("  "),
                ..plan(20 * USD, 20 * USD - left, life)
            };
            let view = subscription_overview(&[s], Some(WalletFirst), 0).unwrap();
            assert_eq!(view.name, Some("月卡"));
            assert_eq!(view.short, short);
            assert_eq!(view.total_micro_usd, Some(20 * USD));
        }
        let unlimited = plan(0, USD, 4 * DAY);
        let view = subscription_overview(&[unlimited], None, 0).unwrap();
        assert_eq!(
            (view.used_micro_usd, view.total_micro_usd, view.short),
            (None, None, false)
        );
    }

    #[test]
    fn only_upcoming_resets_before_expiry_suppress_the_estimate() {
        for (at, expected) in [(0, None), (1, Some(1)), (DAY, None), (DAY + 1, None)] {
            let s = Subscription {
                quota: SubscriptionQuota::Xingmang {
                    total_micro_usd: Some(USD),
                    used_micro_usd: None,
                    next_reset_at_ms: Some(at),
                },
                ..plan(0, 0, DAY)
            };
            let state = resolve_usable_subscription(Some(&[s]), None, 0);
            assert_eq!(
                state,
                Usable {
                    remaining_micro_usd: Some(USD),
                    ends_at_ms: DAY,
                    resets_at_ms: expected
                }
            );
            let result = build_balance_runway(RunwayInput {
                subscription: state,
                ..input(0, 7 * USD)
            })
            .unwrap();
            assert_eq!(result.days, expected.is_none().then_some(1));
        }
    }

    #[test]
    fn history_uses_lowest_amount_left_and_waits_for_all_tied_windows() {
        let periods = [
            period(Period::Daily, 10 * USD, 2 * USD),
            period(Period::Monthly, 100 * USD, 95 * USD),
            QuotaPeriod {
                limit_micro_usd: None,
                ..period(Period::Weekly, 0, 3 * USD)
            },
            QuotaPeriod {
                used_micro_usd: None,
                ..period(Period::Weekly, USD, 0)
            },
        ];
        let history = Subscription {
            quota: SubscriptionQuota::Historical(&periods),
            ..plan(0, 0, 31 * DAY)
        };
        let view = subscription_overview(&[history], None, 0).unwrap();
        assert_eq!(
            (view.used_micro_usd, view.total_micro_usd),
            (Some(95 * USD), Some(100 * USD))
        );
        assert!(!view.short);
        assert_eq!(subscription_reset_at(&history, 0), Some(30 * DAY));
        let tied = [period(Period::Daily, 5, 5), period(Period::Weekly, 6, 6)];
        let history = Subscription {
            quota: SubscriptionQuota::Historical(&tied),
            ..history
        };
        assert_eq!(subscription_reset_at(&history, 0), Some(7 * DAY));
        assert_eq!(
            resolve_usable_subscription(Some(&[history]), None, 0),
            Unavailable
        );
        assert_eq!(
            subscription_reset_at(
                &Subscription {
                    ends_at_ms: Some(7 * DAY),
                    ..history
                },
                0
            ),
            None
        );
    }

    #[test]
    fn history_daily_and_legacy_weekly_anchors_stay_distinct() {
        let started = DAY / 4;
        let daily = [period(Period::Daily, 2, 1)];
        let weekly = [period(Period::Weekly, 2, 1)];
        let s = Subscription {
            started_at_ms: Some(started),
            quota: SubscriptionQuota::Historical(&daily),
            ..plan(0, 0, 8 * DAY)
        };
        assert_eq!(subscription_reset_at(&s, started), Some(DAY));
        assert_eq!(subscription_reset_at(&s, DAY), None);
        assert_eq!(
            subscription_reset_at(
                &Subscription {
                    ends_at_ms: Some(started + DAY),
                    ..s
                },
                started
            ),
            None
        );
        let s = Subscription {
            quota: SubscriptionQuota::Historical(&weekly),
            ..s
        };
        assert_eq!(subscription_reset_at(&s, started), Some(started + 7 * DAY));
    }

    #[test]
    fn extreme_values_do_not_wrap_or_produce_false_low_alerts() {
        let overflow = plan_input(i64::MAX, 1, DAY, SubscriptionFirst);
        assert_eq!(
            build_balance_runway(overflow),
            Some(BalanceRunway::default())
        );
        let extreme = RunwayInput {
            now_ms: i64::MIN,
            week_usage_micro_usd: Some(i64::MAX),
            ..plan_input(0, i64::MAX, i64::MAX, SubscriptionOnly)
        };
        assert_eq!(build_balance_runway(extreme).unwrap().days, Some(7));
        assert_eq!(
            build_balance_runway(input(i64::MAX, 1)).unwrap().days,
            Some(u64::MAX)
        );
    }
}
