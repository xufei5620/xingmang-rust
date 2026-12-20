use super::*;
use Evidence::*;
use std::fs;

// 默认临时目录以点开头，属于检测器应跳过的隐藏目录。
fn tempdir() -> std::io::Result<tempfile::TempDir> {
    tempfile::Builder::new().prefix("tool-planner-").tempdir()
}

fn write_stub(root: &Path, relative: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, b"not an executable").unwrap();
}

// 所有查询都注入合成环境。不读取用户的 PATH、主目录或工具安装状态。
fn fixtures(root: &Path, path: &[PathBuf], arch: &str) -> Detection {
    scan(arch, |key| match key {
        "USERPROFILE" | "APPDATA" | "LOCALAPPDATA" | "ProgramFiles" => Some(root.into()),
        "PATH" => Some(std::env::join_paths(path).unwrap()),
        _ => None,
    })
}

#[test]
fn absent_candidates_and_empty_environment_have_no_positive_results() {
    let detection = scan("x86_64", |_| None);
    for tool in TOOLS {
        assert_eq!(detection.tool(tool), NotDetected);
    }
    for runtime in RUNTIMES {
        assert_eq!(detection.runtime(runtime), NotDetected);
    }
}

#[test]
fn path_only_reports_fixed_regular_files_and_never_returns_private_paths() {
    let temp = tempdir().unwrap();
    let bin = temp.path().join("private-path-sentinel");
    for name in [
        "claude.cmd",
        "codex.exe",
        "node.exe",
        "python3.exe",
        "git.exe",
        "gemini.exe",
        "opencode.exe",
    ] {
        write_stub(&bin, name);
    }
    fs::create_dir(bin.join("grok.exe")).unwrap();
    let result = fixtures(temp.path(), &[bin], "x86_64");
    assert_eq!(result.tool(Claude), Found);
    assert_eq!(result.tool(Codex), Found);
    assert_eq!(result.tool(Grok), NotDetected);
    assert_eq!(result.tool(ClaudeDesktop), NotDetected);
    assert_eq!(result.tool(CodexDesktop), NotDetected);
    assert_eq!(result.runtime(Node), Found);
    assert_eq!(result.runtime(Npm), NotDetected);
    assert_eq!(result.runtime(Python), Found);
    assert_eq!(result.runtime(Git), Found);
    assert!(!format!("{result:?}").contains("private-path-sentinel"));
}

#[test]
fn fixed_locations_keep_cli_desktop_and_runtimes_independent() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    for relative in [
        r".local\bin\claude.exe",
        r"npm\codex.cmd",
        r".grok\bin\grok.exe",
        r"agy\bin\agy.exe",
        r"Programs\antigravity\Antigravity.exe",
        r"Programs\WorkBuddyAI\WorkBuddyAI.exe",
        r"AnthropicClaude\Claude.exe",
        r"nodejs\npm.cmd",
        r"Git\cmd\git.exe",
        r"Programs\Python\Python312\python.exe",
    ] {
        write_stub(root, relative);
    }
    let result = fixtures(root, &[], "aarch64");
    for tool in [
        Claude,
        ClaudeDesktop,
        Codex,
        Grok,
        AntigravityCli,
        AntigravityDesktop,
        WorkBuddy,
    ] {
        assert_eq!(result.tool(tool), Found, "{tool:?}");
    }
    assert_eq!(result.runtime(Npm), Found);
    assert_eq!(result.runtime(Node), NotDetected);
    assert_eq!(result.runtime(Python), Found);
    assert_eq!(result.runtime(Git), Found);
    let unsupported = fixtures(root, &[], "unknown");
    assert_eq!(unsupported.tool(AntigravityCli), Unconfirmed);
    assert_eq!(unsupported.tool(AntigravityDesktop), Unconfirmed);
}

#[test]
fn packaged_app_does_not_count_as_a_standalone_command() {
    let temp = tempdir().unwrap();
    let app = temp
        .path()
        .join(r"WindowsApps\OpenAI.Codex_1.2.3.4_x64__example\app");
    write_stub(&app, "Codex.exe");
    write_stub(&app, r"resources\codex.exe");
    let result = fixtures(temp.path(), &[app.join("resources")], "x86_64");
    assert_eq!(result.tool(CodexDesktop), Found);
    assert_eq!(result.tool(Codex), NotDetected);
}

#[test]
fn path_budget_and_sensitive_locations_are_respected() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    write_stub(root, r".ssh\node.exe");
    write_stub(root, r"outside\git.exe");
    let mut paths = vec![root.join(".ssh"); PATH_LIMIT];
    paths.push(root.join("outside"));
    let snapshot = fixtures(root, &paths, "x86_64");
    assert_eq!(snapshot.runtime(Node), NotDetected);
    assert_eq!(snapshot.runtime(Git), NotDetected);
}

#[test]
fn a_skipped_location_never_masks_a_later_file() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    write_stub(root, r"valid\codex.cmd");
    let snapshot = scan("x86_64", |key| match key {
        "APPDATA" => Some(root.join(".ssh").into()),
        "PATH" => Some(root.join("valid").into()),
        _ => None,
    });
    assert_eq!(snapshot.tool(Claude), Unconfirmed);
    assert_eq!(snapshot.tool(Codex), Found);
}

#[test]
fn links_are_not_followed_even_when_the_target_is_a_regular_local_file() {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    let temp = tempdir().unwrap();
    let root = temp.path();
    write_stub(root, r"target\git.exe");
    let link = root.join("junction-like-link");
    match symlink_dir(root.join("target"), &link) {
        Err(error) if error.raw_os_error() == Some(1314) => {
            eprintln!("未获符号链接创建权限，跳过实际链接检查。");
            return;
        }
        result => result.unwrap(),
    }
    symlink_file(root.join(r"target\git.exe"), root.join("node.exe")).unwrap();
    let directory = local::Directory::open(root).unwrap();
    assert_eq!(directory.entry("node.exe"), Unconfirmed);
    assert!(matches!(local::Directory::open(&link), Err(Unconfirmed)));
}
