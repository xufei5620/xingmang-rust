use crate::{
    Alias, Failure, Package, Realm, RecoveryError, Ticket, is_email, normalize_email,
    suggest_email_correction, validate_recovery_code,
};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum MailPurpose {
    Registration,
    Recovery,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum MailAction {
    Send(Ticket),
    CoolingDown(u64),
    CheckSpelling,
}

/// Keep the address and all submitted text in the host form. The successful
/// delivery ticket ties the next step to that specific form submission.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RecoveryStep {
    Email,
    Code(Ticket),
    Resetting { delivery: Ticket, request: Ticket },
    NewPassword,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum ResetError {
    Failure(Failure),
    Input(RecoveryError),
}

/// Shared across registration and its send-code button, never across accounts.
/// The caller can display suggest_email_correction(email) when prompted.
#[derive(Default)]
pub struct SpellingCheck {
    warned: Option<Alias>,
}

impl SpellingCheck {
    pub fn needs_confirmation(&mut self, email: &str, alias: Alias) -> bool {
        if suggest_email_correction(email).is_none() || self.warned == Some(alias) {
            return false;
        }
        self.warned = Some(alias);
        true
    }
}

#[derive(Default)]
struct Delivery {
    pending: Option<Ticket>,
    deadline_ms: Option<u64>,
}

/// Independent absolute deadlines survive hiding and reopening the window.
/// Callers should pass elapsed milliseconds from the same monotonic clock.
pub struct MailFlow {
    package: Package,
    registration: Delivery,
    recovery: Delivery,
    step: RecoveryStep,
}

impl MailFlow {
    pub fn new(package: Package) -> Self {
        Self {
            package,
            registration: Delivery::default(),
            recovery: Delivery::default(),
            step: RecoveryStep::Email,
        }
    }

    fn delivery(&self, purpose: MailPurpose) -> &Delivery {
        match purpose {
            MailPurpose::Registration => &self.registration,
            MailPurpose::Recovery => &self.recovery,
        }
    }

    fn delivery_mut(&mut self, purpose: MailPurpose) -> &mut Delivery {
        match purpose {
            MailPurpose::Registration => &mut self.registration,
            MailPurpose::Recovery => &mut self.recovery,
        }
    }

    pub fn sent(&self, purpose: MailPurpose) -> bool {
        self.delivery(purpose).deadline_ms.is_some()
    }

    pub fn remaining(&self, purpose: MailPurpose, now_ms: u64) -> u64 {
        self.delivery(purpose)
            .deadline_ms
            .unwrap_or(0)
            .saturating_sub(now_ms)
            .div_ceil(1000)
    }

    pub fn begin_registration(
        &mut self,
        email: &str,
        alias: Alias,
        spelling: &mut SpellingCheck,
        now_ms: u64,
    ) -> Result<MailAction, Failure> {
        self.package.require(Realm::Xingmang)?;
        let email = normalize_email(email);
        if !is_email(&email) {
            return Err(Failure::InvalidEmail);
        }
        let purpose = MailPurpose::Registration;
        if self.remaining(purpose, now_ms) == 0
            && self.delivery(purpose).pending.is_none()
            && spelling.needs_confirmation(&email, alias)
        {
            return Ok(MailAction::CheckSpelling);
        }
        self.start(purpose, now_ms)
    }

    pub fn begin_recovery(
        &mut self,
        realm: Realm,
        email: &str,
        now_ms: u64,
    ) -> Result<MailAction, Failure> {
        self.package.require(realm)?;
        if realm == Realm::Legacy {
            return Err(Failure::WebsiteRequired);
        }
        if !matches!(self.step, RecoveryStep::Email | RecoveryStep::Code(_)) {
            return Err(Failure::Busy);
        }
        if !is_email(&normalize_email(email)) {
            return Err(Failure::InvalidRecoveryEmail);
        }
        self.start(MailPurpose::Recovery, now_ms)
    }

    fn start(&mut self, purpose: MailPurpose, now_ms: u64) -> Result<MailAction, Failure> {
        if self.delivery(purpose).pending.is_some() {
            return Err(Failure::Busy);
        }
        let remaining = self.remaining(purpose, now_ms);
        if remaining > 0 {
            return Ok(MailAction::CoolingDown(remaining));
        }
        let ticket = Ticket::next();
        self.delivery_mut(purpose).pending = Some(ticket);
        Ok(MailAction::Send(ticket))
    }

    pub fn reply(
        &mut self,
        purpose: MailPurpose,
        ticket: Ticket,
        result: Result<(), Failure>,
        now_ms: u64,
    ) -> Result<(), Failure> {
        let delivery = self.delivery_mut(purpose);
        if delivery.pending != Some(ticket) {
            return Err(Failure::Stale);
        }
        delivery.pending = None;
        result?;
        delivery.deadline_ms = Some(now_ms.saturating_add(60_000));
        if purpose == MailPurpose::Recovery {
            self.step = RecoveryStep::Code(ticket);
        }
        Ok(())
    }

    pub fn recovery_step(&self) -> RecoveryStep {
        self.step
    }

    pub fn begin_reset(
        &mut self,
        delivery: Ticket,
        text: &str,
        trusted_origin: &str,
    ) -> Result<Ticket, ResetError> {
        self.package
            .require(Realm::Xingmang)
            .map_err(ResetError::Failure)?;
        if self.step != RecoveryStep::Code(delivery) {
            return Err(ResetError::Failure(Failure::Stale));
        }
        if self.recovery.pending.is_some() {
            return Err(ResetError::Failure(Failure::Busy));
        }
        validate_recovery_code(text, trusted_origin).map_err(ResetError::Input)?;
        let request = Ticket::next();
        self.step = RecoveryStep::Resetting { delivery, request };
        Ok(request)
    }

    /// A successful reply only advances the form. It cannot authenticate a
    /// user, mark a password changed, or update remembered credentials.
    pub fn reset_reply(
        &mut self,
        ticket: Ticket,
        result: Result<(), Failure>,
    ) -> Result<(), Failure> {
        let RecoveryStep::Resetting { delivery, request } = self.step else {
            return Err(Failure::Stale);
        };
        if request != ticket {
            return Err(Failure::Stale);
        }
        self.step = if result.is_ok() {
            RecoveryStep::NewPassword
        } else {
            RecoveryStep::Code(delivery)
        };
        result
    }

    /// Invalidate outstanding callbacks without defeating a successful send's cooldown.
    pub fn restart_recovery(&mut self) {
        self.cancel(MailPurpose::Recovery);
        self.step = RecoveryStep::Email;
    }

    pub fn cancel(&mut self, purpose: MailPurpose) {
        self.delivery_mut(purpose).pending = None;
    }
}
