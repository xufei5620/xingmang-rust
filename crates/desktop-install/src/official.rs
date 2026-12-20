//! Download an official desktop installer, verify it on its target OS, and
//! discard the isolated staging directory. Never execute or install the app.
use crate::preview::{self, Context};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use xingmang_distribution::DesktopArchive;
use xingmang_tool_planner::Tool;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    CheckingVersion,
    Downloading(u64, u64),
    Extracting,
    Verifying,
    Outdated { version: [u64; 4], floor: [u64; 4] },
    Cleaning,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Receipt {
    pub sha256: [u8; 32],
    pub version: String,
    pub bytes: u64,
}

type Result<T> = std::result::Result<T, &'static str>;
pub const CANCELLED: &str = "已取消安装包验证。";
#[cfg(any(windows, target_os = "macos"))]
const MISMATCH: &str = "安装包与所选工具、系统架构或官方版本不一致。";
fn active(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(CANCELLED)
    } else {
        Ok(())
    }
}

pub fn verify(
    tool: Tool,
    staging: &Path,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Stage),
) -> Result<Receipt> {
    active(cancel)?;
    progress(Stage::CheckingVersion);
    let ctx = preview::context(tool)?;
    active(cancel)?;
    let file = xingmang_distribution::download_desktop(
        ctx.target,
        ctx.version.as_deref(),
        ctx.request_id.as_deref(),
        staging,
        cancel,
        |done, total| progress(Stage::Downloading(done, total)),
    );
    let file = match file {
        Ok(file) => file,
        Err(error) => {
            active(cancel)?;
            return Err(error);
        }
    };
    let bytes = file.bytes;
    let sha256 = file.sha256;
    let result = active(cancel).and_then(|_| inspect(tool, &ctx, &file, cancel, &mut progress));
    progress(Stage::Cleaning);
    file.close()?;
    active(cancel)?;
    result.map(|version| Receipt {
        version,
        bytes,
        sha256,
    })
}

#[cfg(windows)]
fn inspect(
    _: Tool,
    ctx: &Context,
    file: &DesktopArchive,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(Stage),
) -> Result<String> {
    use crate::desktop_windows::{self, Evidence, Nsis};
    use xingmang_distribution::{WindowsPayload, desktop_sources::Source, inspect_windows_package};
    progress(Stage::Verifying);
    let (payload, hash) = inspect_windows_package(ctx.target, file.path(), file.bytes, cancel)
        .map_err(|_| "Windows 无法核实安装包签名或主清单。")?;
    if hash != file.sha256 {
        return Err(MISMATCH);
    }
    let evidence = match payload {
        WindowsPayload::Msix(info) => {
            use xingmang_distribution::desktop_sources::MsixMatch;
            return match ctx.target.msix_match(
                Source::Official,
                file.version.as_deref(),
                &info.evidence(),
            ) {
                MsixMatch::Accepted => Ok(info.version),
                MsixMatch::Outdated { version, floor } => {
                    progress(Stage::Outdated { version, floor });
                    Err("官方安装包的版本低于更新清单的要求。已停止验证，请稍后重新下载。")
                }
                MsixMatch::Invalid => Err(MISMATCH),
            };
        }
        WindowsPayload::Google { subject, issuer } => {
            // The NSIS stub is not the application executable. The exact build
            // and arch are bound by the vendor feed and its matched SHA-512.
            let arch = ctx.target.architecture();
            Evidence::Nsis(Nsis {
                auth: true,
                subject,
                issuer,
                version: file.version.clone().ok_or(MISMATCH)?,
                arch: arch.into(),
            })
        }
    };
    if !desktop_windows::accepts(
        ctx.target,
        ctx.target.architecture(),
        &evidence,
        Some(Source::Official),
        file.version.as_deref(),
    ) {
        return Err(MISMATCH);
    }
    Ok(evidence.version().to_owned())
}

#[cfg(target_os = "macos")]
fn inspect(
    tool: Tool,
    ctx: &Context,
    file: &DesktopArchive,
    cancel: &AtomicBool,
    progress: &mut impl FnMut(Stage),
) -> Result<String> {
    use xingmang_distribution::desktop_sources::Identity;
    let Identity::MacBundle { bundle, .. } = ctx.target.identity() else {
        return Err(MISMATCH);
    };
    let dest = file.directory().join(bundle);
    let system = ctx.version.as_deref().ok_or(MISMATCH)?;
    let version = file.version.as_deref().ok_or(MISMATCH)?;
    progress(Stage::Extracting);
    crate::mac_zip::extract_zip(file.path(), &dest, cancel)
        .map_err(|_| "未能在临时目录完整展开桌面应用。")?;
    active(cancel)?;
    progress(Stage::Verifying);
    let evidence = crate::mac_bundle::inspect(tool, &dest, system)
        .map_err(|_| "无法核实应用的标识、开发者签名或 Gatekeeper 结果。")?;
    crate::desktop_macos::verify_evidence(
        ctx.target,
        ctx.target.architecture(),
        &evidence,
        version,
    )
    .map_err(|_| MISMATCH)?;
    Ok(evidence.version)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn inspect(
    _: Tool,
    _: &Context,
    _: &DesktopArchive,
    _: &AtomicBool,
    _: &mut impl FnMut(Stage),
) -> Result<String> {
    Err("当前系统不支持桌面安装包。")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_or_ineligible_requests_never_start_a_download() {
        let temp = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(true);
        assert_eq!(
            verify(Tool::CodexDesktop, temp.path(), &cancel, |_| panic!()),
            Err(CANCELLED)
        );
        cancel.store(false, Ordering::Release);
        for t in [Tool::Grok, Tool::WorkBuddy, Tool::Claude] {
            assert!(
                verify(t, temp.path(), &cancel, |p| assert_eq!(
                    p,
                    Stage::CheckingVersion
                ))
                .is_err()
            );
        }
        assert_eq!(temp.path().read_dir().unwrap().count(), 0);
    }
}
