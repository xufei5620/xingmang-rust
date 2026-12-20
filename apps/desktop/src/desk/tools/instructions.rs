//! A single draft, followed by a separate per-tool review. The editor
//! only ever receives the text the user saved through this feature.
use super::*;
use gpui_component::input::{Textarea, TextareaState};
use profiles::{
    instructions::{Editor, Results, Review},
    standing::{self, Outcome},
};

pub(super) struct Form {
    editor: Box<Editor>,
    pub input: Entity<TextareaState>,
    pub error: Option<&'static str>,
}

impl Form {
    pub fn new(editor: Box<Editor>, w: &mut Window, cx: &mut Context<Desk>) -> Self {
        let input = cx.new(|c| {
            TextareaState::new(w, c)
                .soft_wrap(true)
                .auto_grow(4, 6)
                .placeholder("例如，先解释改动会影响哪些文件，再开始修改。")
                .default_value(editor.text().to_owned())
        });
        w.focus(&input.read(cx).focus_handle(cx), cx);
        Self {
            editor,
            input,
            error: None,
        }
    }
    pub fn submit(&self, cx: &App) -> Result<Zeroizing<String>> {
        let value = self.input.read(cx).value();
        standing::validate(&value).map(Zeroizing::new)
    }
    pub fn review(self, value: Zeroizing<String>) -> Work {
        Work::ReviewNotes(self.editor, value)
    }
    pub fn render(&self, cx: &Context<Desk>) -> Div {
        let field = Textarea::new(&self.input)
            .aria_label("给 AI 的长期嘱咐")
            .w_full()
            .bg(rgb(NIGHT))
            .font_family(FONT)
            .text_size(px(14.))
            .rounded(px(8.));
        home::frame().gap(px(13.))
            .child(heading("给 AI 的长期嘱咐"))
            .child(small("同步到预览区的 Claude Code、Codex CLI 和 Grok CLI。最多 2000 字，留空可移除上次写入的段落。"))
            .child(field)
            .when_some(self.error.filter(|_| self.submit(cx).is_err()),|d,error|d.child(small(error).text_color(rgb(GOLD))))
            .child(small("说明和备份以明文保存在本机。请勿填写密码或密钥。"))
            .child(actions(Some("预览修改"),cx))
    }
}

fn actions(button: Option<&'static str>, cx: &Context<Desk>) -> Div {
    row()
        .gap(px(10.))
        .when_some(button, |r, label| {
            r.child(control(
                interactive("notes-next", Desk::approve_tool, cx),
                I::Check,
                label,
                true,
            ))
        })
        .child(control(
            interactive("notes-close", Desk::dismiss_tool, cx),
            I::X,
            if button.is_some() { "取消" } else { "关闭" },
            button.is_none(),
        ))
}

fn status(tool: Tool, out: Outcome, before: bool, detail: String) -> Div {
    let (label, color) = match out {
        Outcome::Written => (if before { "将写入" } else { "已写入" }, MINT),
        Outcome::Removed => (if before { "将清除" } else { "已清除" }, MINT),
        Outcome::Unchanged => ("无需修改", GREY),
        Outcome::Skipped(_) => ("已跳过", GOLD),
        Outcome::Failed(_) => ("未完成", GOLD),
    };
    stack()
        .gap(px(3.))
        .child(
            row()
                .gap(px(10.))
                .child(div().child(tool.title()))
                .child(small(detail).flex_1().min_w_0())
                .child(badge(label, color)),
        )
        .when_some(out.reason(), |d, reason| {
            d.child(small(reason).text_color(rgb(GOLD)))
        })
}
pub(super) fn preview(plan: &Review, cx: &Context<Desk>) -> Div {
    home::frame()
        .gap(px(14.))
        .child(heading(if plan.clear() {
            "清除长期嘱咐"
        } else {
            "确认长期嘱咐"
        }))
        .children(plan.preview().into_iter().map(|p| {
            let mut detail = p.name.unwrap_or("暂时无法读取").to_owned();
            if p.backup {
                detail.push_str("  ·  先备份");
            }
            if p.removes_file {
                detail.push_str("  ·  仅含此段，将移除文件");
            }
            status(p.tool, p.outcome, true, detail)
        }))
        .child(small(
            "只改星芒管理的段落，保留原有说明。各工具独立保存，部分失败时请检查结果。",
        ))
        .child(rule())
        .child(actions(
            Some(if plan.clear() {
                "确认清除"
            } else {
                "确认保存"
            }),
            cx,
        ))
}
pub(super) fn results(out: &Results, cx: &Context<Desk>) -> Div {
    home::frame()
        .gap(px(14.))
        .child(heading("长期嘱咐更新结果"))
        .children(
            out.tools
                .iter()
                .map(|(tool, change)| status(*tool, *change, false, String::new())),
        )
        .child(small(if out.remembered {
            "已更新预览区的偏好记录。请重新打开工具。"
        } else {
            "偏好记录未更新，请核对上面的结果后再试。"
        }))
        .child(actions(None, cx))
}
