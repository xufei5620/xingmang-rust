use super::*;
use xingmang_tool_planner::{self as planner, Platform, TOOLS};

fn frame(icon: I, title: &'static str, width: f32, cx: &Context<Studio>) -> Div {
    stack()
        .w(px(width))
        .p(px(21.))
        .gap(px(16.))
        .rounded(px(14.))
        .bg(rgb(RAIL))
        .border_1()
        .border_color(rgb(0x39465a))
        .occlude()
        .child(
            row()
                .gap(px(10.))
                .child(glyph(icon, 20.).text_color(rgb(GOLD)))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(17.))
                        .child(title),
                )
                .child(gap())
                .child(
                    icon_button(
                        "return",
                        I::X,
                        "返回  Esc",
                        Cmd::File(FileCmd::Back),
                        false,
                        cx,
                    )
                    .size(px(27.)),
                ),
        )
}

fn secondary(
    id: &'static str,
    caption: &'static str,
    op: FileCmd,
    cx: &Context<Studio>,
) -> Stateful<Div> {
    flat(id, Cmd::File(op), cx)
        .h(px(35.))
        .text_size(px(13.))
        .px(px(12.))
        .child(caption)
}

impl Studio {
    pub(super) fn file_dialog(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        use FileCmd::*;
        let modal = match &self.files.dialog {
            Dialog::None => return div(),
            Dialog::Busy(label) => row()
                .rounded(px(12.))
                .gap(px(12.))
                .p(px(20.))
                .bg(rgb(RAIL))
                .border_1()
                .border_color(rgb(BORDER))
                .child(glyph(I::Clock, 17.).text_color(rgb(GOLD)))
                .child(*label),
            Dialog::Tools => self.planner(width, height, cx),
            Dialog::Library => self.library(cx),
            Dialog::Confirm(which) => {
                let count = self.dirty_count();
                let closing = *which == Intent::Close;
                let msg = if closing && count > 1 {
                    format!(
                        "有 {count} 张画布还未保存。保存当前画布后会依次检查其余画布。选择全部放弃将关闭窗口。"
                    )
                } else if closing {
                    "关闭前可以保存本次编辑。选择放弃将丢失未保存的内容。".into()
                } else {
                    "继续会替换工作画布。可以先保存当前内容，或取消操作返回编辑。".into()
                };
                frame(I::FilePen, "保存对画布的更改？", 490., cx)
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(GOLD))
                            .child(self.project().label.clone()),
                    )
                    .child(small(msg).text_size(px(13.)))
                    .child(rule())
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                secondary(
                                    "discard",
                                    if closing && count > 1 {
                                        "全部放弃并关闭"
                                    } else {
                                        "放弃更改"
                                    },
                                    Discard,
                                    cx,
                                )
                                .text_color(rgb(0xf29984)),
                            )
                            .child(gap())
                            .child(secondary("cancel", "继续编辑", Back, cx))
                            .child(action("first", Cmd::File(SaveFirst), "先保存", I::Save, cx)),
                    )
            }
            Dialog::Report {
                title,
                lines,
                save_copy,
            } => frame(
                if *save_copy {
                    I::TriangleAlert
                } else {
                    I::Info
                },
                title,
                506.,
                cx,
            )
            .child(
                div()
                    .id("report-lines")
                    .max_h(px(height - 230.))
                    .overflow_y_scroll()
                    .child(stack().gap(px(9.)).children(lines.iter().map(|line| {
                        row()
                            .gap(px(10.))
                            .items_start()
                            .child(div().mt(px(8.)).child(dot(GOLD, 5.)))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .flex_1()
                                    .text_color(rgb(0xc4cfdf))
                                    .child(line.clone()),
                            )
                    }))),
            )
            .child(rule())
            .child(
                row()
                    .justify_end()
                    .gap(px(8.))
                    .when(*save_copy, |d| {
                        d.child(secondary("copy-cancel", "返回编辑", Back, cx))
                    })
                    .child(if *save_copy {
                        action("retry", Cmd::File(SaveAs), "另存为", I::SavePen, cx)
                    } else {
                        action("got-it", Cmd::File(Back), "返回画布", I::Check, cx)
                    }),
            ),
        };
        row()
            .absolute()
            .inset_0()
            .justify_center()
            .bg(rgba(0x050b15bf))
            .occlude()
            .child(modal)
    }

    fn library(&self, cx: &Context<Self>) -> Div {
        let file = |id, icon, caption: &'static str, cmd| {
            flat(id, Cmd::File(cmd), cx)
                .h(px(39.))
                .bg(rgb(CARD))
                .text_size(px(13.))
                .flex_1()
                .child(glyph(icon, 15.))
                .child(caption)
        };
        frame(I::Layers,"画布与示例",554.,cx)
            .child(row().gap(px(7.))
                .child(file("blank",I::FilePlus,"新建",FileCmd::Replace(Intent::New)))
                .child(file("reopen",I::FolderOpen,"打开",FileCmd::Replace(Intent::Open)))
                .child(file("legacy",I::FileInput,"导入",FileCmd::Replace(Intent::Import)))
                .child(file("save-as",I::SavePen,"另存为",FileCmd::SaveAs)))
            .child(small("打开 .xmcanvas 或 .xmcanvas.bak 备份。旧版 .xingcanvas 和工作流 JSON 会导入为副本。"))
            .child(rule())
            .child(row().gap(px(8.)).child("示例画布").child(gap())
                .child(secondary("sample","载入「山海来信」",FileCmd::Replace(Intent::Example),cx).text_color(rgb(GOLD))))
            .child(row().gap(px(7.)).children(LABELS.iter().enumerate().map(|(k,label)|{
                row().id(("scene",k)).h(px(36.)).flex_1().rounded(px(7.)).justify_center()
                    .bg(rgb(if self.board.scale==k {ACTIVE}else{NIGHT})).text_size(px(12.5))
                    .text_color(rgb(if self.board.scale==k {GOLD}else{TEXT})).cursor_pointer().hover(|s|s.bg(rgb(ROLL)))
                    .child(if k==0{"工作画布"}else{*label})
                    .on_click(cx.listener(move|s,_,w,c|s.exec(Cmd::Scale(k),w,c)))
            })))
            .child(small("数字表示节点数量。各张画布独立保留编辑，性能测试只在同等规模的内置示例上运行。"))
            .child(row().justify_end().child(action("benchmark",Cmd::Benchmark,"开始性能测试",I::Activity,cx)))
    }

    fn planner(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        let shell = frame(I::Boxes, "工具与运行环境", (width - 44.).min(774.), cx);
        let Some(platform) = planner::current_platform() else {
            return shell.child("当前平台暂不支持工具规划。");
        };
        let platform_name = match platform {
            Platform::Windows => "Windows",
            Platform::Linux => "Linux",
            Platform::Mac => "macOS",
        };
        let arch = std::env::consts::ARCH;
        let selected = &self.files.tools;
        let steps = planner::plan(platform, arch, selected);
        let choices = stack()
            .flex_1()
            .gap(px(9.))
            .child(small("选择想要使用的工具"))
            .children(
                TOOLS
                    .iter()
                    .copied()
                    .filter(|tool| {
                        platform != Platform::Linux || *tool != planner::Tool::CodexDesktop
                    })
                    .enumerate()
                    .map(|(i, tool)| {
                        let on = selected.contains(&tool);
                        row()
                            .id(("choice", i))
                            .px(px(13.))
                            .py(px(if height < 572. { 5. } else { 11. }))
                            .gap(px(11.))
                            .rounded(px(9.))
                            .cursor_pointer()
                            .bg(rgb(if on { 0x232b36 } else { NIGHT }))
                            .border_1()
                            .border_color(rgb(if on { 0x9d8052 } else { BORDER }))
                            .hover(|s| s.border_color(rgb(GOLD)))
                            .child(
                                glyph(if on { I::CircleCheck } else { I::Circle }, 18.)
                                    .text_color(rgb(if on { GOLD } else { SUBTLE })),
                            )
                            .child(
                                stack()
                                    .gap(px(4.))
                                    .flex_1()
                                    .child(
                                        div().font_weight(FontWeight::SEMIBOLD).child(tool.title()),
                                    )
                                    .child(small(tool.description())),
                            )
                            .on_click(cx.listener(move |s, _, w, c| {
                                s.exec(Cmd::File(FileCmd::Toggle(tool)), w, c)
                            }))
                    }),
            );
        let plan = stack()
            .flex_1()
            .gap(px(if height < 572. { 8. } else { 15. }))
            .child(
                row()
                    .child(small("准备顺序"))
                    .child(gap())
                    .child(small(format!("{platform_name}  ·  {arch}")).text_color(rgb(GOLD))),
            )
            .when(steps.is_empty(), |d| {
                d.child(small("从左侧选择工具，查看它们共用的运行环境。"))
            })
            .children(steps.iter().enumerate().map(|(i, step)| {
                row()
                    .gap(px(11.))
                    .items_start()
                    .child(
                        row()
                            .size(px(22.))
                            .rounded(px(11.))
                            .bg(rgb(0x223d3e))
                            .justify_center()
                            .text_size(px(12.))
                            .text_color(rgb(0x6aceae))
                            .child((i + 1).to_string()),
                    )
                    .child(
                        stack()
                            .flex_1()
                            .gap(px(3.))
                            .child(step.title)
                            .child(small(step.detail)),
                    )
            }));
        shell
            .child(
                div()
                    .id("planner-list")
                    .max_h(px(height - 201.))
                    .overflow_y_scroll()
                    .child(
                        row()
                            .w_full()
                            .items_start()
                            .gap(px(24.))
                            .child(choices)
                            .child(plan),
                    ),
            )
            .child(rule())
            .child(
                row()
                    .gap(px(10.))
                    .child(glyph(I::Info, 16.).text_color(rgb(GREY)))
                    .child(small("当前仅生成准备清单，不扫描本机，也不会下载或安装。"))
                    .child(gap())
                    .child(action(
                        "plan-done",
                        Cmd::File(FileCmd::Back),
                        "返回画布",
                        I::ArrowLeft,
                        cx,
                    )),
            )
    }
}
