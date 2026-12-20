//! Isolated native CLI preview. All file and network work is explicit.
mod install;
#[cfg(feature = "ui-tests")]
pub(super) mod proof;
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
    Some(base.join(if cfg!(windows) {
        "XingmangRust-Tools-v1"
    } else {
        ".xingmang-rust-tools-v1"
    }))
}
#[cfg(feature = "ui-tests")]
fn default_path() -> Option<PathBuf> {
    None
}

enum Pending {
    Install(Option<PathBuf>),
    Switch(Box<install::Job>),
    Remove(Box<distribution::Removal>),
    Write(Box<profiles::Prepared>),
    Restore(Box<profiles::Restore>),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Activity {
    Pick,
    Remove,
    RemovePreview,
    Install,
    Check,
    Preview,
    Commit,
    Inspect,
}
struct Active {
    local: bool,
    status: Activity,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<Stage>>,
}

struct Fields {
    key: Entity<InputState>,
    model: Entity<InputState>,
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
        Self { key, model }
    }
}

pub(super) struct Manager {
    tool: Tool,
    root: Option<PathBuf>,
    fields: Fields,
    line: Line,
    order: Order,
    channel: Channel,
    last_source: Option<distribution::Origin>,
    manual: bool,
    international: bool,
    finished: Vec<(Tool, Completion)>,
    summary: Option<Summary>,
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
            channel: Channel::Recommended,
            last_source: None,
            manual: false,
            international: false,
            finished: Vec::new(),
            summary: None,
            active: None,
            pending: None,
            status: None,
            serial: 0,
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.active.is_some()
    }
    pub(super) fn confirming(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.fields.key.read(cx).is_composing() || self.fields.model.read(cx).is_composing()
    }
    pub(super) fn editing(&self, w: &Window, cx: &App) -> bool {
        self.fields.key.read(cx).focus_handle(cx).is_focused(w)
            || self.fields.model.read(cx).focus_handle(cx).is_focused(w)
    }
    pub(super) fn leave(&mut self, w: &mut Window, cx: &mut Context<Desk>) {
        self.fields = Fields::new(w, cx);
        self.manual = false;
        self.pending = None;
        if matches!(
            self.active.as_ref().map(|a| a.status),
            Some(Activity::Preview | Activity::Pick | Activity::Inspect | Activity::RemovePreview)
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
        self.active = Some(Active {
            local: false,
            status: activity,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(Mutex::new(Stage::Preparing)),
        });
        self.pending = None;
        self.status = None;
        self.serial
    }
}

enum Work {
    Install(Box<install::Job>),
    ReviewRemoval,
    Remove(Box<distribution::Removal>),
    Check,
    Prepare {
        key: Zeroizing<String>,
        model: String,
        line: Line,
    },
    Undo,
    Commit(Box<profiles::Prepared>),
    Restore(Box<profiles::Restore>),
    Inspect,
}

