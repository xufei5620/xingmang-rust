//! Offline group selection for the account's automatic CLI settings.
//! All inputs are display metadata. A fallback name is not proof of availability.

use std::collections::HashSet;
use xingmang_account_core::Realm;
use xingmang_tool_planner::Tool;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupCandidate {
    pub name: String,
    pub platform: Option<String>,
}

impl GroupCandidate {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            platform: None,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GroupHints {
    pub claude: Vec<String>,
    pub codex: Vec<String>,
    pub grok: Vec<String>,
    pub image: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GroupSource {
    Subscription,
    Mapped,
    Preferred,
    Alias,
    Detected,
    Fallback,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ManagedCliProfile {
    pub group: &'static str,
    pub key_name: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedGroup {
    pub group: String,
    pub source: GroupSource,
    /// Fixed profile name. Use managed_key_name for the account-specific display name.
    pub key_name: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupSubscription {
    pub status: String,
    pub group_name: Option<String>,
    /// Unix seconds, or None for a missing or unparseable date.
    pub ends_at: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Provider {
    Claude,
    Codex,
    Grok,
    // Antigravity reuses the group and key identity of the retired Gemini CLI.
    Gemini,
}

impl Provider {
    // These are the default sources only. A customer's explicit choice takes precedence.
    fn for_tool(tool: Tool) -> Option<Self> {
        match tool {
            Tool::Claude | Tool::ClaudeDesktop => Some(Self::Claude),
            Tool::Codex | Tool::CodexDesktop | Tool::WorkBuddy => Some(Self::Codex),
            Tool::Grok => Some(Self::Grok),
            Tool::AntigravityCli => Some(Self::Gemini),
            Tool::AntigravityDesktop => None,
        }
    }

    fn profile(self, realm: Realm) -> ManagedCliProfile {
        let (current, legacy, key_name) = match self {
            Self::Claude => (
                "Claude-MAX",
                "Claude-MAX(不限客户端)",
                "xingmang-desktop-claude",
            ),
            Self::Codex => ("GPT", "Codex_pro", "xingmang-desktop-codex"),
            Self::Grok => ("Grok", "grok-heavy", "xingmang-desktop-grok"),
            Self::Gemini => ("Gemini", "Gemini", "xingmang-desktop-gemini"),
        };
        ManagedCliProfile {
            group: match realm {
                Realm::Xingmang => current,
                Realm::Legacy => legacy,
            },
            key_name,
        }
    }

    fn hints(self, hints: &GroupHints) -> &[String] {
        match self {
            Self::Claude => &hints.claude,
            Self::Codex => &hints.codex,
            Self::Grok => &hints.grok,
            // The publisher only lists the three login-time CLI roles and image.
            Self::Gemini => &[],
        }
    }

    fn upstream(platform: &str) -> Option<Self> {
        let platform = trim(platform);
        if platform.encode_utf16().take(65).count() > 64 {
            return None;
        }
        match platform.to_lowercase().as_str() {
            "anthropic" => Some(Self::Claude),
            "openai" => Some(Self::Codex),
            "grok" => Some(Self::Grok),
            "gemini" => Some(Self::Gemini),
            _ => None,
        }
    }

    fn matches(self, lower: &str) -> bool {
        match self {
            Self::Claude => lower.contains("claude"),
            Self::Codex => {
                lower.contains("codex") || lower.contains("gpt") || lower.contains("openai")
            }
            Self::Grok => lower.contains("grok"),
            Self::Gemini => lower.contains("gemini"),
        }
    }
}

pub fn managed_cli_profile(tool: Tool, realm: Realm) -> Option<ManagedCliProfile> {
    Some(Provider::for_tool(tool)?.profile(realm))
}

/// Migrate saved names only. The live list must retain exactly the names the server offers.
pub fn current_account_group_name(realm: Realm, name: &str) -> &str {
    if realm == Realm::Legacy {
        return name;
    }
    match name {
        "Claude-MAX订阅" => "Claude-MAX",
        "GPT-中转/订阅" => "GPT",
        "Grok-中转/订阅" => "Grok",
        "Gemini-中转/订阅" => "Gemini",
        "图片模型-中转/订阅" => "图片模型",
        "视频模型-中转/订阅" => "视频模型",
        _ => name,
    }
}

// Match ECMAScript trim, including the BOM and excluding NEXT LINE.
fn trim(value: &str) -> &str {
    value.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
}

pub fn is_managed_cli_group_name(value: &str) -> bool {
    !value.is_empty()
        && value.encode_utf16().take(129).count() <= 128
        && trim(value) == value
        && !value.bytes().any(|b| b.is_ascii_control())
}

fn unique_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen = HashSet::new();
    names
        .map(trim)
        .filter(|name| is_managed_cli_group_name(name) && seen.insert(*name))
        .map(str::to_owned)
        .collect()
}

pub fn normalize_group_names(groups: &[GroupCandidate]) -> Vec<String> {
    unique_names(groups.iter().map(|group| group.name.as_str()))
}

pub fn active_subscription_group_names(
    subscriptions: &[GroupSubscription],
    now: u64,
) -> Vec<String> {
    unique_names(
        subscriptions
            .iter()
            .filter(|s| s.status == "active" && s.ends_at.is_none_or(|end| end > now))
            .filter_map(|s| s.group_name.as_deref()),
    )
}

#[derive(Clone, Copy)]
struct Group<'a> {
    name: &'a str,
    platform: Option<Provider>,
    shared: bool,
    vendor: Option<Provider>,
}

fn is_shared(lower: &str) -> bool {
    lower == "default"
        || lower.starts_with("默认")
        || [
            "图片", "生图", "image", "视频", "video", "音频", "语音", "audio", "tts", "嵌入",
            "embed", "rerank",
        ]
        .iter()
        .any(|&token| lower.contains(token))
}

fn only<T>(mut entries: impl Iterator<Item = T>) -> Option<T> {
    let first = entries.next()?;
    entries.next().is_none().then_some(first)
}

fn normalize(groups: &[GroupCandidate]) -> Vec<Group<'_>> {
    use Provider::{Claude, Codex, Gemini, Grok};

    let mut seen = HashSet::new();
    groups
        .iter()
        .filter_map(|candidate| {
            let name = trim(&candidate.name);
            if !is_managed_cli_group_name(name) || !seen.insert(name) {
                return None;
            }
            let lower = name.to_ascii_lowercase();
            Some(Group {
                name,
                platform: candidate.platform.as_deref().and_then(Provider::upstream),
                shared: is_shared(&lower),
                vendor: only(
                    [Claude, Codex, Grok, Gemini]
                        .into_iter()
                        .filter(|p| p.matches(&lower)),
                ),
            })
        })
        .collect()
}

/// Resolve the published candidates for a single role, including the image role.
pub fn resolve_mapped_group(groups: &[GroupCandidate], candidates: &[String]) -> Option<String> {
    mapped(&normalize(groups), candidates).map(str::to_owned)
}

fn mapped<'a>(groups: &[Group<'a>], candidates: &[String]) -> Option<&'a str> {
    candidates.iter().find_map(|candidate| {
        groups
            .iter()
            .find(|g| g.name == candidate.as_str())
            .map(|g| g.name)
    })
}

