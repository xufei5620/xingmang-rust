//! 离线规划工具依赖。计划只描述所需环境，不探测本机，也不执行安装。

#![forbid(unsafe_code)]

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Platform {
    Windows,
    Mac,
    Linux,
}

pub fn current_platform() -> Option<Platform> {
    match std::env::consts::OS {
        "windows" => Some(Platform::Windows),
        "macos" => Some(Platform::Mac),
        "linux" => Some(Platform::Linux),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tool {
    Claude,
    Codex,
    Grok,
    CodexDesktop,
}

pub const TOOLS: [Tool; 4] = [Tool::Claude, Tool::Codex, Tool::CodexDesktop, Tool::Grok];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepKind {
    NodeRuntime,
    Npm(Tool),
    Native(Tool),
    Manual(Tool),
    Unsupported(Tool),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Step {
    pub kind: StepKind,
    pub title: &'static str,
    pub detail: &'static str,
}

impl Tool {
    pub fn title(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex CLI",
            Self::Grok => "Grok CLI",
            Self::CodexDesktop => "Codex 桌面端",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Claude => "在终端里用 Claude 阅读和修改项目代码。",
            Self::Codex => "在终端里用 Codex 编写和检查代码。",
            Self::Grok => "在终端里用 Grok 分析项目和排查问题。",
            Self::CodexDesktop => "在图形界面里使用 Codex，无需打开终端。",
        }
    }

    fn step(self, platform: Platform, arch: &str) -> Step {
        use StepKind::*;
        let (kind, detail) = match self {
            Self::Grok if platform == Platform::Windows => {
                (Native(self), "Windows 使用独立程序，无需 Node.js。")
            }
            Self::Claude | Self::Codex | Self::Grok => (Npm(self), "需要 Node.js 和 npm。"),
            Self::CodexDesktop => match (platform, arch) {
                (Platform::Windows, _) => (Native(self), "使用 Windows 桌面应用，无需 Node.js。"),
                (Platform::Mac, "aarch64" | "x86_64") => {
                    (Native(self), "使用 macOS 桌面应用，无需 Node.js。")
                }
                (Platform::Mac, _) => (Manual(self), "需手动确认此 Mac 芯片是否有对应的安装包。"),
                (Platform::Linux, _) => {
                    (Unsupported(self), "Linux 暂不支持桌面端，可选 Codex CLI。")
                }
            },
        };
        Step {
            kind,
            title: self.title(),
            detail,
        }
    }
}

/// 按工具展示顺序合并重复选择，将共享依赖放在首位。
/// `arch` 使用 Rust 的 `std::env::consts::ARCH` 命名。
pub fn plan(platform: Platform, arch: &str, selection: &[Tool]) -> Vec<Step> {
    let mut steps = Vec::with_capacity(TOOLS.len() + 1);
    for tool in TOOLS {
        if selection.contains(&tool) {
            steps.push(tool.step(platform, arch));
        }
    }
    if steps.iter().any(|s| matches!(s.kind, StepKind::Npm(_))) {
        steps.insert(
            0,
            Step {
                kind: StepKind::NodeRuntime,
                title: "Node.js",
                detail: "所选 npm 工具共用一套 Node.js 环境。",
            },
        );
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::Platform::*;
    use super::StepKind::*;
    use super::Tool::*;
    use super::*;

    fn kinds(platform: Platform, arch: &str, tools: &[Tool]) -> Vec<StepKind> {
        plan(platform, arch, tools).iter().map(|s| s.kind).collect()
    }

    #[test]
    fn empty_selection_has_no_prerequisites() {
        for platform in [Windows, Mac, Linux] {
            assert!(plan(platform, "x86_64", &[]).is_empty());
        }
    }

    #[test]
    fn duplicates_and_click_order_do_not_change_the_plan() {
        let selected = [Grok, Claude, CodexDesktop, Codex, Claude, Grok];
        let expected = [
            NodeRuntime,
            Npm(Claude),
            Npm(Codex),
            Native(CodexDesktop),
            Native(Grok),
        ];
        assert_eq!(kinds(Windows, "x86_64", &selected), expected);
        assert_eq!(kinds(Windows, "x86_64", &TOOLS), expected);
    }

    #[test]
    fn only_windows_grok_is_standalone() {
        assert_eq!(kinds(Windows, "aarch64", &[Grok]), [Native(Grok)]);
        for platform in [Mac, Linux] {
            assert_eq!(
                kinds(platform, "aarch64", &[Grok]),
                [NodeRuntime, Npm(Grok)]
            );
            assert_eq!(
                kinds(platform, "x86_64", &[Grok, Codex, Claude]),
                [NodeRuntime, Npm(Claude), Npm(Codex), Npm(Grok)]
            );
        }
    }

    #[test]
    fn desktop_never_requires_node_or_silently_selects_a_cli() {
        for arch in ["aarch64", "x86_64"] {
            for platform in [Windows, Mac] {
                assert_eq!(
                    kinds(platform, arch, &[CodexDesktop]),
                    [Native(CodexDesktop)]
                );
            }
        }
        assert_eq!(
            kinds(Mac, "unknown", &[CodexDesktop]),
            [Manual(CodexDesktop)]
        );
        assert_eq!(
            kinds(Linux, "x86_64", &[CodexDesktop]),
            [Unsupported(CodexDesktop)]
        );
    }
}
