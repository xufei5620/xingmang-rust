use crate::{Line, MINUTE, MediaType, Preference, Realm, Route};

const BLOCKED_MEMORY_MS: u64 = 30 * MINUTE;
const BLOCKED_CAPACITY: usize = 64;
const ANSWER_WAIT_MS: u64 = 4_000;

/// Path IDs are stable opaque identifiers issued by the host for the exact
/// path, excluding query and fragment. No request data is retained here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Endpoint {
    Pricing,
    SendVerification,
    SendPasswordReset,
    Notice,
    VideoContent(u64),
    Other(u64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Read,
    Write,
    StreamingBody,
}

impl Operation {
    pub fn from_method(method: &str, streaming_body: bool) -> Self {
        if streaming_body {
            Self::StreamingBody
        } else if ["GET", "HEAD", "OPTIONS"]
            .iter()
            .any(|m| method.eq_ignore_ascii_case(m))
        {
            Self::Read
        } else {
            Self::Write
        }
    }
}

/// These failures are known to have occurred before delivery. In particular
/// a connection reset, general timeout or interrupted handshake is not proof.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unsent {
    NameResolution,
    ConnectionRefused,
    ConnectionTimeout,
    Unreachable,
    CertificateRejected,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Response {
        status: u16,
        media: MediaType,
    },
    OpaqueRedirect,
    Unsent(Unsent),
    /// An interrupted handshake, reset or other possibly delivered request.
    ConnectionLost,
    /// The transport timed out before headers, but the caller is still waiting.
    NoAnswer,
    /// A non-route failure such as a local client error.
    OtherError,
}

/// Only route-relevant evidence goes to the health controller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Issue {
    Network,
    NoAnswer,
    Body,
    Gateway,
    Intercepted,
}

