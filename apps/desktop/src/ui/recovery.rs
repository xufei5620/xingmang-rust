use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
use xingmang_billing_core::calendar::Calendar;
use xingmang_storage::drafts::Draft;

fn unix(time: SystemTime) -> Option<i64> {
    i64::try_from(time.duration_since(UNIX_EPOCH).ok()?.as_secs()).ok()
}

fn draft_info(draft: &Draft, calendar: Option<&Calendar>) -> Div {
    let time = calendar
        .and_then(|c| c.local_time(unix(draft.modified)?))
        .and_then(|stamp| {
            let (date, clock) = stamp.split_once(' ')?;
            let (year, rest) = date.split_once('-')?;
            let (month, day) = rest.split_once('-')?;
            Some(format!("{year}年{month}月{day}日  {clock}"))
        })
        .unwrap_or_else(|| "本地时间未知".into());
    let size = match draft.bytes {
        n @ 0..1024 => format!("{n} B"),
        n @ 1024..1048576 => format!("{:.1} KiB", n as f64 / 1024.),
        n => format!("{:.1} MiB", n as f64 / 1048576.),
    };
    row()
        .gap(px(10.))
        .min_w_0()
        .child(glyph(I::Clock, 15.).text_color(rgb(GREY)))
        .child(div().text_size(px(13.)).child(time))
        .child(gap())
        .child(small(size))
}

impl Studio {
    pub(super) fn recovery_dialog(
        &self,
        ask: Option<usize>,
        height: f32,
        cx: &Context<Self>,
    ) -> Div {
        use FileCmd::*;
        let drafts = self.recovery.drafts();
        let loading = self.recovery.loading();
        let available = self.recovery.available();
        let error = self.recovery.error();
        let calendar = unix(SystemTime::now()).and_then(|secs| Calendar::local(secs).ok());
        let button = |id, caption: &'static str, op| {
            flat(id, Cmd::File(op), cx)
                .h(px(32.))
                .px(px(11.))
                .text_size(px(13.))
                .child(caption)
        };
        if let Some(index) = ask {
            let shell = super::dialogs::frame(I::TriangleAlert, "删除这份草稿？", 474., cx);
            let Some(draft) = drafts.get(index).filter(|_| available && !loading) else {
                return shell
                    .child(small("暂时无法确认这份草稿，请返回列表重新选择。"))
                    .child(
                        row()
                            .justify_end()
                            .child(button("draft-list", "返回列表", Recovery)),
                    );
            };
            return shell
                .child(
                    draft_info(draft, calendar.as_ref())
                        .p(px(13.))
                        .rounded(px(8.))
                        .bg(rgb(NIGHT)),
                )
                .child(
                    small("只会删除这份本地草稿，已手动保存的工程文件不受影响。删除后无法撤销。")
                        .text_size(px(13.)),
                )
                .child(
                    row()
                        .justify_end()
                        .gap(px(9.))
                        .child(button("keep-draft", "取消", Recovery).bg(rgb(CARD)))
                        .child(
                            button("remove-draft", "确认删除", Remove(index))
                                .bg(rgb(0x482a2e))
                                .text_color(rgb(0xffada1)),
                        ),
                );
        }

        let warning =
            error.or_else(|| (!available).then_some("本地草稿暂不可用，请先手动保存工程。"));
        let list_height = (height - if warning.is_some() { 298. } else { 252. }).clamp(92., 416.);
        let status = if loading {
            "正在读取本地草稿…".into()
        } else if !available {
            "无法读取草稿目录".into()
        } else {
            format!("共 {} 份草稿，最近修改的排在最前", drafts.len())
        };
        let mut shell = super::dialogs::frame(I::Clock, "恢复草稿", 638., cx)
            .gap(px(12.))
            .child(
                row()
                    .gap(px(9.))
                    .child(small(status))
                    .child(gap())
                    .when(!loading, |d| {
                        d.child(button("refresh-drafts", "刷新列表", Recovery).bg(rgb(CARD)))
                    }),
            )
            .when_some(warning, |d, message| {
                d.child(
                    row()
                        .gap(px(9.))
                        .child(glyph(I::TriangleAlert, 15.).text_color(rgb(GOLD)))
                        .child(
                            div()
                                .id("draft-warning")
                                .flex_1()
                                .min_w_0()
                                .max_h(px(38.))
                                .overflow_y_scroll()
                                .child(small(message.to_owned()).text_color(rgb(GOLD))),
                        )
                        .when(!loading, |d| {
                            d.child(
                                button("retry-draft", "重试保存草稿", RetryDraft)
                                    .bg(rgb(ACTIVE))
                                    .text_color(rgb(GOLD)),
                            )
                        }),
                )
            });
        if !loading && available && !drafts.is_empty() {
            let rows = drafts.iter().enumerate().map(|(index, draft)| {
                let control = |id: &'static str, caption: &'static str, op| {
                    row()
                        .id((id, index))
                        .h(px(31.))
                        .px(px(11.))
                        .justify_center()
                        .rounded(px(7.))
                        .text_size(px(13.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(ROLL)).text_color(rgb(TEXT)))
                        .child(caption)
                        .on_click(cx.listener(move |s, _, w, c| s.exec(Cmd::File(op), w, c)))
                };
                row()
                    .h(px(49.))
                    .flex_shrink_0()
                    .px(px(11.))
                    .gap(px(10.))
                    .rounded(px(8.))
                    .bg(rgb(NIGHT))
                    .child(draft_info(draft, calendar.as_ref()).flex_1())
                    .child(split())
                    .child(
                        control("draft-preview", "预览副本", Replace(Intent::Draft(index)))
                            .bg(rgb(ACTIVE))
                            .text_color(rgb(GOLD)),
                    )
                    .child(
                        control("draft-delete", "删除…", AskRemove(index))
                            .text_color(rgb(0xf29984)),
                    )
            });
            shell = shell.child(
                div()
                    .id("recovery-drafts")
                    .max_h(px(list_height))
                    .overflow_y_scroll()
                    .child(stack().gap(px(5.)).children(rows)),
            );
        } else if !loading {
            shell = shell.child(
                row()
                    .h(px(90.))
                    .rounded(px(8.))
                    .bg(rgb(NIGHT))
                    .justify_center()
                    .child(small(if warning.is_some() {
                        "暂时没有可显示的草稿，请刷新列表。"
                    } else {
                        "暂无可恢复的草稿。当前正在编辑的草稿不会列在这里。"
                    })),
            );
        }
        shell.child(rule()).child(
            row()
                .gap(px(10.))
                .child(
                    stack()
                        .flex_1()
                        .gap(px(5.))
                        .child(
                            small("只读预览后可打开独立副本，按 Ctrl+S 另存为工程文件。")
                                .text_color(rgb(TEXT)),
                        )
                        .child(small(
                            "原图和文本保存在本机当前系统账户下，同一目录最多保留 48 份草稿。",
                        )),
                )
                .child(button("close-drafts", "返回画布", Back).bg(rgb(CARD))),
        )
    }
}
