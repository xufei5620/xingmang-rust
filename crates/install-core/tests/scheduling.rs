#![forbid(unsafe_code)]

mod common;
use common::*;
use xingmang_install_core::{Mode::*, Operation::*, Phase, Platform::*, Tool::*, *};

const OPEN: Operation = Launch { native: false };
const NATIVE_OPEN: Operation = Launch { native: true };

#[test]
fn node_preparation_is_shared_and_failure_fans_out_before_any_download() {
    let mut queue = Queue::new(Mac, "aarch64", Node::default());
    let first = queue.submit(Claude, install(Managed), YES).unwrap();
    let token = start(&mut queue, first, Phase::PrepareNode);
    let second = queue.submit(Grok, install(Managed), YES).unwrap();
    let launch = queue.submit(Codex, NATIVE_OPEN, YES).unwrap();
    let desktop = queue.submit(WorkBuddy, OPEN, YES).unwrap();
    assert_eq!(
        queue.cancel(first),
        Err(Error::CannotCancel(Phase::PrepareNode))
    );
    start(&mut queue, desktop, Phase::Launch);
    assert_eq!(queue.dispatch(|_| YES), None);
    assert_eq!(
        queue.node_finished(token, Err(Failure::Network)).unwrap(),
        [first, second].map(|id| Notice::Finished(id, Outcome::NodeFailed(Failure::Network)))
    );
    assert_eq!(queue.node_finished(token, Ok(READY)), Err(Error::Stale));
    start(&mut queue, launch, Phase::Launch);
}

#[test]
fn runtime_must_be_rechecked_and_is_not_prepared_again_after_success() {
    let mut queue = Queue::new(Linux, "x86_64", Node::default());
    let id = queue.submit(Codex, install(Managed), YES).unwrap();
    let node = start(&mut queue, id, Phase::PrepareNode);
    assert_eq!(
        queue
            .node_finished(
                node,
                Ok(Node {
                    npm: false,
                    ..READY
                })
            )
            .unwrap(),
        [Notice::Finished(
            id,
            Outcome::NodeFailed(Failure::NodeUnusable)
        )]
    );
    let first = queue.submit(Codex, install(Managed), YES).unwrap();
    let second = queue.submit(Claude, install(Managed), YES).unwrap();
    let node = start(&mut queue, first, Phase::PrepareNode);
    assert_eq!(queue.dispatch(|_| YES), None);
    assert!(queue.node_finished(node, Ok(READY)).unwrap().is_empty());
    let resolve = start(&mut queue, first, Phase::Resolve);
    assert_eq!(queue.dispatch(|_| YES), None);
    assert_eq!(
        queue
            .report(resolve, Event::Failed(Failure::Network), YES, 0)
            .unwrap(),
        Notice::Finished(first, Outcome::Failed(Failure::Network))
    );
    start(&mut queue, second, Phase::Resolve);
}

#[test]
fn windows_grok_and_installed_official_clis_skip_node_but_ordinary_clis_require_it() {
    let mut queue = Queue::new(Windows, "x86_64", Node::default());
    let grok = queue.submit(Grok, install(Native), YES).unwrap();
    start(&mut queue, grok, Phase::Resolve);
    for tool in [Claude, Codex] {
        let native = queue.submit(tool, NATIVE_OPEN, YES).unwrap();
        let token = start(&mut queue, native, Phase::Launch);
        queue.report(token, Event::Done, YES, 0).unwrap();
        let npm = queue.submit(tool, OPEN, YES).unwrap();
        assert_eq!(
            queue.dispatch(|_| YES),
            Some(Notice::Finished(npm, Outcome::Blocked(Block::NodeRequired)))
        );
    }
    assert_eq!(
        queue.submit(WorkBuddy, install(Native), YES),
        Err(Block::ManualOnly)
    );
    assert_eq!(
        queue.submit(Grok, install(Managed), YES),
        Err(Block::Unsupported)
    );
    assert_eq!(
        Queue::new(Linux, "x86_64", READY).submit(CodexDesktop, OPEN, YES),
        Err(Block::Unsupported)
    );
}

#[test]
fn same_version_joins_but_different_or_implicit_targets_cannot_overwrite_progress() {
    let mut queue = Queue::new(Windows, "x86_64", READY);
    let exact = |value| Install {
        requested: Some(ExactVersion::parse(value).unwrap()),
        mode: Managed,
    };
    let job = queue.submit(Codex, exact("1.2.3"), YES).unwrap();
    let resolve = start(&mut queue, job, Phase::Resolve);
    assert_eq!(queue.submit(Codex, exact("1.2.3"), YES), Ok(job));
    for other in [exact("1.2.4"), install(Managed)] {
        assert_eq!(
            queue.submit(Codex, other, YES),
            Err(Block::ConflictingInstall)
        );
    }
    let event = Event::Resolved {
        target: "1.2.4".into(),
        sources: vec![Source::Official],
    };
    assert_eq!(
        queue.report(resolve, event, YES, 0).unwrap(),
        Notice::Finished(job, Outcome::Failed(Failure::WrongVersion))
    );
    let retry = queue.submit(Codex, exact("1.2.4"), YES).unwrap();
    assert_ne!(job, retry);
    start(&mut queue, retry, Phase::Resolve);
}

