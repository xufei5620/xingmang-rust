use super::*;

const PROBE_LABEL: &str = "检查文件夹是否可写";
const PROBE_DESC: &str = "在可检查的文件夹短暂创建测试文件，随后删除。";
const EXISTING_DESC: &str = "选择后会先检查项目范围。";
const STARTER_DESC: &str = "先确认保存位置。新建后不会自动打开。";
const CONFIRM_RULES: &str =
    "自动分配文件夹名称，不覆盖已有项目。新建时会检查可写性，取消后不创建。";
const CONFIRM_LAUNCH: &str = "创建后还需确认是否打开终端。";

struct ProbeCopy {
    badge: &'static str,
    action: &'static str,
    icon: I,
    color: u32,
    border: u32,
}

struct ConfirmCopy {
    badge: &'static str,
    color: u32,
    location: &'static str,
}

fn shows_probe(tool: Tool) -> bool {
    tool != Tool::AntigravityCli
}

fn probe_copy(probe: bool) -> ProbeCopy {
    if probe {
        ProbeCopy {
            badge: "已开启",
            action: "关闭",
            icon: I::X,
            color: MINT,
            border: MINT,
        }
    } else {
        ProbeCopy {
            badge: "已关闭",
            action: "开启",
            icon: I::Check,
            color: GREY,
            border: SUBTLE,
        }
    }
}

fn confirm_copy(documents: bool) -> ConfirmCopy {
    if documents {
        ConfirmCopy {
            badge: "文档目录",
            color: MINT,
            location: "优先使用文档目录下的 XingmangProjects。若系统明确拒绝写入，会改用主目录。",
        }
    } else {
        ConfirmCopy {
            badge: "主目录",
            color: GOLD,
            location: "将在主目录下的 XingmangProjects 中创建。",
        }
    }
}

fn split() -> Div {
    row()
        .justify_between()
        .items_center()
        .flex_wrap()
        .gap(px(10.0))
}

fn card(title: &'static str, tool: Tool) -> Div {
    home::frame().gap(px(14.0)).child(
        split()
            .child(heading(title))
            .child(badge(tool.title(), BLUE)),
    )
}

fn panel(bg: u32, border: u32) -> Div {
    stack()
        .gap(px(8.0))
        .p(px(12.0))
        .rounded(px(10.0))
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(border))
}

fn label_text(label: &'static str) -> Div {
    div().text_color(rgb(TEXT)).child(label)
}

fn labeled_badge(label: &'static str, tag: &'static str, color: u32) -> Div {
    row()
        .items_center()
        .gap(px(8.0))
        .child(label_text(label))
        .child(badge(tag, color))
}

pub(super) fn render(tool: Tool, probe: bool, cx: &Context<Desk>) -> Div {
    let mut existing = panel(ROLL, SUBTLE)
        .child(split().child(label_text("已有项目")).child(control(
            interactive("choose-existing", Desk::choose_existing, cx),
            I::FolderOpen,
            "选择已有项目",
            true,
        )))
        .child(small(EXISTING_DESC).text_color(rgb(GREY)));
    if shows_probe(tool) {
        let ui = probe_copy(probe);
        let switch = panel(NIGHT, ui.border)
            .child(
                split()
                    .child(labeled_badge(PROBE_LABEL, ui.badge, ui.color))
                    .child(control(
                        interactive("location-probe", Desk::toggle_probe, cx),
                        ui.icon,
                        ui.action,
                        false,
                    )),
            )
            .child(small(PROBE_DESC).text_color(rgb(GREY)));
        existing = existing.child(rule()).child(switch);
    }
    let starter = panel(ROLL, SUBTLE)
        .child(split().child(label_text("空白项目")).child(control(
            interactive("prepare-starter", Desk::prepare_starter, cx),
            I::ArrowRight,
            "新建项目文件夹",
            false,
        )))
        .child(small(STARTER_DESC).text_color(rgb(GREY)));
    let cancel = row().gap(px(10.0)).child(control(
        interactive("location-cancel", Desk::dismiss_tool, cx),
        I::X,
        "取消",
        false,
    ));
    home::frame()
        .gap(px(12.))
        .child(
            split()
                .child(
                    row()
                        .gap(px(8.))
                        .child(heading("选择项目文件夹"))
                        .child(badge(tool.title(), BLUE)),
                )
                .child(cancel),
        )
        .child(existing)
        .child(starter)
}

pub(super) fn confirm(tool: Tool, documents: bool, cx: &Context<Desk>) -> Div {
    let copy = confirm_copy(documents);
    let summary = panel(ROLL, SUBTLE)
        .child(labeled_badge("目标位置", copy.badge, copy.color))
        .child(small(copy.location).text_color(rgb(TEXT)))
        .child(small(CONFIRM_RULES).text_color(rgb(GREY)));
    let actions = row()
        .gap(px(10.0))
        .child(control(
            interactive("starter-approve", Desk::approve_tool, cx),
            I::Check,
            "确认新建",
            true,
        ))
        .child(control(
            interactive("starter-cancel", Desk::dismiss_tool, cx),
            I::X,
            "取消",
            false,
        ));
    card("确认新建项目文件夹", tool)
        .child(summary)
        .child(small(CONFIRM_LAUNCH).text_color(rgb(GOLD)))
        .child(rule())
        .child(actions)
}

#[cfg(test)]
mod tests {
    use super::{
        CONFIRM_LAUNCH, CONFIRM_RULES, GOLD, GREY, I, MINT, PROBE_DESC, STARTER_DESC, SUBTLE, Tool,
        confirm_copy, probe_copy, shows_probe,
    };

    #[test]
    fn probe_and_starter_rules() {
        assert!(!shows_probe(Tool::AntigravityCli));
        let (off, on) = (probe_copy(false), probe_copy(true));
        assert_eq!(
            (off.badge, off.action, off.color, off.border),
            ("已关闭", "开启", GREY, SUBTLE)
        );
        assert_eq!(
            (on.badge, on.action, on.color, on.border),
            ("已开启", "关闭", MINT, MINT)
        );
        assert!(matches!(off.icon, I::Check) && matches!(on.icon, I::X));
        assert_eq!(PROBE_DESC, "在可检查的文件夹短暂创建测试文件，随后删除。");
        assert!(STARTER_DESC.contains("不会自动打开") && STARTER_DESC.contains("确认"));
    }

    #[test]
    fn confirm_rules_hide_personal_paths() {
        let (docs, home) = (confirm_copy(true), confirm_copy(false));
        assert_eq!(
            (docs.badge, docs.color, home.badge, home.color),
            ("文档目录", MINT, "主目录", GOLD)
        );
        assert!(
            docs.location.contains("文档目录")
                && docs.location.contains("明确拒绝")
                && docs.location.contains("主目录")
        );
        assert!(home.location.contains("主目录") && !home.location.contains("明确拒绝"));
        for line in [docs.location, home.location, CONFIRM_RULES, CONFIRM_LAUNCH] {
            assert!(!line.contains(":\\") && !line.contains('/') && !line.contains('~'));
        }
        assert!(
            [docs.location, home.location]
                .iter()
                .all(|line| line.contains("XingmangProjects"))
                && CONFIRM_RULES.contains("不覆盖已有项目")
        );
        assert!(CONFIRM_RULES.contains("可写性") && CONFIRM_RULES.contains("取消后不创建"));
        assert!(CONFIRM_LAUNCH.contains("确认是否打开终端"));
    }
}
