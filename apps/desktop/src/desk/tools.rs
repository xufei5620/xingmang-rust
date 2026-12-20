//! Isolated native CLI preview. All file and network work is explicit.
mod cli_update;
mod desktop_add;
mod desktop_card;
mod first_install;
mod first_run;
mod install;
mod instructions;
mod launch;
mod location;
mod package_check;
mod picker;
mod progress;
#[cfg(feature = "ui-tests")]
pub(super) mod proof;
mod revert;
mod source_menu;
mod uninstall_guide;
mod view;

use super::*;
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use xingmang_account_core::Realm;
use xingmang_cli_config::{self as profiles, Summary};
use xingmang_desktop_install::{inventory, official, preview as desktop};
use xingmang_distribution::{self as distribution, Channel, Completion, Order, Stage};
use xingmang_install_core::{Eligibility, Policy};
use xingmang_route_policy::Line;
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, &'static str>;
const TRIAL: &str = "xingmang-preview-only-not-a-real-credential";
const ROOT_ERROR: &str = "找不到独立预览目录，请检查本机用户数据目录。";
const TOOLS_MANAGED: &[Tool] = &[Tool::Claude, Tool::Codex, Tool::Grok, Tool::AntigravityCli];
pub(super) fn managed(tool: Tool) -> bool {
    TOOLS_MANAGED.contains(&tool)
        || matches!(
            tool,
            Tool::CodexDesktop | Tool::AntigravityDesktop | Tool::ClaudeDesktop | Tool::WorkBuddy
        )
}

fn realm() -> Realm {
    if cfg!(feature = "legacy-account") {
        Realm::Legacy
    } else {
        Realm::Xingmang
    }
}

#[cfg(not(feature = "ui-tests"))]
fn default_path() -> Option<PathBuf> {
    let parent = if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "HOME"
    };
    let base = PathBuf::from(std::env::var_os(parent)?);
    if !base.is_absolute() {
        return None;
    }
    Some(base.join(storage_leaf(
        cfg!(windows),
        cfg!(all(feature = "online-account", not(test))),
        realm(),
    )))
}

// An offline demo must not even open the directory used by an authenticated
// build. Legacy accounts also have an independent installation/profile root.
#[cfg(any(test, not(feature = "ui-tests")))]
fn storage_leaf(windows: bool, online: bool, site: Realm) -> String {
    let prefix = if windows {
        "XingmangRust-Tools"
    } else {
        ".xingmang-rust-tools"
    };
    let mode = match (online, site) {
        (false, Realm::Xingmang) => "",
        (false, Realm::Legacy) => "-demo-legacy",
        (true, Realm::Xingmang) => "-online",
        (true, Realm::Legacy) => "-online-legacy",
    };
    format!("{prefix}{mode}-v1")
}

#[cfg(test)]
mod location_tests {
    use super::{Realm, storage_leaf};
    #[test]
    fn online_and_practice_never_share_profiles() {
        for windows in [false, true] {
            let mut names = std::collections::HashSet::new();
            for live in [false, true] {
                for site in [Realm::Xingmang, Realm::Legacy] {
                    assert!(names.insert(storage_leaf(windows, live, site).to_ascii_lowercase()));
                }
            }
        }
        assert_eq!(
            storage_leaf(true, false, Realm::Xingmang),
            "XingmangRust-Tools-v1"
        );
    }
}
#[cfg(feature = "ui-tests")]
fn default_path() -> Option<PathBuf> {
    None
}

