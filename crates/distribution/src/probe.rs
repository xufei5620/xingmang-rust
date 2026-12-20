//! 仅供安装流程核对已验证签名和摘要的原生 CLI。调用方负责路径和文件信任检查。

use std::fs::{self, File};
use std::io::{Read, Seek};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use xingmang_tool_planner::Tool;

const TIMEOUT: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(10);
const OUTPUT_LIMIT: u64 = 16 * 1024;
const CANCELLED: &str = "已取消工具版本检查";
const PROFILE_ERROR: &str = "无法创建版本检查的临时目录";
const OUTPUT_ERROR: &str = "无法读取工具版本信息";
const TOO_LARGE: &str = "工具版本检查输出过长";

pub(super) fn probe(
    exe: &Path,
    temp_root: &Path,
    tool: Tool,
    version: &str,
    cancel: &AtomicBool,
) -> Result<(), &'static str> {
    match tool {
        Tool::Claude | Tool::Codex | Tool::Grok | Tool::AntigravityCli => {}
        _ => return Err("此工具不支持命令行版本检查"),
    }
    if cancel.load(Ordering::Acquire) {
        return Err(CANCELLED);
    }
    if !exe.is_absolute() || !temp_root.is_absolute() {
        return Err("版本检查需要绝对路径");
    }
    // Windows 上 Command 可能经由命令解释器运行批处理文件。
    #[cfg(windows)]
    if !exe
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("exe"))
    {
        return Err("版本检查只支持原生可执行文件");
    }

    let mut builder = tempfile::Builder::new();
    builder.prefix("xm-probe-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let profile = builder.tempdir_in(temp_root).map_err(|_| PROFILE_ERROR)?;
    let root = profile.path();
    let mut command = isolated_command(exe, root)?;

    // 匿名文件避免写满管道或后代持有管道导致读取线程无法退出。
    // 轮询时检查总量，退出后还要复查。磁盘占用可能在两次轮询间短暂超限。
    let mut stdout = tempfile::tempfile_in(root).map_err(|_| OUTPUT_ERROR)?;
    let stderr = tempfile::tempfile_in(root).map_err(|_| OUTPUT_ERROR)?;
    command
        .stdout(stdout.try_clone().map_err(|_| OUTPUT_ERROR)?)
        .stderr(stderr.try_clone().map_err(|_| OUTPUT_ERROR)?);
    if cancel.load(Ordering::Acquire) {
        return Err(CANCELLED);
    }
    let start = Instant::now();
    let mut child = command.spawn().map_err(|_| "无法启动工具版本检查")?;
    drop(command);
    supervise(&mut child, start, cancel, &stdout, &stderr)?;

    stdout.rewind().map_err(|_| OUTPUT_ERROR)?;
    let mut bytes = Vec::new();
    stdout
        .take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| OUTPUT_ERROR)?;
    if bytes.len() as u64 > OUTPUT_LIMIT {
        return Err(TOO_LARGE);
    }
    if cancel.load(Ordering::Acquire) {
        return Err(CANCELLED);
    }
    if !matches_version(tool, version, &bytes) {
        return Err("工具报告的版本与安装版本不一致");
    }
    Ok(())
}

fn isolated_command(exe: &Path, root: &Path) -> Result<Command, &'static str> {
    let mut command = Command::new(exe);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .current_dir(root)
        .env_clear()
        .envs([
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
        ]);
    for key in [
        "HOME",
        "USERPROFILE",
        "CFFIXED_USER_HOME",
        "XDG_RUNTIME_DIR",
        "TMPDIR",
        "TMP",
        "TEMP",
    ] {
        command.env(key, root);
    }
    for key in [
        "PATH",
        "APPDATA",
        "LOCALAPPDATA",
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "GROK_HOME",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CONFIG_DIRS",
        "XDG_DATA_DIRS",
    ] {
        let dir = root.join(key);
        fs::create_dir(&dir).map_err(|_| PROFILE_ERROR)?;
        command.env(key, dir);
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
    cancel: &AtomicBool,
    stdout: &File,
    stderr: &File,
) -> Result<(), &'static str> {
    loop {
        // 先取退出状态再查长度，避免快速退出时遗漏最后一批输出。
        let Ok(status) = child.try_wait() else {
            stop(child)?;
            return Err("无法取得工具版本检查的退出状态");
        };
        let lengths = stdout
            .metadata()
            .and_then(|out| stderr.metadata().map(|err| (out.len(), err.len())));
        let limits = match lengths {
            Ok((out, err)) => {
                check_limits(cancel.load(Ordering::Acquire), start.elapsed(), out, err)
            }
            Err(_) => Err(OUTPUT_ERROR),
        };
        if let Err(reason) = limits {
            if status.is_none() {
                stop(child)?;
            }
            return Err(reason);
        }
        match status {
            Some(status) if status.success() => return Ok(()),
            Some(_) => return Err("工具版本检查异常退出"),
            None => thread::sleep(POLL.min(TIMEOUT.saturating_sub(start.elapsed()))),
        }
    }
}

