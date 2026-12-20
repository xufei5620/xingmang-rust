use super::*;

const STEP_LABELS: [&str; 3] = ["步骤 1", "步骤 2", "步骤 3"];

const WIN_AFTER: &str = "完成后回到星芒，再检测本机安装状态。";
const MAC_AFTER: &str = "完成后回到星芒，再检测本机安装状态。";

const WIN_CLAUDE_STEPS: &[&str] = &[
    "打开「设置 → 应用 → 已安装的应用」，Windows 10 叫「应用和功能」。",
    "找到 Claude，点右侧「…」再选「卸载」，Windows 10 先点该项再点「卸载」。",
];

const WIN_WORKBUDDY_STEPS: &[&str] = &[
    "打开「设置 → 应用 → 已安装的应用」，Windows 10 叫「应用和功能」。",
    "找到 WorkBuddy，点右侧「…」再选「卸载」，Windows 10 先点该项再点「卸载」。",
];

const MAC_CLAUDE_SYSTEM_STEPS: &[&str] = &[
    "先退出 Claude，在应用窗口按 ⌘Q。",
    "打开访达，点击左侧的「应用程序」。",
    "找到 Claude，把它拖进废纸篓。",
];

const MAC_CLAUDE_USER_STEPS: &[&str] = &[
    "先退出 Claude，在应用窗口按 ⌘Q。",
    "打开访达，按 ⇧⌘H 打开个人文件夹，再打开其中的「应用程序」。",
    "找到 Claude，把它拖进废纸篓。",
];

const MAC_CODEX_UNVERIFIED_STEPS: &[&str] = &[
    "先点「检测本机」，核实签名对应的应用名和位置。",
    "Codex 桌面端在 Mac 上可能叫 Codex，也可能叫 ChatGPT。",
    "核对成功后，这里会显示具体名称和文件夹。",
];

const MAC_CODEX_CHATGPT_SYSTEM_STEPS: &[&str] = &[
    "先退出 ChatGPT，在应用窗口按 ⌘Q。",
    "打开访达，点击左侧的「应用程序」。",
    "找到 ChatGPT（Codex 桌面端在 Mac 上叫这个名字），把它拖进废纸篓。",
];

const MAC_CODEX_CHATGPT_USER_STEPS: &[&str] = &[
    "先退出 ChatGPT，在应用窗口按 ⌘Q。",
    "打开访达，按 ⇧⌘H 打开个人文件夹，再打开其中的「应用程序」。",
    "找到 ChatGPT（Codex 桌面端在 Mac 上叫这个名字），把它拖进废纸篓。",
];

const MAC_CODEX_APP_SYSTEM_STEPS: &[&str] = &[
    "先退出 Codex，在应用窗口按 ⌘Q。",
    "打开访达，点击左侧的「应用程序」。",
    "找到 Codex，把它拖进废纸篓。",
];

const MAC_CODEX_APP_USER_STEPS: &[&str] = &[
    "先退出 Codex，在应用窗口按 ⌘Q。",
    "打开访达，按 ⇧⌘H 打开个人文件夹，再打开其中的「应用程序」。",
    "找到 Codex，把它拖进废纸篓。",
];

