//! CLI 选版与更新记录。宿主提供当前平台、安装方式已核准的包和实测安装状态。
//! 推荐表、版本提示与历史都不能给下载清单增加条目。切换策略或确认后须重新解析。

use crate::{ExactVersion, Tool, policy::npm_cli};
use serde_json::{Value, json};
use std::cmp::Ordering;

pub const REVERT_WINDOW_MS: u64 = 14 * 24 * 60 * 60 * 1000;
pub const MAX_HISTORY_BYTES: usize = 8 * 1024;

struct Release {
    tool: Tool,
    key: &'static str,
    version: &'static str,
    note: &'static str,
}

// 与 cli-verified-versions.ts 同步。这里只保留在用的三种 CLI。
const RELEASES: &[Release] = &[
    Release {
        tool: Tool::Claude,
        key: "claude",
        version: "2.1.347",
        note: "已改善网络不稳定时长对话无法继续的问题，回复中断时的提示也更清楚",
    },
    Release {
        tool: Tool::Codex,
        key: "codex",
        version: "0.177.4",
        note: "新增 GPT-6.3 Astra 型号，可选用「持续」推理强度处理长时间运行的任务",
    },
    Release {
        tool: Tool::Grok,
        key: "grok",
        version: "1.0.112",
        note: "出图和生成标题使用当前账号",
    },
];

fn release(tool: Tool) -> Option<&'static Release> {
    RELEASES.iter().find(|entry| entry.tool == tool)
}

/// 只供展示和比较使用。安装参数和历史绝不从一整行输出中提取。
fn displayed(line: &str) -> Option<&str> {
    line.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '-' | '+' | '_'))
        .map(|s| s.strip_prefix('v').unwrap_or(s))
        .find(|s| ExactVersion::parse(s).is_some())
}

// 数字串按数值排列，避免固定宽度整数溢出。仅处理已校验的 ASCII 精确版本。
fn tokens(mut text: &str) -> impl Iterator<Item = (u8, usize, &str)> {
    std::iter::from_fn(move || {
        let first = *text.as_bytes().first()?;
        if !first.is_ascii_digit() {
            text = &text[1..];
            return Some((first, 0, ""));
        }
        let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
        let number = text[..text.len() - rest.len()].trim_start_matches('0');
        text = rest;
        Some((b'0', number.len(), number))
    })
}

fn compare(left: &str, right: &str) -> Ordering {
    fn parts(value: &str) -> (&str, Option<&str>) {
        let value = value.split_once('+').map_or(value, |(v, _)| v);
        value
            .split_once('-')
            .map_or((value, None), |(v, p)| (v, Some(p)))
    }
    let (a, pre_a) = parts(left);
    let (b, pre_b) = parts(right);
    tokens(a).cmp(tokens(b)).then_with(|| match (pre_a, pre_b) {
        (Some(a), Some(b)) => tokens(a).cmp(tokens(b)),
        _ => pre_a.is_none().cmp(&pre_b.is_none()),
    })
}

