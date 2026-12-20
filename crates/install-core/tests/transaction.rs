#![forbid(unsafe_code)]

mod common;
use common::*;
use xingmang_install_core::{Failure::*, Mode::*, Phase::*, Source::*, *};

fn downloading(mode: Mode) -> (Queue, Token) {
    let mut queue = Queue::new(Platform::Windows, "x86_64", READY);
    let id = queue.submit(Tool::Codex, install(mode), YES).unwrap();
    let resolve = start(&mut queue, id, Resolve);
    let download = next(
        &mut queue,
        resolve,
        resolved(&[Official, Official, Mirror]),
        Download(Official),
    );
    (queue, download)
}

fn check(version: &str, entry_usable: bool, package_valid: bool) -> Event {
    Event::Verified {
        version: version.into(),
        entry_usable,
        package_valid,
    }
}

fn valid() -> Event {
    check("1.2.3", true, true)
}

fn writing(mode: Mode) -> (Queue, Token) {
    let (mut queue, download) = downloading(mode);
    let verify = next(&mut queue, download, Event::Downloaded, VerifyStaged);
    let write = next(&mut queue, verify, valid(), Write);
    (queue, write)
}

#[test]
fn wrong_or_missing_staged_content_never_reaches_write() {
    for (event, reason) in [
        (check("1.2.3", true, false), PackageInvalid),
        (check("1.2.4", true, true), WrongVersion),
        (check("1.2.3", false, true), MissingEntry),
    ] {
        let (mut queue, first) = downloading(Managed);
        assert_eq!(
            queue.report(first, Event::Done, YES, 0),
            Err(Error::UnexpectedEvent)
        );
        let verify = next(&mut queue, first, Event::Downloaded, VerifyStaged);
        let second = next(&mut queue, verify, event.clone(), Download(Mirror));
        assert_eq!(
            queue.report(first, Event::Downloaded, YES, 0),
            Err(Error::Stale)
        );
        let verify = next(&mut queue, second, Event::Downloaded, VerifyStaged);
        assert_eq!(
            queue.report(verify, event, YES, 0).unwrap(),
            Notice::Finished(first.job(), Outcome::Failed(reason))
        );
    }
}

#[test]
fn recheck_permission_before_write_even_after_a_successful_download() {
    for (policy, block) in [
        (
            Policy {
                install_enabled: false,
                ..YES
            },
            Block::InstallDisabled,
        ),
        (
            Policy {
                eligibility: Eligibility::Empty,
                ..YES
            },
            Block::Recharge,
        ),
        (
            Policy {
                eligibility: Eligibility::SignedOut,
                ..YES
            },
            Block::SignIn,
        ),
    ] {
        let (mut queue, first) = downloading(Managed);
        let staged = next(&mut queue, first, Event::Downloaded, VerifyStaged);
        let restoring = Policy {
            eligibility: Eligibility::Restoring,
            ..YES
        };
        let waiting = run(
            queue.report(staged, valid(), restoring, 0).unwrap(),
            AwaitWritePermission,
        );
        assert_eq!(
            queue
                .report(waiting, Event::SessionReady, policy, 0)
                .unwrap(),
            Notice::Finished(first.job(), Outcome::Blocked(block))
        );
    }
}

#[test]
fn only_retryable_download_failures_switch_source() {
    for reason in [Network, StagingBusy] {
        let (mut queue, first) = downloading(Managed);
        next(&mut queue, first, Event::Failed(reason), Download(Mirror));
    }
    for reason in [DiskFull, ActiveBusy, WriteDenied, Other] {
        let (mut queue, first) = downloading(WindowsInPlace);
        assert_eq!(
            queue.report(first, Event::Failed(reason), YES, 0).unwrap(),
            Notice::Finished(first.job(), Outcome::Failed(reason))
        );
        let (mut queue, write) = writing(WindowsInPlace);
        assert_eq!(
            queue
                .report(write, Event::WriteUnchanged(reason), YES, 0)
                .unwrap(),
            Notice::Finished(write.job(), Outcome::Failed(reason))
        );
    }
}

