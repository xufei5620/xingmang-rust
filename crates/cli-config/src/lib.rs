//! Local CLI settings for the isolated workbench. No real home discovery or
//! network access. The UI receives summaries, never parsed configuration.
#![forbid(unsafe_code)]

mod agy;
mod claude;
mod codex;
mod grok;
pub mod model_choices;
mod workbuddy;

use std::path::Path;
use xingmang_account_core::Realm;
use xingmang_route_policy::Line;
use xingmang_storage::profile_tx::{ConfigStore, Profile, Snapshot};
use xingmang_tool_planner::Tool;
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, &'static str>;
const UNSUPPORTED: &str = "这项工具还不支持预览配置。";
const MISMATCH: &str = "写入后复查未通过，请检查配置和上一次备份。";
pub const TOOLS: [Tool; 3] = [Tool::Claude, Tool::Codex, Tool::Grok];

struct Relay<'a> {
    base_url: &'static str,
    key: &'a str,
    model: Option<&'a str>,
}

/// Address is determined by the account realm and the current line, never by
/// editable text. Configuring a target does not imply network connectivity.
pub fn endpoint(tool: Tool, realm: Realm, line: Line) -> Result<&'static str> {
    let (root, v1) = match (realm, line) {
        (Realm::Xingmang, Line::Primary) => ("https://xm.solov.cc", "https://xm.solov.cc/v1"),
        (Realm::Xingmang, Line::Direct) => (
            "https://xm-direct.solov.cc",
            "https://xm-direct.solov.cc/v1",
        ),
        (Realm::Legacy, Line::Primary) => ("https://api.solov.cc", "https://api.solov.cc/v1"),
        (Realm::Legacy, Line::Direct) => (
            "https://api-direct.solov.cc",
            "https://api-direct.solov.cc/v1",
        ),
    };
    match tool {
        Tool::Claude | Tool::AntigravityCli | Tool::AntigravityDesktop => Ok(root),
        Tool::Codex | Tool::CodexDesktop | Tool::Grok | Tool::WorkBuddy => Ok(v1),
        _ => Err(UNSUPPORTED),
    }
}

/// WorkBuddy editions have distinct storage. The CLI and desktop editions
/// of Codex and Antigravity respectively use one configuration each.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Destination {
    tool: Tool,
    international: bool,
}
impl From<Tool> for Destination {
    fn from(tool: Tool) -> Self {
        let tool = match tool {
            Tool::CodexDesktop => Tool::Codex,
            Tool::AntigravityDesktop => Tool::AntigravityCli,
            t => t,
        };
        Self {
            tool,
            international: false,
        }
    }
}
impl Destination {
    pub fn international_workbuddy() -> Self {
        Self {
            tool: Tool::WorkBuddy,
            international: true,
        }
    }
}

fn store(base: &Path, target: impl Into<Destination>) -> Result<ConfigStore> {
    let target = target.into();
    let kind = match target.tool {
        Tool::Claude => Profile::Claude,
        Tool::Codex => Profile::Codex,
        Tool::Grok => Profile::Grok,
        Tool::AntigravityCli => Profile::Antigravity,
        Tool::WorkBuddy if target.international => Profile::WorkBuddyInternational,
        Tool::WorkBuddy => Profile::WorkBuddy,
        _ => return Err(UNSUPPORTED),
    };
    Ok(ConfigStore::new(base.to_owned(), kind))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub has_main: bool,
    pub has_auth: bool,
    pub has_backup: bool,
}
impl From<&Snapshot> for Summary {
    fn from(value: &Snapshot) -> Self {
        Self {
            has_main: value.main().is_some(),
            has_auth: value.auth().is_some(),
            has_backup: value.has_backup(),
        }
    }
}

pub fn inspect(base: &Path, tool: impl Into<Destination>) -> Result<Summary> {
    Ok(Summary::from(&store(base, tool)?.snapshot()?))
}

fn clean(value: Option<&str>) -> Option<&str> {
    value.map(|s| s.strip_prefix('\u{feff}').unwrap_or(s))
}

