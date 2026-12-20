use super::*;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Part {
    Command,
    Prompt,
}

#[derive(Clone, Copy)]
pub(super) struct Hint {
    pub tool: Tool,
    pub fresh: bool,
    pub show_command: bool,
    pub online: bool,
    pub copied: Option<Part>,
}

pub(super) fn text(t: Tool, fresh: bool, part: Part) -> Option<&'static str> {
    let (command, prompt, fresh_prompt) = match t {
        Tool::Claude => (
            "claude",
            "用中文介绍一下这个项目是做什么的，再指出最值得先读的三个文件。",
            "帮我在这个文件夹里做一个能在浏览器里打开的待办清单小网页，做好后告诉我怎么打开它。",
        ),
        Tool::Codex => (
            "codex",
            "用中文说明把这个项目跑起来需要哪些步骤，越具体越好。",
            "在这个文件夹里写一个能在浏览器里打开的小计算器网页，写完用一句话告诉我怎么打开。",
        ),
        Tool::Grok => (
            "grok",
            "用中文讲讲这个项目的主要功能，并给我一条改进建议。",
            "在这个文件夹里写一个能在浏览器里打开的番茄钟小网页，写完告诉我怎么打开。",
        ),
        _ => return None,
    };
    Some(match part {
        Part::Command => command,
        Part::Prompt if fresh => fresh_prompt,
        Part::Prompt => prompt,
    })
}

pub(super) fn render(hint: Hint, cx: &Context<Desk>) -> Option<Div> {
    let t = hint.tool;
    let command = text(t, hint.fresh, Part::Command)?;
    let prompt = text(t, hint.fresh, Part::Prompt)?;
    let mut title = wrap_row(6.)
        .flex_1()
        .min_w_0()
        .child(heading(t.title()))
        .child(badge("首次使用", GOLD));
    if hint.fresh {
        title = title.child(badge("新目录", TEXT));
    }
    let close = ghost_button(
        interactive("first-run-close", move |s, _, c| s.hide_first(t, c), cx),
        "关闭",
    );
    let header = wrap_row(8.)
        .w_full()
        .justify_between()
        .child(title)
        .child(close);
    let mut card = home::frame().w_full().min_w_0().child(header).child(rule());
    if hint.show_command {
        card = card.child(command_section(
            t,
            command,
            hint.copied == Some(Part::Command),
            cx,
        ));
    }
    let name = t.title();
    let lead = if !hint.online {
        format!("示例账号不会发送消息。实际连接 {name} 并打开项目后，可以试试这句话。")
    } else if hint.show_command {
        format!("打开 {name} 之后，可以从这句话开始。")
    } else {
        format!("将这句话粘贴到刚打开的 {name} 中。")
    };
    card = card.child(prompt_section(
        t,
        lead,
        prompt,
        hint.copied == Some(Part::Prompt),
        cx,
    ));
    let feedback = match hint.copied {
        Some(Part::Command) if hint.show_command => {
            Some("命令名已复制，请确认系统终端能找到对应程序。")
        }
        Some(Part::Prompt) => Some("已复制，发送前请核对项目和内容。"),
        _ => None,
    };
    if let Some(note) = feedback {
        card = card.child(status_note(note));
    }
    Some(card)
}

fn command_section(t: Tool, command: &'static str, copied: bool, cx: &Context<Desk>) -> Div {
    let copy = action_button(
        interactive(
            "first-run-copy-command",
            move |s, _, c| s.copy_first(t, Part::Command, c),
            cx,
        ),
        if copied { "已复制" } else { "复制命令" },
        false,
        copied,
    );
    let line = code_box().py(px(8.)).child(
        wrap_row(8.)
            .w_full()
            .justify_between()
            .child(
                div()
                    .min_w_0()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT))
                    .child(command),
            )
            .child(copy),
    );
    section()
        .child(
            small(
                "这是系统终端使用的命令名。预览安装不会修改 PATH，单独安装过命令行工具时才可直接使用。",
            )
            .w_full()
            .min_w_0(),
        )
        .child(line)
}

