//! Windows x64 私有 Node 运行时。宿主在每次调用前校验整棵运行时和签名，
//! 并独占本次事务目录。进程只能从 npm_flow 取得命令。

use crate::npm_flow::{
    NpmCommand, NpmFailure, NpmResult, NpmScope, NpmStep, OUTPUT_LIMIT, PROGRESS_INTERVAL,
    STALL_TIMEOUT,
};
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use xingmang_storage::tools;

use NpmFailure::{Cancelled, Machine, Recovery, Source, Staged, Unsupported};

const POLL: Duration = Duration::from_millis(40);
const STOP_TIMEOUT: Duration = Duration::from_secs(3);

pub(super) fn run(
    runtime: &Path,
    cwd: &Path,
    command: &NpmCommand<'_>,
    cancel: &AtomicBool,
) -> NpmResult<()> {
    if cancel.load(Ordering::Acquire) {
        return Err(Cancelled);
    }
    if !cfg!(all(windows, target_arch = "x86_64")) || (command.os, command.cpu) != ("win32", "x64")
    {
        return Err(Unsupported);
    }
    let root = cwd.parent().ok_or(Machine)?;
    let mut process = isolated_command(runtime, cwd, command.scope, command.step())?;
    // 匿名文件避免管道写满，也不必等持有写端的后代退出。两次轮询之间
    // 磁盘用量可能短时超过限额，进程退出后还需复查最后一批输出。
    let stdout = tempfile::tempfile_in(root).map_err(|_| Machine)?;
    let mut stderr = tempfile::tempfile_in(root).map_err(|_| Machine)?;
    process
        .args(command.argv())
        .stdout(stdout.try_clone().map_err(|_| Machine)?)
        .stderr(stderr.try_clone().map_err(|_| Machine)?);
    let progress = Progress::new(measure(root, cancel));
    if cancel.load(Ordering::Acquire) {
        return Err(Cancelled);
    }
    let start = Instant::now();
    let mut child = process.spawn().map_err(|_| Machine)?;
    drop(process);
    let outcome = supervise(
        &mut child,
        command,
        cancel,
        start,
        (&stdout, &stderr),
        root,
        progress,
    );
    match outcome {
        Ok(true) => Ok(()),
        Ok(false) => Err(exit_failure(command.step(), &mut stderr)),
        Err(reason) => {
            stop(&mut child)?;
            Err(reason)
        }
    }
}

fn absent(path: &Path) -> NpmResult<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(true),
        Err(_) => Err(Machine),
    }
}

fn check_file(path: &Path, empty: bool) -> NpmResult<()> {
    let file = tools::open_source(path).map_err(|_| Machine)?;
    if (file.metadata().map_err(|_| Machine)?.len() == 0) != empty {
        return Err(Machine);
    }
    tools::same_file(path, &file).map_err(|_| Machine)
}

fn isolated_command(
    runtime: &Path,
    cwd: &Path,
    scope: NpmScope,
    step: NpmStep,
) -> NpmResult<Command> {
    let root = cwd.parent().ok_or(Machine)?;
    if !runtime.is_absolute()
        || !cwd.is_absolute()
        || cwd != root.join("resolution")
        || root.file_name() != Some(scope.directory().as_ref())
    {
        return Err(Machine);
    }
    tools::check_directory(runtime).map_err(|_| Machine)?;
    tools::check_directory(cwd).map_err(|_| Machine)?;
    let node = runtime.join("node.exe");
    let cli = runtime
        .join("node_modules")
        .join("npm")
        .join("bin")
        .join("npm-cli.js");
    check_file(&node, false)?;
    check_file(&cli, false)?;
    for name in ["npmrc", "global-npmrc"] {
        check_file(&root.join(name), true)?;
    }
    // npm 仍会读取项目配置和优先级更高的 shrinkwrap；不得让它们覆盖事务输入。
    for path in [
        root.join(".npmrc"),
        cwd.join(".npmrc"),
        cwd.join("npm-shrinkwrap.json"),
    ] {
        if !absent(&path)? {
            return Err(Machine);
        }
    }
    check_file(&cwd.join("package.json"), false)?;
    let lock = cwd.join("package-lock.json");
    if step == NpmStep::Resolve {
        if !absent(&lock)? {
            return Err(Machine);
        }
    } else {
        check_file(&lock, false)?;
    }
    for path in [
        root.join("cache"),
        root.join("staged-prefix"),
        cwd.join("node_modules"),
    ] {
        if !absent(&path)? {
            tools::check_directory(&path).map_err(|_| Machine)?;
        }
    }
    let mut process = Command::new(node);
    process
        .arg("--no-global-search-paths")
        .arg(cli)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .env_clear()
        .env(
            "PATH",
            std::env::join_paths([runtime]).map_err(|_| Machine)?,
        )
        .envs([
            ("CI", "1"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
            ("NO_UPDATE_NOTIFIER", "1"),
            ("npm_config_update_notifier", "false"),
            ("npm_config_logs_max", "0"),
            ("npm_config_color", "false"),
            ("npm_config_progress", "false"),
            ("npm_config_workspaces", "false"),
            ("npm_config_fetch_timeout", "120000"),
            ("npm_config_fetch_retries", "1"),
            ("npm_config_fetch_retry_mintimeout", "1000"),
            ("npm_config_fetch_retry_maxtimeout", "5000"),
        ]);
    for name in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        process.env(name, root);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let windows = std::env::var_os("SystemRoot").ok_or(Machine)?;
        tools::check_directory(Path::new(&windows)).map_err(|_| Machine)?;
        process
            .creation_flags(CREATE_NO_WINDOW)
            .env("SystemRoot", &windows)
            .env("WINDIR", &windows);
    }
    Ok(process)
}

