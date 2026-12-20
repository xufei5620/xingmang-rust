//! Explicit second step for launching a verified install. Keep the example
//! route and the signed-in route disjoint, even on reconnect or a stale picker.
use super::*;
use distribution::launch::{self as terminal, Session};
use profiles::{
    project::{self, Presence},
    workspace_plan::{self as plan, History, Mode, Step, Writability},
};
use xingmang_account_service::{installation::Installation, provision::LaunchReview};
use xingmang_storage::profile_tx::standing_io::directory_id;

const CHANGED: &str = "项目或账号状态有变化，请重新选择后再打开。";
pub(super) const RUNNING: &str = "该工具正在独立终端中运行，请退出终端后再操作。";

struct Project {
    path: PathBuf,
    home: PathBuf,
    state: project::Preflight,
    identity: (u64, u64),
    display: plan::Plan,
}
impl Project {
    fn review(root: &Path, tool: Tool, path: PathBuf, home: PathBuf) -> Result<Self> {
        let identity = directory_id(&path)?;
        let preview = directory_id(root)?;
        if path.starts_with(root)
            || path
                .ancestors()
                .any(|parent| directory_id(parent).ok() == Some(preview))
        {
            return Err("请在独立预览目录之外选择项目。");
        }
        let state = project::inspect(&path, &home).map_err(|e| e.message())?;
        let display = plan::plan(
            tool,
            planner::Platform::Windows,
            Mode::New,
            &path,
            &state,
            Writability::Unknown,
            History::Unknown,
        )?;
        let item = Self {
            path,
            home,
            state,
            identity,
            display,
        };
        item.check()?;
        Ok(item)
    }

    fn check(&self) -> Result<()> {
        if directory_id(&self.path)? != self.identity
            || project::inspect(&self.path, &self.home).map_err(|e| e.message())? != self.state
            || directory_id(&self.path)? != self.identity
        {
            return Err(CHANGED);
        }
        Ok(())
    }
}

pub(super) struct Query {
    session: Installation,
    generation: u64,
    selected: Option<PathBuf>,
}
pub(super) struct Review {
    project: Option<Project>,
    account: LaunchReview,
    channel: Channel,
    version: String,
}

impl Query {
    pub(super) fn review(self, root: &Path, tool: Tool, stop: &AtomicBool) -> Result<Receipt> {
        let channel = distribution::active_channel(root, tool, stop)?
            .ok_or("请先安装或复检预览区中的工具。")?;
        let account = self.session.review_launch(root, tool, self.generation)?;
        if account.online() != self.selected.is_some() || account.realm() != realm() {
            return Err(CHANGED);
        }
        let project = if let Some(path) = self.selected {
            if !terminal::supported() || cfg!(feature = "ui-tests") {
                return Err("此版本不支持打开交互式终端。");
            }
            let home = std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .ok_or(CHANGED)?;
            Some(Project::review(root, tool, path, home)?)
        } else {
            None
        };
        let version = distribution::package_for(tool, channel)?.version;
        Ok(Receipt::Pending(Pending::Launch(Box::new(Review {
            project,
            account,
            channel,
            version,
        }))))
    }
}

impl Review {
    fn question(&self) -> Option<plan::Prompt> {
        self.project.as_ref().and_then(|p| match p.display.step() {
            Step::Ask(q) => Some(q),
            _ => None,
        })
    }

    pub(super) fn run(self, root: &Path, tool: Tool, stop: &AtomicBool) -> Result<Receipt> {
        let Self {
            project,
            account,
            channel,
            ..
        } = self;
        if let Some(p) = &project {
            if p.display.step() != Step::Ready || !account.online() {
                return Err(CHANGED);
            }
            p.check()?;
        }
        let verified = account.verify(stop)?;
        if !verified.matches(root)
            || verified.tool() != tool
            || verified.online() != project.is_some()
        {
            return Err(CHANGED);
        }
        if let Some(p) = project {
            p.check()?;
            let home = verified.prepare_home(stop)?;
            terminal::start(root, tool, channel, home, &p.path, stop, || {
                p.check()?;
                verified.check()
            })
            .map(Receipt::Running)
        } else {
            let result = xingmang_cli_trial::run_installed(root, channel, verified, stop)?;
            Ok(Receipt::Pending(Pending::Answer(result)))
        }
    }

