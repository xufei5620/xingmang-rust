//! 离线安装编排。一个本地服务持有一份 Queue，反复调用 dispatch 直到返回 None。
//! 服务只执行收到的 Run，按原 Token 回报。快照、时间和校验结果均由宿主提供。
//! 不接触网络、系统程序、文件或账号。下一次启动的恢复工作也由宿主负责。

#![forbid(unsafe_code)]

mod policy;
mod progress;
mod queue;
mod transaction;
pub mod version_history;

pub use policy::{Block, Eligibility, ExactVersion, Node, Policy};
pub use progress::{Progress, SAMPLE_MS};
pub use queue::Queue;
pub use xingmang_tool_planner::{Platform, Tool};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Managed,
    /// Pinned platform binaries in a dedicated preview root. No host Node,
    /// npm scripts or user-global package manager is involved.
    Isolated,
    WindowsInPlace,
    Native,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Operation {
    /// 安装和升级共用操作。None 由宿主的版本策略解析，手选版本必须先精确解析。
    Install {
        requested: Option<ExactVersion>,
        mode: Mode,
    },
    /// 换装的卸载部分也要确认安装权限，普通卸载不受安装权限影响。
    Uninstall { reinstall: bool },
    /// 仅对确认已装的官方原生 Claude / Codex 使用 native 例外。
    Launch { native: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    Official,
    Mirror,
    Bucket,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Network,
    Stalled,
    TimedOut,
    StagingBusy,
    DiskFull,
    ActiveBusy,
    WriteDenied,
    PackageInvalid,
    WrongVersion,
    MissingEntry,
    NoSource,
    NodeUnusable,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Launched,
    Uninstalled,
    Installed {
        cleanup_pending: bool,
    },
    Cancelled,
    Blocked(Block),
    NodeFailed(Failure),
    Failed(Failure),
    RolledBack(Failure),
    /// 恢复失败时保留恢复材料，不发清理指令。
    RecoveryRequired {
        cause: Failure,
        restore_error: Failure,
    },
    /// 非托管目录可能已经改变，须重新探测，不能宣称已恢复。
    InspectRequired(Failure),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Queued,
    PrepareNode,
    Launch,
    Uninstall,
    Resolve,
    Download(Source),
    /// 宿主中止旧请求并等待实际退出。None 表示用户取消，其余为超时原因。
    StopDownload(Option<Failure>),
    VerifyStaged,
    Write,
    VerifyActive,
    Rollback(Failure),
    Cleanup,
    AwaitDownloadPermission(Failure),
    AwaitWritePermission,
}

/// 只传入已独立核实的结果。来源顺序由宿主在解析并核对清单之后给出。
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    /// CLI 版本仍按精确版本校验。独立桌面端按厂商版本原文核对。
    Resolved {
        target: String,
        sources: Vec<Source>,
    },
    Sample {
        bytes: Option<u64>,
    },
    Downloaded,
    Stopped,
    Verified {
        version: String,
        entry_usable: bool,
        package_valid: bool,
    },
    SessionReady,
    /// 仅用于启动、卸载、写入、恢复或清理步骤。写入完成仍须复检。
    Done,
    /// 宿主确认写入失败且现用目录没有变动时才可使用。
    WriteUnchanged(Failure),
    Failed(Failure),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JobId(u64);

/// 每一步单独编号，换源前的响应、重复回报或旧任务回报均不能推进当前任务。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Token {
    job: JobId,
    revision: u64,
}

impl Token {
    pub fn job(self) -> JobId {
        self.job
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Notice {
    Run(Token, Phase),
    Progress(Token, Progress),
    Finished(JobId, Outcome),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Stale,
    UnexpectedEvent,
    CannotCancel(Phase),
}
