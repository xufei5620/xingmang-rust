//! Manual cross-check. The comparison baseline is the packaged catalog, never
//! a claim that these versions have been found on the developer's computer.
use std::sync::atomic::AtomicBool;
use xingmang_distribution::{
    cli_versions::{self, Installed, State},
    package,
};
use xingmang_tool_planner::Tool;

fn main() -> Result<(), &'static str> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--compare-catalog"))
        || args.next().is_some()
    {
        return Err("添加 --compare-catalog 才会查询厂商公开版本。");
    }
    let cases: Vec<_> = [Tool::Claude, Tool::Codex, Tool::Grok, Tool::AntigravityCli]
        .into_iter()
        .filter_map(|tool| package(tool).ok().map(|p| (tool, p.version)))
        .collect();
    if cases.is_empty() {
        return Err("当前平台没有适用的预览工具。");
    }
    let evidence: Vec<_> = cases
        .iter()
        .map(|(tool, v)| (*tool, Installed::Version(v)))
        .collect();
    let reports = cli_versions::check_many(&evidence, false, &AtomicBool::new(false))?;
    let mut checked = 0;
    for r in &reports {
        println!(
            "{:?} catalog={} vendor={} source={:?} {:?}",
            r.tool,
            r.installed_version.as_deref().unwrap_or("unknown"),
            r.latest_version.as_deref().unwrap_or("unknown"),
            r.source,
            r.state
        );
        if matches!(
            r.state,
            State::Current | State::Newer | State::InstalledAhead
        ) {
            checked += 1;
        }
    }
    if checked != cases.len() {
        return Err("部分工具无法完成版本比较。");
    }
    Ok(())
}
