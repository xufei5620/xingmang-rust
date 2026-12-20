//! Synchronous install worker, called only on a background thread. A single
//! cross-process lock covers activation/verification/rollback in this root.
use super::{
    Channel, Order,
    sources::{BucketAccess, Job, Origin, Plan},
};
use super::{Result, Spec, fingerprint, running, slots::Slots, transfer, unpack};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;
use xingmang_install_core::{
    Event, ExactVersion, Failure, Mode, Node, Notice, Operation, Outcome, Phase, Policy, Queue,
    Source, Tool,
};

const STOP: &str = "本次操作未得到安装许可，预览区保持不变。";
const LOGIC: &str = "安装步骤与当前任务不一致，请重新检查。";
const RECOVERY: &str = "切换后校验失败，原安装和新副本都已保留，请重新检查工具目录。";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Preparing,
    Copying(u64),
    Downloading(Origin, u64),
    NodeRuntime,
    NpmReference,
    NpmResolve(Origin),
    NpmVerify,
    NpmOffline,
    NpmStage,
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

/// Identify the active version by the whole tree without executing it. The
/// installer verifies again under its own lock just before switching.
pub fn active_channel(root: &Path, tool: Tool, cancel: &AtomicBool) -> Result<Option<Channel>> {
    running(cancel)?;
    let spec = Spec::current(tool)?;
    let slots = Slots::open(root, &spec)?;
    let Some(dir) = slots.previous()? else {
        return Ok(None);
    };
    let digest = fingerprint::digest(&dir, cancel)?;
    for channel in [Channel::Recommended, Channel::Alternate] {
        if let Ok(candidate) = Spec::selected(tool, channel)
            && digest == candidate.tree
        {
            return Ok(Some(channel));
        }
    }
    Ok(None)
}

/// Recheck the pinned tree, platform signature and actual native version.
/// Never read any config, inherit the user's PATH, or contact a model service.
pub fn check(root: &Path, tool: Tool, cancel: &AtomicBool) -> Result<Completion> {
    check_for(root, tool, Channel::Recommended, cancel)
}

pub fn check_for(
    root: &Path,
    tool: Tool,
    channel: Channel,
    cancel: &AtomicBool,
) -> Result<Completion> {
    running(cancel)?;
    let spec = Spec::selected(tool, channel)?;
    let slots = Slots::open(root, &spec)?;
    slots.verify_current(&spec, cancel)?;
    Ok(Completion::Checked)
}

/// Install a signed native bundle in the separate, caller-owned profile only.
/// Passing no archive chooses official first and can use an approved backup.
/// The host supplies fresh policy at dispatch and again before committing.
pub fn install(
    root: &Path,
    tool: Tool,
    archive: Option<&Path>,
    cancel: &AtomicBool,
    policy: impl Fn() -> Policy,
    progress: impl FnMut(Stage),
) -> Result<Completion> {
    install_with(
        root,
        tool,
        Setup {
            archive,
            order: Order::OfficialFirst,
            ..Setup::default()
        },
        cancel,
        policy,
        progress,
    )
}

#[derive(Default)]
pub struct Setup<'a> {
    pub archive: Option<&'a Path>,
    pub channel: Channel,
    pub order: Order,
    pub bucket: Option<&'a dyn BucketAccess>,
    /// The caller has shown both versions and confirmed the change.
    pub switch_version: bool,
    /// Opt-in private runtime. Never modifies the host's Node or global prefix.
    pub managed_npm: bool,
}
pub fn install_with(
    root: &Path,
    tool: Tool,
    setup: Setup<'_>,
    cancel: &AtomicBool,
    policy: impl Fn() -> Policy,
    progress: impl FnMut(Stage),
) -> Result<Completion> {
    perform(root, tool, setup, cancel, policy, progress, false)
}

/// Only for an explicitly approved previous version. The history is checked
/// under the installation lock before fetching and immediately before activation.
pub fn rollback_with(
    root: &Path,
    tool: Tool,
    setup: Setup<'_>,
    cancel: &AtomicBool,
    policy: impl Fn() -> Policy,
    progress: impl FnMut(Stage),
) -> Result<Completion> {
    if !setup.switch_version {
        return Err("请先确认要回退的版本。");
    }
    perform(root, tool, setup, cancel, policy, progress, true)
}

