use super::*;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(super) enum Action {
    Account,
    Official,
    Manual,
    DeepSeek,
    More,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
struct Choice {
    action: Action,
    label: &'static str,
    description: &'static str,
    checked: bool,
    disabled: bool,
}

struct MenuSpec {
    tool_key: usize,
    tool_name: &'static str,
    choices: Vec<Choice>,
    note: Option<&'static str>,
    more: bool,
}

pub(super) fn chip(mode: ProfileMode) -> &'static str {
    match mode {
        ProfileMode::Account => "当前账号",
        ProfileMode::Original => "已撤回",
        ProfileMode::Manual => "自己的密钥",
        ProfileMode::DeepSeek(_) => "DeepSeek",
    }
}

fn status_hint(connected: bool) -> &'static str {
    if connected {
        "编辑中的来源，确认写入后才会生效"
    } else {
        "示例模式仅供练习，不会产生真实计费。"
    }
}

fn build(tool: Tool, mode: ProfileMode, connected: bool) -> MenuSpec {
    let acct = if connected {
        "按用量从当前账号扣费"
    } else {
        "示例模式下可练习配置，不会产生扣费"
    };
    let item = |action, label, description, disabled: bool| Choice {
        action,
        label,
        description,
        checked: !disabled
            && matches!(
                (mode, action),
                (ProfileMode::Original, Action::Official)
                    | (ProfileMode::Account, Action::Account)
                    | (ProfileMode::Manual, Action::Manual)
                    | (ProfileMode::DeepSeek(_), Action::DeepSeek)
            ),
        disabled,
    };
    let manual = item(
        Action::Manual,
        "手动填写密钥",
        "粘贴在星芒创建的密钥",
        false,
    );
    let deepseek = item(
        Action::DeepSeek,
        "DeepSeek 开放平台",
        "使用您的 DeepSeek 密钥",
        false,
    );
    let codex_note = Some("Codex CLI 与 Codex 桌面端共用此配置");
    let ag_note = Some("Antigravity 与 Antigravity 命令行共用此设置");
    let (tool_key, tool_name, choices, note, more) = match tool {
        Tool::Claude => (
            0,
            "Claude Code",
            vec![
                item(Action::Account, "当前账号", acct, false),
                item(
                    Action::Official,
                    "Claude 账号",
                    "使用您的官方订阅登录",
                    false,
                ),
                manual,
            ],
            None,
            true,
        ),
        Tool::Codex => (
            1,
            "Codex CLI",
            vec![
                item(Action::Account, "当前账号", acct, false),
                item(
                    Action::Official,
                    "ChatGPT 账号",
                    "使用您的官方订阅登录",
                    false,
                ),
                manual,
                deepseek,
            ],
            codex_note,
            true,
        ),
        Tool::CodexDesktop => (
            2,
            "Codex 桌面端",
            vec![
                item(
                    Action::Account,
                    "当前账号",
                    "暂未开放，请从 Codex CLI 关联",
                    true,
                ),
                item(
                    Action::Official,
                    "ChatGPT 账号",
                    "使用您的官方订阅登录",
                    false,
                ),
                manual,
                deepseek,
            ],
            codex_note,
            true,
        ),
        Tool::Grok => (
            3,
            "Grok",
            vec![
                item(Action::Account, "当前账号", acct, false),
                item(Action::Official, "Grok 账号", "使用您的官方订阅登录", false),
                manual,
            ],
            None,
            true,
        ),
        Tool::AntigravityCli => (
            4,
            "Antigravity 命令行",
            vec![
                item(Action::Account, "当前账号", acct, false),
                item(
                    Action::Official,
                    "Google 账号",
                    "撤回共用的预览网关，再自行登录 Google",
                    false,
                ),
            ],
            ag_note,
            false,
        ),
        Tool::AntigravityDesktop => (
            5,
            "Antigravity",
            vec![
                item(
                    Action::Account,
                    "当前账号",
                    "暂未开放，请从 Antigravity 命令行关联",
                    true,
                ),
                item(
                    Action::Official,
                    "Google 账号",
                    "撤回共用的预览网关，再自行登录 Google",
                    false,
                ),
            ],
            ag_note,
            false,
        ),
        Tool::ClaudeDesktop => (
            6,
            "Claude Desktop",
            vec![
                item(
                    Action::Official,
                    "Claude 账号",
                    "暂未开放，暂不支持使用官方订阅登录",
                    true,
                ),
                manual,
            ],
            None,
            false,
        ),
        Tool::WorkBuddy => (7, "WorkBuddy", vec![manual], None, false),
    };
    MenuSpec {
        tool_key,
        tool_name,
        choices,
        note,
        more,
    }
}