enum Receipt {
    Installed(Completion, Channel),
    Completed(install::Done),
    Removed(distribution::RemovalOutcome),
    Pending(Pending),
    Status(Summary, &'static str),
}

impl Work {
    fn activity(&self) -> Activity {
        match self {
            Work::Install(_) => Activity::Install,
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
    ) -> Result<Receipt> {
        if stop.load(Ordering::Relaxed) {
            return Err("操作已取消。");
        }
        if matches!(self, Self::Inspect) && !root.try_exists().map_err(|_| ROOT_ERROR)? {
            return Ok(Receipt::Status(
                Summary::default(),
                "预览区还没有配置文件。",
            ));
        }
        xingmang_storage::tools::ensure_private(root)?;
        let profile = if tool == Tool::WorkBuddy && international {
            profiles::Destination::international_workbuddy()
        } else {
            tool.into()
        };
        match self {
            Work::Install(job) => job.run(root, tool, stop, stats),
            Work::Check => {
                let channel = distribution::active_channel(root, tool, stop)?
                    .ok_or("未找到这个工具的完整已验证版本。")?;
                distribution::check_for(root, tool, channel, stop)
                    .map(|done| Receipt::Installed(done, channel))
            }
            Work::ReviewRemoval => {
                let channel = distribution::active_channel(root, tool, stop)?
                    .ok_or("未找到可安全移除的版本，已保留所有文件。")?;
                distribution::preview_removal_for(root, tool, channel, stop)
                    .map(|item| Receipt::Pending(Pending::Remove(Box::new(item))))
            }
            Work::Remove(item) => item.apply(stop).map(Receipt::Removed),
            Work::Prepare { key, model, line } => {
                let name = model.trim();
                profiles::prepare(
                    root,
                    profile,
                    realm(),
                    line,
                    &key,
                    (!name.is_empty()).then_some(name),
                )
                .map(Box::new)
                .map(Pending::Write)
                .map(Receipt::Pending)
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

    fn finish_tool(&mut self, tag: u64, out: Result<Receipt>, cx: &mut Context<Self>) {
        let m = &mut self.manager;
        if tag != m.serial || m.active.is_none() {
            return;
        }
        let job = m.active.take().expect("active work");
        match out {
            Err(error) => {
                if matches!(job.status, Activity::Check | Activity::Install) {
                    m.finished.retain(|(tool, _)| *tool != m.tool);
                }
                if job.status == Activity::Commit {
                    m.summary = None;
                }
                m.mark(error, true);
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
                m.finished.retain(|(tool, _)| *tool != m.tool);
                m.finished.push((m.tool, done.completion));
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
                m.finished.retain(|(tool, _)| *tool != m.tool);
                m.last_source = None;
                match outcome {
                    distribution::RemovalOutcome::Removed => {
                        m.mark("预览区当前程序已移除，配置和备份已保留。", false)
                    }
                    distribution::RemovalOutcome::Residual { .. } => {
                        m.mark("已停用，仍有文件未能移除。配置和备份已保留。", true)
                    }
                }
            }
            Ok(Receipt::Installed(done, channel)) => {
                m.channel = channel;
                m.finished.retain(|(tool, _)| *tool != m.tool);
                m.finished.push((m.tool, done));
                m.mark(
                    match done {
                        Completion::Installed => "已装入独立预览区，版本复检通过。",
                        Completion::AlreadyInstalled => "当前版本已通过复检，无需重复安装。",
                        Completion::Repaired => "新副本验证通过，旧副本已保留。",
                        Completion::Checked => "文件、发布者签名与程序版本一致。",
                    },
                    false,
                );
            }
            Ok(Receipt::Status(summary, note)) => {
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
        let tag = self.manager.start(activity);
        let live = self.manager.active.as_mut().unwrap();
        live.local = matches!(&job, Work::Install(job) if job.path.is_some());
        let cancel = Arc::clone(&live.cancel);
        let stage = Arc::clone(&live.progress);
        let tool = self.manager.tool;
        let international = self.manager.international;
        w.focus(&self.focus, cx);
        self.scrolls[Page::Manage as usize].scroll_to_item(0);
        if activity == Activity::Install {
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
            let out = cx
                .background_executor()
                .spawn(async move { job.perform(&root, tool, international, &cancel, &stage) })
                .await;
            let _ = this.update_in(cx, |s, _, c| s.finish_tool(tag, out, c));
        })
        .detach();
        cx.notify();
    }
    fn preview_profile(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.manager.busy() || self.manager.composing(cx) || self.manager.confirming() {
            return;
        }
        let m = &mut self.manager;
        let key = Zeroizing::new(if m.manual {
            m.fields.key.read(cx).value().to_string()
        } else {
            TRIAL.into()
        });
        let mut model = m.fields.model.read(cx).value().to_string();
        if !m.manual
            && matches!(m.tool, Tool::AntigravityCli | Tool::AntigravityDesktop)
            && model.trim().is_empty()
        {
            model = "gemini-4-neon".into();
        }
        let line = m.line;
        // Replace the masked entity too, so Undo cannot recall the old key.
        m.fields = Fields::new(w, cx);
        self.work_on_tool(Work::Prepare { key, model, line }, w, cx);
    }
    fn approve_tool(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.manager.busy() || self.manager.composing(cx) {
            return;
        }
        let Some(choice) = self.manager.pending.take() else {
            return;
        };
        let job = match choice {
            Pending::Install(source) => {
                let Some((session, account_generation, online)) = self.account.installation()
                else {
                    self.require_install_login(w, cx);
                    return;
                };
                let m = &self.manager;
                Work::Install(Box::new(install::Job {
                    path: source,
                    session,
                    account_generation,
                    generation: m.serial.wrapping_add(1),
                    online,
                    order: m.order,
                    channel: m.channel,
                    previous: None,
                    line: m.line,
                    auto: !m.manual && !online,
                }))
            }
            Pending::Switch(task) => Work::Install(task),
            Pending::Remove(item) => Work::Remove(item),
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
