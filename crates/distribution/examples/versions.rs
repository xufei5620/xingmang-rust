//! Explicit offline exercise for maintainers. Both arguments are read-only
//! directories of already downloaded, pinned packages. No user installation.
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use xingmang_distribution::{
    Channel::{Alternate, Recommended},
    Completion, RemovalOutcome, Setup, Stage, Trial, active_channel, check_for, install_with,
    package_for, preview_removal_for, rollback_channel, rollback_with,
};
use xingmang_install_core::{Eligibility, Policy, Tool};
type Result<T> = std::result::Result<T, &'static str>;

fn exercise(root: &Path, recommended: &Path, alternate: &Path, tool: Tool) -> Result<()> {
    let original = package_for(tool, Alternate)?;
    let target = package_for(tool, Recommended)?;
    let stop = AtomicBool::new(false);
    let original_file = alternate.join(&original.archive);
    let next_file = recommended.join(&target.archive);
    let identity = Cell::new(Eligibility::Allowed);
    let policy = || Policy {
        install_enabled: true,
        launch_enabled: false,
        eligibility: identity.get(),
    };
    let before = || active_channel(root, tool, &stop) == Ok(Some(Alternate));
    let original_setup = Setup {
        archive: Some(&original_file),
        channel: Alternate,
        ..Setup::default()
    };
    if install_with(root, tool, original_setup, &stop, policy, |_| {})? != Completion::Installed
        || !before()
    {
        return Err("原版本安装未通过");
    }
    let setup = |switch| Setup {
        archive: Some(&next_file),
        channel: Recommended,
        switch_version: switch,
        ..Setup::default()
    };
    if install_with(root, tool, setup(false), &stop, policy, |_| {}).is_ok() || !before() {
        return Err("未确认就更换了现有版本");
    }
    let mut reached = false;
    let cancelled = install_with(root, tool, setup(true), &stop, policy, |stage| {
        if stage == Stage::Activating {
            reached = true;
            identity.set(Eligibility::SignedOut);
        }
    });
    if !reached || cancelled.is_ok() || !before() {
        return Err("登出时未保留原版本");
    }
    identity.set(Eligibility::Allowed);
    check_for(root, tool, Alternate, &stop)?;
    let removal = preview_removal_for(root, tool, Alternate, &stop)?;
    let result = install_with(root, tool, setup(true), &stop, policy, |_| {})?;
    if result != Completion::Repaired || active_channel(root, tool, &stop)? != Some(Recommended) {
        return Err("核定版本切换失败");
    }
    if removal.apply(&stop).is_ok() {
        return Err("过期的移除确认仍然有效");
    }
    check_for(root, tool, Recommended, &stop)?;
    if rollback_channel(root, tool, Recommended, &stop)?.is_some() {
        return Err("降级后不应提示回退");
    }
    let upgrade = || Setup {
        archive: Some(&original_file),
        channel: Alternate,
        switch_version: true,
        ..Setup::default()
    };
    if rollback_with(root, tool, upgrade(), &stop, policy, |_| {}).is_ok() {
        return Err("没有有效记录却允许回退");
    }
    install_with(root, tool, upgrade(), &stop, policy, |_| {})?;
    if !before() || rollback_channel(root, tool, Alternate, &stop)? != Some(Recommended) {
        return Err("升级后缺少原版本记录");
    }
    if rollback_with(root, tool, setup(false), &stop, policy, |_| {}).is_ok() || !before() {
        return Err("未确认就回退了版本");
    }
    let rollback = rollback_with(root, tool, setup(true), &stop, policy, |_| {})?;
    if rollback != Completion::Repaired
        || active_channel(root, tool, &stop)? != Some(Recommended)
        || rollback_channel(root, tool, Recommended, &stop)?.is_some()
    {
        return Err("回退后程序版本或记录不符");
    }
    check_for(root, tool, Recommended, &stop)?;
    let choice = preview_removal_for(root, tool, Recommended, &stop)?;
    if choice.apply(&stop)? != RemovalOutcome::Removed
        || active_channel(root, tool, &stop)?.is_some()
    {
        return Err("未正确移除当前版本");
    }
    println!(
        "{tool:?} {} -> {} verified: confirmation / sign-out / activation / stale removal / upgrade / rollback / removal",
        original.version, target.version
    );
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(recommended), Some(alternate), None) = (args.next(), args.next(), args.next()) else {
        return Err("请提供推荐版本和备选版本的两个本地目录");
    };
    if !recommended.is_absolute() || !alternate.is_absolute() {
        return Err("请选择绝对目录");
    }
    let trial = Trial::new(&std::env::temp_dir()).map_err(|_| "无法创建测试目录")?;
    let root = trial.path();
    xingmang_storage::tools::ensure_private(&root)?;
    let result = [Tool::Claude, Tool::Codex, Tool::Grok]
        .into_iter()
        .try_for_each(|t| exercise(&root, &recommended, &alternate, t));
    trial.close().map_err(|_| "无法清理测试目录")?;
    result
}
