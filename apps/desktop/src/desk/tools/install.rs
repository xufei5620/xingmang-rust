//! An installation is bound to the session at confirmation. The account
//! transport issues a ticket; only object storage sees its scoped URL.
use super::*;
use distribution::{BucketAccess, Channel, Order, Origin, Setup, tickets};
use profiles::{
    auto_apply::{self, Material},
    post_install::{self as pi, Link, Skip},
};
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
    pub previous: Option<Channel>,
}

pub(super) struct Done {
    pub completion: Completion,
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
            bucket: self.online.then_some(&broker as &dyn BucketAccess),
            switch_version: self.previous.is_some(),
        };
        let completion = distribution::install_with(
            root,
            tool,
            setup,
            stop,
            || self.policy(),
            |stage| {
                if let Stage::Downloading(which, _) = stage {
                    origin = Some(which);
                }
                if let Ok(mut current) = stats.lock() {
                    *current = stage;
                }
            },
        )?;
        let mut done = Done {
            completion,
            origin,
            summary: None,
            note: None,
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
            let result = auto_apply::sync(
                root,
                request,
                self.line,
                || self.session.current(),
                stop,
                || self.material(tool),
            );
            done.summary = result.summary;
            let msg = match result.report.link {
                Link::Linked if self.online => ("安装通过，已写入中转配置并回读核对。", false),
                Link::Linked => (
                    "安装通过，示例配置已写入并回读一致。示例密钥无法调用模型。",
                    false,
                ),
                Link::Skipped(Skip::Preserve(_)) => ("安装通过，已有配置保持不变。", false),
                Link::Skipped(Skip::Cancelled | Skip::AccountChanged) => {
                    ("安装通过，操作已取消或登录已变化，未继续关联。", true)
                }
                Link::Skipped(_) => ("已安装，请检查账号和工具配置。", true),
                _ => ("程序已安装，配置未确认。请检查配置，无需重复安装。", true),
            };
            done.note = Some(if result.report.refresh == pi::Refresh::Failed {
                ("程序已安装，但读取配置状态失败，请重新检查。", true)
            } else {
                msg
            });
        }
        Ok(Receipt::Completed(done))
    }

    fn material(&self, tool: Tool) -> Result<Material> {
        if !self.session.current() {
            return Err("账号已变化。");
        }
        if self.online {
            return Err("当前开发包尚未启用真实密钥的自动签发。");
        }
        // An offline practice identity only gets the synthetic credential.
        Ok(Material {
            key: Zeroizing::new(TRIAL.into()),
            model: Some(profiles::default_model(tool)?.to_owned()),
        })
    }
}