// npm 可能一直静默。与原版一样看缓存临时文件和解包目录，重试时收缩也算进展。
// 移动中的文件读不到、目录过大或检查超预算时，不猜测卡死，总时限仍然生效。
fn measure(root: &Path, cancel: &AtomicBool) -> Option<u64> {
    let start = Instant::now();
    let mut bytes = 0_u64;
    let mut left = 16_384_usize;
    let mut dirs = Vec::new();
    for name in ["cache", "resolution", "staged-prefix"] {
        let path = root.join(name);
        if !absent(&path).ok()? {
            dirs.push(path);
        }
    }
    while let Some(dir) = dirs.pop() {
        if cancel.load(Ordering::Acquire) || start.elapsed() > Duration::from_secs(2) {
            return None;
        }
        tools::check_directory(&dir).ok()?;
        for item in fs::read_dir(dir).ok()? {
            left = left.checked_sub(1)?;
            if cancel.load(Ordering::Acquire) || start.elapsed() > Duration::from_secs(2) {
                return None;
            }
            let entry = item.ok()?;
            let meta = entry.metadata().ok()?;
            if meta.is_dir() {
                dirs.push(entry.path());
            } else if meta.is_file() {
                bytes = bytes.saturating_add(meta.len());
            }
        }
    }
    Some(bytes)
}

struct Progress {
    bytes: Option<u64>,
    sampled: Duration,
    changed: Duration,
}

impl Progress {
    fn new(bytes: Option<u64>) -> Self {
        Self {
            bytes,
            sampled: Duration::ZERO,
            changed: Duration::ZERO,
        }
    }

    fn stalled(&mut self, elapsed: Duration, bytes: Option<u64>) -> bool {
        self.sampled = elapsed;
        if bytes.is_none() || bytes != self.bytes {
            self.changed = elapsed;
            self.bytes = bytes;
        }
        elapsed.saturating_sub(self.changed) >= STALL_TIMEOUT
    }
}

fn check_limits(
    cancelled: bool,
    expired: bool,
    step: NpmStep,
    out: u64,
    err: u64,
) -> NpmResult<()> {
    if cancelled {
        return Err(Cancelled);
    }
    if out.saturating_add(err) > OUTPUT_LIMIT as u64 {
        return Err(Machine);
    }
    if expired {
        return Err(if step == NpmStep::Offline {
            Staged
        } else {
            Source
        });
    }
    Ok(())
}

fn supervise(
    child: &mut Child,
    command: &NpmCommand<'_>,
    cancel: &AtomicBool,
    start: Instant,
    output: (&File, &File),
    root: &Path,
    mut progress: Progress,
) -> NpmResult<bool> {
    loop {
        let status = child.try_wait().map_err(|_| Machine)?;
        let out = output.0.metadata().map_err(|_| Machine)?.len();
        let err = output.1.metadata().map_err(|_| Machine)?.len();
        let elapsed = start.elapsed();
        check_limits(
            cancel.load(Ordering::Acquire),
            elapsed >= command.timeout(),
            command.step(),
            out,
            err,
        )?;
        if let Some(status) = status {
            return Ok(status.success());
        }
        if elapsed.saturating_sub(progress.sampled) >= PROGRESS_INTERVAL {
            let bytes = measure(root, cancel);
            let stalled = progress.stalled(start.elapsed(), bytes);
            check_limits(
                cancel.load(Ordering::Acquire),
                stalled,
                command.step(),
                out,
                err,
            )?;
        }
        thread::sleep(POLL.min(command.timeout().saturating_sub(start.elapsed())));
    }
}