const MAC_WORKBUDDY_STEPS: &[&str] = &[
    "先退出 WorkBuddy，在应用窗口按 ⌘Q。",
    "打开访达，点击左侧的「应用程序」。",
    "找到 WorkBuddy，把它拖进废纸篓。",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Os {
    Macos,
    Windows,
    Other,
}

impl Os {
    const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Macos
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Other
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GuideTone {
    Neutral,
    Verified,
    Caution,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CodexBundle {
    ChatGpt,
    Codex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Guide {
    title: &'static str,
    tag: &'static str,
    tone: GuideTone,
    lead: &'static str,
    steps: &'static [&'static str],
    after: &'static str,
}

fn render(tool: Tool, bundle: Option<(&'static str, bool)>) -> Option<Div> {
    let guide = guide_for(Os::current(), tool, bundle)?;
    let tone = match guide.tone {
        GuideTone::Neutral => GREY,
        GuideTone::Verified => MINT,
        GuideTone::Caution => GOLD,
    };
    let header = wrap_row(8.0)
        .w_full()
        .min_w_0()
        .justify_between()
        .child(heading(guide.title))
        .child(badge(guide.tag, tone));
    let steps = stack().w_full().min_w_0().gap(px(4.0)).children(
        guide.steps.iter().copied().enumerate().map(|(idx, step)| {
            let label = STEP_LABELS.get(idx).copied().unwrap_or("步骤");
            wrap_row(6.0)
                .w_full()
                .min_w_0()
                .child(badge(label, GREY))
                .child(small(step))
        }),
    );
    Some(
        stack()
            .w_full()
            .min_w_0()
            .gap(px(6.0))
            .child(header)
            .child(small(guide.lead))
            .child(steps)
            .child(small(guide.after)),
    )
}

fn wrap_row(space: f32) -> Div {
    row().flex_wrap().items_center().gap(px(space))
}

fn guide_for(os: Os, tool: Tool, bundle: Option<(&'static str, bool)>) -> Option<Guide> {
    match os {
        Os::Windows => windows_guide(tool),
        Os::Macos => mac_guide(tool, bundle),
        Os::Other => None,
    }
}

fn windows_guide(tool: Tool) -> Option<Guide> {
    match tool {
        Tool::ClaudeDesktop => Some(Guide {
            title: "怎么卸载 Claude 桌面端",
            tag: "手动卸载",
            tone: GuideTone::Neutral,
            lead: "Claude 桌面端需在 Windows 系统里手动卸载。",
            steps: WIN_CLAUDE_STEPS,
            after: WIN_AFTER,
        }),
        Tool::WorkBuddy => Some(Guide {
            title: "怎么卸载 WorkBuddy",
            tag: "手动卸载",
            tone: GuideTone::Neutral,
            lead: "WorkBuddy 需在 Windows 系统里手动卸载。",
            steps: WIN_WORKBUDDY_STEPS,
            after: "完成后可在 Windows 设置中确认。",
        }),
        _ => None,
    }
}

fn mac_guide(tool: Tool, bundle: Option<(&'static str, bool)>) -> Option<Guide> {
    match tool {
        Tool::ClaudeDesktop => Some(mac_claude_guide(bundle)),
        Tool::CodexDesktop => Some(mac_codex_guide(bundle)),
        Tool::WorkBuddy => Some(Guide {
            title: "怎么卸载 WorkBuddy",
            tag: "手动卸载",
            tone: GuideTone::Neutral,
            lead: "WorkBuddy 需在访达里手动删除。",
            steps: MAC_WORKBUDDY_STEPS,
            after: "也可能位于个人文件夹中的「应用程序」。",
        }),
        _ => None,
    }
}

fn match_claude_bundle(bundle: Option<(&'static str, bool)>) -> Option<bool> {
    match bundle {
        Some(("Claude", in_user_apps)) => Some(in_user_apps),
        _ => None,
    }
}

fn match_codex_bundle(bundle: Option<(&'static str, bool)>) -> Option<(CodexBundle, bool)> {
    match bundle {
        Some(("ChatGPT", in_user_apps)) => Some((CodexBundle::ChatGpt, in_user_apps)),
        Some(("Codex", in_user_apps)) => Some((CodexBundle::Codex, in_user_apps)),
        _ => None,
    }
}

fn mac_claude_guide(bundle: Option<(&'static str, bool)>) -> Guide {
    match match_claude_bundle(bundle) {
        None => Guide {
            title: "怎么卸载 Claude 桌面端",
            tag: "手动卸载",
            tone: GuideTone::Caution,
            lead: "尚未核实应用所在的文件夹。",
            steps: &["请先点「检测本机」，确认对应的应用名与安装目录。"],
            after: "核实后再按指引操作。",
        },
        Some(false) => Guide {
            title: "怎么卸载 Claude 桌面端",
            tag: "已核对 Claude",
            tone: GuideTone::Verified,
            lead: "Claude 桌面端需在访达里手动删除。",
            steps: MAC_CLAUDE_SYSTEM_STEPS,
            after: MAC_AFTER,
        },
        Some(true) => Guide {
            title: "怎么卸载 Claude 桌面端",
            tag: "已核对 Claude",
            tone: GuideTone::Verified,
            lead: "Claude 桌面端位于个人「应用程序」，需在访达里手动删除。",
            steps: MAC_CLAUDE_USER_STEPS,
            after: MAC_AFTER,
        },
    }
}

fn mac_codex_guide(bundle: Option<(&'static str, bool)>) -> Guide {
    match match_codex_bundle(bundle) {
        None => Guide {
            title: "怎么卸载 Codex 桌面端",
            tag: "先核对应用名",
            tone: GuideTone::Caution,
            lead: "尚未核实 Mac 上的应用名和位置。",
            steps: MAC_CODEX_UNVERIFIED_STEPS,
            after: "请等签名核对完成，避免误删同名聊天应用。",
        },
        Some((CodexBundle::ChatGpt, false)) => Guide {
            title: "怎么卸载 Codex 桌面端",
            tag: "已核对 ChatGPT",
            tone: GuideTone::Verified,
            lead: "本机 Codex 桌面端在访达里显示为 ChatGPT，需手动删除。",
            steps: MAC_CODEX_CHATGPT_SYSTEM_STEPS,
            after: MAC_AFTER,
        },
        Some((CodexBundle::ChatGpt, true)) => Guide {
            title: "怎么卸载 Codex 桌面端",
            tag: "已核对 ChatGPT",
            tone: GuideTone::Verified,
            lead: "本机 Codex 桌面端位于个人「应用程序」，显示为 ChatGPT。",
            steps: MAC_CODEX_CHATGPT_USER_STEPS,
            after: MAC_AFTER,
        },
        Some((CodexBundle::Codex, false)) => Guide {
            title: "怎么卸载 Codex 桌面端",
            tag: "已核对 Codex",
            tone: GuideTone::Verified,
            lead: "本机 Codex 桌面端在访达里显示为 Codex，需手动删除。",
            steps: MAC_CODEX_APP_SYSTEM_STEPS,
            after: MAC_AFTER,
        },
        Some((CodexBundle::Codex, true)) => Guide {
            title: "怎么卸载 Codex 桌面端",
            tag: "已核对 Codex",
            tone: GuideTone::Verified,
            lead: "本机 Codex 桌面端位于个人「应用程序」，显示为 Codex。",
            steps: MAC_CODEX_APP_USER_STEPS,
            after: MAC_AFTER,
        },
    }
}

impl Desk {
    pub(super) fn uninstall_help(&self, cx: &Context<Self>) -> Option<Div> {
        let m = &self.manager;
        let bundle = match &m.installed_desktop {
            Some((tool, inventory::Installed::Bundle(info))) if *tool == m.tool => {
                Some((info.name, info.personal))
            }
            _ => None,
        };
        let guide = guide_for(Os::current(), m.tool, bundle)?;
        let toggle = interactive(
            "desktop-removal-info",
            |s, _, c| {
                let m = &mut s.manager;
                if !m.busy() && !m.confirming() {
                    m.guide = !m.guide;
                    c.notify();
                }
            },
            cx,
        )
        .h(px(27.))
        .text_size(px(13.))
        .text_color(rgb(BLUE))
        .child(if m.guide {
            "收起卸载指引"
        } else {
            guide.title
        });
        Some(
            stack()
                .gap(px(8.))
                .child(rule())
                .child(row().child(toggle))
                .when(m.guide, |d| d.children(render(m.tool, bundle))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{GuideTone, Os, Tool, guide_for};
    #[test]
    fn matches_manual_uninstall_matrix() {
        for t in [
            Tool::ClaudeDesktop,
            Tool::WorkBuddy,
            Tool::CodexDesktop,
            Tool::AntigravityDesktop,
            Tool::Claude,
        ] {
            assert!(guide_for(Os::Other, t, None).is_none());
            assert_eq!(
                guide_for(Os::Windows, t, None).is_some(),
                matches!(t, Tool::ClaudeDesktop | Tool::WorkBuddy)
            );
            assert_eq!(
                guide_for(Os::Macos, t, None).is_some(),
                matches!(
                    t,
                    Tool::ClaudeDesktop | Tool::WorkBuddy | Tool::CodexDesktop
                )
            );
        }
    }

    #[test]
    fn mac_guidance_follows_only_the_recognized_name_and_directory() {
        for (tool, name) in [
            (Tool::ClaudeDesktop, "Claude"),
            (Tool::CodexDesktop, "ChatGPT"),
            (Tool::CodexDesktop, "Codex"),
        ] {
            for personal in [false, true] {
                let g = guide_for(Os::Macos, tool, Some((name, personal))).unwrap();
                assert_eq!(g.tone, GuideTone::Verified);
                assert!(g.steps.last().unwrap().contains(name));
                assert_eq!(g.steps[1].contains("个人"), personal);
            }
            for input in [
                None,
                Some(("Wrong.app", true)),
                Some(("/Applications/ChatGPT", false)),
            ] {
                let g = guide_for(Os::Macos, tool, input).unwrap();
                assert_eq!(g.tone, GuideTone::Caution);
                assert!(!g.steps.iter().any(|s| s.contains("拖进")));
            }
        }
    }
}
