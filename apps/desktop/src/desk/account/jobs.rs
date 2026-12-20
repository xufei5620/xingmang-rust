//! Each job takes ownership of exactly the inputs it needs. There is no
//! retained password in the panel, no automatic retry for a mutation and no
//! persistent credentials. Background completions carry their form generation.
use super::*;

pub(super) struct NewUser {
    pub email: String,
    pub username: String,
    pub password: Secret,
    pub code: Secret,
    pub invite: String,
    pub policy: RegistrationPolicy,
    pub code_sent: bool,
}

pub(super) enum Job {
    Policy(Ticket),
    Document(Legal),
    Login(Ticket, String, Secret),
    Verify(Ticket, SecondStep, Secret, bool),
    Mail(Ticket, String, RegistrationPolicy),
    Register(Ticket, NewUser),
    Refresh(Session),
    Logout(Session),
}

pub(super) enum Completion {
    Policy(Ticket, Result<RegistrationPolicy, Failure>),
    Document(Legal, Result<Vec<String>, Failure>),
    Login(Ticket, Result<Login, Failure>),
    Verify(Ticket, SecondStep, Result<Session, Failure>),
    Mail(Ticket, Result<(), Failure>),
    Register(Ticket, Result<(String, Secret), Failure>),
    Refresh(Session, Result<(), Failure>),
    Logout(bool),
}

impl Job {
    fn perform(self, client: &Client) -> Completion {
        match self {
            Self::Policy(t) => Completion::Policy(t, client.registration_status()),
            Self::Document(kind) => {
                Completion::Document(kind, client.legal(kind).map(|s| document::pages(&s)))
            }
            Self::Login(t, name, pass) => Completion::Login(t, client.login(&name, &pass, true)),
            Self::Verify(t, mut step, code, backup) => {
                let result = step.verify(&code, backup);
                Completion::Verify(t, step, result)
            }
            Self::Mail(t, email, policy) => Completion::Mail(t, client.send_code(&email, policy)),
            Self::Register(t, user) => {
                let signup = Signup {
                    email: &user.email,
                    username: &user.username,
                    password: &user.password,
                    verification_code: &user.code,
                    invite: &user.invite,
                    agreed: true,
                };
                let outcome = client.signup(&signup, user.policy, user.code_sent);
                Completion::Register(t, outcome.map(|_| (user.username, user.password)))
            }
            Self::Refresh(mut session) => {
                let result = session.refresh_profile();
                Completion::Refresh(session, result)
            }
            Self::Logout(session) => Completion::Logout(session.sign_out()),
        }
    }
}

