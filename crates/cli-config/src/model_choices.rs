//! 根据调用方提供的完整 /v1/models 正文给出选择建议。这里不收密钥、不联网、不写配置。
//! 列表只对当次工具、账号、站点和密钥有效。调用方切换其中任何一项时必须丢弃它。

use serde_json::Value;
use std::cmp::{Ordering, Reverse};
use std::collections::BTreeSet;
use std::fmt;
use xingmang_tool_planner::Tool;

const MAX_BODY: usize = 1024 * 1024;
const MAX_ENTRIES: usize = 2048;
const MAX_IDS: usize = 512;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModelError {
    UnsupportedTool,
    TooLarge,
    InvalidResponse,
    Incomplete,
    Empty,
    InvalidId,
    InvalidHints,
    NotListed,
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnsupportedTool => "该工具不支持命令行模型选择。",
            Self::TooLarge => "模型列表超过大小或数量上限。",
            Self::InvalidResponse => "无法识别模型列表，请检查响应格式。",
            Self::Incomplete => "模型列表不完整，请提供完整列表。",
            Self::Empty => "当前列表没有可用型号。",
            Self::InvalidId => "型号格式无效。",
            Self::InvalidHints => "型号提示表格式无效。",
            Self::NotListed => "当前列表中没有所选型号，请重新选择。",
        })
    }
}

impl std::error::Error for ModelError {}

/// 仅用于向用户说明情况。任何建议都不代表用户已确认更换。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModelAvailability<'a> {
    Available,
    Upgrade { replacement: &'a str },
    Unavailable { suggestion: Option<&'a str> },
    Retired { suggestion: Option<&'a str> },
}

/// 当前工具的公开服务状态提示。缺省只使用内置型号表。
#[derive(Clone, Copy, Default)]
pub struct ModelHints<'a> {
    pub default: Option<&'a str>,
    pub previous: &'a [&'a str],
    pub retired: &'a [&'a str],
}

pub struct ModelChoices {
    tool: Tool,
    ids: Vec<String>,
    default: String,
    previous: Vec<String>,
    fallback: Option<&'static str>,
    retired: BTreeSet<String>,
}

impl fmt::Debug for ModelChoices {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelChoices")
            .field("tool", &self.tool)
            .field("count", &self.ids.len())
            .finish_non_exhaustive()
    }
}

/// Only accept the model menu after the authenticated list has been read
/// completely. Antigravity applies its own default order and combined modes.
pub fn antigravity_menu(body: &[u8]) -> Result<Vec<String>, ModelError> {
    let ids = parse_ids(body)?;
    let refs = ids.iter().map(String::as_str).collect::<Vec<_>>();
    let menu = crate::agy::menu(&refs);
    if menu.is_empty() {
        return Err(ModelError::InvalidId);
    }
    Ok(menu.into_iter().map(str::to_owned).collect())
}

impl ModelChoices {
    pub fn parse(tool: Tool, body: &[u8]) -> Result<Self, ModelError> {
        Self::parse_with_hints(tool, body, ModelHints::default())
    }

    pub fn parse_with_hints(
        tool: Tool,
        body: &[u8],
        hints: ModelHints<'_>,
    ) -> Result<Self, ModelError> {
        let (bundled, previous, fallback, retired) = match tool {
            Tool::Claude => ("claude-opus-5-5", Some("claude-opus-5"), None, None),
            Tool::Codex => ("gpt-6.3-astra", None, Some("gpt-6-astra"), Some("gpt-5.5")),
            Tool::Grok => ("grok-4.6", None, None, None),
            _ => return Err(ModelError::UnsupportedTool),
        };
        if hints.previous.len() > 8
            || hints.retired.len() > 32
            || hints
                .default
                .into_iter()
                .chain(hints.previous.iter().copied())
                .chain(hints.retired.iter().copied())
                .any(|id| id.len() > 128 || id.contains(['[', ']']) || !valid_id(id))
        {
            return Err(ModelError::InvalidHints);
        }
        let retired: BTreeSet<String> = retired
            .into_iter()
            .chain(hints.retired.iter().copied())
            .map(str::to_owned)
            .collect();
        let default = hints
            .default
            .filter(|id| !retired.contains(*id) && interactive(id))
            .unwrap_or(bundled);
        let previous = hints
            .previous
            .iter()
            .copied()
            .chain([bundled])
            .chain(previous)
            .filter(|&id| id != default && !retired.contains(id) && interactive(id))
            .map(str::to_owned)
            .collect();
        Ok(Self {
            tool,
            ids: parse_ids(body)?,
            default: default.to_owned(),
            previous,
            fallback: fallback.filter(|id| !retired.contains(*id)),
            retired,
        })
    }

