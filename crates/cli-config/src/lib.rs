//! Local CLI settings for the isolated workbench. No real home discovery or
//! network access. The UI receives summaries, never parsed configuration.
#![forbid(unsafe_code)]

mod agy;
pub mod auto_apply;
mod claude;
mod claude_desktop;
mod codex;
pub mod deepseek;
mod grok;
pub mod groups;
pub mod instructions;
pub mod key_options;
pub mod managed;
pub mod model_choices;
pub mod official;
mod official_codex;
mod official_profiles;
pub mod post_install;
pub mod project;
pub mod project_note;
mod route_change;
pub mod standing;
pub mod standing_store;
mod workbuddy;
pub mod workspace_plan;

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
        Tool::Claude | Tool::ClaudeDesktop | Tool::AntigravityCli | Tool::AntigravityDesktop => {
            Ok(root)
        }
        Tool::Codex | Tool::CodexDesktop | Tool::Grok | Tool::WorkBuddy => Ok(v1),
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
        Tool::ClaudeDesktop => Profile::ClaudeDesktop,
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
    tool: Tool,
    store: ConfigStore,
    expected: Snapshot,
    files: PreparedFiles,
    model_label: String,
}

enum PreparedFiles {
    Settings {
        main: Zeroizing<String>,
        auth: Option<Zeroizing<String>>,
    },
    ClaudeDesktop(claude_desktop::Preview),
}

impl PreparedFiles {
    fn matches(&self, snapshot: &Snapshot) -> bool {
        match self {
            Self::Settings { main, auth } => {
                snapshot.main() == Some(main.as_str())
                    && snapshot.auth() == auth.as_ref().map(|s| s.as_str())
            }
            Self::ClaudeDesktop(files) => files.matches(snapshot),
        }
    }
}

impl Prepared {
    fn commit(&self) -> Result<()> {
        match &self.files {
            PreparedFiles::Settings { .. } => self.save_settings(|| true),
            PreparedFiles::ClaudeDesktop(files) => self.store.commit_desktop(
                &self.expected,
                &files.desktop,
                &files.developer,
                &files.metadata,
                &files.gateway,
                &files.owner,
            ),
        }
    }
}

