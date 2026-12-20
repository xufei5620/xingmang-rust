use super::*;

fn line_picker(
    label: &'static str,
    value: Line,
    current: Line,
    cx: &Context<Desk>,
) -> Stateful<Div> {
    let active = value == current;
    interactive(
        ("profile-line", value as usize),
        move |desk, _, c| {
            if !desk.manager.busy() && !desk.manager.composing(c) {
                desk.manager.line = value;
                desk.manager.status = None;
                c.notify();
            }
        },
        cx,
    )
    .px(px(12.))
    .h(px(30.))
    .flex_1()
    .justify_center()
    .text_color(rgb(if active { GOLD } else { GREY }))
    .bg(rgb(if active { ACTIVE } else { NIGHT }))
    .child(label)
}

fn profile_file(t: Tool, international: bool) -> &'static str {
    match t {
        Tool::Claude => "claude / settings.json",
        Tool::ClaudeDesktop => "claude-desktop / Claude-3p 与归属记录",
        Tool::Codex | Tool::CodexDesktop => "codex / config.toml + auth.json",
        Tool::Grok => "grok / config.toml",
        Tool::AntigravityCli | Tool::AntigravityDesktop => "antigravity / config.json",
        Tool::WorkBuddy if international => "workbuddy-ai / models.json",
        Tool::WorkBuddy => "workbuddy / models.json",
    }
}

fn input(label: &'static str, f: &Entity<InputState>) -> Div {
    let component = Styled::h(Input::new(f).aria_label(label), px(35.))
        .w_full()
        .bg(rgb(NIGHT))
        .font_family(FONT)
        .text_size(px(13.))
        .rounded(px(8.));
    stack().gap(px(6.)).child(small(label)).child(component)
}

