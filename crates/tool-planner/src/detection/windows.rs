//! 候选清单只含固定的程序名和相对路径，不枚举目录，不启动任何入口。
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::{Detection, Evidence, RUNTIMES, Runtime, TOOLS, Tool};
use crate::Platform;

mod local;
#[cfg(test)]
mod tests;

const PATH_LIMIT: usize = 32;

#[derive(Clone, Copy)]
enum Target {
    App(Tool),
    Env(Runtime),
}

use Runtime::*;
use Target::*;
use Tool::*;

type Entry = (Target, &'static str);
const COMMANDS: &[Entry] = &[
    (App(Claude), "claude.exe"),
    (App(Claude), "claude.cmd"),
    (App(Codex), "codex.exe"),
    (App(Codex), "codex.cmd"),
    (App(AntigravityCli), "agy.exe"),
    (App(Grok), "grok.exe"),
    (App(Grok), "grok.cmd"),
    (Env(Node), "node.exe"),
    (Env(Npm), "npm.cmd"),
    (Env(Npm), "npm.exe"),
    (Env(Python), "python.exe"),
    (Env(Python), "python3.exe"),
    (Env(Git), "git.exe"),
];

const NODE: &[Entry] = &[(Env(Node), "node.exe"), (Env(Npm), "npm.cmd")];
const GIT: &[Entry] = &[(Env(Git), "git.exe")];
const WORKBUDDY: &[Entry] = &[(App(WorkBuddy), "WorkBuddy.exe")];
const WORKBUDDY_AI: &[Entry] = &[(App(WorkBuddy), "WorkBuddyAI.exe")];
const CLAUDE_APP: &[Entry] = &[(App(ClaudeDesktop), "Claude.exe")];
const CODEX_APP: &[Entry] = &[
    (App(CodexDesktop), "Codex.exe"),
    (App(CodexDesktop), "ChatGPT.exe"),
];

pub(super) fn detect() -> Detection {
    scan(std::env::consts::ARCH, |name| std::env::var_os(name))
}

fn scan(arch: &str, read: impl Fn(&str) -> Option<OsString>) -> Detection {
    let mut snapshot = Detection {
        tools: [Evidence::NotDetected; TOOLS.len()],
        runtimes: [Evidence::NotDetected; RUNTIMES.len()],
    };
    let mut check = |dir: &Path, entries: &[Entry]| {
        let mut directory = None;
        for &(target, name) in entries {
            let slot = match target {
                App(tool) if !tool.visible(Platform::Windows, arch) => continue,
                App(tool) => &mut snapshot.tools[tool as usize],
                Env(runtime) => &mut snapshot.runtimes[runtime as usize],
            };
            if *slot == Evidence::Found {
                continue;
            }
            let result = match directory.get_or_insert_with(|| local::Directory::open(dir)) {
                Ok(directory) => directory.entry(name),
                Err(reason) => *reason,
            };
            // 其他目录的缺失不能覆盖已经发现的入口或一次无法确认的查询。
            if result != Evidence::NotDetected {
                *slot = result;
            }
        }
    };

    let location = |key| read(key).filter(|s| !s.is_empty()).map(PathBuf::from);
    if let Some(home) = location("USERPROFILE") {
        check(&home.join(r".local\bin"), COMMANDS);
        check(&home.join(r".grok\bin"), &[(App(Grok), "grok.exe")]);
    }
    if let Some(roaming) = location("APPDATA") {
        check(&roaming.join("npm"), COMMANDS);
    }
    if let Some(local) = location("LOCALAPPDATA") {
        check(&local.join(r"agy\bin"), &[(App(AntigravityCli), "agy.exe")]);
        check(&local.join("AnthropicClaude"), CLAUDE_APP);
        check(&local.join("WorkBuddy"), WORKBUDDY);
        check(&local.join("WorkBuddyAI"), WORKBUDDY_AI);
        let programs = local.join("Programs");
        check(&programs.join("Claude"), CLAUDE_APP);
        check(&programs.join("WorkBuddy"), WORKBUDDY);
        check(&programs.join("WorkBuddyAI"), WORKBUDDY_AI);
        check(
            &programs.join("antigravity"),
            &[(App(AntigravityDesktop), "Antigravity.exe")],
        );
        check(
            &programs.join(r"Python\Python312"),
            &[(Env(Python), "python.exe")],
        );
        check(&programs.join(r"Git\cmd"), GIT);
        check(&programs.join("nodejs"), NODE);
    }
    if let Some(programs) = location("ProgramFiles") {
        check(&programs.join("nodejs"), NODE);
        check(&programs.join(r"Git\cmd"), GIT);
        check(&programs.join(r"Git\bin"), GIT);
        check(&programs.join("WorkBuddy"), WORKBUDDY);
        check(&programs.join("WorkBuddyAI"), WORKBUDDY_AI);
    }
    if let Some(path) = read("PATH") {
        for dir in std::env::split_paths(&path).take(PATH_LIMIT) {
            if !dir.is_absolute() || !local::valid_directory(&dir) {
                continue;
            }
            // 商店应用的别名和内置 CLI 不能算独立命令。只检查 PATH 已给出的应用目录。
            let lower = dir
                .to_string_lossy()
                .replace('/', "\\")
                .to_ascii_lowercase();
            let lower = lower.trim_end_matches('\\');
            if let Some((_, suffix)) = lower.split_once(r"\windowsapps\") {
                let Some((package, folder)) = suffix.split_once('\\') else {
                    continue;
                };
                let app = match folder {
                    "app" => &dir,
                    r"app\resources" => dir.parent().unwrap_or(&dir),
                    _ => continue,
                };
                if package.starts_with("openai.codex_") || package.starts_with("openai.codexbeta_")
                {
                    check(app, CODEX_APP);
                } else if package.starts_with("claude_") {
                    check(app, CLAUDE_APP);
                }
            } else if lower.ends_with(r"\anthropicclaude") || lower.ends_with(r"\programs\claude") {
                check(&dir, CLAUDE_APP);
            } else if !lower.ends_with(r"\windowsapps") {
                check(&dir, COMMANDS);
            }
        }
    }
    for tool in TOOLS {
        if !tool.visible(Platform::Windows, arch) {
            snapshot.tools[tool as usize] = Evidence::Unconfirmed;
        }
    }
    snapshot
}
