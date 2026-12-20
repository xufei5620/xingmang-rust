//! Only a single page of rows is built, even on a 20,000 node board.
use super::*;
use xingmang_flow::{Report, Scope};

const PAGE: usize = 32;

impl Studio {
    pub(super) fn inspector_dialog(
        &self,
        scope: Scope,
        report: &Report,
        page: usize,
        height: f32,
        cx: &Context<Self>,
    ) -> Div {
        use FileCmd::*;
        let mode = |id, label: &'static str, cmd, active| {
            flat(id, Cmd::File(cmd), cx)
                .h(px(32.))
                .px(px(12.))
                .bg(rgb(if active { ACTIVE } else { NIGHT }))
                .text_color(rgb(if active { GOLD } else { GREY }))
                .text_size(px(13.))
                .child(label)
        };
        let issue_count = report.issues.len();
        let skipped_count = report.skipped.len();
        let total = skipped_count + issue_count + report.ordered.len();
        let pages = total.div_ceil(PAGE).max(1);
        let page = page.min(pages - 1);
        let first = page * PAGE;
        let last = (first + PAGE).min(total);
        let rows = (first..last).map(|i| {
            let issue = report.issues.get(i);
            let (node, label) = if let Some(err) = issue {
                (err.node, err.message().to_owned())
            } else if let Some(skip) = report.skipped.get(i - issue_count) {
                use xingmang_flow::SkipCause;
                (
                    skip.node,
                    match skip.cause {
                        SkipCause::Disabled => "跳过 · 已禁用",
                        SkipCause::Upstream => "跳过 · 上游已跳过",
                    }
                    .to_owned(),
                )
            } else {
                let order = i - issue_count - skipped_count;
                (report.ordered[order], format!("顺序 {:02}", order + 1))
            };
            let name = self.board.nodes[node].name.clone();
            row()
                .id(("check-node", i))
                .h(px(37.))
                .w_full()
                .flex_shrink_0()
                .px(px(10.))
                .gap(px(10.))
                .rounded(px(7.))
                .bg(rgb(if issue.is_some() { 0x2d2828 } else { NIGHT }))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ROLL)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .child(name),
                )
                .child(small(label).text_color(rgb(if issue.is_some() { GOLD } else { GREY })))
                .child(small("定位").text_color(rgb(0x6aceae)))
                .on_click(cx.listener(move |s, _, w, c| s.exec(Cmd::File(Locate(node)), w, c)))
        });
        let info = if skipped_count > 0 {
            "跳过禁用项及其下游，点击可定位。"
        } else if report.node_count == 0 {
            "当前范围没有启用的内容节点。"
        } else if issue_count > 0 {
            "点击问题可定位原节点。下方另列可以排序的节点。"
        } else {
            "未发现循环、缺图或空白起始文本。点击节点可定位。"
        };
        let scope_id = match scope {
            Scope::All => 0,
            Scope::Through(_) => 1,
            Scope::From(_) => 2,
        };
        dialogs::frame(I::CircleCheck, "检查画布", 620., cx)
            .child(
                row()
                    .gap(px(6.))
                    .child(mode("all", "全部", Inspect, matches!(scope, Scope::All)))
                    .when(self.board.current().is_some(), |d| {
                        d.child(mode(
                            "through",
                            "到所选节点",
                            InspectThrough,
                            matches!(scope, Scope::Through(_)),
                        ))
                        .child(mode(
                            "from",
                            "从所选节点向后",
                            InspectFrom,
                            matches!(scope, Scope::From(_)),
                        ))
                    })
                    .child(gap())
                    .child(small(format!(
                        "{} 个节点  ·  {} 条连线",
                        report.node_count, report.edge_count
                    ))),
            )
            .child(
                row()
                    .gap(px(9.))
                    .child(
                        small(format!("{issue_count} 项提示 · 跳过 {skipped_count} 项"))
                            .text_color(rgb(if issue_count > 0 { GOLD } else { 0x6aceae })),
                    )
                    .child(small(info)),
            )
            .child(
                div()
                    .id(("inspect-list", scope_id * 100000 + page))
                    .max_h(px((height - 270.).min(410.)))
                    .overflow_y_scroll()
                    .child(stack().gap(px(5.)).children(rows)),
            )
            .child(rule())
            .child(
                row()
                    .gap(px(7.))
                    .child(small("只检查结构，不执行生成。"))
                    .child(gap())
                    .when(pages > 1, |d| {
                        d.when(page > 0, |d| {
                            d.child(mode("prev", "上一页", Page(page.saturating_sub(1)), false))
                        })
                        .child(small(format!("{} / {pages}", page + 1)))
                        .when(page + 1 < pages, |d| {
                            d.child(mode("next", "下一页", Page(page + 1), false))
                        })
                    })
                    .child(action(
                        "flow-done",
                        Cmd::File(Back),
                        "返回画布",
                        I::ArrowLeft,
                        cx,
                    )),
            )
    }
}
