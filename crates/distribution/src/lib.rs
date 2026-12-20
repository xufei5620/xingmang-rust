//! Downloads and validates official CLI distributions in a local preview area.
#![deny(unsafe_code)]
#[cfg(windows)]
#[allow(unsafe_code)]
mod publisher;
mod spec;
mod unpack;
use spec::Spec;
pub use spec::{Package, package};
use xingmang_tool_planner::Tool;
type Result<T> = std::result::Result<T, &'static str>;

mod install;
mod slots;
pub use install::{Completion, Stage, check, install};
mod fingerprint;
mod probe;
mod space;
mod transfer;
mod trial;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
pub use trial::Trial;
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
    let signature = fingerprint::publisher(&staging.path().join(spec.entry()), &spec);
    Ok((hash, signature))
}
