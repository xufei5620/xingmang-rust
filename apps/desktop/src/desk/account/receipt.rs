//! Render only the customer-visible fields of a single usage snapshot.
use super::billing::cost;
use super::view::panel;
use super::*;
use xingmang_account_service::details::*;

fn fact(label: &'static str, value: impl Into<String>) -> Div {
    let value: String = value.into();
    row()
        .items_start()
        .min_w_0()
        .gap(px(10.))
        .line_height(px(20.))
        .child(small(label).w(px(102.)).flex_shrink_0())
        .child(div().flex_1().min_w_0().text_size(px(14.)).child(value))
}

// A request ID can be one unbroken string of 512 characters. Insert visual
// line breaks only in the displayed copy. The action uses the original ID.
fn wrapped(text: &str, width: f32) -> String {
    let limit = ((width - 200.) / 14.).max(12.) as usize;
    let mut out = String::with_capacity(text.len());
    for (i, ch) in text.chars().enumerate() {
        if i > 0 && i % limit == 0 {
            out.push('\n');
        }
        out.push(ch);
    }
    out
}

fn section(title: &'static str) -> Div {
    panel()
        .p(px(16.))
        .gap(px(10.))
        .child(heading(title))
        .child(rule())
}

fn figures<T, const N: usize>(
    values: [(&'static str, Option<T>); N],
    display: impl Fn(T) -> String,
) -> Option<Div> {
    let mut items = values
        .into_iter()
        .filter_map(|(name, value)| value.map(|v| (name, display(v))))
        .peekable();
    items.peek()?;
    let mut grid = stack().gap(px(8.));
    while let Some((name, value)) = items.next() {
        // Keep full precision, even if one value needs both columns.
        let mut line = row()
            .items_start()
            .gap(px(16.))
            .child(fact(name, value.clone()).flex_1());
        if value.len() <= 16
            && items.peek().is_some_and(|(_, v)| v.len() <= 16)
            && let Some((name, value)) = items.next()
        {
            line = line.child(fact(name, value).flex_1());
        }
        grid = grid.child(line);
    }
    Some(grid)
}

fn usd(value: f64) -> String {
    cost(Some(value))
}

fn rates(p: &UsageUnitPrices) -> Option<Div> {
    figures(
        [
            ("输入", p.input),
            ("输出", p.output),
            ("缓存读取", p.cache_read),
            ("缓存写入", p.cache_creation),
            ("写入 5 分钟", p.cache_creation_5m),
            ("写入 1 小时", p.cache_creation_1h),
            ("图像输入", p.image_input),
            ("图像输出", p.image_output),
            ("音频输入", p.audio_input),
            ("音频输出", p.audio_output),
        ],
        usd,
    )
}

fn tier_view(tier: &UsageTier, width: f32) -> Div {
    let conditions = tier.conditions.iter().map(|condition| {
        let name = match condition.variable {
            "input" => "输入",
            "output" => "输出",
            "length" => "长度",
            other => other,
        };
        format!("{name} {} {}", condition.operator, condition.value)
    });
    stack()
        .min_w_0()
        .gap(px(8.))
        .p(px(12.))
        .rounded(px(9.))
        .bg(rgb(if tier.matched { ACTIVE } else { NIGHT }))
        .child(
            row()
                .gap(px(10.))
                .when(tier.matched, |d| d.child(badge("本次命中", GOLD)))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .line_height(px(21.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if tier.label.is_empty() {
                            "未命名档位".to_owned()
                        } else {
                            wrapped(&tier.label, width)
                        }),
                ),
        )
        .when(!tier.conditions.is_empty(), |d| {
            d.child(small(conditions.collect::<Vec<_>>().join(" 且 ")).line_height(px(20.)))
        })
        .when_some(rates(&tier.prices), |d, rates| d.child(rates))
}

fn pricing(details: &UsageDetails, width: f32) -> Option<Div> {
    let p = &details.pricing;
    let mode = match p.mode {
        UsageBillingMode::Token => Some("按 Token"),
        UsageBillingMode::PerRequest => Some("按次"),
        UsageBillingMode::Image => Some("按图像"),
        UsageBillingMode::Tiered => Some("分档计费"),
        UsageBillingMode::Unknown => None,
    };
    let source = details.billing_type.map(|kind| match kind {
        UsageBillingType::Balance => "余额",
        UsageBillingType::Subscription => "订阅",
    });
    let meta = [
        ("计费方式", mode.map(str::to_owned)),
        ("扣费来源", source.map(str::to_owned)),
        ("每次单价", p.per_call_usd.map(usd)),
        ("分组倍率", details.group_ratio.map(|v| format!("{v}×"))),
        (
            "用户分组倍率",
            details.user_group_ratio.map(|v| format!("{v}×")),
        ),
        (
            "长上下文计费",
            details
                .long_context_billing_applied
                .map(|v| if v { "已应用" } else { "未应用" }.to_owned()),
        ),
    ];
    let meta = figures(meta, |value| value);
    let prices = p.unit_prices.as_ref().and_then(rates);
    if meta.is_none() && prices.is_none() && p.tiers.is_empty() && p.matched_tier.is_none() {
        return None;
    }
    let mut view = section("计费明细").when_some(meta, |d, meta| d.child(meta));
    if let Some(name) = &p.matched_tier {
        view = view.child(fact("服务返回档位", wrapped(name, width)));
    }
    if !p.tiers.is_empty() {
        view = view
            .child(small("各档单价按每百万 Token 计，未计入倍率。"))
            .children(p.tiers.iter().map(|tier| tier_view(tier, width)));
    } else if let Some(prices) = prices {
        view = view
            .child(small("每百万 Token 单价，未计入倍率。"))
            .child(prices);
    }
    Some(view)
}

fn usage(record: &UsageRecord) -> Option<Div> {
    let d = &record.details;
    let tokens = figures(
        [
            ("输入", record.prompt_tokens),
            ("输出", record.completion_tokens),
            ("缓存读取", d.cache_tokens),
            ("缓存写入", d.cache_creation_tokens),
            ("写入 5 分钟", d.cache_creation_tokens_5m),
            ("写入 1 小时", d.cache_creation_tokens_1h),
            ("图像输入", d.image_input_tokens),
            ("图像输出", d.image_output_tokens),
        ],
        |n| n.to_string(),
    )?;
    Some(section("Token 用量").child(tokens))
}

fn breakdown(c: &UsageCosts) -> Option<Div> {
    let parts = figures(
        [
            ("输入费用", c.input),
            ("输出费用", c.output),
            ("缓存读取", c.cache_read),
            ("缓存写入", c.cache_creation),
            ("图像输入", c.image_input),
            ("图像输出", c.image_output),
        ],
        usd,
    );
    // The summary already displays the total when actual cost is missing.
    let before = c.total.filter(|_| c.actual.is_some());
    if parts.is_none() && before.is_none() {
        return None;
    }
    Some(
        section("费用构成")
            .when_some(parts, |d, parts| d.child(parts))
            .when(c.image_input.is_some() || c.image_output.is_some(), |d| {
                d.child(small(
                    "图像费用可能已包含在输入或输出费用中，合计以服务返回值为准。",
                ))
            })
            .when_some(before, |d, total| d.child(fact("总费用", usd(total)))),
    )
}

fn stream_view(stream: &UsageStreamStatus) -> Option<Div> {
    let fields = [
        ("流状态", stream.status.map(str::to_owned)),
        ("结束原因", stream.end_reason.map(str::to_owned)),
        ("错误次数", stream.error_count.map(|n| n.to_string())),
        ("结束错误", stream.end_error.map(str::to_owned)),
    ];
    if fields.iter().all(|(_, value)| value.is_none()) && stream.errors.is_empty() {
        return None;
    }
    Some(
        section("流式响应")
            .children(
                fields
                    .into_iter()
                    .filter_map(|(k, v)| v.map(|v| fact(k, v))),
            )
            .children(
                stream
                    .errors
                    .iter()
                    .enumerate()
                    .map(|(i, error)| fact("错误详情", format!("{}. {error}", i + 1))),
            ),
    )
}

impl Desk {
    pub(super) fn receipt(
        &self,
        record: &UsageRecord,
        when: &str,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let d = &record.details;
        let request = record.request_id.as_deref().filter(|id| !id.is_empty());
        let color = match record.status {
            UsageStatus::Success => MINT,
            UsageStatus::FailedCharged | UsageStatus::FailedFree | UsageStatus::FailedUnknown => {
                GOLD
            }
            _ => BLUE,
        };
        let title = row()
            .gap(px(12.))
            .child(badge(record.status.label(), color))
            .child(small(when.to_owned()))
            .child(gap())
            .when(request.is_some(), |d| {
                d.child(
                    self.account_action("usage-copy", Do::CopyRequest, cx)
                        .aria_label("复制请求编号")
                        .h(px(30.))
                        .px(px(9.))
                        .text_size(px(13.))
                        .text_color(rgb(BLUE))
                        .child("复制请求编号"),
                )
            });
        let mut summary = panel().p(px(16.)).gap(px(9.)).child(title).child(rule());
        if matches!(
            record.status,
            UsageStatus::Success | UsageStatus::FailedCharged
        ) {
            let label = match &d.costs {
                Some(c) if c.actual.is_none() => "总费用",
                _ => "实际费用",
            };
            summary = summary.child(fact(
                label,
                record.cost_usd.map_or_else(|| "未提供".into(), usd),
            ));
        }
        let fields = [
            ("失败原因", record.failure_reason),
            ("模型", record.model.as_deref().or(Some("未提供"))),
            ("请求编号", request.or(Some("未提供"))),
            ("上游请求编号", record.upstream_request_id.as_deref()),
            ("上游模型", d.upstream_model.as_deref()),
            ("密钥名称", record.key_name.as_deref()),
            ("分组", record.group.as_deref()),
            ("推理强度", d.reasoning_effort.as_deref()),
            ("服务等级", d.service_tier.as_deref()),
            ("图像尺寸", d.image_size.as_deref()),
        ];
        let times = figures(
            [
                ("耗时", record.duration_ms),
                ("首次响应", d.first_response_time_ms),
            ],
            |ms| format!("{ms} 毫秒"),
        );
        summary = summary
            .children(
                fields
                    .into_iter()
                    .filter_map(|(k, v)| v.map(|v| fact(k, wrapped(v, width)))),
            )
            .when_some(d.image_count, |d, count| {
                d.child(fact("图像数量", format!("{count} 张")))
            })
            .when_some(record.is_stream, |d, stream| {
                d.child(fact("响应方式", if stream { "流式" } else { "非流式" }))
            })
            .when_some(times, |d, times| d.child(times));
        stack()
            .w_full()
            .min_w_0()
            .gap(px(if width < 740. { 12. } else { 16. }))
            .child(summary)
            .when_some(d.stream_status.as_ref().and_then(stream_view), |d, v| {
                d.child(v)
            })
            .when_some(usage(record), |d, v| d.child(v))
            .when_some(d.costs.as_ref().and_then(breakdown), |d, v| d.child(v))
            .when_some(pricing(d, width), |d, v| d.child(v))
    }
}