fn perform(
    root: &Path,
    tool: Tool,
    setup: Setup<'_>,
    cancel: &AtomicBool,
    policy: impl Fn() -> Policy,
    mut progress: impl FnMut(Stage),
    rollback: bool,
) -> Result<Completion> {
    let spec = Spec::selected(tool, setup.channel)?;
    if setup.managed_npm
        && (!spec.supports_managed_npm() || setup.archive.is_some() || setup.bucket.is_some())
    {
        return Err(crate::npm_flow::NpmFailure::Unsupported.message());
    }
    let job = Job {
        spec: &spec,
        root,
        cancel,
    };
    let archive = setup.archive;
    running(cancel)?;
    let op = Operation::Install {
        requested: ExactVersion::parse(&spec.version),
        mode: Mode::Isolated,
    };
    let mut queue = Queue::new(
        xingmang_tool_planner::current_platform().ok_or(STOP)?,
        std::env::consts::ARCH,
        Node::default(),
    );
    queue.submit(tool, op.clone(), policy()).map_err(|_| STOP)?;
    let mut notice = queue.dispatch(|_| policy()).ok_or(STOP)?;
    let mut slots = Slots::open(root, &spec)?;
    let start = Instant::now();
    let mut package = None;
    let mut cause = LOGIC;
    let mut repair = false;
    let mut previous = None;
    let stale = "已安装的版本发生变化，请重新检查。";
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
                if let Some(current) = slots.previous()? {
                    progress(Stage::Testing);
                    if slots.verify_current(&spec, cancel).is_ok() {
                        return if setup.switch_version {
                            Err(stale)
                        } else {
                            Ok(Completion::AlreadyInstalled)
                        };
                    }
                    running(cancel)?;
                    let other = match setup.channel {
                        Channel::Recommended => Channel::Alternate,
                        Channel::Alternate => Channel::Recommended,
                    };
                    if let Ok(prior) = Spec::selected(tool, other)
                        && prior.version != spec.version
                        && fingerprint::digest(&current, cancel)
                            .is_ok_and(|hash| hash == prior.tree)
                    {
                        if !setup.switch_version {
                            return Err("预览目录已有另一个已验证版本，请先确认要切换的版本。");
                        }
                        if rollback {
                            slots.confirm_rollback(&prior, &spec)?;
                        }
                        previous = Some(prior);
                    }
                    running(cancel)?;
                    repair = true;
                }
                if setup.switch_version && previous.is_none() {
                    return Err(stale);
                }
                Event::Resolved {
                    target: spec.version.clone(),
                    sources: Plan {
                        // npm_flow owns the two independent resolutions and retries.
                        // Give the outer activation queue one fetch step only.
                        file: archive.is_some() || setup.managed_npm,
                        order: setup.order,
                        bucket: setup.bucket.is_some() && policy().allows_bucket(),
                    }
                    .prepare(&spec, cancel)?,
                }
            }
            Phase::Download(kind) => {
                running(cancel)?;
                policy().check(&op).map_err(|_| STOP)?;
                super::space::preflight(root, &spec)?;
                let result = if setup.managed_npm {
                    #[cfg(windows)]
                    {
                        super::npm_host::acquire(
                            root,
                            &spec,
                            setup.order,
                            cancel,
                            &|| policy().check(&op).is_ok(),
                            &mut progress,
                        )
                    }
                    #[cfg(not(windows))]
                    {
                        return Err(crate::npm_flow::NpmFailure::Unsupported.message());
                    }
                } else if archive.is_some() {
                    progress(Stage::Copying(0));
                    transfer::download(archive, root, &spec, cancel, &mut |n| {
                        progress(Stage::Copying(n))
                    })
                } else if kind == Source::Bucket {
                    progress(Stage::Downloading(Origin::Bucket, 0));
                    job.bucket(
                        setup.bucket.ok_or(STOP)?,
                        || policy().allows_bucket(),
                        &mut |n| progress(Stage::Downloading(Origin::Bucket, n)),
                    )
                } else {
                    job.online(kind, |origin, n| progress(Stage::Downloading(origin, n)))
                };
                match result {
                    Ok(file) => {
                        package = Some(file);
                        Event::Downloaded
                    }
                    Err(error) => {
                        running(cancel)?;
                        if setup.managed_npm || archive.is_some() || error == transfer::SAVE {
                            return Err(error);
                        }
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
                if let Some(prior) = previous.as_ref() {
                    if rollback {
                        slots.confirm_rollback(prior, &spec)?;
                    }
                    let dir = slots.previous()?.ok_or(stale)?;
                    slots.check_identity(&dir)?;
                    if fingerprint::digest(&dir, cancel)? != prior.tree {
                        return Err(stale);
                    }
                    running(cancel)?;
                    policy().check(&op).map_err(|_| STOP)?;
                }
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
                    Ok(()) => {
                        let _ = slots.remember(previous.as_ref(), &spec);
                        verified()
                    }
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