// 现有故障区间均适用于全部站点，含首个故障版，不含首个修复版。
fn issue(tool: Tool, version: &str) -> Option<&'static str> {
    let affected = |start, end| !compare(version, start).is_lt() && compare(version, end).is_lt();
    match tool {
        Tool::Claude if affected("2.1.265", "2.1.268") || affected("2.1.275", "2.1.277") => {
            Some("该版本每次提问均会失败，请更换为推荐版本")
        }
        Tool::Claude if affected("2.1.304", "2.1.305") => {
            Some("该版本在部分情况下每次提问均会失败，请更换为推荐版本")
        }
        Tool::Codex if affected("0.155.0", "0.155.1") => {
            Some("该版本提问时经常被拒绝，请更换为推荐版本")
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChoiceSource {
    Requested,
    Recommended,
    Latest,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResolveError {
    UnsupportedTool,
    InvalidVersion,
    Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Choice {
    pub version: ExactVersion,
    pub source: ChoiceSource,
}

impl Choice {
    /// 目标相对已装版本的方向。Less 须先确认降级，Equal 只算重装。
    /// 退回上次更新前的版本、替换官方安装器版另须始终确认。
    pub fn direction(&self, installed: Option<&str>) -> Option<Ordering> {
        Some(compare(self.version.as_str(), displayed(installed?)?))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Advice {
    pub recommended_version: Option<&'static str>,
    pub blocked_reason: Option<&'static str>,
    pub pinned: bool,
    pub on_recommended: bool,
    pub recommended_is_newer: bool,
    pub recommended_note: Option<&'static str>,
    /// 可切换到推荐版，既可能升级也可能降级。与历史回退分开。
    pub rollback_available: bool,
    /// 只在确有更高且可用的版本时提供，仍须遵守安装来源限制。
    pub update_target: Option<ExactVersion>,
}

#[derive(Clone, Copy, Debug)]
pub struct Catalog<'a> {
    tool: Tool,
    available: &'a [&'a str],
    latest: Option<&'a str>,
}

impl<'a> Catalog<'a> {
    /// available 只取宿主核验的清单。latest 由宿主独立确认，未知时传 None。
    /// 不能把清单中最大的版本当作上游最新发布，或从界面、历史反推清单。
    pub fn new(tool: Tool, available: &'a [&'a str], latest: Option<&'a str>) -> Self {
        Self {
            tool,
            available,
            latest,
        }
    }

    pub fn resolve(
        &self,
        requested: Option<&str>,
        always_latest: bool,
    ) -> Result<Choice, ResolveError> {
        if !npm_cli(self.tool) {
            return Err(ResolveError::UnsupportedTool);
        }
        let (raw, source) = if let Some(raw) = requested {
            (raw, ChoiceSource::Requested)
        } else if let Some(pin) = release(self.tool).filter(|_| !always_latest) {
            (pin.version, ChoiceSource::Recommended)
        } else {
            (
                self.latest.ok_or(ResolveError::Unavailable)?,
                ChoiceSource::Latest,
            )
        };
        let version = ExactVersion::parse(raw).ok_or(ResolveError::InvalidVersion)?;
        if !self.available.contains(&raw) {
            return Err(ResolveError::Unavailable);
        }
        Ok(Choice { version, source })
    }

    pub fn advice(&self, installed: Option<&str>, always_latest: bool) -> Advice {
        let current = installed.and_then(displayed);
        let pin = release(self.tool);
        let recommended_version = pin.map(|p| p.version);
        let blocked_reason = current.and_then(|v| issue(self.tool, v));
        let pinned = pin.is_some() && !always_latest;
        let direction = recommended_version.zip(current).map(|(v, c)| compare(v, c));
        let recommended_is_newer = direction == Some(Ordering::Greater);
        let on_recommended = direction == Some(Ordering::Equal);
        let rollback_available = (pinned || blocked_reason.is_some())
            && direction.is_some()
            && !on_recommended
            && recommended_version.is_some_and(|v| self.available.contains(&v));
        let update_target = current.and_then(|v| {
            let requested = blocked_reason.and(recommended_version);
            let target = self.resolve(requested, always_latest).ok()?.version;
            compare(target.as_str(), v).is_gt().then_some(target)
        });
        Advice {
            recommended_version,
            blocked_reason,
            pinned,
            on_recommended,
            recommended_is_newer,
            recommended_note: pin
                .filter(|_| pinned && recommended_is_newer && rollback_available)
                .map(|p| p.note),
            rollback_available,
            update_target,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstallOrigin {
    Managed,
    Npm,
    Native {
        can_uninstall: bool,
    },
    Path,
    /// 原版未提供 installSource 字段。已知是外部来源但无法识别时用 Path。
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstallAction {
    InApp,
    ConfirmSwitch,
    OriginalChannel(&'static str),
}

impl InstallOrigin {
    /// 已安装时先判断入口。ConfirmSwitch 只能走确认后先卸再装的专用流程。
    pub fn action(self, tool: Tool) -> InstallAction {
        match self {
            Self::Native {
                can_uninstall: true,
            } if tool == Tool::Claude => InstallAction::ConfirmSwitch,
            Self::Native { .. } => {
                InstallAction::OriginalChannel("该版本由官方安装器管理，请用它自己的方式更新")
            }
            Self::Path => {
                InstallAction::OriginalChannel("此版本并非由星芒安装，如需更新请使用原安装方式")
            }
            Self::Managed | Self::Npm | Self::Unknown => InstallAction::InApp,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Record {
    tool: Tool,
    from: ExactVersion,
    to: ExactVersion,
    at: u64,
}

impl Record {
    fn new(tool: Tool, from: &str, to: &str, at: u64) -> Option<Self> {
        // 时间与原版 JS 安全整数兼容。限制版本长度使三条记录编码后仍小于 8 KiB。
        if from == to
            || from.len() > 1024
            || to.len() > 1024
            || !(1..=9_007_199_254_740_991).contains(&at)
        {
            return None;
        }
        Some(Self {
            tool,
            from: ExactVersion::parse(from)?,
            to: ExactVersion::parse(to)?,
            at,
        })
    }

    fn live(&self, now_ms: u64) -> bool {
        now_ms
            .checked_sub(self.at)
            .is_some_and(|age| age <= REVERT_WINDOW_MS)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct History(Vec<Record>);

impl History {
    /// 兼容 cli-update-history.json v1。文件损坏时返回空历史，单项损坏只丢该项。
    pub fn parse(bytes: &[u8]) -> Self {
        if bytes.len() > MAX_HISTORY_BYTES {
            return Self::default();
        }
        let Ok(data) = serde_json::from_slice::<Value>(bytes) else {
            return Self::default();
        };
        if data["version"].as_u64() != Some(1) {
            return Self::default();
        }
        let rows = RELEASES.iter().filter_map(|entry| {
            let row = &data["tools"][entry.key];
            Record::new(
                entry.tool,
                row["from"].as_str()?,
                row["to"].as_str()?,
                row["at"].as_u64()?,
            )
        });
        Self(rows.collect())
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut data = json!({"version": 1, "tools": {}});
        for row in &self.0 {
            if let Some(entry) = release(row.tool) {
                data["tools"][entry.key] = json!({
                    "from": row.from.as_str(), "to": row.to.as_str(), "at": row.at
                });
            }
        }
        let mut encoded = data.to_string().into_bytes();
        encoded.push(b'\n');
        encoded
    }

    /// 只在安装并复检成功后调用，两边都取实际版本。显式降版不建立反向回退。
    /// 同版重装不刷新旧记录的期限。返回 true 时宿主才需保存。
    pub fn record(
        &mut self,
        tool: Tool,
        from: Option<&str>,
        to: Option<&str>,
        requested: bool,
        now_ms: u64,
    ) -> bool {
        let Some(row) = from
            .zip(to)
            .and_then(|(a, b)| Record::new(tool, a, b, now_ms))
        else {
            return false;
        };
        if release(tool).is_none()
            || (requested && !compare(row.to.as_str(), row.from.as_str()).is_gt())
        {
            return false;
        }
        self.0.retain(|old| old.tool != tool && old.live(now_ms));
        self.0.push(row);
        true
    }

    /// 完成卸载后可清除该工具旧记录，避免以后首次安装相同版本时误用。
    pub fn forget(&mut self, tool: Tool) -> bool {
        let len = self.0.len();
        self.0.retain(|row| row.tool != tool);
        self.0.len() != len
    }

    /// 历史只控制菜单建议。确认后须重新核对本机实装版本、来源、时间和可用包。
    pub fn revert(
        &self,
        catalog: &Catalog<'_>,
        installed: Option<&str>,
        origin: InstallOrigin,
        now_ms: u64,
    ) -> Option<&str> {
        let row = self.0.iter().find(|row| row.tool == catalog.tool)?;
        let previous = row.from.as_str();
        (origin.action(row.tool) == InstallAction::InApp
            && installed?.trim() == row.to.as_str()
            && row.live(now_ms)
            && issue(row.tool, previous).is_none()
            && catalog.available.contains(&previous))
        .then_some(previous)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_790_000_000_000;
    const CLAUDE: &[&str] = &["2.1.347", "2.1.353"];

    #[test]
    fn requests_are_exact_and_no_policy_expands_the_platform_manifest() {
        let catalog = Catalog::new(Tool::Claude, CLAUDE, Some("2.1.353"));
        for (request, latest, expected, source) in [
            (None, false, "2.1.347", ChoiceSource::Recommended),
            (None, true, "2.1.353", ChoiceSource::Latest),
            (Some("2.1.347"), true, "2.1.347", ChoiceSource::Requested),
            (Some("2.1.353"), false, "2.1.353", ChoiceSource::Requested),
        ] {
            let choice = catalog.resolve(request, latest).unwrap();
            assert_eq!((choice.version.as_str(), choice.source), (expected, source));
        }
        for bad in ["", " ", " latest", "latest", "dev", "^2.1.347", "v2.1.347"] {
            assert_eq!(
                catalog.resolve(Some(bad), true),
                Err(ResolveError::InvalidVersion)
            );
        }
        let missing = Err(ResolveError::Unavailable);
        assert_eq!(catalog.resolve(Some("2.1.348"), false), missing);
        assert_eq!(
            Catalog::new(Tool::Claude, CLAUDE, None).resolve(None, true),
            missing
        );
        let limited = Catalog::new(Tool::Claude, &["2.1.347"], Some("2.1.353"));
        assert_eq!(limited.resolve(None, true), missing);
        assert_eq!(limited.resolve(Some("2.1.353"), false), missing);
        assert_eq!(
            Catalog::new(Tool::AntigravityCli, CLAUDE, None).resolve(Some("2.1.347"), true),
            Err(ResolveError::UnsupportedTool)
        );
    }

    #[test]
    fn advice_distinguishes_downgrades_reinstalls_and_unknown_versions() {
        let catalog = Catalog::new(Tool::Claude, CLAUDE, Some("2.1.353"));
        let pin = catalog.resolve(None, false).unwrap();
        assert_eq!(pin.direction(Some("2.1.353")), Some(Ordering::Less));
        assert_eq!(
            pin.direction(Some("v2.1.347+build.1")),
            Some(Ordering::Equal)
        );
        let ahead = catalog.advice(Some("2.1.353"), false);
        assert!(ahead.rollback_available);
        assert!(!ahead.recommended_is_newer);
        assert!(ahead.recommended_note.is_none() && ahead.update_target.is_none());
        assert!(
            catalog
                .advice(Some("2.1.347 (Claude Code)"), false)
                .on_recommended
        );
        let older = catalog.advice(Some("2.1.99"), false);
        assert!(older.recommended_is_newer && older.recommended_note.is_some());
        assert_eq!(older.update_target, Some(pin.version));
        for version in [None, Some("版本读取失败"), Some("2.1.347")] {
            let advice = catalog.advice(version, false);
            assert!(!advice.rollback_available && advice.update_target.is_none());
        }
        let latest = catalog.advice(Some("2.1.300"), true);
        assert!(!latest.pinned && !latest.rollback_available && latest.recommended_note.is_none());
        assert_eq!(latest.update_target.unwrap().as_str(), "2.1.353");
    }

    #[test]
    fn known_ranges_are_half_open_and_still_offer_a_fix_when_following_latest() {
        for (tool, start, end, pin) in [
            (Tool::Claude, "2.1.265", "2.1.268", "2.1.347"),
            (Tool::Claude, "2.1.275", "2.1.277", "2.1.347"),
            (Tool::Claude, "2.1.304", "2.1.305", "2.1.347"),
            (Tool::Codex, "0.155.0", "0.155.1", "0.177.4"),
        ] {
            let available = [pin];
            let catalog = Catalog::new(tool, &available, None);
            let advice = catalog.advice(Some(start), true);
            assert!(advice.blocked_reason.is_some() && advice.rollback_available);
            assert_eq!(advice.update_target.unwrap().as_str(), pin);
            assert!(catalog.advice(Some(end), true).blocked_reason.is_none());
            assert!(catalog.advice(Some(pin), true).blocked_reason.is_none());
        }
        assert!(issue(Tool::Claude, "2.1.275-rc.1").is_none());
        assert!(issue(Tool::Claude, "2.1.277-rc.1").is_some());
    }

    #[test]
    fn the_last_actual_upgrade_expires_without_refresh_on_reinstall() {
        let mut h = History::default();
        let catalog = Catalog::new(Tool::Claude, CLAUDE, None);
        let old = Some("2.1.347");
        let new = Some("2.1.353");
        assert!(!h.record(Tool::Claude, None, old, false, NOW));
        assert!(!h.record(Tool::Claude, old, None, false, NOW));
        assert!(!h.record(Tool::Claude, Some("v2.1.347"), new, false, NOW));
        assert!(h.record(Tool::Claude, old, new, true, NOW));
        assert!(!h.record(Tool::Claude, new, new, false, NOW + 1));
        assert!(!h.record(Tool::Claude, new, old, true, NOW + 2));
        let h = History::parse(&h.encode());
        let check = |version, now| h.revert(&catalog, version, InstallOrigin::Managed, now);
        assert_eq!(check(new, NOW + REVERT_WINDOW_MS), old);
        assert_eq!(check(new, NOW + REVERT_WINDOW_MS + 1), None);
        assert_eq!(check(new, NOW - 1), None);
        assert_eq!(check(old, NOW), None);
        assert_eq!(check(None, NOW), None);
        let removed = Catalog::new(Tool::Claude, &["2.1.353"], None);
        assert_eq!(h.revert(&removed, new, InstallOrigin::Npm, NOW), None);
    }

    #[test]
    fn history_validates_entries_individually_and_never_restores_known_bad_versions() {
        let data = br#"{"version":1,"tools":{
            "claude":{"from":"2.1.276","to":"2.1.347","at":123},
            "codex":{"from":"0.155.1","to":"latest","at":123},
            "grok":{"from":"1.0.109","to":"1.0.112","at":9007199254740992},
            "unknown":{"from":"1.0.0","to":"1.1.0","at":123}}}"#;
        let mut h = History::parse(data);
        assert_eq!(h.0.len(), 1);
        let catalog = Catalog::new(Tool::Claude, &["2.1.276", "2.1.347"], None);
        assert_eq!(
            h.revert(&catalog, Some("2.1.347"), InstallOrigin::Npm, 123),
            None
        );
        assert!(h.forget(Tool::Claude));
        assert!(!h.forget(Tool::Claude));
        for bad in [&b"{"[..], b"[]", br#"{"version":2,"tools":{}}"#] {
            assert!(History::parse(bad).0.is_empty());
        }
        let mut large = data.to_vec();
        large.resize(MAX_HISTORY_BYTES + 1, b' ');
        assert!(History::parse(&large).0.is_empty());
    }

    #[test]
    fn explicit_prerelease_upgrade_retains_build_identity_and_prunes_expired_rows() {
        let mut h = History::default();
        let old = "0.157.0-beta.2+build.1";
        let new = "0.157.0-beta.10+build.2";
        let available = [old, new];
        let catalog = Catalog::new(Tool::Codex, &available, None);
        assert!(h.record(Tool::Codex, Some(old), Some(new), true, NOW));
        assert_eq!(
            h.revert(&catalog, Some(new), InstallOrigin::Npm, NOW),
            Some(old)
        );
        assert_eq!(
            h.revert(&catalog, Some("0.157.0-beta.10"), InstallOrigin::Npm, NOW),
            None
        );
        let after = NOW + REVERT_WINDOW_MS + 1;
        assert!(h.record(Tool::Grok, Some("1.0.109"), Some("1.0.112"), false, after));
        assert!(h.record(Tool::Grok, Some("1.0.112"), Some("1.0.116"), false, after));
        assert_eq!(h.0.len(), 1);
        assert_eq!(h.0[0].from.as_str(), "1.0.112");
    }

    #[test]
    fn external_copies_never_offer_an_in_place_revert() {
        let catalog = Catalog::new(Tool::Claude, CLAUDE, None);
        let native = InstallOrigin::Native {
            can_uninstall: true,
        };
        assert_eq!(native.action(Tool::Claude), InstallAction::ConfirmSwitch);
        assert!(matches!(
            native.action(Tool::Codex),
            InstallAction::OriginalChannel(_)
        ));
        let mut h = History::default();
        let new = Some("2.1.353");
        assert!(h.record(Tool::Claude, Some("2.1.347"), new, true, NOW));
        for origin in [
            native,
            InstallOrigin::Native {
                can_uninstall: false,
            },
            InstallOrigin::Path,
        ] {
            assert_eq!(h.revert(&catalog, new, origin, NOW), None);
        }
        assert_eq!(
            h.revert(&catalog, new, InstallOrigin::Npm, NOW),
            Some("2.1.347")
        );
    }
}
