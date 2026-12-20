use xingmang_install_core::*;
const LOCAL: Policy = Policy {
    install_enabled: true,
    launch_enabled: false,
    eligibility: Eligibility::Unknown,
};
fn pinned() -> Operation {
    Operation::Install {
        requested: ExactVersion::parse("1.2.3"),
        mode: Mode::Isolated,
    }
}
fn step(n: Notice, expected: Phase) -> Token {
    let Notice::Run(token, phase) = n else {
        panic!("{n:?}")
    };
    assert_eq!(phase, expected);
    token
}
fn native_queue() -> Queue {
    Queue::new(Platform::Windows, "x86_64", Node::default())
}

#[test]
fn only_pinned_supported_tools_can_omit_node_and_the_install_policy_still_applies() {
    let mut q = native_queue();
    for tool in [
        Tool::ClaudeDesktop,
        Tool::CodexDesktop,
        Tool::AntigravityDesktop,
    ] {
        assert!(q.submit(tool, pinned(), LOCAL).is_err());
    }
    assert_eq!(
        q.submit(
            Tool::Claude,
            Operation::Install {
                requested: None,
                mode: Mode::Isolated
            },
            LOCAL
        ),
        Err(Block::Unsupported)
    );
    assert_eq!(
        q.submit(
            Tool::Claude,
            pinned(),
            Policy {
                eligibility: Eligibility::SignedOut,
                ..LOCAL
            }
        ),
        Err(Block::SignIn)
    );
    for tool in [Tool::Claude, Tool::Codex, Tool::Grok, Tool::AntigravityCli] {
        let mut q = native_queue();
        let first = q.submit(tool, pinned(), LOCAL).unwrap();
        assert_eq!(q.submit(tool, pinned(), LOCAL).unwrap(), first);
        step(q.dispatch(|_| LOCAL).unwrap(), Phase::Resolve);
        assert!(q.dispatch(|_| LOCAL).is_none());
    }
}

#[test]
fn isolated_packages_on_mac_and_linux_skip_host_node_without_widening_the_catalog() {
    for os in [Platform::Mac, Platform::Linux] {
        for arch in ["x86_64", "aarch64"] {
            for tool in [Tool::Claude, Tool::Codex, Tool::Grok, Tool::AntigravityCli] {
                let mut q = Queue::new(os, arch, Node::default());
                let result = q.submit(tool, pinned(), LOCAL);
                if tool == Tool::AntigravityCli && os == Platform::Linux {
                    assert!(result.is_err());
                } else {
                    result.unwrap();
                    step(q.dispatch(|_| LOCAL).unwrap(), Phase::Resolve);
                }
            }
        }
    }
    for (os, arch) in [
        (Platform::Windows, "aarch64"),
        (Platform::Linux, "x86"),
        (Platform::Mac, "arm"),
    ] {
        let mut q = Queue::new(os, arch, Node::default());
        assert!(q.submit(Tool::Claude, pinned(), LOCAL).is_err());
    }
}

#[test]
fn a_failed_post_switch_check_requests_rollback_before_next_job() {
    let mut q = native_queue();
    let id = q.submit(Tool::Codex, pinned(), LOCAL).unwrap();
    q.submit(Tool::Claude, pinned(), LOCAL).unwrap();
    let token = step(q.dispatch(|_| LOCAL).unwrap(), Phase::Resolve);
    let mut next = |token, event, phase| step(q.report(token, event, LOCAL, 0).unwrap(), phase);
    let token = next(
        token,
        Event::Resolved {
            target: "1.2.3".into(),
            sources: vec![Source::Official],
        },
        Phase::Download(Source::Official),
    );
    let token = next(token, Event::Downloaded, Phase::VerifyStaged);
    let token = next(
        token,
        Event::Verified {
            version: "1.2.3".into(),
            entry_usable: true,
            package_valid: true,
        },
        Phase::Write,
    );
    let token = next(token, Event::Done, Phase::VerifyActive);
    let token = next(
        token,
        Event::Failed(Failure::WrongVersion),
        Phase::Rollback(Failure::WrongVersion),
    );
    assert!(q.dispatch(|_| LOCAL).is_none());
    assert_eq!(
        q.report(token, Event::Done, LOCAL, 0).unwrap(),
        Notice::Finished(id, Outcome::RolledBack(Failure::WrongVersion))
    );
    step(q.dispatch(|_| LOCAL).unwrap(), Phase::Resolve);
}
