use super::*;

const CHECK_SPELLING: &str = "邮箱后缀可能有误。请核对邮箱，确认无误后再点一次。";

impl Desk {
    pub(in crate::desk) fn account_do(&mut self, cmd: Do, w: &mut Window, cx: &mut Context<Self>) {
        let a = &self.account;
        if self.nav.page() != Page::Account
            || a.busy
            || self.composing(cx)
            || self.command.active.is_some()
            || self.drawer
        {
            return;
        }
        // Ignore stale clicks on a hidden page, including behind the agreement prompt.
        let allowed = match a.page {
            Screen::Legal(_) => matches!(cmd, Do::Return | Do::DocPage(_) | Do::RetryDoc),
            _ if a.ask => matches!(cmd, Do::Confirm | Do::Decline | Do::Legal(_)),
            Screen::Login => {
                matches!(cmd, Do::Login | Do::Agree | Do::Legal(_))
                    || (a.realm.supports_registration() && cmd == Do::OpenRegister)
            }
            Screen::Register => matches!(
                cmd,
                Do::Register
                    | Do::Agree
                    | Do::Legal(_)
                    | Do::SendCode
                    | Do::OpenLogin
                    | Do::ReloadPolicy
            ),
            Screen::Factor => matches!(cmd, Do::Backup | Do::Verify | Do::OpenLogin),
            Screen::Profile => matches!(
                cmd,
                Do::Logout | Do::Refresh | Do::Billing(billing::Action::Open)
            ),
            Screen::Billing => matches!(cmd, Do::Billing(_) | Do::CopyRequest | Do::Logout),
        };
        if !allowed
            || (self.account.billing.loading()
                && !matches!(cmd, Do::Billing(billing::Action::Back) | Do::Logout))
        {
            return;
        }
        self.account.notice = None;
        self.notice = None;
        w.focus(&self.focus, cx);
        if let Err(e) = self.account_action_inner(cmd, w, cx) {
            self.account.notice = Some(e.message());
        }
        if !matches!(cmd, Do::Agree | Do::Backup) {
            self.scrolls[Page::Account as usize].scroll_to_item(0);
        }
        cx.notify();
    }