fn prompt_section(
    t: Tool,
    lead: String,
    prompt: &'static str,
    copied: bool,
    cx: &Context<Desk>,
) -> Div {
    let copy = action_button(
        interactive(
            "first-run-copy-prompt",
            move |s, _, c| s.copy_first(t, Part::Prompt, c),
            cx,
        ),
        if copied {
            "已复制"
        } else {
            "复制这句话"
        },
        true,
        copied,
    );
    let dismiss = ghost_button(
        interactive("first-run-dismiss", move |s, _, c| s.hide_first(t, c), cx),
        "本次不再提示",
    );
    let body = code_box().py(px(10.)).child(
        div()
            .w_full()
            .min_w_0()
            .text_size(px(13.))
            .text_color(rgb(TEXT))
            .child(prompt),
    );
    let actions = wrap_row(8.)
        .w_full()
        .justify_between()
        .child(copy)
        .child(dismiss);
    section()
        .child(small(lead).w_full().min_w_0())
        .child(body)
        .child(actions)
}

fn section() -> Div {
    div().flex().flex_col().w_full().min_w_0().gap(px(8.))
}

fn wrap_row(space: f32) -> Div {
    row().flex_wrap().items_center().gap(px(space))
}

fn code_box() -> Div {
    div()
        .w_full()
        .min_w_0()
        .px(px(12.))
        .rounded(px(8.))
        .bg(rgb(NIGHT))
        .border_1()
        .border_color(rgba((TEXT << 8) | 0x16))
}

fn status_note(note: &'static str) -> Div {
    div()
        .w_full()
        .min_w_0()
        .px(px(10.))
        .py(px(7.))
        .rounded(px(6.))
        .text_size(px(12.))
        .bg(rgb(ACTIVE))
        .text_color(rgb(TEXT))
        .child(note)
}

fn action_button(
    view: Stateful<Div>,
    caption: &'static str,
    accent: bool,
    copied: bool,
) -> Stateful<Div> {
    view.px(px(12.))
        .h(px(30.))
        .justify_center()
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .when(copied, |d| {
            d.bg(rgb(ACTIVE))
                .text_color(rgb(GOLD))
                .hover(|s| s.bg(rgb(ROLL)).text_color(rgb(GOLD)))
        })
        .when(!copied && accent, |d| {
            d.bg(rgb(GOLD))
                .text_color(rgb(0x261e11))
                .hover(|s| s.bg(rgb(0xf8d599)).text_color(rgb(0x261e11)))
        })
        .when(!copied && !accent, |d| {
            d.bg(rgb(0x253044)).text_color(rgb(TEXT))
        })
        .child(caption)
}

fn ghost_button(view: Stateful<Div>, caption: &'static str) -> Stateful<Div> {
    view.px(px(10.))
        .h(px(28.))
        .justify_center()
        .text_size(px(12.))
        .text_color(rgb(GREY))
        .child(caption)
}

// A hint is evidence of a fresh, linked installation in one sign-in. Never
// infer command history by looking at a user's private conversations.
#[derive(Default)]
pub(super) struct State {
    profile: std::sync::Weak<()>,
    seen: Vec<Tool>,
    queue: Vec<Hint>,
}

impl State {
    pub(super) fn installed(&mut self, tool: Tool, stamp: &std::sync::Weak<()>, online: bool) {
        if stamp.upgrade().is_none() || text(tool, false, Part::Prompt).is_none() {
            return;
        }
        if !self.profile.ptr_eq(stamp) {
            *self = Self {
                profile: stamp.clone(),
                ..Default::default()
            };
        }
        if self.seen.contains(&tool) {
            return;
        }
        self.seen.push(tool);
        self.queue.push(Hint {
            tool,
            online,
            fresh: false,
            show_command: true,
            copied: None,
        });
    }
    pub(super) fn opened(&mut self, tool: Tool, fresh: bool, stamp: &std::sync::Weak<()>) {
        if !self.profile.ptr_eq(stamp) || stamp.upgrade().is_none() {
            return;
        }
        if let Some(hint) = self.queue.iter_mut().find(|h| h.tool == tool) {
            hint.show_command = false;
            hint.fresh = fresh;
            hint.copied = None;
        }
    }
    pub(super) fn forget(&mut self, tool: Tool) {
        self.queue
            .retain(|item| profiles::Destination::from(item.tool) != tool.into());
    }
    fn visible(&self, filter: Option<Tool>, stamp: &std::sync::Weak<()>) -> Option<Hint> {
        if !self.profile.ptr_eq(stamp) || stamp.upgrade().is_none() {
            return None;
        }
        self.queue
            .iter()
            .find(|h| filter.is_none_or(|tool| h.tool == tool))
            .copied()
    }
}

