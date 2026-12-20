//! Downloads and validates official CLI distributions in a local preview area.
#![deny(unsafe_code)]
mod agy_mac;
#[cfg(any(test, target_os = "linux"))]
mod linux_artifact;
#[cfg(any(windows, test))]
mod msix_info;
#[cfg(windows)]
#[allow(unsafe_code)]
mod publisher;
#[cfg(windows)]
pub use publisher::{
    GoogleDesktopProbe, WindowsPayload, inspect_windows_package, probe_google_desktop,
};
mod spec;
mod unpack;
use spec::Spec;
pub use spec::{Channel, Package, package, package_for};
pub mod buckets;
pub mod desktop_sources;
#[cfg(any(test, target_os = "macos"))]
mod mac_publisher;
pub mod node_sources;
pub mod npm_flow;
#[cfg(windows)]
mod npm_host;
#[cfg(windows)]
mod npm_launch;
mod npm_manifest;
pub mod prerequisites;
#[cfg(any(test, windows))]
mod runtime_zip;
pub use npm_manifest::verify_package_locks;
pub use slots::remove::{
    Removal, RemovalOutcome, preview as preview_removal, preview_for as preview_removal_for,
};
pub use slots::revert::rollback_channel;
use xingmang_tool_planner::Tool;
type Result<T> = std::result::Result<T, &'static str>;

mod install;
pub mod launch;
pub mod launch_args;
mod slots;
pub use install::{
    Completion, Setup, Stage, active_channel, check, check_for, install, install_with,
    rollback_with,
};
pub mod cli_versions;
mod fingerprint;
mod probe;
mod regions;
mod sources;
mod space;
pub mod tickets;
mod transfer;
pub use regions::Order;
pub use sources::{BucketAccess, Origin};
pub use transfer::{DesktopArchive, desktop_release, download_desktop};
mod trial;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
pub use trial::{Trial, with_active};
const CANCELLED: &str = "已取消，原安装保持不变。";
fn running(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(CANCELLED)
    } else {
        Ok(())
    }
}

/// Maintainer check of a local package, never executes the code in it.
pub fn inspect_archive(temp: &Path, source: &Path, tool: Tool) -> Result<(String, Result<()>)> {
    let spec = Spec::current(tool)?;
    xingmang_storage::tools::check_directory(temp)?;
    let cancel = AtomicBool::new(false);
    let mut file = transfer::download(Some(source), temp, &spec, &cancel, &mut |_| {})?;
    let staging = tempfile::tempdir_in(temp).map_err(|_| "无法创建独立目录。")?;
    unpack::unpack(&mut file, staging.path(), &spec, &cancel)?;
    let hash = fingerprint::digest(staging.path(), &cancel)?;
    let signature = if hash == spec.tree {
        fingerprint::publisher(&staging.path().join(spec.entry()), &spec)
    } else {
        Err("展开后的安装文件与校验记录不一致。")
    };
    Ok((hash, signature))
}
