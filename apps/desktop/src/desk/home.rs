use super::*;
use xingmang_tool_planner::{Platform, Runtime};

pub(super) const INK: u32 = 0x1c293e;

pub(super) fn symbol(t: Tool) -> (I, u32, &'static str) {
    use Tool::*;
    match t {
        Claude => (I::Asterisk, 0xf2a481, "命令行"),
        ClaudeDesktop => (I::Asterisk, 0xf2a481, "桌面应用"),
        Codex => (I::SquareTerminal, 0x90c8ff, "命令行"),
        CodexDesktop => (I::AppWindow, 0x90c8ff, "桌面应用"),
        AntigravityCli => (I::Triangle, 0xb4abff, "命令行"),
        AntigravityDesktop => (I::Triangle, 0xb4abff, "桌面应用"),
        Grok => (I::Orbit, 0xd6dee9, "命令行"),
        WorkBuddy => (I::MessagesSquare, 0x82ceb4, "桌面应用"),
    }
}

fn state(sign: Option<Evidence>) -> Div {
    let color = match sign {
        Some(Evidence::Found) => MINT,
        Some(Evidence::Unconfirmed) => GOLD,
        _ => GREY,
    };
    row()
        .gap(px(6.))
        .child(dot(color, 5.))
        .child(small(sign.map_or("未检测", |s| s.label())).text_color(rgb(color)))
}
pub(super) fn frame() -> Div {
    stack()
        .p(px(19.))
        .gap(px(14.))
        .rounded(px(13.))
        .bg(rgb(RAIL))
        .border_1()
        .border_color(rgb(BORDER))
}
impl Desk {
    fn hero(&self, width: f32, short: bool, create: bool, cx: &Context<Self>) -> Div {
        let height = if short {
            142.
        } else if create {
            (width * 0.3).min(224.)
        } else {
            194.
        };
        let title = if create {
            "无限画布"
        } else {
            "把想法放上画布"
        };
        let subtitle = if create {
            "打开已有项目，或从一张空白画布开始。"
        } else {
            "用文字、图片和连线，把灵感串成方案。"
        };
        let image = self.covers[create as usize].clone();
        let cover_width = (width * 0.65).min(height * 2.44);
        let art = img(image)
            .absolute()
            .right_0()
            .top_0()
            .h(px(height))
            .w(px(cover_width))
            .rounded(px(16.))
            .object_fit(ObjectFit::Cover);
        stack()
            .relative()
            .h(px(height))
            .w_full()
            .rounded(px(16.))
            .overflow_hidden()
            .justify_center()
            .flex_shrink_0()
            .bg(rgb(INK))
            .child(art)
            .child(
                stack()
                    .relative()
                    .ml(px(if short { 21. } else { 30. }))
                    .gap(px(if short { 7. } else { 10. }))
                    .child(
                        div()
                            .text_size(px(if short { 22. } else { 26. }))
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(small(subtitle).text_size(px(13.)).text_color(rgb(0xbecbdd)))
                    .child(
                        row()
                            .mt(px(if short { 5. } else { 12. }))
                            .gap(px(11.))
                            .child(control(
                                go("show-editor", Target::Canvas, cx),
                                I::ArrowUpRight,
                                "进入画布",
                                true,
                            ))
                            .child(control(
                                go("create-blank", Target::New, cx),
                                I::FilePlus,
                                "新建",
                                false,
                            )),
                    ),
            )
    }
    fn scan_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let label = if self.scanning {
            "正在检测…"
        } else if self.scan.is_some() {
            "重新检测"
        } else {
            "检测本机"
        };
        control(
            go("detect-entries", Target::Detect, cx),
            I::ScanLine,
            label,
            false,
        )
        .when(self.scanning, |d| d.opacity(0.6))
        .tooltip(|w, c| Tooltip::new("仅检查常见入口，不运行程序").build(w, c))
    }

