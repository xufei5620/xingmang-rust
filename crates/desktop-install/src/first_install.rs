//! First install only, behind a separate, explicit user confirmation.
//! Verification never authorizes an update, launch, shutdown or configuration change.
use crate::{
    inventory::{self, Installed},
    official::{Receipt, Stage},
    preview,
};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
};
use xingmang_distribution::DesktopArchive;
use xingmang_storage::tools::Lock;
use xingmang_tool_planner::Tool;

type Result<T> = std::result::Result<T, &'static str>;
pub const CANCELLED: &str = "已取消桌面应用安装。";
const BUSY: &str = "这次安装请求已经处理，请重新检测。";
const UNAVAILABLE: &str = "此工具暂不支持在当前系统首次安装。";
const OCCUPIED: &str = "已检测到本机应用，首次安装不会覆盖它。";
const CHANGED: &str = "安装包已变化，请重新验证并确认。";
const UNCONFIRMED: &str = "无法确认系统安装结果，请重新检测，暂勿重复安装。";
const OPEN: u8 = 0;
const RUNNING: u8 = 1;
const STOPPED: u8 = 2;
const SEALED: u8 = 3;

/// One freshly allocated gate per confirmation. A cancellation and a native
/// commit can race, but only one can win the transition out of RUNNING.
#[derive(Default)]
pub struct Gate(AtomicU8);
impl Gate {
    pub fn sealed(&self) -> bool {
        self.0.load(Ordering::Acquire) == SEALED
    }
    pub fn cancel(&self, stop: &AtomicBool) -> bool {
        if self
            .0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |s| match s {
                OPEN | RUNNING => Some(STOPPED),
                _ => None,
            })
            .is_ok()
        {
            stop.store(true, Ordering::Release);
            true
        } else {
            false
        }
    }
    fn begin(&self) -> Result<()> {
        self.0
            .compare_exchange(OPEN, RUNNING, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|v| if v == STOPPED { CANCELLED } else { BUSY })
    }
    fn check(&self, stop: &AtomicBool) -> Result<()> {
        if self.0.load(Ordering::Acquire) != RUNNING || stop.load(Ordering::Acquire) {
            return Err(CANCELLED);
        }
        Ok(())
    }
    fn seal(&self, stop: &AtomicBool) -> Result<()> {
        self.check(stop)?;
        self.0
            .compare_exchange(RUNNING, SEALED, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| CANCELLED)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct Outcome {
    pub installed: Installed,
    pub cleanup_pending: bool,
}

pub fn supported(tool: Tool) -> bool {
    cfg!(any(windows, target_os = "macos"))
        && matches!(
            tool,
            Tool::CodexDesktop | Tool::ClaudeDesktop | Tool::AntigravityDesktop
        )
        && preview::current(tool).is_some()
}

pub struct Request<'a> {
    pub tool: Tool,
    pub root: &'a Path,
    pub verified: &'a Receipt,
    pub stop: &'a AtomicBool,
    pub gate: &'a Gate,
}

fn exact(expected: &Receipt, bytes: u64, sha256: [u8; 32]) -> Result<()> {
    if expected.version.is_empty()
        || expected.bytes == 0
        || expected.bytes != bytes
        || expected.sha256 != sha256
    {
        Err(CHANGED)
    } else {
        Ok(())
    }
}

fn vacant(state: Installed) -> Result<()> {
    if state != Installed::Missing {
        return Err(OCCUPIED);
    }
    Ok(())
}

