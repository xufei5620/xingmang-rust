use crate::history::Record;
use crate::{
    Change, ChangeReason, Conclusions, Health, Issue, Line, MINUTE, PROBE_TIMEOUT_MS, Preference,
    REALMS, Realm, Report, Route, Save, slot,
};

const RECHECK_MS: u64 = 5 * MINUTE;
const RETRY_MS: u64 = 15_000;
const MIN_SWITCH_GAP_MS: u64 = 5 * MINUTE;
const FIRST_WAIT_MS: u64 = 1_500;
const NETWORK_SETTLE_MS: u64 = 8_000;
const CONFIRM_MS: u64 = 4_000;
const RECOVERY_INTERVAL_MS: u64 = 2 * MINUTE;
const RECOVERY_STREAK: u8 = 6;
const FAILURE_THRESHOLD: u8 = 3;
const REPORT_GAP_MS: u64 = 30_000;
const REQUEST_WINDOW_MS: u64 = 5 * MINUTE;
const REQUEST_THRESHOLD: usize = 3;
const PAYLOAD_HOLD_MS: u64 = 24 * 60 * MINUTE;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Recheck {
    Manual,
    Resume,
    Network,
}

impl Recheck {
    fn name(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Resume => "resume",
            Self::Network => "network",
        }
    }
}

/// Return this ticket unchanged, even when the active route has moved.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Probe {
    realm: Realm,
    line: Line,
    round: u64,
    expires: u64,
}

impl Probe {
    pub fn realm(self) -> Realm {
        self.realm
    }

    pub fn line(self) -> Line {
        self.line
    }

