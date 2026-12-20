//! 离线规划工具依赖。只有显式调用 detect_local 才会查看本地文件线索。

#![deny(unsafe_code)]

mod detection;
pub use detection::{Detection, Evidence, RUNTIMES, Runtime, detect_local};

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
    ClaudeDesktop,
    Codex,
    CodexDesktop,
    AntigravityCli,
    AntigravityDesktop,
    Grok,
    WorkBuddy,
}

/// 首页顺序。分区、筛选和制定计划时均保留该顺序。
pub const TOOLS: [Tool; 8] = [
    Tool::Claude,
    Tool::ClaudeDesktop,
    Tool::Codex,
    Tool::CodexDesktop,
    Tool::AntigravityCli,
    Tool::AntigravityDesktop,
    Tool::Grok,
    Tool::WorkBuddy,
];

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
            Self::ClaudeDesktop => "Claude Desktop",
            Self::Codex => "Codex CLI",
            Self::Grok => "Grok CLI",
            Self::CodexDesktop => "Codex 桌面端",
            Self::AntigravityCli => "Antigravity 命令行",
            Self::AntigravityDesktop => "Antigravity",
            Self::WorkBuddy => "WorkBuddy",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Claude => "在终端里用 Claude 阅读和修改项目代码。",
            Self::ClaudeDesktop => "在桌面应用里与 Claude 对话和处理文档。",
            Self::Codex => "在终端里用 Codex 编写和检查代码。",
            Self::Grok => "在终端里用 Grok 分析项目和排查问题。",
            Self::CodexDesktop => "在图形界面里使用 Codex，无需打开终端。",
            Self::AntigravityCli => "在终端里通过 agy 使用 Antigravity。",
            Self::AntigravityDesktop => "在桌面应用里用 Antigravity 处理编程任务。",
            Self::WorkBuddy => "腾讯的桌面助手，需要自行安装。",
        }
    }

    /// 是否展示工具卡。可见不代表已有入口或可以代为安装。
    pub fn visible(self, platform: Platform, arch: &str) -> bool {
        match self {
            Self::Claude | Self::Codex | Self::Grok => true,
            Self::ClaudeDesktop | Self::CodexDesktop | Self::WorkBuddy => {
                platform != Platform::Linux
            }
            Self::AntigravityCli | Self::AntigravityDesktop => {
                platform != Platform::Linux && matches!(arch, "aarch64" | "x86_64")
            }
        }
    }

    fn step(self, platform: Platform, arch: &str) -> Step {
        use StepKind::*;
        let (kind, detail) = match self {
            _ if !self.visible(platform, arch) => {
                (Unsupported(self), "当前系统或处理器暂不支持此工具。")
            }
            Self::Grok if platform == Platform::Windows => {
                (Native(self), "Windows 使用独立程序，无需 Node.js。")
            }
            Self::Claude | Self::Codex | Self::Grok => (Npm(self), "需要 Node.js 和 npm。"),
            Self::WorkBuddy => (Manual(self), "需自行安装 WorkBuddy，再重新检测。"),
            Self::ClaudeDesktop | Self::CodexDesktop
                if !matches!(arch, "aarch64" | "x86_64")
                    && (self == Self::ClaudeDesktop || platform == Platform::Mac) =>
            {
                (Manual(self), "需确认厂商是否提供适配此处理器的安装包。")
            }
            Self::AntigravityCli => (Native(self), "agy 是独立命令行程序，无需 Node.js。"),
            Self::ClaudeDesktop | Self::CodexDesktop | Self::AntigravityDesktop => {
                (Native(self), "使用独立桌面应用，无需 Node.js。")
            }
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
                title: "Node.js 和 npm",
                detail: "这些命令行工具可共用一套环境，需确认版本和可用性。",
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
        assert_eq!(
            kinds(Windows, "x86_64", &[Claude, Codex, CodexDesktop, Grok]),
            expected
        );
    }

    #[test]
    fn home_order_and_install_methods_are_distinct() {
        for platform in [Windows, Mac] {
            for arch in ["aarch64", "x86_64"] {
                assert!(TOOLS.into_iter().all(|t| t.visible(platform, arch)));
                let grok = if platform == Windows {
                    Native(Grok)
                } else {
                    Npm(Grok)
                };
                assert_eq!(
                    kinds(platform, arch, &TOOLS),
                    [
                        NodeRuntime,
                        Npm(Claude),
                        Native(ClaudeDesktop),
                        Npm(Codex),
                        Native(CodexDesktop),
                        Native(AntigravityCli),
                        Native(AntigravityDesktop),
                        grok,
                        Manual(WorkBuddy),
                    ]
                );
            }
        }
    }

    #[test]
    fn linux_shows_only_the_three_supported_clis() {
        let visible: Vec<_> = TOOLS
            .into_iter()
            .filter(|t| t.visible(Linux, "x86_64"))
            .collect();
        assert_eq!(visible, [Claude, Codex, Grok]);
        for tool in [
            ClaudeDesktop,
            CodexDesktop,
            AntigravityCli,
            AntigravityDesktop,
            WorkBuddy,
        ] {
            assert_eq!(kinds(Linux, "aarch64", &[tool]), [Unsupported(tool)]);
        }
    }

    #[test]
    fn antigravity_and_external_tools_do_not_add_node() {
        for platform in [Mac, Windows] {
            let tools = [AntigravityCli, AntigravityDesktop, ClaudeDesktop, WorkBuddy];
            assert_eq!(
                kinds(platform, "x86_64", &tools),
                [
                    Native(ClaudeDesktop),
                    Native(AntigravityCli),
                    Native(AntigravityDesktop),
                    Manual(WorkBuddy)
                ]
            );
            for tool in [AntigravityCli, AntigravityDesktop] {
                assert!(!tool.visible(platform, "unknown"));
                assert_eq!(kinds(platform, "unknown", &[tool]), [Unsupported(tool)]);
            }
            assert!(ClaudeDesktop.visible(platform, "unknown"));
            assert_eq!(
                kinds(platform, "unknown", &[ClaudeDesktop]),
                [Manual(ClaudeDesktop)]
            );
        }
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
