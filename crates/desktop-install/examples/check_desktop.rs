//! Opt-in maintainer run on Windows and macOS only. No installs or accounts.
use std::sync::atomic::AtomicBool;
use xingmang_desktop_install::official::{Stage, verify};
use xingmang_tool_planner::Tool;

fn main() -> Result<(), &'static str> {
    let mut args = std::env::args().skip(1);
    let names = match args.next().as_deref() {
        Some("--inspect-official") => args.collect::<Vec<_>>(),
        _ => return Err("需要明确指定 --inspect-official 和桌面工具"),
    };
    let tools = names
        .iter()
        .map(|n| match n.as_str() {
            "claude" => Ok(Tool::ClaudeDesktop),
            "codex" => Ok(Tool::CodexDesktop),
            "antigravity" => Ok(Tool::AntigravityDesktop),
            _ => Err("不支持的桌面工具"),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if tools.is_empty()
        || tools
            .iter()
            .enumerate()
            .any(|(i, t)| tools[..i].contains(t))
    {
        return Err("请各选一次要验证的安装包");
    }
    let trial = tempfile::Builder::new()
        .prefix("xm-official-")
        .tempdir()
        .map_err(|_| "无法创建临时目录")?;
    #[cfg(unix)]
    let root = trial.path().canonicalize().map_err(|_| "目录不可用")?;
    #[cfg(not(unix))]
    let root = trial.path().to_owned();
    let mut passed = 0;
    for tool in &tools {
        let start = std::time::Instant::now();
        let check = verify(*tool, &root, &AtomicBool::new(false), |stage| match stage {
            Stage::Downloading(n, total) if n == 0 || n == total => {
                println!("{tool:?} {n}/{total}")
            }
            Stage::Downloading(..) => {}
            _ => println!("{tool:?} {stage:?}"),
        });
        match check {
            Ok(item) => {
                println!(
                    "{tool:?} verified {} bytes={} elapsed={}s",
                    item.version,
                    item.bytes,
                    start.elapsed().as_secs()
                );
                passed += 1;
            }
            Err(msg) => eprintln!("{tool:?} {msg}"),
        }
        if root
            .read_dir()
            .map_err(|_| "临时目录不可用")?
            .next()
            .is_some()
        {
            return Err("验证后有临时文件未清理");
        }
    }
    trial.close().map_err(|_| "测试目录清理失败")?;
    println!("desktop verified={passed} attempted={}", tools.len());
    if passed == tools.len() {
        Ok(())
    } else {
        Err("有桌面包未通过核对，未安装任何软件")
    }
}