    pub fn tool(&self) -> Tool {
        self.tool
    }

    /// Interactive model menu. Keep third-party names, but exclude automatic
    /// review, image and media models that cannot answer a CLI chat.
    pub fn interactive_ids(&self) -> Vec<String> {
        self.ids
            .iter()
            .filter(|id| interactive(id) && !self.retired.contains(*id))
            .cloned()
            .collect()
    }

    /// 手动选择允许当前列表中所有合法型号，包括第三方型号。
    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    pub fn validate_selection(&self, id: &str) -> Result<&str, ModelError> {
        if !valid_id(id) {
            return Err(ModelError::InvalidId);
        }
        self.listed(id).ok_or(ModelError::NotListed)
    }

    /// 仅用于新配置的预选。已有选择请调用 check，避免误换仍可用的型号。
    pub fn recommended(&self) -> Option<&str> {
        self.suggest(None, false)
    }

    pub fn check(&self, current: &str) -> Result<ModelAvailability<'_>, ModelError> {
        if !valid_id(current) {
            return Err(ModelError::InvalidId);
        }
        if self.listed(current).is_some() {
            // 账号仍列出原型号时保留选择。Codex 的备用型号不属于上一代默认。
            if self.previous.iter().any(|id| id == current)
                && !self.retired.contains(&self.default)
                && let Some(replacement) = self.listed(&self.default)
            {
                return Ok(ModelAvailability::Upgrade { replacement });
            }
            return Ok(ModelAvailability::Available);
        }
        let retired = self.retired.contains(current);
        let suggestion = self.suggest(Some(current), retired);
        Ok(if retired {
            ModelAvailability::Retired { suggestion }
        } else {
            ModelAvailability::Unavailable { suggestion }
        })
    }

    fn listed(&self, id: &str) -> Option<&str> {
        self.ids.iter().map(String::as_str).find(|&name| name == id)
    }

    fn suggest(&self, current: Option<&str>, retired: bool) -> Option<&str> {
        let mut choices: Vec<_> = self
            .ids
            .iter()
            .map(String::as_str)
            .filter(|id| interactive(id))
            .collect();
        // 新配时账号仍可能只列出退役型号。替换已退役的 Claude/Grok 时只推荐
        // 非退役的已知型号或同系列型号，避免换到不相关的档位。
        let conservative = retired && self.tool != Tool::Codex;
        if conservative || choices.iter().any(|&id| !self.retired.contains(id)) {
            choices.retain(|&id| !self.retired.contains(id));
        }
        let defaults =
            std::iter::once(self.default.as_str()).chain(self.previous.iter().map(String::as_str));
        for known in defaults.clone().chain(self.fallback) {
            if let Some(&id) = choices.iter().find(|&&id| id == known) {
                return Some(id);
            }
        }
        if self.tool == Tool::Codex {
            return choices.first().copied();
        }
        let ranked: Vec<_> = choices.iter().map(|&id| (id, Lineage::new(id))).collect();
        for reference in current.into_iter().chain(defaults) {
            let family = Lineage::new(reference).family;
            if let Some((id, _)) = ranked
                .iter()
                .filter(|(_, info)| info.family == family)
                .min_by_key(|(_, info)| (Reverse(&info.version), info.family.len()))
            {
                return Some(id);
            }
        }
        if conservative {
            return None;
        }
        if self.tool == Tool::Claude {
            return ranked
                .iter()
                .min_by_key(|(id, info)| {
                    (
                        Reverse(claude_tier(id)),
                        Reverse(&info.version),
                        info.family.len(),
                    )
                })
                .map(|(id, _)| *id);
        }
        choices.first().copied()
    }
}

/// CLI 配置和模型列表共用。不要将凭据样式的值当作可展示的型号。
pub(crate) fn valid_id(id: &str) -> bool {
    if id.len() > 256
        || !id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-/:+@[]".contains(&c))
        || id.contains("://")
    {
        return false;
    }
    let lower = id.to_ascii_lowercase();
    !lower.split(['/', ':', '@', '+']).any(|part| {
        ["sk-", "sk_", "ghp_", "github_pat_", "bearer", "xai-"]
            .iter()
            .any(|prefix| part.starts_with(prefix))
            || (part.starts_with("eyj") && part.matches('.').count() == 2)
    })
}

