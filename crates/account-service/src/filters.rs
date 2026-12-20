//! 调用明细查询。原始筛选串只在本地处理，URL 编码留给请求层统一完成。

use xingmang_account_core::{Failure, Realm};
use xingmang_billing_core::{calendar::Calendar, usage::UsageRange};

const INVALID: Failure = Failure::InvalidUsageFilter;
const MAX_TIMESTAMP: i64 = 32_503_680_000;
const MAX_ID: u64 = 9_007_199_254_740_991;

/// 日期使用 YYYY-MM-DD。星芒站也接受本地时间 YYYY-MM-DDTHH:MM。
/// 两端留空表示跟随当前统计区间，历史站始终跟随最近七个日历日。
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Filters {
    pub model_name: String,
    pub start: String,
    pub end: String,
    pub token_name: String,
    pub group: String,
    pub log_type: String,
    pub request_id: String,
    pub upstream_request_id: String,
    pub api_key_id: String,
    pub group_id: String,
    pub billing_type: String,
}

/// 已校验、绑定到单个账号站点和同一时钟快照的查询。避免在日志中输出筛选内容。
#[derive(Clone, PartialEq, Eq)]
pub struct LogQuery {
    realm: Realm,
    page: u64,
    page_size: u64,
    fields: Vec<(&'static str, String)>,
}

impl LogQuery {
    pub(crate) fn realm(&self) -> Realm {
        self.realm
    }

    pub fn page(&self) -> u64 {
        self.page
    }

    pub fn page_size(&self) -> u64 {
        self.page_size
    }

    pub(crate) fn pairs(&self, stats: bool) -> Vec<(&'static str, String)> {
        // 历史站列表与统计共用完整参数。星芒站统计不接收分页及两个请求编号。
        if self.realm == Realm::Xingmang && stats {
            return self
                .fields
                .iter()
                .filter(|(key, _)| {
                    !matches!(
                        *key,
                        "p" | "page_size" | "request_id" | "upstream_request_id"
                    )
                })
                .cloned()
                .collect();
        }
        self.fields.clone()
    }
}

fn blank(values: &[&str]) -> bool {
    values.iter().all(|value| value.trim().is_empty())
}

fn text(value: &str, limit: usize) -> Result<String, Failure> {
    let value = value.trim();
    // 旧版在 JS 里按 UTF-16 码元计长，包含非 BMP 字符时也保持相同上限。
    if value.len() > limit * 3
        || value.encode_utf16().count() > limit
        || value.chars().any(char::is_control)
    {
        return Err(INVALID);
    }
    Ok(value.to_owned())
}

fn id(value: &str) -> Result<String, Failure> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(String::new());
    }
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(INVALID);
    }
    let number = value.parse::<u64>().map_err(|_| INVALID)?;
    if !(1..=MAX_ID).contains(&number) {
        return Err(INVALID);
    }
    Ok(number.to_string())
}

enum Window {
    Timestamps(Option<i64>, Option<i64>),
    Dates {
        start: String,
        end: String,
        zone: String,
    },
}

fn timestamp(calendar: &Calendar, value: &str, end: bool) -> Result<Option<i64>, Failure> {
    if value.is_empty() {
        return Ok(None);
    }
    calendar
        .local_seconds(value, end)
        .filter(|seconds| (0..=MAX_TIMESTAMP).contains(seconds))
        .map(Some)
        .ok_or(INVALID)
}

impl Filters {
    fn xingmang_empty(&self) -> bool {
        blank(&[
            &self.token_name,
            &self.group,
            &self.log_type,
            &self.request_id,
            &self.upstream_request_id,
        ])
    }

    fn legacy_empty(&self) -> bool {
        blank(&[&self.api_key_id, &self.group_id, &self.billing_type])
    }

    pub fn is_empty(&self) -> bool {
        blank(&[&self.start, &self.end, &self.model_name])
            && self.xingmang_empty()
            && self.legacy_empty()
    }

    /// 点击查询时保存此值。历史站只选了一端时，另一端也按当时的本地日期固定下来。
    /// 两端均未选择时保留空串，下次刷新再取当天日期。
    pub fn applied(&self, realm: Realm, calendar: &Calendar) -> Result<Self, Failure> {
        self.validate(realm, calendar).map(|(filters, _)| filters)
    }

