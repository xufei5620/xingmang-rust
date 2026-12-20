use crate::{
    Alias, Failure, Package, Realm, SpellingCheck, Ticket, codes::invitation_parameter,
    input::spacing, is_email, normalize_email, username_from_email,
};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct RegistrationPolicy {
    pub registration: bool,
    pub password_registration: bool,
    pub browser_check: bool,
    pub email_verification: bool,
}

impl RegistrationPolicy {
    pub fn check(self) -> Result<(), Failure> {
        if !self.registration || !self.password_registration {
            Err(Failure::RegistrationClosed)
        } else if self.browser_check {
            Err(Failure::RegistrationOnWebsite)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RegistrationStatus {
    Unknown,
    Reading(Ticket),
    RetryAt(u64),
    Offline,
    Failed(Failure),
    Ready(RegistrationPolicy),
}

/// No password or verification code is accepted here. Password length is in
/// UTF-16 units to match the original form. Username length counts scalars.
pub struct RegistrationInput<'a> {
    pub email: &'a str,
    pub username: &'a str,
    pub password_utf16_len: usize,
    pub code_present: bool,
    pub code_sent: bool,
    pub invite: &'a str,
    pub agreed: bool,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum FieldError {
    Email,
    UsernameRequired,
    UsernameTooLong,
    PasswordTooShort,
    PasswordTooLong,
    RequestCode,
    EnterCode,
    InviteMissing,
    InviteTooLong,
    NewPasswordTooShort,
    NewPasswordTooLong,
    ConfirmRequired,
    ConfirmMismatch,
}

impl FieldError {
    pub fn message(self) -> &'static str {
        use FieldError::*;
        match self {
            Email => "请填写正确的邮箱",
            UsernameRequired => "请填写用户名",
            UsernameTooLong => "用户名不能超过 20 位",
            PasswordTooShort => "密码至少 8 位",
            PasswordTooLong => "密码不能超过 20 位",
            RequestCode => "请先点「获取验证码」，再填写邮件中的验证码",
            EnterCode => "请填写邮件中的验证码",
            InviteMissing => "邀请链接中没有邀请码，请检查后重试",
            InviteTooLong => "邀请码不能超过 32 位",
            NewPasswordTooShort => "新密码至少 8 位",
            NewPasswordTooLong => "新密码不能超过 20 位",
            ConfirmRequired => "请再次输入新密码",
            ConfirmMismatch => "两次密码不一致",
        }
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Confirmation {
    Empty,
    Different,
    Matches,
}

pub fn validate_new_password(utf16_len: usize, confirmation: Confirmation) -> Vec<FieldError> {
    let mut errors = Vec::new();
    match utf16_len {
        0..=7 => errors.push(FieldError::NewPasswordTooShort),
        21.. => errors.push(FieldError::NewPasswordTooLong),
        _ => {}
    }
    match confirmation {
        Confirmation::Empty => errors.push(FieldError::ConfirmRequired),
        Confirmation::Different => errors.push(FieldError::ConfirmMismatch),
        Confirmation::Matches => {}
    }
    errors
}

pub fn invite_code(value: &str) -> Result<Option<String>, FieldError> {
    let text = value.trim_matches(spacing);
    if text.is_empty() {
        return Ok(None);
    }
    let lower = text.to_ascii_lowercase();
    let is_link = lower.starts_with("http://")
        || lower.starts_with("https://")
        || text.contains("aff=")
        || lower
            .split('/')
            .skip(1)
            .filter_map(|part| part.split(['?', '#']).next())
            .any(|part| matches!(part, "sign-up" | "register"));
    let code = if is_link {
        let query = text.split_once('?').map_or(text, |(_, query)| query);
        invitation_parameter(query)
            .filter(|s| !s.is_empty())
            .ok_or(FieldError::InviteMissing)?
    } else {
        text.to_owned()
    };
    if code.encode_utf16().count() > 32 {
        return Err(FieldError::InviteTooLong);
    }
    Ok(Some(code))
}

pub fn validate_registration(input: &RegistrationInput<'_>, needs_code: bool) -> Vec<FieldError> {
    let mut errors = Vec::new();
    if !is_email(&normalize_email(input.email)) {
        errors.push(FieldError::Email);
    }
    match input.username.trim_matches(spacing).chars().count() {
        0 => errors.push(FieldError::UsernameRequired),
        21.. => errors.push(FieldError::UsernameTooLong),
        _ => {}
    }
    match input.password_utf16_len {
        0..=7 => errors.push(FieldError::PasswordTooShort),
        21.. => errors.push(FieldError::PasswordTooLong),
        _ => {}
    }
    if needs_code && !input.code_present {
        errors.push(if input.code_sent {
            FieldError::EnterCode
        } else {
            FieldError::RequestCode
        });
    }
    if let Err(error) = invite_code(input.invite) {
        errors.push(error);
    }
    errors
}

#[derive(Debug, Eq, PartialEq)]
pub enum RegistrationError {
    Failure(Failure),
    Fields(Vec<FieldError>),
}

impl From<Failure> for RegistrationError {
    fn from(value: Failure) -> Self {
        Self::Failure(value)
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RegistrationAction {
    CheckSpelling,
    AskConsent(Ticket),
    Cancelled,
    Create(Ticket),
}

/// Single-use handoff. The caller still owns the submitted username and
/// secret, and must supply an actual login reply followed by a live session.
pub struct CreatedAccount(pub(crate) Alias);

#[derive(Clone, Copy)]
enum Stage {
    Editing,
    Consent(Ticket, Alias),
    Creating(Ticket, Alias),
    Created,
}

pub struct RegistrationFlow {
    package: Package,
    status: RegistrationStatus,
    retried: bool,
    manual_username: bool,
    stage: Stage,
}

impl RegistrationFlow {
    pub fn new(package: Package) -> Self {
        Self {
            package,
            status: RegistrationStatus::Unknown,
            retried: false,
            manual_username: false,
            stage: Stage::Editing,
        }
    }

    pub fn status(&self) -> RegistrationStatus {
        self.status
    }

    pub fn reload(&mut self) -> Result<Ticket, Failure> {
        self.package.require(Realm::Xingmang)?;
        if !matches!(self.stage, Stage::Editing) {
            return Err(Failure::Busy);
        }
        Ok(self.start_read(false))
    }

    fn start_read(&mut self, retried: bool) -> Ticket {
        self.retried = retried;
        let id = Ticket::next();
        self.status = RegistrationStatus::Reading(id);
        id
    }

    pub fn status_reply(
        &mut self,
        ticket: Ticket,
        result: Result<RegistrationPolicy, Failure>,
        now_ms: u64,
    ) -> Result<(), Failure> {
        use RegistrationStatus::*;
        if self.status != Reading(ticket) {
            return Err(Failure::Stale);
        }
        self.status = match result {
            Ok(policy) => Ready(policy),
            Err(Failure::Offline) => Offline,
            Err(Failure::Timeout | Failure::Dns) if !self.retried => {
                RetryAt(now_ms.saturating_add(2_000))
            }
            Err(error) => Failed(error),
        };
        Ok(())
    }

    /// An online event retries only the status read, never a registration,
    /// login, or mail delivery the user previously attempted.
    pub fn poll(&mut self, now_ms: u64, online: bool) -> Option<Ticket> {
        match self.status {
            RegistrationStatus::RetryAt(deadline) if now_ms >= deadline => {
                if online {
                    Some(self.start_read(true))
                } else {
                    self.status = RegistrationStatus::Offline;
                    None
                }
            }
            RegistrationStatus::Offline if online => Some(self.start_read(false)),
            _ => None,
        }
    }

    pub fn username_edited(&mut self, value: &str) {
        self.manual_username = !value.trim_matches(spacing).is_empty();
    }

    pub fn username_for_email(&self, email: &str) -> Option<String> {
        (!self.manual_username).then(|| username_from_email(email))
    }

    /// Handles identify the normalized email and trimmed username, in that
    /// order. Only the username is used for the post-creation login.
    pub fn submit(
        &mut self,
        input: &RegistrationInput<'_>,
        email: Alias,
        username: Alias,
        spelling: &mut SpellingCheck,
    ) -> Result<RegistrationAction, RegistrationError> {
        self.package.require(Realm::Xingmang)?;
        if !matches!(self.stage, Stage::Editing) {
            return Err(Failure::Busy.into());
        }
        let RegistrationStatus::Ready(policy) = self.status else {
            return Err(Failure::RegistrationNotReady.into());
        };
        policy.check()?;
        let errors = validate_registration(input, policy.email_verification);
        if !errors.is_empty() {
            return Err(RegistrationError::Fields(errors));
        }
        if spelling.needs_confirmation(input.email, email) {
            return Ok(RegistrationAction::CheckSpelling);
        }
        if input.agreed {
            return Ok(self.create(username));
        }
        let id = Ticket::next();
        self.stage = Stage::Consent(id, username);
        Ok(RegistrationAction::AskConsent(id))
    }

    pub fn consent(&mut self, ticket: Ticket, agreed: bool) -> Result<RegistrationAction, Failure> {
        let Stage::Consent(current, alias) = self.stage else {
            return Err(Failure::Stale);
        };
        if current != ticket {
            return Err(Failure::Stale);
        }
        if agreed {
            return Ok(self.create(alias));
        }
        self.stage = Stage::Editing;
        Ok(RegistrationAction::Cancelled)
    }

    fn create(&mut self, username: Alias) -> RegistrationAction {
        let id = Ticket::next();
        self.stage = Stage::Creating(id, username);
        RegistrationAction::Create(id)
    }

    pub fn creation_reply(
        &mut self,
        ticket: Ticket,
        result: Result<(), Failure>,
    ) -> Result<CreatedAccount, Failure> {
        let Stage::Creating(current, alias) = self.stage else {
            return Err(Failure::Stale);
        };
        if current != ticket {
            return Err(Failure::Stale);
        }
        if let Err(error) = result {
            self.stage = Stage::Editing;
            if error == Failure::UsernameTaken {
                self.manual_username = true;
            }
            return Err(error);
        }
        self.stage = Stage::Created;
        Ok(CreatedAccount(alias))
    }
}