/// Bundled planning fallback. It never claims that an account can use the
/// model. A successful model-list check takes precedence over these names.
pub fn default_model(tool: Tool) -> Result<&'static str> {
    match tool {
        Tool::Claude | Tool::ClaudeDesktop => Ok("claude-opus-5-5"),
        Tool::Codex | Tool::CodexDesktop => Ok("gpt-6.3-astra"),
        Tool::WorkBuddy => Ok("gpt-5.2"),
        Tool::AntigravityCli | Tool::AntigravityDesktop => Ok("gemini-4-neon"),
        Tool::Grok => Ok("grok-4.6"),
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
                if deepseek::is_active(&doc) {
                    return Ok(None);
                }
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

pub fn normalized_key(key: &str) -> Result<Zeroizing<String>> {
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
    prepare_checked(base, target, realm, line, key, model, &[])
}

fn prepare_checked(
    base: &Path,
    target: impl Into<Destination>,
    realm: Realm,
    line: Line,
    key: &str,
    model: Option<&str>,
    menu: &[&str],
) -> Result<Prepared> {
    let target = target.into();
    if !menu.is_empty()
        && (target.tool != Tool::AntigravityCli
            || menu.first().copied() != model
            || menu
                .iter()
                .any(|m| !model_choices::valid_id(m) || m.contains(key)))
    {
        return Err("无法核对工具型号，请刷新列表。");
    }
    let tool = target.tool;
    if tool == Tool::AntigravityCli && model.is_none() {
        return Err("请先明确选择已确认可用的 Antigravity 型号。");
    }
    let key = normalized_key(key)?;
    let store = store(base, target)?;
    let expected = store.snapshot()?;
    let original = clean(expected.main());
    let old = if tool == Tool::ClaudeDesktop {
        claude_desktop::previous_model(expected.gateway())?
    } else {
        previous_model(tool, original)?
    };
    let selected = model.or(old.as_deref()).unwrap_or(default_model(tool)?);
    if !model_choices::valid_id(selected) || selected.contains(key.as_str()) {
        return Err("模型标识不符合要求，留空可沿用默认设置。");
    }
    let relay = Relay {
        base_url: endpoint(tool, realm, line)?,
        key: &key,
        model: Some(selected),
    };
    let files = match tool {
        Tool::Claude => {
            let main = Zeroizing::new(claude::render(original, &relay)?);
            if !claude::verify(&main, &relay) {
                return Err("Claude Code 配置复查失败。");
            }
            PreparedFiles::Settings { main, auth: None }
        }
        Tool::ClaudeDesktop => PreparedFiles::ClaudeDesktop(claude_desktop::prepare_isolated(
            &store, &expected, &relay,
        )?),
        Tool::Codex => {
            let (main, auth) = codex::render(original, clean(expected.auth()), &relay)?;
            PreparedFiles::Settings {
                main: Zeroizing::new(main),
                auth: Some(Zeroizing::new(auth)),
            }
        }
        Tool::Grok => {
            let main = Zeroizing::new(grok::render(original, &relay)?);
            if !grok::verify(&main, &relay) {
                return Err("Grok CLI 配置复查失败。");
            }
            PreparedFiles::Settings { main, auth: None }
        }
        Tool::AntigravityCli => {
            let rendered = if menu.is_empty() {
                agy::render(original, &relay)
            } else {
                agy::render_with_models(original, &relay, menu)
            };
            let main = Zeroizing::new(rendered?);
            if !(if menu.is_empty() {
                agy::verify(&main, &relay)
            } else {
                agy::verify_with_models(&main, &relay, menu)
            }) {
                return Err("Antigravity 配置复查失败。");
            }
            PreparedFiles::Settings { main, auth: None }
        }
        Tool::WorkBuddy => {
            let main = Zeroizing::new(workbuddy::render(original, &relay)?);
            if !workbuddy::verify(&main, &relay) {
                return Err("WorkBuddy 配置复查失败。");
            }
            PreparedFiles::Settings { main, auth: None }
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
        tool,
        store,
        expected,
        files,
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
        self.files.matches(&self.expected)
    }

    pub fn apply(self) -> Result<Summary> {
        if self.unchanged() {
            if self.store.snapshot()? != self.expected {
                return Err("配置已发生变化，请重新预览。");
            }
            return Ok(self.before());
        }
        self.commit()?;
        let actual = self.store.snapshot().map_err(|_| MISMATCH)?;
        // Compare the complete file set, including non-credential settings and
        // the Desktop library pointer and ownership marker.
        if !self.files.matches(&actual) {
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
    use xingmang_storage::profile_tx::CLAUDE_DESKTOP_ID;

    const FIRST: &str = "synthetic-first";
    const SECOND: &str = "synthetic-next";
    fn edit(base: &Path, tool: Tool, key: &str) -> Prepared {
        prepare(base, tool, Realm::Xingmang, Line::Direct, key, None).unwrap()
    }

    fn desktop_files(snapshot: &Snapshot) -> [Option<&str>; 5] {
        [
            snapshot.desktop(),
            snapshot.developer(),
            snapshot.metadata(),
            snapshot.gateway(),
            snapshot.owner(),
        ]
    }

    #[test]
    fn desktop_preview_and_restore_do_not_touch_claude_code() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let tool = Tool::ClaudeDesktop;
        let profile = store(base, tool).unwrap();
        let cli = store(base, Tool::Claude).unwrap();
        edit(base, Tool::Claude, SECOND).apply().unwrap();
        let cli_before = cli.snapshot().unwrap();
        assert!(prepare_restore(base, tool).is_err());
        for model in ["gpt-6", "claude-synthetic-first"] {
            assert!(
                prepare(
                    base,
                    tool,
                    Realm::Xingmang,
                    Line::Primary,
                    FIRST,
                    Some(model)
                )
                .is_err()
            );
        }
        let pending = edit(base, tool, FIRST);
        assert_eq!(pending.model_label(), "claude-opus-5-5");
        assert_eq!(pending.before(), Summary::default());
        assert_eq!(inspect(base, tool).unwrap(), Summary::default());
        assert!(!base.join("profiles/claude-desktop").exists());
        let saved = pending.apply().unwrap();
        assert!(saved.has_main && saved.has_auth && saved.has_backup);
        assert_eq!(inspect(base, tool).unwrap(), saved);
        let first = profile.snapshot().unwrap();
        let [desktop, developer, metadata, gateway, owner] =
            desktop_files(&first).map(Option::unwrap);
        for text in [desktop, developer, metadata, owner] {
            assert!(!text.contains(FIRST));
        }
        assert_eq!(claude::parse_json(desktop).unwrap()["deploymentMode"], "3p");
        assert_eq!(
            claude::parse_json(developer).unwrap()["allowDevTools"],
            true
        );
        assert_eq!(
            claude::parse_json(metadata).unwrap()["appliedId"],
            CLAUDE_DESKTOP_ID
        );
        let marker = claude::parse_json(owner).unwrap();
        assert_eq!(marker["id"], CLAUDE_DESKTOP_ID);
        assert_eq!(
            marker["profileDirectory"].as_str(),
            profile.desktop_directory().unwrap().to_str()
        );
        let config = claude::parse_json(gateway).unwrap();
        assert_eq!(config["inferenceGatewayApiKey"], FIRST);
        assert_eq!(
            config["inferenceGatewayBaseUrl"],
            "https://xm-direct.solov.cc"
        );
        let no_change = edit(base, tool, FIRST);
        assert!(no_change.unchanged());
        assert_eq!(no_change.apply().unwrap(), saved);
        assert!(profile.snapshot().unwrap() == first);
        let undone = prepare_restore(base, tool).unwrap().apply().unwrap();
        assert!(!undone.has_main && !undone.has_auth && undone.has_backup);
        assert!(desktop_files(&profile.snapshot().unwrap()) == [None; 5]);
        prepare_restore(base, tool).unwrap().apply().unwrap();
        assert!(desktop_files(&profile.snapshot().unwrap()) == desktop_files(&first));
        assert!(cli.snapshot().unwrap() == cli_before);
    }

    #[test]
    fn desktop_gateway_only_edits_keep_the_model_and_can_be_undone() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let tool = Tool::ClaudeDesktop;
        let profile = store(base, tool).unwrap();
        let model = "claude-sonnet-test";
        let pending = prepare(
            base,
            tool,
            Realm::Xingmang,
            Line::Direct,
            FIRST,
            Some(model),
        )
        .unwrap();
        assert_eq!(pending.model_label(), model);
        pending.apply().unwrap();
        let first = profile.snapshot().unwrap();
        let rotation = edit(base, tool, SECOND);
        assert_eq!(rotation.model_label(), "沿用原型号");
        assert!(!rotation.unchanged());
        rotation.apply().unwrap();
        let second = profile.snapshot().unwrap();
        assert!(second.main() == first.main() && second.auth() == first.auth());
        assert!(second.gateway().unwrap().contains(SECOND));
        assert!(!second.gateway().unwrap().contains(FIRST));
        let change = prepare(base, tool, Realm::Legacy, Line::Primary, SECOND, None).unwrap();
        assert!(!change.unchanged());
        change.apply().unwrap();
        let current = profile.snapshot().unwrap();
        let config = claude::parse_json(current.gateway().unwrap()).unwrap();
        assert_eq!(config["inferenceGatewayBaseUrl"], "https://api.solov.cc");
        assert_eq!(config["inferenceModels"], serde_json::json!([model]));
        prepare_restore(base, tool).unwrap().apply().unwrap();
        assert!(desktop_files(&profile.snapshot().unwrap()) == desktop_files(&second));
    }

    #[test]
    fn each_desktop_file_invalidates_stale_saves_noops_and_restores() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let tool = Tool::ClaudeDesktop;
        let profile = store(base, tool).unwrap();
        edit(base, tool, FIRST).apply().unwrap();
        let dir = profile.desktop_directory().unwrap();
        for path in [
            dir.join("claude_desktop_config.json"),
            dir.join("developer_settings.json"),
            dir.join("configLibrary/_meta.json"),
            dir.join("configLibrary")
                .join(format!("{CLAUDE_DESKTOP_ID}.json")),
            base.join("profiles/claude-desktop/.owner.json"),
        ] {
            let same = edit(base, tool, FIRST);
            assert!(same.unchanged());
            let update = edit(base, tool, SECOND);
            let restore = prepare_restore(base, tool).unwrap();
            let text = fs::read_to_string(&path).unwrap();
            fs::write(&path, format!("{text} ")).unwrap();
            let changed = profile.snapshot().unwrap();
            assert!(same.apply().is_err());
            assert!(update.apply().is_err());
            assert!(restore.apply().is_err());
            assert!(profile.snapshot().unwrap() == changed);
            assert!(!edit(base, tool, FIRST).unchanged());
            fs::write(&path, text).unwrap();
        }
    }

    #[test]
    fn copied_desktop_ownership_is_rejected_without_echoing_secrets() {
        let source = tempdir().unwrap();
        let target = tempdir().unwrap();
        let tool = Tool::ClaudeDesktop;
        edit(source.path(), tool, FIRST).apply().unwrap();
        let original = store(source.path(), tool).unwrap().snapshot().unwrap();
        let [desktop, developer, metadata, gateway, owner] =
            desktop_files(&original).map(Option::unwrap);
        let profile = store(target.path(), tool).unwrap();
        profile
            .commit_desktop(
                &profile.snapshot().unwrap(),
                desktop,
                developer,
                metadata,
                gateway,
                owner,
            )
            .unwrap();
        let copied = profile.snapshot().unwrap();
        let result = prepare(
            target.path(),
            tool,
            Realm::Legacy,
            Line::Direct,
            SECOND,
            None,
        );
        let message = result.err().unwrap();
        assert!(message.contains("归属") && !message.contains(FIRST) && !message.contains(SECOND));
        assert!(profile.snapshot().unwrap() == copied);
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
                for tool in xingmang_tool_planner::TOOLS {
                    let ending = match tool {
                        Tool::Claude
                        | Tool::ClaudeDesktop
                        | Tool::AntigravityCli
                        | Tool::AntigravityDesktop => "",
                        Tool::Codex | Tool::CodexDesktop | Tool::Grok | Tool::WorkBuddy => "/v1",
                    };
                    assert_eq!(
                        endpoint(tool, realm, line).unwrap(),
                        format!("https://{domain}{suffix}.solov.cc{ending}")
                    );
                }
            }
        }
        assert_eq!(
            default_model(Tool::ClaudeDesktop),
            default_model(Tool::Claude)
        );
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