fn stop(child: &mut Child) -> NpmResult<()> {
    // kill 和自行退出可能同时发生。未确认退出时保留事务，禁止清理或换源重跑。
    let _ = child.kill();
    let start = Instant::now();
    loop {
        if child.try_wait().map_err(|_| Recovery)?.is_some() {
            return Ok(());
        }
        if start.elapsed() >= STOP_TIMEOUT {
            return Err(Recovery);
        }
        thread::sleep(POLL);
    }
}

fn exit_failure(step: NpmStep, stderr: &mut File) -> NpmFailure {
    const TAIL: u64 = 16 * 1024;
    let Ok(meta) = stderr.metadata() else {
        return Machine;
    };
    let mut tail = Vec::new();
    if stderr
        .seek(SeekFrom::Start(meta.len().saturating_sub(TAIL)))
        .is_err()
        || stderr.take(TAIL).read_to_end(&mut tail).is_err()
    {
        return Machine;
    }
    classify(step, &String::from_utf8_lossy(&tail))
}

// 只接受 npm 的固定错误码行。私有临时输出不进日志，不向上返回路径或原文。
fn classify(step: NpmStep, text: &str) -> NpmFailure {
    let mut source = false;
    for line in text.lines() {
        let Some(code) = line
            .strip_prefix("npm error code ")
            .or_else(|| line.strip_prefix("npm ERR! code "))
        else {
            continue;
        };
        match code.trim() {
            "ETIMEDOUT" | "ESOCKETTIMEDOUT" | "ECONNRESET" | "ECONNREFUSED" | "ENOTFOUND"
            | "EAI_AGAIN" | "EINTEGRITY" | "ETARGET" | "E401" | "E403" | "E404" | "E429"
            | "E500" | "E502" | "E503" | "E504" => source = true,
            _ => return Machine,
        }
    }
    if source && step != NpmStep::Offline {
        Source
    } else {
        Machine
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::npm_flow::NpmRegistry;
    use std::path::PathBuf;

    // 用占位文本检查命令和文件约束。测试不启动进程，也不需要真实 Node。
    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let runtime = dir.path().join("private node");
        let bin = runtime.join("node_modules").join("npm").join("bin");
        fs::create_dir_all(&bin).unwrap();
        fs::write(runtime.join("node.exe"), b"placeholder").unwrap();
        fs::write(bin.join("npm-cli.js"), b"placeholder").unwrap();
        let root = dir.path().join("reference");
        let cwd = root.join("resolution");
        fs::create_dir_all(&cwd).unwrap();
        fs::write(cwd.join("package.json"), b"{}").unwrap();
        for name in ["npmrc", "global-npmrc"] {
            fs::write(root.join(name), b"").unwrap();
        }
        (dir, runtime, cwd)
    }

    #[test]
    fn builds_a_direct_node_command_with_private_directories_and_no_proxy_settings() {
        let (_dir, runtime, cwd) = fixture();
        let process =
            isolated_command(&runtime, &cwd, NpmScope::Reference, NpmStep::Resolve).unwrap();
        assert_eq!(process.get_program(), runtime.join("node.exe").as_os_str());
        assert_eq!(process.get_current_dir(), Some(cwd.as_path()));
        let mut args = process.get_args();
        assert_eq!(args.next().unwrap(), "--no-global-search-paths");
        let script = runtime
            .join("node_modules")
            .join("npm")
            .join("bin")
            .join("npm-cli.js");
        assert_eq!(args.next(), Some(script.as_os_str()));
        let env = |name: &str| {
            process
                .get_envs()
                .find(|(key, _)| key.to_string_lossy().eq_ignore_ascii_case(name))
                .and_then(|(_, value)| value)
        };
        for key in [
            "HOME",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "TMP",
            "TEMP",
        ] {
            assert_eq!(env(key), Some(cwd.parent().unwrap().as_os_str()));
        }
        let path: Vec<_> = std::env::split_paths(env("PATH").unwrap()).collect();
        assert_eq!(path, [runtime]);
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "NO_PROXY",
            "NPM_CONFIG_PROXY",
            "NODE_OPTIONS",
            "NODE_PATH",
            "NPM_TOKEN",
        ] {
            assert!(env(key).is_none());
        }
        assert_eq!(env("npm_config_fetch_retries").unwrap(), "1");
        assert_eq!(env("npm_config_fetch_timeout").unwrap(), "120000");
        assert_eq!(env("npm_config_logs_max").unwrap(), "0");
    }

    #[test]
    fn refuses_cross_scope_paths_ambient_config_and_hard_linked_runtime_files() {
        let (_dir, runtime, cwd) = fixture();
        let build = || isolated_command(&runtime, &cwd, NpmScope::Reference, NpmStep::Resolve);
        let other = NpmScope::Candidate(NpmRegistry::Mirror);
        assert!(isolated_command(&runtime, &cwd, other, NpmStep::Resolve).is_err());
        assert!(
            isolated_command(Path::new("."), &cwd, NpmScope::Reference, NpmStep::Resolve).is_err()
        );
        fs::write(cwd.join(".npmrc"), b"").unwrap();
        assert!(build().is_err());
        fs::remove_file(cwd.join(".npmrc")).unwrap();
        let config = cwd.parent().unwrap().join("global-npmrc");
        fs::write(&config, b"ignore-scripts=false").unwrap();
        assert!(build().is_err());
        fs::write(config, b"").unwrap();
        assert!(build().is_ok());
        fs::hard_link(runtime.join("node.exe"), runtime.join("alias")).unwrap();
        assert!(build().is_err());
    }

    #[test]
    fn only_consumes_a_lock_after_resolution_and_never_accepts_a_shrinkwrap() {
        let (_dir, runtime, cwd) = fixture();
        let build = |step| isolated_command(&runtime, &cwd, NpmScope::Reference, step);
        assert!(build(NpmStep::Download).is_err());
        fs::write(cwd.join("package-lock.json"), b"{}").unwrap();
        assert!(build(NpmStep::Resolve).is_err());
        assert!(build(NpmStep::Download).is_ok());
        fs::write(cwd.join("npm-shrinkwrap.json"), b"{}").unwrap();
        assert!(build(NpmStep::Download).is_err());
    }

    #[test]
    fn tracks_silent_cache_activity_and_ignores_unrelated_files() {
        let (_dir, _runtime, cwd) = fixture();
        let root = cwd.parent().unwrap();
        let cancel = AtomicBool::new(false);
        let initial = measure(root, &cancel).unwrap();
        fs::write(root.join("output"), b"noise").unwrap();
        assert_eq!(measure(root, &cancel), Some(initial));
        let tmp = root.join("cache").join("_cacache").join("tmp");
        fs::create_dir_all(&tmp).unwrap();
        fs::write(tmp.join("partial"), b"data").unwrap();
        assert_eq!(measure(root, &cancel), Some(initial + 4));
        cancel.store(true, Ordering::Release);
        assert_eq!(measure(root, &cancel), None);
    }

    #[test]
    fn resets_stall_timer_on_growth_shrinkage_or_an_unavailable_sample() {
        let mut watch = Progress::new(Some(0));
        assert!(!watch.stalled(STALL_TIMEOUT, Some(100)));
        assert!(!watch.stalled(STALL_TIMEOUT * 2, Some(40)));
        assert!(!watch.stalled(STALL_TIMEOUT * 3, None));
        assert!(!watch.stalled(STALL_TIMEOUT * 4, Some(40)));
        assert!(!watch.stalled(STALL_TIMEOUT * 5 - POLL, Some(40)));
        assert!(watch.stalled(STALL_TIMEOUT * 5, Some(40)));
    }

    #[test]
    fn bounded_output_is_shared_and_cancellation_wins_over_timeouts() {
        let max = OUTPUT_LIMIT as u64;
        let step = NpmStep::Download;
        assert_eq!(check_limits(false, false, step, 1, max - 1), Ok(()));
        assert_eq!(check_limits(false, false, step, 1, max), Err(Machine));
        assert_eq!(check_limits(false, false, step, u64::MAX, 1), Err(Machine));
        assert_eq!(check_limits(true, true, step, 0, 0), Err(Cancelled));
        assert_eq!(check_limits(false, true, step, 0, 0), Err(Source));
        assert_eq!(
            check_limits(false, true, NpmStep::Offline, 0, 0),
            Err(Staged)
        );
    }

    #[test]
    fn only_recognized_online_source_errors_allow_failover() {
        let step = NpmStep::Download;
        assert_eq!(classify(step, "npm ERR! code E503\r\n"), Source);
        assert_eq!(classify(step, "npm error code EINTEGRITY"), Source);
        assert_eq!(
            classify(step, "npm error code E503\nnpm error code EPERM"),
            Machine
        );
        assert_eq!(classify(step, "untrusted path with E503"), Machine);
        assert_eq!(classify(step, "npm error code E503 extra"), Machine);
        assert_eq!(classify(NpmStep::Offline, "npm error code E503"), Machine);
        assert_eq!(classify(step, ""), Machine);
    }
}
