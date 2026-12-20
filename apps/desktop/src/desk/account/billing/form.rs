use super::*;

struct Field {
    label: &'static str,
    input: Entity<InputState>,
    write: fn(&mut Filters, String),
    _subscription: Subscription,
}

pub(super) struct Editor {
    fields: Vec<Field>,
}
impl Editor {
    pub fn new(realm: Realm, filters: Filters, w: &mut Window, cx: &mut Context<Desk>) -> Self {
        let mut fields = Vec::new();
        let mut field = |label,
                         placeholder: &'static str,
                         initial: String,
                         write: fn(&mut Filters, String)| {
            let input = cx.new(|c| {
                let mut input = InputState::new(w, c)
                    .placeholder(placeholder)
                    .validate(|s, _| s.len() <= 1024 && !s.chars().any(char::is_control));
                input.set_value(initial, w, c);
                input
            });
            let subscription = cx.subscribe_in(&input, w, |desk, input, event, w, c| {
                if matches!(event, InputEvent::PressEnter { .. }) && !input.read(c).is_composing() {
                    desk.account_do(Do::Billing(Action::Apply), w, c);
                }
            });
            fields.push(Field {
                label,
                input,
                write,
                _subscription: subscription,
            });
        };
        field(
            "模型",
            "按模型名称查找",
            filters.model_name,
            |f, s| f.model_name = s,
        );
        if realm == Realm::Xingmang {
            field(
                "日志类型",
                "2 为消费，5 为失败，留空不限",
                filters.log_type,
                |f, s| f.log_type = s,
            );
        } else {
            field(
                "扣费来源",
                "0 为钱包，1 为订阅，留空不限",
                filters.billing_type,
                |f, s| f.billing_type = s,
            );
        }
        field("开始日期", "YYYY-MM-DD", filters.start, |f, s| {
            f.start = s
        });
        field("结束日期", "YYYY-MM-DD", filters.end, |f, s| f.end = s);
        if realm == Realm::Xingmang {
            field(
                "密钥名称",
                "输入名称，请勿输入密钥",
                filters.token_name,
                |f, s| f.token_name = s,
            );
            field("分组", "按名称查找", filters.group, |f, s| {
                f.group = s
            });
            field(
                "请求编号",
                "完整编号",
                filters.request_id,
                |f, s| f.request_id = s,
            );
            field(
                "上游请求编号",
                "完整编号",
                filters.upstream_request_id,
                |f, s| f.upstream_request_id = s,
            );
        } else {
            field("密钥编号", "正整数", filters.api_key_id, |f, s| {
                f.api_key_id = s
            });
            field("分组编号", "正整数", filters.group_id, |f, s| {
                f.group_id = s
            });
        }
        Self { fields }
    }
    pub fn read(&self, cx: &App) -> Filters {
        let mut result = Filters::default();
        for f in &self.fields {
            (f.write)(&mut result, f.input.read(cx).value().to_string());
        }
        result
    }
    pub fn composing(&self, cx: &App) -> bool {
        self.fields.iter().any(|f| f.input.read(cx).is_composing())
    }
    pub fn editing(&self, w: &Window, cx: &App) -> bool {
        self.fields
            .iter()
            .any(|f| f.input.read(cx).focus_handle(cx).is_focused(w))
    }
    #[cfg(feature = "ui-tests")]
    pub(super) fn field(&self, index: usize) -> Entity<InputState> {
        self.fields[index].input.clone()
    }

    pub fn render(&self, desk: &Desk, cx: &Context<Desk>) -> Div {
        let primary = desk.account.realm == Realm::Xingmang;
        let b = &desk.account.billing;
        let tip = if primary {
            "日期按本机时区计算，支持 YYYY-MM-DDTHH:MM。请求编号仅筛选明细，合计不按编号筛选。"
        } else {
            "日期含结束日，留空时自动查询最近七天。筛选只适用于当前账号。"
        };
        let mut body = panel()
            .p(px(18.))
            .gap(px(14.))
            .child(small(tip).line_height(px(20.)));
        for pair in self.fields.chunks(2) {
            let mut line = row().gap(px(16.));
            for f in pair {
                let input = Styled::h(
                    Input::new(&f.input)
                        .aria_label(f.label)
                        .disabled(b.task.is_some())
                        .cleanable(true),
                    px(35.),
                )
                .w_full()
                .font_family(FONT)
                .text_size(px(13.))
                .rounded(px(7.))
                .bg(rgb(NIGHT));
                line = line.child(
                    stack()
                        .flex_1()
                        .min_w_0()
                        .gap(px(5.))
                        .child(small(f.label))
                        .child(input),
                );
            }
            body = body.child(line);
        }
        let hint = if primary {
            "类型可填 0 至 7，0 表示全部。"
        } else {
            "密钥和分组请填写数字编号。"
        };
        body.child(rule()).child(
            row()
                .gap(px(10.))
                .child(small(hint))
                .child(gap())
                .child(control(
                    desk.account_action("usage-reset", Do::Billing(Action::Reset), cx),
                    I::RotateCcw,
                    "重置",
                    false,
                ))
                .child(control(
                    desk.account_action("usage-apply", Do::Billing(Action::Apply), cx),
                    I::Search,
                    "应用筛选",
                    true,
                )),
        )
    }
}
