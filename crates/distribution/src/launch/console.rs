//! 调用方已核验安装内容、签名、工作目录和环境。这里只负责启动交互式原生 CLI。

use crate::{Result, launch_args::session_uuid};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::{from_mut, null, null_mut};
use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
};
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_CONSOLE, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, GetCurrentProcess,
    GetExitCodeProcess, OpenProcessToken, PROCESS_INFORMATION, STARTUPINFOW, WaitForSingleObject,
};

const BAD_PATH: &str = "无法使用此启动路径。";
const BAD_ENV: &str = "无法准备命令行环境。";

pub(super) fn ordinary_user() -> bool {
    let mut raw = null_mut();
    // SAFETY: 当前进程伪句柄无需关闭。成功后才接管唯一的查询令牌句柄。
    let token = unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) == 0 {
            return false;
        }
        OwnedHandle::from_raw_handle(raw)
    };
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 1 };
    let size = size_of::<TOKEN_ELEVATION>() as u32;
    let mut written = 0;
    // SAFETY: token 在调用期间有效，输出缓冲区的类型与长度对应 TokenElevation。
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            from_mut(&mut elevation).cast(),
            size,
            &mut written,
        )
    };
    ok != 0 && written == size && elevation.TokenIsElevated == 0
}

pub(super) fn windows_root() -> Result<PathBuf> {
    let mut buf = vec![0_u16; 32768];
    // SAFETY: 长度以 UTF-16 单元计。缓冲区只在调用期间借出，拒绝截断结果。
    let n = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err("无法确认 Windows 系统目录。");
    }
    let root = PathBuf::from(OsString::from_wide(&buf[..n]));
    check_path(&root)?;
    Ok(root)
}

fn check_path(path: &Path) -> Result<()> {
    if !path.is_absolute()
        || !path.components().all(|part| match part {
            Component::Prefix(p) => matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
            Component::RootDir => true,
            Component::Normal(s) => !s.to_string_lossy().contains(['\0', '"', ':']),
            _ => false,
        })
    {
        return Err(BAD_PATH);
    }
    Ok(())
}

fn wide_path(path: &Path) -> Result<Vec<u16>> {
    check_path(path)?;
    Ok(path.as_os_str().encode_wide().chain([0]).collect())
}

fn allowed(name: &str, args: &[String]) -> bool {
    match name {
        "claude.exe" | "grok.exe" => match args {
            [] => true,
            [flag] => flag == "--continue",
            [flag, id] => flag == "--resume" && session_uuid(id),
            _ => false,
        },
        "codex.exe" => {
            let args = match args {
                [first, rest @ ..] if first == "--no-daemon" => rest,
                other => other,
            };
            match args {
                [] => true,
                [resume, target] => {
                    resume == "resume" && (target == "--last" || session_uuid(target))
                }
                _ => false,
            }
        }
        "agy.exe" => args.is_empty(),
        _ => false,
    }
}

fn invocation(exe: &Path, args: &[String]) -> Result<(Vec<u16>, Vec<u16>)> {
    let application = wide_path(exe)?;
    let name = exe.file_name().and_then(|s| s.to_str()).ok_or(BAD_PATH)?;
    if !exe
        .as_os_str()
        .as_encoded_bytes()
        .ends_with(name.as_bytes())
        || !allowed(name, args)
    {
        return Err("工具入口或启动参数无效。");
    }
    // argv[0] 可能含空格，已排除双引号和末尾斜杠。余下参数仅含固定 ASCII 词或 UUID。
    let mut line = vec![b'"' as u16];
    line.extend_from_slice(&application[..application.len() - 1]);
    line.push(b'"' as u16);
    for arg in args {
        line.push(b' ' as u16);
        line.extend(arg.encode_utf16());
    }
    line.push(0);
    if line.len() > 32767 {
        return Err("命令行路径过长。");
    }
    Ok((application, line))
}