impl Request<'_> {
    /// Caller supplies a live login/eligibility check for the **same** session
    /// that confirmed the package. All calls run off the UI thread.
    pub fn run(
        &self,
        authorize: impl Fn() -> Result<()>,
        mut progress: impl FnMut(Stage),
    ) -> Result<Outcome> {
        self.gate.begin()?;
        self.gate.check(self.stop)?;
        if !supported(self.tool) {
            return Err(UNAVAILABLE);
        }
        authorize()?;
        preflight()?;
        let lock = Lock::acquire(self.root)?;
        let check = || {
            self.gate.check(self.stop)?;
            lock.check(self.root)?;
            authorize()?;
            self.gate.check(self.stop)
        };
        check()?;
        progress(Stage::CheckingVersion);
        vacant(inventory::probe(self.tool, self.stop)?)?;
        let ctx = preview::context(self.tool)?;
        check()?;
        let download = xingmang_distribution::download_desktop(
            ctx.target,
            ctx.version.as_deref(),
            ctx.request_id.as_deref(),
            self.root,
            self.stop,
            |done, total| progress(Stage::Downloading(done, total)),
        );
        self.gate.check(self.stop)?;
        let file = download?;
        progress(Stage::Verifying);
        if file.target() != ctx.target {
            return Err(CHANGED);
        }
        exact(self.verified, file.bytes, file.sha256)?;
        check()?;
        vacant(inventory::probe(self.tool, self.stop)?)?;
        let approve = || {
            check()?;
            self.gate.seal(self.stop)
        };
        let result = self.commit(file, approve, || lock.check(self.root), &mut progress);
        progress(Stage::Cleaning);
        if !self.gate.sealed() {
            return Err(result.err().unwrap_or(UNCONFIRMED));
        }
        result
    }

    #[cfg(windows)]
    fn commit(
        &self,
        file: DesktopArchive,
        approve: impl FnOnce() -> Result<()>,
        _: impl Fn() -> Result<()>,
        _: &mut impl FnMut(Stage),
    ) -> Result<Outcome> {
        use crate::win_packages::{google_add, msix_add};
        let mut reason = None;
        let seal = || match approve() {
            Ok(()) => true,
            Err(e) => {
                reason = Some(e);
                false
            }
        };
        let expected = &self.verified.version;
        let google = self.tool == Tool::AntigravityDesktop;
        let final_state = if google {
            match google_add::add(self.tool, file, expected, self.stop, seal) {
                Ok(version) => Ok((version, false)),
                Err(google_add::Failure::InstalledNeedsCleanup) => Ok((expected.clone(), true)),
                Err(google_add::Failure::Cancelled) => Err(CANCELLED),
                Err(error) => Err(error.message()),
            }
        } else {
            match msix_add::add(self.tool, file, expected, self.stop, seal) {
                Ok(version) => Ok((version, false)),
                Err(msix_add::Failure::InstalledNeedsCleanup) => Ok((expected.clone(), true)),
                Err(msix_add::Failure::Cancelled) => Err(CANCELLED),
                Err(error) => Err(error.message()),
            }
        };
        if let Some(reason) = reason {
            return Err(reason);
        }
        let (version, cleanup_pending) = final_state?;
        if &version != expected {
            return Err(UNCONFIRMED);
        }
        let installed = if google {
            Installed::Verified(version)
        } else {
            Installed::Registered(version)
        };
        Ok(Outcome {
            installed,
            cleanup_pending,
        })
    }

    #[cfg(target_os = "macos")]
    fn commit(
        &self,
        file: DesktopArchive,
        approve: impl FnOnce() -> Result<()>,
        lock: impl Fn() -> Result<()>,
        progress: &mut impl FnMut(Stage),
    ) -> Result<Outcome> {
        use crate::{
            desktop_macos::Report,
            mac_add::{self, Checkpoint},
        };
        use xingmang_distribution::desktop_sources::{Failure, Identity};
        let Identity::MacBundle {
            bundle, identifier, ..
        } = file.target().identity()
        else {
            return Err(UNAVAILABLE);
        };
        if file.version.as_deref() != Some(self.verified.version.as_str()) {
            return Err(CHANGED);
        }
        let mut confirm = Some(approve);
        let mut reason = None;
        let mut before_unpack = true;
        let result = mac_add::install(self.tool, &file, self.stop, |phase, destination| {
            lock().map_err(|_| Failure::InstallRejected)?;
            if phase == Checkpoint::Check {
                progress(if before_unpack {
                    Stage::Extracting
                } else {
                    Stage::Verifying
                });
                before_unpack = false;
            }
            let finishing = phase == Checkpoint::Finish;
            let allowed = finishing.then_some(destination);
            mac_idle(identifier, allowed)?;
            if phase == Checkpoint::Seal {
                let seal = confirm.take().ok_or(Failure::InstallRejected)?;
                if let Err(error) = seal() {
                    reason = Some(error);
                    return Err(Failure::Cancelled);
                }
            }
            Ok(())
        });
        let cleanup_pending = file.close().is_err();
        let (app, marker_pending) = result.map_err(|install| {
            let report = Report {
                tool: self.tool,
                install,
                app: None,
                association: None,
                reopen_failed: false,
            };
            reason.unwrap_or_else(|| report.message())
        })?;
        if app.version != self.verified.version {
            return Err(UNCONFIRMED);
        }
        Ok(Outcome {
            installed: Installed::Bundle(crate::mac_inventory::App {
                version: app.version,
                name: bundle,
                personal: true,
            }),
            cleanup_pending: cleanup_pending || marker_pending,
        })
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    fn commit(
        &self,
        _: DesktopArchive,
        _: impl FnOnce() -> Result<()>,
        _: impl Fn() -> Result<()>,
        _: &mut impl FnMut(Stage),
    ) -> Result<Outcome> {
        Err(UNAVAILABLE)
    }
}