fn card_header(icon: I, title: &'static str, label: &'static str) -> Div {
    row()
        .gap(px(10.))
        .child(glyph(icon, 18.).text_color(rgb(GOLD)))
        .child(heading(title))
        .child(gap())
        .child(badge(label, BLUE))
}
fn stage_label(stage: Stage, local: bool) -> &'static str {
    match stage {
        Stage::Preparing => "准备安装",
        Stage::Downloading(..) => "正在下载安装包",
        Stage::Copying(_) if local => "正在读取本地安装包",
        Stage::Copying(_) => "正在从官方源下载",
        Stage::NodeRuntime => "正在准备独立 Node.js 环境",
        Stage::NpmReference => "正在核对 npm 官方依赖",
        Stage::NpmResolve(distribution::Origin::Mirror) => "正在核对镜像依赖",
        Stage::NpmResolve(_) => "正在核对官方源依赖",
        Stage::NpmVerify => "正在核对包内容和签名",
        Stage::NpmOffline => "正在从本次缓存离线安装",
        Stage::NpmStage => "正在检查离线安装的版本",
        Stage::Extracting => "正在展开安装文件",
        Stage::Checking if cfg!(target_os = "linux") => "正在核对文件摘要和架构",
        Stage::Checking => "正在核对文件和签名",
        Stage::Activating => "正在切换预览版本",
        Stage::Testing => "正在复检程序版本",
        Stage::Reverting => "正在回到之前的状态",
    }
}
impl Desk {
    pub(in crate::desk) fn manage_page(&self, width: f32, cx: &Context<Self>) -> Div {
        let m = &self.manager;
        let t = m.tool;
        let locked = m.busy() || m.confirming();
        if let Some(choice @ (Pending::Location(_) | Pending::Starter(_))) = &m.pending {
            return stack()
                .gap(px(12.))
                .child(self.tool_confirmation(choice, cx));
        }
        // Never put a real system install below the isolated CLI banner.
        if let Some(job) = &m.active
            && job.status == Activity::AddDesktop
        {
            return stack().child(self.tool_progress(job, cx));
        }
        if let Some(choice @ Pending::AddDesktop(_)) = &m.pending {
            return stack().child(self.tool_confirmation(choice, cx));
        }
        let tiles = TOOLS_MANAGED
            .iter()
            .copied()
            .filter(|t| self.tools.contains(t))
            .map(|tool| {
                let on = tool == t;
                let (icon, tint, _) = home::symbol(tool);
                let tested = m.finished.iter().any(|(item, _)| *item == tool);
                let label = if tested {
                    "本次复检通过"
                } else if distribution::package(tool).is_ok() {
                    "可独立试装"
                } else {
                    "可试用配置"
                };
                let core = row()
                    .gap(px(11.))
                    .flex_1()
                    .min_w_0()
                    .child(
                        row()
                            .size(px(if width < 765. { 23. } else { 33. }))
                            .rounded(px(9.))
                            .justify_center()
                            .bg(rgba(tint << 8 | 0x1f))
                            .child(
                                glyph(icon, if width < 765. { 16. } else { 21. })
                                    .text_color(rgb(tint)),
                            ),
                    )
                    .child(
                        stack()
                            .gap(px(3.))
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(if width < 785. { 13. } else { 15. }))
                                    .child(if tool == Tool::AntigravityCli {
                                        "Antigravity"
                                    } else {
                                        tool.title()
                                    }),
                            )
                            .child(small(label).text_color(rgb(if tested { MINT } else { GREY }))),
                    )
                    .when(width >= 800., |d| {
                        d.child(gap()).child(
                            glyph(if on { I::CircleCheck } else { I::Circle }, 15.)
                                .text_color(rgb(if on { GOLD } else { SUBTLE })),
                        )
                    });
                let container = row()
                    .flex_1()
                    .min_w_0()
                    .h(px(74.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(if on { GOLD } else { BORDER }))
                    .bg(rgb(if on { ACTIVE } else { RAIL }));
                if locked {
                    container.child(div().px(px(14.)).child(core))
                } else {
                    container.child(
                        interactive(
                            ("managed-tool", tool as usize),
                            move |s, w, c| s.choose_manager_tool(tool, w, c),
                            cx,
                        )
                        .aria_label(tool.title())
                        .size_full()
                        .px(px(if width < 765. { 8. } else { 14. }))
                        .child(core),
                    )
                }
            });
        let mut page = stack()
            .gap(px(17.))
            .child(
                row()
                    .gap(px(9.))
                    .child(heading("命令行工具"))
                    .child(badge("独立预览区", MINT))
                    .child(gap())
                    .when(!m.busy() && !m.confirming(), |r| {
                        r.child(
                            interactive(
                                "tool-notes",
                                |s, w, c| s.work_on_tool(Work::OpenNotes, w, c),
                                cx,
                            )
                            .px(px(8.))
                            .h(px(28.))
                            .text_color(rgb(BLUE))
                            .child("长期嘱咐"),
                        )
                    })
                    .child(
                        interactive(
                            "tool-path",
                            |s, _, c| {
                                if let Some(p) = &s.manager.root {
                                    c.write_to_clipboard(ClipboardItem::new_string(
                                        p.to_string_lossy().into_owned(),
                                    ));
                                    s.notice = Some("已复制独立预览目录路径");
                                } else {
                                    s.notice = Some(ROOT_ERROR);
                                }
                                c.notify();
                            },
                            cx,
                        )
                        .px(px(8.))
                        .h(px(28.))
                        .text_color(rgb(GREY))
                        .child(glyph(I::Copy, 14.))
                        .child("复制目录路径"),
                    ),
            )
            .child(row().gap(px(12.)).children(tiles));
        if let Some(job) = &m.active {
            return page.child(self.tool_progress(job, cx));
        }
        if let Some(choice) = &m.pending {
            return page.child(self.tool_confirmation(choice, cx));
        }
        if self.tools.contains(&Tool::WorkBuddy) {
            page = page.child(self.other_profiles(cx));
        }
        if let Some((message, warning)) = m.status {
            let color = if warning { GOLD } else { MINT };
            page = page.child(
                row()
                    .gap(px(9.))
                    .px(px(15.))
                    .py(px(11.))
                    .rounded(px(9.))
                    .bg(rgba(color << 8 | 0x15))
                    .text_color(rgb(color))
                    .child(glyph(
                        if warning {
                            I::CircleAlert
                        } else {
                            I::CircleCheck
                        },
                        16.,
                    ))
                    .child(div().flex_1().min_w_0().child(message))
                    .child(
                        interactive(
                            "tool-result-close",
                            |s, _, c| {
                                s.manager.status = None;
                                c.notify()
                            },
                            cx,
                        )
                        .aria_label("收起工具结果")
                        .child(glyph(I::Close, 16.)),
                    ),
            );
        }
        let download = self.package_card(cx);
        let preferences = self.profile_card(cx);
        let cards = if width >= 837. {
            row()
                .items_start()
                .gap(px(15.))
                .child(download.w(px((width * 0.455).max(389.))).flex_shrink_0())
                .child(preferences.flex_1().min_w_0())
        } else {
            stack().gap(px(13.)).child(download).child(preferences)
        };
        page.child(cards).children(self.first_card(cx)).child(
            row()
                .gap(px(8.))
                .items_start()
                .child(glyph(I::ShieldCheck, 16.).text_color(rgb(SUBTLE)))
                .child(
                    small(
                        "预览区与原工具分开保存。不会修改系统 PATH、全局 Node.js 或原有账号配置。",
                    )
                    .flex_1()
                    .min_w_0(),
                ),
        )
    }

    fn other_profiles(&self, cx: &Context<Self>) -> Div {
        let mut profiles = row().gap(px(10.)).flex_wrap().child(small("桌面工具"));
        for tool in [
            Tool::CodexDesktop,
            Tool::ClaudeDesktop,
            Tool::AntigravityDesktop,
            Tool::WorkBuddy,
        ] {
            if self.tools.contains(&tool) {
                let active = self.manager.tool == tool;
                let label = if tool == Tool::AntigravityDesktop {
                    "Antigravity 桌面端"
                } else {
                    tool.title()
                };
                profiles = profiles.child(
                    interactive(
                        ("desktop-profile", tool as usize),
                        move |s, w, c| s.choose_manager_tool(tool, w, c),
                        cx,
                    )
                    .text_size(px(13.))
                    .h(px(30.))
                    .px(px(10.))
                    .bg(rgb(if active { ACTIVE } else { RAIL }))
                    .text_color(rgb(if active { GOLD } else { TEXT }))
                    .child(label),
                );
            }
        }
        profiles
    }

    fn linked_desktop(&self, cx: &Context<Self>) -> Option<Div> {
        let tool = self.manager.tool;
        if let Some(plan) = desktop::current(tool) {
            let info = self
                .manager
                .desktop_version
                .as_ref()
                .filter(|(t, _)| *t == tool)
                .map(|(_, info)| info);
            let receipt = self
                .manager
                .verified
                .as_ref()
                .filter(|(t, _)| *t == tool)
                .map(|(_, r)| r);
            let local = self
                .manager
                .installed_desktop
                .as_ref()
                .filter(|(t, _)| *t == tool)
                .map(|(_, r)| r);
            return Some(
                desktop_card::render(tool, &plan, info, local, receipt, cx)
                    .child(rule())
                    .child(first_install::action(self.add_mode(), cx))
                    .children(self.uninstall_help(cx)),
            );
        }
        if tool != Tool::WorkBuddy {
            return None;
        }
        let mut card = home::frame()
            .child(card_header(I::Monitor, "桌面配置", "仅配置"))
            .child(heading(tool.title()))
            .child(small("可分别配置 WorkBuddy 国内版和海外版。两版都使用 Chat Completions，需自行安装客户端。"));
        {
            let edition = [("国内版", false), ("海外版", true)];
            card = card.child(row().gap(px(10.)).children(edition.map(|(title, intl)| {
                let active = self.manager.international == intl;
                interactive(
                    ("wb-edition", intl as usize),
                    move |s, w, c| {
                        if s.manager.composing(c) {
                            return;
                        }
                        s.manager.leave(w, c);
                        s.manager.international = intl;
                        s.manager.summary = None;
                        s.manager.status = None;
                        c.notify();
                    },
                    cx,
                )
                .px(px(12.))
                .h(px(32.))
                .bg(rgb(if active { ACTIVE } else { ROLL }))
                .text_color(rgb(if active { GOLD } else { TEXT }))
                .child(title)
            })));
        }
        Some(card.children(self.uninstall_help(cx)))
    }

    fn sources_label(&self, pkg: &distribution::Package) -> &'static str {
        match self.manager.tool {
            _ if pkg.npm_sources => match self.manager.order {
                Order::Auto => "自动选择 · 镜像 / npm",
                Order::MirrorFirst => "国内镜像 → npm",
                Order::OfficialFirst => "npm → 国内镜像",
            },
            Tool::Grok if self.account.connected() => "星芒 → xAI / Google",
            Tool::Grok => "xAI → Google",
            Tool::AntigravityCli if self.account.connected() => "星芒 → Google",
            Tool::AntigravityCli => "Google",
            _ => "独立配置",
        }
    }

    fn package_card(&self, cx: &Context<Self>) -> Div {
        if let Some(card) = self.linked_desktop(cx) {
            return card;
        }
        let t = self.manager.tool;
        let m = &self.manager;
        let mut card = home::frame().child(card_header(
            I::Download,
            "试装程序",
            if m.channel == Channel::Recommended {
                "推荐版本"
            } else {
                "其他已验证版本"
            },
        ));
        match distribution::package_for(t, self.manager.channel) {
            Ok(pkg) => {
                let hints = [
                    (
                        I::CloudDownload,
                        "下载顺序",
                        self.sources_label(&pkg).to_owned(),
                    ),
                    (
                        I::Box,
                        "程序包",
                        format!("{:.1} MiB", pkg.bytes as f64 / 1048576.),
                    ),
                    (
                        I::BadgeCheck,
                        "安装校验",
                        if cfg!(target_os = "linux") {
                            "摘要、架构和版本"
                        } else {
                            "摘要、发布者和版本"
                        }
                        .into(),
                    ),
                ];
                card = card
                    .child(
                        row()
                            .gap(px(10.))
                            .child(heading(t.title()))
                            .child(badge(format!("v{}", pkg.version), MINT))
                            .child(gap())
                            .when(
                                distribution::package_for(t, Channel::Alternate).is_ok(),
                                |d| {
                                    d.child(
                                        interactive(
                                            "version-choice",
                                            |s, _, c| {
                                                if s.manager.composing(c) {
                                                    return;
                                                }
                                                let m = &mut s.manager;
                                                m.channel = if m.channel == Channel::Recommended {
                                                    Channel::Alternate
                                                } else {
                                                    Channel::Recommended
                                                };
                                                m.status = None;
                                                m.last_source = None;
                                                c.notify();
                                            },
                                            cx,
                                        )
                                        .aria_label("切换已验证的安装版本")
                                        .px(px(5.))
                                        .h(px(24.))
                                        .text_size(px(13.))
                                        .text_color(rgb(BLUE))
                                        .child(
                                            if m.channel == Channel::Recommended {
                                                "其他版本"
                                            } else {
                                                "用推荐版"
                                            },
                                        ),
                                    )
                                },
                            ),
                    )
                    .children(hints.into_iter().map(|(i, k, v)| {
                        row()
                            .gap(px(8.))
                            .child(glyph(i, 15.).text_color(rgb(GREY)))
                            .child(small(k))
                            .child(gap())
                            .child(div().text_size(px(13.)).child(v))
                    }))
                    .child(rule())
                    .child(
                        stack()
                            .gap(px(6.))
                            .child(
                                row()
                                    .gap(px(8.))
                                    .when(pkg.managed_npm, |d| {
                                        d.child(
                                            interactive(
                                                "npm-mode",
                                                |s, _, c| {
                                                    if !s.manager.busy()
                                                        && !s.manager.composing(c)
                                                        && !s.manager.confirming()
                                                    {
                                                        s.manager.managed_npm =
                                                            !s.manager.managed_npm;
                                                        s.manager.status = None;
                                                        c.notify();
                                                    }
                                                },
                                                cx,
                                            )
                                            .h(px(22.))
                                            .px(px(5.))
                                            .text_size(px(13.))
                                            .text_color(rgb(BLUE))
                                            .aria_label("切换独立包安装和托管 npm 安装")
                                            .child(
                                                if m.managed_npm {
                                                    "托管 npm 安装 ↻"
                                                } else {
                                                    "独立包安装 ↻"
                                                },
                                            ),
                                        )
                                    })
                                    .when(!pkg.managed_npm, |d| {
                                        d.child(small("也可选择同版本本地包"))
                                    })
                                    .child(gap())
                                    .when(pkg.npm_sources, |d| {
                                        d.child(
                                            interactive(
                                                "source-choice",
                                                |s, _, c| {
                                                    if s.manager.composing(c) {
                                                        return;
                                                    }
                                                    s.manager.order = s.manager.order.next();
                                                    s.manager.status = None;
                                                    c.notify()
                                                },
                                                cx,
                                            )
                                            .h(px(22.))
                                            .px(px(6.))
                                            .text_size(px(13.))
                                            .text_color(rgb(BLUE))
                                            .aria_label("切换下载源顺序")
                                            .child(format!("下载源 · {} ↻", m.order.label())),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(rgb(BLUE))
                                    .child(pkg.archive),
                            ),
                    )
                    .child(
                        row()
                            .gap(px(9.))
                            .child(control(
                                interactive("cli-download", Self::request_official, cx),
                                I::ArrowDownToLine,
                                "下载安装",
                                true,
                            ))
                            .child(control(
                                interactive("cli-pick", Self::pick_tool_archive, cx),
                                I::FolderOpen,
                                "选择安装包",
                                false,
                            )),
                    )
                    .child(
                        row()
                            .gap(px(10.))
                            .child(
                                interactive(
                                    "cli-recheck",
                                    |s, w, c| s.work_on_tool(Work::Check, w, c),
                                    cx,
                                )
                                .h(px(31.))
                                .px(px(7.))
                                .text_color(rgb(BLUE))
                                .child(glyph(I::RefreshCw, 15.))
                                .child("复检已装版本"),
                            )
                            .child(gap())
                            .child(
                                interactive(
                                    "cli-remove",
                                    |s, w, c| s.work_on_tool(Work::ReviewRemoval, w, c),
                                    cx,
                                )
                                .h(px(31.))
                                .px(px(7.))
                                .text_color(rgb(GREY))
                                .text_size(px(13.))
                                .child("移除预览程序"),
                            ),
                    )
                    .when(m.default_mode() != ProfileMode::Original, |d| {
                        d.child(
                            row()
                                .gap(px(9.))
                                .child(control(
                                    interactive("cli-launch", Self::request_cli, cx),
                                    I::ArrowRight,
                                    if m.running_cli() {
                                        "终端运行中"
                                    } else if self.account.connected() {
                                        "打开终端"
                                    } else {
                                        "本机试运行"
                                    },
                                    false,
                                ))
                                .child(
                                    small(if self.account.connected() {
                                        "选择项目后确认打开"
                                    } else {
                                        "用本机模拟回答检查配置"
                                    })
                                    .flex_1()
                                    .min_w_0(),
                                ),
                        )
                    });
                if let Some((from, to)) = m.reversion
                    && let Some(action) = revert::action(t, from, to, cx)
                {
                    card = card.child(rule()).child(action);
                }
                card = card.child(rule()).child(cli_update::render(
                    m.cli_version.as_ref().filter(|r| r.tool == t),
                    cx,
                ));
                if let Some(origin) = m.last_source {
                    card = card.child(
                        small(format!("本次安装来源 · {}", origin.label())).text_color(rgb(MINT)),
                    );
                }
            }
            Err(e) => {
                card = card.child(small(e));
            }
        }
        card
    }

    fn profile_card(&self, cx: &Context<Self>) -> Div {
        let m = &self.manager;
        let t = m.tool;
        if m.mode == ProfileMode::Original {
            let message = if matches!(t, Tool::AntigravityCli | Tool::AntigravityDesktop) {
                "上次操作已撤回 Antigravity 共用的预览网关。请在工具内自行登录 Google。"
            } else {
                "上次操作已恢复原配置或默认设置。是否已登录，请到对应工具中查看。"
            };
            return home::frame().gap(px(12.))
                .child(card_header(I::SlidersHorizontal,"配置来源","已撤回"))
                .child(small(message))
                .child(small("本次使用期间，重新安装不会自动关联。要接回中转，请先选择来源，再预览并确认新的设置。"))
                .child(row().flex_wrap().gap(px(8.))
                    .child(control(interactive("profile-source",Self::open_sources,cx),I::SlidersHorizontal,"切换来源",true))
                    .child(control(interactive("profile-restore",|s,w,c|s.work_on_tool(Work::Undo,w,c),cx),I::RotateCcw,"恢复配置",false)))
                .child(small(profile_file(t,m.international)));
        }
        let online = self.account.connected() && TOOLS_MANAGED.contains(&t);
        let from_account = online && !m.mode.manual();
        let verify_manual =
            self.account.connected() && picker::supported(t) && m.mode == ProfileMode::Manual;
        let deep = m.mode.platform();
        let standard = profiles::default_model(t).unwrap_or("按工具默认");
        let site = if deep.is_some() {
            profiles::deepseek::BASE_URL
        } else {
            profiles::endpoint(t, realm(), m.line).unwrap_or("尚未支持")
        };
        let zone = if realm() == Realm::Legacy {
            "历史账号"
        } else {
            "星芒账号"
        };
        let hint = match m.summary {
            Some(s) if s.has_main && s.has_backup => "已有配置和备份",
            Some(s) if s.has_main => "已有配置",
            Some(s) if s.has_backup => "空配置，有备份",
            Some(_) => "尚未写入",
            None => "待检查",
        };
        let mut card = home::frame()
            .gap(px(12.))
            .child(
                card_header(I::SlidersHorizontal, "试用配置", hint).child(
                    interactive("profile-source", Self::open_sources, cx)
                        .aria_label("选择账号和密钥来源")
                        .px(px(5.))
                        .text_size(px(13.))
                        .text_color(rgb(BLUE))
                        .child("切换来源")
                        .child(glyph(I::ArrowRight, 13.)),
                ),
            )
            .child(
                row()
                    .gap(px(10.))
                    .child(small(if deep.is_some() {
                        "DeepSeek 开放平台"
                    } else {
                        zone
                    }))
                    .child(gap())
                    .when(deep.is_some(), |d| d.child(small("独立配置").h(px(30.))))
                    .when(deep.is_none() && realm() == Realm::Legacy, |d| {
                        d.child(small("跟随历史账号线路").h(px(30.)))
                    })
                    .when(deep.is_none() && realm() != Realm::Legacy, |d| {
                        d.child(line_picker("线路 1", Line::Primary, m.line, cx))
                            .child(line_picker("线路 2", Line::Direct, m.line, cx))
                    }),
            )
            .child(small(site).text_color(rgb(BLUE)))
            .child(rule())
            .child(
                row()
                    .gap(px(9.))
                    .child(glyph(I::KeyRound, 16.).text_color(rgb(GREY)))
                    .child(if deep.is_some() {
                        "独立密钥"
                    } else if m.mode.manual() {
                        "手动密钥"
                    } else if online {
                        "当前账号自动准备"
                    } else if self.account.connected() {
                        "请手动填写"
                    } else {
                        "练习用示例密钥"
                    })
                    .child(gap())
                    .when(matches!(t, Tool::Codex | Tool::CodexDesktop), |row| {
                        row.child(
                            interactive(
                                "deepseek-mode",
                                |s, w, c| {
                                    let mode = if s.manager.mode.platform().is_some() {
                                        ProfileMode::Manual
                                    } else {
                                        ProfileMode::DeepSeek(profiles::deepseek::DEFAULT_MODEL)
                                    };
                                    s.select_profile_mode(mode, w, c)
                                },
                                cx,
                            )
                            .h(px(26.))
                            .text_size(px(13.))
                            .px(px(4.))
                            .text_color(rgb(if deep.is_some() { GOLD } else { BLUE }))
                            .aria_label("切换 Codex 的 DeepSeek 开放平台配置")
                            .child(if deep.is_some() {
                                "星芒密钥"
                            } else {
                                "DeepSeek"
                            }),
                        )
                    })
                    .child(
                        interactive(
                            "toggle-manual",
                            |s, w, c| {
                                let mode = if s.manager.mode.manual() {
                                    ProfileMode::Account
                                } else {
                                    ProfileMode::Manual
                                };
                                s.select_profile_mode(mode, w, c);
                            },
                            cx,
                        )
                        .text_color(rgb(BLUE))
                        .h(px(26.))
                        .px(px(6.))
                        .child(if m.mode.manual() {
                            if online {
                                "用当前账号"
                            } else if self.account.connected() {
                                "收起"
                            } else {
                                "用示例"
                            }
                        } else {
                            "手动填写"
                        }),
                    ),
            );
        if m.mode.manual() {
            card = card
                .child(input(
                    if deep.is_some() {
                        "DeepSeek 密钥"
                    } else {
                        "手动密钥"
                    },
                    &m.fields.key,
                ))
                .child(
                    small("工具会将密钥以明文写入配置及备份。请仅使用专门的测试密钥。")
                        .text_color(rgb(GOLD)),
                );
        } else {
            card = card.child(small(if online {
                "自动匹配分组，复用或签发工具密钥，核对可用型号。"
            } else if self.account.connected() {
                "此客户端目前仅支持手动配置。"
            } else {
                "可直接练习保存和恢复，示例密钥不能用于真实请求。"
            }));
        }
        if let Some(current) = deep {
            card = card
                .child(
                    row().gap(px(8.)).flex_wrap().children(
                        profiles::deepseek::MODELS
                            .into_iter()
                            .enumerate()
                            .map(|(i, model)| {
                                let selected = current == model;
                                interactive(
                                    ("deepseek-variant", i),
                                    move |s, w, c| {
                                        s.select_profile_mode(ProfileMode::DeepSeek(model), w, c)
                                    },
                                    cx,
                                )
                                .h(px(30.))
                                .px(px(10.))
                                .rounded(px(5.))
                                .text_size(px(13.))
                                .bg(rgb(if selected { ACTIVE } else { ROLL }))
                                .text_color(rgb(if selected { GOLD } else { TEXT }))
                                .child(model)
                            }),
                    ),
                )
                .child(small(if self.account.connected() {
                    "由 DeepSeek 单独计费。验证和确认保存时会向 api.deepseek.com 查询型号。"
                } else {
                    "由 DeepSeek 单独计费。这里是离线演练，保存时不联系平台。"
                }))
                .child(
                    row()
                        .gap(px(9.))
                        .flex_wrap()
                        .child(
                            interactive("verify-platform", Self::check_platform, cx)
                                .text_color(rgb(BLUE))
                                .h(px(25.))
                                .child(if self.account.connected() {
                                    "验证密钥"
                                } else {
                                    "演练验证"
                                }),
                        )
                        .when(!self.account.connected(), |r| {
                            r.child(
                                interactive(
                                    "platform-example",
                                    |s, w, c| {
                                        if !s.manager.composing(c)
                                            && s.manager.mode.platform().is_some()
                                            && !s.account.connected()
                                        {
                                            s.manager.fields.key.update(c, |f, c| {
                                                f.set_value(
                                                    format!("sk-{}", "trial-only-".repeat(3)),
                                                    w,
                                                    c,
                                                )
                                            });
                                            s.manager.status = None;
                                            c.notify();
                                        }
                                    },
                                    cx,
                                )
                                .text_color(rgb(BLUE))
                                .h(px(25.))
                                .child("填入示例"),
                            )
                        })
                        .when(self.account.connected(), |r| {
                            r.child(small("已配置此来源时可留空沿用原密钥"))
                        }),
                );
        } else if verify_manual {
            card = card.child(small("先向上方站点查询可用型号。确认写入时会重新检查。"));
        } else if from_account {
            card = card.child(small(
                "仅更新空白配置或本次登录已核对的配置，明文保存在预览目录。",
            ));
        } else {
            card = card
                .child(input(
                    if matches!(t, Tool::AntigravityCli | Tool::AntigravityDesktop)
                        && m.mode.manual()
                    {
                        "可用模型"
                    } else {
                        "模型（可选）"
                    },
                    &m.fields.model,
                ))
                .child(small(
                    if matches!(t, Tool::AntigravityCli | Tool::AntigravityDesktop)
                        && m.mode.manual()
                    {
                        "手动配置时请填写 Gemini 分组已开通的型号。".to_owned()
                    } else {
                        format!("新配置默认使用 {standard}，未核对账号权限。")
                    },
                ));
        }
        if picker::supported(t) && deep.is_none() && !verify_manual {
            card = card.child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(
                        interactive("picker-start", Self::open_choices, cx)
                            .h(px(27.))
                            .text_color(rgb(BLUE))
                            .text_size(px(13.))
                            .child(if m.mode.manual() {
                                "检测可用型号"
                            } else {
                                "选择已有密钥和型号"
                            }),
                    )
                    .when(m.mode.manual() && !self.account.connected(), |d| {
                        d.child(small("练习请填 preview-manual"))
                    }),
            );
        }
        card.child(
            row()
                .gap(px(9.))
                .child(control(
                    interactive("profile-review", Self::preview_profile, cx),
                    I::Settings2,
                    if verify_manual {
                        "检测可用型号"
                    } else if from_account {
                        "关联当前账号"
                    } else {
                        "预览变更"
                    },
                    true,
                ))
                .child(control(
                    interactive(
                        "profile-restore",
                        |s, w, c| s.work_on_tool(Work::Undo, w, c),
                        cx,
                    ),
                    I::RotateCcw,
                    "恢复配置",
                    false,
                )),
        )
        .child(rule())
        .child(
            row()
                .gap(px(6.))
                .child(small(profile_file(t, m.international)).min_w_0())
                .when(
                    !online && TOOLS_MANAGED.contains(&t) && !m.mode.manual(),
                    |row| {
                        row.child(
                            interactive("associate-preview", Self::request_association, cx)
                                .text_size(px(13.))
                                .h(px(23.))
                                .text_color(rgb(BLUE))
                                .child("关联示例账号"),
                        )
                    },
                )
                .child(gap())
                .child(
                    interactive(
                        "profile-refresh",
                        |s, w, c| s.work_on_tool(Work::Inspect, w, c),
                        cx,
                    )
                    .h(px(23.))
                    .text_color(rgb(BLUE))
                    .px(px(6.))
                    .child("检查"),
                ),
        )
        .when(profiles::official::supported(t), |d| {
            d.child(
                row()
                    .gap(px(8.))
                    .child(
                        interactive(
                            "source-official",
                            |s, w, c| s.work_on_tool(Work::PreviewOfficial, w, c),
                            cx,
                        )
                        .text_size(px(13.))
                        .text_color(rgb(BLUE))
                        .h(px(26.))
                        .child("切回官方或原配置"),
                    )
                    .child(small("先检查，再确认")),
            )
        })
    }

    fn tool_confirmation(&self, choice: &Pending, cx: &Context<Self>) -> Div {
        let m = &self.manager;
        let t = m.tool;
        let (label, detail, note, button) = match choice {
            Pending::AddDesktop(confirm) => {
                return first_install::confirm(confirm.tool, &confirm.verified, cx);
            }
            Pending::CheckPackage(requested) => {
                let info = m
                    .desktop_version
                    .as_ref()
                    .filter(|(x, _)| x == requested)
                    .map(|(_, info)| info);
                return package_check::confirm(*requested, info, cx);
            }
            Pending::Source => return source_menu::render(t, m.mode, self.account.connected(), cx),
            Pending::Location(query) => return location::render(t, query.probe(), cx),
            Pending::Starter(starter) => return location::confirm(t, starter.uses_documents(), cx),
            Pending::Launch(review) => return review.render(t, cx),
            Pending::Answer(result) => return launch::answer(t, result, cx),
            Pending::Notes(form) => return form.render(cx),
            Pending::NoteReview(plan) => return instructions::preview(plan, cx),
            Pending::NoteResults(results) => return instructions::results(results, cx),
            Pending::Picker(dialog) => return dialog.render(t, cx),
            Pending::Return(plan) => {
                let detail = if plan.shared_gateway() {
                    "只撤回两张卡共用的预览网关和型号。不会改动系统环境或登录 Google。"
                } else if plan.restores_login() {
                    "恢复保存的官方登录文件，登录是否仍有效需在工具中确认。"
                } else if plan.has_snapshot() {
                    "还原接入前保存的配置。当时使用的是其他服务时，也会恢复为当时的来源。"
                } else {
                    "没有接入前的快照。将撤回已识别的中转设置，保留其他可兼容内容。"
                };
                (
                    "切回官方或原配置",
                    format!("{}   ·   {detail}", t.title()),
                    "当前配置会保存为上一份备份，包含密钥的文件以明文存放。不会向中转发送请求，也不会替你登录官方账号。",
                    "确认切换",
                )
            }
            Pending::Choose(item) => {
                let label = if item.menu.before().has_main {
                    "更新预览配置"
                } else {
                    "新建预览配置"
                };
                let site = profiles::endpoint(t, realm(), item.menu.line()).unwrap_or_default();
                let source = item
                    .menu
                    .chosen()
                    .map(|s| format!("{} · {} · {}", s.name(), s.group(), s.masked()))
                    .unwrap_or_else(|| "手动密钥".to_string());
                (
                    label,
                    format!(
                        "{}   ·   {}   ·   {site}   ·   {source}",
                        t.title(),
                        item.id
                    ),
                    "再次核对型号后，原文件将成为上一份备份。配置和备份含明文。切换工具的密钥不会新建或删除账号密钥。",
                    "确认写入",
                )
            }
            Pending::Install(source) => {
                let Ok(pkg) = distribution::package_for(t, self.manager.channel) else {
                    return home::frame().child("未找到对应的安装包。");
                };
                let managed = source.is_none() && m.managed_npm && pkg.managed_npm;
                let text = if let Some(path) = source {
                    format!(
                        "读取本地文件 {}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    )
                } else if managed {
                    format!(
                        "{} · 临时 Node 24 + npm 11 · 离线安装",
                        self.sources_label(&pkg)
                    )
                } else {
                    format!(
                        "从 {} 下载约 {:.1} MiB",
                        self.sources_label(&pkg),
                        pkg.bytes as f64 / 1048576.
                    )
                };
                (
                    "确认试装",
                    format!(
                        "{} {}   ·   {text}   ·   预留 {} MiB",
                        t.title(),
                        pkg.version,
                        pkg.required_bytes.div_ceil(1048576) + if managed { 3072 } else { 0 }
                    ),
                    if m.associate_on_install() && self.account.connected() {
                        "将复用或新建账号密钥，核对型号并明文保存。仅更新空白或本次登录已核对的配置。"
                    } else if m.associate_on_install() {
                        "仅安装到独立目录。空白或本次登录已核对的配置会同步示例账号，示例密钥不能调用模型。"
                    } else {
                        "仅安装到独立目录，核对程序来源与版本。原有配置会保留。"
                    },
                    if m.associate_on_install() && self.account.connected() {
                        "安装并关联"
                    } else {
                        "确认安装"
                    },
                )
            }
            Pending::Associate(job) => (
                "确认关联账号",
                format!(
                    "{}   ·   {}",
                    t.title(),
                    profiles::endpoint(t, realm(), job.line).unwrap_or("当前站点")
                ),
                if job.online {
                    "仅更新空白或本次登录已确认的配置。可复用或新建工具密钥并明文保存。仅换线时保留密钥和型号。"
                } else {
                    "使用模拟账号检查分组和型号，更新空白或本次登录已核对的配置。不会请求真实账号或调用模型。"
                },
                "确认关联",
            ),
            Pending::Revert(from, to) => return revert::confirm(t, *from, *to, cx),
            Pending::Switch(job) => {
                let Some((old, new)) = job
                    .previous
                    .and_then(|ch| distribution::package_for(t, ch).ok())
                    .zip(distribution::package_for(t, job.channel).ok())
                else {
                    return home::frame().child("请重新检查当前版本。");
                };
                (
                    "切换已安装版本",
                    format!("{}   ·   {} → {}", t.title(), old.version, new.version),
                    if job.auto {
                        "将保留程序原副本，并按刚才确认的账号方式关联配置。"
                    } else {
                        "将保留程序原副本，已有配置和备份不变。"
                    },
                    "确认切换",
                )
            }
            Pending::Remove(item) => (
                "移除预览程序",
                format!(
                    "{}   ·   {}   ·   {} 个文件",
                    item.tool().title(),
                    item.version(),
                    item.file_count()
                ),
                "仅移除当前核对过的预览版本，保留配置、备份和其他版本。原有软件不受影响。",
                "确认移除",
            ),
            Pending::Write(item) => {
                let label = if item.before().has_main {
                    "更新预览配置"
                } else {
                    "新建预览配置"
                };
                let kind = if m.mode.platform().is_some() {
                    "DeepSeek 密钥"
                } else if m.mode.manual() {
                    "手动密钥"
                } else {
                    "无效的示例密钥"
                };
                let site = if m.mode.platform().is_some() {
                    profiles::deepseek::BASE_URL
                } else {
                    profiles::endpoint(t, realm(), m.line).unwrap_or_default()
                };
                (
                    label,
                    format!(
                        "{}   ·   {kind}   ·   {site}   ·   {}",
                        t.title(),
                        item.model_label()
                    ),
                    "当前状态会保存为一份备份。配置和备份使用工具要求的明文格式，已有的上一份备份会被替换。",
                    if m.mode.platform().is_some() && self.account.connected() {
                        "验证并写入"
                    } else {
                        "确认写入"
                    },
                )
            }
            Pending::Restore(_) => (
                "确认恢复配置",
                format!("{}   ·   恢复前会先保存当前状态", t.title()),
                "将用上一次的内容替换预览区的当前文件。如果当时没有配置，恢复后文件也将不存在。",
                "确认恢复",
            ),
        };
        home::frame()
            .gap(px(15.))
            .child(heading(label))
            .child(div().child(detail))
            .when(
                matches!(
                    choice,
                    Pending::Return(_)
                        | Pending::Choose(_)
                        | Pending::Write(_)
                        | Pending::Restore(_)
                ),
                |d| d.child(small(profile_file(t, m.international)).text_color(rgb(BLUE))),
            )
            .child(small(note))
            .child(rule())
            .child(
                row()
                    .gap(px(9.))
                    .child(control(
                        interactive("tool-confirm", Self::approve_tool, cx),
                        I::Check,
                        button,
                        true,
                    ))
                    .child(control(
                        interactive("tool-dismiss", Self::dismiss_tool, cx),
                        I::X,
                        "取消",
                        false,
                    )),
            )
    }

    fn tool_progress(&self, job: &Active, cx: &Context<Self>) -> Div {
        let stage = job.progress.lock().map(|s| *s).unwrap_or(Stage::Preparing);
        let caption = match job.status {
            Activity::Package | Activity::AddDesktop => {
                let progress = job
                    .package
                    .lock()
                    .map(|s| *s)
                    .unwrap_or(official::Stage::CheckingVersion);
                if job.status == Activity::AddDesktop {
                    return first_install::progress(
                        self.manager.tool,
                        progress,
                        job.handoff.sealed(),
                        job.cancel.load(Ordering::Acquire),
                        cx,
                    );
                }
                return home::frame()
                    .child(heading(self.manager.tool.title()))
                    .child(package_check::progress(
                        progress,
                        job.cancel.load(Ordering::Acquire),
                        cx,
                    ));
            }
            Activity::LocalDesktop => "正在核对所选应用的本机安装信息",
            Activity::DesktopVersion => "正在查询厂商公布的版本",
            Activity::Query => "核对密钥和可用型号",
            Activity::Pick => "等待选择文件或项目",
            Activity::Launch => {
                if self.account.connected() {
                    "核对账号与配置，准备终端"
                } else {
                    "正在用本机模拟服务试运行"
                }
            }
            Activity::Associate => "复检程序、核对分组与可用型号",
            Activity::Install => stage_label(stage, job.local),
            Activity::Check if cfg!(target_os = "linux") => "复检文件摘要、架构和版本",
            Activity::Check => "复检程序文件、签名和版本",
            Activity::RemovePreview => "核对要移除的文件",
            Activity::Remove => "正在移除已确认的程序",
            Activity::Project => "核对工具、账号和项目范围",
            Activity::CreateProject => "正在新建项目文件夹",
            Activity::Preview => "读取预览配置",
            Activity::Commit => "正在更新配置和备份",
            Activity::Inspect => "核对预览目录",
        };
        let t = self.manager.tool;
        let cancelling = job.cancel.load(Ordering::Relaxed);
        let mut card = home::frame().child(
            row()
                .gap(px(12.))
                .child(heading(t.title()))
                .child(badge(if cancelling { "正在取消" } else { caption }, BLUE)),
        );
        if job.status == Activity::Install {
            let total = distribution::package_for(t, self.manager.channel)
                .ok()
                .map(|p| p.bytes);
            card = card.child(progress::render(stage, job.local, total, cancelling));
        }
        if matches!(
            job.status,
            Activity::DesktopVersion
                | Activity::LocalDesktop
                | Activity::Query
                | Activity::Project
                | Activity::Launch
                | Activity::Install
                | Activity::Check
                | Activity::RemovePreview
                | Activity::Associate
        ) && !cancelling
            && !matches!(stage, Stage::Activating | Stage::Testing | Stage::Reverting)
        {
            card = card.child(row().child(control(
                interactive(
                    "cli-cancel",
                    |s, _, c| {
                        if let Some(j) = &s.manager.active {
                            j.cancel.store(true, Ordering::Relaxed);
                        }
                        c.notify();
                    },
                    cx,
                ),
                I::X,
                "取消操作",
                false,
            )));
        }
        card
    }
}
