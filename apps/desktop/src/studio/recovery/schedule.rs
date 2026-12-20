use std::time::{Duration, Instant};

const QUIET: Duration = Duration::from_millis(800);
const MAX_DELAY: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Step {
    Put(u64),
    Clear,
}

impl Step {
    fn revision(self) -> Option<u64> {
        match self {
            Self::Put(id) => Some(id),
            Self::Clear => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Status {
    Clean,
    Pending,
    Writing,
    Protected,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Ticket {
    pub(super) step: Step,
    serial: u64,
}

/// 一个项目独用一个调度器。只有收到有效的成功回执才更新已落盘的草稿版本。
#[derive(Default)]
pub(super) struct Schedule {
    desired: Option<u64>,
    persisted: Option<u64>,
    writing: Option<Ticket>,
    serial: u64,
    // 本批修改的首次、末次时间。清理和手动重试无需等待。
    window: Option<(Instant, Instant)>,
    failed: bool,
}

impl Schedule {
    pub(super) fn observe(&mut self, revision: Option<u64>, now: Instant) {
        if revision == self.desired {
            return;
        }
        self.desired = revision;
        self.failed = false;

        // 例如 A 已落盘，B 正在写入，此时撤销到 A 仍需为重写 A 计时。
        let projected = self.writing.map_or(self.persisted, |t| t.step.revision());
        if revision.is_none() || revision == projected {
            self.window = None;
        } else {
            let (_, last) = self.window.get_or_insert((now, now));
            *last = now;
        }
    }

    /// force 只跳过防抖，不能并发写入或自动重复失败的操作。
    pub(super) fn begin(&mut self, now: Instant, force: bool) -> Option<Ticket> {
        if self.status() != Status::Pending {
            return None;
        }
        if !force
            && self.window.is_some_and(|(first, last)| {
                now.saturating_duration_since(last) < QUIET
                    && now.saturating_duration_since(first) < MAX_DELAY
            })
        {
            return None;
        }
        self.serial = self.serial.wrapping_add(1);
        let ticket = Ticket {
            step: self.desired.map_or(Step::Clear, Step::Put),
            serial: self.serial,
        };
        self.writing = Some(ticket);
        self.window = None;
        Some(ticket)
    }

    /// 返回是否接收了这张票据。过时或重复的回执不会影响当前任务。
    pub(super) fn finish(&mut self, t: Ticket, success: bool) -> bool {
        if self.writing != Some(t) {
            return false;
        }
        self.writing = None;
        let revision = t.step.revision();
        if success {
            self.persisted = revision;
        }
        // 若已编辑到其他版本，旧任务的失败不应阻止新版本写入。
        self.failed = !success && self.desired == revision;
        if self.persisted == self.desired {
            self.window = None;
        }
        true
    }

    pub(super) fn retry(&mut self) {
        self.failed = false;
    }

    pub(super) fn status(&self) -> Status {
        if self.writing.is_some() {
            Status::Writing
        } else if self.failed {
            Status::Failed
        } else if self.desired != self.persisted {
            Status::Pending
        } else if self.desired.is_some() {
            Status::Protected
        } else {
            Status::Clean
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn protected(now: Instant) -> Schedule {
        let mut s = Schedule::default();
        s.observe(Some(1), now);
        let ticket = s.begin(now, true).unwrap();
        assert!(s.finish(ticket, true));
        assert_eq!(s.status(), Status::Protected);
        s
    }

    #[test]
    fn duplicate_samples_do_not_delay_writes_or_rewrite_protected_content() {
        let now = Instant::now();
        let mut s = Schedule::default();
        assert_eq!(s.status(), Status::Clean);
        assert_eq!(s.begin(now, true), None);
        s.observe(Some(0), now);
        s.observe(Some(0), now + Duration::from_millis(799));
        assert_eq!(s.begin(now + Duration::from_millis(799), false), None);
        let t = s.begin(now + QUIET, false).unwrap();
        assert_eq!(t.step, Step::Put(0));
        assert!(s.finish(t, true));
        s.observe(Some(0), now + MAX_DELAY);
        assert_eq!(s.status(), Status::Protected);
        assert_eq!(s.begin(now + MAX_DELAY, true), None);
    }

    #[test]
    fn continuous_edits_coalesce_until_the_five_second_limit() {
        let now = Instant::now();
        let mut s = Schedule::default();
        for id in 0..=7 {
            let at = now + Duration::from_millis(id * 700);
            s.observe(Some(id), at);
            assert_eq!(s.begin(at, false), None);
        }
        assert_eq!(s.begin(now + Duration::from_millis(4999), false), None);
        assert_eq!(s.begin(now + MAX_DELAY, false).unwrap().step, Step::Put(7));
    }

    #[test]
    fn edits_while_writing_keep_their_own_deadline_and_only_the_latest_id() {
        let now = Instant::now();
        let mut s = Schedule::default();
        s.observe(Some(1), now);
        let first = s.begin(now, true).unwrap();
        s.observe(Some(2), now);
        s.observe(Some(3), now + QUIET);
        assert_eq!(s.status(), Status::Writing);
        assert_eq!(s.begin(now + QUIET, true), None);
        assert!(s.finish(first, true));
        assert_eq!(s.status(), Status::Pending);
        assert_eq!(s.begin(now + QUIET, false), None);
        assert_eq!(s.begin(now + QUIET * 2, false).unwrap().step, Step::Put(3));
    }

    #[test]
    fn undo_during_write_restores_the_previous_draft_only_if_overwritten() {
        let now = Instant::now();
        for success in [true, false] {
            let mut s = protected(now);
            s.observe(Some(2), now);
            let write = s.begin(now, true).unwrap();
            s.observe(Some(1), now);
            assert!(s.finish(write, success));
            if success {
                assert_eq!(s.begin(now + QUIET, false).unwrap().step, Step::Put(1));
            } else {
                assert_eq!(s.status(), Status::Protected);
                assert_eq!(s.begin(now, true), None);
            }
        }
    }

    #[test]
    fn manual_save_during_first_write_clears_only_a_successful_draft() {
        let now = Instant::now();
        for success in [true, false] {
            let mut s = Schedule::default();
            s.observe(Some(1), now);
            let write = s.begin(now, true).unwrap();
            s.observe(None, now);
            assert_eq!(s.begin(now, true), None);
            assert!(s.finish(write, success));
            if success {
                let clear = s.begin(now, false).unwrap();
                assert_eq!(clear.step, Step::Clear);
                assert!(s.finish(clear, true));
            }
            assert_eq!(s.status(), Status::Clean);
            assert_eq!(s.begin(now, true), None);
        }
    }

    #[test]
    fn manual_save_still_clears_the_older_draft_after_a_failed_update() {
        let now = Instant::now();
        let mut s = protected(now);
        s.observe(Some(2), now);
        let write = s.begin(now, true).unwrap();
        s.observe(None, now);
        assert!(s.finish(write, false));
        assert_eq!(s.begin(now, false).unwrap().step, Step::Clear);
    }

    #[test]
    fn editing_during_clear_rechecks_what_is_actually_on_disk() {
        let now = Instant::now();
        for success in [true, false] {
            let mut s = protected(now);
            s.observe(None, now);
            let clear = s.begin(now, false).unwrap();
            s.observe(Some(1), now);
            assert!(s.finish(clear, success));
            if success {
                assert_eq!(s.begin(now + QUIET, false).unwrap().step, Step::Put(1));
            } else {
                assert_eq!(s.status(), Status::Protected);
            }
        }
    }

    #[test]
    fn retry_has_a_distinct_ticket_and_rejects_duplicate_completions() {
        let now = Instant::now();
        let mut s = protected(now);
        s.observe(None, now);
        let first = s.begin(now, false).unwrap();
        assert!(s.finish(first, false));
        assert_eq!(s.status(), Status::Failed);
        assert_eq!(s.begin(now + MAX_DELAY, true), None);
        s.retry();
        let second = s.begin(now + MAX_DELAY, false).unwrap();
        assert_eq!(first.step, second.step);
        assert_ne!(first, second);
        assert!(!s.finish(first, true));
        assert_eq!(s.status(), Status::Writing);
        assert!(s.finish(second, true));
        assert!(!s.finish(second, false));
        assert_eq!(s.status(), Status::Clean);
    }

    #[test]
    fn only_changed_content_unblocks_a_failed_put_without_manual_retry() {
        let now = Instant::now();
        let mut s = protected(now);
        s.observe(Some(2), now);
        let write = s.begin(now, true).unwrap();
        assert!(s.finish(write, false));
        s.observe(Some(2), now + MAX_DELAY);
        assert_eq!(s.status(), Status::Failed);
        assert_eq!(s.begin(now + MAX_DELAY, false), None);
        s.observe(Some(3), now + MAX_DELAY);
        assert_eq!(s.begin(now + MAX_DELAY, false), None);
        let next = s.begin(now + MAX_DELAY + QUIET, false).unwrap();
        assert_eq!(next.step, Step::Put(3));
        assert!(s.finish(next, false));
        s.observe(Some(1), now + MAX_DELAY + QUIET);
        assert_eq!(s.status(), Status::Protected);
    }
}
