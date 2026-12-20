//! Single-use display and choice rules for a host-selected CLI folder.
//! The host supplies a fresh project snapshot for that exact directory.
//! This module neither discovers paths nor reads or writes any files.

use super::project::{DirectoryError, Kind, Preflight, Presence, Source};
use std::path::{Component, Path};
use xingmang_tool_planner::{Platform, Tool};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    New,
    Resume,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Writability {
    Unknown,
    Writable,
    Denied,
    ReadOnly,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum History {
    Unknown,
    NeverCreated,
    Created,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Instructions {
    Skipped,
    Existing,
    Removed,
    Unknown,
    Missing,
}

impl Instructions {
    pub fn message(self) -> &'static str {
        match self {
            Self::Skipped => "此目录不生成项目说明。",
            Self::Existing => "已有项目说明（CLAUDE.md、AGENTS.md 或 GEMINI.md），保留原文件。",
            Self::Removed => "此前生成的项目说明已移除，不再生成。",
            Self::Unknown => "无法确认项目说明或生成记录，保留原状。",
            Self::Missing => "项目内暂无说明，可按需添加 AGENTS.md。",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Notice {
    pub source: Source,
    pub uncertain: bool,
}

impl Notice {
    pub fn label(self) -> &'static str {
        match self.source {
            Source::ClaudeProject => ".claude/settings.json",
            Source::ClaudeLocal => ".claude/settings.local.json",
            Source::ClaudeManaged => "Claude 管理员设置",
            Source::CodexProject => ".codex/config.toml",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Prompt {
    Sensitive(Kind),
    WriteDenied,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Choice {
    Create,
    ChooseAnother,
    Continue,
    Cancel,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Ask(Prompt),
    ChooseAnother,
    Create,
    Declined,
    /// Only the folder questions are complete. No launch has taken place.
    Ready,
}

/// Contains only display information. Discard the entire plan on any change
/// of tool, directory or account. Replacements always need a fresh snapshot.
#[derive(Debug)]
pub struct Plan {
    pub name: String,
    pub instructions: Instructions,
    pub claude_settings: Presence,
    pub notices: Vec<Notice>,
    pub read_only: bool,
    mode: Mode,
    rememberable: bool,
    step: Step,
    after_sensitive: Step,
}

impl Plan {
    pub fn step(&self) -> Step {
        self.step
    }

    pub fn can_remember(&self) -> bool {
        self.step == Step::Ready && self.rememberable
    }

    pub fn choices(&self) -> &'static [Choice] {
        use Choice::*;
        match (self.step, self.mode) {
            (Step::Ask(_), Mode::Resume) => &[Cancel, Continue],
            (Step::Ask(Prompt::Sensitive(_)), Mode::New) => &[Create, ChooseAnother, Continue],
            (Step::Ask(Prompt::WriteDenied), Mode::New) => &[Create, Continue, Cancel],
            _ => &[],
        }
    }

    /// Match the displayed question so that two clicks on the first one
    /// cannot accidentally answer a second, different question.
    pub fn answer(&mut self, prompt: Prompt, choice: Choice) {
        if self.step != Step::Ask(prompt) {
            return;
        }
        self.step = if !self.choices().contains(&choice) {
            Step::Declined
        } else {
            match choice {
                Choice::Cancel => Step::Declined,
                Choice::ChooseAnother => Step::ChooseAnother,
                Choice::Create => Step::Create,
                Choice::Continue => match prompt {
                    Prompt::Sensitive(_) => self.after_sensitive,
                    Prompt::WriteDenied => Step::Ready,
                },
            }
        };
    }
}

impl Prompt {
    pub fn message(self) -> &'static str {
        match self {
            Self::WriteDenied => "该文件夹禁止写入，工具打开后无法修改其中的文件。",
            Self::Sensitive(Kind::System) => {
                "修改此处的文件可能影响系统或软件运行。建议选择项目文件夹。"
            }
            Self::Sensitive(Kind::ProviderConfig) => "此处存放工具登录资料，建议改选项目文件夹。",
            Self::Sensitive(Kind::OneDrive) => {
                "整个同步目录都会作为项目，临时文件也可能同步到云端。"
            }
            Self::Sensitive(Kind::AppData) => "此处存放各软件的数据，建议改选项目文件夹。",
            Self::Sensitive(_) => {
                "工具会把整个文件夹作为项目，可能读到无关资料。建议选择范围更小的文件夹。"
            }
        }
    }
}

fn display_name(path: &Path, kind: Kind) -> String {
    // In particular, a home directory's basename is often a personal name.
    let label = match kind {
        Kind::Root => "磁盘根目录",
        Kind::Users => "用户资料目录",
        Kind::Home => "用户主目录",
        Kind::Desktop => "桌面",
        Kind::Downloads => "下载",
        Kind::Documents => "文档",
        Kind::OneDrive => "OneDrive 同步目录",
        Kind::AppData => "应用数据目录",
        Kind::System => "系统目录",
        Kind::ProviderConfig => "工具配置目录",
        Kind::Ordinary => {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.trim().is_empty()
                || name.contains(['/', '\\'])
                || name.chars().any(char::is_control)
            {
                "所选项目"
            } else {
                name
            }
        }
    };
    label.to_owned()
}

fn notices(tool: Tool, check: &Preflight) -> Vec<Notice> {
    let sources: &[Source] = match tool {
        Tool::Claude => &[
            Source::ClaudeManaged,
            Source::ClaudeProject,
            Source::ClaudeLocal,
        ],
        Tool::Codex => &[Source::CodexProject],
        _ => &[],
    };
    // Several managed policies may report the same source. Keep one row
    // per source and never interpolate paths, field names or values.
    let mut rows = Vec::new();
    for &source in sources {
        let mut relevant = check.warnings.iter().filter(|w| w.source == source);
        if let Some(first) = relevant.next() {
            rows.push(Notice {
                source,
                uncertain: first.uncertain || relevant.any(|w| w.uncertain),
            });
        }
    }
    rows
}

/// Use the selected folder itself, even if an ancestor contains repository
/// settings. The path is used only to display a name. All facts apply to a
/// single interaction, including the initial picker and its confirmation.
pub fn plan(
    tool: Tool,
    platform: Platform,
    mode: Mode,
    selected: &Path,
    check: &Preflight,
    writability: Writability,
    history: History,
) -> super::Result<Plan> {
    if !selected.is_absolute() || selected.components().any(|c| c == Component::ParentDir) {
        return Err(DirectoryError::InvalidPath.message());
    }
    let agy = tool == Tool::AntigravityCli;
    if !super::TOOLS.contains(&tool) && !agy {
        return Err("此工具不使用命令行项目目录。");
    }
    if agy && mode == Mode::Resume {
        return Err("Antigravity 命令行暂不支持续接对话。");
    }
    let sensitive = check.needs_confirmation();
    let always_ask = matches!(check.kind, Kind::System | Kind::ProviderConfig);
    let consider_writes = !agy
        && matches!(
            check.kind,
            Kind::Ordinary | Kind::Desktop | Kind::Documents | Kind::Downloads
        );
    let denied = consider_writes && writability == Writability::Denied;
    let after_sensitive = if denied && platform == Platform::Windows {
        Step::Ask(Prompt::WriteDenied)
    } else {
        Step::Ready
    };
    let step = if sensitive && (mode == Mode::New || always_ask) {
        Step::Ask(Prompt::Sensitive(check.kind))
    } else {
        after_sensitive
    };
    let instructions = match (sensitive || agy, check.instructions, history) {
        (true, ..) => Instructions::Skipped,
        (_, Presence::Present, _) => Instructions::Existing,
        (_, Presence::Absent, History::Created) => Instructions::Removed,
        (_, Presence::Absent, History::NeverCreated) => Instructions::Missing,
        _ => Instructions::Unknown,
    };
    Ok(Plan {
        name: display_name(selected, check.kind),
        instructions,
        claude_settings: if !sensitive && tool == Tool::Claude {
            check.claude_settings
        } else {
            Presence::Skipped
        },
        notices: if sensitive {
            Vec::new()
        } else {
            notices(tool, check)
        },
        read_only: (consider_writes && writability == Writability::ReadOnly)
            || (denied && platform != Platform::Windows),
        mode,
        rememberable: check.can_remember(),
        step,
        after_sensitive,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Warning;

    fn snapshot(kind: Kind) -> Preflight {
        Preflight {
            kind,
            claude_settings: Presence::Absent,
            instructions: Presence::Absent,
            warnings: Vec::new(),
        }
    }

    fn review(kind: Kind, mode: Mode, platform: Platform, access: Writability) -> Plan {
        let temp = tempfile::tempdir().unwrap();
        plan(
            Tool::Claude,
            platform,
            mode,
            &temp.path().join("private-parent/工作项目"),
            &snapshot(kind),
            access,
            History::NeverCreated,
        )
        .unwrap()
    }

    #[test]
    fn only_shows_the_selected_leaf_and_relevant_static_sources() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("private-parent/仓库/子项目");
        let mut facts = snapshot(Kind::Ordinary);
        facts.claude_settings = Presence::Unknown;
        for (source, uncertain) in [
            (Source::ClaudeManaged, false),
            (Source::ClaudeLocal, false),
            (Source::ClaudeManaged, true),
            (Source::CodexProject, true),
        ] {
            facts.warnings.push(Warning {
                source,
                uncertain,
                fields: vec!["ignored-field"],
            });
        }
        let build = |tool| {
            plan(
                tool,
                Platform::Windows,
                Mode::New,
                &path,
                &facts,
                Writability::Unknown,
                History::Unknown,
            )
        };
        let claude = build(Tool::Claude).unwrap();
        assert_eq!(claude.name, "子项目");
        assert_eq!(claude.step(), Step::Ready);
        assert!(claude.can_remember());
        assert_eq!(claude.claude_settings, Presence::Unknown);
        assert_eq!(claude.notices.len(), 2);
        assert!(claude.notices[0].uncertain);
        assert_eq!(claude.notices[1].label(), ".claude/settings.local.json");
        let summary = format!("{claude:?}");
        assert!(!summary.contains("private-parent"));
        assert!(!summary.contains("ignored-field"));
        let codex = build(Tool::Codex).unwrap();
        assert_eq!(codex.claude_settings, Presence::Skipped);
        assert_eq!(codex.notices.len(), 1);
        assert_eq!(codex.notices[0].source, Source::CodexProject);
        assert!(build(Tool::Grok).unwrap().notices.is_empty());
        assert!(build(Tool::CodexDesktop).is_err());
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    }

    #[test]
    fn distinguishes_existing_deleted_and_unconfirmed_instructions() {
        let temp = tempfile::tempdir().unwrap();
        for (presence, history, expected) in [
            (Presence::Present, History::Created, Instructions::Existing),
            (Presence::Absent, History::Created, Instructions::Removed),
            (
                Presence::Absent,
                History::NeverCreated,
                Instructions::Missing,
            ),
            (Presence::Absent, History::Unknown, Instructions::Unknown),
            (
                Presence::Unknown,
                History::NeverCreated,
                Instructions::Unknown,
            ),
            (
                Presence::Skipped,
                History::NeverCreated,
                Instructions::Unknown,
            ),
        ] {
            let mut facts = snapshot(Kind::Ordinary);
            facts.instructions = presence;
            let p = plan(
                Tool::Codex,
                Platform::Mac,
                Mode::New,
                temp.path(),
                &facts,
                Writability::Writable,
                history,
            )
            .unwrap();
            assert_eq!(p.instructions, expected);
        }
    }

    #[test]
    fn separate_confirmations_cannot_be_answered_by_one_double_click() {
        let mut p = review(
            Kind::Desktop,
            Mode::New,
            Platform::Windows,
            Writability::Denied,
        );
        let first = Prompt::Sensitive(Kind::Desktop);
        assert_eq!(p.step(), Step::Ask(first));
        assert_eq!(
            p.choices(),
            &[Choice::Create, Choice::ChooseAnother, Choice::Continue]
        );
        assert_eq!(p.instructions, Instructions::Skipped);
        p.answer(first, Choice::Continue);
        p.answer(first, Choice::Continue);
        assert_eq!(p.step(), Step::Ask(Prompt::WriteDenied));
        p.answer(Prompt::WriteDenied, Choice::Cancel);
        p.answer(Prompt::WriteDenied, Choice::Continue);
        assert_eq!(p.step(), Step::Declined);
        assert!(!p.can_remember());
        assert!(p.choices().is_empty());
    }

    #[test]
    fn resuming_cannot_move_the_session_or_silently_accept_a_restricted_folder() {
        for kind in [Kind::System, Kind::ProviderConfig] {
            for choice in [
                Choice::Cancel,
                Choice::Create,
                Choice::ChooseAnother,
                Choice::Continue,
            ] {
                let mut p = review(kind, Mode::Resume, Platform::Windows, Writability::Denied);
                assert_eq!(p.choices(), &[Choice::Cancel, Choice::Continue]);
                p.answer(Prompt::Sensitive(kind), choice);
                assert_eq!(
                    p.step(),
                    if choice == Choice::Continue {
                        Step::Ready
                    } else {
                        Step::Declined
                    }
                );
                assert!(!p.can_remember());
            }
        }
        let home = review(
            Kind::Home,
            Mode::Resume,
            Platform::Mac,
            Writability::ReadOnly,
        );
        assert_eq!(home.step(), Step::Ready);
        assert_eq!(home.name, "用户主目录");
        assert!(!home.read_only);
    }

    #[test]
    fn replacements_and_cancellation_do_not_finish_the_old_selection() {
        for (choice, expected) in [
            (Choice::Create, Step::Create),
            (Choice::ChooseAnother, Step::ChooseAnother),
            (Choice::Cancel, Step::Declined),
        ] {
            let mut p = review(
                Kind::Home,
                Mode::New,
                Platform::Windows,
                Writability::Unknown,
            );
            p.answer(Prompt::Sensitive(Kind::Home), choice);
            assert_eq!(p.step(), expected);
            assert!(!p.can_remember());
        }
    }

    #[test]
    fn read_only_and_inconclusive_results_do_not_become_permission_errors() {
        for platform in [Platform::Windows, Platform::Mac, Platform::Linux] {
            for access in [
                Writability::ReadOnly,
                Writability::Unknown,
                Writability::Denied,
            ] {
                let mut p = review(Kind::Ordinary, Mode::New, platform, access);
                let ask = platform == Platform::Windows && access == Writability::Denied;
                if ask {
                    assert_eq!(p.step(), Step::Ask(Prompt::WriteDenied));
                    assert!(!p.can_remember());
                    p.answer(Prompt::WriteDenied, Choice::Continue);
                }
                assert_eq!(p.step(), Step::Ready);
                assert_eq!(p.read_only, !ask && access != Writability::Unknown);
            }
        }
    }
}