fn environment_block(environment: &BTreeMap<String, OsString>) -> Result<Vec<u16>> {
    // 主机只生成 ASCII 变量名。Windows 按不区分大小写的顺序读取，拒绝同名覆盖。
    let mut sorted = BTreeMap::new();
    for (key, value) in environment {
        if key.is_empty()
            || !key.is_ascii()
            || key.contains(['\0', '='])
            || sorted
                .insert(key.to_ascii_uppercase(), (key, value))
                .is_some()
        {
            return Err(BAD_ENV);
        }
    }
    let mut block = Vec::new();
    for (key, value) in sorted.into_values() {
        block.extend(key.encode_utf16());
        block.push(b'=' as u16);
        for unit in value.encode_wide() {
            if unit == 0 {
                return Err(BAD_ENV);
            }
            block.push(unit);
        }
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

pub(super) struct Console(OwnedHandle);

pub(super) fn start(
    exe: &Path,
    work: &Path,
    args: &[String],
    environment: &BTreeMap<String, OsString>,
) -> Result<Console> {
    if !ordinary_user() {
        return Err("请使用普通权限重新打开星芒后再启动工具。");
    }
    let (application, mut line) = invocation(exe, args)?;
    let directory = wide_path(work)?;
    let block = environment_block(environment)?;
    // GUI 宿主可能没有标准句柄。保留 dwFlags = 0，由新控制台提供输入输出。
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut child = PROCESS_INFORMATION::default();
    // SAFETY: 路径和可写命令行以 NUL 结尾，环境以双 NUL 结尾。所有缓冲区和
    // 结构体均存活至调用返回。仅成功后接管 Win32 新建的两个独立句柄，各关闭一次。
    unsafe {
        if CreateProcessW(
            application.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_NEW_CONSOLE | CREATE_UNICODE_ENVIRONMENT,
            block.as_ptr().cast(),
            directory.as_ptr(),
            &startup,
            &mut child,
        ) == 0
        {
            return Err("无法打开命令行窗口。");
        }
        drop(OwnedHandle::from_raw_handle(child.hThread));
        Ok(Console(OwnedHandle::from_raw_handle(child.hProcess)))
    }
}

impl Console {
    /// 查询不阻塞。提前丢弃 Console 只关闭本进程持有的句柄。
    pub(super) fn poll(&self) -> Result<Option<bool>> {
        let process = self.0.as_raw_handle();
        let mut code = 0;
        // SAFETY: self 独占进程句柄直到两个同步调用结束。code 是可写的 DWORD。
        unsafe {
            let state = WaitForSingleObject(process, 0);
            if state == WAIT_TIMEOUT {
                return Ok(None);
            }
            if state != WAIT_OBJECT_0 || GetExitCodeProcess(process, &mut code) == 0 {
                return Err("无法确认命令行工具退出状态。");
            }
        }
        Ok(Some(code == 0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch_args::{Start, arguments};
    use xingmang_tool_planner::Tool;

    const ID: &str = "0199A3C2-7b1e-7d40-9F5a-2c3d4e5f6a7b";

    #[test]
    fn accepts_the_host_argument_matrix_and_quotes_only_the_executable() {
        fn send<T: Send>() {}
        send::<Console>();
        for (tool, name) in [
            (Tool::Claude, "claude.exe"),
            (Tool::Codex, "codex.exe"),
            (Tool::Grok, "grok.exe"),
            (Tool::AntigravityCli, "agy.exe"),
        ] {
            let path = Path::new(r"C:\星芒 & 工具\开发版").join(name);
            for version in ["0.155.0", "0.156.0"] {
                for mode in [Start::New, Start::Last, Start::Resume(ID.to_owned())] {
                    if tool == Tool::AntigravityCli && mode != Start::New {
                        continue;
                    }
                    let args = arguments(tool, version, &mode).unwrap();
                    let (app, line) = invocation(&path, &args).unwrap();
                    let mut expected = format!("\"{}\"", path.display());
                    for arg in args {
                        expected.push(' ');
                        expected.push_str(&arg);
                    }
                    expected.push('\0');
                    assert_eq!(String::from_utf16(&line).unwrap(), expected);
                    assert_eq!(
                        String::from_utf16(&app).unwrap(),
                        format!("{}\0", path.display())
                    );
                }
            }
        }
    }

    #[test]
    fn rejects_other_entry_points_and_ambiguous_paths() {
        for path in [
            "codex.exe",
            r"C:codex.exe",
            r"C:\a\..\codex.exe",
            r"C:\tools\cmd.exe",
            r"C:\tools\codex.cmd",
            r"C:\tools\codex.exe\",
            r"C:\tools\data:stream\codex.exe",
            r"\\server\share\codex.exe",
            "C:\\tools\0\\codex.exe",
            "C:\\tools\"\\codex.exe",
        ] {
            assert!(invocation(Path::new(path), &[]).is_err());
        }
        assert!(wide_path(Path::new("relative")).is_err());
        assert!(wide_path(Path::new(r"\\?\C:\项目 & 示例")).is_ok());
        let long = format!("C:\\{}\\codex.exe", "a".repeat(32767));
        assert!(invocation(Path::new(&long), &[]).is_err());
    }

    #[test]
    fn rejects_cross_tool_options_malformed_ids_and_extra_arguments() {
        for (exe, args) in [
            ("claude.exe", vec!["--resume", "--last"]),
            ("claude.exe", vec!["--no-daemon"]),
            ("grok.exe", vec!["resume", ID]),
            ("codex.exe", vec!["--continue"]),
            ("codex.exe", vec!["--no-daemon", "--no-daemon"]),
            ("codex.exe", vec!["--no-daemon", "resume", "bad"]),
            ("codex.exe", vec!["resume", "--last\0"]),
            ("codex.exe", vec!["resume", ID, "--extra"]),
            ("agy.exe", vec!["--resume", ID]),
        ] {
            let args = args.into_iter().map(str::to_owned).collect::<Vec<_>>();
            assert!(!allowed(exe, &args));
        }
    }

    #[test]
    fn unicode_block_is_explicit_sorted_and_double_terminated() {
        let vars = BTreeMap::from([
            ("TEMP".into(), OsString::from(r"D:\临时")),
            ("Path".into(), OsString::from("目录=一")),
            ("appdata".into(), OsString::new()),
        ]);
        let block = environment_block(&vars).unwrap();
        assert_eq!(
            String::from_utf16(&block).unwrap(),
            "appdata=\0Path=目录=一\0TEMP=D:\\临时\0\0"
        );
        assert_eq!(environment_block(&BTreeMap::new()).unwrap(), [0, 0]);
    }

    #[test]
    fn environment_entries_cannot_smuggle_extra_keys() {
        for (key, value) in [("", "x"), ("A=B", "x"), ("A\0B", "x"), ("A", "x\0B=y")] {
            let vars = BTreeMap::from([(key.into(), OsString::from(value))]);
            assert!(environment_block(&vars).is_err());
        }
        let vars = BTreeMap::from([
            ("Path".into(), OsString::from("first")),
            ("PATH".into(), OsString::from("second")),
        ]);
        assert!(environment_block(&vars).is_err());
    }
}