/// Keep both the original bytes and the replacement private until the user
/// confirms. The move-only value cannot be logged, reused or sent to another tool.
pub struct Prepared {
    store: ConfigStore,
    expected: Snapshot,
    main: Zeroizing<String>,
    auth: Option<Zeroizing<String>>,
    model_label: String,
}

/// Bundled planning fallback. It never claims that an account can use the
/// model. A successful model-list check takes precedence over these names.
pub fn default_model(tool: Tool) -> Result<&'static str> {
    match tool {
        Tool::Claude => Ok("claude-opus-5-5"),
        Tool::Codex | Tool::CodexDesktop => Ok("gpt-6.3-astra"),
        Tool::WorkBuddy => Ok("gpt-5.2"),
        Tool::AntigravityCli | Tool::AntigravityDesktop => Ok("gemini-4-neon"),
        Tool::Grok => Ok("grok-4.6"),
        _ => Err(UNSUPPORTED),
    }
}

fn previous_model(tool: Tool, original: Option<&str>) -> Result<Option<String>> {
    let Some(input) = original else {
        return Ok(None);
    };
    let invalid = "原有的型号配置无法识别，请检查后重试。";
    let selected = match tool {
        Tool::Claude => {
            let settings = claude::parse_json(input)?;
            settings
                .get("model")
                .map(|v| v.as_str().map(str::to_owned).ok_or(invalid))
                .transpose()?
        }
        Tool::AntigravityCli => {
            let settings = claude::parse_json(input)?;
            settings
                .get("models")
                .and_then(|s| s.get("defaultModelId"))
                .and_then(|v| v.as_str())
                .map(str::to_owned)
        }
        Tool::WorkBuddy => None,
        Tool::Codex | Tool::Grok => {
            let doc = input
                .parse::<toml_edit::DocumentMut>()
                .map_err(|_| invalid)?;
            let model = if tool == Tool::Codex {
                // A custom catalog is meaningful only with its external file.
                // Never follow it out of this isolated, app-owned profile.
                if doc.contains_key("model_catalog_json") {
                    return Err("发现自定义模型目录，预览区不会读取外部路径，已保留原配置。");
                }
                doc.get("model")
            } else {
                let alias = doc
                    .get("models")
                    .and_then(|m| m.get("default"))
                    .and_then(|m| m.as_str())
                    .unwrap_or("grok");
                doc.get("model")
                    .and_then(|m| m.get(alias))
                    .and_then(|m| m.get("model"))
            };
            model
                .map(|v| v.as_str().map(str::to_owned).ok_or(invalid))
                .transpose()?
        }
        _ => return Err(UNSUPPORTED),
    };
    Ok(selected.filter(|s| !s.trim().is_empty()))
}

fn normalized_key(key: &str) -> Result<Zeroizing<String>> {
    let trim = |c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '\u{feff}' | '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}'
            )
    };
    let key = key.trim_matches(trim);
    if !(8..=4096).contains(&key.len())
        || !key.bytes().all(|b| b.is_ascii_graphic())
        || key.contains('*')
        || key.contains("...")
    {
        return Err("请填写完整密钥，不能包含空白、星号或控制字符。");
    }
    Ok(Zeroizing::new(key.to_owned()))
}

