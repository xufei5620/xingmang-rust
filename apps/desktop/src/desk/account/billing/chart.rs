use super::*;
use xingmang_billing_core::{
    projection::{BillingPreference, RunwayHint},
    usage::{UsageReport, usage_cost_text},
};

pub(super) fn metrics(data: [(&'static str, String, u32); 4], width: f32) -> Div {
    let mut root = panel().flex_row().py(px(16.)).items_center();
    for (i, (label, value, tint)) in data.into_iter().enumerate() {
        if i > 0 {
            root = root.child(div().h(px(39.)).w(px(1.)).bg(rgb(BORDER)))
        }
        let size = if value.len() as f32 * 12. > (width / 4. - 35.) {
            14.
        } else if width < 810. {
            18.
        } else {
            22.
        };
        root = root.child(
            stack()
                .flex_1()
                .min_w_0()
                .px(px(if width < 810. { 12. } else { 20. }))
                .gap(px(6.))
                .child(small(label))
                .child(
                    div()
                        .text_size(px(size))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tint))
                        .child(value),
                ),
        );
    }
    root
}

fn bars(report: &UsageReport) -> Div {
    let mut header = row().gap(px(8.)).child(heading("消费趋势")).child(gap());
    if let Some(daily) = report.daily_average_text() {
        header = header.child(small(daily));
    }
    let root = panel().p(px(18.)).gap(px(12.)).min_w_0().child(header);
    let Some(scale) = &report.scale else {
        return root.child(small("额度换算单位暂不可用，未计算消费金额。"));
    };
    let max = report
        .bars
        .iter()
        .map(|b| b.totals.quota)
        .max()
        .unwrap_or_default();
    let mut chart = row().w_full().items_end().gap(px(4.));
    for (index, b) in report.bars.iter().enumerate() {
        let fraction = b.cost.map_or(0., |amount| scale.fraction(amount)) as f32;
        let height = if b.totals.quota > 0 {
            (fraction * 120.).clamp(3., 120.)
        } else {
            0.
        };
        let tint = if max > 0 && b.totals.quota == max {
            GOLD
        } else {
            MINT
        };
        let label = usage_cost_text(b.cost);
        let info = format!(
            "{}    {} 次    {} Token",
            b.segment.title,
            digits(b.totals.requests),
            digits(b.totals.tokens)
        );
        let col = stack()
            .id(("usage-column", index))
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .tooltip(move |w, cx| Tooltip::new(info.clone()).build(w, cx))
            .child(
                stack()
                    .w_full()
                    .h(px(150.))
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        small(label)
                            .text_color(rgb(TEXT))
                            .text_size(px(11.))
                            .truncate(),
                    )
                    .child(
                        div()
                            .rounded_t(px(5.))
                            .w(relative(0.6))
                            .max_w(px(40.))
                            .h(px(height))
                            .bg(rgb(tint)),
                    ),
            )
            .child(small(b.segment.label.clone()).truncate());
        chart = chart.child(col)
    }
    root.child(chart)
}

fn models(report: &UsageReport) -> Div {
    let mut tile = panel().min_w_0().p(px(18.)).gap(px(13.)).child(
        row()
            .gap(px(8.))
            .child(heading("模型花费"))
            .child(gap())
            .child(small("前五名")),
    );
    if report.top_models.is_empty() {
        return tile.child(small("此时段没有模型用量。"));
    }
    for (index, m) in report.top_models.iter().enumerate() {
        let tint = [MINT, BLUE, GOLD, 0xbaace3, 0x76aeca][index % 5];
        let name = m.model.clone();
        let hint = m.title();
        tile = tile.child(
            stack()
                .id(("usage-model", index))
                .gap(px(5.))
                .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                .child(
                    row()
                        .gap(px(9.))
                        .child(dot(tint, 7.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(13.))
                                .truncate()
                                .child(name),
                        )
                        .child(small(usage_cost_text(m.cost)).text_color(rgb(TEXT)))
                        .child(small(format!("{}%", m.percent)).w(px(38.)).text_right()),
                )
                .child(
                    div().rounded(px(2.)).h(px(3.)).bg(rgb(ROLL)).child(
                        div()
                            .h_full()
                            .rounded(px(2.))
                            .bg(rgb(tint))
                            .w(relative(m.percent as f32 / 100.)),
                    ),
                ),
        );
    }
    tile
}

