//! Capture one local calendar per request. The end of a day is the next
//! local midnight, which is not necessarily 86,400 seconds away.
use crate::usage::{LocalDay, UsageError, UsagePlan, UsageRange};
use jiff::{Timestamp, tz::TimeZone};

#[derive(Clone)]
pub struct Calendar {
    now: i64,
    zone: TimeZone,
    days: Vec<LocalDay>,
}

impl Calendar {
    pub fn local(now: i64) -> Result<Self, UsageError> {
        let zone = TimeZone::try_system().map_err(|_| UsageError::InvalidCalendar)?;
        Self::build(now, zone)
    }

    pub fn in_zone(now: i64, name: &str) -> Result<Self, UsageError> {
        let zone = TimeZone::get(name).map_err(|_| UsageError::InvalidCalendar)?;
        Self::build(now, zone)
    }

    fn build(now: i64, zone: TimeZone) -> Result<Self, UsageError> {
        if !(1..=32_503_680_000).contains(&now) {
            return Err(UsageError::InvalidTimestamp);
        }
        let stamp = Timestamp::from_second(now).map_err(|_| UsageError::InvalidTimestamp)?;
        let mut date = stamp.to_zoned(zone.clone()).date();
        let mut days = Vec::with_capacity(30);
        for _ in 0..30 {
            let midnight = date
                .to_zoned(zone.clone())
                .map_err(|_| UsageError::InvalidCalendar)?;
            if midnight.date() != date {
                return Err(UsageError::InvalidCalendar);
            }
            days.push(LocalDay {
                start_secs: midnight.timestamp().as_second(),
                month: date.month() as u8,
                day: date.day() as u8,
                weekday: date.weekday().to_sunday_zero_offset() as u8,
            });
            date = date.yesterday().map_err(|_| UsageError::InvalidCalendar)?;
        }
        days.reverse();
        Ok(Self { now, zone, days })
    }

    pub fn plan(&self, range: UsageRange) -> Result<UsagePlan, UsageError> {
        UsagePlan::with_offset(range, self.now, &self.days, |secs| {
            Timestamp::from_second(secs)
                .map(|t| self.zone.to_offset(t).seconds())
                .unwrap_or(i32::MAX)
        })
    }

    pub fn now(&self) -> i64 {
        self.now
    }

    pub fn zone_name(&self) -> Option<&str> {
        self.zone.iana_name()
    }

    pub fn date(&self, secs: i64) -> Option<String> {
        Some(
            Timestamp::from_second(secs)
                .ok()?
                .to_zoned(self.zone.clone())
                .date()
                .to_string(),
        )
    }

    pub fn local_time(&self, secs: i64) -> Option<String> {
        let time = Timestamp::from_second(secs)
            .ok()?
            .to_zoned(self.zone.clone());
        Some(format!(
            "{} {:02}:{:02}",
            time.date(),
            time.hour(),
            time.minute()
        ))
    }

    /// Date-only upper bounds include the full day. Local times that do
    /// not exist in a DST gap must not silently move to a different hour.
    pub fn local_seconds(&self, text: &str, end: bool) -> Option<i64> {
        if !matches!(text.len(), 10 | 16)
            || !text.is_ascii()
            || !text.bytes().enumerate().all(|(i, b)| match i {
                4 | 7 => b == b'-',
                10 => b == b'T',
                13 => b == b':',
                _ => b.is_ascii_digit(),
            })
        {
            return None;
        }
        let date = text[..10].parse::<jiff::civil::Date>().ok()?;
        if text.len() == 10 {
            let start = date.to_zoned(self.zone.clone()).ok()?;
            if start.date() != date {
                return None;
            }
            if end {
                let stop = date.tomorrow().ok()?.to_zoned(self.zone.clone()).ok()?;
                stop.timestamp().as_second().checked_sub(1)
            } else {
                Some(start.timestamp().as_second())
            }
        } else {
            let hour = text[11..13].parse::<i8>().ok().filter(|v| *v < 24)?;
            let minute = text[14..16].parse::<i8>().ok().filter(|v| *v < 60)?;
            let local = date.at(hour, minute, 0, 0);
            let t = local.to_zoned(self.zone.clone()).ok()?;
            (t.datetime() == local).then(|| t.timestamp().as_second())
        }
    }
    pub fn day_start(&self, count: usize) -> Option<i64> {
        if count == 0 {
            return None;
        }
        self.days
            .get(self.days.len().checked_sub(count)?)
            .map(|d| d.start_secs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn calendar(day: &str) -> Calendar {
        let t: Timestamp = day.parse().unwrap();
        Calendar::in_zone(t.as_second(), "America/New_York").unwrap()
    }
    #[test]
    fn explicit_bounds_match_the_clock_and_invalid_times_are_rejected() {
        let c = calendar("2026-03-09T16:00:00Z");
        let start = c.local_seconds("2026-03-08", false).unwrap();
        assert_eq!(
            c.local_seconds("2026-03-08", true),
            Some(start + 23 * 3600 - 1)
        );
        assert_eq!(
            c.local_seconds("2026-03-08T03:01", false),
            Some(start + 2 * 3600 + 60)
        );
        for bad in [
            "2026-03-08T02:59",
            "2025-02-29",
            "2024-年-01",
            "2026-03-08T24:35",
            "2026-03-08T09:60",
            "2026-03-08Z",
        ] {
            assert_eq!(c.local_seconds(bad, false), None);
        }
    }
    #[test]
    fn queries_align_to_the_transition_and_local_midnight() {
        for (t, hours) in [("2026-03-09T16:00:00Z", 23), ("2026-11-02T17:00:00Z", 25)] {
            let cal = calendar(t);
            let plan = cal.plan(UsageRange::Days7).unwrap();
            let window = plan.queries()[5];
            assert_eq!(window.end_secs - window.start_secs + 1, hours * 3600);
            assert_eq!(window.end_secs + 1, plan.queries()[6].start_secs);
            assert!(
                cal.local_time(window.start_secs)
                    .unwrap()
                    .ends_with("00:00")
            );
            assert!(cal.local_time(window.end_secs).unwrap().ends_with("23:59"));
            assert!(cal.plan(UsageRange::Hours24).is_ok());
        }
    }
    #[test]
    fn local_dates_survive_year_and_leap_day_boundaries() {
        let c = calendar("2024-03-01T04:30:00Z");
        assert_eq!(c.date(c.now()).as_deref(), Some("2024-02-29"));
        assert_eq!(
            c.date(c.day_start(30).unwrap()).as_deref(),
            Some("2024-01-31")
        );
        assert_eq!(c.day_start(0), None);
        assert_eq!(c.day_start(31), None);
        assert_eq!(c.zone_name(), Some("America/New_York"));
        let c = calendar("2026-01-03T12:00:00Z");
        assert_eq!(c.plan(UsageRange::Days30).unwrap().queries().len(), 5);
        assert_eq!(
            c.date(c.day_start(7).unwrap()).as_deref(),
            Some("2025-12-28")
        );
    }
}
