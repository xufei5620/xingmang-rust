//! An installation is bound to the session at confirmation. The account
//! transport issues a ticket; only object storage sees its scoped URL.
use super::*;
use distribution::{BucketAccess, Channel, Order, Origin, Setup, tickets};
use profiles::post_install::{self as pi, Link, Skip};
use xingmang_account_service::installation::Installation;

struct Broker<'a>(&'a Installation);

impl BucketAccess for Broker<'_> {
    fn issue(&self, key: &str, _renew: bool, cancel: &AtomicBool) -> Result<tickets::Reply> {
        let live = || !cancel.load(Ordering::Relaxed) && self.0.current();
        if !live() {
            return Err("已取消本次授权。");
        }
        let result = self
            .0
            .with_ticket(key, |code, data, server, local| {
                tickets::parse(code, key, data, server, local)
            })
            .map_err(|_| "暂时无法确认星芒下载权限。")?;
        if !live() {
            return Err("已取消本次授权。");
        }
        Ok(result)
    }
}

pub(super) struct Job {
    pub session: Installation,
    pub account_generation: u64,
    pub generation: u64,
    pub online: bool,
    pub auto: bool,
    pub line: Line,
    pub path: Option<PathBuf>,
    pub channel: Channel,
    pub order: Order,
    pub managed_npm: bool,
    pub previous: Option<Channel>,
    pub rollback: bool,
}

pub(super) struct Done {
    pub first: bool,
    pub completion: Completion,
    pub channel: Channel,
    pub revert: Option<Channel>,
    pub origin: Option<Origin>,
    pub summary: Option<Summary>,
    pub note: Option<(&'static str, bool)>,
}

impl Job {
    fn policy(&self) -> Policy {
        Policy {
            install_enabled: true,
            launch_enabled: false,
            eligibility: self.session.eligibility(),
        }
    }

