//! Synchronous install worker, called only on a background thread. A single
//! cross-process lock covers activation/verification/rollback in this root.
use super::{Result, Spec, fingerprint, running, slots::Slots, transfer, unpack};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;
use xingmang_install_core::{
    Event, ExactVersion, Failure, Mode, Node, Notice, Operation, Outcome, Phase, Platform, Policy,
    Queue, Source, Tool,
};

const STOP: &str = "本次操作未得到安装许可，预览区保持不变。";
const LOGIC: &str = "安装步骤与当前任务不一致，请重新检查。";
const RECOVERY: &str = "切换后校验失败，原安装和新副本都已保留，请重新检查工具目录。";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Preparing,
    Copying(u64),
    Extracting,
    Checking,
    Activating,
    Testing,
    Reverting,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Completion {
    Installed,
    AlreadyInstalled,
    Repaired,
    Checked,
}

/// Recheck the pinned tree, platform signature and actual native version.
/// Never read any config, inherit the user's PATH, or contact a model service.
pub fn check(root: &Path, tool: Tool, cancel: &AtomicBool) -> Result<Completion> {
    running(cancel)?;
    let spec = Spec::current(tool)?;
    let slots = Slots::open(root, &spec)?;
    slots.verify_current(&spec, cancel)?;
    Ok(Completion::Checked)
}

/// Install a signed native bundle in the separate, caller-owned profile only.
/// Passing no archive explicitly selects the fixed official HTTPS source.
/// The host supplies fresh policy at dispatch and again before committing.
pub fn install(
    root: &Path,
    tool: Tool,
    archive: Option<&Path>,
    cancel: &AtomicBool,
    policy: impl Fn() -> Policy,
    mut progress: impl FnMut(Stage),
) -> Result<Completion> {
    let spec = Spec::current(tool)?;
    running(cancel)?;
    let op = Operation::Install {
        requested: ExactVersion::parse(&spec.version),
        mode: Mode::Isolated,
    };
    let mut queue = Queue::new(Platform::Windows, std::env::consts::ARCH, Node::default());
    queue.submit(tool, op.clone(), policy()).map_err(|_| STOP)?;
    let mut notice = queue.dispatch(|_| policy()).ok_or(STOP)?;
    let mut slots = Slots::open(root, &spec)?;
    let start = Instant::now();
    let mut package = None;
    let mut cause = LOGIC;
    let mut repair = false;
    let verified = || Event::Verified {
        version: spec.version.clone(),
        entry_usable: true,
        package_valid: true,
    };
    loop {
        let (token, phase) = match notice {
            Notice::Run(t, phase) => (t, phase),
            Notice::Finished(_, outcome) => {
                return match outcome {
                    Outcome::Installed { .. } if repair => Ok(Completion::Repaired),
                    Outcome::Installed { .. } => Ok(Completion::Installed),
                    Outcome::Blocked(_) => Err(STOP),
                    Outcome::RecoveryRequired { .. } => Err(RECOVERY),
                    _ => Err(cause),
                };
            }
            Notice::Progress(..) => return Err(LOGIC),
        };
        let event = match phase {
            Phase::Resolve => {
                progress(Stage::Preparing);
                running(cancel)?;
                if slots.previous()?.is_some() {
                    progress(Stage::Testing);
                    if slots.verify_current(&spec, cancel).is_ok() {
                        return Ok(Completion::AlreadyInstalled);
                    }
                    running(cancel)?;
                    repair = true;
                }
                Event::Resolved {
                    target: spec.version.clone(),
                    sources: vec![Source::Official],
                }
            }
            Phase::Download(Source::Official) => {
                running(cancel)?;
                super::space::preflight(root, &spec)?;
                progress(Stage::Copying(0));
                let mut tick = |n| progress(Stage::Copying(n));
                match transfer::download(archive, root, &spec, cancel, &mut tick) {
                    Ok(file) => {
                        package = Some(file);
                        Event::Downloaded
                    }
                    Err(error) => {
                        cause = error;
                        Event::Failed(Failure::Network)
                    }
                }
            }
            Phase::VerifyStaged => {
                progress(Stage::Extracting);
                let dir = slots.prepare()?;
                let mut file = package.take().ok_or(LOGIC)?;
                unpack::unpack(&mut file, dir, &spec, cancel)?;
                drop(file);
                progress(Stage::Checking);
                let exe = fingerprint::verify(dir, &spec, cancel)?;
                super::probe::probe(&exe, root, spec.tool, &spec.version, cancel)?;
                verified()
            }
            Phase::Write => {
                progress(Stage::Activating);
                running(cancel)?;
                policy().check(&op).map_err(|_| STOP)?;
                match slots.activate() {
                    Ok(()) => Event::Done,
                    Err(error) => {
                        cause = error;
                        Event::WriteUnchanged(Failure::WriteDenied)
                    }
                }
            }
            Phase::VerifyActive => {
                progress(Stage::Testing);
                // Once switched, finish verification or restore the original pointer.
                let finish = AtomicBool::new(false);
                match slots
                    .verify_current(&spec, &finish)
                    .and_then(|_| slots.finalize())
                {
                    Ok(()) => verified(),
                    Err(error) => {
                        cause = error;
                        Event::Failed(Failure::WrongVersion)
                    }
                }
            }
            Phase::Rollback(_) => {
                progress(Stage::Reverting);
                match slots.rollback() {
                    Ok(()) => Event::Done,
                    Err(_) => Event::Failed(Failure::ActiveBusy),
                }
            }
            Phase::Cleanup => Event::Done,
            Phase::AwaitWritePermission | Phase::AwaitDownloadPermission(_) => return Err(STOP),
            _ => return Err(LOGIC),
        };
        notice = queue
            .report(token, event, policy(), start.elapsed().as_millis() as u64)
            .map_err(|_| LOGIC)?;
    }
}