fn parse_ids(body: &[u8]) -> Result<Vec<String>, ModelError> {
    if body.len() > MAX_BODY {
        return Err(ModelError::TooLarge);
    }
    let payload: Value = serde_json::from_slice(body).map_err(|_| ModelError::InvalidResponse)?;
    let rows = match &payload {
        Value::Array(rows) => rows,
        Value::Object(obj) => {
            if obj
                .get("success")
                .is_some_and(|v| v.as_bool() != Some(true))
                || obj.get("error").is_some_and(|v| !v.is_null())
            {
                return Err(ModelError::InvalidResponse);
            }
            let rows = obj
                .get("data")
                .filter(|v| !v.is_null())
                .or_else(|| obj.get("models"))
                .and_then(Value::as_array)
                .ok_or(ModelError::InvalidResponse)?;
            if obj
                .get("has_more")
                .is_some_and(|v| v.as_bool() != Some(false))
                || obj
                    .get("total")
                    .is_some_and(|v| v.as_u64() != Some(rows.len() as u64))
                || ["next", "next_page", "next_cursor"]
                    .iter()
                    .filter_map(|&key| obj.get(key))
                    .any(|v| !v.is_null() && v != "")
            {
                return Err(ModelError::Incomplete);
            }
            rows
        }
        _ => return Err(ModelError::InvalidResponse),
    };
    if rows.is_empty() {
        return Err(ModelError::Empty);
    }
    // 不能用截断或略过异常记录后的列表判断某个型号已不再提供。
    if rows.len() > MAX_ENTRIES {
        return Err(ModelError::TooLarge);
    }
    let mut seen = BTreeSet::new();
    let mut ids = Vec::new();
    for row in rows {
        let raw = row
            .as_str()
            .or_else(|| {
                ["id", "model", "name"]
                    .into_iter()
                    .filter_map(|key| row.get(key)?.as_str())
                    .find(|id| !id.trim().is_empty())
            })
            .ok_or(ModelError::InvalidId)?;
        let id = raw.trim_matches(' ');
        if !valid_id(id) {
            return Err(ModelError::InvalidId);
        }
        if seen.insert(id) {
            if seen.len() > MAX_IDS {
                return Err(ModelError::TooLarge);
            }
            ids.push(id.to_owned());
        }
    }
    ids.sort_by(|a, b| natural_order(a.as_bytes(), b.as_bytes()));
    Ok(ids)
}

