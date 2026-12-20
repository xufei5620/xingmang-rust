//! Native views only. The controller owns credentials and all account transitions.
use super::*;

const MASK: &str = "••••••••";

pub(super) fn panel() -> Div {
    stack()
        .min_w_0()
        .rounded(px(13.))
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(RAIL))
}

fn legal_title(doc: Legal) -> &'static str {
    match doc {
        Legal::Terms => "用户协议",
        Legal::Privacy => "隐私政策",
    }
}

impl Desk {
    pub(in crate::desk) fn account_page(&self, width: f32, cx: &Context<Self>) -> Div {
        let a = &self.account;
        let realm = match a.realm {
            Realm::Xingmang => "星芒账号",
            Realm::Legacy => "历史账号",
        };
        let mode = if a.online {
            badge("联网 · 仅本次运行", GOLD)
        } else {
            badge("离线练习 · 仅示例", BLUE)
        };
        let content = match a.page {
            Screen::Legal(doc) => self.legal_page(doc, cx),
            Screen::Profile => self.profile_page(width, cx),
            Screen::Billing => self.billing_page(width, cx),
            Screen::Login | Screen::Register if a.ask => self.confirm_agreement(cx),
            _ => self.account_form(width, cx),
        };
        stack()
            .gap(px(if width < 740. { 12. } else { 18. }))
            .child(
                row()
                    .gap(px(12.))
                    .child(heading(realm))
                    .child(mode)
                    .when(a.busy, |d| d.child(small("处理中…").text_color(rgb(GOLD))))
                    .child(gap())
                    .child(small("关闭工作台或退出登录后，本机不保留账号。")),
            )
            .when_some(a.notice, |d, message| {
                d.child(
                    small(message)
                        .w_full()
                        .px(px(14.))
                        .py(px(9.))
                        .rounded(px(8.))
                        .line_height(px(20.))
                        .bg(rgb(ACTIVE))
                        .text_color(rgb(GOLD)),
                )
            })
            .child(content)
    }

    pub(super) fn account_action(
        &self,
        id: impl Into<ElementId>,
        action: Do,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if self.account.busy
            || (self.account.billing.loading()
                && !matches!(action, Do::Billing(billing::Action::Back) | Do::Logout))
        {
            return row()
                .id(id)
                .gap(px(8.))
                .rounded(px(8.))
                .flex_shrink_0()
                .opacity(0.55);
        }
        interactive(id, move |s, w, c| s.account_do(action, w, c), cx)
    }