    fn account_action_inner(
        &mut self,
        cmd: Do,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Failure> {
        let a = &mut self.account;
        let now = a.now();
        match cmd {
            Do::OpenLogin => a.reset_form(Screen::Login, w, cx),
            Do::OpenRegister | Do::ReloadPolicy => {
                if cmd == Do::OpenRegister {
                    a.reset_form(Screen::Register, w, cx);
                }
                a.policy = None;
                let ticket = a.signup.reload()?;
                self.run_account(Job::Policy(ticket), w, cx);
            }
            Do::Legal(kind) => {
                a.previous = a.page;
                a.page = Screen::Legal(kind);
                a.doc_page = 0;
                a.document.clear();
                self.run_account(Job::Document(kind), w, cx);
            }
            Do::DocPage(page) => {
                if page < a.document.len() {
                    a.doc_page = page
                }
            }
            Do::Return => {
                a.page = a.previous;
                a.document.clear();
            }
            Do::RetryDoc => {
                if let Screen::Legal(kind) = a.page {
                    a.doc_page = 0;
                    self.run_account(Job::Document(kind), w, cx);
                }
            }
            Do::Agree => a.agreed = !a.agreed,
            Do::Login => {
                let id = a.field(&a.fields.login, SAMPLE_EMAIL, cx);
                let alias = a.login_alias();
                let action = a.flow.begin(
                    LoginInput {
                        identifier: &id,
                        selected: Some(a.realm),
                        has_password: !a.editable()
                            || !a.fields.password.read(cx).value().is_empty(),
                        agreed: a.agreed,
                        remember: false,
                    },
                    |_| alias,
                )?;
                self.login_action(action, w, cx)?;
            }
            Do::Register => {
                let email = a.field(&a.fields.email, SAMPLE_EMAIL, cx);
                let username = a.field(&a.fields.username, "preview", cx);
                let invite = a.field(&a.fields.invite, "", cx);
                let password = a.pass(cx);
                let input = RegistrationInput {
                    email: &email,
                    username: &username,
                    password_utf16_len: password.encode_utf16().count(),
                    code_present: !a.editable()
                        || !a.fields.code.read(cx).value().trim().is_empty(),
                    code_sent: a.mail.sent(MailPurpose::Registration),
                    invite: &invite,
                    agreed: a.agreed,
                };
                let result =
                    a.signup
                        .submit(&input, a.email_alias(), a.login_alias(), &mut a.spelling);
                match result {
                    Ok(action) => self.register_action(action, w, cx)?,
                    Err(RegistrationError::Fields(errors)) => {
                        a.notice = errors.first().map(|e| e.message())
                    }
                    Err(RegistrationError::Failure(e)) => return Err(e),
                }
            }
            Do::Confirm | Do::Decline => {
                let confirm = cmd == Do::Confirm;
                let ticket = a.consent.take().ok_or(Failure::Stale)?;
                a.ask = false;
                a.agreed = confirm;
                if a.page == Screen::Register {
                    let action = a.signup.consent(ticket, confirm)?;
                    self.register_action(action, w, cx)?;
                } else {
                    let action = a.flow.consent(ticket, confirm)?;
                    self.login_action(action, w, cx)?;
                }
            }
            Do::SendCode => {
                let policy = a.policy.ok_or(Failure::RegistrationNotReady)?;
                policy.check()?;
                if !policy.email_verification {
                    return Err(Failure::RegistrationClosed);
                }
                let email = a.field(&a.fields.email, SAMPLE_EMAIL, cx);
                match a
                    .mail
                    .begin_registration(&email, a.email_alias(), &mut a.spelling, now)?
                {
                    MailAction::CheckSpelling => a.notice = Some(CHECK_SPELLING),
                    MailAction::CoolingDown(_) => {
                        a.notice = Some("请等待倒计时结束后再获取验证码。")
                    }
                    MailAction::Send(ticket) => {
                        self.run_account(Job::Mail(ticket, email, policy), w, cx)
                    }
                }
            }
            Do::Verify => {
                if a.step.as_ref().is_none_or(|s| s.expired()) {
                    a.reset_form(Screen::Login, w, cx);
                    return Err(Failure::FactorExpired);
                }
                let code = Secret::new(a.field(
                    &a.fields.factor,
                    if a.backup { "sample-backup" } else { "123456" },
                    cx,
                ));
                let parsed = FactorCode::parse(&code, a.backup)?;
                let prompt = a.flow.factor_prompt().ok_or(Failure::FactorExpired)?;
                let LoginAction::SubmitFactor(ticket) =
                    a.flow.submit_factor(prompt, &parsed, now)?
                else {
                    return Err(Failure::Stale);
                };
                let step = a.step.take().ok_or(Failure::FactorExpired)?;
                let backup = a.backup;
                a.fields = Fields::new(w, cx);
                self.run_account(Job::Verify(ticket, step, code, backup), w, cx);
            }
            Do::Backup => {
                a.backup = !a.backup;
                a.fields = Fields::new(w, cx);
                if a.editable() {
                    a.fields.factor.update(cx, |f, c| f.focus(w, c))
                }
            }
            Do::Refresh => {
                let session = a.session.take().ok_or(Failure::SessionLost)?;
                self.run_account(Job::Refresh(session), w, cx);
            }
            Do::Billing(act) => self.billing_action(act, w, cx)?,
            Do::CopyRequest => self.copy_request(cx),
            Do::Logout => self.start_logout(w, cx),
        }
        Ok(())
    }

    fn login_action(
        &mut self,
        action: LoginAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Failure> {
        let a = &mut self.account;
        match action {
            LoginAction::SubmitLogin(ticket, realm) if realm == a.realm => {
                let id = a.field(&a.fields.login, SAMPLE_EMAIL, cx);
                let password = a.pass(cx);
                a.fields = Fields::new(w, cx);
                if a.editable() {
                    a.fields
                        .login
                        .update(cx, |f, c| f.set_value(id.clone(), w, c));
                }
                self.run_account(Job::Login(ticket, id, password), w, cx);
            }
            LoginAction::AskConsent(ticket) => {
                a.ask = true;
                a.consent = Some(ticket);
            }
            LoginAction::Cancelled => {}
            _ => return Err(Failure::Stale),
        }
        Ok(())
    }

    fn register_action(
        &mut self,
        action: RegistrationAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Failure> {
        let a = &mut self.account;
        match action {
            RegistrationAction::Create(ticket) => {
                let policy = a.policy.ok_or(Failure::RegistrationNotReady)?;
                let input = jobs::NewUser {
                    email: normalize_email(&a.field(&a.fields.email, SAMPLE_EMAIL, cx)),
                    username: a.field(&a.fields.username, "preview", cx).trim().to_owned(),
                    password: a.pass(cx),
                    code: Secret::new(a.field(&a.fields.code, "123456", cx)),
                    invite: a.field(&a.fields.invite, "", cx),
                    policy,
                    code_sent: a.mail.sent(MailPurpose::Registration),
                };
                self.run_account(Job::Register(ticket, input), w, cx);
            }
            RegistrationAction::AskConsent(ticket) => {
                a.ask = true;
                a.consent = Some(ticket);
            }
            RegistrationAction::Cancelled => {}
            RegistrationAction::CheckSpelling => a.notice = Some(CHECK_SPELLING),
        }
        Ok(())
    }

    pub(super) fn start_logout(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.account.session.take() {
            self.account.billing = billing::Billing::default();
            self.account.page = Screen::Profile;
            self.account.flow.sign_out();
            self.run_account(Job::Logout(session), w, cx);
        }
    }
}
