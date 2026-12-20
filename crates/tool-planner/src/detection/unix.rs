//! 仅核对固定目录和入口的元数据。结果不代表版本、来源可信度或启动权限。
use std::os::fd::OwnedFd;

use rustix::fs::{self, AtFlags, FileType, Mode, OFlags, Stat};
use rustix::io::Errno;

use super::{Detection, Evidence, RUNTIMES, Runtime, TOOLS, Tool};
use crate::Platform;

use Evidence::{Found, NotDetected, Unconfirmed};
use Runtime::*;
use Tool::*;

#[derive(Clone, Copy)]
enum Target {
    App(Tool),
    Env(Runtime),
}
use Target::*;

type Entry = (Target, &'static str);
const COMMANDS: &[Entry] = &[
    (App(Claude), "claude"),
    (App(Codex), "codex"),
    (App(Grok), "grok"),
    (App(AntigravityCli), "agy"),
    (Env(Node), "node"),
    (Env(Npm), "npm"),
    (Env(Python), "python3"),
    (Env(Python), "python"),
    (Env(Git), "git"),
];
const BUNDLES: &[(Tool, &str, &str)] = &[
    (ClaudeDesktop, "Claude.app", "Claude"),
    (CodexDesktop, "Codex.app", "Codex"),
    (CodexDesktop, "Codex.app", "ChatGPT"),
    (CodexDesktop, "ChatGPT.app", "ChatGPT"),
    (AntigravityDesktop, "Antigravity.app", "Antigravity"),
    (WorkBuddy, "WorkBuddy.app", "WorkBuddy"),
    (WorkBuddy, "WorkBuddy.app", "Electron"),
    (WorkBuddy, "WorkBuddy AI.app", "WorkBuddy AI"),
];

fn directory_flags() -> OFlags {
    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::DIRECTORY | OFlags::NOFOLLOW
}

fn failure(error: Errno) -> Evidence {
    // O_DIRECTORY | O_NOFOLLOW 遇到链接也可能返回 ENOTDIR。
    if error == Errno::NOENT {
        NotDetected
    } else {
        Unconfirmed
    }
}

// Each openat receives one name relative to a pinned parent. Never pass a
// multi-component string to the kernel with only O_NOFOLLOW on the last part.
fn directory(base: &OwnedFd, path: &str) -> Result<OwnedFd, Evidence> {
    let mut current = None;
    for name in path.split('/') {
        if matches!(name, "" | "." | "..") {
            return Err(Unconfirmed);
        }
        let parent = current.as_ref().unwrap_or(base);
        current =
            Some(fs::openat(parent, name, directory_flags(), Mode::empty()).map_err(failure)?);
    }
    current.ok_or(Unconfirmed)
}

fn home_directory(root: &OwnedFd, platform: Platform, home: &str) -> Option<OwnedFd> {
    // HOME is a hint, never an arbitrary directory to visit. Restrict it to
    // one ordinary username below the platform's default local home root.
    let parent = match platform {
        Platform::Mac => "Users",
        Platform::Linux => "home",
        Platform::Windows => return None,
    };
    let relative = home.strip_prefix('/')?;
    let (base, user) = relative.split_once('/')?;
    if base != parent
        || user.is_empty()
        || user.len() > 255
        || user.starts_with('.')
        || user.contains('/')
        || user.chars().any(char::is_control)
    {
        return None;
    }
    directory(root, relative).ok()
}

fn metadata(parent: &OwnedFd, name: &str) -> Result<Stat, Evidence> {
    if matches!(name, "" | "." | "..") || name.contains('/') {
        return Err(Unconfirmed);
    }
    fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(failure)
}

fn executable(meta: &Stat) -> Evidence {
    if FileType::from_raw_mode(meta.st_mode).is_file()
        && meta.st_mode & 0o111 != 0
        && meta.st_nlink == 1
    {
        Found
    } else {
        Unconfirmed
    }
}

fn version(text: &str, count: usize) -> bool {
    let mut parts = text.split('.');
    parts.clone().count() == count
        && parts.all(|part| {
            !part.is_empty() && part.len() <= 8 && part.bytes().all(|byte| byte.is_ascii_digit())
        })
}

// A single hop can name a versioned sibling or a fixed file under this prefix.
// Never pass a path containing ".." to the OS, even for an npm-managed link.
fn linked_command(prefix: &OwnedFd, bin: &OwnedFd, name: &str) -> Option<Stat> {
    let mut bytes = [0_u8; 256];
    let count = fs::readlinkat_raw(bin, name, &mut bytes[..]).ok()?;
    if count == bytes.len() {
        return None;
    }
    let target = std::str::from_utf8(&bytes[..count]).ok()?;
    let (folder, leaf) = match (name, target) {
        ("grok", t) if t.strip_prefix("grok-").is_some_and(|v| version(v, 3)) => {
            return metadata(bin, t).ok();
        }
        ("python3", t) if t.strip_prefix("python3.").is_some_and(|v| version(v, 1)) => {
            return metadata(bin, t).ok();
        }
        ("npm", "../lib/node_modules/npm/bin/npm-cli.js") => {
            ("lib/node_modules/npm/bin", "npm-cli.js")
        }
        ("npm", "../share/nodejs/npm/bin/npm-cli.js") => ("share/nodejs/npm/bin", "npm-cli.js"),
        ("codex", "../lib/node_modules/@openai/codex/bin/codex.js") => {
            ("lib/node_modules/@openai/codex/bin", "codex.js")
        }
        ("claude", "../lib/node_modules/@anthropic-ai/claude-code/cli.js") => {
            ("lib/node_modules/@anthropic-ai/claude-code", "cli.js")
        }
        ("claude", "../lib/node_modules/@anthropic-ai/claude-code/bin/claude") => {
            ("lib/node_modules/@anthropic-ai/claude-code/bin", "claude")
        }
        _ => return None,
    };
    metadata(&directory(prefix, folder).ok()?, leaf).ok()
}

fn command(prefix: &OwnedFd, bin: &OwnedFd, name: &str) -> Evidence {
    match metadata(bin, name) {
        Ok(meta) if FileType::from_raw_mode(meta.st_mode).is_symlink() => {
            linked_command(prefix, bin, name)
                .as_ref()
                .map_or(Unconfirmed, executable)
        }
        Ok(meta) => executable(&meta),
        Err(reason) => reason,
    }
}

fn merge(slot: &mut Evidence, result: Evidence) {
    if *slot != Found && result != NotDetected {
        *slot = result;
    }
}

pub(super) fn detect() -> Detection {
    let platform = if cfg!(target_os = "macos") {
        Platform::Mac
    } else {
        Platform::Linux
    };
    let Ok(root) = fs::open("/", directory_flags(), Mode::empty()) else {
        return Detection::default();
    };
    let home = std::env::var("HOME").ok();
    scan(&root, platform, std::env::consts::ARCH, home.as_deref())
}

fn scan(root: &OwnedFd, platform: Platform, arch: &str, home: Option<&str>) -> Detection {
    let home = home.and_then(|path| home_directory(root, platform, path));
    let mut snapshot = Detection::default();
    if home.is_some() {
        for tool in TOOLS {
            if tool.visible(platform, arch) {
                snapshot.tools[tool as usize] = NotDetected;
            }
        }
        snapshot.runtimes = [NotDetected; RUNTIMES.len()];
    }

    let mut check = |base: &OwnedFd, path: &str, commands: &[Entry]| {
        let dirs = directory(base, path).and_then(|prefix| {
            let bin = directory(&prefix, "bin")?;
            Ok((prefix, bin))
        });
        for &(target, name) in commands {
            let slot = match target {
                App(tool) if !tool.visible(platform, arch) => continue,
                App(tool) => &mut snapshot.tools[tool as usize],
                Env(runtime) => &mut snapshot.runtimes[runtime as usize],
            };
            if *slot != Found {
                let result = match &dirs {
                    Ok((prefix, bin)) => command(prefix, bin, name),
                    Err(reason) => *reason,
                };
                merge(slot, result);
            }
        }
    };

    check(root, "usr", COMMANDS);
    check(root, "usr/local", COMMANDS);
    if platform == Platform::Mac {
        check(root, "opt/homebrew", COMMANDS);
    }
    if let Some(home) = &home {
        for prefix in [".local", ".npm-global", ".volta"] {
            check(home, prefix, COMMANDS);
        }
        check(home, ".grok", &[(App(Grok), "grok")]);
        let managed = if platform == Platform::Mac {
            "Library/Application Support/XingMangAI"
        } else {
            ".local/share/XingMangAI"
        };
        check(
            home,
            &format!("{managed}/Cli/npm"),
            &[
                (App(Claude), "claude"),
                (App(Codex), "codex"),
                (App(Grok), "grok"),
            ],
        );
        check(
            home,
            &format!("{managed}/Runtime/node"),
            &[(Env(Node), "node"), (Env(Npm), "npm")],
        );
    }
    if platform == Platform::Mac {
        for base in std::iter::once(root).chain(home.as_ref()) {
            for &(tool, bundle, name) in BUNDLES {
                let slot = &mut snapshot.tools[tool as usize];
                if *slot == Found || !tool.visible(platform, arch) {
                    continue;
                }
                let entry = directory(base, &format!("Applications/{bundle}/Contents/MacOS"))
                    .and_then(|dir| metadata(&dir, name));
                let result = match entry {
                    // 旧聊天程序也叫 ChatGPT.app，仅凭同名入口不足以识别 Codex。
                    Ok(_) if bundle == "ChatGPT.app" => Unconfirmed,
                    Ok(meta) => executable(&meta),
                    Err(reason) => reason,
                };
                merge(slot, result);
            }
        }
    }
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs as fixture;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::Path;
    use tempfile::tempdir;

    fn program(root: &Path, name: &str) {
        let path = root.join(name);
        fixture::create_dir_all(path.parent().unwrap()).unwrap();
        fixture::write(&path, b"synthetic fixture").unwrap();
        fixture::set_permissions(path, fixture::Permissions::from_mode(0o755)).unwrap();
    }

    fn inspect(root: &Path, platform: Platform, arch: &str, home: Option<&str>) -> Detection {
        let root = fs::open(root, directory_flags(), Mode::empty()).unwrap();
        scan(&root, platform, arch, home)
    }

    fn linux(root: &Path) -> Detection {
        inspect(root, Platform::Linux, "x86_64", Some("/home/test"))
    }

    #[test]
    fn linux_limits_the_inventory_to_supported_commands_and_fixed_paths() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        for name in [
            "usr/bin/git",
            "usr/local/bin/python3",
            "home/test/.local/bin/claude",
            "home/test/.local/share/XingMangAI/Cli/npm/bin/codex",
            "home/test/.local/share/XingMangAI/Runtime/node/bin/node",
            "home/test/.local/share/XingMangAI/Cli/launchers/grok",
            "home/test/other/bin/npm",
            "home/test/.local/bin/agy",
            "Applications/Codex.app/Contents/MacOS/Codex",
        ] {
            program(root, name);
        }
        let result = linux(root);
        assert_eq!(result.runtime(Node), Found);
        assert_eq!(result.runtime(Npm), NotDetected);
        assert_eq!(result.runtime(Python), Found);
        assert_eq!(result.runtime(Git), Found);
        assert_eq!(result.tool(Claude), Found);
        assert_eq!(result.tool(Codex), Found);
        assert_eq!(result.tool(Grok), NotDetected);
        for tool in TOOLS {
            if !tool.visible(Platform::Linux, "x86_64") {
                assert_eq!(result.tool(tool), Unconfirmed);
            }
        }
    }

    #[test]
    fn mac_checks_bundle_executables_separately_from_cli_entries() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        for name in [
            "opt/homebrew/bin/node",
            "Users/test/.local/bin/agy",
            "Users/test/Library/Application Support/XingMangAI/Cli/npm/bin/claude",
            "Users/test/Applications/WorkBuddy AI.app/Contents/MacOS/WorkBuddy AI",
            "Applications/Antigravity.app/Contents/MacOS/Antigravity",
            "Applications/ChatGPT.app/Contents/MacOS/ChatGPT",
            "Applications/ChatGPT.app/Contents/Resources/codex",
        ] {
            program(root, name);
        }
        fixture::create_dir_all(root.join("Applications/Claude.app")).unwrap();
        let mac = |arch: &str| inspect(root, Platform::Mac, arch, Some("/Users/test"));
        let result = mac("aarch64");
        assert_eq!(result.runtime(Node), Found);
        assert_eq!(result.tool(Claude), Found);
        assert_eq!(result.tool(ClaudeDesktop), NotDetected);
        assert_eq!(result.tool(WorkBuddy), Found);
        assert_eq!(result.tool(Codex), NotDetected);
        assert_eq!(result.tool(CodexDesktop), Unconfirmed);
        assert_eq!(result.tool(AntigravityCli), Found);
        assert_eq!(result.tool(AntigravityDesktop), Found);
        let unsupported = mac("unknown");
        assert_eq!(unsupported.tool(AntigravityCli), Unconfirmed);
        assert_eq!(unsupported.tool(AntigravityDesktop), Unconfirmed);
        program(root, "Applications/Codex.app/Contents/MacOS/Codex");
        assert_eq!(mac("x86_64").tool(CodexDesktop), Found);
    }

    #[test]
    fn only_pinned_links_with_a_single_regular_target_are_evidence() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let bin = root.join("usr/bin");
        fixture::create_dir_all(&bin).unwrap();
        program(root, "usr/lib/node_modules/npm/bin/npm-cli.js");
        symlink("../lib/node_modules/npm/bin/npm-cli.js", bin.join("npm")).unwrap();
        program(root, "usr/bin/python3.12");
        symlink("python3.12", bin.join("python3")).unwrap();
        program(root, "home/test/.grok/bin/grok-1.2.3");
        symlink("grok-1.2.3", root.join("home/test/.grok/bin/grok")).unwrap();
        program(root, "usr/bin/other");
        symlink("other", bin.join("node")).unwrap();
        symlink(
            "../lib/node_modules/@openai/codex/bin/codex.js",
            bin.join("codex"),
        )
        .unwrap();
        let result = linux(root);
        assert_eq!(result.runtime(Npm), Found);
        assert_eq!(result.runtime(Python), Found);
        assert_eq!(result.tool(Grok), Found);
        assert_eq!(result.runtime(Node), Unconfirmed);
        assert_eq!(result.tool(Codex), Unconfirmed);

        let target = root.join("usr/lib/node_modules/npm/bin/npm-cli.js");
        fixture::rename(&target, target.with_file_name("actual")).unwrap();
        symlink("actual", &target).unwrap();
        assert_eq!(linux(root).runtime(Npm), Unconfirmed);
    }

    #[test]
    fn directory_replacement_cannot_redirect_an_open_probe() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        program(root, "usr/bin/git");
        program(root, "other/bin/node");
        let base = fs::open(root, directory_flags(), Mode::empty()).unwrap();
        let pinned = directory(&base, "usr").unwrap();
        fixture::rename(root.join("usr"), root.join("original")).unwrap();
        symlink("other", root.join("usr")).unwrap();
        let bin = directory(&pinned, "bin").unwrap();
        assert_eq!(command(&pinned, &bin, "git"), Found);
        assert_eq!(command(&pinned, &bin, "node"), NotDetected);
        assert!(matches!(directory(&base, "usr/bin"), Err(Unconfirmed)));
    }

    #[test]
    fn disallowed_entries_stay_unknown_unless_an_independent_candidate_is_found() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        program(root, "outside/git");
        fixture::create_dir_all(root.join("home/test/.local")).unwrap();
        symlink(root.join("outside"), root.join("home/test/.local/bin")).unwrap();
        assert_eq!(linux(root).runtime(Git), Unconfirmed);
        program(root, "usr/bin/git");
        assert_eq!(linux(root).runtime(Git), Found);
        fixture::remove_file(root.join("home/test/.local/bin")).unwrap();
        let bin = root.join("usr/bin");
        fixture::write(bin.join("node"), b"not executable").unwrap();
        fixture::hard_link(bin.join("git"), bin.join("claude")).unwrap();
        symlink(root.join("outside/git"), bin.join("grok")).unwrap();
        symlink("codex", bin.join("codex")).unwrap();
        let result = linux(root);
        assert_eq!(result.runtime(Node), Unconfirmed);
        assert_eq!(result.runtime(Git), Unconfirmed);
        assert_eq!(result.tool(Claude), Unconfirmed);
        assert_eq!(result.tool(Grok), Unconfirmed);
        assert_eq!(result.tool(Codex), Unconfirmed);
        assert_eq!(result.runtime(Python), NotDetected);
        program(root, "usr/local/bin/codex");
        assert_eq!(linux(root).tool(Codex), Found);
    }

    #[test]
    fn an_unknown_or_redirected_home_does_not_hide_system_evidence() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        program(root, "usr/bin/node");
        program(root, "home/other/.local/bin/claude");
        symlink("other", root.join("home/test")).unwrap();
        for home in [
            None,
            Some("home/other"),
            Some("/home/test"),
            Some("/home/../home/other"),
            Some("/home//other"),
            Some("/Users/other"),
            Some("/home/missing"),
        ] {
            let result = inspect(root, Platform::Linux, "x86_64", home);
            assert_eq!(result.runtime(Node), Found);
            assert_eq!(result.tool(Claude), Unconfirmed);
            assert_eq!(result.runtime(Git), Unconfirmed);
        }
    }
}