fn stop(child: &mut Child) -> Result<(), &'static str> {
    // kill 可能与正常退出同时发生。终止失败时不做无界等待。
    if child.kill().is_ok() {
        child.wait().map_err(|_| "无法回收工具版本检查进程")?;
    } else if !matches!(child.try_wait(), Ok(Some(_))) {
        return Err("无法停止工具版本检查进程");
    }
    Ok(())
}

fn check_limits(
    cancelled: bool,
    elapsed: Duration,
    stdout: u64,
    stderr: u64,
) -> Result<(), &'static str> {
    if cancelled {
        return Err(CANCELLED);
    }
    if elapsed >= TIMEOUT {
        return Err("工具版本检查超时");
    }
    if stdout.saturating_add(stderr) > OUTPUT_LIMIT {
        return Err(TOO_LARGE);
    }
    Ok(())
}

pub(super) fn matches_version(tool: Tool, expected: &str, bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let line = text.trim_ascii();
    if expected.is_empty() || line.contains(['\r', '\n']) {
        return false;
    }
    // 最长的已知格式四个字段。保留第五个字段以拒绝多余的内容。
    let fields: Vec<_> = line.split_ascii_whitespace().take(5).collect();
    let version = match (tool, fields.as_slice()) {
        (Tool::Claude | Tool::Codex | Tool::Grok | Tool::AntigravityCli, [v])
        | (Tool::AntigravityCli, ["agy" | "antigravity" | "Antigravity", v])
        | (Tool::Claude, [v, "(Claude", "Code)"])
        | (Tool::Claude, ["Claude", v, "(Claude", "Code)"])
        | (Tool::Claude, ["Claude", v])
        | (Tool::Codex, ["codex-cli", v])
        | (Tool::Grok, ["Grok" | "grok" | "grok-cli", v]) => *v,
        (Tool::Grok, ["grok", v, build])
            if build
                .strip_prefix('(')
                .and_then(|s| s.strip_suffix(')'))
                .is_some_and(|hash| {
                    hash.len() == 12 && hash.bytes().all(|b| b.is_ascii_hexdigit())
                }) =>
        {
            *v
        }
        _ => return false,
    };
    version.strip_prefix('v').unwrap_or(version) == expected
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_known_native_banners_and_line_endings() {
        assert!(matches_version(
            Tool::Claude,
            "2.1.353",
            b"2.1.353 (Claude Code)\r\n"
        ));
        assert!(matches_version(
            Tool::Claude,
            "2.1.353",
            b"Claude 2.1.353 (Claude Code)"
        ));
        assert!(matches_version(
            Tool::Codex,
            "0.179.0",
            b"codex-cli 0.179.0\n"
        ));
        for banner in [
            "grok 1.0.116 (a12bd3b12345)",
            "Grok 1.0.116",
            "grok v1.0.116",
            "v1.0.116",
            "1.0.116",
        ] {
            assert!(matches_version(Tool::Grok, "1.0.116", banner.as_bytes()));
        }
    }

    #[test]
    fn rejects_partial_versions_wrong_tools_and_extra_text() {
        for line in [
            "grok 1.0.116 (not-a-commit)",
            "grok 1.0.115 (a12bd3b12345)",
            "grok 1.0.116 (a12bd3b12345) extra",
        ] {
            assert!(!matches_version(Tool::Grok, "1.0.116", line.as_bytes()));
        }
        for banner in [
            "codex-cli 0.179.01",
            "codex-cli 10.179.0",
            "codex-cli 0.179.0-beta",
            "codex-cli 0.179.0+dev",
            "grok 0.179.0",
            "expected 0.179.0",
            "codex-cli\n0.179.0",
            "codex-cli 0.179.0\nwarning",
            "codex-cli 0.179.0 0.180.0",
            "",
        ] {
            assert!(!matches_version(Tool::Codex, "0.179.0", banner.as_bytes()));
        }
        assert!(!matches_version(Tool::Grok, "1.0.116", b"1.0.116\xff"));
        assert!(!matches_version(
            Tool::Claude,
            "2.1.353",
            b"Claude 2.1.353 (Claude Code) extra"
        ));
    }

    #[test]
    fn both_streams_share_one_budget_without_overflow() {
        assert_eq!(check_limits(false, POLL, 1, OUTPUT_LIMIT - 1), Ok(()));
        assert_eq!(check_limits(false, POLL, OUTPUT_LIMIT, 1), Err(TOO_LARGE));
        assert_eq!(check_limits(false, POLL, 1, u64::MAX), Err(TOO_LARGE));
    }

    #[test]
    fn cancellation_and_the_deadline_do_not_require_any_output() {
        assert_eq!(check_limits(true, Duration::ZERO, 0, 0), Err(CANCELLED));
        assert_eq!(check_limits(false, TIMEOUT - POLL, 0, 0), Ok(()));
        assert_eq!(check_limits(false, TIMEOUT, 0, 0), Err("工具版本检查超时"));
    }
}
