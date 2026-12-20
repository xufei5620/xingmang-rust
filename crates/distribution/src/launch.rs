//! Explicit interactive launches only. No shell or inherited environment.
//! A verified native install and an account-scoped home are both required.
use super::{Channel, Result, Tool};
use std::{path::Path, sync::atomic::AtomicBool};
use xingmang_storage::profile_tx::terminal::TerminalHome;

#[cfg(windows)]
#[allow(unsafe_code)]
mod console;

const UNSUPPORTED: &str = "当前系统暂不支持独立预览终端。";
pub struct Session {
    #[cfg(windows)]
    console: console::Console,
    _home: Box<TerminalHome>,
}
impl Session {
    pub fn poll(&self) -> Result<Option<bool>> {
        #[cfg(windows)]
        return self.console.poll();
        #[cfg(not(windows))]
        Err(UNSUPPORTED)
    }
}

#[cfg(any(windows, test))]
mod environment {
    use super::{Path, Result, Tool, UNSUPPORTED};
    use std::{collections::BTreeMap, ffi::OsString};
    use xingmang_storage::{profile_tx::Profile, tools};
    pub(super) fn kind(tool: Tool) -> Result<Profile> {
        match tool {
            Tool::Claude => Ok(Profile::Claude),
            Tool::Grok => Ok(Profile::Grok),
            Tool::Codex => Ok(Profile::Codex),
            Tool::AntigravityCli => Ok(Profile::Antigravity),
            _ => Err(UNSUPPORTED),
        }
    }
    pub(super) fn build(
        home: &Path,
        windows: &Path,
        tool: Tool,
    ) -> Result<BTreeMap<String, OsString>> {
        kind(tool)?;
        tools::check_directory(home)?;
        let mut env = BTreeMap::<String, OsString>::new();
        for field in ["HOME", "USERPROFILE", "GEMINI_CLI_HOME"] {
            env.insert(field.into(), home.into());
        }
        for (key, dir) in [
            ("", "AppData"),
            ("APPDATA", "AppData/Roaming"),
            ("LOCALAPPDATA", "AppData/Local"),
            ("TEMP", "tmp"),
            ("XDG_CONFIG_HOME", ".config"),
            ("XDG_CACHE_HOME", ".cache"),
            ("", ".local"),
            ("XDG_DATA_HOME", ".local/share"),
            ("XDG_STATE_HOME", ".local/state"),
        ] {
            let path = home.join(dir);
            tools::ensure_private(&path)?;
            tools::check_directory(&path)?;
            if !key.is_empty() {
                env.insert(key.into(), path.into());
            }
        }
        env.insert("TMP".into(), home.join("tmp").into());
        let (key, config) = match tool {
            Tool::Claude => ("CLAUDE_CONFIG_DIR", ".claude"),
            Tool::Codex => ("CODEX_HOME", ".codex"),
            Tool::Grok => ("GROK_HOME", ".grok"),
            Tool::AntigravityCli => ("GEMINI_HOME", ".gemini"),
            _ => return Err(UNSUPPORTED),
        };
        let root = home.join(config);
        tools::check_directory(&root)?;
        env.insert(key.into(), root.into());
        let system = windows.join("System32");
        let paths = [
            system.clone(),
            windows.to_owned(),
            system.join("WindowsPowerShell/v1.0"),
        ];
        env.insert(
            "PATH".into(),
            std::env::join_paths(paths).map_err(|_| UNSUPPORTED)?,
        );
        env.insert("ComSpec".into(), system.join("cmd.exe").into());
        for key in ["SystemRoot", "WINDIR"] {
            env.insert(key.into(), windows.into());
        }
        for (name, value) in [
            ("PYTHONUTF8", "1"),
            ("PYTHONIOENCODING", "utf-8"),
            ("TERM", "xterm-256color"),
            ("COLORTERM", "truecolor"),
            ("LANG", "zh_CN.UTF-8"),
            ("NO_UPDATE_NOTIFIER", "1"),
            ("DISABLE_AUTOUPDATER", "1"),
            ("DISABLE_TELEMETRY", "1"),
            ("DISABLE_ERROR_REPORTING", "1"),
            ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
            ("DO_NOT_TRACK", "1"),
            ("OTEL_SDK_DISABLED", "true"),
        ] {
            env.insert(name.into(), value.into());
        }
        Ok(env)
    }
    #[test]
    fn builds_a_fresh_environment_for_exactly_one_tool() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let windows = home.join("system");
        for (tool, key, dir) in [
            (Tool::Claude, "CLAUDE_CONFIG_DIR", ".claude"),
            (Tool::Grok, "GROK_HOME", ".grok"),
            (Tool::Codex, "CODEX_HOME", ".codex"),
            (Tool::AntigravityCli, "GEMINI_HOME", ".gemini"),
        ] {
            assert!(build(home, &windows, tool).is_err());
            std::fs::create_dir(home.join(dir)).unwrap();
            let vars = build(home, &windows, tool).unwrap();
            assert_eq!(vars[key], home.join(dir).as_os_str());
            assert_eq!(vars["HOME"], home.as_os_str());
            assert_eq!(vars["USERPROFILE"], home.as_os_str());
            assert!(
                std::env::split_paths(&vars["PATH"])
                    .all(|dir| dir.is_absolute() && dir.starts_with(&windows))
            );
            for other in [
                "NODE_OPTIONS",
                "BROWSER",
                "HTTP_PROXY",
                "ANTHROPIC_AUTH_TOKEN",
                "OPENAI_API_KEY",
                "CLAUDE_CONFIG_DIR",
                "CODEX_HOME",
                "GROK_HOME",
                "GEMINI_HOME",
            ] {
                assert_eq!(vars.contains_key(other), key == other);
            }
        }
        assert!(build(home, &windows, Tool::ClaudeDesktop).is_err());
    }
}

pub fn supported() -> bool {
    cfg!(windows)
}
pub fn start(
    root: &Path,
    tool: Tool,
    channel: Channel,
    home: TerminalHome,
    workspace: &Path,
    stop: &AtomicBool,
    check: impl Fn() -> Result<()>,
) -> Result<Session> {
    #[cfg(not(windows))]
    {
        let _ = (root, tool, channel, home, workspace, stop, check);
        Err(UNSUPPORTED)
    }
    #[cfg(windows)]
    {
        use super::launch_args::{Start, arguments};
        use xingmang_storage::tools;
        if environment::kind(tool)? != home.kind()
            || !workspace.is_absolute()
            || workspace.starts_with(root)
        {
            return Err("请选择预览数据目录之外的项目文件夹。");
        }
        check()?;
        home.check()?;
        tools::check_directory(workspace)?;
        let args = arguments(
            tool,
            &super::package_for(tool, channel)?.version,
            &Start::New,
        )?;
        let vars = environment::build(home.path(), &console::windows_root()?, tool)?;
        super::with_active(root, tool, channel, stop, |exe| {
            tools::check_directory(workspace)?;
            home.check()?;
            check()?;
            super::running(stop)?;
            let console = console::start(exe, workspace, &args, &vars)?;
            Ok(Session {
                console,
                _home: Box::new(home),
            })
        })
    }
}