impl Desk {
    pub(super) fn run_account(&mut self, job: Job, w: &mut Window, cx: &mut Context<Self>) {
        if self.account.busy {
            return;
        }
        self.account.busy = true;
        self.account.generation = self.account.generation.wrapping_add(1);
        self.account.profile_stamp = Arc::new(());
        let generation = self.account.generation;
        let client = self.account.client.clone();
        cx.notify();
        if !self.account.online {
            // No I/O or sleeps. This also lets UI tests exercise the ordinary
            // completion path without an asynchronous or network dependency.
            self.finish_account(generation, job.perform(&client), w, cx);
            return;
        }
        cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { job.perform(&client) })
                .await;
            let _ = this.update_in(cx, |s, w, c| s.finish_account(generation, result, w, c));
        })
        .detach();
    }

    fn finish_account(
        &mut self,
        generation: u64,
        result: Completion,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if generation != self.account.generation || !self.account.busy {
            return;
        }
        self.account.busy = false;
        self.notice = None;
        self.account.notice = None;
        if let Err(e) = self.apply_completion(result, w, cx) {
            self.account.notice = Some(e.message());
        }
        self.scrolls[Page::Account as usize].scroll_to_item(0);
        cx.notify();
    }

    fn apply_completion(
        &mut self,
        result: Completion,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), Failure> {
        let a = &mut self.account;
        let now = a.now();
        match result {
            Completion::Policy(t, r) => {
                a.signup.status_reply(t, r, now)?;
                match a.signup.status() {
                    RegistrationStatus::Ready(p) => {
                        a.policy = Some(p);
                        p.check()?;
                    }
                    RegistrationStatus::Failed(e) => return Err(e),
                    RegistrationStatus::RetryAt(_) => {
                        a.notice = Some("读取注册要求超时，稍后会再试一次。");
                        let generation = a.generation;
                        cx.spawn_in(w, async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(2050))
                                .await;
                            let _ = this.update_in(cx, |s, w, c| {
                                let a = &mut s.account;
                                let now = a.now();
                                if a.generation == generation
                                    && a.page == Screen::Register
                                    && !a.busy
                                    && let Some(t) = a.signup.poll(now, true)
                                {
                                    a.notice = None;
                                    s.run_account(Job::Policy(t), w, c);
                                }
                            });
                        })
                        .detach();
                    }
                    _ => return Err(Failure::RegistrationNotReady),
                }
            }
            Completion::Document(kind, r) => {
                if a.page != Screen::Legal(kind) {
                    return Err(Failure::Stale);
                }
                a.document = r?;
                if a.document.is_empty() {
                    a.notice = Some("文档暂时没有正文，可以稍后重新读取。");
                }
            }
            Completion::Mail(t, r) => {
                a.mail.reply(MailPurpose::Registration, t, r, now)?;
                a.notice = Some(if a.online {
                    "已请求验证码，请查看注册邮箱。"
                } else {
                    "离线练习使用示例验证码，没有发送邮件。"
                });
                cx.spawn_in(w, async move |this, cx| {
                    // The cooldown belongs to the window, including while users
                    // read a document or return to the login form.
                    for _ in 0..61 {
                        cx.background_executor().timer(Duration::from_secs(1)).await;
                        let tick = this.update_in(cx, |s, _, c| {
                            if s.account.page == Screen::Register && s.nav.page() == Page::Account {
                                c.notify();
                            }
                            s.account.countdown() > 0
                        });
                        if !matches!(tick, Ok(true)) {
                            break;
                        }
                    }
                })
                .detach();
            }
            Completion::Register(t, r) => {
                let created = a
                    .signup
                    .creation_reply(t, r.as_ref().map(|_| ()).map_err(|e| *e));
                if matches!(r, Err(Failure::Timeout | Failure::Network)) {
                    a.notice = Some("没有收到注册确认。请先尝试登录，避免重复注册。");
                    return Ok(());
                }
                let created = created?;
                let (id, pass) = r?;
                a.reset_form(Screen::Login, w, cx);
                if a.editable() {
                    a.fields
                        .login
                        .update(cx, |f, c| f.set_value(id.clone(), w, c));
                }
                let LoginAction::SubmitLogin(ticket, Realm::Xingmang) =
                    a.flow.begin_created(created)?
                else {
                    return Err(Failure::AutoLoginFailed);
                };
                self.run_account(Job::Login(ticket, id, pass), w, cx);
            }
            Completion::Login(t, r) => {
                let meta = r
                    .as_ref()
                    .map(|x| match x {
                        Login::Verified(s) => LoginReply::Accepted(s.profile().account),
                        Login::Factor(_) => LoginReply::SecondFactor,
                    })
                    .map_err(|e| *e);
                let action = a.flow.login_reply(t, meta, now)?;
                match (action, r?) {
                    (LoginAction::AskFactor(_), Login::Factor(step)) => {
                        a.step = Some(step);
                        a.page = Screen::Factor;
                        a.fields = Fields::new(w, cx);
                        a.backup = false;
                        if a.editable() {
                            a.fields.factor.update(cx, |f, c| f.focus(w, c));
                        }
                    }
                    (LoginAction::CheckSession(t, _), Login::Verified(s)) => {
                        a.accept(t, s, w, cx)?
                    }
                    _ => return Err(Failure::SessionLost),
                }
            }
            Completion::Verify(t, step, r) => {
                let meta = r.as_ref().map(|s| s.profile().account).map_err(|e| *e);
                match a.flow.factor_reply(t, meta, now) {
                    Ok(LoginAction::CheckSession(t, _)) => a.accept(t, r?, w, cx)?,
                    Err(e) => {
                        if a.flow.factor_prompt().is_some() && !step.expired() {
                            a.step = Some(step)
                        } else {
                            a.reset_form(Screen::Login, w, cx);
                        }
                        return Err(e);
                    }
                    _ => return Err(Failure::SessionLost),
                }
            }
            Completion::Logout(confirmed) => {
                a.reset_form(Screen::Login, w, cx);
                a.flow.sign_out();
                a.notice = Some(if !confirmed {
                    "已清除本地登录，未能确认服务端退出。"
                } else if a.online {
                    "已退出本次登录。"
                } else {
                    "已退出示例账号。"
                });
                if a.closing {
                    a.closing = false;
                    w.remove_window();
                }
            }
            Completion::Refresh(session, result) => {
                if session.expired() {
                    a.flow.sign_out();
                    a.reset_form(Screen::Login, w, cx);
                    return Err(result.err().unwrap_or(Failure::SessionLost));
                }
                a.session = Some(session);
                result?;
                a.billing = billing::Billing::default();
                a.notice = Some(if a.online {
                    "账号资料已更新。"
                } else {
                    "已重读本地示例资料。"
                });
            }
        }
        Ok(())
    }
}
impl Panel {
    fn accept(
        &mut self,
        ticket: Ticket,
        session: Session,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<(), Failure> {
        let live = (!session.expired()).then_some(session.profile().account);
        let LoginAction::Authenticated { .. } = self.flow.session_reply(ticket, live)? else {
            return Err(Failure::SessionLost);
        };
        self.reset_form(Screen::Profile, w, cx);
        if let Some(mut remaining) = session.remaining() {
            self.expiry_timer = Some(cx.spawn_in(w, async move |this, cx| {
                // Recheck wall time on wake from sleep or after clock changes.
                // During a refresh, the job holds the session and checks it on return.
                loop {
                    cx.background_executor()
                        .timer(remaining.min(Duration::from_secs(60)))
                        .await;
                    let next = this.update_in(cx, |desk, w, c| {
                        let a = &mut desk.account;
                        if a.busy {
                            return Some(Duration::from_secs(1));
                        }
                        let live = a.session.as_ref()?;
                        if !live.expired() {
                            return live.remaining();
                        }
                        a.session = None;
                        a.flow.sign_out();
                        a.reset_form(Screen::Login, w, c);
                        a.notice = Some(Failure::SessionLost.message());
                        c.notify();
                        None
                    });
                    let Ok(Some(delay)) = next else { break };
                    remaining = delay;
                }
            }));
        }
        self.session = Some(session);
        Ok(())
    }
}