    fn validate(&self, realm: Realm, calendar: &Calendar) -> Result<(Self, Window), Failure> {
        let mut clean = Self {
            model_name: text(&self.model_name, 128)?,
            start: text(&self.start, 16)?,
            end: text(&self.end, 16)?,
            ..Self::default()
        };
        match realm {
            Realm::Xingmang => {
                if !self.legacy_empty() {
                    return Err(INVALID);
                }
                clean.token_name = text(&self.token_name, 128)?;
                clean.group = text(&self.group, 128)?;
                clean.request_id = text(&self.request_id, 128)?;
                clean.upstream_request_id = text(&self.upstream_request_id, 256)?;
                clean.log_type = text(&self.log_type, 1)?;
                if !matches!(clean.log_type.as_bytes(), [] | [b'0'..=b'7']) {
                    return Err(INVALID);
                }
                let start = timestamp(calendar, &clean.start, false)?;
                let end = timestamp(calendar, &clean.end, true)?;
                if start.zip(end).is_some_and(|(a, b)| a > b) {
                    return Err(INVALID);
                }
                Ok((clean, Window::Timestamps(start, end)))
            }
            Realm::Legacy => {
                if !self.xingmang_empty() {
                    return Err(INVALID);
                }
                clean.api_key_id = id(&self.api_key_id)?;
                clean.group_id = id(&self.group_id)?;
                clean.billing_type = text(&self.billing_type, 1)?;
                if !matches!(clean.billing_type.as_str(), "" | "0" | "1") {
                    return Err(INVALID);
                }
                let zone = text(calendar.zone_name().ok_or(INVALID)?, 128)?;
                if zone.is_empty() {
                    return Err(INVALID);
                }
                let date = |value: &str, days: usize| {
                    if value.is_empty() {
                        return calendar
                            .day_start(days)
                            .and_then(|t| calendar.date(t))
                            .ok_or(INVALID);
                    }
                    if value.len() != 10 || calendar.local_seconds(value, false).is_none() {
                        return Err(INVALID);
                    }
                    Ok(value.to_owned())
                };
                let start = date(&clean.start, 7)?;
                let end = date(&clean.end, 1)?;
                if start > end {
                    return Err(INVALID);
                }
                if !clean.start.is_empty() || !clean.end.is_empty() {
                    clean.start.clone_from(&start);
                    clean.end.clone_from(&end);
                }
                Ok((clean, Window::Dates { start, end, zone }))
            }
        }
    }

