//! Verify a staged, single-architecture macOS CLI. The caller separately pins
//! the archive and expanded tree. Never execute the candidate to identify it.

use crate::Result;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use xingmang_storage::tools;
use xingmang_tool_planner::Tool;

const INVALID: &str = "命令行工具不是有效的 Mac 原生可执行文件。";
const WRONG_CPU: &str = "命令行工具与当前 Mac 版本的处理器架构不匹配。";
const UNSUPPORTED: &str = "此工具没有已确认的 Mac 命令行发布者。";
const UNVERIFIED: &str = "命令行工具未通过官方发布者签名校验。";
const TIMED_OUT: &str = "Mac 签名校验超时。";
const TIMEOUT: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_millis(20);

// These literals come from the CLI-specific macos-claude, macos-codex,
// macos-grok and antigravity-cli-macos policies. No value from the package
// itself, its filename, or the environment enters the requirement.
fn requirement(tool: Tool) -> Result<String> {
    let (team, identifier) = match tool {
        Tool::Claude => ("Q6L2SF6YDW", ""),
        Tool::Codex => ("2DC432GLL2", ""),
        Tool::Grok => ("5Y6N3AJ54S", ""),
        Tool::AntigravityCli => ("EQHXZ8M8AV", "identifier \"cli\" and "),
        _ => return Err(UNSUPPORTED),
    };
    Ok(format!(
        "-R={identifier}anchor apple generic and \
         certificate 1[field.1.2.840.113635.100.6.2.6] exists and \
         certificate leaf[field.1.2.840.113635.100.6.1.13] exists and \
         certificate leaf[subject.OU] = \"{team}\""
    ))
}

// Only thin, little-endian mach_header_64 / MH_EXECUTE is in this catalog.
// Reject universal containers instead of trusting their outer CPU table.
fn check_header(mut input: impl Read, size: u64, arch: &str) -> Result<()> {
    let expected = match arch {
        "aarch64" => 0x0100_000c,
        "x86_64" => 0x0100_0007,
        _ => return Err(WRONG_CPU),
    };
    let mut header = [0u8; 32];
    input.read_exact(&mut header).map_err(|_| INVALID)?;
    let mut fields = [0u32; 8];
    for (field, bytes) in fields.iter_mut().zip(header.as_chunks::<4>().0) {
        *field = u32::from_le_bytes(*bytes);
    }
    let [magic, cpu, _, kind, commands, command_bytes, _, _] = fields;
    if magic != 0xfeed_facf
        || kind != 2
        || commands == 0
        || commands > command_bytes / 8
        || !command_bytes.is_multiple_of(8)
        || 32 + u64::from(command_bytes) > size
    {
        return Err(INVALID);
    }
    if cpu != expected {
        return Err(WRONG_CPU);
    }
    Ok(())
}

fn codesign(path: &Path, tool: Tool) -> Result<Command> {
    if !path.is_absolute() {
        return Err(INVALID);
    }
    // No diagnostic text is proof of identity. Suppress both streams entirely
    // so forged output cannot be parsed, logged, or exhaust a pipe or file.
    let mut command = Command::new("/usr/bin/codesign");
    command
        .args(["--verify", "--strict"])
        .arg(requirement(tool)?)
        .arg(path)
        .current_dir("/")
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(command)
}

fn outcome(elapsed: Duration, success: Option<bool>) -> Option<Result<()>> {
    if elapsed >= TIMEOUT {
        return Some(Err(TIMED_OUT));
    }
    success.map(|ok| if ok { Ok(()) } else { Err(UNVERIFIED) })
}

fn stop(child: &mut Child) -> Result<()> {
    // A normal exit can race the kill. Bound the wait for reaping too.
    let _ = child.kill();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        match child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) => thread::sleep(POLL),
            Err(_) => break,
        }
    }
    Err("无法停止 Mac 签名校验进程。")
}

fn run(mut command: Command) -> Result<()> {
    let start = Instant::now();
    let mut child = command.spawn().map_err(|_| "无法启动 Mac 签名校验。")?;
    loop {
        let Ok(status) = child.try_wait() else {
            stop(&mut child)?;
            return Err("无法读取 Mac 签名校验结果。");
        };
        if let Some(result) = outcome(start.elapsed(), status.map(|s| s.success())) {
            if status.is_none() {
                stop(&mut child)?;
            }
            return result;
        }
        thread::sleep(POLL.min(TIMEOUT.saturating_sub(start.elapsed())));
    }
}