    pub fn expires_at(self) -> u64 {
        self.expires
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hold {
    Inactive,
    Fixed,
    AlreadyDirect,
    Pending,
    Check(Probe),
}

#[derive(Clone, Copy, Debug)]
enum Step {
    First,
    Both(&'static str),
    Confirm(&'static str),
    Preferred(&'static str, u8),
    Backup(&'static str),
    Recovery,
}

impl Step {
    fn paired(self) -> bool {
        matches!(self, Self::First | Self::Both(_))
    }
}

struct Round {
    step: Step,
    first: Probe,
    current: Option<Health>,
    other: Option<Health>,
    prefer_until: u64,
}

impl Round {
    fn alternate(&self) -> Probe {
        Probe {
            line: self.first.line.other(),
            ..self.first
        }
    }

    fn deadline(&self) -> u64 {
        if matches!(self.step, Step::First) && self.other == Some(Health::Up) {
            self.prefer_until
        } else {
            self.first.expires
        }
    }

    fn ready(&self, now: u64) -> bool {
        now >= self.deadline()
            || (matches!(self.step, Step::First) && self.current == Some(Health::Up))
            || (self.current.is_some() && (!self.step.paired() || self.other.is_some()))
    }

    fn record(&mut self, probe: Probe, health: Health) -> bool {
        let target = if probe == self.first {
            &mut self.current
        } else if self.step.paired() && probe == self.alternate() {
            &mut self.other
        } else {
            return false;
        };
        if target.is_some() {
            return false;
        }
        *target = Some(health);
        true
    }
}

struct Site {
    route: Route,
    stored: Record,
    dirty: bool,
    watching: bool,
    plan: Option<(u64, Step)>,
    running: Option<Round>,
    pending_manual: bool,
    pending_hold: Option<Probe>,
    serial: u64,
    switched_at: Option<u64>,
    checked_at: Option<u64>,
    interruptions: Vec<u64>,
    recovered: u8,
    recovery_due: Option<u64>,
}

impl Site {
    fn new(realm: Realm, preference: Preference, stored: Record) -> Self {
        let (line, settled) = match preference {
            Preference::Fixed(line) => (line, true),
            Preference::Auto => (
                stored.line.unwrap_or(Line::preferred(realm)),
                stored.line.is_some() || realm == Realm::Xingmang,
            ),
        };
        Self {
            route: Route {
                realm,
                preference,
                line,
                settled,
            },
            stored,
            dirty: false,
            watching: false,
            plan: None,
            running: None,
            pending_manual: false,
            pending_hold: None,
            serial: 0,
            switched_at: None,
            checked_at: None,
            interruptions: Vec::new(),
            recovered: 0,
            recovery_due: None,
        }
    }

    fn preferred(&self) -> Line {
        Line::preferred(self.route.realm)
    }

    fn first_launch(&self) -> bool {
        self.route.realm == Realm::Xingmang && self.stored.line.is_none()
    }

    fn schedule(&mut self, at: u64, step: Step) {
        self.plan = Some((at, step));
    }

    fn start(&mut self, now: u64) {
        if self.watching || self.route.preference != Preference::Auto {
            return;
        }
        self.watching = true;
        let step = if self.stored.line.is_some() {
            Step::Both("startup")
        } else {
            Step::Preferred("startup", 0)
        };
        self.schedule(now, step);
    }

    fn recheck(&mut self, reason: Recheck, now: u64) {
        if !self.watching {
            return;
        }
        if reason == Recheck::Manual {
            if self.running.is_some() || matches!(self.plan, Some((_, Step::Confirm(_)))) {
                self.pending_manual = true;
                return;
            }
            self.schedule(now, Step::Both(reason.name()));
        } else {
            // Results from the previous network cannot confirm the new one.
            self.running = None;
            self.pending_hold = None;
            self.recovered = 0;
            self.recovery_due = None;
            self.schedule(
                now.saturating_add(NETWORK_SETTLE_MS),
                Step::Both(reason.name()),
            );
        }
        self.pending_manual = false;
    }

    fn report(&mut self, report: Report, now: u64) {
        if !self.watching || self.route.line != report.line {
            return;
        }
        let preferred = self.route.line == self.preferred();
        if preferred
            && self.route.settled
            && !self.first_launch()
            && matches!(report.issue, Issue::NoAnswer | Issue::Body)
        {
            self.interruptions
                .retain(|&at| at <= now && now - at < REQUEST_WINDOW_MS);
            self.interruptions.push(now);
            if self.interruptions.len() > REQUEST_THRESHOLD {
                self.interruptions.remove(0);
            }
            if self.interruptions.len() == REQUEST_THRESHOLD
                && self.running.is_none()
                && !matches!(self.plan, Some((_, Step::Both(_) | Step::Confirm(_))))
            {
                self.interruptions.clear();
                self.checked_at = Some(now);
                self.schedule(now, Step::Backup("request-failures"));
                return;
            }
        }
        if self.running.is_some()
            || matches!(
                self.plan,
                Some((
                    _,
                    Step::Both(_) | Step::Confirm(_) | Step::Backup(_) | Step::Preferred(_, 1..)
                ))
            )
            || self
                .checked_at
                .is_some_and(|at| at <= now && now - at < REPORT_GAP_MS)
        {
            return;
        }
        self.checked_at = Some(now);
        let trigger = report.issue.name();
        self.schedule(
            now,
            if preferred {
                Step::Preferred(trigger, 0)
            } else {
                Step::Both(trigger)
            },
        );
    }

    fn ticket(&mut self, line: Line, now: u64) -> Probe {
        self.serial += 1;
        Probe {
            realm: self.route.realm,
            line,
            round: self.serial,
            expires: now.saturating_add(PROBE_TIMEOUT_MS),
        }
    }

    fn hold(&mut self, now: u64) -> Hold {
        if self.route.preference != Preference::Auto {
            return Hold::Fixed;
        }
        if !self.watching {
            return Hold::Inactive;
        }
        if self.route.line == Line::Direct && self.route.settled {
            self.stored.hold_start = Some(now);
            self.dirty = true;
            if self.preferred() != Line::Direct {
                self.recovered = 0;
                self.recovery_due = None;
                if matches!(self.plan, Some((_, Step::Recovery))) {
                    self.watch(now, false);
                }
            }
            return Hold::AlreadyDirect;
        }
        if self.pending_hold.is_some_and(|p| p.expires > now) {
            return Hold::Pending;
        }
        let ticket = self.ticket(Line::Direct, now);
        self.pending_hold = Some(ticket);
        Hold::Check(ticket)
    }

    fn next_deadline(&self) -> Option<u64> {
        let next = self
            .running
            .as_ref()
            .map(Round::deadline)
            .or_else(|| self.plan.map(|p| p.0));
        next.into_iter()
            .chain(self.pending_hold.map(|p| p.expires))
            .min()
    }

    fn poll(&mut self, now: u64, out: &mut Vec<Probe>) {
        if self.pending_hold.is_some_and(|p| p.expires <= now) {
            self.pending_hold = None;
        }
        self.advance(now);
        let Some((at, step)) = self.plan else { return };
        if now < at || self.running.is_some() {
            return;
        }
        self.plan = None;
        // Keep the reason for the wait until dispatch. A request failure can
        // bring a scheduled retry forward, but must not bypass network settling.
        let step = if self.first_launch() {
            Step::First
        } else {
            step
        };
        let line = match step {
            Step::Backup(_) => self.preferred().other(),
            Step::Preferred(..) | Step::Recovery => self.preferred(),
            _ => self.route.line,
        };
        let round = Round {
            step,
            first: self.ticket(line, now),
            current: None,
            other: None,
            prefer_until: now.saturating_add(FIRST_WAIT_MS),
        };
        out.push(round.first);
        if step.paired() {
            out.push(round.alternate());
        }
        self.running = Some(round);
    }

    fn observe(&mut self, probe: Probe, health: Health, now: u64) -> bool {
        if self.pending_hold == Some(probe) {
            self.pending_hold = None;
            if now >= probe.expires {
                return false;
            }
            if health == Health::Up {
                self.stored.hold_start = Some(now);
                self.running = None;
                self.settle(
                    Line::Direct,
                    ChangeReason::PayloadTooLarge,
                    Some("payload"),
                    now,
                );
                self.run_pending_manual(now);
            }
            return true;
        }
        // Advance first so that a late response cannot beat a missed timer.
        self.advance(now);
        let Some(round) = self.running.as_mut() else {
            return false;
        };
        if !round.record(probe, health) {
            return false;
        }
        self.advance(now);
        true
    }

    fn advance(&mut self, now: u64) {
        if !self.running.as_ref().is_some_and(|r| r.ready(now)) {
            return;
        }
        let round = self.running.take().expect("ready round");
        let current = round.current.unwrap_or(Health::Down);
        let up = current == Health::Up;
        let other_up = round.other == Some(Health::Up);
        match round.step {
            Step::First if up => self.settle(Line::Direct, ChangeReason::Startup, None, now),
            Step::First if other_up => self.settle(
                Line::Primary,
                ChangeReason::HealthFailed,
                Some("first-launch"),
                now,
            ),
            Step::First => self.watch(now, false),
            Step::Both(trigger) if !up && other_up => {
                self.schedule(now.saturating_add(CONFIRM_MS), Step::Confirm(trigger));
            }
            Step::Both(trigger) => self.finish_both(trigger, current, other_up, now),
            Step::Confirm(trigger) => self.finish_both(trigger, current, true, now),
            Step::Preferred(_, _) if up && !self.route.settled => {
                self.settle(self.preferred(), ChangeReason::Startup, None, now);
            }
            Step::Preferred(_, _) if up => self.watch(now, false),
            Step::Preferred(trigger, failures) if failures + 1 < FAILURE_THRESHOLD => {
                self.schedule(
                    now.saturating_add(RETRY_MS),
                    Step::Preferred(trigger, failures + 1),
                );
            }
            Step::Preferred(trigger, _) => self.schedule(now, Step::Backup(trigger)),
            Step::Backup(trigger) if up => {
                if let Some(at) = self.switch_after(now) {
                    self.schedule(at, Step::Preferred(trigger, 0));
                } else {
                    self.settle(
                        self.preferred().other(),
                        ChangeReason::HealthFailed,
                        Some(trigger),
                        now,
                    );
                }
            }
            Step::Backup(_) => self.watch(now, false),
            Step::Recovery => {
                self.recovered = if up { self.recovered + 1 } else { 0 };
                if self.recovered >= RECOVERY_STREAK && self.hold_remaining(now) == 0 {
                    self.settle(self.preferred(), ChangeReason::Recovered, None, now);
                } else {
                    self.watch(now, false);
                }
            }
        }
        self.run_pending_manual(now);
    }

    fn run_pending_manual(&mut self, now: u64) {
        if self.pending_manual && !matches!(self.plan, Some((_, Step::Confirm(_)))) {
            self.pending_manual = false;
            self.schedule(now, Step::Both("manual"));
        }
    }

    fn finish_both(&mut self, trigger: &'static str, current: Health, other_up: bool, now: u64) {
        if self.route.line != self.preferred() {
            if !other_up {
                self.recovered = 0;
            } else if trigger == "startup" {
                self.recovered += 1;
            }
        }
        if current == Health::Up && !self.route.settled {
            self.settle(self.route.line, ChangeReason::Startup, None, now);
        } else if current == Health::Down && other_up {
            if let Some(at) = self.switch_after(now) {
                self.schedule(at, Step::Both(trigger));
            } else {
                self.settle(
                    self.route.line.other(),
                    ChangeReason::LineDown,
                    Some(trigger),
                    now,
                );
            }
        } else {
            self.watch(now, true);
        }
    }

    fn switch_after(&mut self, now: u64) -> Option<u64> {
        let at = self.switched_at.as_mut()?;
        *at = (*at).min(now);
        let deadline = at.saturating_add(MIN_SWITCH_GAP_MS);
        (deadline > now).then_some(deadline)
    }

    fn hold_remaining(&mut self, now: u64) -> u64 {
        if self.route.line == Line::Direct
            && let Some(at) = &mut self.stored.hold_start
        {
            *at = (*at).min(now);
            return at.saturating_add(PAYLOAD_HOLD_MS).saturating_sub(now);
        }
        0
    }

    fn watch(&mut self, now: u64, keep_recovery: bool) {
        if self.route.line == self.preferred() {
            self.schedule(
                now.saturating_add(RECHECK_MS),
                Step::Preferred("scheduled", 0),
            );
        } else {
            let hold = self.hold_remaining(now);
            if hold > 0 {
                self.recovered = 0;
            }
            let mut at = now.saturating_add(RECOVERY_INTERVAL_MS.max(hold));
            // Extra manual/request checks cannot starve scheduled recovery checks.
            if keep_recovery
                && let Some(previous) = self.recovery_due
                && previous > now
            {
                at = previous.max(now.saturating_add(hold));
            }
            self.recovery_due = Some(at);
            self.schedule(at, Step::Recovery);
        }
    }

    fn settle(&mut self, line: Line, reason: ChangeReason, trigger: Option<&str>, now: u64) {
        if self.route.line != line || !self.route.settled {
            self.switched_at = Some(now);
            self.stored.change = Some(Change {
                from: self.route.line,
                to: line,
                reason,
                trigger: trigger.map(str::to_owned),
                at: now,
            });
        }
        self.route.line = line;
        self.route.settled = true;
        self.stored.line = Some(line);
        if line != Line::Direct {
            self.stored.hold_start = None;
        }
        self.dirty = true;
        self.recovered = 0;
        self.recovery_due = None;
        self.interruptions.clear();
        self.watch(now, false);
    }
}

/// One controller per running application. Preferences only change on restart.
/// Call poll after each event and schedule the next call for next_deadline().
pub struct Routes {
    sites: [Site; 2],
    save_revision: u64,
    writing: bool,
}

impl Default for Routes {
    fn default() -> Self {
        Self::new(Preference::Auto, Preference::Auto, Conclusions::default())
    }
}

impl Routes {
    pub fn new(xingmang: Preference, legacy: Preference, stored: Conclusions) -> Self {
        let [xm, old] = stored.0;
        Self {
            sites: [
                Site::new(Realm::Xingmang, xingmang, xm),
                Site::new(Realm::Legacy, legacy, old),
            ],
            save_revision: 0,
            writing: false,
        }
    }

    pub fn route(&self, realm: Realm) -> Route {
        self.sites[slot(realm)].route
    }

    pub fn last_change(&self, realm: Realm) -> Option<&Change> {
        let site = &self.sites[slot(realm)];
        if site.route.preference == Preference::Auto {
            site.stored.change.as_ref()
        } else {
            None
        }
    }

    pub fn watch(&mut self, realm: Realm, now: u64) {
        self.sites[slot(realm)].start(now);
    }

    pub fn recheck(&mut self, reason: Recheck, now: u64) {
        for site in &mut self.sites {
            site.recheck(reason, now);
        }
    }

    pub fn next_deadline(&self) -> Option<u64> {
        self.sites.iter().filter_map(Site::next_deadline).min()
    }

    pub fn poll(&mut self, now: u64) -> Vec<Probe> {
        let mut result = Vec::new();
        for site in &mut self.sites {
            site.poll(now, &mut result);
        }
        result
    }

    /// Returns false for duplicate, superseded or expired observations.
    pub fn observe(&mut self, probe: Probe, health: Health, now: u64) -> bool {
        self.sites[slot(probe.realm)].observe(probe, health, now)
    }

    pub fn report(&mut self, report: Report, now: u64) {
        self.sites[slot(report.realm)].report(report, now);
    }

    /// For a confirmed payload limit on line one. Run any returned check
    /// separately and return its result through observe.
    pub fn hold_direct(&mut self, realm: Realm, now: u64) -> Hold {
        self.sites[slot(realm)].hold(now)
    }

    /// At most one outstanding write. New changes accumulate in memory until
    /// the earlier write completes, then the newest combined snapshot is due.
    pub fn take_save(&mut self) -> Option<Save> {
        if self.writing || !self.sites.iter().any(|site| site.dirty) {
            return None;
        }
        self.writing = true;
        self.save_revision += 1;
        for site in &mut self.sites {
            site.dirty = false;
        }
        Some(Save {
            revision: self.save_revision,
            snapshot: Conclusions(REALMS.map(|realm| self.sites[slot(realm)].stored.clone())),
        })
    }

    /// Failure never rolls back a live route. The host controls retry backoff.
    pub fn finish_save(&mut self, save: Save, succeeded: bool) {
        if self.writing && save.revision == self.save_revision {
            self.writing = false;
            if !succeeded {
                for site in &mut self.sites {
                    site.dirty = true;
                }
            }
        }
    }
}