impl Issue {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Network => "request",
            Self::NoAnswer => "no-answer",
            Self::Body => "body",
            Self::Gateway => "gateway",
            Self::Intercepted => "intercepted",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Report {
    pub realm: Realm,
    pub line: Line,
    pub issue: Issue,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Answer {
    Service,
    Blocked,
    Failed { issue: Issue, unsent: bool },
    OtherError,
}

impl Outcome {
    fn classify(self, line: Line, endpoint: Endpoint) -> Answer {
        let failure = |issue, unsent| Answer::Failed { issue, unsent };
        match self {
            Self::Unsent(_) => failure(Issue::Network, true),
            Self::ConnectionLost => failure(Issue::Network, false),
            Self::NoAnswer => failure(Issue::NoAnswer, false),
            Self::OtherError => Answer::OtherError,
            Self::OpaqueRedirect
            | Self::Response {
                status: 301 | 302 | 303 | 307 | 308,
                ..
            } => {
                if matches!(endpoint, Endpoint::VideoContent(_)) {
                    Answer::Service
                } else {
                    // The host contract guarantees these endpoints never redirect.
                    failure(Issue::Intercepted, true)
                }
            }
            Self::Response {
                media: MediaType::Json,
                ..
            } => Answer::Service,
            Self::Response { status: 404, .. } if line == Line::Direct => Answer::Blocked,
            Self::Response { status: 404, .. } => Answer::Service,
            Self::Response {
                status: 502..=504, ..
            } => failure(Issue::Gateway, false),
            Self::Response {
                media: MediaType::Html,
                ..
            } => failure(Issue::Intercepted, false),
            Self::Response { .. } => Answer::Service,
        }
    }
}

#[derive(Default)]
pub struct PathMemory {
    entries: Vec<(Realm, Endpoint, u64)>,
}

impl PathMemory {
    fn remember(&mut self, realm: Realm, endpoint: Endpoint, now: u64) {
        self.entries
            .retain(|&(site, path, _)| site != realm || path != endpoint);
        if self.entries.len() == BLOCKED_CAPACITY {
            self.entries.remove(0);
        }
        self.entries.push((realm, endpoint, now));
    }

    fn primary_only(&mut self, realm: Realm, endpoint: Endpoint, now: u64) -> bool {
        self.entries
            .retain(|&(_, _, at)| at <= now && now - at < BLOCKED_MEMORY_MS);
        (realm == Realm::Xingmang && endpoint == Endpoint::Pricing)
            || self
                .entries
                .iter()
                .any(|&(site, path, _)| site == realm && path == endpoint)
    }

    /// Send the initial attempt on request.first_line(). Keep each outcome
    /// until a Finish or Cancel action so that a blocked fallback cannot mask it.
    pub fn begin(
        &mut self,
        route: Route,
        endpoint: Endpoint,
        operation: Operation,
        now: u64,
    ) -> Request {
        let line = match route.preference {
            Preference::Auto => route.line,
            Preference::Fixed(line) => line,
        };
        let pinned = line == Line::Direct && self.primary_only(route.realm, endpoint, now);
        let automatic = route.preference == Preference::Auto
            && !pinned
            && operation != Operation::StreamingBody;
        let read = operation == Operation::Read
            && !matches!(
                endpoint,
                Endpoint::SendVerification | Endpoint::SendPasswordReset
            );
        Request {
            realm: route.realm,
            endpoint,
            first: if pinned { Line::Primary } else { line },
            automatic,
            read,
            report_enabled: endpoint != Endpoint::Notice && automatic,
            hedge_at: now.saturating_add(ANSWER_WAIT_MS),
            first_pending: true,
            keep_first: false,
            second_started: false,
            second_answer: None,
            done: false,
            watch_body: false,
        }
    }
}

/// One host action per transition. Finish selects the retained response or
/// error from that line. Cancel any other pending attempt and drop its result.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Action {
    #[default]
    Wait,
    Send {
        line: Line,
        cancel_first: bool,
    },
    Finish(Line),
    CancelFirst,
    Cancel,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Decision {
    pub action: Action,
    pub report: Option<Report>,
}

pub struct Request {
    realm: Realm,
    endpoint: Endpoint,
    first: Line,
    automatic: bool,
    read: bool,
    report_enabled: bool,
    hedge_at: u64,
    first_pending: bool,
    keep_first: bool,
    second_started: bool,
    second_answer: Option<Answer>,
    done: bool,
    watch_body: bool,
}

impl Request {
    pub fn first_line(&self) -> Line {
        self.first
    }

    /// For auxiliary requests such as notice images whose failures say
    /// nothing about line health. Retry behavior remains unchanged.
    pub fn suppress_reports(&mut self) {
        self.report_enabled = false;
    }

    fn report(&self, issue: Issue) -> Option<Report> {
        self.report_enabled.then_some(Report {
            realm: self.realm,
            line: self.first,
            issue,
        })
    }

    pub fn hedge_deadline(&self) -> Option<u64> {
        (self.automatic && self.read && !self.done && !self.second_started && self.first_pending)
            .then_some(self.hedge_at)
    }

    pub fn poll(&mut self, now: u64) -> Decision {
        if self.hedge_deadline().is_some_and(|at| now >= at) {
            self.send_second(false)
        } else {
            Decision::default()
        }
    }

    fn send_second(&mut self, cancel_first: bool) -> Decision {
        self.second_started = true;
        Decision {
            action: Action::Send {
                line: self.first.other(),
                cancel_first,
            },
            report: None,
        }
    }

    /// A route change may interrupt a pending read, never a write or stream.
    pub fn route_changed(&mut self, route: Route) -> Decision {
        if self.done
            || !self.automatic
            || !self.read
            || !self.first_pending
            || route.realm != self.realm
            || route.line == self.first
        {
            return Decision::default();
        }
        self.first_pending = false;
        if self.second_answer.is_some() {
            self.finish(self.first.other())
        } else if self.second_started {
            Decision {
                action: Action::CancelFirst,
                report: None,
            }
        } else {
            self.send_second(true)
        }
    }

    /// Caller cancellation always ends the request without sending again.
    pub fn cancel(&mut self, deadline_before_headers: bool) -> Decision {
        if self.done {
            self.watch_body = false;
            return Decision::default();
        }
        self.done = true;
        let report = if deadline_before_headers && self.first_pending {
            self.report(Issue::NoAnswer)
        } else {
            None
        };
        Decision {
            action: Action::Cancel,
            report,
        }
    }

    /// Feed headers or a pre-header failure exactly once per attempt.
    pub fn observe(
        &mut self,
        paths: &mut PathMemory,
        line: Line,
        outcome: Outcome,
        now: u64,
    ) -> Decision {
        if self.done {
            return Decision::default();
        }
        let answer = outcome.classify(line, self.endpoint);
        if line != self.first {
            if !self.second_started || self.second_answer.is_some() {
                return Decision::default();
            }
            self.second_answer = Some(answer);
            if !self.first_pending {
                return self.finish_second(paths, now);
            }
            if answer == Answer::Service {
                let mut result = self.finish(line);
                result.report = self.report(Issue::NoAnswer);
                return result;
            }
            return Decision::default();
        }
        if !self.first_pending {
            return Decision::default();
        }
        self.first_pending = false;
        if !self.automatic || matches!(answer, Answer::Service | Answer::OtherError) {
            self.watch_body = self.automatic && answer == Answer::Service;
            return self.finish(line);
        }
        let report = match answer {
            Answer::Blocked => {
                paths.remember(self.realm, self.endpoint, now);
                None
            }
            Answer::Failed { issue, unsent } => {
                if !self.read && !unsent {
                    self.watch_body = matches!(outcome, Outcome::Response { .. });
                    let mut result = self.finish(line);
                    result.report = self.report(issue);
                    return result;
                }
                self.keep_first = true;
                self.report(issue)
            }
            _ => unreachable!("service answers and local errors have returned"),
        };
        let mut result = if self.second_answer.is_some() {
            self.finish_second(paths, now)
        } else if !self.second_started {
            self.send_second(false)
        } else {
            Decision::default()
        };
        result.report = report;
        result
    }

    fn finish_second(&mut self, paths: &mut PathMemory, now: u64) -> Decision {
        if self.keep_first && self.second_answer == Some(Answer::Blocked) {
            paths.remember(self.realm, self.endpoint, now);
            return self.finish(self.first);
        }
        self.finish(self.first.other())
    }

    fn finish(&mut self, line: Line) -> Decision {
        self.done = true;
        Decision {
            action: Action::Finish(line),
            report: None,
        }
    }

    /// Once handed over, the body can only produce a health observation.
    /// Call cancel instead when the user stopped reading or a body timed out.
    pub fn body_interrupted(&mut self) -> Option<Report> {
        if std::mem::take(&mut self.watch_body) {
            self.report(Issue::Body)
        } else {
            None
        }
    }
}
