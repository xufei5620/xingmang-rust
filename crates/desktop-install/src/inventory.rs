//! Inventory for one explicitly selected desktop application. This is not
//! a launch or replacement capability. Never cache a failed query as absence.
use std::sync::atomic::{AtomicBool, Ordering};
use xingmang_tool_planner::Tool;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Installed {
    Registered(String),
    Verified(String),
    Bundle(crate::mac_inventory::App),
    Unsigned(String),
    Missing,
}

type Result<T> = std::result::Result<T, &'static str>;
pub const CANCELLED: &str = "已取消本机应用检测。";
const UNSUPPORTED: &str = "当前系统不支持检测该桌面应用。";

pub fn probe(tool: Tool, cancel: &AtomicBool) -> Result<Installed> {
    run(tool, cancel, platform)
}

fn run(
    tool: Tool,
    cancel: &AtomicBool,
    detect: impl FnOnce(Tool) -> Result<Installed>,
) -> Result<Installed> {
    if cancel.load(Ordering::Acquire) {
        return Err(CANCELLED);
    }
    if !matches!(
        tool,
        Tool::CodexDesktop | Tool::ClaudeDesktop | Tool::AntigravityDesktop
    ) {
        return Err(UNSUPPORTED);
    }
    let result = detect(tool);
    if cancel.load(Ordering::Acquire) {
        return Err(CANCELLED);
    }
    result
}

#[cfg(windows)]
fn platform(tool: Tool) -> Result<Installed> {
    if tool == Tool::AntigravityDesktop {
        let arch = crate::win_packages::hardware_arch()?;
        return Ok(match xingmang_distribution::probe_google_desktop(arch)? {
            Some(item) if item.signed => Installed::Verified(item.version),
            Some(item) => Installed::Unsigned(item.version),
            None => Installed::Missing,
        });
    }
    Ok(crate::win_packages::probe(tool)?.map_or(Installed::Missing, Installed::Registered))
}

#[cfg(target_os = "macos")]
fn platform(tool: Tool) -> Result<Installed> {
    Ok(crate::mac_inventory::detect(tool)?.map_or(Installed::Missing, Installed::Bundle))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn platform(_: Tool) -> Result<Installed> {
    Err(UNSUPPORTED)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancel_and_unknown_tools_never_request_inventory() {
        let stop = AtomicBool::new(true);
        let t = Tool::ClaudeDesktop;
        assert_eq!(run(t, &stop, |_| panic!()), Err(CANCELLED));
        stop.store(false, Ordering::Release);
        for other in [Tool::AntigravityCli, Tool::Codex, Tool::WorkBuddy] {
            assert_eq!(run(other, &stop, |_| panic!()), Err(UNSUPPORTED));
        }
        assert_eq!(run(t, &stop, |_| Err("unknown")), Err("unknown"));
        assert_eq!(
            run(t, &stop, |_| {
                stop.store(true, Ordering::Release);
                Ok(Installed::Missing)
            }),
            Err(CANCELLED)
        );
    }
}
