//! 离线用量统计。所有时间均为 Unix 秒，查询两端均包含在内。
//! 调用方提供同一账号、同一轮读取的已验证数据。缺少响应时不要用零填补。

use std::collections::HashMap;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageError {
    InvalidCalendar,
    InvalidTimestamp,
    IncompleteRange,
    SummaryOnly,
    InconsistentBuckets,
    DuplicateTool,
    Overflow,
}

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidCalendar => "本地日期信息不完整。",
            Self::InvalidTimestamp => "用量统计时间无效。",
            Self::IncompleteRange => "用量数据与统计时间不匹配。",
            Self::SummaryOnly => "该账号仅提供累计用量。",
            Self::InconsistentBuckets => "分时用量与合计不一致。",
            Self::DuplicateTool => "同一工具有多条用量记录。",
            Self::Overflow => "用量超出可计算范围。",
        })
    }
}

impl std::error::Error for UsageError {}

/// 美元金额始终保留原始分子和换算率。先汇总再舍入，避免累计小额调用时丢失精度。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsageCost {
    quota: u64,
    divisor: u128,
}

impl UsageCost {
    pub fn from_quota(quota: u64, quota_per_unit: Option<u64>) -> Option<Self> {
        let unit = quota_per_unit.filter(|&unit| unit > 0)?;
        Some(Self {
            quota,
            divisor: u128::from(unit),
        })
    }

    fn daily_average(mut self, range: UsageRange) -> Option<Self> {
        if range == UsageRange::Hours24 {
            return None;
        }
        self.divisor *= range.days() as u128;
        Some(self)
    }

    // 分子最多 u64::MAX × 10^8，分母最多 u64::MAX × 30。
    fn rounded(self, scale: u128) -> u128 {
        (u128::from(self.quota) * scale + self.divisor / 2) / self.divisor
    }

    /// 预测使用整数微美元时取最近整数，正好半微美元向上。溢出时不可用。
    pub fn checked_microusd(self) -> Option<i64> {
        i64::try_from(self.rounded(1_000_000)).ok()
    }

    /// 不允许舍入时使用。非整微美元或溢出均返回 None。
    pub fn checked_exact_microusd(self) -> Option<i64> {
        let value = u128::from(self.quota) * 1_000_000;
        if !value.is_multiple_of(self.divisor) {
            return None;
        }
        i64::try_from(value / self.divisor).ok()
    }
}

fn grouped(value: u128) -> String {
    let digits = value.to_string();
    let mut result = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            result.push(',');
        }
        result.push(digit);
    }
    result
}

impl fmt::Display for UsageCost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let quota = u128::from(self.quota);
        if quota == 0 || quota * 100 >= self.divisor {
            let cents = self.rounded(100);
            return write!(f, "${}.{:02}", grouped(cents / 100), cents % 100);
        }
        if quota * 100_000_000 < self.divisor {
            return f.write_str("< $0.00000001");
        }
        let mut digits = format!("{:08}", self.rounded(100_000_000));
        while digits.len() > 4 && digits.ends_with('0') {
            digits.pop();
        }
        write!(f, "$0.{digits}")
    }
}

pub fn usage_cost_text(cost: Option<UsageCost>) -> String {
    cost.map_or_else(|| "—".to_owned(), |amount| amount.to_string())
}

fn percent(part: u64, total: u64) -> u8 {
    let total = u128::from(total);
    if total == 0 {
        return 0;
    }
    ((u128::from(part) * 100 + total / 2) / total) as u8
}

/// 仅包含仍展示在工具分账表的 CLI。托管密钥的归属由上游先确定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Claude,
    Codex,
    Grok,
}

impl Tool {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Grok];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex CLI",
            Self::Grok => "Grok CLI",
        }
    }
}

/// 每个已启用工具只传一条，未启用则省略。未知的已用量和剩余额度保持 None。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolQuota {
    pub tool: Tool,
    pub used: Option<u64>,
    pub remaining: Option<u64>,
    pub unlimited: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolUsage {
    pub tool: Tool,
    pub enabled: bool,
    pub unlimited: bool,
    pub used: Option<UsageCost>,
    pub remaining: Option<UsageCost>,
    pub allowance: Option<UsageCost>,
    pub percent: Option<u8>,
}

impl ToolUsage {
    pub fn share_text(&self) -> String {
        match self.percent {
            None => "—".to_owned(),
            Some(0) if self.used.is_some_and(|cost| cost.quota > 0) => "<1%".to_owned(),
            Some(value) => format!("{value}%"),
        }
    }

    pub fn allowance_text(&self) -> String {
        if self.unlimited {
            return "不限额".to_owned();
        }
        usage_cost_text(self.allowance)
    }