    fn account_form(&self, width: f32, cx: &Context<Self>) -> Div {
        let a = &self.account;
        let compact = width < 740.;
        let pad = if compact { 16. } else { 26. };
        let mut form = stack()
            .flex_1()
            .min_w_0()
            .p(px(pad))
            .justify_center()
            .gap(px(if compact { 11. } else { 16. }));
        let (title, icon, help) = match a.page {
            Screen::Register => {
                form = self.registration_fields(form, cx);
                (
                    "注册账号",
                    I::CirclePlus,
                    if a.online {
                        "提交后会创建星芒账号并尝试登录。请使用能收到邮件的邮箱。"
                    } else {
                        "使用预设资料练习注册，不会发送邮件或创建真实账号。"
                    },
                )
            }
            Screen::Factor => {
                form = form
                    .child(self.account_field(
                        if a.backup { "备用码" } else { "验证码" },
                        &a.fields.factor,
                        if a.backup { MASK } else { "123456" },
                    ))
                    .child(
                        row().child(
                            self.account_action("account-backup", Do::Backup, cx)
                                .h(px(29.))
                                .text_size(px(13.))
                                .text_color(rgb(BLUE))
                                .child(if a.backup {
                                    "改用验证器"
                                } else {
                                    "改用备用码"
                                }),
                        ),
                    )
                    .child(control(
                        self.account_action("account-verify", Do::Verify, cx),
                        I::Check,
                        if a.online {
                            "验证并登录"
                        } else {
                            "练习验证"
                        },
                        true,
                    ));
                let hint = match (a.online, a.backup) {
                    (false, _) => "使用示例验证码或备用码练习登录。验证后可查看示例资料。",
                    (true, true) => "请填写开启两步验证时取得的备用码。",
                    (true, false) => "请填写验证器当前显示的 6 位数字。",
                };
                ("两步验证", I::Lock, hint)
            }
            Screen::Login => {
                let (label, hint) = match (a.realm, a.online) {
                    (Realm::Legacy, _) => ("注册邮箱", "历史账号仅支持使用注册邮箱登录。"),
                    (Realm::Xingmang, true) => {
                        ("邮箱或用户名", "使用星芒账号登录后，可查看个人资料和额度。")
                    }
                    (Realm::Xingmang, false) => {
                        ("邮箱或用户名", "使用示例账号练习登录，下一步体验两步验证。")
                    }
                };
                form = form
                    .child(self.account_field(label, &a.fields.login, SAMPLE_EMAIL))
                    .child(self.account_field("密码", &a.fields.password, MASK))
                    .child(self.agreement_links(true, cx))
                    .child(control(
                        self.account_action("account-login", Do::Login, cx),
                        I::ArrowRight,
                        if a.online { "登录" } else { "练习登录" },
                        true,
                    ));
                ("账号登录", I::Lock, hint)
            }
            Screen::Legal(_) | Screen::Profile | Screen::Billing => unreachable!(),
        };
        let aside = stack()
            .w(px((width * 0.33).min(335.)))
            .flex_shrink_0()
            .p(px(pad))
            .gap(px(12.))
            .bg(rgb(home::INK))
            .child(glyph(icon, 23.).text_color(rgb(GOLD)))
            .child(heading(title))
            .child(small(help).text_size(px(13.)).line_height(px(21.)))
            .child(gap())
            .when(!matches!(a.page, Screen::Login), |d| {
                d.child(control(
                    self.account_action("account-open-login", Do::OpenLogin, cx),
                    I::ArrowLeft,
                    "返回登录",
                    false,
                ))
            })
            .when(
                matches!(a.page, Screen::Login) && a.realm.supports_registration(),
                |d| {
                    d.child(control(
                        self.account_action("account-open-register", Do::OpenRegister, cx),
                        I::CirclePlus,
                        if a.online {
                            "注册账号"
                        } else {
                            "练习注册"
                        },
                        false,
                    ))
                },
            );
        panel()
            .flex_row()
            .overflow_hidden()
            .child(aside)
            .child(form)
    }

    fn account_field(
        &self,
        label: &'static str,
        field: &Entity<InputState>,
        example: &'static str,
    ) -> Div {
        let line = row()
            .gap(px(10.))
            .min_w_0()
            .child(small(label).w(px(98.)).flex_shrink_0().text_size(px(13.)));
        // The default preview never asks for personal data.
        #[cfg(any(feature = "online-account", feature = "ui-tests"))]
        if self.account.editable() {
            let input = Styled::h(
                Input::new(field)
                    .aria_label(label)
                    .disabled(self.account.busy),
                px(36.),
            )
            .w_full()
            .bg(rgb(NIGHT))
            .font_family(FONT)
            .text_size(px(14.))
            .rounded(px(8.));
            return line.child(div().flex_1().min_w_0().child(input));
        }
        #[cfg(not(any(feature = "online-account", feature = "ui-tests")))]
        let _ = field;
        line.child(
            row()
                .flex_1()
                .min_w_0()
                .h(px(36.))
                .px(px(11.))
                .rounded(px(8.))
                .bg(rgb(NIGHT))
                .border_1()
                .border_color(rgb(BORDER))
                .child(div().min_w_0().truncate().child(example)),
        )
    }