    pub(super) fn render(&self, tool: Tool, cx: &Context<Desk>) -> Div {
        if let Some(question) = self.question() {
            return home::frame()
                .gap(px(14.))
                .child(heading("确认项目范围"))
                .child(div().child(self.project.as_ref().unwrap().display.name.clone()))
                .child(small(question.message()).text_color(rgb(GOLD)))
                .child(rule())
                .child(
                    row()
                        .gap(px(10.))
                        .child(control(
                            interactive(
                                "project-another",
                                |s, w, c| {
                                    s.dismiss_tool(w, c);
                                    s.request_cli(w, c);
                                },
                                cx,
                            ),
                            I::FolderOpen,
                            "重新选择",
                            true,
                        ))
                        .child(control(
                            interactive(
                                "project-continue",
                                move |s, w, c| s.confirm_directory(question, w, c),
                                cx,
                            ),
                            I::Check,
                            "继续检查",
                            false,
                        ))
                        .child(control(
                            interactive("project-cancel", Desk::dismiss_tool, cx),
                            I::X,
                            "取消",
                            false,
                        )),
                );
        }
        let line = match self.account.line() {
            Line::Direct => "线路 2",
            Line::Primary => "线路 1",
        };
        let site = match self.account.realm() {
            Realm::Xingmang => "星芒账号",
            Realm::Legacy => "历史账号",
        };
        let online = self.project.is_some();
        let mut frame = home::frame()
            .gap(px(13.))
            .child(
                row()
                    .gap(px(10.))
                    .child(heading(if online {
                        "打开独立终端"
                    } else {
                        "本机试运行"
                    }))
                    .child(badge(
                        if online {
                            "当前账号"
                        } else {
                            "示例账号 · 不扣费"
                        },
                        MINT,
                    )),
            )
            .child(div().child(format!(
                "{}  v{}    ·    {}",
                tool.title(),
                self.version,
                self.account.model()
            )))
            .child(small(format!(
                "{site}    /    {line}    ·    {}",
                if online {
                    "按当前关联的密钥连接中转"
                } else {
                    "临时副本将改连本机模拟服务"
                }
            )));
        if let Some(p) = &self.project {
            frame = frame
                .child(small(format!("项目    {}", p.display.name)).text_color(rgb(BLUE)))
                .child(small(p.display.instructions.message()));
            if self.account.has_instructions() {
                frame = frame.child(small("会带入星芒管理的语言设置或长期嘱咐。"));
            }
            if matches!(
                p.display.claude_settings,
                Presence::Present | Presence::Unknown
            ) {
                frame = frame
                    .child(small("请在 Claude 内核对项目设置和信任提示。").text_color(rgb(GOLD)));
            }
            for n in &p.display.notices {
                frame = frame.child(
                    small(format!("{}    {}", n.label(), n.source.advice())).text_color(rgb(GOLD)),
                );
            }
            frame=frame.child(small("只选择可信项目。工具可读取或修改项目文件，请求可能消耗账号额度。密钥会明文保存在此账号的独立终端配置和备份中。已启动的工具不会随账号退出而关闭。"));
        } else {
            frame=frame.child(small("将核对安装文件和示例配置，请已安装的工具在临时目录回答一个固定问题。不会发送你自己的文件，也不会向星芒发起模型请求。"));
        }
        frame.child(rule()).child(
            row()
                .gap(px(10.))
                .child(control(
                    interactive("run-approved", Desk::approve_tool, cx),
                    I::Check,
                    if online {
                        "确认打开"
                    } else {
                        "开始试运行"
                    },
                    true,
                ))
                .child(control(
                    interactive("run-cancel", Desk::dismiss_tool, cx),
                    I::X,
                    "取消",
                    false,
                )),
        )
    }
}

pub(super) fn answer(tool: Tool, result: &xingmang_cli_trial::Receipt, cx: &Context<Desk>) -> Div {
    home::frame()
        .gap(px(14.))
        .child(
            row()
                .gap(px(10.))
                .child(heading("本机试运行通过"))
                .child(badge("已收到模拟回答", MINT)),
        )
        .child(div().child(format!(
            "{}  v{}    ·    {}",
            tool.title(),
            result.version,
            result.model
        )))
        .child(small(format!(
            "请求已匹配示例密钥和型号    ·    HTTP {} 次    ·    WebSocket {} 次",
            result.http, result.websocket
        )))
        .child(small(
            "工具读取了这次安装的配置副本，临时目录已清理。线上连通性和余额扣费需另行验证。",
        ))
        .child(rule())
        .child(row().child(control(
            interactive("run-done", Desk::dismiss_tool, cx),
            I::Check,
            "完成",
            true,
        )))
}

