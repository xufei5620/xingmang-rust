//! A receipt is sufficient for inspection only. Every deployment requires a
//! second user action bound to the same account and the same visible bytes.
use super::first_install::Mode;
use super::*;
use xingmang_account_service::installation::Installation;
use xingmang_desktop_install::first_install as native;

pub(super) struct Confirmation {
    pub tool: Tool,
    pub verified: official::Receipt,
    pub owner: std::sync::Weak<()>,
}

pub(super) struct Job {
    confirmation: Confirmation,
    session: Installation,
    pub gate: Arc<native::Gate>,
}

fn production_enabled() -> bool {
    cfg!(all(
        feature = "online-account",
        not(any(feature = "ui-tests", test))
    ))
}

impl Desk {
    pub(super) fn add_mode(&self) -> Mode {
        let m = &self.manager;
        if !native::supported(m.tool) {
            return Mode::Unavailable;
        }
        if let Some((tool, item)) = &m.installed_desktop
            && *tool == m.tool
            && item != &inventory::Installed::Missing
        {
            return Mode::Occupied;
        }
        if !production_enabled() || !self.account.connected() {
            return Mode::Preview;
        }
        if self.account.profile().is_none() {
            return Mode::NeedAccount;
        }
        if !matches!(m.installed_desktop,Some((t,inventory::Installed::Missing)) if t==m.tool) {
            return Mode::NeedProbe;
        }
        if !matches!(&m.verified,Some((t,r)) if *t==m.tool && !r.version.is_empty() && r.bytes>0) {
            return Mode::NeedPackage;
        }
        Mode::Ready
    }

    pub(super) fn request_desktop_add(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.desktop_action(cx).is_none() || self.add_mode() != Mode::Ready {
            return;
        }
        let Some((tool, verified)) = self.manager.verified.clone() else {
            return;
        };
        self.manager.pending = Some(Pending::AddDesktop(Box::new(Confirmation {
            tool,
            verified,
            owner: self.account.profile_stamp(),
        })));
        self.scrolls[Page::Manage as usize].scroll_to_item(0);
        w.focus(&self.focus, cx);
        cx.notify();
    }
    pub(super) fn prepare_desktop_add(&self, item: Confirmation, cx: &App) -> Option<Work> {
        if self.desktop_action(cx).is_none()
            || self.add_mode() != Mode::Ready
            || self.manager.tool != item.tool
            || !item.owner.ptr_eq(&self.account.profile_stamp())
            || !self
                .manager
                .verified
                .as_ref()
                .is_some_and(|(tool, r)| *tool == item.tool && *r == item.verified)
        {
            return None;
        }
        let (session, _, true) = self.account.installation()? else {
            return None;
        };
        Some(Work::AddDesktop(Box::new(Job {
            confirmation: item,
            session,
            gate: Arc::default(),
        })))
    }
}

impl Job {
    pub(super) fn run(
        &self,
        root: &Path,
        tool: Tool,
        stop: &AtomicBool,
        package: &Mutex<official::Stage>,
    ) -> Result<Receipt> {
        if !production_enabled() || tool != self.confirmation.tool {
            return Err("预览模式不会安装桌面应用。");
        }
        let authorize = || {
            if self.confirmation.owner.upgrade().is_none() || !self.session.current() {
                return Err("账号已变化，请重新登录并确认安装。");
            }
            match self.session.eligibility() {
                Eligibility::Allowed if self.session.current() => Ok(()),
                Eligibility::Empty => Err("当前账号没有可用余额或有效订阅，请充值后再安装。"),
                _ => Err("暂时无法确认当前账号的安装资格，请稍后重试。"),
            }
        };
        let request = native::Request {
            tool,
            root,
            verified: &self.confirmation.verified,
            gate: &self.gate,
            stop,
        };
        request
            .run(authorize, |stage| {
                if let Ok(mut current) = package.lock() {
                    *current = stage;
                }
            })
            .map(|outcome| Receipt::AddedDesktop(tool, outcome))
    }
}