    fn registration_fields(&self, form: Div, cx: &Context<Self>) -> Div {
        let a = &self.account;
        let Some(policy) = a.policy.filter(|p| p.check().is_ok()) else {
            let reason = a
                .policy
                .and_then(|p| p.check().err())
                .map(|e| e.message())
                .unwrap_or(if a.busy {
                    "正在读取注册要求…"
                } else {
                    "暂未取得注册要求，请重新读取。"
                });
            return form
                .when(a.notice != Some(reason), |d| d.child(small(reason)))
                .when(!a.busy, |d| {
                    d.child(control(
                        self.account_action("account-reload-policy", Do::ReloadPolicy, cx),
                        I::ArrowRight,
                        "重新读取",
                        false,
                    ))
                });
        };
        form.child(self.account_field("邮箱", &a.fields.email, SAMPLE_EMAIL))
            .child(self.account_field("用户名", &a.fields.username, "preview"))
            .child(self.account_field("密码 8–20 位", &a.fields.password, MASK))
            .when(policy.email_verification, |d| {
                let left = a.countdown();
                let line = self.account_field("邮箱验证码", &a.fields.code, "123456");
                d.child(if left == 0 {
                    line.child(control(
                        self.account_action("account-send-code", Do::SendCode, cx),
                        I::ArrowRight,
                        "获取验证码",
                        false,
                    ))
                } else {
                    line.child(
                        small(format!("{left} 秒后重发"))
                            .flex_shrink_0()
                            .w(px(117.))
                            .text_center(),
                    )
                })
            })
            .child(self.account_field("邀请码（可选）", &a.fields.invite, "未填写"))
            .child(self.agreement_links(true, cx))
            .child(control(
                self.account_action("account-register", Do::Register, cx),
                I::CirclePlus,
                if a.online {
                    "注册并登录"
                } else {
                    "完成注册练习"
                },
                true,
            ))
    }

    fn agreement_links(&self, checkbox: bool, cx: &Context<Self>) -> Div {
        let agreed = self.account.agreed;
        row()
            .gap(px(4.))
            .text_size(px(13.))
            .when(checkbox, |d| {
                d.child(
                    self.account_action("account-agree", Do::Agree, cx)
                        .aria_label(if agreed {
                            "取消同意协议"
                        } else {
                            "同意协议"
                        })
                        .h(px(30.))
                        .gap(px(6.))
                        .child(
                            glyph(if agreed { I::CircleCheck } else { I::Circle }, 16.)
                                .text_color(rgb(if agreed { GOLD } else { GREY })),
                        )
                        .child("我已阅读并同意"),
                )
            })
            .children(
                [
                    ("account-terms", Legal::Terms),
                    ("account-privacy", Legal::Privacy),
                ]
                .map(|(id, doc)| {
                    self.account_action(id, Do::Legal(doc), cx)
                        .h(px(30.))
                        .text_color(rgb(BLUE))
                        .child(format!("《{}》", legal_title(doc)))
                }),
            )
    }

    fn confirm_agreement(&self, cx: &Context<Self>) -> Div {
        let register = matches!(self.account.page, Screen::Register);
        let action = match (self.account.online, register) {
            (true, true) => "同意并注册登录",
            (true, false) => "同意并登录",
            (false, _) => "同意并继续练习",
        };
        panel()
            .p(px(24.))
            .gap(px(14.))
            .child(heading("请确认协议"))
            .child(small(
                "请先阅读以下文件。选择取消可返回表单，保留本次填写的内容。",
            ))
            .child(self.agreement_links(false, cx))
            .child(rule())
            .child(
                row()
                    .gap(px(10.))
                    .justify_end()
                    .child(control(
                        self.account_action("account-decline", Do::Decline, cx),
                        I::X,
                        "取消",
                        false,
                    ))
                    .child(control(
                        self.account_action("account-confirm", Do::Confirm, cx),
                        I::Check,
                        action,
                        true,
                    )),
            )
    }