impl Desk {
    fn current_first(&self) -> Option<Hint> {
        let m = &self.manager;
        if m.busy() || m.confirming() || self.account.busy || self.account.profile().is_none() {
            return None;
        }
        let filter = match self.nav.page() {
            Page::Manage => Some(m.tool),
            Page::Home => None,
            _ => return None,
        };
        m.first.visible(filter, &self.account.profile_stamp())
    }

    #[cfg(feature = "ui-tests")]
    pub(super) fn first_state_for_test(&self) -> Option<(Tool, bool, bool)> {
        self.current_first()
            .map(|h| (h.tool, h.fresh, h.copied.is_some()))
    }
    #[cfg(feature = "ui-tests")]
    pub(super) fn first_card_for_test(&self) -> bool {
        self.current_first().is_some()
    }

    pub(in crate::desk) fn first_card(&self, cx: &Context<Self>) -> Option<Div> {
        render(self.current_first()?, cx)
    }

    pub(super) fn hide_first(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if self.current_first().is_some_and(|h| h.tool == tool) {
            self.manager.first.forget(tool);
            cx.notify();
        }
    }

    pub(super) fn copy_first(&mut self, tool: Tool, part: Part, cx: &mut Context<Self>) {
        let Some(h) = self
            .current_first()
            .filter(|h| h.tool == tool && (part != Part::Command || h.show_command))
        else {
            return;
        };
        let Some(value) = text(tool, h.fresh, part) else {
            return;
        };
        if !cfg!(feature = "ui-tests") {
            cx.write_to_clipboard(ClipboardItem::new_string(value.to_owned()));
        }
        if let Some(h) = self
            .manager
            .first
            .queue
            .iter_mut()
            .find(|item| item.tool == tool)
        {
            h.copied = Some(part);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Part, State, Tool, text};
    use std::sync::Arc;

    #[test]
    fn once_per_cli_and_account_with_shared_codex_dismissal() {
        let profile = Arc::new(());
        let other = Arc::new(());
        let stamp = Arc::downgrade(&profile);
        let mut state = State::default();
        for tool in [
            Tool::AntigravityCli,
            Tool::WorkBuddy,
            Tool::CodexDesktop,
            Tool::Claude,
            Tool::Codex,
            Tool::Grok,
            Tool::Claude,
        ] {
            state.installed(tool, &stamp, false);
        }
        assert_eq!(state.queue.len(), 3);
        assert_eq!(state.visible(None, &stamp).unwrap().tool, Tool::Claude);
        assert_eq!(
            state.visible(Some(Tool::Grok), &stamp).unwrap().tool,
            Tool::Grok
        );
        state.forget(Tool::Claude);
        state.installed(Tool::Claude, &stamp, false);
        assert_eq!(state.visible(None, &stamp).unwrap().tool, Tool::Codex);
        state.forget(Tool::CodexDesktop);
        assert_eq!(state.visible(None, &stamp).unwrap().tool, Tool::Grok);
        assert!(state.visible(None, &Arc::downgrade(&other)).is_none());
        drop(profile);
        assert!(state.visible(None, &stamp).is_none());
        state.installed(Tool::Claude, &Arc::downgrade(&other), true);
        assert_eq!(state.queue.len(), 1);
    }

    #[test]
    fn opening_projects_switches_only_the_actual_cli_to_the_matching_prompt() {
        let profile = Arc::new(());
        let stamp = Arc::downgrade(&profile);
        let mut state = State::default();
        for (id, command) in [
            (Tool::Claude, "claude"),
            (Tool::Codex, "codex"),
            (Tool::Grok, "grok"),
        ] {
            assert_eq!(text(id, false, Part::Command), Some(command));
            assert_ne!(text(id, true, Part::Prompt), text(id, false, Part::Prompt));
            state.installed(id, &stamp, true);
            assert!(state.visible(Some(id), &stamp).unwrap().show_command);
            state.opened(id, true, &stamp);
            let hint = state.visible(Some(id), &stamp).unwrap();
            assert!(hint.fresh && !hint.show_command && hint.online);
        }
    }
}