    pub fn remaining_text(&self) -> String {
        if self.unlimited {
            return "不限额".to_owned();
        }
        usage_cost_text(self.remaining)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolUsageSummary {
    pub rows: Vec<ToolUsage>,
    pub enabled_count: usize,
    /// 仅汇总已读到的数值。未读到任何用量或缺换算单位时为 None。
    pub used: Option<UsageCost>,
    pub top: Option<Tool>,
}

impl ToolUsageSummary {
    pub fn headline(&self) -> String {
        if self.enabled_count == 0 {
            return "当前账号尚未为任何工具配置密钥，在首页配置工具后将自动创建。".to_owned();
        }
        let Some(total) = self.used else {
            return "当前账号用量暂未获取。".to_owned();
        };
        if self
            .rows
            .iter()
            .any(|row| row.enabled && row.used.is_none())
        {
            return format!("部分工具用量暂未获取，已读取的工具累计已用 {total}。");
        }
        match self.rows.iter().find(|row| Some(row.tool) == self.top) {
            Some(row) => format!(
                "当前账号累计已用 {total}，其中 {} 最多（{}）。",
                row.tool.name(),
                row.share_text(),
            ),
            None => format!("当前账号的 {} 个工具均暂无用量。", self.enabled_count),
        }
    }
}

/// 工具显示累计用量，与看板所选时间无关。并列时保留展示顺序。
pub fn summarize_tools(
    tools: &[ToolQuota],
    quota_per_unit: Option<u64>,
) -> Result<ToolUsageSummary, UsageError> {
    let mut rows = Vec::with_capacity(Tool::ALL.len());
    let mut total: Option<u64> = None;
    let mut top = None;
    let mut highest = 0;
    for tool in Tool::ALL {
        let mut matching = tools.iter().filter(|item| item.tool == tool);
        let item = matching.next();
        if matching.next().is_some() {
            return Err(UsageError::DuplicateTool);
        }
        let amount = |value| UsageCost::from_quota(value, quota_per_unit);
        let used = item.and_then(|item| item.used).and_then(amount);
        let unlimited = item.is_some_and(|item| item.unlimited);
        let remaining = item
            .filter(|item| !item.unlimited)
            .and_then(|item| item.remaining)
            .and_then(amount);
        let allowance = match (used, remaining) {
            (Some(a), Some(b)) => amount(a.quota.checked_add(b.quota).ok_or(UsageError::Overflow)?),
            _ => None,
        };
        if let Some(cost) = used {
            total = Some(
                total
                    .unwrap_or(0)
                    .checked_add(cost.quota)
                    .ok_or(UsageError::Overflow)?,
            );
            if cost.quota > highest {
                top = Some(tool);
                highest = cost.quota;
            }
        }
        rows.push(ToolUsage {
            tool,
            enabled: item.is_some(),
            unlimited,
            used,
            remaining,
            allowance,
            percent: None,
        });
    }
    if let Some(sum) = total.filter(|sum| *sum > 0) {
        for row in &mut rows {
            row.percent = row.used.map(|cost| percent(cost.quota, sum));
        }
    }
    Ok(ToolUsageSummary {
        rows,
        enabled_count: tools.len(),
        used: total.and_then(|value| UsageCost::from_quota(value, quota_per_unit)),
        top,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageRange {
    Hours24,
    Days7,
    Days30,
}

impl UsageRange {
    pub const ALL: [Self; 3] = [Self::Hours24, Self::Days7, Self::Days30];

    pub fn days(self) -> usize {
        match self {
            Self::Hours24 => 1,
            Self::Days7 => 7,
            Self::Days30 => 30,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Hours24 => "24 小时",
            Self::Days7 => "7 天",
            Self::Days30 => "30 天",
        }
    }
}

/// 由本地日历取得该日开始的时间，周日为 0。不能按固定秒数向前减一天。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalDay {
    pub start_secs: i64,
    pub month: u8,
    pub day: u8,
    pub weekday: u8,
}

const WEEKDAYS: [&str; 7] = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];

impl LocalDay {
    fn date(self) -> String {
        format!("{}月{}日", self.month, self.day)
    }

    fn month_length(self) -> u8 {
        match self.month {
            2 => 29,
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => 0,
        }
    }

    fn precedes(self, next: Self) -> bool {
        let tomorrow = self.month == next.month && next.day == self.day + 1;
        let last = self.day == self.month_length() || (self.month == 2 && self.day == 28);
        let rollover = last && next.month == self.month % 12 + 1 && next.day == 1;
        self.start_secs < next.start_secs
            && (self.weekday + 1) % 7 == next.weekday
            && (tomorrow || rollover)
    }
}

/// 后端按闭区间取数，非末段的结束时间是下段开始的前一秒。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsageQuery {
    pub start_secs: i64,
    pub end_secs: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageSegment {
    pub interval: UsageQuery,
    pub label: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsagePlan {
    range: UsageRange,
    queries: Vec<UsageQuery>,
    segments: Vec<UsageSegment>,
}

const HOUR: i64 = 3_600;
const BLOCK: i64 = 4 * HOUR;

impl UsagePlan {
    /// days 按从早到晚排列，最后一天是今天。传最近 30 天的日界即可覆盖所有范围。
    /// utc_offset_secs 为本地时间减 UTC 的秒数。跨夏令时的小时标签可用 with_offset。
    pub fn new(
        range: UsageRange,
        now_secs: i64,
        utc_offset_secs: i32,
        days: &[LocalDay],
    ) -> Result<Self, UsageError> {
        Self::with_offset(range, now_secs, days, |_| utc_offset_secs)
    }

    pub fn with_offset(
        range: UsageRange,
        now_secs: i64,
        days: &[LocalDay],
        offset_at: impl Fn(i64) -> i32,
    ) -> Result<Self, UsageError> {
        let today = days.last().ok_or(UsageError::InvalidCalendar)?;
        if now_secs < 0 || now_secs < today.start_secs {
            return Err(UsageError::InvalidTimestamp);
        }
        if days.len() < range.days()
            || days
                .iter()
                .any(|day| day.weekday > 6 || day.day == 0 || day.day > day.month_length())
            || days.windows(2).any(|pair| !pair[0].precedes(pair[1]))
        {
            return Err(UsageError::InvalidCalendar);
        }
        if range == UsageRange::Hours24 {
            return Self::hourly(now_secs, days, offset_at);
        }
        let days = &days[days.len() - range.days()..];
        let width = if range == UsageRange::Days7 { 1 } else { 7 };
        let mut segments = Vec::new();
        let mut end_secs = now_secs;
        // 从今天往回取完整周，最早的柱子只有两天。
        for span in days.rchunks(width) {
            let first = span[0];
            let last = span[span.len() - 1];
            let (label, title) = if width == 1 {
                let weekday = WEEKDAYS[usize::from(first.weekday)];
                let label = if first == *today { "今天" } else { weekday };
                (label.to_owned(), format!("{} {weekday}", first.date()))
            } else {
                (
                    format!("{}/{}", first.month, first.day),
                    format!("{}至{}", first.date(), last.date()),
                )
            };
            segments.push(UsageSegment {
                interval: UsageQuery {
                    start_secs: first.start_secs,
                    end_secs,
                },
                label,
                title,
            });
            end_secs = first
                .start_secs
                .checked_sub(1)
                .ok_or(UsageError::InvalidTimestamp)?;
        }
        segments.reverse();
        Ok(Self {
            range,
            queries: segments.iter().map(|segment| segment.interval).collect(),
            segments,
        })
    }

    fn hourly(
        now_secs: i64,
        days: &[LocalDay],
        offset_at: impl Fn(i64) -> i32,
    ) -> Result<Self, UsageError> {
        let offset = |at| {
            let value = i64::from(offset_at(at));
            (value.abs() < 24 * HOUR)
                .then_some(value)
                .ok_or(UsageError::InvalidTimestamp)
        };
        // 后端按 Unix 整点记录，先保证最早一小时能查到。横轴另按本地四小时对齐。
        let start_secs = (now_secs - 24 * HOUR).div_euclid(HOUR) * HOUR;
        let current_offset = offset(now_secs)?;
        let local_start = start_secs
            .checked_add(current_offset)
            .ok_or(UsageError::InvalidTimestamp)?;
        let mut block = start_secs - local_start.rem_euclid(BLOCK);
        let mut segments = Vec::new();
        loop {
            let day = days
                .iter()
                .rev()
                .find(|day| day.start_secs <= block)
                .ok_or(UsageError::InvalidCalendar)?;
            let hour = (block.rem_euclid(24 * HOUR) + offset(block)?).rem_euclid(24 * HOUR) / HOUR;
            let label = format!("{hour} 点");
            // 包含「现在」这一秒，即使正好落在新一根柱子的开头也只归入后者。
            let end_secs = block.saturating_add(BLOCK - 1).min(now_secs);
            segments.push(UsageSegment {
                interval: UsageQuery {
                    start_secs: block,
                    end_secs,
                },
                title: format!("{} {label}", day.date()),
                label,
            });
            if end_secs == now_secs {
                break;
            }
            block = end_secs + 1;
        }
        Ok(Self {
            range: UsageRange::Hours24,
            queries: vec![UsageQuery {
                start_secs,
                end_secs: now_secs,
            }],
            segments,
        })
    }

    pub fn range(&self) -> UsageRange {
        self.range
    }

    /// 24 小时只取一次。7 天按天、30 天按周分别取数。
    pub fn queries(&self) -> &[UsageQuery] {
        &self.queries
    }

    /// 首个小时段的横轴可早于实际查询开始时间，应始终按 queries() 取数。
    pub fn segments(&self) -> &[UsageSegment] {
        &self.segments
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UsageTotals {
    pub quota: u64,
    pub requests: u64,
    pub tokens: u64,
}

impl UsageTotals {
    pub fn plus(self, other: Self) -> Result<Self, UsageError> {
        let add = |a: u64, b| a.checked_add(b).ok_or(UsageError::Overflow);
        Ok(Self {
            quota: add(self.quota, other.quota)?,
            requests: add(self.requests, other.requests)?,
            tokens: add(self.tokens, other.tokens)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelUsage {
    pub model: String,
    pub totals: UsageTotals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HourBucket {
    pub timestamp_secs: i64,
    pub totals: UsageTotals,
}

/// query = None 表示后台仅提供累计汇总，绝不能将其按日相加。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsagePart {
    pub query: Option<UsageQuery>,
    pub totals: UsageTotals,
    pub models: Vec<ModelUsage>,
    pub buckets: Vec<HourBucket>,
}

impl UsagePart {
    pub fn new(query: UsageQuery, totals: UsageTotals) -> Self {
        Self {
            query: Some(query),
            totals,
            models: Vec::new(),
            buckets: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageBar {
    pub segment: UsageSegment,
    pub totals: UsageTotals,
    pub cost: Option<UsageCost>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelShare {
    pub model: String,
    pub totals: UsageTotals,
    pub cost: Option<UsageCost>,
    pub percent: u8,
}

impl ModelShare {
    pub fn title(&self) -> String {
        format!(
            "{} 次请求，{} Token",
            grouped(u128::from(self.totals.requests)),
            grouped(u128::from(self.totals.tokens)),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChartScale {
    pub top_cents: u128,
    pub ticks_cents: Vec<u128>,
}

impl ChartScale {
    fn for_peak(peak: UsageCost) -> Self {
        // 1、2、5 倍整刻度，最多四格。先以整数分向上取整，避免极小正数得到零刻度。
        let cents = (u128::from(peak.quota) * 100).div_ceil(peak.divisor);
        if cents == 0 {
            return Self {
                top_cents: 0,
                ticks_cents: Vec::new(),
            };
        }
        let mut power = 1;
        let step = loop {
            if let Some(step) = [power, 2 * power, 5 * power]
                .into_iter()
                .find(|step| cents <= 4 * step)
            {
                break step;
            }
            power *= 10;
        };
        let count = cents.div_ceil(step);
        Self {
            top_cents: count * step,
            ticks_cents: (0..=count).map(|i| i * step).collect(),
        }
    }

    pub fn tick_labels(&self) -> Vec<String> {
        let step = self.ticks_cents.get(1).copied().unwrap_or_default();
        self.ticks_cents
            .iter()
            .map(|cents| {
                let dollars = cents / 100;
                match step {
                    100.. => format!("${dollars}"),
                    10.. => format!("${dollars}.{}", cents / 10 % 10),
                    _ => format!("${dollars}.{:02}", cents % 100),
                }
            })
            .collect()
    }

    /// 只在绘制时计算浮点比例，计费与舍入不依赖此值。
    pub fn fraction(&self, cost: UsageCost) -> f64 {
        if self.top_cents == 0 {
            return 0.0;
        }
        (cost.quota as f64 * 100.0 / cost.divisor as f64 / self.top_cents as f64).min(1.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageReport {
    pub range: UsageRange,
    pub totals: UsageTotals,
    pub cost: Option<UsageCost>,
    pub daily_average: Option<UsageCost>,
    pub bars: Vec<UsageBar>,
    pub scale: Option<ChartScale>,
    pub top_models: Vec<ModelShare>,
    pub frequent_models: Vec<String>,
}

impl UsageReport {
    pub fn daily_average_text(&self) -> Option<String> {
        self.daily_average.map(|amount| format!("日均 {amount}"))
    }
}

impl UsagePlan {
    /// 允许各段乱序完成。缺段、重复段、时间不符、仅累计数据均不生成趋势。
    pub fn summarize(
        &self,
        parts: &[UsagePart],
        quota_per_unit: Option<u64>,
    ) -> Result<UsageReport, UsageError> {
        if parts.iter().any(|part| part.query.is_none()) {
            return Err(UsageError::SummaryOnly);
        }
        if parts.len() != self.queries.len() {
            return Err(UsageError::IncompleteRange);
        }
        let mut totals = UsageTotals::default();
        let mut values = vec![UsageTotals::default(); self.segments.len()];
        let mut indices = HashMap::new();
        let mut models: Vec<ModelUsage> = Vec::new();
        for (index, query) in self.queries.iter().enumerate() {
            let part = parts
                .iter()
                .find(|part| part.query == Some(*query))
                .ok_or(UsageError::IncompleteRange)?;
            totals = totals.plus(part.totals)?;
            if self.range == UsageRange::Hours24 {
                let mut bucket_sum = UsageTotals::default();
                for bucket in &part.buckets {
                    let at = bucket.timestamp_secs;
                    if at < query.start_secs || at > query.end_secs {
                        return Err(UsageError::IncompleteRange);
                    }
                    let slot = self
                        .segments
                        .partition_point(|bar| bar.interval.end_secs < at);
                    values[slot] = values[slot].plus(bucket.totals)?;
                    bucket_sum = bucket_sum.plus(bucket.totals)?;
                }
                if bucket_sum != part.totals {
                    return Err(UsageError::InconsistentBuckets);
                }
            } else {
                // 后端按 UTC 合成的日桶可能跨本地日界，只使用本次闭区间的合计。
                values[index] = part.totals;
            }
            for item in &part.models {
                let slot = *indices.entry(item.model.as_str()).or_insert_with(|| {
                    models.push(ModelUsage {
                        model: item.model.clone(),
                        totals: UsageTotals::default(),
                    });
                    models.len() - 1
                });
                models[slot].totals = models[slot].totals.plus(item.totals)?;
            }
        }
        let amount = |quota| UsageCost::from_quota(quota, quota_per_unit);
        let cost = amount(totals.quota);
        let peak = values.iter().map(|value| value.quota).max().unwrap_or(0);
        let bars = self
            .segments
            .iter()
            .cloned()
            .zip(values)
            .map(|(segment, totals)| UsageBar {
                segment,
                totals,
                cost: amount(totals.quota),
            })
            .collect();

        // 稳定排序用首见顺序打破完全平局。占比分母包含五名以外的所有模型。
        let model_total = models.iter().try_fold(0_u64, |sum, model| {
            sum.checked_add(model.totals.quota)
                .ok_or(UsageError::Overflow)
        })?;
        models.sort_by_key(|model| std::cmp::Reverse((model.totals.quota, model.totals.requests)));
        let top_models = models
            .iter()
            .take(5)
            .map(|model| ModelShare {
                model: model.model.clone(),
                totals: model.totals,
                cost: amount(model.totals.quota),
                percent: percent(model.totals.quota, model_total),
            })
            .collect();
        models.sort_by_key(|model| std::cmp::Reverse((model.totals.requests, model.totals.quota)));
        let frequent_models = models.into_iter().take(2).map(|item| item.model).collect();
        Ok(UsageReport {
            range: self.range,
            totals,
            cost,
            daily_average: cost.and_then(|cost| cost.daily_average(self.range)),
            bars,
            scale: amount(peak).map(ChartScale::for_peak),
            top_models,
            frequent_models,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFFSET: i32 = 8 * 3_600;
    const TODAY: i64 = 20_741 * 86_400 - OFFSET as i64;
    const NOW: i64 = TODAY + 10 * HOUR + 1_800;

    fn calendar() -> Vec<LocalDay> {
        (0_u8..30)
            .map(|i| LocalDay {
                start_secs: TODAY - i64::from(29 - i) * 86_400,
                month: if i < 15 { 9 } else { 10 },
                day: if i < 15 { 16 + i } else { i - 14 },
                weekday: (i + 3) % 7,
            })
            .collect()
    }

    fn plan(range: UsageRange) -> UsagePlan {
        UsagePlan::new(range, NOW, OFFSET, &calendar()).unwrap()
    }

    fn totals(quota: u64, requests: u64, tokens: u64) -> UsageTotals {
        UsageTotals {
            quota,
            requests,
            tokens,
        }
    }

    fn parts(plan: &UsagePlan) -> Vec<UsagePart> {
        plan.queries()
            .iter()
            .map(|&query| UsagePart::new(query, UsageTotals::default()))
            .collect()
    }

    fn tool(tool: Tool, used: u64) -> ToolQuota {
        ToolQuota {
            tool,
            used: Some(used),
            unlimited: true,
            remaining: None,
        }
    }

    #[test]
    fn tool_totals_keep_disabled_and_unlimited_distinct() {
        let mut limited = tool(Tool::Claude, 3_000_000);
        limited.unlimited = false;
        limited.remaining = Some(6_000_000);
        let summary =
            summarize_tools(&[tool(Tool::Codex, 1_000_000), limited], Some(500_000)).unwrap();
        assert_eq!(summary.top, Some(Tool::Claude));
        assert_eq!(summary.enabled_count, 2);
        assert_eq!(
            summary.headline(),
            "当前账号累计已用 $8.00，其中 Claude Code 最多（75%）。"
        );
        assert_eq!(usage_cost_text(summary.used), "$8.00");
        assert_eq!(summary.rows[0].allowance_text(), "$18.00");
        assert_eq!(summary.rows[0].remaining_text(), "$12.00");
        assert_eq!(summary.rows[0].share_text(), "75%");
        assert_eq!(summary.rows[1].allowance_text(), "不限额");
        assert_eq!(summary.rows[1].remaining_text(), "不限额");
        assert_eq!(summary.rows[1].share_text(), "25%");
        assert_eq!(summary.rows[2].tool, Tool::Grok);
        assert!(!summary.rows[2].enabled);
        assert_eq!(summary.rows[2].used, None);
        assert_eq!(summary.rows[2].share_text(), "—");
    }

    #[test]
    fn tool_usage_distinguishes_zero_missing_and_tiny_shares() {
        let mut keys = [
            tool(Tool::Codex, 10_000),
            tool(Tool::Claude, 1),
            tool(Tool::Grok, 0),
        ];
        let report = summarize_tools(&keys, Some(10)).unwrap();
        assert_eq!(report.rows[0].share_text(), "<1%");
        assert_eq!(report.rows[2].share_text(), "0%");
        keys[0].used = None;
        let report = summarize_tools(&keys, Some(10)).unwrap();
        assert_eq!(report.rows[1].used, None);
        assert!(report.headline().contains("部分工具用量暂未获取"));
        assert_eq!(report.rows[0].share_text(), "100%");
        assert_eq!(report.top, Some(Tool::Claude));
        for unit in [None, Some(0)] {
            let report = summarize_tools(&keys, unit).unwrap();
            assert_eq!(report.enabled_count, 3);
            assert_eq!(report.headline(), "当前账号用量暂未获取。");
            assert_eq!(report.used, None);
            assert_eq!(report.top, None);
            assert!(report.rows.iter().all(|row| row.percent.is_none()));
        }
        assert_eq!(summarize_tools(&[], Some(100)).unwrap().used, None);
        let zero = summarize_tools(&keys[2..], Some(100)).unwrap();
        assert_eq!(zero.top, None);
        assert_eq!(usage_cost_text(zero.used), "$0.00");
        assert_eq!(zero.rows[2].share_text(), "—");
    }

    #[test]
    fn calendar_ranges_use_closed_queries_and_reverse_week_groups() {
        let week = plan(UsageRange::Days7);
        assert_eq!(week.queries().len(), 7);
        assert_eq!(week.segments()[0].label, "周五");
        assert_eq!(week.segments()[6].label, "今天");
        assert_eq!(week.segments()[6].title, "10月15日 周四");
        assert_eq!(week.queries()[0].start_secs, calendar()[23].start_secs);
        let month = plan(UsageRange::Days30);
        assert_eq!(month.queries().len(), 5);
        assert_eq!(month.segments()[0].title, "9月16日至9月17日");
        assert_eq!(month.segments()[4].title, "10月9日至10月15日");
        assert_eq!(month.segments()[4].label, "10/9");
        for plan in [week, month] {
            for pair in plan.queries().windows(2) {
                assert_eq!(pair[0].end_secs + 1, pair[1].start_secs);
            }
            assert_eq!(plan.queries().last().unwrap().end_secs, NOW);
        }
    }

    #[test]
    fn calendar_accepts_dst_days_and_exact_midnight_without_overlap() {
        for delta in [-HOUR, HOUR] {
            let mut days = calendar();
            for day in &mut days[..29] {
                day.start_secs += delta;
            }
            let week = UsagePlan::new(UsageRange::Days7, TODAY, OFFSET, &days).unwrap();
            let previous = week.queries()[5];
            assert_eq!(
                previous.end_secs + 1 - previous.start_secs,
                24 * HOUR - delta
            );
            assert_eq!(previous.end_secs, TODAY - 1);
            assert_eq!(
                week.queries()[6],
                UsageQuery {
                    start_secs: TODAY,
                    end_secs: TODAY
                }
            );
        }
    }

    #[test]
    fn hourly_blocks_align_locally_and_assign_each_boundary_once() {
        let plan = plan(UsageRange::Hours24);
        let query = plan.queries()[0];
        assert_eq!(query.start_secs, TODAY - 14 * HOUR);
        assert_eq!(query.end_secs, NOW);
        assert_eq!(plan.segments().len(), 7);
        assert_eq!(plan.segments()[0].title, "10月14日 8 点");
        assert_eq!(plan.segments()[6].title, "10月15日 8 点");
        let mut part = UsagePart::new(query, totals(10, 4, 40));
        let noon = TODAY - 12 * HOUR;
        for (timestamp_secs, quota) in [(noon, 3), (NOW, 4), (query.start_secs, 1), (noon - 1, 2)] {
            part.buckets.push(HourBucket {
                timestamp_secs,
                totals: totals(quota, 1, 10),
            });
        }
        let report = plan.summarize(&[part], Some(100)).unwrap();
        assert_eq!(report.bars[0].totals, totals(3, 2, 20));
        assert_eq!(report.bars[1].totals, totals(3, 1, 10));
        assert_eq!(report.bars[6].totals, totals(4, 1, 10));
        assert_eq!(report.daily_average, None);
    }

    #[test]
    fn hourly_clock_uses_actual_offsets_for_labels_and_covers_the_last_second() {
        let now = TODAY + 8 * HOUR;
        let mut days = calendar();
        for day in &mut days[..29] {
            day.start_secs += HOUR;
        }
        let plan = UsagePlan::with_offset(UsageRange::Hours24, now, &days, |at| {
            if at < TODAY { OFFSET - 3_600 } else { OFFSET }
        })
        .unwrap();
        assert_eq!(plan.segments()[0].label, "7 点");
        let last = plan.segments().last().unwrap();
        assert_eq!(
            last.interval,
            UsageQuery {
                start_secs: now,
                end_secs: now
            }
        );
        let mut part = UsagePart::new(plan.queries()[0], totals(1, 1, 1));
        part.buckets.push(HourBucket {
            timestamp_secs: now,
            totals: part.totals,
        });
        let report = plan.summarize(&[part], Some(1)).unwrap();
        assert_eq!(report.bars.last().unwrap().totals, totals(1, 1, 1));
    }

    fn model(name: &str, quota: u64, requests: u64) -> ModelUsage {
        ModelUsage {
            model: name.to_owned(),
            totals: totals(quota, requests, 10),
        }
    }

    #[test]
    fn merges_models_before_ranking_and_includes_the_tail_in_shares() {
        let plan = plan(UsageRange::Days7);
        let mut input = parts(&plan);
        input[0].totals = totals(50, 10, 20);
        input[0].models = vec![model("a", 20, 1), model("b", 30, 9)];
        input[1].totals = totals(50, 7, 50);
        input[1].models = vec![
            model("a", 30, 3),
            model("c", 10, 1),
            model("d", 5, 1),
            model("e", 3, 1),
            model("f", 2, 1),
        ];
        input.reverse();
        let report = plan.summarize(&input, Some(100)).unwrap();
        assert_eq!(report.totals, totals(100, 17, 70));
        assert_eq!(report.top_models.len(), 5);
        assert_eq!(report.top_models[0].model, "a");
        assert_eq!(report.top_models[0].totals, totals(50, 4, 20));
        assert_eq!(report.top_models[0].percent, 50);
        assert_eq!(report.top_models[4].percent, 3);
        assert_eq!(report.frequent_models, ["b", "a"]);
        assert_eq!(report.top_models[0].title(), "4 次请求，20 Token");
        assert_eq!(report.bars[0].totals, totals(50, 10, 20));
        let missing = plan.summarize(&input, None).unwrap();
        assert_eq!(missing.cost, None);
        assert_eq!(missing.daily_average, None);
        assert_eq!(missing.scale, None);
        assert_eq!(missing.top_models[0].cost, None);
        assert_eq!(missing.top_models[0].percent, 50);
        assert_eq!(missing.totals, report.totals);
    }

    #[test]
    fn cost_keeps_subcent_precision_and_checked_microdollars() {
        for (quota, text) in [
            (0, "$0.00"),
            (1, "$0.000002"),
            (1_600, "$0.0032"),
            (5_000, "$0.01"),
            (7_800, "$0.02"),
            (11_728_392_000, "$23,456.78"),
        ] {
            let cost = UsageCost::from_quota(quota, Some(500_000)).unwrap();
            assert_eq!(cost.to_string(), text);
            assert_eq!(cost.checked_exact_microusd(), Some((quota * 2) as i64));
        }
        let tiny = UsageCost::from_quota(1, Some(u64::MAX)).unwrap();
        assert_eq!(tiny.to_string(), "< $0.00000001");
        assert_eq!(tiny.checked_exact_microusd(), None);
        let half = UsageCost::from_quota(1, Some(2_000_000)).unwrap();
        assert_eq!(half.checked_microusd(), Some(1));
        assert_eq!(half.checked_exact_microusd(), None);
        assert_eq!(
            UsageCost::from_quota(u64::MAX, Some(1))
                .unwrap()
                .checked_microusd(),
            None
        );
        let month = plan(UsageRange::Days30);
        let mut input = parts(&month);
        input[0].totals.quota = 9;
        let report = month.summarize(&input, Some(100)).unwrap();
        assert_eq!(report.daily_average_text().as_deref(), Some("日均 $0.0030"));
    }

    #[test]
    fn scales_use_one_two_five_steps_without_floating_point_rounding() {
        let scale = |quota| ChartScale::for_peak(UsageCost::from_quota(quota, Some(100)).unwrap());
        assert!(scale(0).ticks_cents.is_empty());
        assert_eq!(scale(3).ticks_cents, [0, 1, 2, 3]);
        assert_eq!(scale(130).tick_labels(), ["$0.0", "$0.5", "$1.0", "$1.5"]);
        assert_eq!(scale(720).tick_labels(), ["$0", "$2", "$4", "$6", "$8"]);
        assert_eq!(scale(3).tick_labels(), ["$0.00", "$0.01", "$0.02", "$0.03"]);
        let huge = ChartScale::for_peak(UsageCost::from_quota(u64::MAX, Some(1)).unwrap());
        assert!(huge.top_cents >= u128::from(u64::MAX) * 100);
        assert!(huge.ticks_cents.len() <= 5);
        let tiny = UsageCost::from_quota(1, Some(u64::MAX)).unwrap();
        assert!(ChartScale::for_peak(tiny).fraction(tiny) > 0.0);
    }

    #[test]
    fn rejects_missing_duplicate_historical_and_stale_responses() {
        let week = plan(UsageRange::Days7);
        let mut input = parts(&week);
        assert_eq!(
            week.summarize(&input[1..], Some(1)),
            Err(UsageError::IncompleteRange)
        );
        input[1].query = input[0].query;
        assert_eq!(
            week.summarize(&input, Some(1)),
            Err(UsageError::IncompleteRange)
        );
        input[0].query = None;
        assert_eq!(
            week.summarize(&input, Some(1)),
            Err(UsageError::SummaryOnly)
        );
        let hourly = plan(UsageRange::Hours24);
        let mut input = parts(&hourly);
        input[0].totals = totals(4, 1, 1);
        assert_eq!(
            hourly.summarize(&input, Some(1)),
            Err(UsageError::InconsistentBuckets)
        );
        input[0].buckets.push(HourBucket {
            timestamp_secs: NOW + 1,
            totals: totals(4, 1, 1),
        });
        assert_eq!(
            hourly.summarize(&input, Some(1)),
            Err(UsageError::IncompleteRange)
        );
    }

    #[test]
    fn rejects_malformed_calendars_and_arithmetic_overflow() {
        let mut days = calendar();
        days[1].start_secs = days[0].start_secs;
        assert_eq!(
            UsagePlan::new(UsageRange::Days30, NOW, OFFSET, &days),
            Err(UsageError::InvalidCalendar)
        );
        assert!(UsagePlan::new(UsageRange::Hours24, NOW, OFFSET, &[]).is_err());
        assert!(UsagePlan::new(UsageRange::Days7, NOW, OFFSET, &days[..6]).is_err());
        let key = tool(Tool::Claude, u64::MAX);
        assert_eq!(
            summarize_tools(&[key, key], Some(1)),
            Err(UsageError::DuplicateTool)
        );
        assert_eq!(
            summarize_tools(&[key, tool(Tool::Codex, 1)], Some(1)),
            Err(UsageError::Overflow)
        );
        let plan = plan(UsageRange::Days7);
        let mut input = parts(&plan);
        input[0].totals = totals(1, 1, u64::MAX);
        input[1].totals = totals(1, 1, 1);
        assert_eq!(plan.summarize(&input, Some(1)), Err(UsageError::Overflow));
        input[0].totals.tokens = 1;
        input[0].models = vec![model("a", u64::MAX, 1), model("a", 1, 1)];
        assert_eq!(plan.summarize(&input, Some(1)), Err(UsageError::Overflow));
    }
}
