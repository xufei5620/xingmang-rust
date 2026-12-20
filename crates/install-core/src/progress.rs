use crate::Failure;

pub const SAMPLE_MS: u64 = 15_000;
const SLEEP_GAP_MS: u64 = 60_000;
const STALL_MS: u64 = 3 * 60_000;
const LIMIT_MS: u64 = 30 * 60_000;

/// 由宿主按 SAMPLE_MS 提交单调时钟和暂存目录字节数，读不到时传 None。
/// 等待时间仅统计本次来源，换源重新计时。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Progress {
    pub elapsed_ms: u64,
    pub idle_ms: u64,
    pub bytes: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Watch {
    last_ms: u64,
    progress: Progress,
}

impl Watch {
    pub fn new(now_ms: u64) -> Self {
        Self {
            last_ms: now_ms,
            ..Self::default()
        }
    }

    pub fn sample(&mut self, now_ms: u64, bytes: Option<u64>) -> Result<Progress, Failure> {
        let step = now_ms
            .checked_sub(self.last_ms)
            .filter(|&step| step <= SLEEP_GAP_MS);
        self.last_ms = now_ms;
        let p = &mut self.progress;
        p.elapsed_ms = p.elapsed_ms.saturating_add(step.unwrap_or(SAMPLE_MS));
        // 休眠、无法测量、npm 丢弃半截文件后缩小，均重新给满三分钟。
        if bytes.is_some() && p.bytes == bytes {
            p.idle_ms = step.map_or(0, |ms| p.idle_ms.saturating_add(ms));
        } else {
            p.idle_ms = 0;
        }
        p.bytes = bytes.or(p.bytes);
        if p.elapsed_ms >= LIMIT_MS {
            Err(Failure::TimedOut)
        } else if p.idle_ms >= STALL_MS {
            Err(Failure::Stalled)
        } else {
            Ok(*p)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_minutes_of_observed_inactivity() {
        let mut watch = Watch::new(0);
        for i in 0..12 {
            watch.sample(i * SAMPLE_MS, Some(0)).unwrap();
        }
        watch.sample(STALL_MS - 1, Some(0)).unwrap();
        assert_eq!(watch.sample(STALL_MS, Some(0)), Err(Failure::Stalled));
    }

    #[test]
    fn sleep_backwards_clock_unreadable_and_shrink_restart_window() {
        let mut watch = Watch::new(0);
        watch.sample(0, Some(100)).unwrap();
        for now in [60_000, 120_000, 160_000] {
            watch.sample(now, Some(100)).unwrap();
        }
        let woke = watch.sample(3_600_000, Some(100)).unwrap();
        assert_eq!((woke.elapsed_ms, woke.idle_ms), (175_000, 0));
        assert_eq!(watch.sample(10, Some(100)).unwrap().idle_ms, 0);
        assert_eq!(watch.sample(20, Some(100)).unwrap().idle_ms, 10);
        assert_eq!(watch.sample(30, None).unwrap().idle_ms, 0);
        assert_eq!(watch.sample(40, Some(1)).unwrap().idle_ms, 0);
    }

    #[test]
    fn ceiling_applies_even_when_progress_never_stops_or_cannot_be_read() {
        for readable in [true, false] {
            let mut watch = Watch::new(0);
            for i in 1..120 {
                watch.sample(i * SAMPLE_MS, readable.then_some(i)).unwrap();
            }
            assert_eq!(watch.sample(LIMIT_MS, Some(120)), Err(Failure::TimedOut));
        }
    }
}