#[cfg(windows)]
fn preflight() -> Result<()> {
    crate::win_packages::msix_add::standard_user().map_err(|err| err.message())
}

#[cfg(target_os = "macos")]
fn preflight() -> Result<()> {
    use rustix::process::{getegid, geteuid, getgid, getuid};
    if geteuid().is_root() || getuid() != geteuid() || getgid() != getegid() {
        return Err("请用普通用户身份安装。");
    }
    let (_, version) = crate::mac_bundle::machine().map_err(|_| UNAVAILABLE)?;
    if !version
        .split('.')
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .is_some_and(|n| n >= 12)
    {
        return Err(UNAVAILABLE);
    }
    Ok(())
}
#[cfg(not(any(windows, target_os = "macos")))]
fn preflight() -> Result<()> {
    Err(UNAVAILABLE)
}

#[cfg(target_os = "macos")]
fn mac_idle(identifier: &str, allowed: Option<&Path>) -> crate::desktop_macos::Result<()> {
    use objc2_app_kit::{NSRunningApplication, NSWorkspace};
    use objc2_foundation::NSString;
    use xingmang_distribution::desktop_sources::Failure;
    let id = NSString::from_str(identifier);
    let urls = NSWorkspace::sharedWorkspace().URLsForApplicationsWithBundleIdentifier(&id);
    for url in urls.iter() {
        if !url.isFileURL() || allowed.is_none() || url.to_file_path().as_deref() != allowed {
            return Err(Failure::NotNewer);
        }
    }
    if !NSRunningApplication::runningApplicationsWithBundleIdentifier(&id).is_empty() {
        return Err(Failure::InstallRejected);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn confirmation_rejects_changed_downloads_and_occupied_destinations() {
        let r = Receipt {
            version: "1.2.3".into(),
            bytes: 127,
            sha256: [17; 32],
        };
        assert_eq!(exact(&r, 127, [17; 32]), Ok(()));
        assert_eq!(exact(&r, 128, [17; 32]), Err(CHANGED));
        assert_eq!(exact(&r, 127, [18; 32]), Err(CHANGED));
        assert_eq!(vacant(Installed::Missing), Ok(()));
        for state in [
            Installed::Unsigned("1".into()),
            Installed::Registered("2".into()),
            Installed::Verified("3".into()),
        ] {
            assert_eq!(vacant(state), Err(OCCUPIED));
        }
    }
    #[test]
    fn cancelling_before_a_request_never_contacts_the_os_or_account() {
        let gate = Gate::default();
        let stop = AtomicBool::new(false);
        assert!(gate.cancel(&stop));
        let r = Receipt {
            version: "1.2.3".into(),
            bytes: 127,
            sha256: [17; 32],
        };
        let req = Request {
            tool: Tool::ClaudeDesktop,
            root: Path::new("not-a-profile"),
            verified: &r,
            stop: &stop,
            gate: &gate,
        };
        assert_eq!(req.run(|| panic!(), |_| panic!()), Err(CANCELLED));
        assert!(!gate.sealed());
    }
    #[test]
    fn unsupported_or_expired_confirmation_cannot_start_inventory_or_download() {
        let temp = tempfile::tempdir().unwrap();
        for tool in [Tool::Claude, Tool::WorkBuddy, Tool::ClaudeDesktop] {
            let gate = Gate::default();
            let stop = AtomicBool::new(false);
            let r = Receipt {
                version: "1.2.3".into(),
                bytes: 127,
                sha256: [17; 32],
            };
            let req = Request {
                tool,
                root: temp.path(),
                verified: &r,
                stop: &stop,
                gate: &gate,
            };
            let expected = if supported(tool) {
                "expired"
            } else {
                UNAVAILABLE
            };
            assert_eq!(req.run(|| Err("expired"), |_| panic!()), Err(expected));
            assert_eq!(req.run(|| panic!(), |_| panic!()), Err(BUSY));
        }
        assert_eq!(temp.path().read_dir().unwrap().count(), 0);
    }
    #[test]
    fn exactly_one_of_cancel_and_commit_can_win() {
        for _ in 0..16 {
            let gate = Gate::default();
            let stop = AtomicBool::new(false);
            gate.begin().unwrap();
            let committed = std::thread::scope(|s| {
                let other = s.spawn(|| gate.cancel(&stop));
                let committed = gate.seal(&stop).is_ok();
                assert_ne!(committed, other.join().unwrap());
                committed
            });
            assert_eq!(committed, gate.sealed());
            assert_ne!(committed, stop.load(Ordering::Acquire));
            assert!(!gate.cancel(&stop));
            assert!(gate.seal(&stop).is_err());
            assert!(gate.begin().is_err());
        }
    }
}