#[test]
fn stopped_request_is_acknowledged_before_the_next_download_or_queue_release() {
    let (mut queue, first) = downloading(Managed);
    let waiting = queue.submit(Tool::Claude, install(Managed), YES).unwrap();
    for i in 0..12 {
        let progress = queue
            .report(first, Event::Sample { bytes: Some(9) }, YES, i * SAMPLE_MS)
            .unwrap();
        assert_eq!(
            progress,
            Notice::Progress(
                first,
                Progress {
                    elapsed_ms: i * SAMPLE_MS,
                    idle_ms: i * SAMPLE_MS,
                    bytes: Some(9),
                }
            )
        );
    }
    let stop = run(
        queue
            .report(first, Event::Sample { bytes: Some(9) }, YES, 180_000)
            .unwrap(),
        StopDownload(Some(Stalled)),
    );
    assert_eq!(queue.dispatch(|_| YES), None);
    assert_eq!(
        queue.report(first, Event::Downloaded, YES, 180_001),
        Err(Error::Stale)
    );
    let retry = run(
        queue.report(stop, Event::Stopped, YES, 181_000).unwrap(),
        Download(Mirror),
    );
    assert_eq!(
        queue
            .report(retry, Event::Sample { bytes: None }, YES, 182_000)
            .unwrap(),
        Notice::Progress(
            retry,
            Progress {
                elapsed_ms: 1_000,
                ..Progress::default()
            }
        )
    );
    let cancel = run(queue.cancel(retry.job()).unwrap(), StopDownload(None));
    assert_eq!(queue.dispatch(|_| YES), None);
    assert_eq!(
        queue.report(cancel, Event::Stopped, YES, 183_000).unwrap(),
        Notice::Finished(first.job(), Outcome::Cancelled)
    );
    start(&mut queue, waiting, Resolve);
}

#[test]
fn in_place_download_checks_platform_package_and_restores_cancellation_only_before_writing() {
    let (mut queue, first) = downloading(WindowsInPlace);
    let verify = next(&mut queue, first, Event::Downloaded, VerifyStaged);
    next(
        &mut queue,
        verify,
        check("1.2.3", false, false),
        Download(Mirror),
    );
    let (mut queue, write) = writing(WindowsInPlace);
    assert_eq!(queue.cancel(write.job()), Err(Error::CannotCancel(Write)));
    let retry = next(
        &mut queue,
        write,
        Event::WriteUnchanged(Network),
        Download(Mirror),
    );
    let stop = run(queue.cancel(retry.job()).unwrap(), StopDownload(None));
    assert_eq!(
        queue.report(retry, Event::Failed(Network), YES, 0),
        Err(Error::Stale)
    );
    assert_eq!(
        queue.report(stop, Event::Stopped, YES, 0).unwrap(),
        Notice::Finished(write.job(), Outcome::Cancelled)
    );

    let (mut queue, write) = writing(WindowsInPlace);
    assert_eq!(
        queue.report(write, Event::Failed(Network), YES, 0).unwrap(),
        Notice::Finished(write.job(), Outcome::InspectRequired(Network))
    );
}

#[test]
fn managed_failure_restores_or_retains_recovery_material_and_never_cleans_it() {
    for (restore, expected) in [
        (Event::Done, Outcome::RolledBack(MissingEntry)),
        (
            Event::Failed(ActiveBusy),
            Outcome::RecoveryRequired {
                cause: MissingEntry,
                restore_error: ActiveBusy,
            },
        ),
    ] {
        let (mut queue, write) = writing(Managed);
        let verify = next(&mut queue, write, Event::Done, VerifyActive);
        assert_eq!(
            queue.cancel(write.job()),
            Err(Error::CannotCancel(VerifyActive))
        );
        let rollback = next(
            &mut queue,
            verify,
            check("1.2.3", false, true),
            Rollback(MissingEntry),
        );
        assert_eq!(
            queue.cancel(write.job()),
            Err(Error::CannotCancel(Rollback(MissingEntry)))
        );
        assert_eq!(
            queue.report(rollback, restore, YES, 0).unwrap(),
            Notice::Finished(write.job(), expected)
        );
        assert_eq!(queue.phase(write.job()), None);
    }
}

#[test]
fn verified_update_remains_installed_even_on_cleanup_failure() {
    for (event, cleanup_pending) in [(Event::Done, false), (Event::Failed(StagingBusy), true)] {
        let (mut queue, write) = writing(Managed);
        let verify = next(&mut queue, write, Event::Done, VerifyActive);
        let cleanup = next(&mut queue, verify, valid(), Cleanup);
        assert_eq!(queue.cancel(write.job()), Err(Error::CannotCancel(Cleanup)));
        assert_eq!(
            queue.report(cleanup, event, YES, 0).unwrap(),
            Notice::Finished(write.job(), Outcome::Installed { cleanup_pending })
        );
        assert_eq!(
            queue.report(cleanup, Event::Done, YES, 0),
            Err(Error::Stale)
        );
        assert!(queue.submit(Tool::Codex, install(Managed), YES).is_ok());
    }
}
