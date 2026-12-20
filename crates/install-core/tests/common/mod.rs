use xingmang_install_core::*;

pub const READY: Node = Node {
    major: Some(20),
    npm: true,
};
pub const YES: Policy = Policy {
    install_enabled: true,
    launch_enabled: true,
    eligibility: Eligibility::Allowed,
};

pub fn install(mode: Mode) -> Operation {
    Operation::Install {
        requested: None,
        mode,
    }
}

pub fn run(notice: Notice, phase: Phase) -> Token {
    let Notice::Run(token, actual) = notice else {
        panic!("{notice:?}")
    };
    assert_eq!(actual, phase);
    token
}

pub fn start(queue: &mut Queue, id: JobId, phase: Phase) -> Token {
    let token = run(queue.dispatch(|_| YES).unwrap(), phase);
    assert_eq!(token.job(), id);
    token
}

pub fn next(queue: &mut Queue, token: Token, event: Event, phase: Phase) -> Token {
    run(queue.report(token, event, YES, 0).unwrap(), phase)
}

pub fn resolved(sources: &[Source]) -> Event {
    Event::Resolved {
        target: "1.2.3".into(),
        sources: sources.to_vec(),
    }
}
