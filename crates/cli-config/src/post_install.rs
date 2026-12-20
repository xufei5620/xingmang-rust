//! 安装收尾只处理本次点名的工具。宿主保管凭据、型号、路径和事务，
//! 这里只传递经过核验的分类、代次与操作结果。计划本身不能证明写入成功。

use xingmang_account_core::{AccountId, Realm};
use xingmang_tool_planner::Tool;

/// 在用户开始安装时取得。即使重新登录同一账号，generation 也要更新。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scope {
    pub account: AccountId,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Install {
    Installed,
    Reinstalled,
    Updated,
    /// 用户要求退回某一版，且那一版安装成功。
    RolledBack,
    /// 取消已被接受，但系统安装器最终仍完成了安装。
    CancelledAfterInstall,
    Cancelled,
    Failed,
}

impl Install {
    fn installed(self) -> bool {
        !matches!(self, Self::Cancelled | Self::Failed)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub tool: Tool,
    pub scope: Option<Scope>,
    /// 每次安装分配新的代次，绑定本次选定的安装位置及版本。
    pub install_generation: u64,
    pub outcome: Install,
}

impl Request {
    pub fn installed(tool: Tool, scope: Scope, install_generation: u64) -> Self {
        Self {
            tool,
            scope: Some(scope),
            install_generation,
            outcome: Install::Installed,
        }
    }
}

/// 由宿主在当前工具的检测队列中核验，不能将上次启动留下的结果当作终检。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Verified,
    NotInstalled,
    Cached,
    DetectionFailed,
    ConfigurationFailed,
    OwnershipPending,
    Untrusted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    Missing,
    /// 已存在、无密钥且无官方登录。Grok 安装器会生成这样的配置。
    Empty,
    Official,
    DeepSeek,
    Manual,
    CcSwitch,
    Unknown,
    Changed,
    /// 有本机归属记录，且记录与配置仍匹配。
    Managed(AccountId),
    /// 只有缓存匹配。可以显示账号归属，不能据此自动改写。
    Matched(AccountId),
    /// 仅限本机确认属于当前账号、服务地址正确且使用了内置提供方名的旧 Codex 配置。
    ShadowedCodex(AccountId),
    /// WorkBuddy 只有用户自己的模型，允许另加一条。
    WorkBuddyOther,
}

/// 只列可用分组里的候选。保留原列表顺序，名称及具体条目由宿主按 revision 保存。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Credential {
    Configured(Tool),
    ClaudeAutoNameAndGroup,
    ClaudeAutoGroup,
    ClaudeGroup,
    OtherAccountKey,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Model {
    /// 这些分类均要求型号出现在所选凭据本次可用的列表中。
    CurrentClaude,
    CurrentOther,
    /// 由 Claude 的默认型号规则选出，不取任意列表首项。
    DefaultClaude,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Choice {
    pub scope: Scope,
    pub credential: Credential,
    pub model: Option<Model>,
}

impl Choice {
    /// 先按配置窗口的规则选来源，再检查该来源的型号。型号拿不准时
    /// 交给用户确认，不能悄悄换另一把凭据。
    pub fn preferred(tool: Tool, scope: Scope, candidates: &[Self]) -> Option<Self> {
        candidates
            .iter()
            .filter(|choice| choice.scope == scope)
            .filter_map(|choice| choice.priority(tool).map(|rank| (rank, *choice)))
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, choice)| choice)
    }

    fn priority(self, tool: Tool) -> Option<u8> {
        use Credential::*;
        match (tool, self.credential) {
            (Tool::ClaudeDesktop, Configured(Tool::Claude))
            | (Tool::WorkBuddy, Configured(Tool::Codex)) => Some(0),
            (Tool::ClaudeDesktop, ClaudeAutoNameAndGroup) => Some(1),
            (Tool::ClaudeDesktop, ClaudeAutoGroup) => Some(2),
            (Tool::ClaudeDesktop, ClaudeGroup) => Some(3),
            (Tool::ClaudeDesktop, Configured(Tool::Codex))
            | (Tool::WorkBuddy, Configured(Tool::Claude)) => Some(4),
            (Tool::ClaudeDesktop | Tool::WorkBuddy, Configured(Tool::Grok)) => Some(5),
            (_, Configured(_)) => None,
            (Tool::ClaudeDesktop | Tool::WorkBuddy, _) => Some(6),
            _ => None,
        }
    }

    fn model_fits(self, tool: Tool) -> bool {
        let configured = matches!(self.credential, Credential::Configured(_));
        match (tool, self.model) {
            (Tool::ClaudeDesktop, Some(Model::DefaultClaude)) => true,
            (Tool::ClaudeDesktop | Tool::WorkBuddy, Some(Model::CurrentClaude))
            | (Tool::WorkBuddy, Some(Model::CurrentOther)) => configured,
            _ => false,
        }
    }
}

