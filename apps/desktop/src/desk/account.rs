//! An account belongs to this workbench window. Live calls require an explicit
//! build option. The UI harness always chooses the memory-only transport.
use super::*;
use std::time::{Duration, Instant};
use xingmang_account_core::{
    Alias, FactorCode, Failure, LoginAction, LoginFlow, LoginInput, LoginReply, MailAction,
    MailFlow, MailPurpose, Package, Realm, RegistrationAction, RegistrationError, RegistrationFlow,
    RegistrationInput, RegistrationPolicy, RegistrationStatus, SpellingCheck, Storage, Ticket,
    normalize_email,
};
use xingmang_account_service::{
    Balance, Client, Legal, Login, Profile, SecondStep, Session, Signup,
};
use zeroize::Zeroizing;

mod actions;
mod billing;
mod document;
mod jobs;
#[cfg(feature = "ui-tests")]
pub(super) mod probe;
mod receipt;
mod view;
use jobs::Job;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Screen {
    Login,
    Register,
    Factor,
    Profile,
    Billing,
    Legal(Legal),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Do {
    Login,
    Register,
    OpenLogin,
    OpenRegister,
    SendCode,
    ReloadPolicy,
    Agree,
    Confirm,
    Decline,
    Backup,
    Verify,
    Logout,
    Legal(Legal),
    DocPage(usize),
    Return,
    Refresh,
    RetryDoc,
    Billing(billing::Action),
    CopyRequest,
}

const SAMPLE_EMAIL: &str = "preview@example.test";
type Secret = Zeroizing<String>;

struct Fields {
    login: Entity<InputState>,
    password: Entity<InputState>,
    email: Entity<InputState>,
    username: Entity<InputState>,
    code: Entity<InputState>,
    invite: Entity<InputState>,
    factor: Entity<InputState>,
    _listeners: Vec<Subscription>,
}

impl Fields {
    fn new(w: &mut Window, cx: &mut Context<Desk>) -> Self {
        let mut field = |secret, limit: usize| {
            cx.new(|c| {
                InputState::new(w, c)
                    .masked(secret)
                    .validate(move |s, _| s.len() <= limit && !s.chars().any(char::is_control))
            })
        };
        let login = field(false, 1024);
        let password = field(true, 16 * 1024);
        let email = field(false, 1024);
        let username = field(false, 256);
        let code = field(true, 256);
        let invite = field(false, 1024);
        let factor = field(true, 2048);
        let mut listeners = Vec::new();
        for input in [
            &login, &password, &email, &username, &code, &invite, &factor,
        ] {
            listeners.push(cx.subscribe_in(input, w, |desk, changed, event, w, cx| {
                let a = &mut desk.account;
                if a.busy
                    || a.ask
                    || !a.editable()
                    || desk.nav.page() != Page::Account
                    || changed.read(cx).is_composing()
                    || desk.command.active.is_some()
                {
                    return;
                }
                match event {
                    InputEvent::PressEnter { .. } => {
                        let cmd = match a.page {
                            Screen::Login => Do::Login,
                            Screen::Register => Do::Register,
                            Screen::Factor => Do::Verify,
                            _ => return,
                        };
                        desk.account_do(cmd, w, cx);
                    }
                    InputEvent::Change => {
                        a.notice = None;
                        if *changed == a.fields.email {
                            a.email_rev = a.email_rev.wrapping_add(1);
                            let address = changed.read(cx).value();
                            if let Some(name) = a.signup.username_for_email(&address) {
                                a.fields.username.update(cx, |f, c| f.set_value(name, w, c));
                            }
                        } else if *changed == a.fields.username {
                            a.signup.username_edited(&changed.read(cx).value());
                        } else if *changed == a.fields.login {
                            a.login_rev = a.login_rev.wrapping_add(1);
                        }
                        cx.notify();
                    }
                    _ => {}
                }
            }));
        }
        Self {
            login,
            password,
            email,
            username,
            code,
            invite,
            factor,
            _listeners: listeners,
        }
    }

    fn inputs(&self) -> [&Entity<InputState>; 7] {
        [
            &self.login,
            &self.password,
            &self.email,
            &self.username,
            &self.code,
            &self.invite,
            &self.factor,
        ]
    }
}

pub(super) struct Panel {
    pub(super) page: Screen,
    previous: Screen,
    client: Client,
    online: bool,
    #[cfg(feature = "ui-tests")]
    probe_inputs: bool,
    expiry_timer: Option<Task<()>>,
    realm: Realm,
    fields: Fields,
    pub(super) agreed: bool,
    pub(super) ask: bool,
    consent: Option<Ticket>,
    backup: bool,
    pub(super) busy: bool,
    closing: bool,
    pub(super) notice: Option<&'static str>,
    policy: Option<RegistrationPolicy>,
    document: Vec<String>,
    doc_page: usize,
    started: Instant,
    mail: MailFlow,
    spelling: SpellingCheck,
    flow: LoginFlow,
    signup: RegistrationFlow,
    session: Option<Session>,
    step: Option<SecondStep>,
    login_rev: u64,
    email_rev: u64,
    generation: u64,
    profile_stamp: Arc<()>,
    billing: billing::Billing,
}

impl Panel {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Desk>) -> Self {
        let realm = if cfg!(feature = "legacy-account") {
            Realm::Legacy
        } else {
            Realm::Xingmang
        };
        #[cfg(all(feature = "online-account", not(any(feature = "ui-tests", test))))]
        let client = Client::connected(realm, xingmang_route_policy::Line::preferred(realm));
        #[cfg(not(all(feature = "online-account", not(any(feature = "ui-tests", test)))))]
        let client = Client::sample(realm);
        let online = cfg!(all(
            feature = "online-account",
            not(any(feature = "ui-tests", test))
        ));
        let package = Package::Bound(realm);
        Self {
            #[cfg(feature = "ui-tests")]
            probe_inputs: false,
            expiry_timer: None,
            realm,
            client,
            online,
            fields: Fields::new(w, cx),
            page: Screen::Login,
            previous: Screen::Login,
            agreed: false,
            ask: false,
            consent: None,
            backup: false,
            busy: false,
            closing: false,
            notice: None,
            policy: None,
            document: Vec::new(),
            doc_page: 0,
            started: Instant::now(),
            mail: MailFlow::new(package),
            spelling: SpellingCheck::default(),
            flow: LoginFlow::new(package, Storage::SessionOnly),
            signup: RegistrationFlow::new(package),
            session: None,
            step: None,
            login_rev: 0,
            email_rev: 0,
            generation: 0,
            profile_stamp: Arc::new(()),
            billing: billing::Billing::default(),
        }
    }

    fn editable(&self) -> bool {
        #[cfg(feature = "ui-tests")]
        {
            self.probe_inputs
        }
        #[cfg(not(feature = "ui-tests"))]
        {
            self.online
        }
    }
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.billing.composing(cx)
            || (self.editable()
                && self
                    .fields
                    .inputs()
                    .iter()
                    .any(|f| f.read(cx).is_composing()))
    }
    pub(super) fn editing(&self, w: &Window, cx: &App) -> bool {
        self.billing.editing(w, cx)
            || (self.editable()
                && self
                    .fields
                    .inputs()
                    .iter()
                    .any(|f| f.read(cx).focus_handle(cx).is_focused(w)))
    }
    fn now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
    pub(super) fn countdown(&self) -> u64 {
        self.mail.remaining(MailPurpose::Registration, self.now())
    }
    pub(super) fn installation(
        &self,
    ) -> Option<(
        xingmang_account_service::installation::Installation,
        u64,
        bool,
    )> {
        let session = self.session.as_ref()?;
        if self.busy {
            return None;
        }
        Some((session.installation().ok()?, self.generation, self.online))
    }

    pub(super) fn profile_stamp(&self) -> std::sync::Weak<()> {
        Arc::downgrade(&self.profile_stamp)
    }
    pub(super) fn tool_client(&self) -> Client {
        self.client.clone()
    }

    pub(super) fn connected(&self) -> bool {
        self.online
    }

    pub(super) fn profile(&self) -> Option<&Profile> {
        self.session
            .as_ref()
            .filter(|s| !s.expired())
            .map(Session::profile)
    }
    fn field(&self, input: &Entity<InputState>, example: &str, cx: &App) -> String {
        if self.editable() {
            input.read(cx).value().to_string()
        } else {
            example.to_owned()
        }
    }
    fn pass(&self, cx: &App) -> Secret {
        Secret::new(self.field(&self.fields.password, "sample-only", cx))
    }

    fn reset_form(&mut self, page: Screen, w: &mut Window, cx: &mut Context<Desk>) {
        // New input entities also discard their undo buffers. A set_value("")
        // alone must not leave a previous user's secret recoverable via Undo.
        self.fields = Fields::new(w, cx);
        self.page = page;
        self.generation = self.generation.wrapping_add(1);
        self.profile_stamp = Arc::new(());
        self.expiry_timer = None;
        self.billing = billing::Billing::default();
        self.step = None;
        self.backup = false;
        self.ask = false;
        self.agreed = false;
        self.consent = None;
        self.notice = None;
        self.policy = None;
        self.document.clear();
        self.spelling = SpellingCheck::default();
        self.flow.cancel();
        self.signup = RegistrationFlow::new(Package::Bound(self.realm));
        self.login_rev = self.login_rev.wrapping_add(1);
        self.email_rev = self.email_rev.wrapping_add(1);
    }

    fn email_alias(&self) -> Alias {
        Alias(self.email_rev)
    }
    fn login_alias(&self) -> Alias {
        Alias(self.login_rev)
    }
}

impl Desk {
    pub(super) fn account_close(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.account.busy {
            self.notice = Some("账号操作完成后再关闭工作台");
            cx.notify();
            return false;
        }
        if self.account.session.is_some() && self.account.online {
            self.account.closing = true;
            self.start_logout(w, cx);
            return false;
        }
        true
    }

    pub(super) fn leave_account(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.account.busy {
            self.notice = Some("请等待本次账号操作完成");
            cx.notify();
            return false;
        }
        if self.account.page == Screen::Billing {
            self.account.billing.exit();
            self.account.page = Screen::Profile;
            self.account.notice = None;
        }
        if self.account.page != Screen::Profile {
            self.account.reset_form(Screen::Login, w, cx);
        }
        true
    }

    pub(super) fn account_back(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let do_it = match self.account.page {
            Screen::Legal(_) => Do::Return,
            Screen::Billing => Do::Billing(billing::Action::Back),
            _ if self.account.ask => Do::Decline,
            Screen::Register | Screen::Factor => Do::OpenLogin,
            _ => return false,
        };
        self.account_do(do_it, w, cx);
        true
    }
}
