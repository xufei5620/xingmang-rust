use super::*;
use xingmang_account_core::{Entry, Package, Realm};
use xingmang_route_policy::{Line, Routes};
use xingmang_tool_planner::{self as planner, Evidence, Platform, RUNTIMES, TOOLS};

fn evidence(value: Option<Evidence>) -> Div {
    let tint = match value {
        Some(Evidence::Found) => 0x6aceae,
        Some(Evidence::Unconfirmed) => GOLD,
        _ => GREY,
    };
    small(value.map_or("未检测", |v| v.label()))
        .flex_shrink_0()
        .text_color(rgb(tint))
}

impl Studio {
    // Show the cold start policy. The planner never watches a route, signs
    // in or writes a preference, and must not claim to have measured latency.
    fn realm_plan(&self, cx: &Context<Self>) -> Div {
        let selected = Package::Bound(self.files.preview_realm).home();
        let route = Routes::default().route(selected);
        let hint = match route.line {
            Line::Primary => "启动首选线路 1",
            Line::Direct => "启动首选线路 2",
        };
        let features = if selected.supports_registration()
            && selected.entry(Entry::Recover) == Entry::Recover
        {
            "支持注册和找回密码"
        } else {
            "仅登录，找回密码需前往原站"
        };
        let choice = |id, label: &'static str, realm| {
            flat(id, Cmd::File(FileCmd::PreviewRealm(realm)), cx)
                .flex_1()
                .h(px(31.))
                .text_size(px(13.))
                .when(realm == selected, |d| {
                    d.bg(rgb(ACTIVE))
                        .text_color(rgb(GOLD))
                        .child(glyph(I::Check, 14.))
                })
                .child(label)
        };
        stack()
            .gap(px(7.))
            .child(
                row()
                    .child(small("账号与线路"))
                    .child(gap())
                    .child(small("离线预览").text_color(rgb(GOLD))),
            )
            .child(
                row()
                    .rounded(px(8.))
                    .p(px(3.))
                    .gap(px(3.))
                    .bg(rgb(NIGHT))
                    .child(choice("plan-current", "星芒账号", Realm::Xingmang))
                    .child(choice("plan-legacy", "历史账号", Realm::Legacy)),
            )
            .child(small(format!("{hint}  ·  {features}")))
    }

    pub(super) fn planner(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        let shell = dialogs::frame(I::Boxes, "工具与运行环境", (width - 44.).min(932.), cx);
        let Some(platform) = planner::current_platform() else {
            return shell.child("当前平台暂不支持工具规划。");
        };
        let platform_name = match platform {
            Platform::Windows => "Windows",
            Platform::Linux => "Linux",
            Platform::Mac => "macOS",
        };
        let compact = width < 900. || height < 650.;
        let arch = std::env::consts::ARCH;
        let selected = &self.files.tools;
        let steps = planner::plan(platform, arch, selected);
        let detection = self.files.detected.as_ref();
        let mut visible: Vec<_> = TOOLS
            .into_iter()
            .filter(|t| t.visible(platform, arch))
            .collect();
        if let Some(result) = detection {
            // Preserve catalog order within the two groups.
            visible.sort_by_key(|&tool| result.tool(tool) != Evidence::Found);
        }
        let choices = stack()
            .gap(px(if compact { 4. } else { 6. }))
            .child(row().child(small("选择工具")).child(gap()).child(
                small(format!("已选 {} / {}", selected.len(), visible.len())).text_color(rgb(GOLD)),
            ))
            .children(visible.into_iter().map(|tool| {
                let on = selected.contains(&tool);
                row()
                    .id(("choice", tool as usize))
                    .px(px(if compact { 8. } else { 13. }))
                    .py(px(if compact { 3. } else { 7. }))
                    .gap(px(if compact { 7. } else { 10. }))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .bg(rgb(if on { 0x232b36 } else { NIGHT }))
                    .border_1()
                    .border_color(rgb(if on { 0x9d8052 } else { BORDER }))
                    .hover(|s| s.border_color(rgb(GOLD)))
                    .child(
                        glyph(if on { I::CircleCheck } else { I::Circle }, 17.)
                            .text_color(rgb(if on { GOLD } else { SUBTLE })),
                    )
                    .child(
                        stack()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .child(
                                row()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(if compact { 13. } else { 14. }))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(tool.title()),
                                    )
                                    .child(gap())
                                    .child(evidence(detection.map(|d| d.tool(tool)))),
                            )
                            .when(!compact, |d| d.child(small(tool.description()))),
                    )
                    .on_click(
                        cx.listener(move |s, _, w, c| {
                            s.exec(Cmd::File(FileCmd::Toggle(tool)), w, c)
                        }),
                    )
            }));
        let plan = stack()
            .gap(px(if compact { 9. } else { 13. }))
            .child(
                row()
                    .child(small("运行环境"))
                    .child(gap())
                    .child(small(format!("{platform_name}  ·  {arch}")).text_color(rgb(GOLD))),
            )
            .child(
                stack()
                    .gap(px(6.))
                    .p(px(11.))
                    .rounded(px(8.))
                    .bg(rgb(NIGHT))
                    .children(RUNTIMES.map(|runtime| {
                        row()
                            .gap(px(7.))
                            .child(dot(SUBTLE, 4.))
                            .child(small(runtime.title()).text_color(rgb(TEXT)))
                            .child(gap())
                            .child(evidence(detection.map(|d| d.runtime(runtime))))
                    })),
            )
            .child(self.realm_plan(cx))
            .child(rule())
            .child(
                small(if compact && !steps.is_empty() {
                    "准备顺序  ·  向下滚动查看"
                } else {
                    "准备顺序"
                })
                .text_color(rgb(GOLD)),
            )
            .when(steps.is_empty(), |d| {
                d.child(small("在左侧选择工具，查看它们共用的运行环境。"))
            })
            .children(steps.iter().enumerate().map(|(i, step)| {
                row()
                    .gap(px(10.))
                    .items_start()
                    .child(
                        row()
                            .size(px(21.))
                            .flex_shrink_0()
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
                            .child(div().text_size(px(14.)).child(step.title))
                            .child(small(step.detail)),
                    )
            }));
        let column = |id: &'static str, body: Div| {
            div()
                .id(id)
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .pr(px(4.))
                .child(body)
        };
        shell
            .child(
                row()
                    .w_full()
                    .h(px((height - 203.).min(if compact { 386. } else { 584. })))
                    .items_start()
                    .gap(px(if compact { 12. } else { 22. }))
                    .child(column("choose-tools", choices))
                    .child(column("tool-plan", plan)),
            )
            .child(rule())
            .child(
                row()
                    .gap(px(9.))
                    .child(glyph(I::Info, 16.).text_color(rgb(GREY)))
                    .child(div().flex_1().child(small(if !cfg!(windows) {
                        "当前平台仅可查看准备顺序。本机检测暂时只支持 Windows。"
                    } else if detection.is_some() {
                        "只检查常见入口，实际版本和运行状态需要另行确认。"
                    } else {
                        "点击检测只会查找本机程序入口，不运行、下载或安装软件。"
                    })))
                    .when(cfg!(windows), |d| {
                        d.child(action(
                            "detect",
                            Cmd::File(FileCmd::Detect),
                            if self.files.detecting {
                                "检测中…"
                            } else if detection.is_some() {
                                "重新检测"
                            } else {
                                "检测本机"
                            },
                            I::Activity,
                            cx,
                        ))
                    })
                    .child(
                        flat("plan-done", Cmd::File(FileCmd::Back), cx)
                            .h(px(35.))
                            .px(px(10.))
                            .text_size(px(13.))
                            .child(glyph(I::ArrowLeft, 15.))
                            .child("返回画布"),
                    ),
            )
    }
}