enum Pending {
    CheckPackage(Tool),
    AddDesktop(Box<desktop_add::Confirmation>),
    Source,
    Location(Box<launch::Query>),
    Starter(Box<launch::Starter>),
    Launch(Box<launch::Review>),
    Answer(xingmang_cli_trial::Receipt),
    Notes(Box<instructions::Form>),
    NoteReview(Box<profiles::instructions::Review>),
    NoteResults(Box<profiles::instructions::Results>),
    Return(Box<profiles::official::Return>),
    Picker(picker::Dialog),
    Choose(Box<picker::Choice>),
    Install(Option<PathBuf>),
    Switch(Box<install::Job>),
    Revert(Channel, Channel),
    Associate(Box<install::Association>),
    Remove(Box<distribution::Removal>),
    Write(Box<profiles::Prepared>),
    Restore(Box<profiles::Restore>),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Activity {
    AddDesktop,
    LocalDesktop,
    Package,
    DesktopVersion,
    Launch,
    Project,
    CreateProject,
    Query,
    Pick,
    Remove,
    RemovePreview,
    Associate,
    Install,
    Check,
    Preview,
    Commit,
    Inspect,
}
struct Active {
    handoff: Arc<xingmang_desktop_install::first_install::Gate>,
    stamp: std::sync::Weak<()>,
    local: bool,
    status: Activity,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<Stage>>,
    package: Arc<Mutex<official::Stage>>,
}

struct Fields {
    key: Entity<InputState>,
    model: Entity<InputState>,
    _key_change: Subscription,
}
impl Fields {
    fn new(w: &mut Window, cx: &mut Context<Desk>) -> Self {
        let key = cx.new(|c| {
            InputState::new(w, c)
                .masked(true)
                .placeholder("只写入所选工具的预览配置")
                .validate(|s, _| s.len() <= 4096 && !s.chars().any(char::is_control))
        });
        let model = cx.new(|c| {
            InputState::new(w, c)
                .placeholder("留空沿用原型号或内置默认值")
                .validate(|s, _| s.len() <= 256 && !s.chars().any(char::is_control))
        });
        let update = cx.subscribe_in(&key, w, |s, field, event, _, c| {
            if matches!(event, InputEvent::Change)
                && s.manager.fields.key == *field
                && !s.manager.busy()
                && s.manager.mode.manual()
                && s.manager.status.take().is_some()
            {
                c.notify();
            }
        });
        Self {
            key,
            model,
            _key_change: update,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ProfileMode {
    Account,
    Original,
    Manual,
    DeepSeek(&'static str),
}
impl ProfileMode {
    fn manual(self) -> bool {
        self != Self::Account
    }
    fn platform(self) -> Option<&'static str> {
        match self {
            Self::DeepSeek(model) => Some(model),
            _ => None,
        }
    }
}

pub(super) struct Manager {
    tool: Tool,
    root: Option<PathBuf>,
    fields: Fields,
    line: Line,
    order: Order,
    managed_npm: bool,
    channel: Channel,
    last_source: Option<distribution::Origin>,
    reversion: Option<(Channel, Channel)>,
    mode: ProfileMode,
    returned: Vec<profiles::Destination>,
    international: bool,
    finished: Vec<(Tool, Completion)>,
    first: first_run::State,
    sessions: Vec<(Tool, distribution::launch::Session)>,
    summary: Option<Summary>,
    desktop_version: Option<(Tool, desktop::Info)>,
    cli_version: Option<distribution::cli_versions::Report>,
    verified: Option<(Tool, official::Receipt)>,
    guide: bool,
    installed_desktop: Option<(Tool, inventory::Installed)>,
    active: Option<Active>,
    pending: Option<Pending>,
    status: Option<(&'static str, bool)>,
    serial: u64,
}

impl Manager {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Desk>) -> Self {
        Self {
            tool: Tool::Claude,
            root: default_path(),
            fields: Fields::new(w, cx),
            line: Line::preferred(realm()),
            order: Order::Auto,
            managed_npm: false,
            channel: Channel::Recommended,
            last_source: None,
            reversion: None,
            mode: ProfileMode::Account,
            returned: Vec::new(),
            international: false,
            finished: Vec::new(),
            first: first_run::State::default(),
            sessions: Vec::new(),
            summary: None,
            desktop_version: None,
            cli_version: None,
            verified: None,
            guide: false,
            installed_desktop: None,
            active: None,
            pending: None,
            status: None,
            serial: 0,
        }
    }
    fn default_mode(&self) -> ProfileMode {
        if self.returned.contains(&self.tool.into()) {
            ProfileMode::Original
        } else {
            ProfileMode::Account
        }
    }
    fn associate_on_install(&self) -> bool {
        self.mode == ProfileMode::Account && self.default_mode() == ProfileMode::Account
    }
    pub(super) fn busy(&self) -> bool {
        self.active.is_some()
    }
    pub(super) fn confirming(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn composing(&self, cx: &App) -> bool {
        matches!(&self.pending,Some(Pending::Notes(f)) if f.input.read(cx).is_composing())
            || self.fields.key.read(cx).is_composing()
            || self.fields.model.read(cx).is_composing()
    }
    pub(super) fn editing(&self, w: &Window, cx: &App) -> bool {
        matches!(&self.pending,Some(Pending::Notes(f)) if f.input.read(cx).focus_handle(cx).is_focused(w))
            || self.fields.key.read(cx).focus_handle(cx).is_focused(w)
            || self.fields.model.read(cx).focus_handle(cx).is_focused(w)
    }
    pub(super) fn leave(&mut self, w: &mut Window, cx: &mut Context<Desk>) {
        self.fields = Fields::new(w, cx);
        self.mode = self.default_mode();
        self.desktop_version = None;
        self.cli_version = None;
        self.verified = None;
        self.guide = false;
        self.installed_desktop = None;
        self.reversion = None;
        self.pending = None;
        if let Some(job) = self.active.as_ref()
            && matches!(
                job.status,
                Activity::LocalDesktop
                    | Activity::Package
                    | Activity::DesktopVersion
                    | Activity::Query
                    | Activity::Preview
                    | Activity::Project
            )
        {
            job.cancel.store(true, Ordering::Release);
        }
        if matches!(
            self.active.as_ref().map(|a| a.status),
            Some(
                Activity::Query
                    | Activity::DesktopVersion
                    | Activity::Package
                    | Activity::LocalDesktop
                    | Activity::Project
                    | Activity::Preview
                    | Activity::Pick
                    | Activity::Inspect
                    | Activity::RemovePreview
            )
        ) {
            self.serial += 1;
            self.active = None;
        }
    }
    fn mark(&mut self, note: &'static str, bad: bool) {
        self.status = Some((note, bad));
    }
    fn start(&mut self, activity: Activity) -> u64 {
        self.serial += 1;
        if matches!(
            activity,
            Activity::Check | Activity::Remove | Activity::Install
        ) {
            self.cli_version = None;
        }
        self.active = Some(Active {
            handoff: Arc::default(),
            stamp: std::sync::Weak::new(),
            local: false,
            status: activity,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(Mutex::new(Stage::Preparing)),
            package: Arc::new(Mutex::new(official::Stage::CheckingVersion)),
        });
        self.pending = None;
        self.status = None;
        self.serial
    }
}

enum Work {
    AddDesktop(Box<desktop_add::Job>),
    CliVersion,
    LocalDesktop,
    Package,
    DesktopVersion,
    PrepareStarter(Box<launch::Query>),
    ConfirmStarter(Box<launch::Starter>),
    ReviewLaunch(Box<launch::Query>),
    Launch(Box<launch::Review>),
    PlatformCheck(xingmang_account_service::Client, Zeroizing<String>, bool),
    PlatformSave(
        xingmang_account_service::Client,
        Box<profiles::Prepared>,
        std::sync::Weak<()>,
    ),
    OpenNotes,
    ReviewNotes(Box<profiles::instructions::Editor>, Zeroizing<String>),
    SaveNotes(Box<profiles::instructions::Review>),
    PreviewOfficial,
    Return(Box<profiles::official::Return>),
    Query(Box<picker::Query>),
    Choose(Box<picker::Choice>),
    Install(Box<install::Job>),
    Associate(Box<install::Association>),
    ReviewRemoval,
    Remove(Box<distribution::Removal>),
    Check,
    Prepare {
        key: Zeroizing<String>,
        model: String,
        platform: Option<&'static str>,
        line: Line,
    },
    Undo,
    Commit(Box<profiles::Prepared>),
    Restore(Box<profiles::Restore>),
    Inspect,
}

enum Receipt {
    AddedDesktop(Tool, xingmang_desktop_install::first_install::Outcome),
    CliVersion(distribution::cli_versions::Report),
    LocalDesktop(Tool, inventory::Installed),
    Package(Tool, official::Receipt),
    Version(Tool, desktop::Info),
    Running(distribution::launch::Session, bool),
    Verified(&'static str),
    EditNotes(Box<profiles::instructions::Editor>),
    Installed(Completion, Channel, Option<Channel>),
    Completed(install::Done),
    Removed(distribution::RemovalOutcome),
    Pending(Pending),
    Status(Summary, &'static str),
    Returned(Summary, &'static str),
}

impl Work {
    fn activity(&self) -> Activity {
        match self {
            Work::ReviewLaunch(_) | Work::PrepareStarter(_) => Activity::Project,
            Work::ConfirmStarter(_) => Activity::CreateProject,
            Work::Launch(_) => Activity::Launch,
            Work::LocalDesktop => Activity::LocalDesktop,
            Work::Package => Activity::Package,
            Work::AddDesktop(_) => Activity::AddDesktop,
            Work::CliVersion | Work::DesktopVersion => Activity::DesktopVersion,
            Work::OpenNotes | Work::ReviewNotes(..) | Work::PreviewOfficial => Activity::Preview,
            Work::SaveNotes(..) => Activity::Commit,
            Work::Return(..) => Activity::Commit,
            Work::PlatformCheck(..) | Work::Query(_) => Activity::Query,
            Work::PlatformSave(..) => Activity::Commit,
            Work::Choose(_) => Activity::Commit,
            Work::Install(_) => Activity::Install,
            Work::Associate(_) => Activity::Associate,
            Work::Check => Activity::Check,
            Work::ReviewRemoval => Activity::RemovePreview,
            Work::Remove(_) => Activity::Remove,
            Work::Prepare { .. } | Work::Undo => Activity::Preview,
            Work::Commit(_) | Work::Restore(_) => Activity::Commit,
            Work::Inspect => Activity::Inspect,
        }
    }
    fn perform(
        self,
        root: &Path,
        tool: Tool,
        international: bool,
        stop: &AtomicBool,
        stats: &Mutex<Stage>,
        package: &Mutex<official::Stage>,
    ) -> Result<Receipt> {
        if stop.load(Ordering::Relaxed) {
            return Err("操作已取消。");
        }
        if matches!(self, Self::Package) && cfg!(feature = "ui-tests") {
            return Err("界面测试不会下载桌面安装包。");
        }
        if matches!(self, Self::Inspect) && !root.try_exists().map_err(|_| ROOT_ERROR)? {
            return Ok(Receipt::Status(
                Summary::default(),
                "预览区还没有配置文件。",
            ));
        }
        if matches!(
            self,
            Work::ReviewLaunch(_)
                | Work::PrepareStarter(_)
                | Work::ConfirmStarter(_)
                | Work::Launch(_)
        ) {
            xingmang_storage::tools::check_directory(root)
                .map_err(|_| "请先在独立预览区安装工具。")?;
        } else if !matches!(
            self,
            Work::CliVersion | Work::LocalDesktop | Work::DesktopVersion | Work::PlatformCheck(..)
        ) {
            xingmang_storage::tools::ensure_private(root)?;
        }
        let profile = if tool == Tool::WorkBuddy && international {
            profiles::Destination::international_workbuddy()
        } else {
            tool.into()
        };
        match self {
            Work::CliVersion => {
                if cfg!(feature = "ui-tests") {
                    return Err("界面演练不访问厂商服务。");
                }
                distribution::cli_versions::check_preview(root, tool, stop).map(Receipt::CliVersion)
            }
            Work::LocalDesktop => {
                if cfg!(feature = "ui-tests") {
                    return Err("界面测试不会查询本机应用。");
                }
                inventory::probe(tool, stop).map(|r| Receipt::LocalDesktop(tool, r))
            }
            Work::AddDesktop(job) => job.run(root, tool, stop, package),
            Work::Package => official::verify(tool, root, stop, |next| {
                if let Ok(mut current) = package.lock() {
                    *current = next;
                }
            })
            .map(|r| Receipt::Package(tool, r)),
            Work::DesktopVersion => {
                if cfg!(feature = "ui-tests") {
                    return Err("界面测试不查询厂商服务。");
                }
                desktop::query(tool, stop).map(|info| Receipt::Version(tool, info))
            }
            Work::PlatformCheck(client, key, online) => {
                if !matches!(tool, Tool::Codex | Tool::CodexDesktop) {
                    return Err("仅支持 Codex 工具。");
                }
                let menu = client.check_deepseek(root, &key).map_err(|msg| {
                    if online {
                        msg
                    } else {
                        "请点「填入示例」后演练。此版本不验证真实密钥。"
                    }
                })?;
                if stop.load(Ordering::Acquire) {
                    return Err("操作已取消。");
                }
                Ok(Receipt::Verified(if !online {
                    "已通过离线演练，没有联系 DeepSeek 或修改文件。"
                } else if menu.is_empty() {
                    "DeepSeek 已确认密钥，列表中未发现内置型号。未写入配置。"
                } else if menu.len() == 2 {
                    "DeepSeek 密钥验证通过，两款内置型号均在列表中。未写入配置。"
                } else if menu[0] == profiles::deepseek::DEFAULT_MODEL {
                    "DeepSeek 密钥验证通过，列表中含 deepseek-flash。未写入配置。"
                } else {
                    "DeepSeek 密钥验证通过，列表中含 deepseek-v4-pro。未写入配置。"
                }))
            }
            Work::PlatformSave(client, plan, stamp) => client
                .save_deepseek(*plan, || {
                    stamp.strong_count() > 0 && !stop.load(Ordering::Acquire)
                })
                .map(|s| Receipt::Status(s, "已重新验证 DeepSeek 密钥，配置写入后回读一致。")),
            Work::OpenNotes => profiles::instructions::Editor::open(root)
                .map(Box::new)
                .map(Receipt::EditNotes),
            Work::ReviewNotes(editor, value) => editor
                .review(&value)
                .map(Box::new)
                .map(Pending::NoteReview)
                .map(Receipt::Pending),
            Work::SaveNotes(plan) => plan
                .apply()
                .map(Box::new)
                .map(Pending::NoteResults)
                .map(Receipt::Pending),
            Work::PreviewOfficial => profiles::official::prepare(root, tool)
                .map(Box::new)
                .map(Pending::Return)
                .map(Receipt::Pending),
            Work::Return(plan) => {
                let note = if plan.shared_gateway() {
                    "已撤回 Antigravity 两张卡共用的预览网关和型号。请在工具内自行登录 Google。"
                } else {
                    "已恢复接入前的来源或默认设置。请重开工具，按需要完成官方登录。"
                };
                plan.apply().map(|s| Receipt::Returned(s, note))
            }
            Work::PrepareStarter(item) => item.prepare_starter(root, tool, stop),
            Work::ConfirmStarter(item) => item.create(root, tool, stop),
            Work::ReviewLaunch(item) => item.review(root, tool, stop),
            Work::Launch(item) => item.run(root, tool, stop),
            Work::Query(q) => q.run(root, tool, stop),
            Work::Choose(choice) => choice.apply(stop),
            Work::Install(job) => job.run(root, tool, stop, stats),
            Work::Associate(j) => j.run(root, tool, stop),
            Work::Check => {
                let channel = distribution::active_channel(root, tool, stop)?
                    .ok_or("未找到这个工具的完整已验证版本。")?;
                let done = distribution::check_for(root, tool, channel, stop)?;
                let previous = distribution::rollback_channel(root, tool, channel, stop)?;
                Ok(Receipt::Installed(done, channel, previous))
            }
            Work::ReviewRemoval => {
                let channel = distribution::active_channel(root, tool, stop)?
                    .ok_or("未找到可安全移除的版本，已保留所有文件。")?;
                distribution::preview_removal_for(root, tool, channel, stop)
                    .map(|item| Receipt::Pending(Pending::Remove(Box::new(item))))
            }
            Work::Remove(item) => item.apply(stop).map(Receipt::Removed),
            Work::Prepare {
                key,
                model,
                line,
                platform,
            } => {
                let name = model.trim();
                let plan = if let Some(selected) = platform {
                    if !matches!(tool, Tool::Codex | Tool::CodexDesktop) {
                        return Err("仅 Codex 支持这个来源。");
                    }
                    profiles::deepseek::prepare(root, &key, Some(selected))
                } else {
                    profiles::prepare(
                        root,
                        profile,
                        realm(),
                        line,
                        &key,
                        (!name.is_empty()).then_some(name),
                    )
                };
                plan.map(Box::new).map(Pending::Write).map(Receipt::Pending)
            }
            Work::Undo => profiles::prepare_restore(root, profile)
                .map(Box::new)
                .map(Pending::Restore)
                .map(Receipt::Pending),
            Work::Commit(item) => item
                .apply()
                .map(|s| Receipt::Status(s, "配置已写入并回读一致，未联网验证模型或密钥。")),
            Work::Restore(item) => item
                .apply()
                .map(|s| Receipt::Status(s, "已还原上一次配置。再次恢复可撤销本次操作。")),
            Work::Inspect => profiles::inspect(root, profile).map(|s| {
                Receipt::Status(
                    s,
                    if s.has_main {
                        "已检查预览目录中的配置和备份。"
                    } else {
                        "尚无主配置文件。"
                    },
                )
            }),
        }
    }
}

impl Desk {
    fn desktop_action(&self, cx: &App) -> Option<desktop::Overview> {
        let m = &self.manager;
        if m.busy()
            || m.confirming()
            || m.composing(cx)
            || self.nav.page() != Page::Manage
            || !self.tools.contains(&m.tool)
        {
            return None;
        }
        desktop::current(m.tool)
    }

    fn probe_desktop(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.desktop_action(cx).is_none() {
            return;
        }
        self.manager.installed_desktop = None;
        self.work_on_tool(Work::LocalDesktop, w, cx);
    }

    fn request_package(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.desktop_action(cx).is_none() {
            return;
        }
        let m = &mut self.manager;
        m.pending = Some(Pending::CheckPackage(m.tool));
        self.scrolls[Page::Manage as usize].scroll_to_item(0);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn cancel_package(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(job) = &self.manager.active
            && matches!(job.status, Activity::Package | Activity::AddDesktop)
            && job.package.lock().is_ok_and(|s| {
                !matches!(
                    *s,
                    official::Stage::Cleaning | official::Stage::Outdated { .. }
                )
            })
        {
            if job.status == Activity::AddDesktop {
                job.handoff.cancel(&job.cancel);
            } else {
                job.cancel.store(true, Ordering::Release);
            }
            cx.notify();
        }
    }

    fn request_cli_version(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let m = &mut self.manager;
        if self.nav.page() != Page::Manage
            || m.busy()
            || m.composing(cx)
            || m.confirming()
            || !TOOLS_MANAGED.contains(&m.tool)
        {
            return;
        }
        m.cli_version = None;
        self.work_on_tool(Work::CliVersion, w, cx);
    }

    fn query_desktop_version(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.desktop_action(cx).is_some_and(|p| p.can_query) {
            return;
        }
        self.manager.desktop_version = None;
        self.manager.verified = None;
        self.work_on_tool(Work::DesktopVersion, w, cx);
    }

    pub(super) fn choose_manager_tool(
        &mut self,
        tool: Tool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !managed(tool) || self.manager.composing(cx) {
            return;
        }
        if self.manager.busy() {
            self.notice = Some("当前工具正在处理，请等它完成后再切换。");
            cx.notify();
            return;
        }
        self.manager.leave(w, cx);
        self.manager.tool = tool;
        self.manager.mode = self.manager.default_mode();
        self.manager.channel = Channel::Recommended;
        self.manager.last_source = None;
        self.manager.international = false;
        self.manager.summary = None;
        self.manager.status = None;
        self.manager.line = Line::preferred(realm());
        self.scrolls[Page::Manage as usize].scroll_to_item(0);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn dismiss_tool(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.manager.pending = None;
        self.manager.status = None;
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn finish_tool(
        &mut self,
        tag: u64,
        out: Result<Receipt>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = &mut self.manager;
        if tag != m.serial || m.active.is_none() {
            return;
        }
        let job = m.active.take().expect("active work");
        if job.status == Activity::AddDesktop {
            m.installed_desktop = None;
            m.verified = None;
            m.desktop_version = None;
        }
        match out {
            Err(error) => {
                if matches!(
                    job.status,
                    Activity::Check | Activity::Install | Activity::Remove
                ) {
                    m.reversion = None;
                    m.finished.retain(|(tool, _)| *tool != m.tool);
                }
                if job.status == Activity::Commit {
                    m.summary = None;
                }
                let cancelled = matches!(
                    (job.status, error),
                    (Activity::Package, official::CANCELLED)
                        | (
                            Activity::AddDesktop,
                            xingmang_desktop_install::first_install::CANCELLED
                        )
                        | (Activity::LocalDesktop, inventory::CANCELLED)
                );
                m.mark(error, !cancelled);
            }
            Ok(Receipt::AddedDesktop(tool, outcome)) => {
                if job.status == Activity::AddDesktop && tool == m.tool && job.handoff.sealed() {
                    m.installed_desktop = Some((tool, outcome.installed));
                    if outcome.cleanup_pending {
                        m.mark("安装已完成，临时文件未清理完。无需重复安装。", true);
                    } else {
                        m.mark(
                            "安装完成，已复检本机版本。尚未向桌面应用写入账号配置。",
                            false,
                        );
                    }
                } else {
                    m.mark("无法确认安装结果，请重新检测本机。", true);
                }
            }
            Ok(Receipt::Running(session, fresh)) => {
                let tool = m.tool;
                m.first.opened(tool, fresh, &job.stamp);
                self.wait_terminal(tool, session, w, cx);
                cx.notify();
                return;
            }
            Ok(Receipt::CliVersion(report)) => {
                if job.status == Activity::DesktopVersion
                    && report.tool == m.tool
                    && !job.cancel.load(Ordering::Acquire)
                {
                    m.cli_version = Some(report);
                } else {
                    m.mark("已取消本次查新。", false);
                }
            }
            Ok(Receipt::LocalDesktop(tool, result)) => {
                if job.status == Activity::LocalDesktop
                    && tool == m.tool
                    && !job.cancel.load(Ordering::Acquire)
                {
                    m.installed_desktop = Some((tool, result));
                } else {
                    m.mark(inventory::CANCELLED, false);
                }
            }
            Ok(Receipt::Package(tool, receipt)) => {
                if job.status == Activity::Package
                    && tool == m.tool
                    && !job.cancel.load(Ordering::Acquire)
                {
                    if m.desktop_version
                        .as_ref()
                        .is_some_and(|(t, v)| *t == tool && v.version != receipt.version)
                    {
                        m.desktop_version = None;
                    }
                    m.verified = Some((tool, receipt));
                } else {
                    m.mark(official::CANCELLED, false);
                }
            }
            Ok(Receipt::Version(tool, info)) => {
                if tool == m.tool
                    && job.status == Activity::DesktopVersion
                    && !job.cancel.load(Ordering::Acquire)
                {
                    m.desktop_version = Some((tool, info));
                } else {
                    m.mark("已取消查询。", false);
                }
            }
            Ok(Receipt::Verified(result)) => m.mark(result, false),
            Ok(Receipt::EditNotes(editor)) => {
                if self.nav.page() == Page::Manage {
                    m.pending = Some(Pending::Notes(Box::new(instructions::Form::new(
                        editor, w, cx,
                    ))));
                }
            }
            Ok(Receipt::Pending(Pending::Write(item))) if item.unchanged() => {
                m.summary = Some(item.before());
                m.mark("与现有配置一致，没有写入，原备份保持不变。", false);
            }
            Ok(Receipt::Pending(p)) => {
                if self.nav.page() == Page::Manage {
                    m.pending = Some(p);
                    self.scrolls[Page::Manage as usize].scroll_to_item(0);
                }
            }
            Ok(Receipt::Completed(done)) => {
                if done.first {
                    m.first
                        .installed(m.tool, &job.stamp, self.account.connected());
                } else if done.note.is_some_and(|(_, error)| error) {
                    m.first.forget(m.tool);
                }
                m.finished.retain(|(tool, _)| *tool != m.tool);
                m.finished.push((m.tool, done.completion));
                m.channel = done.channel;
                m.reversion = done.revert.map(|ch| (done.channel, ch));
                m.last_source = done.origin;
                m.summary = done.summary;
                let (msg, bad) = done.note.unwrap_or(match done.completion {
                    Completion::AlreadyInstalled => ("当前版本已通过复检，无需重复安装。", false),
                    Completion::Repaired => ("已核验并启用新副本，旧副本已保留。", false),
                    _ => ("程序已装入预览区并通过复检，配置保持不变。", false),
                });
                m.mark(msg, bad);
            }
            Ok(Receipt::Removed(outcome)) => {
                m.first.forget(m.tool);
                m.finished.retain(|(tool, _)| *tool != m.tool);
                m.last_source = None;
                m.reversion = None;
                match outcome {
                    distribution::RemovalOutcome::Removed => {
                        m.mark("预览区当前程序已移除，配置和备份已保留。", false)
                    }
                    distribution::RemovalOutcome::Residual { .. } => {
                        m.mark("已停用，仍有文件未能移除。配置和备份已保留。", true)
                    }
                }
            }
            Ok(Receipt::Installed(done, channel, previous)) => {
                m.reversion = previous.map(|ch| (channel, ch));
                m.channel = channel;
                m.finished.retain(|(tool, _)| *tool != m.tool);
                m.finished.push((m.tool, done));
                m.mark(
                    match done {
                        Completion::Installed => "已装入独立预览区，版本复检通过。",
                        Completion::AlreadyInstalled => "当前版本已通过复检，无需重复安装。",
                        Completion::Repaired => "新副本验证通过，旧副本已保留。",
                        Completion::Checked if cfg!(target_os = "linux") => {
                            "文件摘要、程序架构与版本一致。"
                        }
                        Completion::Checked => "文件、发布者签名与程序版本一致。",
                    },
                    false,
                );
            }
            Ok(Receipt::Returned(summary, note)) => {
                m.first.forget(m.tool);
                let target = m.tool.into();
                if !m.returned.contains(&target) {
                    m.returned.push(target);
                }
                m.mode = ProfileMode::Original;
                m.fields = Fields::new(w, cx);
                m.summary = Some(summary);
                m.mark(note, false);
            }
            Ok(Receipt::Status(summary, note)) => {
                if job.status == Activity::Commit {
                    m.first.forget(m.tool);
                    m.returned.retain(|t| *t != m.tool.into());
                    if m.mode == ProfileMode::Original {
                        m.mode = ProfileMode::Account;
                    }
                }
                m.summary = Some(summary);
                m.mark(note, false);
            }
        }
        if self.nav.page() == Page::Manage {
            self.scrolls[Page::Manage as usize].scroll_to_item(0);
        } else {
            self.notice = Some("工具操作已结束，可前往安装与配置页查看结果。");
        }
        cx.notify();
    }

    fn work_on_tool(&mut self, job: Work, w: &mut Window, cx: &mut Context<Self>) {
        if self.manager.busy() || self.manager.composing(cx) || self.nav.page() != Page::Manage {
            return;
        }
        let Some(root) = self.manager.root.clone() else {
            self.manager.mark(ROOT_ERROR, true);
            cx.notify();
            return;
        };
        let activity = job.activity();
        if self.manager.blocks_running(activity) {
            self.manager.mark(launch::RUNNING, true);
            cx.notify();
            return;
        }
        let tag = self.manager.start(activity);
        let live = self.manager.active.as_mut().unwrap();
        live.stamp = self.account.profile_stamp();
        if let Work::AddDesktop(item) = &job {
            live.handoff = Arc::clone(&item.gate);
        }
        live.local = matches!(&job, Work::Install(job) if job.path.is_some());
        let cancel = Arc::clone(&live.cancel);
        let stage = Arc::clone(&live.progress);
        let package = Arc::clone(&live.package);
        let tool = self.manager.tool;
        let international = self.manager.international;
        w.focus(&self.focus, cx);
        self.scrolls[Page::Manage as usize].scroll_to_item(0);
        if matches!(
            activity,
            Activity::Install | Activity::Package | Activity::AddDesktop
        ) {
            cx.spawn_in(w, async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    let refresh = this.update_in(cx, |s, _, c| {
                        let active = s.manager.serial == tag && s.manager.busy();
                        if active && s.nav.page() == Page::Manage {
                            c.notify();
                        }
                        active
                    });
                    if !matches!(refresh, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.spawn_in(w, async move |this, cx| {
            let out =
                cx.background_executor()
                    .spawn(async move {
                        job.perform(&root, tool, international, &cancel, &stage, &package)
                    })
                    .await;
            let _ = this.update_in(cx, |s, w, c| s.finish_tool(tag, out, w, c));
        })
        .detach();
        cx.notify();
    }
    fn open_sources(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.nav.page() != Page::Manage
            || self.manager.busy()
            || self.manager.confirming()
            || self.manager.composing(cx)
        {
            return;
        }
        self.manager.pending = Some(Pending::Source);
        self.scrolls[Page::Manage as usize].scroll_to_item(0);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn source_action(
        &mut self,
        action: source_menu::Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use source_menu::Action;
        if self.nav.page() != Page::Manage
            || self.manager.busy()
            || self.manager.composing(cx)
            || !matches!(self.manager.pending, Some(Pending::Source))
            || !source_menu::allowed(self.manager.tool, action)
        {
            return;
        }
        self.dismiss_tool(w, cx);
        match action {
            Action::Account => self.select_profile_mode(ProfileMode::Account, w, cx),
            Action::Manual => self.select_profile_mode(ProfileMode::Manual, w, cx),
            Action::DeepSeek => self.select_profile_mode(
                ProfileMode::DeepSeek(profiles::deepseek::DEFAULT_MODEL),
                w,
                cx,
            ),
            Action::Official if self.manager.default_mode() == ProfileMode::Original => {
                self.select_profile_mode(ProfileMode::Original, w, cx)
            }
            Action::Official => self.work_on_tool(Work::PreviewOfficial, w, cx),
            Action::More => {
                self.manager
                    .mark("可在下方调整线路、密钥和型号，预览后再确认写入。", false);
                cx.notify();
            }
        }
    }

    fn select_profile_mode(&mut self, mode: ProfileMode, w: &mut Window, cx: &mut Context<Self>) {
        let m = &mut self.manager;
        if m.busy() || m.composing(cx) || m.confirming() {
            return;
        }
        if mode.platform().is_some() && !matches!(m.tool, Tool::Codex | Tool::CodexDesktop) {
            return;
        }
        if mode == m.mode {
            return;
        }
        // Only two model choices inside the very same provider may share
        // the masked input. Never carry a key across credential sources.
        if m.mode.platform().is_none() || mode.platform().is_none() {
            m.fields = Fields::new(w, cx);
        }
        m.mode = mode;
        m.status = None;
        cx.notify()
    }
    fn request_association(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.manager.busy()
            || self.manager.composing(cx)
            || self.manager.confirming()
            || !TOOLS_MANAGED.contains(&self.manager.tool)
        {
            return;
        }
        let Some((session, account_generation, online)) = self.account.installation() else {
            self.require_install_login(w, cx);
            return;
        };
        let m = &mut self.manager;
        m.status = None;
        let line = if realm() == Realm::Legacy {
            session.line()
        } else {
            m.line
        };
        m.pending = Some(Pending::Associate(Box::new(install::Association {
            session,
            account_generation,
            generation: m.serial.wrapping_add(1),
            online,
            line,
        })));
        self.scrolls[Page::Manage as usize].scroll_to_item(0);
        w.focus(&self.focus, cx);
        cx.notify();
    }
    fn check_platform(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.manager.busy()
            || self.manager.composing(cx)
            || self.manager.confirming()
            || self.manager.mode.platform().is_none()
        {
            return;
        }
        let key = Zeroizing::new(self.manager.fields.key.read(cx).value().to_string());
        self.work_on_tool(
            Work::PlatformCheck(self.account.tool_client(), key, self.account.connected()),
            w,
            cx,
        );
    }
    fn preview_profile(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.manager.busy() || self.manager.composing(cx) || self.manager.confirming() {
            return;
        }
        if self.account.connected()
            && self.manager.mode == ProfileMode::Manual
            && picker::supported(self.manager.tool)
        {
            self.open_choices(w, cx);
            return;
        }
        if self.account.connected()
            && !self.manager.mode.manual()
            && TOOLS_MANAGED.contains(&self.manager.tool)
        {
            self.request_association(w, cx);
            return;
        }
        if self.account.connected() && !self.manager.mode.manual() {
            self.manager.status =
                Some(("请先选择手动填写。当前客户端尚未接通账号自动配置。", true));
            cx.notify();
            return;
        }
        let m = &mut self.manager;
        let key = Zeroizing::new(if m.mode.manual() {
            m.fields.key.read(cx).value().to_string()
        } else {
            TRIAL.into()
        });
        let mut model = m.fields.model.read(cx).value().to_string();
        if !m.mode.manual()
            && matches!(m.tool, Tool::AntigravityCli | Tool::AntigravityDesktop)
            && model.trim().is_empty()
        {
            model = "gemini-4-neon".into();
        }
        let line = m.line;
        // Replace the masked entity too, so Undo cannot recall the old key.
        m.fields = Fields::new(w, cx);
        let platform = m.mode.platform();
        self.work_on_tool(
            Work::Prepare {
                key,
                model,
                line,
                platform,
            },
            w,
            cx,
        );
    }
    fn approve_tool(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.manager.busy() || self.manager.composing(cx) {
            return;
        }
        let Some(choice) = self.manager.pending.take() else {
            return;
        };
        let job = match choice {
            Pending::AddDesktop(item) => {
                let Some(job) = self.prepare_desktop_add(*item, cx) else {
                    self.manager
                        .mark("账号或安装状态已变化，请重新检测并验证安装包。", true);
                    cx.notify();
                    return;
                };
                job
            }
            Pending::CheckPackage(t) => {
                if t != self.manager.tool || self.desktop_action(cx).is_none() {
                    self.dismiss_tool(w, cx);
                    return;
                }
                self.manager.verified = None;
                Work::Package
            }
            Pending::Starter(item) => Work::ConfirmStarter(item),
            item @ (Pending::Source | Pending::Location(_)) => {
                self.manager.pending = Some(item);
                return;
            }
            Pending::Notes(mut f) => match f.submit(cx) {
                Ok(text) => f.review(text),
                Err(msg) => {
                    f.error = Some(msg);
                    self.manager.pending = Some(Pending::Notes(f));
                    cx.notify();
                    return;
                }
            },
            Pending::NoteReview(plan) => Work::SaveNotes(plan),
            Pending::Launch(item) => Work::Launch(item),
            Pending::Answer(_) | Pending::NoteResults(_) => {
                self.dismiss_tool(w, cx);
                return;
            }
            selection @ (Pending::Install(_) | Pending::Revert(..)) => {
                let (source, previous, channel) = match selection {
                    Pending::Install(source) => (source, None, self.manager.channel),
                    Pending::Revert(from, to) if self.manager.reversion == Some((from, to)) => {
                        #[cfg(feature = "ui-tests")]
                        let archive = proof::rollback_fixture(self.manager.tool, to);
                        #[cfg(not(feature = "ui-tests"))]
                        let archive = None;
                        (archive, Some(from), to)
                    }
                    _ => return,
                };
                let rollback = previous.is_some();
                let Some((session, account_generation, online)) = self.account.installation()
                else {
                    self.require_install_login(w, cx);
                    return;
                };
                let m = &self.manager;
                let line = if realm() == Realm::Legacy {
                    session.line()
                } else {
                    m.line
                };
                Work::Install(Box::new(install::Job {
                    managed_npm: !rollback
                        && source.is_none()
                        && m.managed_npm
                        && distribution::package_for(m.tool, channel)
                            .is_ok_and(|pkg| pkg.managed_npm),
                    path: source,
                    session,
                    account_generation,
                    generation: m.serial.wrapping_add(1),
                    online,
                    order: m.order,
                    channel,
                    previous,
                    rollback,
                    line,
                    auto: !rollback && m.associate_on_install(),
                }))
            }
            Pending::Picker(dialog) => {
                self.manager.pending = Some(Pending::Picker(dialog));
                return;
            }
            Pending::Choose(choice) => Work::Choose(choice),
            Pending::Return(plan) => Work::Return(plan),
            Pending::Switch(task) => Work::Install(task),
            Pending::Associate(job) => Work::Associate(job),
            Pending::Remove(item) => Work::Remove(item),
            Pending::Write(item)
                if self.manager.mode.platform().is_some() && self.account.connected() =>
            {
                if self.account.busy {
                    self.manager.mark("账号正在更新，请稍后重新预览。", true);
                    cx.notify();
                    return;
                }
                Work::PlatformSave(
                    self.account.tool_client(),
                    item,
                    self.account.profile_stamp(),
                )
            }
            Pending::Write(item) => Work::Commit(item),
            Pending::Restore(item) => Work::Restore(item),
        };
        self.work_on_tool(job, w, cx);
    }
    fn require_install_login(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.account.profile().is_some() && !self.account.busy {
            return false;
        }
        self.visit(Page::Account, w, cx);
        self.notice = Some(if self.account.connected() {
            "安装前请先登录当前站点。"
        } else {
            "安装前请先登录示例账号，登录后回到安装与配置页。"
        });
        cx.notify();
        true
    }
    fn request_official(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.manager.busy() || self.manager.confirming() || self.manager.composing(cx) {
            return;
        }
        if self.require_install_login(w, cx) {
            return;
        }
        self.manager.status = None;
        self.manager.pending = Some(Pending::Install(None));
        w.focus(&self.focus, cx);
        self.scrolls[Page::Manage as usize].scroll_to_item(0);
        cx.notify();
    }
    fn pick_tool_archive(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.manager.busy() || self.manager.confirming() || self.manager.composing(cx) {
            return;
        }
        if self.require_install_login(w, cx) {
            return;
        }
        let tag = self.manager.start(Activity::Pick);
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择与所列版本一致的官方安装包".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let answer = picker.await;
            let _ = this.update_in(cx, |s, _, c| {
                let m = &mut s.manager;
                if m.serial != tag || s.nav.page() != Page::Manage {
                    return;
                }
                m.active = None;
                match answer {
                    Ok(Ok(Some(mut paths))) if paths.len() == 1 => {
                        m.pending = Some(Pending::Install(paths.pop()))
                    }
                    Ok(Ok(None)) => {}
                    Ok(Ok(Some(paths))) if paths.is_empty() => {}
                    _ => m.mark("未能选择单个文件，请重试。", true),
                }
                s.scrolls[Page::Manage as usize].scroll_to_item(0);
                c.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
