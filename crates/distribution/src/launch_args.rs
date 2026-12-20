//! 只生成追加在已核验入口之后的交互参数。入口、工作目录和进程由调用方管理。

use std::fmt;
use xingmang_install_core::ExactVersion;
use xingmang_tool_planner::Tool;

#[derive(Clone, Eq, Hash, PartialEq)]
pub enum Start {
    New,
    Last,
    /// 调用方须先核对记录所属的工具和工作目录。这里只验证裸 UUID 的格式。
    Resume(String),
}

impl fmt::Debug for Start {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::New => "New",
            Self::Last => "Last",
            Self::Resume(_) => "Resume(…)",
        })
    }
}

/// 每项均为一个独立参数。版本未知时保留旧版 Codex 的启动方式。
pub fn arguments(tool: Tool, installed: &str, start: &Start) -> Result<Vec<String>, &'static str> {
    let mut args = Vec::new();
    // 全局选项必须在 resume 子命令前面。
    if tool == Tool::Codex && codex_supports_no_daemon(installed) {
        args.push("--no-daemon".to_owned());
    }
    match (tool, start) {
        (Tool::Claude | Tool::Codex | Tool::Grok | Tool::AntigravityCli, Start::New) => {}
        (Tool::Claude | Tool::Grok, Start::Last) => args.push("--continue".to_owned()),
        (Tool::Codex, Start::Last) => args.extend(["resume".to_owned(), "--last".to_owned()]),
        (Tool::Claude | Tool::Codex | Tool::Grok, Start::Resume(id)) => {
            // Claude 和 Grok 会把自由文本解释为标题或搜索词，不能退回模糊匹配。
            if !session_uuid(id) {
                return Err("会话 ID 格式错误");
            }
            let flag = if tool == Tool::Codex {
                "resume"
            } else {
                "--resume"
            };
            args.extend([flag.to_owned(), id.clone()]);
        }
        (Tool::AntigravityCli, Start::Last | Start::Resume(_)) => {
            return Err("Antigravity 命令行暂不支持继续会话");
        }
        (
            Tool::ClaudeDesktop | Tool::CodexDesktop | Tool::AntigravityDesktop | Tool::WorkBuddy,
            _,
        ) => {
            return Err("桌面应用不能使用命令行启动参数");
        }
    }
    Ok(args)
}

pub(crate) fn session_uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

fn codex_supports_no_daemon(installed: &str) -> bool {
    // 与版本探测接受的 Codex 输出保持一致，不从警告或其他工具的输出猜版本。
    let line = installed.trim_ascii();
    if line.contains(['\r', '\n']) {
        return false;
    }
    let mut fields = line.split_ascii_whitespace();
    let value = match (fields.next(), fields.next(), fields.next()) {
        (Some(v), None, None) | (Some("codex-cli"), Some(v), None) => v,
        _ => return false,
    };
    let value = value.strip_prefix('v').unwrap_or(value);
    if ExactVersion::parse(value).is_none() {
        return false;
    }

    // 构建号不影响排序。0.156.0 的预发布版早于支持该选项的首个正式版。
    let release = value.split_once('+').map_or(value, |(v, _)| v);
    let mut parts = release.split(['.', '-']);
    let mut numbers = [0_u64; 3];
    for number in &mut numbers {
        let Some(n) = parts.next().and_then(|s| s.parse().ok()) else {
            return false;
        };
        *number = n;
    }
    let minimum = [0, 156, 0];
    numbers > minimum || (numbers == minimum && !release.contains('-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0199A3C2-7b1e-7d40-9F5a-2c3d4e5f6a7b";

    #[test]
    fn codex_global_option_precedes_both_resume_forms() {
        for version in [
            "0.156.0",
            "v0.156.0+build-1",
            "codex-cli 0.156.1",
            "codex-cli v0.158.0-alpha.13\r\n",
            "1.0.0",
        ] {
            let args = |start| arguments(Tool::Codex, version, &start).unwrap();
            assert_eq!(args(Start::New), ["--no-daemon"]);
            assert_eq!(args(Start::Last), ["--no-daemon", "resume", "--last"]);
            assert_eq!(
                args(Start::Resume(ID.to_owned())),
                ["--no-daemon", "resume", ID]
            );
        }
    }

    #[test]
    fn old_or_unknown_codex_still_resumes_without_global_option() {
        for version in [
            "0.155.99",
            "0.156.0-alpha.3",
            "0.156.0-rc.1+build",
            "",
            "无法读取版本",
            "codex-cli 0.156",
            "grok 1.0.0",
            "codex-cli 0.158.0 --extra",
            "codex-cli\n0.158.0",
            "18446744073709551616.0.0",
        ] {
            let args = |start| arguments(Tool::Codex, version, &start).unwrap();
            assert!(args(Start::New).is_empty());
            assert_eq!(args(Start::Last), ["resume", "--last"]);
            assert_eq!(args(Start::Resume(ID.to_owned())), ["resume", ID]);
        }
    }

    #[test]
    fn claude_and_grok_keep_exact_and_last_sessions_distinct() {
        for tool in [Tool::Claude, Tool::Grok] {
            let args = |start| arguments(tool, "2.1.330", &start).unwrap();
            assert!(args(Start::New).is_empty());
            assert_eq!(args(Start::Last), ["--continue"]);
            assert_eq!(args(Start::Resume(ID.to_owned())), ["--resume", ID]);
        }
    }

    #[test]
    fn only_bare_session_uuids_are_allowed() {
        for tool in [Tool::Claude, Tool::Codex, Tool::Grok] {
            for id in [
                String::new(),
                "--last".to_owned(),
                format!("codex:{ID}"),
                format!("{ID} --extra"),
                format!("{ID}\n"),
                ID.replace('-', ""),
                ID.replacen('-', "0", 1),
                ID.replacen('0', "g", 1),
                ID.replacen('0', "\0", 1),
            ] {
                let start = Start::Resume(id);
                assert_eq!(arguments(tool, "1.0.0", &start), Err("会话 ID 格式错误"));
            }
        }
        assert!(!format!("{:?}", Start::Resume(ID.to_owned())).contains(ID));
    }

    #[test]
    fn antigravity_accepts_only_new_and_desktop_apps_are_rejected() {
        assert!(
            arguments(Tool::AntigravityCli, "1.0.0", &Start::New)
                .unwrap()
                .is_empty()
        );
        for start in [Start::New, Start::Last, Start::Resume(ID.to_owned())] {
            if start != Start::New {
                assert!(arguments(Tool::AntigravityCli, "1.0.0", &start).is_err());
            }
            for tool in [
                Tool::ClaudeDesktop,
                Tool::CodexDesktop,
                Tool::AntigravityDesktop,
                Tool::WorkBuddy,
            ] {
                assert!(arguments(tool, "1.0.0", &start).is_err());
            }
        }
    }
}