    pub fn resolve(
        &self,
        realm: Realm,
        range: UsageRange,
        calendar: &Calendar,
        page: u64,
        page_size: u64,
    ) -> Result<LogQuery, Failure> {
        if !(1..=1_000_000).contains(&page) || !(1..=100).contains(&page_size) {
            return Err(INVALID);
        }
        let (clean, window) = self.validate(realm, calendar)?;
        let mut fields = Vec::new();
        let mut push = |key: &'static str, value: String| {
            if !value.is_empty() {
                fields.push((key, value));
            }
        };
        match window {
            Window::Timestamps(mut start, mut end) => {
                // 只填了一端就只发这一端。均未填写时与看板共用同一个起点，
                // 24 小时按 Unix 整点对齐，7 天和 30 天按本地零点对齐。
                if start.is_none() && end.is_none() {
                    let plan = calendar.plan(range).map_err(|_| INVALID)?;
                    let first = plan.queries().first().ok_or(INVALID)?.start_secs;
                    if !(0..=calendar.now()).contains(&first) {
                        return Err(INVALID);
                    }
                    start = Some(first);
                    end = Some(calendar.now());
                }
                push("p", page.to_string());
                push("page_size", page_size.to_string());
                push("type", clean.log_type);
                if let Some(at) = start {
                    push("start_timestamp", at.to_string());
                }
                if let Some(at) = end {
                    push("end_timestamp", at.to_string());
                }
                push("model_name", clean.model_name);
                push("token_name", clean.token_name);
                push("group", clean.group);
                push("request_id", clean.request_id);
                push("upstream_request_id", clean.upstream_request_id);
            }
            Window::Dates { start, end, zone } => {
                push("page", page.to_string());
                push("page_size", page_size.to_string());
                push("model", clean.model_name);
                push("start_date", start);
                push("end_date", end);
                push("timezone", zone);
                push("api_key_id", clean.api_key_id);
                push("group_id", clean.group_id);
                push("billing_type", clean.billing_type);
            }
        }
        Ok(LogQuery {
            realm,
            page,
            page_size,
            fields,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Realm::{Legacy, Xingmang};
    use UsageRange::{Days7, Days30, Hours24};

    // 上海时间 2026-09-17 23:59:59。
    const NOW: i64 = 1_789_660_799;

    fn shanghai(now: i64) -> Calendar {
        Calendar::in_zone(now, "Asia/Shanghai").unwrap()
    }

    fn query(filters: &Filters, realm: Realm) -> Result<LogQuery, Failure> {
        filters.resolve(realm, Days7, &shanghai(NOW), 2, 20)
    }

    fn expected(pairs: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
        pairs.iter().map(|&(k, v)| (k, v.to_owned())).collect()
    }

    #[test]
    fn xingmang_uses_the_dashboard_clock_even_when_a_model_is_selected() {
        let filters = Filters {
            model_name: " 模型 + /&=? ".into(),
            ..Filters::default()
        };
        for (range, start) in [
            (Hours24, "1789570800"),
            (Days7, "1789056000"),
            (Days30, "1787068800"),
        ] {
            let q = filters
                .resolve(Xingmang, range, &shanghai(NOW), 3, 50)
                .unwrap();
            assert_eq!((q.realm(), q.page(), q.page_size()), (Xingmang, 3, 50));
            assert_eq!(
                q.pairs(true),
                expected(&[
                    ("start_timestamp", start),
                    ("end_timestamp", "1789660799"),
                    ("model_name", "模型 + /&=?"),
                ])
            );
        }
    }

    #[test]
    fn xingmang_exact_time_and_request_ids_are_scoped_to_the_right_endpoint() {
        let filters = Filters {
            start: "2026-09-17T01:02".into(),
            end: "2026-09-17T20:06".into(),
            token_name: " 名称 ".into(),
            group: "A".into(),
            log_type: "5".into(),
            request_id: " local ".into(),
            upstream_request_id: "upstream".into(),
            ..Filters::default()
        };
        let q = query(&filters, Xingmang).unwrap();
        let stats = expected(&[
            ("type", "5"),
            ("start_timestamp", "1789578120"),
            ("end_timestamp", "1789646760"),
            ("token_name", "名称"),
            ("group", "A"),
        ]);
        assert_eq!(q.pairs(true), stats);
        let mut list = expected(&[("p", "2"), ("page_size", "20")]);
        list.extend(stats);
        list.extend(expected(&[
            ("request_id", "local"),
            ("upstream_request_id", "upstream"),
        ]));
        assert_eq!(q.pairs(false), list);

        let only_end = Filters {
            end: filters.end,
            ..Filters::default()
        };
        assert_eq!(
            query(&only_end, Xingmang).unwrap().pairs(true),
            expected(&[("end_timestamp", "1789646760")])
        );
    }

    #[test]
    fn date_only_ends_include_the_last_second_of_short_and_long_local_days() {
        let cal = Calendar::in_zone(NOW, "America/New_York").unwrap();
        for (day, start, end) in [
            ("2026-03-08", "1772946000", "1773028799"),
            ("2026-11-01", "1793505600", "1793595599"),
        ] {
            let f = Filters {
                start: day.into(),
                end: day.into(),
                ..Filters::default()
            };
            let q = f.resolve(Xingmang, Hours24, &cal, 1, 20).unwrap();
            assert_eq!(
                q.pairs(true),
                expected(&[("start_timestamp", start), ("end_timestamp", end)])
            );
        }
        let gap = Filters {
            start: "2026-03-08T02:30".into(),
            ..Filters::default()
        };
        assert!(gap.resolve(Xingmang, Hours24, &cal, 1, 20).is_err());
    }

    #[test]
    fn legacy_lists_and_totals_share_pagination_and_all_filters_including_zero() {
        let f = Filters {
            start: "2024-02-29".into(),
            end: "2024-03-01".into(),
            model_name: " model ".into(),
            api_key_id: " 006 ".into(),
            group_id: MAX_ID.to_string(),
            billing_type: "0".into(),
            ..Filters::default()
        };
        let q = query(&f, Legacy).unwrap();
        assert_eq!(q.realm(), Legacy);
        assert_eq!(q.pairs(false), q.pairs(true));
        assert_eq!(
            q.pairs(false),
            expected(&[
                ("page", "2"),
                ("page_size", "20"),
                ("model", "model"),
                ("start_date", "2024-02-29"),
                ("end_date", "2024-03-01"),
                ("timezone", "Asia/Shanghai"),
                ("api_key_id", "6"),
                ("group_id", "9007199254740991"),
                ("billing_type", "0"),
            ])
        );
    }

    #[test]
    fn legacy_rolls_at_local_midnight_unless_dates_were_applied() {
        let before = shanghai(NOW);
        let after = shanghai(NOW + 1);
        let dates = |f: &Filters, c: &Calendar, range| {
            f.resolve(Legacy, range, c, 1, 10)
                .unwrap()
                .pairs(false)
                .into_iter()
                .filter(|(k, _)| matches!(*k, "start_date" | "end_date"))
                .map(|(_, v)| v)
                .collect::<Vec<_>>()
        };
        let automatic = Filters::default().applied(Legacy, &before).unwrap();
        assert!(automatic.is_empty());
        assert_eq!(
            dates(&automatic, &before, Days30),
            ["2026-09-11", "2026-09-17"]
        );
        assert_eq!(
            dates(&automatic, &after, Hours24),
            ["2026-09-12", "2026-09-18"]
        );
        let fixed = Filters {
            start: "2026-09-01".into(),
            ..Filters::default()
        }
        .applied(Legacy, &before)
        .unwrap();
        assert!(!fixed.is_empty());
        assert_eq!(dates(&fixed, &after, Days7), ["2026-09-01", "2026-09-17"]);
    }

    #[test]
    fn malformed_or_cross_realm_input_cannot_produce_a_query() {
        let mut f = Filters {
            log_type: "0".into(),
            ..Filters::default()
        };
        assert!(query(&f, Xingmang).is_ok());
        assert_eq!(query(&f, Legacy).err(), Some(INVALID));
        for log_type in ["8", "-1", "02", "+1", "０"] {
            f.log_type = log_type.into();
            assert!(query(&f, Xingmang).is_err());
        }
        f.log_type.clear();
        f.billing_type = "1".into();
        assert!(query(&f, Legacy).is_ok());
        assert_eq!(query(&f, Xingmang).err(), Some(INVALID));
        f.billing_type = "2".into();
        assert!(query(&f, Legacy).is_err());
        f.billing_type.clear();
        for bad in ["0", "-1", "+1", "3.1", "1e2", "６", "9007199254740992"] {
            f.api_key_id = bad.into();
            assert!(query(&f, Legacy).is_err());
        }
        f.api_key_id.clear();
        for bad in ["2026-02-29", "2026-9-1", "2026-04-31", "2026-09-17Z"] {
            f.start = bad.into();
            assert!(query(&f, Legacy).is_err());
            assert!(query(&f, Xingmang).is_err());
        }
        f.start = "2026-09-17T12:30".into();
        assert!(query(&f, Legacy).is_err());
        f.start = "2026-09-17".into();
        f.end = "2026-09-16".into();
        assert!(query(&f, Legacy).is_err());
        assert!(query(&f, Xingmang).is_err());
        f.end.clear();
        for bad in ["1969-12-31", "3001-01-01"] {
            f.start = bad.into();
            assert!(query(&f, Xingmang).is_err());
        }
    }

    #[test]
    fn paging_and_text_limits_are_checked_before_building_any_request() {
        let mut f = Filters {
            model_name: "  ".into(),
            ..Filters::default()
        };
        assert!(f.is_empty());
        let cal = shanghai(NOW);
        for realm in [Legacy, Xingmang] {
            for size in [1, 10, 20, 50, 100] {
                assert!(f.resolve(realm, Days7, &cal, 1_000_000, size).is_ok());
            }
            for (page, size) in [(0, 20), (1_000_001, 20), (1, 0), (1, 101)] {
                assert!(f.resolve(realm, Days7, &cal, page, size).is_err());
            }
        }
        f.model_name = "𠀀".repeat(64);
        f.upstream_request_id = "x".repeat(256);
        assert!(query(&f, Xingmang).is_ok());
        f.upstream_request_id.push('x');
        assert!(query(&f, Xingmang).is_err());
        f.upstream_request_id.clear();
        f.model_name.push('x');
        assert!(query(&f, Legacy).is_err());
        f.model_name = "x\nother".into();
        assert!(query(&f, Xingmang).is_err());
    }
}