    fn evidence(&self, t: Tool) -> Option<Evidence> {
        self.scan.as_ref().map(|s| s.tool(t))
    }
    fn only_desktop(&self) -> bool {
        !self.selected.is_empty()
            && self.selected.iter().all(|t| {
                matches!(
                    t,
                    Tool::WorkBuddy
                        | Tool::ClaudeDesktop
                        | Tool::CodexDesktop
                        | Tool::AntigravityDesktop
                )
            })
    }
    pub(super) fn home(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        let compact = height < 680.;
        let columns = if width >= 906. {
            4
        } else if width >= 723. {
            3
        } else {
            2
        };
        let tile_width = (width - 14. * (columns - 1) as f32) / columns as f32;
        let mut tools = self.tools.clone();
        tools.sort_by_key(|&t| self.evidence(t) != Some(Evidence::Found));
        let found = tools
            .iter()
            .filter(|&&t| self.evidence(t) == Some(Evidence::Found))
            .count();
        let report = if self.scan.is_none() {
            "点击工具查看可用操作".to_string()
        } else {
            format!("发现 {found} 个入口，未验证版本或可用性")
        };
        let rows = tools.chunks(columns).map(|part| {
            row().gap(px(14.)).children(part.iter().map(|&t| {
                let (icon, color, kind) = symbol(t);
                let wide = tile_width > 275.;
                let managed = super::tools::managed(t);
                let target = if managed {
                    Target::Manage(t)
                } else {
                    Target::Tool(t)
                };
                let hint = if managed {
                    "安装与配置"
                } else {
                    "查看准备步骤"
                };
                go(("summary-tool", t as usize), target, cx)
                    .w(px(tile_width))
                    .p(px(if compact { 13. } else { 17. }))
                    .gap(px(12.))
                    .bg(rgb(RAIL))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .hover(move |s| s.border_color(rgb(color)))
                    .aria_label(format!("{}，{hint}", t.title()))
                    .when(!wide, |d| {
                        d.flex_col()
                            .items_start()
                            .gap(px(if compact { 8. } else { 12. }))
                    })
                    .child(
                        row()
                            .when(!wide, |d| d.w_full())
                            .child(
                                row()
                                    .size(px(if compact { 32. } else { 37. }))
                                    .justify_center()
                                    .rounded(px(10.))
                                    .bg(rgba(color << 8 | 0x1c))
                                    .child(glyph(icon, 22.).text_color(rgb(color))),
                            )
                            .when(!wide, |d| {
                                d.child(gap())
                                    .child(small(kind))
                                    .child(glyph(I::ChevronRight, 15.).text_color(rgb(GREY)))
                            }),
                    )
                    .child(
                        stack()
                            .gap(px(5.))
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(15.))
                                    .truncate()
                                    .child(t.title()),
                            )
                            .child(state(self.evidence(t))),
                    )
                    .when(wide, |d| {
                        d.child(gap())
                            .child(glyph(I::ChevronRight, 15.).text_color(rgb(GREY)))
                    })
                    .tooltip(move |w, c| Tooltip::new(t.description()).build(w, c))
            }))
        });
        let mut root = stack()
            .gap(px(if compact { 17. } else { 24. }))
            .child(self.hero(width, compact, false, cx))
            .child(
                stack()
                    .gap(px(14.))
                    .child(
                        row()
                            .gap(px(13.))
                            .child(heading("我的工具"))
                            .child(small(report))
                            .child(gap())
                            .child(self.scan_button(cx)),
                    )
                    .children(self.first_card(cx))
                    .children(rows),
            );
        let links = [
            (
                Page::History,
                I::MessagesSquare,
                "对话记录",
                "在本机查阅工具对话备份",
            ),
            (
                Page::Inspect,
                I::Activity,
                "运行环境",
                "查看工具依赖与常见入口",
            ),
        ];
        root = root.child(
            row()
                .gap(px(14.))
                .children(links.map(|(p, i, title, desc)| {
                    go(("entry", p as usize), Target::Page(p), cx)
                        .flex_1()
                        .flex_shrink(1.)
                        .min_w_0()
                        .gap(px(14.))
                        .px(px(17.))
                        .py(px(13.))
                        .bg(rgb(RAIL))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .child(glyph(i, 20.).text_color(rgb(GREY)))
                        .child(
                            stack()
                                .gap(px(4.))
                                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                                .child(small(desc)),
                        )
                        .child(gap())
                        .child(glyph(I::ArrowRight, 15.).text_color(rgb(GREY)))
                })),
        );
        root
    }

    pub(super) fn create(&self, width: f32, cx: &Context<Self>) -> Div {
        let options = [
            (
                "打开画布",
                "选择本地 .xmcanvas 工程，继续编辑。",
                I::FolderOpen,
                Target::Open,
                BLUE,
            ),
            (
                "项目文件夹",
                "按修改时间浏览画布、旧项目与备份。",
                I::FolderSearch,
                Target::Projects,
                MINT,
            ),
            (
                "导入旧工程",
                "预览 .xingcanvas 或工作流 JSON，打开副本。",
                I::Import,
                Target::Import,
                GOLD,
            ),
        ];
        stack()
            .gap(px(23.))
            .child(self.hero(width, false, true, cx))
            .child(heading("本地项目"))
            .children(options.into_iter().enumerate().map(
                |(n, (title, help, icon, target, color))| {
                    go(("create-entry", n), target, cx)
                        .w_full()
                        .p(px(19.))
                        .gap(px(16.))
                        .rounded(px(12.))
                        .bg(rgb(RAIL))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .child(glyph(icon, 23.).text_color(rgb(color)))
                        .child(
                            stack()
                                .gap(px(6.))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                                .child(small(help)),
                        )
                        .child(gap())
                        .child(glyph(I::ChevronRight, 17.).text_color(rgb(GREY)))
                },
            ))
            .child(small(
                "文件只在本机处理。旧版工程请保留原件，预览副本暂不支持完整工作流。",
            ))
    }

    pub(super) fn inspect(&self, width: f32, cx: &Context<Self>) -> Div {
        let Some(os) = planner::current_platform() else {
            return stack().child("此平台暂不支持工具检测");
        };
        let arch = std::env::consts::ARCH;
        let name = match os {
            Platform::Windows => "Windows",
            Platform::Mac => "macOS",
            Platform::Linux => "Linux",
        };
        let steps = planner::plan(os, arch, &self.selected);
        let mut right = frame().flex_1().min_w_0().child(
            row()
                .child(heading("准备步骤"))
                .child(gap())
                .child(badge("只读", MINT)),
        );
        if steps.is_empty() {
            let tool = if os == Platform::Linux {
                Tool::Codex
            } else {
                Tool::CodexDesktop
            };
            right = right
                .child(small("选择左侧工具，对照所需的运行环境。"))
                .child(control(
                    go("recommend", Target::Tool(tool), cx),
                    I::CirclePlus,
                    tool.title(),
                    false,
                ));
        }
        for (i, step) in steps.iter().enumerate() {
            right = right.child(
                stack()
                    .gap(px(5.))
                    .child(
                        row()
                            .gap(px(9.))
                            .child(badge(format!("{:02}", i + 1), GOLD))
                            .child(step.title),
                    )
                    .child(small(step.detail)),
            );
        }
        right = right
            .child(rule())
            .child(small("以上为常规安装步骤。预览区可单独安装原生程序。"))
            .child(control(
                go("manage-from-check", Target::Page(Page::Manage), cx),
                I::Wrench,
                "安装与配置",
                false,
            ));
        let left = frame()
            .w(px((width * 0.48).min(488.)))
            .gap(px(9.))
            .child(
                row()
                    .mb(px(3.))
                    .child(heading("工具入口"))
                    .child(gap())
                    .child(small(format!("已选 {} 项", self.selected.len()))),
            )
            .children(self.tools.iter().map(|&t| {
                let on = self.selected.contains(&t);
                interactive(
                    ("inspect-tool", t as usize),
                    move |s, _, c| {
                        if s.selected.contains(&t) {
                            s.selected.retain(|&a| a != t)
                        } else {
                            s.selected.push(t)
                        }
                        c.notify()
                    },
                    cx,
                )
                .h(px(40.))
                .px(px(10.))
                .gap(px(9.))
                .text_size(px(if width < 745. { 13. } else { 14. }))
                .bg(rgb(if on { ACTIVE } else { NIGHT }))
                .child(
                    glyph(if on { I::CircleCheck } else { I::Circle }, 16.)
                        .text_color(rgb(if on { GOLD } else { GREY })),
                )
                .child(div().min_w_0().truncate().child(t.title()))
                .child(gap())
                .child(state(self.evidence(t)))
            }));
        let runtimes = frame()
            .child(heading("运行环境"))
            .gap(px(10.))
            .children(RUNTIMES.map(|r| {
                row()
                    .gap(px(9.))
                    .child(r.title())
                    .when(r == Runtime::Node && self.only_desktop(), |d| {
                        d.child(small("当前选择可不装"))
                    })
                    .child(gap())
                    .child(state(self.scan.as_ref().map(|d| d.runtime(r))))
            }))
            .when(
                self.scan.as_ref().is_some_and(|s| {
                    s.runtime(Runtime::Node) == Evidence::Found
                        && s.runtime(Runtime::Npm) == Evidence::NotDetected
                }),
                |d| d.child(small("发现 Node.js 入口，未找到配套的 npm。").text_color(rgb(GOLD))),
            );
        stack()
            .gap(px(16.))
            .child(
                row()
                    .child(heading("本机检查"))
                    .child(gap())
                    .child(small(format!("{name}  ·  {arch}")))
                    .child(div().w(px(15.)))
                    .child(self.scan_button(cx)),
            )
            .child(small(
                "只检查常见安装位置，不运行程序。发现入口后还需核实版本、签名和配置。",
            ))
            .child(
                row().items_start().gap(px(16.)).child(left).child(
                    stack()
                        .flex_1()
                        .min_w_0()
                        .gap(px(16.))
                        .child(right)
                        .child(runtimes),
                ),
            )
    }
}
