//! Explicit maintainer check. Only public version feeds, no account or package.
use std::sync::atomic::AtomicBool;
use xingmang_desktop_install::preview;
use xingmang_tool_planner::Tool;
fn main() -> Result<(), &'static str> {
    let mut failures = 0;
    for tool in [
        Tool::ClaudeDesktop,
        Tool::CodexDesktop,
        Tool::AntigravityDesktop,
    ] {
        let Some(plan) = preview::current(tool) else {
            continue;
        };
        if plan.can_query {
            match preview::query(tool, &AtomicBool::new(false)) {
                Ok(info) => println!("{tool:?} {info:?}"),
                Err(error) => {
                    eprintln!("{tool:?} {error}");
                    failures += 1
                }
            }
        } else {
            println!("{tool:?} · 官方不提供独立清单，已跳过。");
        }
    }
    if failures > 0 {
        return Err("部分版本查询失败");
    }
    Ok(())
}
