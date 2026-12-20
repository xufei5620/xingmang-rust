//! Standalone smoke test only. The caller checks the native binary's signature
//! and hash and prepares fresh directories with loopback-only fixture configs.

use std::fs::{self, File};
use std::io::{Read, Seek};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::shapes::REPLY;
use xingmang_install_core::Tool;

const PROMPT: &str = "回答一个字：好";
const TIMEOUT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(10);
const OUTPUT_LIMIT: u64 = 512 * 1024;
const PROXY: &str = "http://127.0.0.1:1";
const LOOPBACK: &str = "127.0.0.1,localhost,::1";
const OUTPUT_ERROR: &str = "无法读取命令行配置验收输出";
const TOO_LARGE: &str = "命令行配置验收输出过长";
const TIMED_OUT: &str = "命令行配置验收超时";
const EXIT_ERROR: &str = "命令行配置验收异常退出";
const NO_REPLY: &str = "标准输出没有本机模拟服务的完整回答";

const DIRS: &[(&str, &str)] = &[
    ("APPDATA", "AppData/Roaming"),
    ("LOCALAPPDATA", "AppData/Local"),
    ("PATH", "empty-bin"),
    ("TMP", "tmp"),
    ("TEMP", "tmp"),
    ("TMPDIR", "tmp"),
    ("XDG_RUNTIME_DIR", "runtime"),
    ("XDG_CONFIG_HOME", ".config"),
    ("XDG_DATA_HOME", ".local/share"),
    ("XDG_STATE_HOME", ".local/state"),
    ("XDG_CACHE_HOME", ".cache"),
    ("XDG_CONFIG_DIRS", "config-dirs"),
    ("XDG_DATA_DIRS", "data-dirs"),
    ("CLAUDE_CONFIG_DIR", ".claude"),
    ("CODEX_HOME", ".codex"),
    ("GROK_HOME", ".grok"),
    ("GEMINI_HOME", ".gemini"),
];

pub(super) fn run(
    exe: &Path,
    home: &Path,
    work: &Path,
    tool: Tool,
    current: &impl Fn() -> bool,
) -> Result<(), &'static str> {
    if !current() {
        return Err("演练已取消。");
    }
    let mut command = isolated_command(exe, home, work, tool)?;
    for &(_, subdir) in DIRS {
        fs::create_dir_all(home.join(subdir)).map_err(|_| "无法准备命令行验收临时目录")?;
    }

    // Anonymous files avoid a blocked pipe reader if a descendant keeps a
    // handle open. Check both lengths after exit too, then cap the read itself.
    let mut stdout = tempfile::tempfile_in(home).map_err(|_| OUTPUT_ERROR)?;
    let stderr = tempfile::tempfile_in(home).map_err(|_| OUTPUT_ERROR)?;
    command
        .stdout(stdout.try_clone().map_err(|_| OUTPUT_ERROR)?)
        .stderr(stderr.try_clone().map_err(|_| OUTPUT_ERROR)?);
    let start = Instant::now();
    if !current() {
        return Err("演练已取消。");
    }
    let mut child = command.spawn().map_err(|_| "无法启动命令行配置验收")?;
    drop(command);
    let code = supervise(&mut child, start, &stdout, &stderr, current)?;

    stdout.rewind().map_err(|_| OUTPUT_ERROR)?;
    let mut bytes = Vec::new();
    (&mut stdout)
        .take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| OUTPUT_ERROR)?;
    let err_len = stderr.metadata().map_err(|_| OUTPUT_ERROR)?.len();
    check_limits(start.elapsed(), bytes.len() as u64, err_len)?;
    classify(code, &bytes)
}