// One known upstream wins even if its display name has changed entirely. With
// multiple matches only a unique vendor name inside that same pool can decide.
fn detect<'a>(
    provider: Provider,
    groups: &[Group<'a>],
    subscriptions: Option<&HashSet<&str>>,
) -> Option<&'a str> {
    let eligible = groups.iter().filter(|g| {
        !g.shared
            && g.platform.is_none_or(|p| p == provider)
            && subscriptions.is_none_or(|names| names.contains(g.name))
    });
    let mut same_platform = eligible.clone().filter(|g| g.platform == Some(provider));
    let first = same_platform.next();
    if let Some(group) = first
        && same_platform.next().is_none()
    {
        return Some(group.name);
    }
    only(
        eligible
            .filter(|g| first.is_none() || g.platform == Some(provider))
            .filter(|g| g.vendor == Some(provider))
            .map(|g| g.name),
    )
}

fn resolve(
    provider: Provider,
    realm: Realm,
    groups: &[Group<'_>],
    subscriptions: &HashSet<&str>,
    hints: &GroupHints,
) -> ResolvedGroup {
    let profile = provider.profile(realm);
    let selected = |name: &str, source| ResolvedGroup {
        group: name.to_owned(),
        source,
        key_name: profile.key_name,
    };
    match realm {
        Realm::Legacy => {
            if !subscriptions.is_empty()
                && let Some(name) = detect(provider, groups, Some(subscriptions))
            {
                return selected(name, GroupSource::Subscription);
            }
        }
        Realm::Xingmang => {
            if let Some(name) = mapped(groups, provider.hints(hints)) {
                return selected(name, GroupSource::Mapped);
            }
        }
    }
    if groups.iter().any(|g| g.name == profile.group) {
        return selected(profile.group, GroupSource::Preferred);
    }
    let other = match realm {
        Realm::Xingmang => Realm::Legacy,
        Realm::Legacy => Realm::Xingmang,
    };
    let alias = provider.profile(other).group;
    if groups.iter().any(|g| g.name == alias) {
        return selected(alias, GroupSource::Alias);
    }
    if let Some(name) = detect(provider, groups, None) {
        return selected(name, GroupSource::Detected);
    }
    selected(profile.group, GroupSource::Fallback)
}

pub fn resolve_managed_cli_group(
    tool: Tool,
    realm: Realm,
    groups: &[GroupCandidate],
    subscribed_groups: &[String],
    hints: &GroupHints,
) -> Option<ResolvedGroup> {
    let provider = Provider::for_tool(tool)?;
    let subscriptions = subscribed_groups.iter().map(String::as_str).collect();
    Some(resolve(
        provider,
        realm,
        &normalize(groups),
        &subscriptions,
        hints,
    ))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupListing {
    pub names: Vec<String>,
    pub claude: ResolvedGroup,
    pub codex: ResolvedGroup,
    pub grok: ResolvedGroup,
    /// For an explicit Antigravity operation only. Login does not provision this role.
    pub antigravity: ResolvedGroup,
}

/// A missing legacy subscription snapshot means the lookup failed. Use Some(&[])
/// only when no subscriptions apply. Missing publisher hints are always optional.
pub fn resolve_group_listing(
    requested_realm: Realm,
    current_realm: Realm,
    groups: Option<&[GroupCandidate]>,
    subscriptions: Option<&[GroupSubscription]>,
    hints: Option<&GroupHints>,
    now: u64,
) -> Option<GroupListing> {
    if requested_realm != current_realm {
        return None;
    }
    let groups = normalize(groups?);
    let active = match current_realm {
        Realm::Legacy => active_subscription_group_names(subscriptions?, now),
        Realm::Xingmang => vec![],
    };
    let subscribed = active.iter().map(String::as_str).collect();
    let empty = GroupHints::default();
    let selected = |provider| {
        resolve(
            provider,
            current_realm,
            &groups,
            &subscribed,
            hints.unwrap_or(&empty),
        )
    };
    Some(GroupListing {
        names: groups.iter().map(|g| g.name.to_owned()).collect(),
        claude: selected(Provider::Claude),
        codex: selected(Provider::Codex),
        grok: selected(Provider::Grok),
        antigravity: selected(Provider::Gemini),
    })
}

/// The chat default follows the resolved Codex group on the current site only.
pub fn recommended_chat_group(
    realm: Realm,
    groups: &[GroupCandidate],
    hints: &GroupHints,
) -> Option<String> {
    if realm == Realm::Legacy {
        return None;
    }
    let result = resolve_managed_cli_group(Tool::Codex, realm, groups, &[], hints)?;
    (result.source != GroupSource::Fallback && groups.iter().any(|g| g.name == result.group))
        .then_some(result.group)
}

const MAX_NAME_BYTES: usize = 50;

fn utf8_prefix(value: &str, limit: usize) -> &str {
    let mut end = limit.min(value.len());
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

/// Preserve the group and optional chat suffix whenever the first user character
/// still fits. The current site counts UTF-8 bytes, not characters.
pub fn build_account_key_name(username: &str, group: &str, suffix: Option<&str>) -> Option<String> {
    let clean: String = username.chars().filter(|c| !c.is_ascii_control()).collect();
    let user = trim(&clean);
    let group = trim(group);
    if user.is_empty() || group.is_empty() {
        return None;
    }
    let mut tail = format!("-{group}");
    if let Some(suffix) = suffix.filter(|s| !s.is_empty()) {
        tail.push('-');
        tail.push_str(suffix);
    }
    let head = utf8_prefix(user, MAX_NAME_BYTES.saturating_sub(tail.len()));
    let combined = if head.is_empty() {
        format!("{user}{tail}")
    } else {
        format!("{head}{tail}")
    };
    Some(trim(utf8_prefix(&combined, MAX_NAME_BYTES)).to_owned())
}

pub fn managed_key_name(tool: Tool, realm: Realm, username: &str, group: &str) -> Option<String> {
    let profile = managed_cli_profile(tool, realm)?;
    if realm == Realm::Xingmang
        && let Some(name) = build_account_key_name(username, group, None)
    {
        return Some(name);
    }
    Some(profile.key_name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use GroupSource::{Alias, Detected, Fallback, Mapped, Preferred, Subscription};
    use Realm::{Legacy, Xingmang};
    use Tool::{
        AntigravityCli, AntigravityDesktop, Claude, ClaudeDesktop, Codex, CodexDesktop, Grok,
        WorkBuddy,
    };

    fn named(names: &[&str]) -> Vec<GroupCandidate> {
        names
            .iter()
            .map(|&name| GroupCandidate::new(name))
            .collect()
    }

    fn routed(name: &str, platform: &str) -> GroupCandidate {
        GroupCandidate {
            name: name.into(),
            platform: Some(platform.into()),
        }
    }

    fn pick(
        tool: Tool,
        realm: Realm,
        groups: &[GroupCandidate],
        subscribed: &[&str],
        hints: &GroupHints,
    ) -> (String, GroupSource) {
        let active: Vec<_> = subscribed.iter().map(|&s| s.to_owned()).collect();
        let result = resolve_managed_cli_group(tool, realm, groups, &active, hints).unwrap();
        (result.group, result.source)
    }

    #[test]
    fn normalizes_once_and_measures_group_names_in_utf16_units() {
        let boundary = "😀".repeat(64);
        let names = named(&[
            " \u{feff}Claude-MAX订阅 \n",
            "Claude-MAX订阅",
            " ",
            "a\0b",
            "a\u{7f}b",
            &"a".repeat(129),
            &boundary,
            &format!("{boundary}x"),
            "default",
            "DEFAULT",
        ]);
        assert_eq!(
            normalize_group_names(&names),
            ["Claude-MAX订阅", boundary.as_str(), "default", "DEFAULT"]
        );
        assert!(!is_managed_cli_group_name(" GPT "));
        assert!(is_managed_cli_group_name(&"a".repeat(128)));
        let duplicate = [routed(" MAX ", "openai"), routed("MAX", "anthropic")];
        assert_eq!(
            pick(Claude, Legacy, &duplicate, &[], &GroupHints::default()).1,
            Fallback
        );
    }

    #[test]
    fn keeps_distinct_defaults_and_fixed_names_for_each_cli_and_its_default_clients() {
        let hints = GroupHints::default();
        for (tool, current, legacy, key_name) in [
            (
                Claude,
                "Claude-MAX",
                "Claude-MAX(不限客户端)",
                "xingmang-desktop-claude",
            ),
            (Codex, "GPT", "Codex_pro", "xingmang-desktop-codex"),
            (Grok, "Grok", "grok-heavy", "xingmang-desktop-grok"),
        ] {
            for (realm, preferred, other) in
                [(Xingmang, current, legacy), (Legacy, legacy, current)]
            {
                let profile = managed_cli_profile(tool, realm).unwrap();
                assert_eq!((profile.group, profile.key_name), (preferred, key_name));
                assert_eq!(
                    pick(tool, realm, &[], &[], &hints),
                    (preferred.into(), Fallback)
                );
                assert_eq!(
                    pick(tool, realm, &named(&[other, preferred]), &[], &hints),
                    (preferred.into(), Preferred)
                );
                assert_eq!(
                    pick(tool, realm, &named(&[other]), &[], &hints),
                    (other.into(), Alias)
                );
            }
        }
        for (client, cli) in [
            (ClaudeDesktop, Claude),
            (CodexDesktop, Codex),
            (WorkBuddy, Codex),
        ] {
            assert_eq!(
                managed_cli_profile(client, Xingmang),
                managed_cli_profile(cli, Xingmang)
            );
        }
        assert!(managed_cli_profile(AntigravityDesktop, Legacy).is_none());
        assert!(
            resolve_managed_cli_group(
                AntigravityDesktop,
                Xingmang,
                &named(&["Gemini"]),
                &[],
                &hints
            )
            .is_none()
        );
        assert!(managed_key_name(AntigravityDesktop, Xingmang, "example", "Gemini").is_none());
    }

    #[test]
    fn antigravity_uses_the_gemini_profile_only_on_explicit_request() {
        let hints = GroupHints {
            codex: vec!["GPT".into()],
            image: vec!["Gemini 图片".into()],
            ..GroupHints::default()
        };
        let fixed = "xingmang-desktop-gemini";
        for (realm, name) in [(Xingmang, "demo-Gemini"), (Legacy, fixed)] {
            let profile = managed_cli_profile(AntigravityCli, realm).unwrap();
            assert_eq!((profile.group, profile.key_name), ("Gemini", fixed));
            assert_eq!(
                managed_key_name(AntigravityCli, realm, "demo", "Gemini").as_deref(),
                Some(name)
            );
            assert_eq!(
                pick(
                    AntigravityCli,
                    realm,
                    &named(&["GPT", "Gemini 图片"]),
                    &[],
                    &hints
                ),
                ("Gemini".into(), Fallback)
            );
            assert_eq!(
                pick(
                    AntigravityCli,
                    realm,
                    &named(&["Gemini Pro", "Gemini"]),
                    &[],
                    &hints
                ),
                ("Gemini".into(), Preferred)
            );
            assert_eq!(
                pick(AntigravityCli, realm, &named(&["gEmInI Pro"]), &[], &hints),
                ("gEmInI Pro".into(), Detected)
            );
        }
        for groups in [
            named(&["Antigravity"]),
            named(&["Gemini Ultra", "Gemini Pro"]),
            named(&["Gemini + GPT"]),
            vec![routed("Gemini Pro", "openai")],
            vec![routed("Gemini 视频", "gemini")],
        ] {
            assert_eq!(
                pick(AntigravityCli, Legacy, &groups, &[], &hints).1,
                Fallback
            );
        }
    }

    #[test]
    fn only_an_active_unambiguous_legacy_gemini_subscription_beats_the_default() {
        let groups = [
            GroupCandidate::new("Gemini"),
            routed("专线月付", " GeMiNi "),
            routed("专线年付", "gemini"),
            routed("Gemini 图片", "gemini"),
            routed("Gemini 兼容", "openai"),
        ];
        let sub = |group: &str, end| GroupSubscription {
            status: "active".into(),
            group_name: Some(group.into()),
            ends_at: Some(end),
        };
        let select = |realm, subscriptions: &[GroupSubscription]| {
            resolve_group_listing(realm, realm, Some(&groups), Some(subscriptions), None, 100)
                .unwrap()
                .antigravity
        };
        let active = [
            sub("专线月付", 101),
            sub("专线年付", 100),
            sub("Gemini 图片", 101),
        ];
        assert_eq!(
            select(Legacy, &active),
            ResolvedGroup {
                group: "专线月付".into(),
                source: Subscription,
                key_name: "xingmang-desktop-gemini",
            }
        );
        assert_eq!(select(Xingmang, &active).source, Preferred);
        for subscriptions in [
            [sub("专线月付", 101), sub("专线年付", 101)],
            [sub("专线月付", 100), sub("Gemini 兼容", 101)],
        ] {
            assert_eq!(select(Legacy, &subscriptions).source, Preferred);
        }
    }

    #[test]
    fn migrates_retired_names_only_in_saved_xingmang_metadata() {
        for (old, current) in [
            ("Claude-MAX订阅", "Claude-MAX"),
            ("GPT-中转/订阅", "GPT"),
            ("Grok-中转/订阅", "Grok"),
            ("Gemini-中转/订阅", "Gemini"),
            ("图片模型-中转/订阅", "图片模型"),
            ("视频模型-中转/订阅", "视频模型"),
            ("GPT-官方API直连", "GPT-官方API直连"),
            ("constructor", "constructor"),
        ] {
            assert_eq!(current_account_group_name(Xingmang, old), current);
            assert_eq!(current_account_group_name(Legacy, old), old);
        }
        assert_eq!(
            normalize_group_names(&named(&["GPT-中转/订阅"])),
            ["GPT-中转/订阅"]
        );
    }

    #[test]
    fn rejects_shared_ambiguous_and_conflicting_vendor_matches() {
        let hints = GroupHints::default();
        for shared in [
            "default",
            "默认 GPT",
            "GPT-image2",
            "GPT图片",
            "GPT生图",
            "GPT视频",
            "GPT VIDEO",
            "GPT音频",
            "GPT语音",
            "GPT Audio",
            "GPT TTS",
            "GPT嵌入",
            "GPT embed",
            "GPT Rerank",
        ] {
            assert_eq!(
                pick(
                    Codex,
                    Legacy,
                    &[routed(shared, "openai")],
                    &[shared],
                    &hints
                )
                .1,
                Fallback
            );
        }
        for groups in [
            named(&["Claude 包月", "Claude 按量"]),
            named(&["Claude 和 Gemini"]),
            named(&["Claude + GPT"]),
            vec![routed("Claude 风格", "openai")],
            vec![routed("Claude 风格", "gemini")],
            vec![
                routed("A", "anthropic"),
                routed("B", "anthropic"),
                routed("Claude 通道", "kimi"),
            ],
        ] {
            assert_eq!(pick(Claude, Legacy, &groups, &[], &hints).1, Fallback);
        }
    }

    #[test]
    fn prefers_a_unique_platform_and_only_uses_names_to_break_ties_within_it() {
        let hints = GroupHints::default();
        let groups = [
            routed("default", "anthropic"),
            routed("MAX 专线", " ANTHROPIC "),
            routed("Pro 通道", "OpenAI"),
            routed("GPT-image2", "openai"),
            routed("gRoK 一路", "composite"),
            routed("Claude 其他", "kimi"),
        ];
        for (tool, name) in [
            (Claude, "MAX 专线"),
            (Codex, "Pro 通道"),
            (Grok, "gRoK 一路"),
        ] {
            assert_eq!(
                pick(tool, Legacy, &groups, &[], &hints),
                (name.into(), Detected)
            );
        }
        let tiers = [
            routed("Claude MAX 专线", "anthropic"),
            routed("套餐", "anthropic"),
            routed("Claude 兼容", "kimi"),
        ];
        assert_eq!(
            pick(Claude, Legacy, &tiers, &[], &hints),
            ("Claude MAX 专线".into(), Detected)
        );
        for token in ["新 CODEX", "新 GPt", "新 OpenAI"] {
            assert_eq!(
                pick(Codex, Xingmang, &named(&[token]), &[], &hints),
                (token.into(), Detected)
            );
        }
    }

    #[test]
    fn prioritizes_only_usable_unambiguous_subscriptions_for_the_legacy_site() {
        let groups = [
            routed("Claude-MAX(不限客户端)", "anthropic"),
            routed("Claude 包月", "anthropic"),
            routed("MAX 季付", "anthropic"),
            routed("Pro 年付", "anthropic"),
            routed("Claude 另一路", "openai"),
            GroupCandidate::new("Codex_pro"),
            GroupCandidate::new("Grok 包月"),
            GroupCandidate::new("Claude-MAX"),
        ];
        let hints = GroupHints::default();
        let choose = |names: &[&str]| pick(Claude, Legacy, &groups, names, &hints);
        assert_eq!(
            choose(&["Claude 包月"]),
            ("Claude 包月".into(), Subscription)
        );
        assert_eq!(
            choose(&["MAX 季付", "Claude 包月"]),
            ("Claude 包月".into(), Subscription)
        );
        assert_eq!(choose(&["MAX 季付", "Pro 年付"]).1, Preferred);
        assert_eq!(choose(&["Claude 已删除"]).1, Preferred);
        assert_eq!(choose(&["Claude 另一路"]).1, Preferred);
        assert_eq!(
            pick(Claude, Xingmang, &groups, &["Claude 包月"], &hints).1,
            Preferred
        );
        assert_eq!(
            pick(Codex, Legacy, &groups, &["Claude 包月"], &hints).1,
            Preferred
        );
        assert_eq!(
            pick(Grok, Legacy, &groups, &["Grok 包月"], &hints).1,
            Subscription
        );
    }

    #[test]
    fn filters_expiration_at_the_exact_boundary_and_distinguishes_missing_snapshots() {
        let sub = |status: &str, group_name: Option<&str>, ends_at| GroupSubscription {
            status: status.to_owned(),
            group_name: group_name.map(str::to_owned),
            ends_at,
        };
        let subscriptions = [
            sub("active", Some("Claude 包月"), Some(101)),
            sub("active", Some(" Claude 包月 "), None),
            sub("active", Some("GPT 包月"), Some(100)),
            sub("active", Some("其他"), Some(99)),
            sub("expired", Some("Grok 包月"), None),
            sub("active", Some("无到期时间"), None),
            sub("active", None, None),
        ];
        assert_eq!(
            active_subscription_group_names(&subscriptions, 100),
            ["Claude 包月", "无到期时间"]
        );
        let groups = named(&["Claude 包月", "Claude-MAX(不限客户端)", "GPT", "GPT"]);
        let listing = resolve_group_listing(
            Legacy,
            Legacy,
            Some(&groups),
            Some(&subscriptions),
            None,
            100,
        )
        .unwrap();
        assert_eq!(
            listing.names,
            ["Claude 包月", "Claude-MAX(不限客户端)", "GPT"]
        );
        assert_eq!(listing.claude.source, Subscription);
        assert!(resolve_group_listing(Legacy, Legacy, Some(&groups), None, None, 100).is_none());
        assert!(
            resolve_group_listing(Xingmang, Legacy, Some(&groups), Some(&[]), None, 100).is_none()
        );
        assert!(resolve_group_listing(Xingmang, Xingmang, None, None, None, 100).is_none());
        let current =
            resolve_group_listing(Xingmang, Xingmang, Some(&groups), None, None, 100).unwrap();
        assert_eq!(current.codex.source, Preferred);
    }

    #[test]
    fn follows_the_first_available_published_target_and_limits_the_chat_default_to_xingmang() {
        let groups = named(&[
            "default",
            "GPT 次选",
            "GPT 主力",
            "Claude-MAX",
            "Grok",
            "画图专线",
        ]);
        let hints = GroupHints {
            codex: vec!["未开通".into(), "GPT 主力".into(), "GPT 次选".into()],
            claude: vec!["Claude 新组".into(), "Claude-MAX".into()],
            grok: vec!["Grok 已删除".into()],
            image: vec!["不存在".into(), "画图专线".into()],
        };
        let selected =
            resolve_group_listing(Xingmang, Xingmang, Some(&groups), None, Some(&hints), 100)
                .unwrap();
        assert_eq!(selected.codex.group, "GPT 主力");
        assert_eq!(selected.codex.source, Mapped);
        assert_eq!(selected.claude.source, Mapped);
        assert_eq!(selected.grok.source, Preferred);
        assert_eq!(
            resolve_mapped_group(&groups, &hints.image).as_deref(),
            Some("画图专线")
        );
        assert!(resolve_mapped_group(&groups, &["不存在".into()]).is_none());
        assert_eq!(pick(Codex, Legacy, &groups, &[], &hints).1, Fallback);
        assert!(recommended_chat_group(Legacy, &groups, &hints).is_none());
        assert!(recommended_chat_group(Xingmang, &groups, &GroupHints::default()).is_none());
        assert_eq!(
            recommended_chat_group(Xingmang, &groups, &hints).as_deref(),
            Some("GPT 主力")
        );
        assert_eq!(
            recommended_chat_group(Xingmang, &named(&["GPT"]), &hints).as_deref(),
            Some("GPT")
        );
    }

    #[test]
    fn applies_account_naming_only_on_xingmang_and_keeps_complete_utf8_characters() {
        for user in ["", " ", "\u{7}"] {
            assert!(build_account_key_name(user, "GPT", None).is_none());
            assert_eq!(
                managed_key_name(Codex, Xingmang, user, "GPT").as_deref(),
                Some("xingmang-desktop-codex")
            );
        }
        assert!(build_account_key_name("demo", " ", None).is_none());
        assert_eq!(
            managed_key_name(Claude, Legacy, "demo", "Claude 包月").as_deref(),
            Some("xingmang-desktop-claude")
        );
        assert_eq!(
            managed_key_name(Codex, Xingmang, " de\nmo\u{7f}", " GPT 主力 ").as_deref(),
            Some("demo-GPT 主力")
        );
        assert_eq!(
            build_account_key_name(" 张三 ", "图片模型", Some("对话")).as_deref(),
            Some("张三-图片模型-对话")
        );
        let long = build_account_key_name(&"😀".repeat(20), "GPT", None).unwrap();
        assert_eq!(long, format!("{}-GPT", "😀".repeat(11)));
        let chinese = build_account_key_name(&"中".repeat(20), "Claude-MAX", None).unwrap();
        assert_eq!(chinese, format!("{}-Claude-MAX", "中".repeat(13)));
        let long_group = build_account_key_name("demo", &"g".repeat(60), None).unwrap();
        assert_eq!(long_group, format!("demo-{}", "g".repeat(45)));
        let chat = build_account_key_name(&"中".repeat(20), "GPT", Some("对话")).unwrap();
        assert!(chat.len() <= 50 && chat.ends_with("-GPT-对话"));
    }
}
