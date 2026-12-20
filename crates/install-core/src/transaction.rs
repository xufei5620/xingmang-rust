use super::progress::Watch;
use super::*;

pub(crate) enum Advance {
    Run(Phase),
    Progress(Progress),
    Finish(Outcome),
}

#[derive(Default)]
pub(crate) struct Transaction {
    target: String,
    sources: Vec<Source>,
    watch: Watch,
}

impl Transaction {
    fn download(
        &mut self,
        op: &Operation,
        policy: Policy,
        now_ms: u64,
        exhausted: Failure,
    ) -> Advance {
        match policy.check(op) {
            Err(Block::WaitForSession) => {
                return Advance::Run(Phase::AwaitDownloadPermission(exhausted));
            }
            Err(block) => return Advance::Finish(Outcome::Blocked(block)),
            Ok(()) => {}
        }
        while let Some(source) = self.sources.pop() {
            if source == Source::Bucket && !policy.allows_bucket() {
                continue;
            }
            self.watch = Watch::new(now_ms);
            return Advance::Run(Phase::Download(source));
        }
        Advance::Finish(Outcome::Failed(exhausted))
    }

    fn before_write(op: &Operation, policy: Policy) -> Advance {
        match policy.check(op) {
            Ok(()) => Advance::Run(Phase::Write),
            Err(Block::WaitForSession) => Advance::Run(Phase::AwaitWritePermission),
            Err(block) => Advance::Finish(Outcome::Blocked(block)),
        }
    }

    fn after_write(mode: Mode, reason: Failure) -> Advance {
        if matches!(mode, Mode::Managed | Mode::Isolated) {
            Advance::Run(Phase::Rollback(reason))
        } else {
            Advance::Finish(Outcome::InspectRequired(reason))
        }
    }

    fn retry(&mut self, op: &Operation, policy: Policy, now_ms: u64, reason: Failure) -> Advance {
        match reason {
            Failure::Network
            | Failure::Stalled
            | Failure::TimedOut
            | Failure::StagingBusy
            | Failure::PackageInvalid
            | Failure::WrongVersion
            | Failure::MissingEntry => self.download(op, policy, now_ms, reason),
            _ => Advance::Finish(Outcome::Failed(reason)),
        }
    }

    pub fn advance(
        &mut self,
        op: &Operation,
        phase: Phase,
        event: Event,
        policy: Policy,
        now_ms: u64,
    ) -> Result<Advance, Error> {
        use Advance::{Finish, Run};
        let Operation::Install { requested, mode } = op else {
            return Err(Error::UnexpectedEvent);
        };
        Ok(match (phase, event) {
            (Phase::Resolve, Event::Resolved { target, sources }) => {
                if requested.as_ref().is_some_and(|v| v.as_str() != target) {
                    return Ok(Finish(Outcome::Failed(Failure::WrongVersion)));
                }
                self.target = target;
                for source in sources {
                    if !self.sources.contains(&source) {
                        self.sources.push(source);
                    }
                }
                self.sources.reverse();
                self.download(op, policy, now_ms, Failure::NoSource)
            }
            (Phase::AwaitDownloadPermission(reason), Event::SessionReady) => {
                self.download(op, policy, now_ms, reason)
            }
            (Phase::Download(_), Event::Sample { bytes }) => match self.watch.sample(now_ms, bytes)
            {
                Ok(progress) => Advance::Progress(progress),
                Err(reason) => Run(Phase::StopDownload(Some(reason))),
            },
            (Phase::Download(_), Event::Downloaded) => Run(Phase::VerifyStaged),
            (Phase::StopDownload(None), Event::Stopped) => Finish(Outcome::Cancelled),
            (Phase::StopDownload(Some(reason)), Event::Stopped) => {
                self.retry(op, policy, now_ms, reason)
            }
            (Phase::Download(_) | Phase::VerifyStaged, Event::Failed(reason))
            | (Phase::Write, Event::WriteUnchanged(reason)) => {
                self.retry(op, policy, now_ms, reason)
            }
            (
                Phase::VerifyStaged | Phase::VerifyActive,
                Event::Verified {
                    version,
                    entry_usable,
                    package_valid,
                },
            ) => {
                // Windows 原地写入与独立安装器在安装之前只有下载副本可核对。
                // 托管副本必须先在暂存目录验入口。任何方式写完都要再验实际入口。
                let active = phase == Phase::VerifyActive;
                let error = if !package_valid {
                    Some(Failure::PackageInvalid)
                } else if version != self.target {
                    Some(Failure::WrongVersion)
                } else if (active || matches!(*mode, Mode::Managed | Mode::Isolated))
                    && !entry_usable
                {
                    Some(Failure::MissingEntry)
                } else {
                    None
                };
                match (active, error) {
                    (false, Some(reason)) => self.retry(op, policy, now_ms, reason),
                    (true, Some(reason)) => Self::after_write(*mode, reason),
                    (false, None) => Self::before_write(op, policy),
                    (true, None) => Run(Phase::Cleanup),
                }
            }
            (Phase::AwaitWritePermission, Event::SessionReady) => Self::before_write(op, policy),
            (Phase::Write, Event::Done) => Run(Phase::VerifyActive),
            (Phase::Write | Phase::VerifyActive, Event::Failed(reason)) => {
                Self::after_write(*mode, reason)
            }
            (Phase::Rollback(cause), Event::Done) => Finish(Outcome::RolledBack(cause)),
            (Phase::Rollback(cause), Event::Failed(restore_error)) => {
                Finish(Outcome::RecoveryRequired {
                    cause,
                    restore_error,
                })
            }
            (Phase::Cleanup, Event::Done) => Finish(Outcome::Installed {
                cleanup_pending: false,
            }),
            (Phase::Cleanup, Event::Failed(_)) => Finish(Outcome::Installed {
                cleanup_pending: true,
            }),
            (
                Phase::Resolve | Phase::AwaitDownloadPermission(_) | Phase::AwaitWritePermission,
                Event::Failed(reason),
            ) => Finish(Outcome::Failed(reason)),
            _ => return Err(Error::UnexpectedEvent),
        })
    }
}