pub fn prepare(
    base: &Path,
    target: impl Into<Destination>,
    realm: Realm,
    line: Line,
    key: &str,
    model: Option<&str>,
) -> Result<Prepared> {
    let target = target.into();
    let tool = target.tool;
    if tool == Tool::AntigravityCli && model.is_none() {
        return Err("请先明确选择已确认可用的 Antigravity 型号。");
    }
    let key = normalized_key(key)?;
    let store = store(base, target)?;
    let expected = store.snapshot()?;
    let original = clean(expected.main());
    let old = previous_model(tool, original)?;
    let selected = model.or(old.as_deref()).unwrap_or(default_model(tool)?);
    if !model_choices::valid_id(selected) || selected.contains(key.as_str()) {
        return Err("模型标识不符合要求，留空可沿用默认设置。");
    }
    let relay = Relay {
        base_url: endpoint(tool, realm, line)?,
        key: &key,
        model: Some(selected),
    };
    let (main, auth) = match tool {
        Tool::Claude => {
            let main = Zeroizing::new(claude::render(original, &relay)?);
            if !claude::verify(&main, &relay) {
                return Err("Claude Code 配置复查失败。");
            }
            (main, None)
        }
        Tool::Codex => {
            let (main, auth) = codex::render(original, clean(expected.auth()), &relay)?;
            (Zeroizing::new(main), Some(Zeroizing::new(auth)))
        }
        Tool::Grok => {
            let main = Zeroizing::new(grok::render(original, &relay)?);
            if !grok::verify(&main, &relay) {
                return Err("Grok CLI 配置复查失败。");
            }
            (main, None)
        }
        Tool::AntigravityCli => {
            let main = Zeroizing::new(agy::render(original, &relay)?);
            if !agy::verify(&main, &relay) {
                return Err("Antigravity 配置复查失败。");
            }
            (main, None)
        }
        Tool::WorkBuddy => {
            let main = Zeroizing::new(workbuddy::render(original, &relay)?);
            if !workbuddy::verify(&main, &relay) {
                return Err("WorkBuddy 配置复查失败。");
            }
            (main, None)
        }
        _ => return Err(UNSUPPORTED),
    };
    // Only echo the explicit choice or the shipped default. A value read
    // from disk may be unrelated private data even if it parses as a name.
    let model_label = if model.is_none() && old.is_some() {
        "沿用原型号".to_owned()
    } else {
        selected.to_owned()
    };
    Ok(Prepared {
        store,
        expected,
        main,
        auth,
        model_label,
    })
}

impl Prepared {
    pub fn model_label(&self) -> &str {
        &self.model_label
    }

    pub fn before(&self) -> Summary {
        Summary::from(&self.expected)
    }

    pub fn unchanged(&self) -> bool {
        self.expected.main() == Some(self.main.as_str())
            && self.expected.auth() == self.auth.as_ref().map(|s| s.as_str())
    }

    pub fn apply(self) -> Result<Summary> {
        if self.unchanged() {
            if self.store.snapshot()? != self.expected {
                return Err("配置已发生变化，请重新预览。");
            }
            return Ok(self.before());
        }
        let auth = self.auth.as_ref().map(|s| s.as_str());
        self.store.commit(&self.expected, &self.main, auth)?;
        let actual = self.store.snapshot().map_err(|_| MISMATCH)?;
        // The replacement was parsed and checked above. An exact reread also
        // catches any concurrent changes to unrelated fields or to auth.json.
        if actual.main() != Some(self.main.as_str()) || actual.auth() != auth {
            return Err(MISMATCH);
        }
        Ok(Summary::from(&actual))
    }
}

pub struct Restore {
    store: ConfigStore,
    expected: Snapshot,
}

pub fn prepare_restore(base: &Path, tool: impl Into<Destination>) -> Result<Restore> {
    let store = store(base, tool)?;
    let expected = store.snapshot()?;
    if !expected.has_backup() {
        return Err("这项工具还没有可以恢复的配置。");
    }
    Ok(Restore { store, expected })
}