fn isolated_command(
    exe: &Path,
    home: &Path,
    work: &Path,
    tool: Tool,
) -> Result<Command, &'static str> {
    if !exe.is_absolute() || !home.is_absolute() || !work.is_absolute() || home == work {
        return Err("命令行验收需要绝对路径和独立工作目录");
    }
    // Windows can launch .cmd and .bat through cmd.exe even with Command::new.
    #[cfg(windows)]
    if !exe
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    {
        return Err("命令行验收只允许原生可执行文件");
    }
    let args: &[&str] = match tool {
        Tool::Claude | Tool::Grok | Tool::AntigravityCli => &["-p", PROMPT],
        Tool::Codex => &["exec", "--skip-git-repo-check", PROMPT],
        _ => return Err("此工具不支持命令行配置验收"),
    };
    let mut command = Command::new(exe);
    command
        .args(args)
        .current_dir(work)
        .stdin(Stdio::null())
        .env_clear()
        .envs([
            ("LANG", "C.UTF-8"),
            ("CI", "1"),
            ("NO_COLOR", "1"),
            ("NO_UPDATE_NOTIFIER", "1"),
            ("DISABLE_AUTOUPDATER", "1"),
            ("DISABLE_TELEMETRY", "1"),
            ("DISABLE_ERROR_REPORTING", "1"),
            ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
            ("DO_NOT_TRACK", "1"),
            ("OTEL_SDK_DISABLED", "true"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("HTTP_PROXY", PROXY),
            ("HTTPS_PROXY", PROXY),
            ("ALL_PROXY", PROXY),
            ("NO_PROXY", LOOPBACK),
        ]);
    #[cfg(not(windows))]
    command.envs([
        ("http_proxy", PROXY),
        ("https_proxy", PROXY),
        ("all_proxy", PROXY),
        ("no_proxy", LOOPBACK),
    ]);
    for key in [
        "HOME",
        "USERPROFILE",
        "CFFIXED_USER_HOME",
        "GEMINI_CLI_HOME",
    ] {
        command.env(key, home);
    }
    for &(key, subdir) in DIRS {
        command.env(key, home.join(subdir));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let windows = std::env::var_os("SystemRoot")
            .filter(|dir| Path::new(dir).is_absolute())
            .ok_or("无法确定 Windows 系统目录")?;
        command
            .creation_flags(CREATE_NO_WINDOW)
            .env("SystemRoot", &windows)
            .env("WINDIR", &windows);
    }
    Ok(command)
}

fn supervise(
    child: &mut Child,
    start: Instant,
    stdout: &File,
    stderr: &File,
    current: &impl Fn() -> bool,
) -> Result<Option<i32>, &'static str> {
    loop {
        let Ok(status) = child.try_wait() else {
            stop(child)?;
            return Err("无法获取命令行验收退出状态");
        };
        if !current() {
            if status.is_none() {
                stop(child)?;
            }
            return Err("登录状态变化或演练已取消。");
        }
        let limits = stdout
            .metadata()
            .and_then(|out| stderr.metadata().map(|err| (out.len(), err.len())))
            .map_err(|_| OUTPUT_ERROR)
            .and_then(|(out, err)| check_limits(start.elapsed(), out, err));
        if let Err(reason) = limits {
            if status.is_none() {
                stop(child)?;
            }
            return Err(reason);
        }
        if let Some(status) = status {
            return Ok(status.code());
        }
        thread::sleep(POLL.min(TIMEOUT.saturating_sub(start.elapsed())));
    }
}

fn stop(child: &mut Child) -> Result<(), &'static str> {
    if child.kill().is_ok() {
        child.wait().map_err(|_| "无法回收命令行验收进程")?;
    } else if !matches!(child.try_wait(), Ok(Some(_))) {
        return Err("无法停止命令行验收进程");
    }
    Ok(())
}

fn check_limits(elapsed: Duration, out: u64, err: u64) -> Result<(), &'static str> {
    if elapsed >= TIMEOUT {
        return Err(TIMED_OUT);
    }
    if out.saturating_add(err) > OUTPUT_LIMIT {
        return Err(TOO_LARGE);
    }
    Ok(())
}

