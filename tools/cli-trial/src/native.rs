//! Explicit native host drill. One download per tool. The two synthetic
//! accounts never share a configuration root, home directory or loopback port.
use super::{Case, Realm, Result, SETUP, TOOLS, Tool, Trial, conversation, tools};
use std::{path::Path, sync::atomic::AtomicBool};
use xingmang_distribution::{self as dist, Channel, Completion, RemovalOutcome, Stage};
use xingmang_install_core::{Eligibility, Policy};

fn verify(input: Option<&Path>, tool: Tool, temp: &Trial) -> Result<()> {
    let root = temp.path();
    tools::ensure_private(&root)?;
    let cancel = AtomicBool::new(false);
    let pkg = dist::package(tool)?;
    let archive = input.map(|p| p.join(&pkg.archive));
    let policy = || Policy {
        install_enabled: true,
        launch_enabled: false,
        eligibility: Eligibility::Unknown,
    };
    let mut last = None;
    println!("{tool:?} {} ({} B)", pkg.version, pkg.bytes);
    let status = dist::install(&root, tool, archive.as_deref(), &cancel, policy, |s| {
        if let Stage::Downloading(origin, _) = s {
            if last != Some(origin) {
                println!("  {origin:?}");
                last = Some(origin);
            }
        } else if !matches!(s, Stage::Copying(_)) {
            println!("  {s:?}");
        }
    })?;
    if status != Completion::Installed
        || dist::active_channel(&root, tool, &cancel)? != Some(Channel::Recommended)
        || dist::check(&root, tool, &cancel)? != Completion::Checked
    {
        return Err("安装后复检失败");
    }
    // An absent input must not matter if the active installation is valid.
    let missing = root.join("unused-archive");
    if dist::install(&root, tool, Some(&missing), &cancel, policy, |_| {})?
        != Completion::AlreadyInstalled
    {
        return Err("重复安装没有复用");
    }
    println!("  installed / checked / reused");
    let mut passed = true;
    for (realm, dir) in [(Realm::Xingmang, "xm"), (Realm::Legacy, "legacy")] {
        let folder = root.join(dir);
        tools::ensure_private(&folder)?;
        let result = conversation(temp, &folder, Case::new(tool, realm)?, &pkg.version);
        println!("  {realm:?} {result:?}");
        passed &= result.is_ok();
    }
    let removal = dist::preview_removal(&root, tool, &cancel)?;
    if removal.apply(&cancel)? != RemovalOutcome::Removed
        || dist::active_channel(&root, tool, &cancel)?.is_some()
    {
        return Err("移除后仍有程序残留");
    }
    for dir in ["xm", "legacy"] {
        tools::check_directory(&root.join(dir).join("home"))?;
    }
    println!("  removed / both profiles kept");
    if !passed {
        return Err("本机回环对话未全部通过");
    }
    Ok(())
}

/// Runs only when an operator explicitly requests the native drill.
/// None selects the same pinned online download as the desktop, official first.
pub fn exercise_native(input: Option<&Path>) -> Result<()> {
    if let Some(p) = input {
        tools::check_directory(p)?;
    }
    let mut passed = 0;
    let mut attempted = 0;
    println!(
        "{} {} · temporary profiles · simulated servers",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    for (tool, _) in TOOLS {
        if cfg!(target_os = "linux") && tool == Tool::AntigravityCli {
            continue;
        }
        attempted += 1;
        let temp = Trial::new(&std::env::temp_dir()).map_err(|_| SETUP)?;
        let result = verify(input, tool, &temp);
        temp.close().map_err(|_| "清理临时目录失败")?;
        match result {
            Ok(()) => passed += 1,
            Err(why) => println!("{tool:?} · {why}"),
        }
    }
    println!("native passed={passed} attempted={attempted}");
    if passed != attempted || attempted == 0 {
        return Err("部分原生工具未通过验收");
    }
    Ok(())
}