impl Restore {
    pub fn apply(self) -> Result<Summary> {
        self.store.restore(&self.expected)?;
        Ok(Summary::from(&self.store.snapshot().map_err(|_| MISMATCH)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    const FIRST: &str = "synthetic-first";
    const SECOND: &str = "synthetic-next";
    fn edit(base: &Path, tool: Tool, key: &str) -> Prepared {
        prepare(base, tool, Realm::Xingmang, Line::Direct, key, None).unwrap()
    }

    #[test]
    fn preview_only_displays_an_explicit_model_or_known_default() {
        let tmp = tempdir().unwrap();
        let get = |model: Option<&str>| {
            prepare(
                tmp.path(),
                Tool::Codex,
                Realm::Xingmang,
                Line::Direct,
                FIRST,
                model,
            )
        };
        assert_eq!(
            get(None).unwrap().model_label(),
            default_model(Tool::Codex).unwrap()
        );
        assert!(get(Some(FIRST)).is_err());
        let change = get(Some("custom-model-1")).unwrap();
        assert_eq!(change.model_label(), "custom-model-1");
        change.apply().unwrap();
        assert_eq!(get(None).unwrap().model_label(), "沿用原型号");
    }

    #[test]
    fn every_supported_target_has_the_right_suffix_and_realm() {
        for (realm, domain) in [(Realm::Xingmang, "xm"), (Realm::Legacy, "api")] {
            for (line, suffix) in [(Line::Direct, "-direct"), (Line::Primary, "")] {
                for tool in TOOLS {
                    let ending = if tool == Tool::Claude { "" } else { "/v1" };
                    assert_eq!(
                        endpoint(tool, realm, line).unwrap(),
                        format!("https://{domain}{suffix}.solov.cc{ending}")
                    );
                }
            }
        }
        assert!(endpoint(Tool::ClaudeDesktop, Realm::Legacy, Line::Direct).is_err());
    }

    #[test]
    fn three_isolated_profiles_can_be_changed_and_reverted_independently() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        for tool in TOOLS {
            let pending = edit(base, tool, FIRST);
            assert_eq!(pending.before(), Summary::default());
            assert_eq!(inspect(base, tool).unwrap(), Summary::default());
            let done = pending.apply().unwrap();
            assert!(done.has_main && done.has_backup);
            assert_eq!(done.has_auth, tool == Tool::Codex);
            let read = || store(base, tool).unwrap().snapshot().unwrap();
            let has = |key| {
                let state = read();
                state.auth().or(state.main()).unwrap().contains(key)
            };
            assert!(has(FIRST));
            edit(base, tool, SECOND).apply().unwrap();
            assert!(has(SECOND));
            prepare_restore(base, tool).unwrap().apply().unwrap();
            assert!(has(FIRST));
            prepare_restore(base, tool).unwrap().apply().unwrap();
            assert!(has(SECOND));
        }
        assert_eq!(fs::read_dir(base).unwrap().count(), 1);
        assert_eq!(fs::read_dir(base.join("profiles")).unwrap().count(), 3);
    }

    #[test]
    fn concurrent_save_invalidates_both_editor_and_restore() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let tool = Tool::Codex;
        edit(base, tool, FIRST).apply().unwrap();
        let draft = edit(base, tool, "synthetic-ignored");
        let undo = prepare_restore(base, tool).unwrap();
        edit(base, tool, SECOND).apply().unwrap();
        assert!(draft.apply().is_err());
        assert!(undo.apply().is_err());
        let current = store(base, tool).unwrap().snapshot().unwrap();
        assert!(current.auth().unwrap().contains(SECOND));
    }

    #[test]
    fn malformed_input_has_no_side_effects_and_is_never_reflected() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        for key in ["", "secret part", "bad\nvalue", "masked******"] {
            let result = prepare(base, Tool::Claude, Realm::Legacy, Line::Direct, key, None);
            assert!(result.is_err());
            if !key.is_empty() {
                assert!(!result.err().unwrap().contains(key));
            }
        }
        assert!(
            prepare(
                base,
                Tool::Grok,
                Realm::Legacy,
                Line::Direct,
                FIRST,
                Some("bad\nmodel")
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(base).unwrap().count(), 0);
    }

    #[test]
    fn codex_duplicate_auth_and_utf8_bom() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let tool = Tool::Codex;
        let profile = store(base, tool).unwrap();
        profile
            .commit(
                &profile.snapshot().unwrap(),
                "\u{feff}# existing\n",
                Some(r#"{"dup":1,"dup":2}"#),
            )
            .unwrap();
        assert!(prepare(base, tool, Realm::Legacy, Line::Primary, FIRST, None).is_err());
        profile
            .commit(
                &profile.snapshot().unwrap(),
                "\u{feff}# existing\n",
                Some("\u{feff}{}"),
            )
            .unwrap();
        edit(base, tool, FIRST).apply().unwrap();
        assert!(
            profile
                .snapshot()
                .unwrap()
                .main()
                .unwrap()
                .contains("# existing")
        );
    }

    #[test]
    fn line_change_keeps_model_and_never_expands_permissions() {
        for tool in TOOLS {
            let tmp = tempdir().unwrap();
            let base = tmp.path();
            edit(base, tool, FIRST).apply().unwrap();
            let read = || store(base, tool).unwrap().snapshot().unwrap();
            let first = read();
            let text = first.main().unwrap();
            assert!(text.contains(default_model(tool).unwrap()));
            for value in ["bypassPermissions", "danger-full-access", "approval_policy"] {
                assert!(!text.contains(value));
            }
            if tool == Tool::Codex {
                for item in [
                    "instant_interrupt = false",
                    "defer_mailbox_preemption = true",
                    "daemon_auto_start = false",
                    "supports_websockets = true",
                ] {
                    assert!(text.contains(item));
                }
            }
            prepare(
                base,
                tool,
                Realm::Xingmang,
                Line::Direct,
                SECOND,
                Some("custom-model"),
            )
            .unwrap()
            .apply()
            .unwrap();
            prepare(
                base,
                tool,
                Realm::Xingmang,
                Line::Primary,
                "\u{200b}  synthetic-first\u{feff}",
                None,
            )
            .unwrap()
            .apply()
            .unwrap();
            let next = read();
            assert!(next.main().unwrap().contains("custom-model"));
            assert!(next.main().unwrap().contains("https://xm.solov.cc"));
            assert_eq!(
                normalized_key("\u{200b}  synthetic-first\u{feff}")
                    .unwrap()
                    .as_str(),
                FIRST
            );
        }
    }

    #[test]
    fn catalog_outside_preview_stops_the_whole_pair_before_commit() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let profile = store(base, Tool::Codex).unwrap();
        profile
            .commit(
                &profile.snapshot().unwrap(),
                "model_catalog_json = '../missing.json'\n",
                Some("{}"),
            )
            .unwrap();
        let before = profile.snapshot().unwrap();
        assert!(
            prepare(
                base,
                Tool::Codex,
                Realm::Xingmang,
                Line::Direct,
                FIRST,
                None
            )
            .is_err()
        );
        assert!(profile.snapshot().unwrap() == before);
    }