    fn legal_page(&self, doc: Legal, cx: &Context<Self>) -> Div {
        let a = &self.account;
        let n = a.document.len();
        let page = a.doc_page;
        let back = |id| {
            control(
                self.account_action(id, Do::Return, cx),
                I::ArrowLeft,
                "返回",
                false,
            )
        };
        let root = stack().gap(px(14.)).child(
            row()
                .gap(px(14.))
                .child(back("account-return"))
                .child(heading(legal_title(doc)))
                .child(gap())
                .when(page < n, |d| {
                    d.child(small(format!("第 {} 页 / 共 {n} 页", page + 1)))
                }),
        );
        let Some(text) = a.document.get(page) else {
            return root.child(
                panel()
                    .gap(px(14.))
                    .p(px(24.))
                    .items_start()
                    .child(small(if a.busy {
                        "正在读取正文…"
                    } else {
                        "暂时无法显示正文。"
                    }))
                    .when(!a.busy, |d| {
                        d.child(control(
                            self.account_action("account-retry-doc", Do::RetryDoc, cx),
                            I::BookOpen,
                            "重新读取",
                            false,
                        ))
                    }),
            );
        };
        let root = root.child(
            panel().p(px(22.)).child(
                div()
                    .w_full()
                    .min_w_0()
                    .line_height(px(24.))
                    .child(text.clone()),
            ),
        );
        if n == 1 && text.chars().count() <= 250 && text.lines().count() <= 6 {
            return root;
        }
        root.child(
            row()
                .gap(px(10.))
                .child(back("account-return-bottom"))
                .child(gap())
                .when(page > 0, |d| {
                    d.child(control(
                        self.account_action("account-doc-prev", Do::DocPage(page - 1), cx),
                        I::ChevronLeft,
                        "上一页",
                        false,
                    ))
                })
                .when(page + 1 < n, |d| {
                    d.child(control(
                        self.account_action("account-doc-next", Do::DocPage(page + 1), cx),
                        I::ChevronRight,
                        "下一页",
                        true,
                    ))
                }),
        )
    }

    fn profile_page(&self, width: f32, cx: &Context<Self>) -> Div {
        let a = &self.account;
        let header = row()
            .gap(px(10.))
            .child(heading("个人资料"))
            .child(gap())
            .child(control(
                self.account_action("account-usage", Do::Billing(billing::Action::Open), cx),
                I::ChartColumn,
                "用量账单",
                true,
            ))
            .child(control(
                self.account_action("account-refresh", Do::Refresh, cx),
                I::Activity,
                "刷新资料",
                false,
            ))
            .child(control(
                self.account_action("account-logout", Do::Logout, cx),
                I::ArrowLeft,
                "退出登录",
                false,
            ));
        let root = panel().p(px(20.)).gap(px(17.)).child(header);
        let Some(profile) = a.profile() else {
            return root.child(small(if a.busy {
                "正在更新登录状态…"
            } else {
                "暂时没有可显示的资料。"
            }));
        };
        let details = row()
            .gap(px(14.))
            .child(
                row()
                    .size(px(45.))
                    .rounded(px(13.))
                    .flex_shrink_0()
                    .bg(rgb(home::INK))
                    .justify_center()
                    .child(glyph(I::CircleCheck, 23.).text_color(rgb(MINT))),
            )
            .child(
                stack()
                    .flex_1()
                    .min_w_0()
                    .gap(px(5.))
                    .child(heading(profile.name.clone()).truncate())
                    .when_some(profile.email.as_ref(), |d, mail| {
                        d.child(small(mail.clone()).truncate())
                    }),
            )
            .child(badge(format!("ID {}", profile.account.user_id()), BLUE));
        let metric = |name, value: String, color| {
            let size = if width < 820. && value.len() > 13 {
                13.
            } else {
                20.
            };
            stack()
                .flex_1()
                .min_w_0()
                .p(px(13.))
                .gap(px(8.))
                .bg(rgb(NIGHT))
                .rounded(px(9.))
                .child(small(name))
                .child(
                    div()
                        .text_color(rgb(color))
                        .text_size(px(size))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(value),
                )
        };
        let stats = row().gap(px(10.));
        let stats = match profile.balance {
            Balance::Xingmang {
                remaining,
                used,
                requests,
            } => stats
                .child(metric(
                    "剩余额度",
                    remaining.map_or_else(|| "—".into(), |value| value.to_string()),
                    GOLD,
                ))
                .child(metric(
                    "已用额度",
                    used.map_or_else(|| "—".into(), |value| value.to_string()),
                    TEXT,
                ))
                .child(metric(
                    "请求次数",
                    requests.map_or_else(|| "—".into(), |value| value.to_string()),
                    TEXT,
                )),
            Balance::Legacy { amount } => {
                stats.child(metric("余额（美元）", amount.to_string(), GOLD))
            }
        };
        root.child(rule()).child(details).child(stats)
    }
}