fn subscription(view: &Overview) -> Div {
    let mut line = row()
        .gap(px(10.))
        .child(glyph(I::CalendarDays, 18.).text_color(rgb(BLUE)));
    let mut footer = None;
    if let Some(plan) = &view.plan {
        let name = plan.name.as_deref().unwrap_or("有效订阅");
        line = line
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name.to_owned()),
            )
            .child(small(format!("至 {}", plan.ends_at)).flex_shrink_0())
            .when(plan.short, |d| d.child(badge("请留意余量与到期日", GOLD)));
        if let (Some(used), Some(total)) = (plan.used_micro_usd, plan.total_micro_usd)
            && total > 0
        {
            footer = Some(format!(
                "已用 {}  /  {}",
                wallet(Some(used)),
                wallet(Some(total))
            ));
        }
    } else {
        line = line.child(small(if view.subscription_known {
            "暂无有效订阅"
        } else {
            "尚未读到订阅状态"
        }))
    }
    if let Some(preference) = view.preference {
        line = line.child(gap()).child(badge(
            match preference {
                BillingPreference::SubscriptionOnly => "仅用订阅",
                BillingPreference::SubscriptionFirst => "优先订阅",
                BillingPreference::WalletOnly => "仅用钱包",
                BillingPreference::WalletFirst => "优先钱包",
            },
            BLUE,
        ))
    }
    let mut box_view = panel().p(px(17.)).gap(px(12.)).child(line);
    let basis = if view.plan.is_some()
        && matches!(
            view.preference,
            Some(BillingPreference::SubscriptionFirst | BillingPreference::WalletFirst)
        ) {
        "按订阅和钱包合计"
    } else {
        "按近七天用量"
    };
    let hint = view.estimate.and_then(|v| v.hint()).map(|hint| match hint {
        RunwayHint::Empty => "可用额度已用尽".to_owned(),
        RunwayHint::UnderOneDay => format!("{basis}估算，剩余不足一天"),
        RunwayHint::Days(n) => format!("{basis}估算，还可用约 {n} 天"),
        RunwayHint::OverOneYear => format!("{basis}估算，还可用一年以上"),
    });
    if footer.is_some() || hint.is_some() {
        let color = if view.estimate.is_some_and(|v| v.low) {
            GOLD
        } else {
            MINT
        };
        box_view = box_view.child(
            row()
                .gap(px(16.))
                .when_some(footer, |d, s| d.child(small(s)))
                .child(gap())
                .when_some(hint, |d, s| d.child(small(s).text_color(rgb(color)))),
        );
    }
    box_view
}

pub(super) fn overview(view: &Overview, width: f32) -> Div {
    let mut root = stack().gap(px(14.));
    let historical = matches!(view.spend, Spend::AllTime { .. });
    let (amount, requests, tokens) = match &view.spend {
        Spend::Trend(report) => (
            usage_cost_text(report.cost),
            report.totals.requests,
            report.totals.tokens,
        ),
        Spend::AllTime {
            cost_usd,
            requests,
            tokens,
        } => (cost(Some(*cost_usd)), *requests, *tokens),
    };
    root = root.child(metrics(
        [
            ("钱包余额", wallet(view.wallet_micro_usd), GOLD),
            (
                if historical {
                    "累计花费"
                } else {
                    "所选时段花费"
                },
                amount,
                TEXT,
            ),
            ("请求次数", digits(requests), TEXT),
            ("Token 用量", digits(tokens), TEXT),
        ],
        width,
    ));
    if view.skipped > 0 {
        root = root.child(
            small(format!(
                "有 {} 条记录未计入，以下结果不完整。",
                view.skipped
            ))
            .text_color(rgb(GOLD)),
        );
    }
    if let Spend::Trend(report) = &view.spend {
        if width > 910. {
            root = root.child(
                div()
                    .flex()
                    .gap(px(14.))
                    .child(bars(report).flex_1())
                    .child(models(report).w(px((width * 0.345).min(410.)))),
            );
        } else {
            root = root.child(bars(report)).child(models(report));
        }
    } else {
        root = root.child(small(
            "历史站提供全部时间的累计数据。按日期查询请打开「调用明细」。",
        ));
    }
    root.child(subscription(view))
}