fn classify(code: Option<i32>, stdout: &[u8]) -> Result<(), &'static str> {
    if code != Some(0) {
        return Err(EXIT_ERROR);
    }
    if std::str::from_utf8(stdout).is_ok_and(|text| text.lines().any(|line| line == REPLY)) {
        Ok(())
    } else {
        Err(NO_REPLY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[cfg(windows)]
    const ROOT: &str = r"C:\fixture";
    #[cfg(not(windows))]
    const ROOT: &str = "/fixture";

    #[test]
    fn uses_only_fixed_noninteractive_arguments_and_fixture_paths() {
        let root = Path::new(ROOT);
        let exe = root.join("verified cli.exe");
        let home = root.join("home");
        let work = root.join("work");
        for tool in [Tool::Claude, Tool::Grok, Tool::Codex, Tool::AntigravityCli] {
            let codex = matches!(tool, Tool::Codex);
            let command = isolated_command(&exe, &home, &work, tool).unwrap();
            assert_eq!(command.get_program(), exe.as_os_str());
            assert_eq!(command.get_current_dir(), Some(work.as_path()));
            let args: Vec<_> = command
                .get_args()
                .map(|arg| arg.to_str().unwrap())
                .collect();
            if codex {
                assert_eq!(args, ["exec", "--skip-git-repo-check", "回答一个字：好"]);
            } else {
                assert_eq!(args, ["-p", "回答一个字：好"]);
            }
            let env = |key: &str| {
                command
                    .get_envs()
                    .find(|(k, _)| *k == OsStr::new(key))
                    .and_then(|(_, value)| value)
            };
            for key in ["HOME", "USERPROFILE", "GEMINI_CLI_HOME"] {
                assert_eq!(env(key), Some(home.as_os_str()));
            }
            for &(key, dir) in DIRS {
                assert_eq!(env(key), Some(home.join(dir).as_os_str()));
            }
            for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
                assert_eq!(env(key), Some(OsStr::new("http://127.0.0.1:1")));
            }
            assert_eq!(env("NO_PROXY"), Some(OsStr::new("127.0.0.1,localhost,::1")));
            for key in [
                "ANTHROPIC_API_KEY",
                "ANTHROPIC_BASE_URL",
                "OPENAI_API_KEY",
                "OPENAI_BASE_URL",
                "XAI_API_KEY",
                "GEMINI_API_KEY",
                "AGY_LLM_GATEWAY_URL",
                "AGY_LLM_GATEWAY_API_KEY",
                "AGY_LLM_GATEWAY_WIRE_PROTOCOL",
                "AGY_LLM_GATEWAY_MODELS",
                "NODE_OPTIONS",
                "IS_SANDBOX",
            ] {
                assert_eq!(env(key), None);
            }
        }
    }

    #[test]
    fn rejects_relative_paths_and_shell_wrappers_before_spawning() {
        let root = Path::new(ROOT);
        let exe = root.join("cli.exe");
        let work = root.join("work");
        let relative = Path::new("relative.exe");
        assert!(isolated_command(relative, root, &work, Tool::Claude).is_err());
        assert!(isolated_command(&exe, relative, &work, Tool::Claude).is_err());
        assert!(isolated_command(&exe, root, relative, Tool::Claude).is_err());
        assert!(isolated_command(&exe, root, root, Tool::Claude).is_err());
        #[cfg(windows)]
        for file in ["cli.cmd", "cli.bat", "cli.exe.cmd"] {
            assert!(isolated_command(&root.join(file), root, &work, Tool::Claude).is_err());
        }
    }

    #[test]
    fn bounds_both_streams_and_enforces_deadline_even_on_silent_exit() {
        assert_eq!(check_limits(POLL, OUTPUT_LIMIT - 1, 1), Ok(()));
        assert_eq!(check_limits(POLL, OUTPUT_LIMIT, 1), Err(TOO_LARGE));
        assert_eq!(check_limits(POLL, 1, u64::MAX), Err(TOO_LARGE));
        assert_eq!(check_limits(TIMEOUT - POLL, 0, 0), Ok(()));
        assert_eq!(check_limits(TIMEOUT, 0, 0), Err(TIMED_OUT));
    }

    #[test]
    fn accepts_only_a_complete_stdout_line_after_successful_exit() {
        assert_eq!(classify(Some(1), REPLY.as_bytes()), Err(EXIT_ERROR));
        assert_eq!(classify(None, REPLY.as_bytes()), Err(EXIT_ERROR));
        assert_eq!(classify(Some(0), REPLY.as_bytes()), Ok(()));
        let success = |bytes: &[u8]| classify(Some(0), bytes);
        assert_eq!(success(format!("header\r\n{REPLY}\r\n").as_bytes()), Ok(()));
        assert_eq!(
            success(format!("prefix {REPLY}\n").as_bytes()),
            Err(NO_REPLY)
        );
        assert_eq!(success(format!("{REPLY}extra").as_bytes()), Err(NO_REPLY));
        assert_eq!(success(b""), Err(NO_REPLY));
        assert_eq!(success(b"\xff"), Err(NO_REPLY));
    }
}
