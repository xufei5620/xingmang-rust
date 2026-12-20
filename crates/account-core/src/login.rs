use crate::{
    AccountId, Alias, Failure, Package, Realm, Ticket, is_email, normalize_login_account,
    normalize_login_identifier,
};
use std::collections::VecDeque;

const MAX_ACCOUNTS: usize = 16;
const MAX_HINTS: usize = 64;
const FACTOR_LIFETIME_MS: u64 = 300_000;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Storage {
    Protected,
    SessionOnly,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Remember {
    Save,
    Clear,
    LeaveUnchanged,
}

/// All secrets remain with the caller. Alias handles must be scoped to the
/// same interner for the whole lifetime of the imported history.
pub struct LoginInput<'a> {
    pub identifier: &'a str,
    pub selected: Option<Realm>,
    pub has_password: bool,
    pub agreed: bool,
    pub remember: bool,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum LoginReply {
    Accepted(AccountId),
    SecondFactor,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[must_use]
pub enum LoginAction {
    AskConsent(Ticket),
    Cancelled,
    SubmitLogin(Ticket, Realm),
    AskFactor(Ticket),
    SubmitFactor(Ticket),
    CheckSession(Ticket, AccountId),
    Authenticated {
        account: AccountId,
        remember: Remember,
    },
}

#[derive(Clone, Copy)]
struct Attempt {
    realm: Realm,
    alias: Alias,
    remember: Remember,
    created: bool,
}

#[derive(Clone, Copy)]
struct Challenge {
    attempt: Attempt,
    expires_ms: u64,
}

#[derive(Clone, Copy)]
enum Pending {
    Idle,
    Consent(Ticket, Attempt),
    Password(Ticket, Attempt),
    Factor(Ticket, Challenge),
    VerifyingFactor(Ticket, Challenge),
    Session(Ticket, AccountId, Option<Attempt>),
}

/// In-memory metadata only. A "saved" id describes a record supplied or
/// confirmed by the host, never a credential or proof of authentication.
pub struct LoginFlow {
    package: Package,
    storage: Storage,
    active: Option<AccountId>,
    saved: Vec<AccountId>,
    hints: VecDeque<(Alias, AccountId)>,
    pending: Pending,
}

impl LoginFlow {
    pub fn new(package: Package, storage: Storage) -> Self {
        Self {
            package,
            storage,
            active: None,
            saved: Vec::new(),
            hints: VecDeque::new(),
            pending: Pending::Idle,
        }
    }

    pub fn active(&self) -> Option<AccountId> {
        self.active
    }

    pub fn remember_available(&self) -> bool {
        self.storage == Storage::Protected
    }

    /// Import metadata without activating, modifying or discarding a
    /// different package's records.
    pub fn add_saved(&mut self, account: AccountId) -> Result<(), Failure> {
        if !self.saved.contains(&account) {
            if self.saved.len() >= MAX_ACCOUNTS {
                return Err(Failure::AccountsFull);
            }
            self.saved.push(account);
        }
        Ok(())
    }

    pub fn visible_accounts(&self) -> impl Iterator<Item = AccountId> + '_ {
        self.saved
            .iter()
            .copied()
            .filter(|a| self.package.accepts(a.realm()))
    }

    /// Use only when loading a prior successful binding.
    pub fn load_binding(&mut self, alias: Alias, owner: AccountId) {
        self.hints.retain(|(key, _)| *key != alias);
        self.hints.push_front((alias, owner));
        self.hints.truncate(MAX_HINTS);
    }

    pub fn hint_owner(&self, alias: Alias) -> Option<AccountId> {
        self.hints
            .iter()
            .find(|(key, _)| *key == alias)
            .map(|(_, owner)| *owner)
    }

    pub fn latest_hint(&self) -> Option<(Alias, AccountId)> {
        self.hints.front().copied()
    }

    /// Start restore/switch only for a known record of this package. The
    /// host must still independently check the current authenticated session.
    pub fn begin_saved(&mut self, target: AccountId) -> Result<LoginAction, Failure> {
        self.package.require(target.realm())?;
        if !matches!(self.pending, Pending::Idle) {
            return Err(Failure::Busy);
        }
        if !self.saved.contains(&target) {
            return Err(Failure::UnknownAccount);
        }
        Ok(self.check_session(target, None))
    }

    pub fn begin(
        &mut self,
        input: LoginInput<'_>,
        intern: impl FnOnce(&str) -> Alias,
    ) -> Result<LoginAction, Failure> {
        if !matches!(self.pending, Pending::Idle | Pending::Factor(..)) {
            return Err(Failure::Busy);
        }
        let identifier = normalize_login_account(input.identifier);
        if identifier.is_empty() || !input.has_password {
            return Err(Failure::MissingLogin);
        }
        let alias = intern(&normalize_login_identifier(&identifier)?);
        // Explicit selection wins. A stored preference for the wrong package
        // is a refusal, not an invitation to try another service.
        let realm = input
            .selected
            .or_else(|| self.hint_owner(alias).map(AccountId::realm))
            .unwrap_or_else(|| self.package.home());
        self.package.require(realm)?;
        if realm == Realm::Legacy && !is_email(&identifier) {
            return Err(Failure::EmailOnly);
        }
        let remember = match (self.storage, input.remember) {
            (Storage::SessionOnly, _) => Remember::LeaveUnchanged,
            (_, true) => Remember::Save,
            (_, false) => Remember::Clear,
        };
        let attempt = Attempt {
            realm,
            alias,
            remember,
            created: false,
        };
        if input.agreed {
            return Ok(self.submit(attempt));
        }
        let ticket = Ticket::next();
        self.pending = Pending::Consent(ticket, attempt);
        Ok(LoginAction::AskConsent(ticket))
    }

    pub fn consent(&mut self, ticket: Ticket, agreed: bool) -> Result<LoginAction, Failure> {
        let Pending::Consent(current, attempt) = self.pending else {
            return Err(Failure::Stale);
        };
        if ticket != current {
            return Err(Failure::Stale);
        }
        if agreed {
            return Ok(self.submit(attempt));
        }
        self.cancel();
        Ok(LoginAction::Cancelled)
    }

    pub fn begin_created(
        &mut self,
        created: crate::CreatedAccount,
    ) -> Result<LoginAction, Failure> {
        self.package.require(Realm::Xingmang)?;
        if !matches!(self.pending, Pending::Idle) {
            return Err(Failure::Busy);
        }
        Ok(self.submit(Attempt {
            realm: Realm::Xingmang,
            alias: created.0,
            remember: Remember::LeaveUnchanged,
            created: true,
        }))
    }

    fn submit(&mut self, attempt: Attempt) -> LoginAction {
        let ticket = Ticket::next();
        self.pending = Pending::Password(ticket, attempt);
        LoginAction::SubmitLogin(ticket, attempt.realm)
    }

    pub fn login_reply(
        &mut self,
        ticket: Ticket,
        reply: Result<LoginReply, Failure>,
        now_ms: u64,
    ) -> Result<LoginAction, Failure> {
        let Pending::Password(current, attempt) = self.pending else {
            return Err(Failure::Stale);
        };
        if current != ticket {
            return Err(Failure::Stale);
        }
        self.cancel();
        if attempt.created && !matches!(reply, Ok(LoginReply::Accepted(_))) {
            return Err(Failure::AutoLoginFailed);
        }
        match reply? {
            LoginReply::Accepted(account) => self.accept(attempt, account),
            LoginReply::SecondFactor if attempt.realm == Realm::Legacy => {
                Err(Failure::WebsiteRequired)
            }
            LoginReply::SecondFactor => {
                let challenge = Challenge {
                    attempt,
                    expires_ms: now_ms.saturating_add(FACTOR_LIFETIME_MS),
                };
                Ok(self.ask_factor(challenge))
            }
        }
    }

    fn ask_factor(&mut self, challenge: Challenge) -> LoginAction {
        let ticket = Ticket::next();
        self.pending = Pending::Factor(ticket, challenge);
        LoginAction::AskFactor(ticket)
    }

    /// The code is validated separately. No code, password or challenge
    /// token ever becomes a field of this state machine.
    pub fn submit_factor(
        &mut self,
        ticket: Ticket,
        _validated: &crate::FactorCode<'_>,
        now_ms: u64,
    ) -> Result<LoginAction, Failure> {
        let Pending::Factor(current, challenge) = self.pending else {
            return Err(Failure::Stale);
        };
        if current != ticket {
            return Err(Failure::Stale);
        }
        if now_ms >= challenge.expires_ms {
            self.cancel();
            return Err(Failure::FactorExpired);
        }
        let request = Ticket::next();
        self.pending = Pending::VerifyingFactor(request, challenge);
        Ok(LoginAction::SubmitFactor(request))
    }

    pub fn factor_reply(
        &mut self,
        ticket: Ticket,
        reply: Result<AccountId, Failure>,
        now_ms: u64,
    ) -> Result<LoginAction, Failure> {
        let Pending::VerifyingFactor(current, challenge) = self.pending else {
            return Err(Failure::Stale);
        };
        if current != ticket {
            return Err(Failure::Stale);
        }
        self.cancel();
        if now_ms >= challenge.expires_ms {
            return Err(Failure::FactorExpired);
        }
        match reply {
            Ok(account) => self.accept(challenge.attempt, account),
            Err(error) => {
                if matches!(
                    error,
                    Failure::IncorrectFactor
                        | Failure::RateLimited
                        | Failure::Offline
                        | Failure::Timeout
                        | Failure::Network
                        | Failure::Dns
                ) {
                    let _ = self.ask_factor(challenge);
                }
                Err(error)
            }
        }
    }

    /// A failed retryable second step rotates its ticket, never its deadline.
    pub fn factor_prompt(&self) -> Option<Ticket> {
        match self.pending {
            Pending::Factor(ticket, _) => Some(ticket),
            _ => None,
        }
    }

    fn accept(&mut self, attempt: Attempt, account: AccountId) -> Result<LoginAction, Failure> {
        if attempt.realm != account.realm() {
            return Err(Failure::SessionLost);
        }
        Ok(self.check_session(account, Some(attempt)))
    }

    fn check_session(&mut self, account: AccountId, attempt: Option<Attempt>) -> LoginAction {
        let ticket = Ticket::next();
        self.pending = Pending::Session(ticket, account, attempt);
        LoginAction::CheckSession(ticket, account)
    }

    /// Pass None for a failed session read, signed-out snapshot or missing
    /// identity. Apply the remember choice only on the returned success action.
    pub fn session_reply(
        &mut self,
        ticket: Ticket,
        live: Option<AccountId>,
    ) -> Result<LoginAction, Failure> {
        let Pending::Session(current, expected, attempt) = self.pending else {
            return Err(Failure::Stale);
        };
        if current != ticket {
            return Err(Failure::Stale);
        }
        self.cancel();
        if live != Some(expected) {
            // A candidate restore can fail while the current account stays
            // active. An explicit login followed by a contradictory session
            // must not leave a stale account visible as authenticated.
            if attempt.is_some() && self.active != live {
                self.active = None;
            }
            return Err(Failure::SessionLost);
        }
        self.add_saved(expected)?;
        if let Some(attempt) = attempt {
            self.load_binding(attempt.alias, expected);
        }
        self.active = Some(expected);
        Ok(LoginAction::Authenticated {
            account: expected,
            remember: attempt.map_or(Remember::LeaveUnchanged, |a| a.remember),
        })
    }

    pub fn cancel(&mut self) {
        self.pending = Pending::Idle;
    }

    pub fn sign_out(&mut self) {
        self.cancel();
        self.active = None;
    }
}