// 数字段按数值比较，避免 10 排在 2 前。按有效位数比较，不受整数溢出影响。
fn natural_order(mut a: &[u8], mut b: &[u8]) -> Ordering {
    while let (Some(x), Some(y)) = (a.first(), b.first()) {
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            fn number(input: &[u8]) -> (&[u8], &[u8]) {
                let end = input.iter().take_while(|c| c.is_ascii_digit()).count();
                let digits = &input[..end];
                let zeros = digits.iter().take_while(|&&c| c == b'0').count();
                (&digits[zeros..], &input[end..])
            }
            let (left, left_rest) = number(a);
            let (right, right_rest) = number(b);
            a = left_rest;
            b = right_rest;
            left.len().cmp(&right.len()).then_with(|| left.cmp(right))
        } else {
            a = &a[1..];
            b = &b[1..];
            x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase())
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

struct Lineage {
    family: Vec<String>,
    version: Vec<u16>,
}

impl Lineage {
    fn new(id: &str) -> Self {
        let mut family = Vec::new();
        let mut version = Vec::new();
        for part in id.split(['-', '_']) {
            if part
                .split('.')
                .all(|n| (1..=4).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
            {
                version.extend(part.split('.').filter_map(|n| n.parse::<u16>().ok()));
            } else if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                family.push(part.to_ascii_lowercase());
            }
            // 较长的纯数字（如 20250929）是快照日期，既不代表版本，也不改变系列。
        }
        Self { family, version }
    }
}

fn claude_tier(id: &str) -> u8 {
    id.split(|c: char| !c.is_ascii_alphanumeric())
        .map(|part| match part.to_ascii_lowercase().as_str() {
            "opus" => 3,
            "sonnet" => 2,
            "haiku" => 1,
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}

fn interactive(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    if lower.split('/').any(|segment| {
        segment
            .strip_prefix("minimax-h")
            .is_some_and(|s| s.as_bytes().first().is_some_and(u8::is_ascii_digit))
            || segment
                .replace('_', "-")
                .strip_prefix("codex-auto-review")
                .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with(['-', ':']))
    }) {
        return false;
    }
    const EXCLUDED: &[&str] = &[
        "image",
        "imagen",
        "imagine",
        "dall-e",
        "jimeng",
        "seedream",
        "video",
        "sora",
        "veo",
        "kling",
        "vidu",
        "seedance",
        "hailuo",
        "embedding",
        "embeddings",
        "tts",
        "whisper",
        "transcribe",
        "moderation",
    ];
    let bytes = lower.as_bytes();
    !EXCLUDED.iter().any(|&word| {
        lower.match_indices(word).any(|(start, _)| {
            let end = start + word.len();
            (start == 0 || b"-_./:".contains(&bytes[start - 1]))
                && (end == bytes.len()
                    || b"-_./:".contains(&bytes[end])
                    || bytes[end].is_ascii_digit())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ModelAvailability::*;

    fn choices(tool: Tool, ids: &[&str]) -> ModelChoices {
        ModelChoices::parse(tool, &serde_json::to_vec(ids).unwrap()).unwrap()
    }

    #[test]
    fn reads_public_ids_only_and_compares_numeric_parts_without_overflow() {
        let body = br#"{"data":[{"id":"gpt-10","owner":"private-note"}," gpt-2 ",
            {"model":"gpt-10"},{"name":"gpt-2000000000000000000000000"}]}"#;
        let parsed = ModelChoices::parse(Tool::Codex, body).unwrap();
        assert_eq!(
            parsed.ids(),
            ["gpt-2", "gpt-10", "gpt-2000000000000000000000000"]
        );
        assert_eq!(parsed.validate_selection("gpt-10"), Ok("gpt-10"));
        assert_eq!(
            parsed.validate_selection("GPT-10"),
            Err(ModelError::NotListed)
        );
        assert!(!format!("{parsed:?}").contains("private-note"));
        let alternate = ModelChoices::parse(Tool::Grok, br#"{"models":["grok-4.6"]}"#).unwrap();
        assert_eq!(alternate.tool(), Tool::Grok);
        assert_eq!(alternate.recommended(), Some("grok-4.6"));
        assert_eq!(
            ModelChoices::parse(Tool::CodexDesktop, body).unwrap_err(),
            ModelError::UnsupportedTool
        );
    }

    #[test]
    fn refuses_partial_or_invalid_lists_before_any_retirement_decision() {
        for body in [
            r#"{"data":["gpt-6-astra"],"has_more":true}"#,
            r#"{"data":["gpt-6-astra"],"total":2}"#,
            r#"{"data":["gpt-6-astra"],"next_cursor":"more"}"#,
            r#"{"data":["gpt-6-astra",{}]}"#,
            r#"{"data":["gpt-6-astra"],"error":{"message":"private-note"}}"#,
            r#"{"data":["gpt-6-astra"],"success":false}"#,
            r#"{"data":[]}"#,
            r#"{"data":true}"#,
            r#"{"data":["gpt-6-astra"]"#,
        ] {
            let error = ModelChoices::parse(Tool::Codex, body.as_bytes()).unwrap_err();
            assert!(!format!("{error:?} {error}").contains("private-note"));
        }
        for body in [
            vec![b' '; MAX_BODY + 1],
            serde_json::to_vec(&vec!["test"; MAX_ENTRIES + 1]).unwrap(),
            serde_json::to_vec(&(0..=MAX_IDS).map(|n| format!("m-{n}")).collect::<Vec<_>>())
                .unwrap(),
        ] {
            assert_eq!(
                ModelChoices::parse(Tool::Claude, &body).unwrap_err(),
                ModelError::TooLarge
            );
        }
    }

    #[test]
    fn rejects_bad_model_names_without_echoing_them() {
        for bad in [
            "",
            "bad\nname",
            "bad name",
            "proxy/sk-test-value",
            "sk-test-value",
            "Bearer:sample",
            "https://example.invalid",
            "gpt-\"7",
            "-other",
        ] {
            assert!(!valid_id(bad));
            let body = serde_json::to_vec(&[bad]).unwrap();
            let error = ModelChoices::parse(Tool::Grok, &body).unwrap_err();
            assert_eq!(error, ModelError::InvalidId);
            assert!(!error.to_string().contains("test-value"));
        }
        assert!(valid_id(&"a".repeat(256)));
        assert!(!valid_id(&"a".repeat(257)));
        assert!(valid_id("vendor/claude-opus-5[1m]"));
        assert!(valid_id("vendor:model_v2@2026+fast"));
    }

    #[test]
    fn explicit_choices_survive_automatic_interactive_filtering() {
        let ids = [
            "gpt-image-2",
            "tts-1",
            "minimax-h3-fast",
            "dall-e-3",
            "whisper-1",
            "grok-imagine-video",
            "vendor/codex_auto_review-v2",
            "text-embeddings-3",
            "sora2",
        ];
        let parsed = choices(Tool::Codex, &ids);
        assert_eq!(parsed.recommended(), None);
        assert_eq!(parsed.validate_selection("gpt-image-2"), Ok("gpt-image-2"));
        assert_eq!(parsed.check("gpt-image-2"), Ok(Available));
        assert_eq!(parsed.check("gpt-5.5"), Ok(Retired { suggestion: None }));
        let custom = choices(
            Tool::Codex,
            &["codex-auto-review", "deepseek-v4-flash", "gpt-5.4"],
        );
        assert_eq!(custom.recommended(), Some("deepseek-v4-flash"));
    }

    #[test]
    fn distinguishes_retirement_absence_and_a_still_listed_model() {
        let models = choices(Tool::Codex, &["gpt-6-astra", "gpt-6.3-astra", "gpt-5.4"]);
        let suggestion = Some("gpt-6.3-astra");
        assert_eq!(models.recommended(), suggestion);
        assert_eq!(models.check("gpt-6-astra"), Ok(Available));
        assert_eq!(models.check("gpt-5.5"), Ok(Retired { suggestion }));
        assert_eq!(models.check("gpt-5.6-sol"), Ok(Unavailable { suggestion }));
        let still_listed = choices(Tool::Codex, &["gpt-5.5", "gpt-6-astra"]);
        assert_eq!(still_listed.check("gpt-5.5"), Ok(Available));
        assert_eq!(still_listed.recommended(), Some("gpt-6-astra"));
        assert_eq!(
            choices(Tool::Codex, &["gpt-5.5", "gpt-image-2"]).recommended(),
            Some("gpt-5.5")
        );
    }

    #[test]
    fn ranks_claude_and_grok_by_version_and_family() {
        let claude = choices(
            Tool::Claude,
            &[
                "claude-haiku-5",
                "claude-opus-4-8",
                "claude-3-5-sonnet-20241022",
                "claude-sonnet-5",
                "claude-sonnet-5-thinking",
            ],
        );
        assert_eq!(claude.recommended(), Some("claude-opus-4-8"));
        assert_eq!(
            claude.check("claude-sonnet-4-5"),
            Ok(Unavailable {
                suggestion: Some("claude-sonnet-5"),
            })
        );
        let newer = choices(Tool::Claude, &["claude-opus-5", "claude-opus-5-5"]);
        assert_eq!(
            newer.check("claude-opus-5"),
            Ok(Upgrade {
                replacement: "claude-opus-5-5"
            })
        );
        let grok = choices(
            Tool::Grok,
            &["grok-3-mini", "grok-4.7", "grok-4.10", "grok-4.10-fast"],
        );
        assert_eq!(grok.recommended(), Some("grok-4.10"));
    }

    #[test]
    fn hints_cannot_invent_availability_or_silently_cross_tiers() {
        let hints = ModelHints {
            default: Some("claude-opus-6"),
            previous: &["gpt-image-2"],
            retired: &["claude-opus-5"],
        };
        let models = ModelChoices::parse_with_hints(
            Tool::Claude,
            br#"["claude-sonnet-5","gpt-image-2"]"#,
            hints,
        )
        .unwrap();
        assert_eq!(models.recommended(), Some("claude-sonnet-5"));
        assert_eq!(
            models.check("claude-opus-5"),
            Ok(Retired { suggestion: None })
        );
        let models = ModelChoices::parse_with_hints(
            Tool::Claude,
            br#"["claude-opus-4-8","claude-sonnet-5"]"#,
            hints,
        )
        .unwrap();
        assert_eq!(
            models.check("claude-opus-5"),
            Ok(Retired {
                suggestion: Some("claude-opus-4-8")
            })
        );
        let invalid = ModelHints {
            default: Some("unsafe name"),
            ..ModelHints::default()
        };
        assert_eq!(
            ModelChoices::parse_with_hints(Tool::Grok, br#"["grok-4.6"]"#, invalid).unwrap_err(),
            ModelError::InvalidHints
        );
    }
}