/// 所有字段来自宿主，不能从界面反序列化。运行状态覆盖共享配置的两个入口。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub tool: Tool,
    pub scope: Option<Scope>,
    pub site: Realm,
    pub install_generation: u64,
    pub status: Status,
    pub source: Source,
    pub official_selected: bool,
    pub running: bool,
    pub cancelled: bool,
    /// 配置、线路、候选凭据或型号变动时递增。用于防止两次检测之间被替换。
    pub revision: u64,
    /// 外接客户端必须明确证明从未写过星芒配置。
    pub pristine: bool,
    pub choice: Option<Choice>,
}

impl Snapshot {
    /// 仅用于已完成可信检测且未运行的安装。外接客户端还要补充 pristine 和 choice。
    pub fn fresh(tool: Tool, scope: Scope, install_generation: u64, source: Source) -> Self {
        Self {
            tool,
            scope: Some(scope),
            site: scope.account.realm(),
            install_generation,
            status: Status::Verified,
            source,
            official_selected: false,
            running: false,
            cancelled: false,
            revision: 0,
            pristine: false,
            choice: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    /// 只向当前工具同步，保留能用的原型号。
    Managed,
    RepairCodex,
    /// 按需使用 Gemini 分组，不加入普通命令行工具的批量同步。
    Antigravity,
    ClaudeDesktop(Choice),
    /// 仅追加受管模型，保留已有条目。
    WorkBuddy(Choice),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Target {
    /// 用户点的入口，终检和刷新仍按它执行。
    pub tool: Tool,
    /// 唯一允许写入的配置。借用另一工具的凭据不授权写那一工具。
    pub profile: Tool,
    pub mode: Mode,
    pub scope: Scope,
    pub install_generation: u64,
    pub revision: u64,
    pub source: Source,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Skip {
    InstallFailed,
    Cancelled,
    SignedOut,
    AccountChanged,
    WrongTool,
    InstallChanged,
    Unverified(Status),
    Running,
    Preserve(Source),
    NotPristine,
    NoCredential,
    NoModel,
    SnapshotChanged,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Configure(Target),
    Skip(Skip),
}

fn check_scope(request: Request, snapshot: Snapshot) -> Result<Scope, Skip> {
    if snapshot.tool != request.tool {
        return Err(Skip::WrongTool);
    }
    if snapshot.install_generation != request.install_generation {
        return Err(Skip::InstallChanged);
    }
    if snapshot.cancelled {
        return Err(Skip::Cancelled);
    }
    let scope = request.scope.ok_or(Skip::SignedOut)?;
    if snapshot.scope != Some(scope) || snapshot.site != scope.account.realm() {
        return Err(Skip::AccountChanged);
    }
    if snapshot.status != Status::Verified {
        return Err(Skip::Unverified(snapshot.status));
    }
    if snapshot.official_selected {
        return Err(Skip::Preserve(Source::Official));
    }
    Ok(scope)
}

fn external_mode(snapshot: Snapshot, scope: Scope) -> Result<Mode, Skip> {
    match (snapshot.tool, snapshot.source) {
        (_, Source::Missing) | (Tool::WorkBuddy, Source::WorkBuddyOther) => {}
        (_, source) => return Err(Skip::Preserve(source)),
    }
    if !snapshot.pristine {
        return Err(Skip::NotPristine);
    }
    let choice = snapshot.choice.ok_or(Skip::NoCredential)?;
    if choice.scope != scope {
        return Err(Skip::AccountChanged);
    }
    if choice.priority(snapshot.tool).is_none() {
        return Err(Skip::NoCredential);
    }
    if !choice.model_fits(snapshot.tool) {
        return Err(Skip::NoModel);
    }
    Ok(if snapshot.tool == Tool::WorkBuddy {
        Mode::WorkBuddy(choice)
    } else {
        Mode::ClaudeDesktop(choice)
    })
}

fn resolve_target(request: Request, snapshot: Snapshot) -> Result<Target, Skip> {
    match request.outcome {
        Install::Cancelled | Install::CancelledAfterInstall => return Err(Skip::Cancelled),
        Install::Failed => return Err(Skip::InstallFailed),
        Install::Installed | Install::Reinstalled | Install::Updated | Install::RolledBack => {}
    }
    let scope = check_scope(request, snapshot)?;
    let tool = request.tool;
    if snapshot.running && tool != Tool::WorkBuddy {
        return Err(Skip::Running);
    }
    let profile = match tool {
        Tool::CodexDesktop => Tool::Codex,
        Tool::AntigravityDesktop => Tool::AntigravityCli,
        Tool::Claude
        | Tool::Codex
        | Tool::Grok
        | Tool::AntigravityCli
        | Tool::ClaudeDesktop
        | Tool::WorkBuddy => tool,
    };
    // 装完调用的是 login 模式，归属已核实的受管配置照常同步。
    // 不能把“缓存匹配”放宽成“已确认归属”，旧版 Codex 修复是唯一例外。
    let mode = match (profile, snapshot.source) {
        (Tool::ClaudeDesktop | Tool::WorkBuddy, _) => external_mode(snapshot, scope)?,
        (Tool::Codex, Source::ShadowedCodex(owner)) if owner == scope.account => Mode::RepairCodex,
        (Tool::Grok, Source::Empty) => Mode::Managed,
        (_, source) if source == Source::Missing || source == Source::Managed(scope.account) => {
            if profile == Tool::AntigravityCli {
                Mode::Antigravity
            } else {
                Mode::Managed
            }
        }
        (_, source) => return Err(Skip::Preserve(source)),
    };
    Ok(Target {
        tool,
        profile,
        mode,
        scope,
        install_generation: request.install_generation,
        revision: snapshot.revision,
        source: snapshot.source,
    })
}

/// 仅用于预览。写入必须通过 finish 对队列内的最新状态再作判断。
#[must_use]
pub fn plan(request: Request, snapshot: Snapshot) -> Decision {
    match resolve_target(request, snapshot) {
        Ok(target) => Decision::Configure(target),
        Err(reason) => Decision::Skip(reason),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReadBack {
    pub snapshot: Snapshot,
    pub has_key: bool,
    pub relay_matches: bool,
    pub has_model: bool,
    /// 含工具特有的复核。Codex 的提供方必须实际生效，外接客户端须通过自检。
    pub ready: bool,
}

impl ReadBack {
    fn verified(self, request: Request, target: Target) -> bool {
        check_scope(request, self.snapshot).is_ok_and(|scope| {
            self.snapshot.revision >= target.revision
                && self.snapshot.source == Source::Managed(scope.account)
                && self.has_key
                && self.relay_matches
                && self.has_model
                && self.ready
        })
    }
}

/// 宿主在同一个配置事务里终检和写入。write 在实际提交点还要比对 scope、
/// install_generation、revision 及原配置，任一变化即放弃。返回值不得包含凭据。
pub trait Host {
    fn recheck(&mut self, target: Target) -> Option<Snapshot>;
    fn write(&mut self, target: Target) -> bool;
    /// 绕过缓存读回实际写入的配置，逐项核验本次选择的凭据、服务地址及型号。
    fn read_back(&mut self, target: Target) -> Option<ReadBack>;
    /// 使旧检测结果失效，刷新工具卡片和最近使用记录。
    fn force_refresh(&mut self, tool: Tool) -> bool;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Link {
    Linked,
    Skipped(Skip),
    RecheckFailed,
    WriteFailed,
    VerificationFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refresh {
    Complete,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Report {
    pub installed: bool,
    pub link: Link,
    pub refresh: Refresh,
    tool: Tool,
    outcome: Install,
}

impl Report {
    pub fn linked(&self) -> bool {
        self.link == Link::Linked
    }

    pub fn message(&self) -> &'static str {
        match self.outcome {
            Install::Failed => "安装未完成。",
            Install::Cancelled => "已取消安装。",
            _ if self.refresh == Refresh::Failed => {
                "已安装，但检测未完成。请重新检测，无需再次安装。"
            }
            _ if matches!(
                self.link,
                Link::RecheckFailed | Link::WriteFailed | Link::VerificationFailed
            ) =>
            {
                "已安装，账号关联未确认。请检查工具配置。"
            }
            Install::Reinstalled => "已重新安装。",
            Install::Updated => "已更新。",
            Install::RolledBack => "已退回所选版本。",
            Install::Installed if self.linked() => "已安装，并已关联您的账号。",
            Install::Installed
                if matches!(self.link, Link::Skipped(Skip::NoCredential | Skip::NoModel)) =>
            {
                "已安装，请点击「确认连接」以使用当前账号。"
            }
            Install::Installed | Install::CancelledAfterInstall => "已安装。",
        }
    }

    /// 重试检测不重放安装、取密钥或配置写入。
    pub fn retry_refresh(&mut self, host: &mut impl Host) -> Refresh {
        if self.refresh == Refresh::Failed && host.force_refresh(self.tool) {
            self.refresh = Refresh::Complete;
        }
        self.refresh
    }
}

fn associate(request: Request, snapshot: Snapshot, host: &mut impl Host) -> Link {
    let target = match resolve_target(request, snapshot) {
        Ok(target) => target,
        Err(reason) => return Link::Skipped(reason),
    };
    let Some(latest) = host.recheck(target) else {
        return Link::RecheckFailed;
    };
    match resolve_target(request, latest) {
        Err(reason) => return Link::Skipped(reason),
        Ok(updated) if updated != target => return Link::Skipped(Skip::SnapshotChanged),
        Ok(_) => {}
    }
    if !host.write(target) {
        return Link::WriteFailed;
    }
    if host
        .read_back(target)
        .is_some_and(|result| result.verified(request, target))
    {
        Link::Linked
    } else {
        Link::VerificationFailed
    }
}

/// 作为安装任务的最后一步调用，所有分支汇合后再强制刷新一次。
/// 安装结果、关联结果、刷新结果相互独立，后两项失败不能触发再次安装。
#[must_use]
pub fn finish(request: Request, snapshot: Snapshot, host: &mut impl Host) -> Report {
    let link = associate(request, snapshot, host);
    let refresh = if host.force_refresh(request.tool) {
        Refresh::Complete
    } else {
        Refresh::Failed
    };
    Report {
        installed: request.outcome.installed(),
        link,
        refresh,
        tool: request.tool,
        outcome: request.outcome,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> Scope {
        Scope {
            account: AccountId::new(Realm::Xingmang, 7).unwrap(),
            generation: 11,
        }
    }

    fn example(tool: Tool) -> (Request, Snapshot) {
        (
            Request::installed(tool, scope(), 2),
            Snapshot::fresh(tool, scope(), 2, Source::Missing),
        )
    }

    fn choice(credential: Credential, model: Model) -> Choice {
        Choice {
            scope: scope(),
            credential,
            model: Some(model),
        }
    }

    fn configured(tool: Tool) -> Choice {
        let model = if tool == Tool::Claude {
            Model::CurrentClaude
        } else {
            Model::CurrentOther
        };
        choice(Credential::Configured(tool), model)
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Call {
        Recheck(Tool),
        Write(Tool),
        ReadBack(Tool),
        Refresh(Tool),
    }

    struct Fixture {
        latest: Option<Snapshot>,
        write_ok: bool,
        read: Option<ReadBack>,
        refresh_ok: bool,
        calls: Vec<Call>,
    }

    impl Fixture {
        fn new(snapshot: Snapshot) -> Self {
            Self {
                latest: Some(snapshot),
                write_ok: true,
                read: Some(ReadBack {
                    snapshot: Snapshot {
                        source: Source::Managed(scope().account),
                        revision: snapshot.revision + 1,
                        pristine: false,
                        ..snapshot
                    },
                    has_key: true,
                    relay_matches: true,
                    has_model: true,
                    ready: true,
                }),
                refresh_ok: true,
                calls: Vec::new(),
            }
        }
    }

    impl Host for Fixture {
        fn recheck(&mut self, target: Target) -> Option<Snapshot> {
            self.calls.push(Call::Recheck(target.tool));
            self.latest
        }

        fn write(&mut self, target: Target) -> bool {
            self.calls.push(Call::Write(target.profile));
            self.write_ok
        }

        fn read_back(&mut self, target: Target) -> Option<ReadBack> {
            self.calls.push(Call::ReadBack(target.profile));
            self.read
        }

        fn force_refresh(&mut self, tool: Tool) -> bool {
            self.calls.push(Call::Refresh(tool));
            self.refresh_ok
        }
    }

    #[test]
    fn each_install_writes_only_its_own_profile_then_verifies_and_refreshes() {
        use Call::*;
        use Tool::*;
        for (tool, profile, mode) in [
            (Claude, Claude, Mode::Managed),
            (Grok, Grok, Mode::Managed),
            (Codex, Codex, Mode::Managed),
            (CodexDesktop, Codex, Mode::Managed),
            (AntigravityCli, AntigravityCli, Mode::Antigravity),
            (AntigravityDesktop, AntigravityCli, Mode::Antigravity),
            (
                ClaudeDesktop,
                ClaudeDesktop,
                Mode::ClaudeDesktop(configured(Claude)),
            ),
            (WorkBuddy, WorkBuddy, Mode::WorkBuddy(configured(Codex))),
        ] {
            let (request, mut snapshot) = example(tool);
            if let Mode::ClaudeDesktop(choice) | Mode::WorkBuddy(choice) = mode {
                snapshot.pristine = true;
                snapshot.choice = Some(choice);
            }
            let Decision::Configure(target) = plan(request, snapshot) else {
                panic!()
            };
            assert_eq!(
                (target.tool, target.profile, target.mode),
                (tool, profile, mode)
            );
            let mut host = Fixture::new(snapshot);
            let report = finish(request, snapshot, &mut host);
            assert!(report.installed && report.linked());
            assert!(report.message().contains("已关联"));
            assert_eq!(
                host.calls,
                [
                    Recheck(tool),
                    Write(profile),
                    ReadBack(profile),
                    Refresh(tool)
                ]
            );
        }
    }

    #[test]
    fn cancelled_or_unfinished_install_never_links_even_when_detection_finds_a_tool() {
        let (mut request, snapshot) = example(Tool::Claude);
        for outcome in [
            Install::CancelledAfterInstall,
            Install::Cancelled,
            Install::Failed,
        ] {
            request.outcome = outcome;
            let mut host = Fixture::new(snapshot);
            let report = finish(request, snapshot, &mut host);
            assert_eq!(report.installed, outcome == Install::CancelledAfterInstall);
            assert!(!report.linked());
            assert_eq!(host.calls, [Call::Refresh(Tool::Claude)]);
        }
        request.outcome = Install::Installed;
        request.scope = None;
        assert_eq!(plan(request, snapshot), Decision::Skip(Skip::SignedOut));
    }

    #[test]
    fn reinstall_respects_ownership_official_login_and_only_the_grok_empty_file_exception() {
        let alien = AccountId::new(Realm::Legacy, 7).unwrap();
        for tool in [
            Tool::Claude,
            Tool::Codex,
            Tool::CodexDesktop,
            Tool::Grok,
            Tool::AntigravityCli,
        ] {
            let (mut request, mut snapshot) = example(tool);
            request.outcome = Install::Reinstalled;
            for source in [
                Source::Official,
                Source::DeepSeek,
                Source::Manual,
                Source::Changed,
                Source::CcSwitch,
                Source::Unknown,
                Source::Managed(alien),
                Source::Matched(scope().account),
                Source::ShadowedCodex(alien),
            ] {
                snapshot.source = source;
                assert_eq!(
                    plan(request, snapshot),
                    Decision::Skip(Skip::Preserve(source))
                );
            }
            snapshot.source = Source::Empty;
            assert_eq!(
                matches!(plan(request, snapshot), Decision::Configure(_)),
                tool == Tool::Grok
            );
            snapshot.source = Source::ShadowedCodex(scope().account);
            assert_eq!(
                matches!(
                    plan(request, snapshot),
                    Decision::Configure(Target {
                        mode: Mode::RepairCodex,
                        ..
                    })
                ),
                matches!(tool, Tool::Codex | Tool::CodexDesktop)
            );
            snapshot.source = Source::Managed(scope().account);
            assert!(matches!(plan(request, snapshot), Decision::Configure(_)));
            snapshot.official_selected = true;
            assert_eq!(
                plan(request, snapshot),
                Decision::Skip(Skip::Preserve(Source::Official))
            );
        }
    }

    #[test]
    fn recheck_rejects_stale_installs_session_changes_and_concurrent_edits() {
        let (request, snapshot) = example(Tool::CodexDesktop);
        let other = |realm, id| {
            Some(Scope {
                account: AccountId::new(realm, id).unwrap(),
                ..scope()
            })
        };
        for latest in [
            Snapshot {
                scope: None,
                ..snapshot
            },
            Snapshot {
                scope: other(Realm::Legacy, 7),
                ..snapshot
            },
            Snapshot {
                scope: other(Realm::Xingmang, 8),
                ..snapshot
            },
            Snapshot {
                scope: Some(Scope {
                    generation: 12,
                    ..scope()
                }),
                ..snapshot
            },
            Snapshot {
                site: Realm::Legacy,
                ..snapshot
            },
            Snapshot {
                install_generation: 3,
                ..snapshot
            },
            Snapshot {
                tool: Tool::Codex,
                ..snapshot
            },
            Snapshot {
                running: true,
                ..snapshot
            },
            Snapshot {
                cancelled: true,
                ..snapshot
            },
            Snapshot {
                revision: 1,
                ..snapshot
            },
            Snapshot {
                source: Source::Managed(scope().account),
                ..snapshot
            },
            Snapshot {
                source: Source::Manual,
                ..snapshot
            },
            Snapshot {
                official_selected: true,
                ..snapshot
            },
        ] {
            let mut host = Fixture::new(snapshot);
            host.latest = Some(latest);
            let report = finish(request, snapshot, &mut host);
            assert!(report.installed && !report.linked());
            assert_eq!(
                host.calls,
                [Call::Recheck(request.tool), Call::Refresh(request.tool)]
            );
        }
        for status in [
            Status::NotInstalled,
            Status::Cached,
            Status::DetectionFailed,
            Status::ConfigurationFailed,
            Status::OwnershipPending,
            Status::Untrusted,
        ] {
            let unverified = Snapshot { status, ..snapshot };
            assert_eq!(
                plan(request, unverified),
                Decision::Skip(Skip::Unverified(status))
            );
        }
    }

    #[test]
    fn external_clients_require_a_safe_default_and_pristine_state() {
        use Credential::*;
        let claude = configured(Tool::Claude);
        let codex = configured(Tool::Codex);
        let exact = choice(ClaudeAutoNameAndGroup, Model::DefaultClaude);
        let group = choice(ClaudeAutoGroup, Model::DefaultClaude);
        let candidates = [
            codex,
            choice(ClaudeGroup, Model::DefaultClaude),
            group,
            exact,
            claude,
        ];
        let (request, mut snapshot) = example(Tool::ClaudeDesktop);
        assert_eq!(
            Choice::preferred(request.tool, scope(), &candidates),
            Some(claude)
        );
        assert_eq!(
            Choice::preferred(request.tool, scope(), &candidates[..4]),
            Some(exact)
        );
        assert_eq!(
            Choice::preferred(request.tool, scope(), &candidates[..3]),
            Some(group)
        );
        assert_eq!(
            Choice::preferred(Tool::WorkBuddy, scope(), &candidates),
            Some(codex)
        );
        assert_eq!(plan(request, snapshot), Decision::Skip(Skip::NotPristine));
        snapshot.pristine = true;
        assert_eq!(plan(request, snapshot), Decision::Skip(Skip::NoCredential));
        snapshot.choice = Some(codex);
        assert_eq!(plan(request, snapshot), Decision::Skip(Skip::NoModel));
        snapshot.choice = Some(exact);
        snapshot.running = true;
        assert_eq!(plan(request, snapshot), Decision::Skip(Skip::Running));

        let (request, mut snapshot) = example(Tool::WorkBuddy);
        snapshot.pristine = true;
        snapshot.running = true;
        snapshot.source = Source::WorkBuddyOther;
        snapshot.choice = Some(exact);
        assert_eq!(plan(request, snapshot), Decision::Skip(Skip::NoModel));
        snapshot.choice = Some(codex);
        assert!(matches!(plan(request, snapshot), Decision::Configure(_)));
        let mut host = Fixture::new(snapshot);
        host.latest = Some(Snapshot {
            choice: Some(claude),
            ..snapshot
        });
        let report = finish(request, snapshot, &mut host);
        assert_eq!(report.link, Link::Skipped(Skip::SnapshotChanged));
        snapshot.source = Source::Managed(scope().account);
        assert!(matches!(plan(request, snapshot), Decision::Skip(_)));
    }

    #[test]
    fn every_read_back_condition_is_required_for_a_linked_message() {
        let (request, mut snapshot) = example(Tool::Codex);
        snapshot.revision = 2;
        let good = Fixture::new(snapshot).read.unwrap();
        for invalid in [
            None,
            Some(ReadBack {
                has_key: false,
                ..good
            }),
            Some(ReadBack {
                relay_matches: false,
                ..good
            }),
            Some(ReadBack {
                has_model: false,
                ..good
            }),
            Some(ReadBack {
                ready: false,
                ..good
            }),
            Some(ReadBack { snapshot, ..good }),
            Some(ReadBack {
                snapshot: Snapshot {
                    revision: 1,
                    ..good.snapshot
                },
                ..good
            }),
            Some(ReadBack {
                snapshot: Snapshot {
                    scope: None,
                    ..good.snapshot
                },
                ..good
            }),
            Some(ReadBack {
                snapshot: Snapshot {
                    status: Status::Cached,
                    ..good.snapshot
                },
                ..good
            }),
            Some(ReadBack {
                snapshot: Snapshot {
                    source: Source::Matched(scope().account),
                    ..good.snapshot
                },
                ..good
            }),
        ] {
            let mut host = Fixture::new(snapshot);
            host.read = invalid;
            let report = finish(request, snapshot, &mut host);
            assert!(report.installed);
            assert_eq!(report.link, Link::VerificationFailed);
            assert!(!report.message().contains("已关联"));
            assert_eq!(host.calls.last(), Some(&Call::Refresh(request.tool)));
        }
    }

    #[test]
    fn a_failed_final_scan_only_retries_the_scan_even_after_write_failure() {
        let (request, snapshot) = example(Tool::Grok);
        for expected in [Link::RecheckFailed, Link::WriteFailed, Link::Linked] {
            let mut host = Fixture::new(snapshot);
            if expected == Link::RecheckFailed {
                host.latest = None;
            }
            host.write_ok = expected != Link::WriteFailed;
            host.refresh_ok = false;
            let mut report = finish(request, snapshot, &mut host);
            assert!(report.installed);
            assert_eq!((report.link, report.refresh), (expected, Refresh::Failed));
            assert!(report.message().contains("重新检测"));
            let count = host.calls.len();
            assert_eq!(report.retry_refresh(&mut host), Refresh::Failed);
            host.refresh_ok = true;
            assert_eq!(report.retry_refresh(&mut host), Refresh::Complete);
            assert_eq!(report.retry_refresh(&mut host), Refresh::Complete);
            assert_eq!(&host.calls[count..], &[Call::Refresh(Tool::Grok); 2]);
            assert_eq!(report.link, expected);
        }
    }
}
