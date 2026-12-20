//! The preview can check a vendor's version independently of installation.
//! No transfer starts on page load. An available route still needs its
//! account, operating system and package checks at the time of installation.
use std::sync::atomic::{AtomicBool, Ordering};
use xingmang_distribution::{
    desktop_release,
    desktop_sources::{Failure, Source, Target, Winget},
};
use xingmang_tool_planner::Tool;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Route {
    Bucket,
    Store,
    Winget,
    Official,
}

pub struct Overview {
    pub routes: Vec<Route>,
    pub can_query: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Info {
    pub version: String,
    pub bytes: Option<u64>,
    pub minimum: Option<String>,
}

const NOT_SUPPORTED: &str = "当前系统不支持查询此工具的官方版本。";
const NO_FEED: &str = "厂商未提供可单独查询的版本清单。";
const CANCELLED: &str = "已取消查询。";

/// Show potential routes in the same order used by the installer. Eligibility
/// is checked later and the stale-index retry is not an extra download source.
pub fn overview(tool: Tool, os: &str, arch: &str) -> Option<Overview> {
    let target = Target::new(tool, os, arch)?;
    let mut plan = target.plan(true, true);
    let mut routes = Vec::with_capacity(3);
    while let Some(route) = plan.current() {
        routes.push(match route {
            Source::Bucket => Route::Bucket,
            Source::Winget(Winget::MicrosoftStore) => Route::Store,
            Source::Winget(Winget::UserRepository) => Route::Winget,
            Source::Official => Route::Official,
            Source::StaleBucket => break,
        });
        plan.failed(Failure::Unavailable);
    }
    Some(Overview {
        can_query: !(tool == Tool::ClaudeDesktop && matches!(os, "windows" | "win32")),
        routes,
    })
}

pub fn current(tool: Tool) -> Option<Overview> {
    overview(tool, std::env::consts::OS, std::env::consts::ARCH)
}

pub(crate) struct Context {
    pub target: Target,
    pub version: Option<String>,
    pub request_id: Option<String>,
}

pub(crate) fn context(tool: Tool) -> Result<Context, &'static str> {
    current(tool).ok_or(NOT_SUPPORTED)?;
    #[cfg(target_os = "macos")]
    let (arch, version, request_id) = {
        let (arch, version) =
            crate::mac_bundle::machine().map_err(|_| "无法核实 Mac 的处理器或系统版本。")?;
        let id = (tool == Tool::ClaudeDesktop).then(|| uuid::Uuid::new_v4().to_string());
        (arch, Some(version), id)
    };
    #[cfg(windows)]
    let (arch, version, request_id) = (
        crate::win_packages::hardware_arch()?,
        None::<String>,
        None::<String>,
    );
    #[cfg(not(any(windows, target_os = "macos")))]
    let (arch, version, request_id) = (std::env::consts::ARCH, None::<String>, None::<String>);
    let target = Target::new(tool, std::env::consts::OS, arch).ok_or(NOT_SUPPORTED)?;
    Ok(Context {
        target,
        version,
        request_id,
    })
}

/// Called only on the background worker after an explicit user action.
/// Claude's Mac feed takes a per-request nonce, never a persistent device id.
pub fn query(tool: Tool, cancel: &AtomicBool) -> Result<Info, &'static str> {
    if cancel.load(Ordering::Acquire) {
        return Err(CANCELLED);
    }
    let meta = current(tool).ok_or(NOT_SUPPORTED)?;
    if !meta.can_query {
        return Err(NO_FEED);
    }
    let Context {
        target,
        version,
        request_id,
        ..
    } = context(tool)?;
    let result = desktop_release(target, version.as_deref(), request_id.as_deref(), cancel);
    if cancel.load(Ordering::Acquire) {
        return Err(CANCELLED);
    }
    let release = result.map_err(|_| "暂时无法核实官方版本。可稍后重试，现有配置未更改。")?;
    Ok(Info {
        version: release.version,
        bytes: release.bytes,
        minimum: release.minimum_system_version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Route::*;
    use Tool::*;

    #[test]
    fn routes_are_the_actual_install_order_not_retries() {
        for arch in ["aarch64", "x86_64"] {
            let win = |t| overview(t, "windows", arch).unwrap();
            assert_eq!(win(CodexDesktop).routes, [Bucket, Store, Official]);
            assert_eq!(win(ClaudeDesktop).routes, [Bucket, Winget, Official]);
            assert!(!win(ClaudeDesktop).can_query);
            assert!(win(CodexDesktop).can_query);
            assert_eq!(win(AntigravityDesktop).routes, [Bucket, Official]);
            for tool in [CodexDesktop, ClaudeDesktop, AntigravityDesktop] {
                let mac = overview(tool, "macos", arch).unwrap();
                assert!(mac.can_query);
                assert_eq!(mac.routes, [Bucket, Official]);
                assert!(overview(tool, "linux", arch).is_none());
            }
        }
    }

    #[test]
    fn no_desktop_request_for_unsupported_products_or_cancelled_work() {
        let cancel = AtomicBool::new(false);
        for t in [WorkBuddy, Claude, Codex, Grok, AntigravityCli] {
            assert!(overview(t, "macos", "arm64").is_none());
            assert_eq!(query(t, &cancel), Err(NOT_SUPPORTED));
        }
        cancel.store(true, Ordering::Release);
        assert_eq!(query(CodexDesktop, &cancel), Err(CANCELLED));
    }

    #[test]
    fn a_package_url_cannot_be_opened_for_a_version_query() {
        let tool = Target::new(ClaudeDesktop, "windows", "x64").unwrap();
        assert_eq!(
            desktop_release(tool, None, None, &AtomicBool::new(false)),
            Err(NO_FEED)
        );
    }
}