#[test]
fn queue_serializes_npm_and_setup_separately_and_preserves_same_tool_order() {
    let mut queue = Queue::new(Windows, "x86_64", READY);
    let cli = queue.submit(Claude, install(Managed), YES).unwrap();
    let queued = queue.submit(Codex, install(Managed), YES).unwrap();
    let open = queue.submit(Claude, OPEN, YES).unwrap();
    let desktop = queue.submit(ClaudeDesktop, install(Native), YES).unwrap();
    let waiting_setup = queue.submit(CodexDesktop, install(Native), YES).unwrap();
    let waiting_open = queue.submit(ClaudeDesktop, OPEN, YES).unwrap();
    let agy = queue.submit(AntigravityCli, install(Native), YES).unwrap();
    let a = start(&mut queue, cli, Phase::Resolve);
    let b = start(&mut queue, desktop, Phase::Resolve);
    start(&mut queue, agy, Phase::Resolve);
    assert_eq!(queue.dispatch(|_| YES), None);
    assert_eq!(queue.phase(queued), Some(Phase::Queued));
    assert_eq!(
        queue.cancel(queued),
        Ok(Notice::Finished(queued, Outcome::Cancelled))
    );
    assert_eq!(queue.phase(cli), Some(Phase::Resolve));
    queue
        .report(a, Event::Failed(Failure::Other), YES, 0)
        .unwrap();
    start(&mut queue, open, Phase::Launch);
    queue
        .report(b, Event::Failed(Failure::Other), YES, 0)
        .unwrap();
    start(&mut queue, waiting_setup, Phase::Resolve);
    start(&mut queue, waiting_open, Phase::Launch);
}

#[test]
fn pending_runtime_prevents_later_launch_from_skipping_ahead() {
    let mut queue = Queue::new(Windows, "x86_64", Node::default());
    let previous = queue.submit(Claude, NATIVE_OPEN, YES).unwrap();
    let open = start(&mut queue, previous, Phase::Launch);
    let codex = queue.submit(Codex, install(Managed), YES).unwrap();
    let grok = queue.submit(Grok, OPEN, YES).unwrap();
    assert_eq!(queue.dispatch(|_| YES), None);
    queue.report(open, Event::Done, YES, 0).unwrap();
    let node = start(&mut queue, codex, Phase::PrepareNode);
    assert_eq!(queue.dispatch(|_| YES), None);
    queue.node_finished(node, Ok(READY)).unwrap();
    start(&mut queue, codex, Phase::Resolve);
    start(&mut queue, grok, Phase::Launch);
}

#[test]
fn installation_rechecks_gate_while_launch_and_uninstall_use_separate_rules() {
    let mut queue = Queue::new(Windows, "x86_64", READY);
    let off = Policy {
        install_enabled: false,
        ..YES
    };
    let empty = Policy {
        eligibility: Eligibility::Empty,
        ..YES
    };
    let restoring = Policy {
        eligibility: Eligibility::Restoring,
        ..YES
    };
    let signed_out = Policy {
        eligibility: Eligibility::SignedOut,
        ..YES
    };
    let switch = Uninstall { reinstall: true };
    assert_eq!(
        queue.submit(Claude, install(Managed), signed_out),
        Err(Block::SignIn)
    );
    assert_eq!(
        queue.submit(Claude, switch.clone(), empty),
        Err(Block::Recharge)
    );
    assert_eq!(
        queue.submit(Claude, install(Managed), off),
        Err(Block::InstallDisabled)
    );
    let wait = queue.submit(Claude, install(Managed), restoring).unwrap();
    assert_eq!(queue.dispatch(|_| restoring), None);
    assert_eq!(
        queue.dispatch(|_| empty),
        Some(Notice::Finished(wait, Outcome::Blocked(Block::Recharge)))
    );
    let replace = queue.submit(Claude, switch, YES).unwrap();
    assert_eq!(
        queue.dispatch(|_| off),
        Some(Notice::Finished(
            replace,
            Outcome::Blocked(Block::InstallDisabled)
        ))
    );
    let uninstall = queue
        .submit(Claude, Uninstall { reinstall: false }, signed_out)
        .unwrap();
    let token = run(queue.dispatch(|_| off).unwrap(), Phase::Uninstall);
    assert_eq!(
        queue.report(token, Event::Done, off, 0).unwrap(),
        Notice::Finished(uninstall, Outcome::Uninstalled)
    );
    let launch = queue.submit(Claude, OPEN, off).unwrap();
    let no_launch = Policy {
        launch_enabled: false,
        ..YES
    };
    assert_eq!(
        queue.dispatch(|_| no_launch),
        Some(Notice::Finished(
            launch,
            Outcome::Blocked(Block::LaunchDisabled)
        ))
    );
}

#[test]
fn unknown_credit_skips_bucket_and_rechecking_after_node_can_still_block_install() {
    let mut queue = Queue::new(Windows, "x86_64", Node::default());
    let unknown = Policy {
        eligibility: Eligibility::Unknown,
        ..YES
    };
    let install_id = queue.submit(Codex, install(Managed), unknown).unwrap();
    let node = start(&mut queue, install_id, Phase::PrepareNode);
    queue.node_finished(node, Ok(READY)).unwrap();
    let off = Policy {
        install_enabled: false,
        ..YES
    };
    assert_eq!(
        queue.dispatch(|_| off),
        Some(Notice::Finished(
            install_id,
            Outcome::Blocked(Block::InstallDisabled)
        ))
    );
    let grok = queue.submit(Grok, install(Native), unknown).unwrap();
    let resolve = start(&mut queue, grok, Phase::Resolve);
    let event = resolved(&[Source::Bucket, Source::Official]);
    let token = run(
        queue.report(resolve, event, unknown, 0).unwrap(),
        Phase::Download(Source::Official),
    );
    next(&mut queue, token, Event::Downloaded, Phase::VerifyStaged);
}
