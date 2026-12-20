use super::*;

impl Desk {
    pub(in crate::desk::account) fn billing_page(&self, width: f32, cx: &Context<Self>) -> Div {
        let a = &self.account;
        let b = &a.billing;
        let mut root = stack().min_w_0().gap(px(14.));
        let button = |id: &'static str, act: Action| self.account_action(id, Do::Billing(act), cx);
        let mut top = row().gap(px(10.)).child(control(
            button("bill-back", Action::Back),
            I::ArrowLeft,
            if b.detail.is_some() || b.form.is_some() {
                "返回明细"
            } else {
                "返回资料"
            },
            false,
        ));
        if let Some(form) = &b.form {
            return root
                .child(top.child(heading("筛选调用")).when(b.loading(), |d| {
                    d.child(small("正在查询…").text_color(rgb(BLUE)))
                }))
                .child(form.render(self, cx));
        }
        if let Some(i) = b.detail
            && let Some(data) = &b.entries
            && let Some(record) = data.page.records.get(i)
        {
            let time = record
                .created_at_unix
                .and_then(|t| data.clock.local_time(t))
                .unwrap_or_else(|| "未提供".into());
            return root
                .child(top.child(heading("调用详情")))
                .child(self.receipt(record, &time, width, cx));
        }
        for (id, label, tab, act) in [
            ("usage-chart", "用量概览", Tab::Overview, Action::Chart),
            ("usage-list", "调用明细", Tab::List, Action::List),
        ] {
            top = top.child(
                button(id, act)
                    .px(px(12.))
                    .h(px(34.))
                    .text_size(px(14.))
                    .when(b.tab == tab, |d| {
                        d.bg(rgb(ACTIVE))
                            .text_color(rgb(GOLD))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(label),
            );
        }
        top = top.child(gap());
        if b.task.is_some() {
            top = top.child(small("正在读取…").text_color(rgb(BLUE)));
        } else {
            top = top.child(control(
                button("usage-refresh", Action::Refresh),
                I::RefreshCw,
                "刷新",
                false,
            ));
        }
        root = root.child(top);
        let mut line = row().gap(px(7.));
        if a.realm == Realm::Xingmang {
            for (index, range) in UsageRange::ALL.into_iter().enumerate() {
                let custom = b.custom_dates();
                line = line.child(
                    self.account_action(
                        ("usage-range", index),
                        Do::Billing(Action::Range(range)),
                        cx,
                    )
                    .h(px(28.))
                    .px(px(10.))
                    .text_size(px(13.))
                    .when(!custom && range == b.range, |d| {
                        d.bg(rgb(ROLL)).text_color(rgb(MINT))
                    })
                    .child(range.label()),
                );
            }
        } else {
            line = line.child(badge(
                if b.tab == Tab::List {
                    "历史站 · 本地日期"
                } else {
                    "历史站 · 累计数据"
                },
                BLUE,
            ));
        }
        line = line.child(gap());
        if b.tab == Tab::List {
            if b.entries.as_ref().is_some_and(|d| !d.filters.is_empty()) {
                line = line.child(
                    button("usage-clear", Action::Reset)
                        .text_size(px(13.))
                        .text_color(rgb(GOLD))
                        .child("清除筛选"),
                );
            }
            line = line.child(control(
                button("usage-filter", Action::Filters),
                I::ListFilter,
                "筛选",
                false,
            ));
            root = root.child(line);
            if let Some(entries) = &b.entries {
                return root.child(self.usage_list(entries, width, cx));
            }
        } else if let Some(view) = &b.overview {
            line = line.child(small(format!("更新于 {}", view.loaded_at)));
            return root.child(line).child(super::chart::overview(view, width));
        }
        root.child(panel().p(px(24.)).child(small(if b.task.is_some() {
            "正在读取当前账号的用量与订阅。"
        } else {
            "暂无可显示的资料，可点刷新重新读取。"
        })))
    }
}