    #[test]
    fn editions_use_only_their_intended_preview_roots() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let mode = Line::Direct;
        prepare(
            base,
            Tool::AntigravityCli,
            Realm::Xingmang,
            mode,
            FIRST,
            Some("gemini-4-neon"),
        )
        .unwrap()
        .apply()
        .unwrap();
        assert!(inspect(base, Tool::AntigravityDesktop).unwrap().has_main);
        assert!(!inspect(base, Tool::CodexDesktop).unwrap().has_main);
        edit(base, Tool::Codex, FIRST).apply().unwrap();
        assert!(inspect(base, Tool::CodexDesktop).unwrap().has_auth);
        let international = Destination::international_workbuddy();
        edit(base, Tool::WorkBuddy, FIRST).apply().unwrap();
        assert!(!inspect(base, international).unwrap().has_main);
        prepare(
            base,
            international,
            Realm::Legacy,
            Line::Primary,
            SECOND,
            None,
        )
        .unwrap()
        .apply()
        .unwrap();
        let first = store(base, Tool::WorkBuddy).unwrap().snapshot().unwrap();
        assert!(first.main().unwrap().contains(FIRST));
        assert!(!first.main().unwrap().contains(SECOND));
        prepare_restore(base, international)
            .unwrap()
            .apply()
            .unwrap();
        assert!(inspect(base, Tool::WorkBuddy).unwrap().has_main);
    }
    #[test]
    fn duplicate_saves_do_not_displace_the_recoverable_copy() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        edit(base, Tool::Codex, FIRST).apply().unwrap();
        let same = edit(base, Tool::Codex, FIRST);
        assert!(same.unchanged());
        same.apply().unwrap();
        prepare_restore(base, Tool::Codex).unwrap().apply().unwrap();
        assert!(!inspect(base, Tool::Codex).unwrap().has_main);
    }
}
