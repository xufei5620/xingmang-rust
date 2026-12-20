use super::*;

pub(super) fn frame(icon: I, title: &'static str, width: f32, cx: &Context<Studio>) -> Div {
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
            Dialog::Recovery(ask) => self.recovery_dialog(*ask, height, cx),
            Dialog::Tools => self.planner(width, height, cx),
            Dialog::Library => self.library(cx),
            Dialog::Find => self.find_dialog(height, cx),
            Dialog::Outline => self.outline_dialog(height, cx),
            Dialog::Photo(editor) => self.photo_dialog(editor, width, height, cx),
            Dialog::Projects { page } => self.projects_dialog(*page, height, cx),
            Dialog::Inspection {
                scope,
                report,
                page,
            } => self.inspector_dialog(*scope, report, *page, height, cx),
            Dialog::Review(loaded, _) => {
                let (nodes, links) = loaded.board.counts();
                let missing = loaded
                    .board
                    .visible_nodes()
                    .filter(|(_, n)| n.missing_media)
                    .count();
                let images = loaded.board.pictures().count();
                let warning = if missing > 0 {
                    format!("有 {missing} 个节点缺少图片")
                } else {
                    "原文件保持不变".into()
                };
                frame(I::FileInput, "打开前确认", 542., cx)
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(loaded.project.label.clone()),
                    )
                    .child(
                        row()
                            .gap(px(13.))
                            .child(small(format!("{nodes} 个节点")))
                            .child(small(format!("{links} 条连线")))
                            .child(small(format!("{images} 张图片")))
                            .child(gap())
                            .child(small(warning).text_color(rgb(if missing > 0 {
                                GOLD
                            } else {
                                0x6aceae
                            }))),
                    )
                    .child(rule())
                    .child(
                        div()
                            .id("import-notes")
                            .max_h(px(height - 310.))
                            .overflow_y_scroll()
                            .child(
                                stack()
                                    .gap(px(8.))
                                    .children(loaded.notes.iter().map(|note| {
                                        small(note.clone())
                                            .text_size(px(13.))
                                            .text_color(rgb(0xc4cfdf))
                                    })),
                            ),
                    )
                    .child(rule())
                    .child(
                        row()
                            .gap(px(9.))
                            .child(small("预览有效期 10 分钟，副本需另存。"))
                            .child(gap())
                            .child(secondary("cancel-copy", "取消", Back, cx))
                            .child(action(
                                "accept-copy",
                                Cmd::File(AcceptCopy),
                                "打开副本",
                                I::Check,
                                cx,
                            )),
                    )
            }
            Dialog::Confirm(which) => {
                let count = self.dirty_count();
                let closing = *which == Intent::Close;
                let protect = self.protect_backup(*which);
                let msg = if protect {
                    "为保留你选中的备份，当前更改将另存为新文件。取消会保留当前编辑。".into()
                } else if closing && count > 1 {
                    format!(
                        "有 {count} 张画布还未保存。保存当前画布后会依次检查其余画布。选择全部放弃将关闭窗口。"
                    )
                } else if closing && self.can_keep_draft() {
                    "「保留草稿」会在此系统账号下保留工作画布，关闭后可从恢复草稿打开副本。选择放弃将清除本次未保存的更改。".into()
                } else if closing {
                    "关闭前可以保存本次编辑。选择放弃将丢失未保存的内容。".into()
                } else {
                    "继续会替换工作画布。可以先保存当前内容，或取消操作返回编辑。".into()
                };
                frame(I::FilePen, "保存对画布的更改？", 534., cx)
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
                            .when(closing && self.can_keep_draft(), |d| {
                                d.child(
                                    secondary("keep-on-close", "保留草稿", KeepDraft, cx)
                                        .bg(rgb(CARD)),
                                )
                            })
                            .child(secondary("cancel", "继续编辑", Back, cx))
                            .child(action(
                                "first",
                                Cmd::File(SaveFirst),
                                if protect { "先另存" } else { "先保存" },
                                I::Save,
                                cx,
                            )),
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
        frame(I::Layers, "画布与项目", 554., cx)
            .child(
                row()
                    .gap(px(7.))
                    .child(file(
                        "blank",
                        I::FilePlus,
                        "新建",
                        FileCmd::Replace(Intent::New),
                    ))
                    .child(file(
                        "reopen",
                        I::FolderOpen,
                        "打开",
                        FileCmd::Replace(Intent::Open),
                    ))
                    .child(file(
                        "legacy",
                        I::FileInput,
                        "导入",
                        FileCmd::Replace(Intent::Import),
                    ))
                    .child(file("save-as", I::SavePen, "另存为", FileCmd::SaveAs)),
            )
            .child(small(
                "旧版 .xingcanvas、工作流 JSON 和 .xmcanvas.bak 备份会打开为副本。",
            ))
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        flat("projects", Cmd::File(FileCmd::Projects), cx)
                            .flex_1()
                            .h(px(36.))
                            .bg(rgb(ACTIVE))
                            .text_color(rgb(GOLD))
                            .text_size(px(13.))
                            .child(glyph(I::FolderOpen, 15.))
                            .child(if self.files.folder.is_some() {
                                "浏览项目文件夹"
                            } else {
                                "选择项目文件夹"
                            }),
                    )
                    .child(file(
                        "recovery",
                        I::FileClock,
                        "恢复草稿",
                        FileCmd::Recovery,
                    )),
            )
            .child(rule())
            .child(
                row().gap(px(8.)).child("示例画布").child(gap()).child(
                    secondary(
                        "sample",
                        "载入「山海来信」",
                        FileCmd::Replace(Intent::Example),
                        cx,
                    )
                    .text_color(rgb(GOLD)),
                ),
            )
            .child(
                row()
                    .gap(px(7.))
                    .children(LABELS.iter().enumerate().map(|(k, label)| {
                        row()
                            .id(("scene", k))
                            .h(px(36.))
                            .flex_1()
                            .rounded(px(7.))
                            .justify_center()
                            .bg(rgb(if self.board.scale == k { ACTIVE } else { NIGHT }))
                            .text_size(px(12.5))
                            .text_color(rgb(if self.board.scale == k { GOLD } else { TEXT }))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ROLL)))
                            .child(if k == 0 { "工作画布" } else { *label })
                            .on_click(cx.listener(move |s, _, w, c| s.exec(Cmd::Scale(k), w, c)))
                    })),
            )
            .child(small(
                "数字表示节点数量。各张画布独立保留编辑，性能测试只在同等规模的内置示例上运行。",
            ))
            .child(
                row()
                    .justify_end()
                    .when(self.board.scale == 0 && self.files.initial.is_some(), |d| {
                        d.child(
                            secondary(
                                "restore-first",
                                "恢复本次初始版本…",
                                FileCmd::Replace(Intent::Initial),
                                cx,
                            )
                            .tooltip(|w, c| {
                                Tooltip::new("预览本次打开或首次保存时的状态，确认后生成未保存副本")
                                    .build(w, c)
                            }),
                        )
                        .child(gap())
                    })
                    .child(action(
                        "benchmark",
                        Cmd::Benchmark,
                        "开始性能测试",
                        I::Activity,
                        cx,
                    )),
            )
    }
}