    pub(super) fn run(
        self: Box<Self>,
        root: &Path,
        tool: Tool,
        stop: &AtomicBool,
        stats: &Mutex<Stage>,
    ) -> Result<Receipt> {
        #[cfg(feature = "ui-tests")]
        if self.path.is_none() {
            return Err("自动化界面检查不访问下载源。");
        }
        let policy = self.policy();
        match policy.eligibility {
            Eligibility::SignedOut | Eligibility::Restoring => return Err("请重新登录后再安装。"),
            Eligibility::Empty => return Err("当前账号没有可用余额或有效订阅，请充值后再安装。"),
            Eligibility::Allowed | Eligibility::Unknown => (),
        }
        let prior = distribution::active_channel(root, tool, stop)?;
        if self.rollback && (self.previous.is_none() || self.auto) {
            return Err("请重新确认回退版本。");
        }
        if self.previous.is_some() && self.previous != prior {
            return Err("当前版本已变化，请重新检查。");
        }
        if self.previous.is_none() && prior.is_some_and(|c| c != self.channel) {
            let mut pending = self;
            pending.previous = prior;
            return Ok(Receipt::Pending(Pending::Switch(pending)));
        }
        let broker = Broker(&self.session);
        let mut origin = self.path.as_ref().map(|_| Origin::Local);
        let setup = Setup {
            archive: self.path.as_deref(),
            channel: self.channel,
            order: self.order,
            bucket: (self.online && !self.managed_npm).then_some(&broker as &dyn BucketAccess),
            managed_npm: self.managed_npm,
            switch_version: self.previous.is_some(),
        };
        let report = |stage| {
            if let Stage::Downloading(which, _) = stage {
                origin = Some(which);
            }
            if let Ok(mut current) = stats.lock() {
                *current = stage;
            }
        };
        let completion = if self.rollback {
            distribution::rollback_with(root, tool, setup, stop, || self.policy(), report)?
        } else {
            distribution::install_with(root, tool, setup, stop, || self.policy(), report)?
        };
        let mut done = Done {
            first: false,
            completion,
            channel: self.channel,
            revert: distribution::rollback_channel(root, tool, self.channel, stop)
                .ok()
                .flatten(),
            origin,
            summary: None,
            note: self
                .rollback
                .then_some(("已回退到更新前的版本，配置和历史会话保持不变。", false)),
        };
        if completion == Completion::AlreadyInstalled {
            done.origin = None;
        }
        if self.auto {
            // Even a completed installer must not link to a later sign-in.
            let scope = pi::Scope {
                account: self.session.account(),
                generation: self.account_generation,
            };
            let request = pi::Request::installed(tool, scope, self.generation);
            let linked = self.session.link(root, request, self.line, stop);
            let result = linked.outcome;
            done.summary = result.summary;
            let msg = if let Some(problem) = linked.problem {
                (problem.message(self.session.account().realm()), true)
            } else {
                match result.report.link {
                    Link::Linked if self.online => ("安装通过，已写入中转配置并回读核对。", false),
                    Link::Linked => (
                        "安装通过，示例配置已写入并回读一致。示例密钥无法调用模型。",
                        false,
                    ),
                    Link::Skipped(Skip::Preserve(_)) => {
                        ("安装通过，已有配置未确认归属，保持不变。", false)
                    }
                    Link::Skipped(Skip::Cancelled | Skip::AccountChanged) => {
                        ("安装通过，操作已取消或登录已变化，未继续关联。", true)
                    }
                    Link::Skipped(_) => ("已安装，请检查账号和工具配置。", true),
                    _ => ("程序已安装，配置未确认。请检查配置，无需重复安装。", true),
                }
            };
            done.first = prior.is_none()
                && completion == Completion::Installed
                && result.report.link == Link::Linked
                && !msg.1
                && done.summary.is_some_and(|s| s.has_main)
                && result.report.refresh != pi::Refresh::Failed
                && self.session.current()
                && !stop.load(Ordering::Acquire);
            done.note = Some(if result.report.refresh == pi::Refresh::Failed {
                ("程序已安装，但读取配置状态失败，请重新检查。", true)
            } else {
                msg
            });
        }
        Ok(Receipt::Completed(done))
    }
}

pub(super) struct Association {
    pub session: Installation,
    pub generation: u64,
    pub account_generation: u64,
    pub online: bool,
    pub line: Line,
}
impl Association {
    pub(super) fn run(self, root: &Path, tool: Tool, stop: &AtomicBool) -> Result<Receipt> {
        if !self.session.current() {
            return Err("账号已变化，请重新确认。");
        }
        let channel =
            distribution::active_channel(root, tool, stop)?.ok_or("请先安装并复检预览程序。")?;
        distribution::check_for(root, tool, channel, stop)?;
        let scope = pi::Scope {
            account: self.session.account(),
            generation: self.account_generation,
        };
        if let Some(summary) = self
            .session
            .follow_profile(root, tool, scope, self.line, stop)?
        {
            return Ok(Receipt::Status(
                summary,
                "已更新当前工具的中转线路并回读核对，保留密钥和型号。请重启已打开的工具。",
            ));
        }
        let result = self.session.link(
            root,
            pi::Request::installed(tool, scope, self.generation),
            self.line,
            stop,
        );
        if let Some(e) = result.problem {
            return Err(e.message(self.session.account().realm()));
        }
        let summary = result
            .outcome
            .summary
            .ok_or("配置状态未能确认，请重新检查。")?;
        let note = match result.outcome.report.link {
            Link::Linked if self.online => "已按当前账号配置并回读一致，尚未发送模型请求。",
            Link::Linked => "已核对示例账号和模型，写入后复查一致。",
            Link::Skipped(Skip::Preserve(_)) => {
                "已有配置或备份，自动关联已跳过。请预览后手动调整。"
            }
            Link::Skipped(Skip::Cancelled | Skip::AccountChanged) => {
                return Err("已取消或登录已改变。");
            }
            _ => return Err("配置未确认，请检查配置文件和备份。"),
        };
        Ok(Receipt::Status(summary, note))
    }
}