pub(crate) fn verify(path: &Path, tool: Tool) -> Result<()> {
    if !cfg!(target_os = "macos") {
        return Err("当前系统不支持 Mac 签名校验。");
    }
    let command = codesign(path, tool)?;
    let file = tools::open_source(path)?;
    let before = file.metadata().map_err(|_| INVALID)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // No set-id, special bits or foreign writers on a staged executable.
        if before.mode() & 0o7122 != 0o100 {
            return Err(INVALID);
        }
    }
    check_header(&file, before.len(), std::env::consts::ARCH)?;
    tools::same_file(path, &file)?;
    run(command)?;
    tools::same_file(path, &file)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let after = file.metadata().map_err(|_| INVALID)?;
        if before.len() != after.len()
            || before.ctime() != after.ctime()
            || before.ctime_nsec() != after.ctime_nsec()
        {
            return Err("校验期间命令行工具已被修改。");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(cpu: u32) -> [u8; 32] {
        let mut bytes = [0; 32];
        bytes[..4].copy_from_slice(&0xfeed_facfu32.to_le_bytes());
        bytes[4..8].copy_from_slice(&cpu.to_le_bytes());
        bytes[12..16].copy_from_slice(&2u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&16u32.to_le_bytes());
        bytes
    }

    #[test]
    fn matches_cpu_from_the_executable_not_its_name() {
        let arm = header(0x0100_000c);
        let intel = header(0x0100_0007);
        assert_eq!(check_header(arm.as_slice(), 48, "aarch64"), Ok(()));
        assert_eq!(check_header(intel.as_slice(), 48, "x86_64"), Ok(()));
        assert_eq!(check_header(arm.as_slice(), 48, "x86_64"), Err(WRONG_CPU));
        assert_eq!(
            check_header(intel.as_slice(), 48, "aarch64"),
            Err(WRONG_CPU)
        );
        assert_eq!(check_header(arm.as_slice(), 48, "x86"), Err(WRONG_CPU));
    }

    #[test]
    fn rejects_short_fat_non_executable_and_impossible_load_commands() {
        let arm = header(0x0100_000c);
        assert_eq!(check_header(&arm[..31], 48, "aarch64"), Err(INVALID));
        assert_eq!(check_header(arm.as_slice(), 47, "aarch64"), Err(INVALID));
        for (offset, value) in [
            (0, 0xbeba_fecau32),
            (0, 0xfeed_face),
            (12, 6),
            (16, 0),
            (16, u32::MAX),
            (20, 15),
        ] {
            let mut bytes = arm;
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            assert_eq!(check_header(bytes.as_slice(), 48, "aarch64"), Err(INVALID));
        }
    }

    #[test]
    fn pins_each_cli_to_its_own_developer_id_in_one_argument() {
        let path = Path::new(if cfg!(windows) {
            r"C:\staged tools\--entry"
        } else {
            "/staged tools/--entry"
        });
        for (tool, team) in [
            (Tool::Claude, "Q6L2SF6YDW"),
            (Tool::Codex, "2DC432GLL2"),
            (Tool::Grok, "5Y6N3AJ54S"),
            (Tool::AntigravityCli, "EQHXZ8M8AV"),
        ] {
            let command = codesign(path, tool).unwrap();
            assert_eq!(command.get_program(), "/usr/bin/codesign");
            let args: Vec<_> = command.get_args().collect();
            assert_eq!(args.len(), 4);
            assert_eq!(args[0], "--verify");
            assert_eq!(args[1], "--strict");
            assert_eq!(args[3], path.as_os_str());
            let rule = args[2].to_str().unwrap();
            assert!(rule.starts_with("-R="));
            assert!(rule.contains("anchor apple generic and "));
            assert!(rule.contains("certificate 1[field.1.2.840.113635.100.6.2.6] exists and "));
            assert!(rule.contains("certificate leaf[field.1.2.840.113635.100.6.1.13] exists and "));
            assert!(rule.ends_with(&format!("certificate leaf[subject.OU] = \"{team}\"")));
            assert_eq!(
                rule.contains("identifier \"cli\" and "),
                tool == Tool::AntigravityCli
            );
        }
    }

    #[test]
    fn unsupported_tools_and_relative_paths_never_spawn() {
        for tool in [
            Tool::ClaudeDesktop,
            Tool::CodexDesktop,
            Tool::AntigravityDesktop,
            Tool::WorkBuddy,
        ] {
            assert_eq!(requirement(tool), Err(UNSUPPORTED));
        }
        assert!(verify(Path::new("--help"), Tool::Claude).is_err());
        assert!(codesign(Path::new("relative"), Tool::Codex).is_err());
    }

    #[test]
    fn accepts_only_success_observed_before_deadline() {
        assert_eq!(outcome(POLL, None), None);
        assert_eq!(outcome(POLL, Some(false)), Some(Err(UNVERIFIED)));
        assert_eq!(outcome(TIMEOUT - POLL, Some(true)), Some(Ok(())));
        assert_eq!(outcome(TIMEOUT, None), Some(Err(TIMED_OUT)));
        assert_eq!(outcome(TIMEOUT, Some(true)), Some(Err(TIMED_OUT)));
    }
}