fn choice_row(tool_key: usize, choice: Choice, cx: &Context<Desk>) -> Div {
    let text = stack()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(
            div()
                .w_full()
                .text_size(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(choice.label),
        )
        .child(
            small(choice.description)
                .w_full()
                .text_color(rgb(if choice.disabled { GREY } else { SUBTLE })),
        );
    if choice.disabled {
        return row()
            .w_full()
            .min_w_0()
            .gap(px(8.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(8.))
            .border_1()
            .bg(rgb(NIGHT))
            .border_color(rgba(GREY << 8 | 0x22))
            .text_color(rgb(GREY))
            .child(text)
            .when(choice.checked, |d| {
                d.child(div().flex_shrink_0().child(glyph(I::Check, 15.)))
            })
            .child(badge("未开放", GREY));
    }
    let action = choice.action;
    let btn = interactive(
        ("source-menu", tool_key * 8 + action as usize),
        move |s, w, c| s.source_action(action, w, c),
        cx,
    )
    .aria_label(choice.label)
    .w_full()
    .px(px(12.))
    .py(px(10.))
    .border_1()
    .text_color(rgb(TEXT))
    .when(choice.checked, |d| {
        d.bg(rgb(ACTIVE)).border_color(rgba(GOLD << 8 | 0x66))
    })
    .when(!choice.checked, |d| {
        d.bg(rgb(NIGHT)).border_color(rgba(GREY << 8 | 0x33))
    })
    .child(text)
    .when(choice.checked, |d| {
        d.child(
            row()
                .flex_shrink_0()
                .gap(px(6.))
                .child(badge("编辑中", GOLD))
                .child(div().text_color(rgb(GOLD)).child(glyph(I::Check, 15.))),
        )
    })
    .when(!choice.checked, |d| {
        d.child(
            div()
                .flex_shrink_0()
                .text_color(rgb(SUBTLE))
                .child(glyph(I::ArrowRight, 14.)),
        )
    });
    div().w_full().min_w_0().child(btn)
}

pub(super) fn allowed(tool: Tool, action: Action) -> bool {
    let spec = build(tool, ProfileMode::Account, false);
    (action == Action::More && spec.more)
        || spec
            .choices
            .iter()
            .any(|ch| !ch.disabled && ch.action == action)
}

pub(super) fn render(tool: Tool, mode: ProfileMode, connected: bool, cx: &Context<Desk>) -> Div {
    let spec = build(tool, mode, connected);
    let cancel = control(
        interactive("source-menu-cancel", Desk::dismiss_tool, cx),
        I::X,
        "取消",
        false,
    );
    let header = row()
        .w_full()
        .gap(px(8.))
        .child(
            heading("用哪个账号使用 AI")
                .flex_1()
                .min_w_0()
                .text_color(rgb(TEXT)),
        )
        .child(cancel);
    let active = spec.choices.iter().any(|choice| choice.checked);
    let meta = row()
        .w_full()
        .flex_wrap()
        .gap(px(8.))
        .child(badge(spec.tool_name, SUBTLE))
        .when(active, |d| d.child(badge(chip(mode), GOLD)))
        .when(!connected, |d| d.child(badge("示例模式", BLUE)));
    let list = stack().w_full().gap(px(8.)).children(
        spec.choices
            .into_iter()
            .map(|c| choice_row(spec.tool_key, c, cx)),
    );
    home::frame()
        .w_full()
        .min_w_0()
        .child(header)
        .child(meta)
        .child(
            small(status_hint(connected))
                .w_full()
                .text_color(rgb(SUBTLE)),
        )
        .child(list)
        .when_some(spec.note, |d, note| {
            d.child(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(rgba(MINT << 8 | 0x17))
                    .child(small(note).w_full().text_color(rgb(MINT))),
            )
        })
        .when(spec.more, |d| {
            let more = interactive(
                ("source-menu", spec.tool_key * 8 + Action::More as usize),
                |s, w, c| s.source_action(Action::More, w, c),
                cx,
            )
            .w_full()
            .px(px(12.))
            .py(px(10.))
            .border_1()
            .bg(rgb(NIGHT))
            .border_color(rgba(GREY << 8 | 0x33))
            .text_color(rgb(TEXT))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("更多配置…"),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(rgb(SUBTLE))
                    .child(glyph(I::ArrowRight, 14.)),
            );
            d.child(rule()).child(more)
        })
}

#[cfg(test)]
mod tests {
    use super::{Action, MenuSpec, ProfileMode, Tool, build, chip, status_hint};

    #[test]
    fn inactive_sources_do_not_dispatch() {
        assert!(super::allowed(Tool::AntigravityCli, Action::Official));
        assert!(super::allowed(Tool::AntigravityDesktop, Action::Official));
        assert!(!super::allowed(Tool::AntigravityDesktop, Action::Account));
        assert!(!super::allowed(Tool::Grok, Action::DeepSeek));
        assert!(!super::allowed(Tool::ClaudeDesktop, Action::More));
        assert!(super::allowed(Tool::Codex, Action::DeepSeek));
    }

    fn rows(spec: &MenuSpec) -> Vec<(Action, &'static str, bool, bool)> {
        spec.choices
            .iter()
            .map(|c| (c.action, c.label, c.checked, c.disabled))
            .collect()
    }

    #[test]
    fn chip_and_status_distinguish_editing_and_demo() {
        assert_eq!(chip(ProfileMode::Account), "当前账号");
        assert_eq!(chip(ProfileMode::Manual), "自己的密钥");
        assert_eq!(chip(ProfileMode::DeepSeek("deepseek-chat")), "DeepSeek");
        assert!(!status_hint(true).contains("已切换"));
        assert!(status_hint(false).contains("示例模式") && status_hint(false).contains("计费"));
    }

    #[test]
    fn support_matrix_order_names_and_availability() {
        let claude = build(Tool::Claude, ProfileMode::Account, true);
        assert_eq!(
            rows(&claude),
            [
                (Action::Account, "当前账号", true, false),
                (Action::Official, "Claude 账号", false, false),
                (Action::Manual, "手动填写密钥", false, false)
            ]
        );
        assert!(claude.more && claude.note.is_none());

        let codex = build(Tool::Codex, ProfileMode::DeepSeek("deepseek-chat"), true);
        assert_eq!(
            rows(&codex),
            [
                (Action::Account, "当前账号", false, false),
                (Action::Official, "ChatGPT 账号", false, false),
                (Action::Manual, "手动填写密钥", false, false),
                (Action::DeepSeek, "DeepSeek 开放平台", true, false),
            ]
        );
        assert_eq!(codex.note, Some("Codex CLI 与 Codex 桌面端共用此配置"));
        assert!(codex.more);

        let cd = build(Tool::CodexDesktop, ProfileMode::Manual, true);
        assert!(
            cd.choices[0].disabled
                && cd.choices[0].description.contains("Codex CLI")
                && cd.choices[1].label == "ChatGPT 账号"
                && !cd.choices[1].disabled
        );
        assert!(
            cd.choices[2].checked
                && cd.choices[3].action == Action::DeepSeek
                && cd.note == codex.note
                && cd.more
        );

        let grok = build(Tool::Grok, ProfileMode::Manual, true);
        assert_eq!(
            rows(&grok),
            [
                (Action::Account, "当前账号", false, false),
                (Action::Official, "Grok 账号", false, false),
                (Action::Manual, "手动填写密钥", true, false)
            ]
        );
        assert!(grok.more && grok.note.is_none());

        let ag = build(Tool::AntigravityCli, ProfileMode::Account, true);
        assert_eq!(
            rows(&ag),
            [
                (Action::Account, "当前账号", true, false),
                (Action::Official, "Google 账号", false, false)
            ]
        );
        assert!(
            ag.choices[1].description.contains("共用")
                && !ag.more
                && ag.note == Some("Antigravity 与 Antigravity 命令行共用此设置")
        );

        let agd = build(Tool::AntigravityDesktop, ProfileMode::Account, true);
        assert!(
            agd.choices[0].disabled
                && agd.choices[0].description.contains("Antigravity 命令行")
                && !agd.choices[1].disabled
                && !agd.more
                && agd.note == ag.note
        );

        let cld = build(Tool::ClaudeDesktop, ProfileMode::Manual, true);
        assert_eq!(
            rows(&cld),
            [
                (Action::Official, "Claude 账号", false, true),
                (Action::Manual, "手动填写密钥", true, false)
            ]
        );
        assert!(cld.choices[0].description.contains("未开放") && !cld.more && cld.note.is_none());

        let wb = build(Tool::WorkBuddy, ProfileMode::Manual, true);
        assert_eq!(rows(&wb), [(Action::Manual, "手动填写密钥", true, false)]);
        assert!(!wb.more && wb.note.is_none());
    }

    #[test]
    fn shared_google_mode_checks_only_the_official_choice() {
        for tool in [Tool::AntigravityCli, Tool::AntigravityDesktop] {
            let menu = build(tool, ProfileMode::Original, true);
            assert!(!menu.choices[0].checked && menu.choices[1].checked);
        }
    }

    #[test]
    fn official_unchecked_and_demo_mode_avoids_billing() {
        for mode in [
            ProfileMode::Account,
            ProfileMode::Manual,
            ProfileMode::DeepSeek("deepseek-chat"),
        ] {
            let spec = build(Tool::Codex, mode, false);
            assert!(
                !spec.choices[1].checked
                    && spec.choices[0].description.contains("示例模式")
                    && !spec.choices[0].description.contains("按用量")
            );
        }
        assert_eq!(
            build(Tool::Claude, ProfileMode::Account, true).choices[0].description,
            "按用量从当前账号扣费"
        );
    }
}