impl Manager {
    pub(in crate::desk) fn has_terminal(&self) -> bool {
        !self.sessions.is_empty()
    }
    pub(super) fn running_cli(&self) -> bool {
        self.sessions.iter().any(|(t, _)| *t == self.tool)
    }
    pub(super) fn blocks_running(&self, activity: Activity) -> bool {
        self.running_cli()
            && matches!(
                activity,
                Activity::Install | Activity::Remove | Activity::Launch
            )
    }
}

impl Desk {
    pub(super) fn request_cli(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let m = &self.manager;
        if m.busy() || m.confirming() || m.composing(cx) || !TOOLS_MANAGED.contains(&m.tool) {
            return;
        }
        if m.running_cli() {
            self.manager.mark(RUNNING, true);
            cx.notify();
            return;
        }
        let Some((session, generation, online)) = self.account.installation() else {
            self.require_install_login(w, cx);
            return;
        };
        let mut query = Box::new(Query {
            session,
            generation,
            selected: None,
        });
        if !online {
            self.work_on_tool(Work::ReviewLaunch(query), w, cx);
            return;
        }
        if !terminal::supported() {
            self.manager.mark("当前系统的交互式终端还在适配。", true);
            cx.notify();
            return;
        }
        let tag = self.manager.start(Activity::Pick);
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择可信的项目文件夹".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let answer = picker.await;
            let _ = this.update_in(cx, |s, w, c| {
                if s.manager.serial != tag || s.nav.page() != Page::Manage {
                    return;
                }
                s.manager.active = None;
                match answer {
                    Ok(Ok(Some(mut paths))) if paths.len() == 1 && query.session.current() => {
                        query.selected = paths.pop();
                        s.work_on_tool(Work::ReviewLaunch(query), w, c);
                    }
                    Ok(Ok(None)) => {}
                    Ok(Ok(Some(paths))) if paths.is_empty() => {}
                    _ => s.manager.mark("未能选择单个项目，或登录状态已变化。", true),
                }
                c.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm_directory(
        &mut self,
        question: plan::Prompt,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(Pending::Launch(review)) = &mut self.manager.pending
            && let Some(p) = &mut review.project
        {
            p.display.answer(question, plan::Choice::Continue);
            w.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(super) fn wait_terminal(
        &mut self,
        tool: Tool,
        session: Session,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.manager.sessions.push((tool, session));
        self.manager
            .mark("独立终端已打开。配置变动在下次启动时生效。", false);
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(800))
                    .await;
                let active = this.update_in(cx, |s, _, c| {
                    let m = &mut s.manager;
                    let Some(i) = m.sessions.iter().position(|(t, _)| *t == tool) else {
                        return false;
                    };
                    let (message, bad) = match m.sessions[i].1.poll() {
                        Ok(None) => return true,
                        Ok(Some(true)) => ("独立终端已退出。", false),
                        Ok(Some(false)) => ("工具以非零状态退出，请检查终端提示。", true),
                        Err(error) => (error, true),
                    };
                    m.sessions.remove(i);
                    if m.tool == tool && !m.busy() && !m.confirming() {
                        m.mark(message, bad);
                    }
                    c.notify();
                    false
                });
                if !matches!(active, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Project, Step, Tool};
    #[test]
    fn only_the_reviewed_directory_can_be_used_and_its_settings_are_rechecked() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let root = base.join("preview");
        let selected = base.join("project");
        let home = base.join("user");
        for p in [&root, &selected, &home] {
            std::fs::create_dir(p).unwrap();
        }
        let create =
            || Project::review(&root, Tool::Claude, selected.clone(), home.clone()).unwrap();
        let review = create();
        assert_eq!(review.display.step(), Step::Ready);
        std::fs::create_dir(selected.join(".claude")).unwrap();
        std::fs::write(selected.join(".claude/settings.json"), "{}").unwrap();
        assert!(review.check().is_err());
        let review = create();
        std::fs::rename(&selected, base.join("old")).unwrap();
        std::fs::create_dir(&selected).unwrap();
        std::fs::create_dir(selected.join(".claude")).unwrap();
        std::fs::write(selected.join(".claude/settings.json"), "{}").unwrap();
        assert!(review.check().is_err());
        let home_plan = Project::review(&root, Tool::Claude, home.clone(), home.clone()).unwrap();
        assert!(matches!(home_plan.display.step(), Step::Ask(_)));
        assert!(Project::review(&root, Tool::Claude, root.clone(), home).is_err());
    }
}
