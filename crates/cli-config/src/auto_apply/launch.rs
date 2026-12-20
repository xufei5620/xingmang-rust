//! Launch checks are read-only. A well-formed relay configuration alone is
//! never evidence that the signed-in account owns it.
mod home;
use super::ownership::{Origin, Ownership};
use crate::{
    Relay, Result, agy, claude, codex, endpoint, grok, model_choices, normalized_key,
    post_install::Scope, previous_model, store,
};
pub use home::{HomePlan, TerminalHome};
use std::path::Path;
use xingmang_account_core::Realm;
use xingmang_route_policy::Line;
use xingmang_storage::profile_tx::{ConfigStore, Snapshot, SnapshotPin};
use xingmang_tool_planner::Tool;
use zeroize::Zeroizing;

const RESELECT: &str = "请重新关联或选择当前账号的密钥";

/// The confirmation holds a version pin and display fields. It never keeps a
/// copy of the configuration, authentication file or request credential.
pub struct LaunchProfile {
    tool: Tool,
    scope: Scope,
    line: Line,
    model: String,
    origin: Origin,
    revision: u64,
    store: ConfigStore,
    pin: SnapshotPin,
}

impl LaunchProfile {
    pub fn tool(&self) -> Tool {
        self.tool
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn line(&self) -> Line {
        self.line
    }

    pub fn realm(&self) -> Realm {
        self.scope.account.realm()
    }

    pub fn key_id(&self) -> Option<u64> {
        match self.origin {
            Origin::Automatic(id) => id,
            Origin::Selected(id) => Some(id),
        }
    }

    pub fn pin(&self) -> &SnapshotPin {
        &self.pin
    }

    /// Compare the freshly checked account key against the exact confirmed
    /// file version. The host supplies the expected value, never the UI.
    pub fn matches_key(&self, expected: &str) -> Result<bool> {
        let files = self.checked_files()?;
        let key = read_key(&files, self.tool).ok_or(RESELECT)?;
        Ok(key.as_str() == expected)
    }

    fn checked_files(&self) -> Result<Snapshot> {
        let files = self.store.snapshot().map_err(|_| RESELECT)?;
        (files.pin() == self.pin).then_some(files).ok_or(RESELECT)
    }

    /// File-version check only. A session change requires `still_owned`.
    pub fn current(&self) -> Result<()> {
        self.checked_files().map(drop)
    }

    /// Call immediately before launch with the live session, even if the
    /// configuration is byte-for-byte identical to the preview.
    pub fn still_owned(&self, scope: Scope, book: &Ownership) -> Result<()> {
        if self.scope != scope {
            return Err(RESELECT);
        }
        let files = self.checked_files()?;
        if book.lookup(scope, self.tool, &files) != Some((self.revision, self.line, self.origin)) {
            return Err(RESELECT);
        }
        Ok(())
    }
}

pub fn capture(base: &Path, tool: Tool, scope: Scope, book: &Ownership) -> Result<LaunchProfile> {
    if !matches!(
        tool,
        Tool::Claude | Tool::Codex | Tool::Grok | Tool::AntigravityCli
    ) {
        return Err(RESELECT);
    }
    let store = store(base, tool).map_err(|_| RESELECT)?;
    let files = store.snapshot().map_err(|_| RESELECT)?;
    let (revision, line, origin) = book.lookup(scope, tool, &files).ok_or(RESELECT)?;
    let model = verified_model(&files, tool, scope.account.realm(), line).ok_or(RESELECT)?;
    Ok(LaunchProfile {
        tool,
        scope,
        line,
        model,
        origin,
        revision,
        store,
        pin: files.pin(),
    })
}

fn read_key(files: &Snapshot, tool: Tool) -> Option<Zeroizing<String>> {
    let checked = |key: &str| {
        normalized_key(key)
            .ok()
            .filter(|value| value.as_str() == key)
    };
    match tool {
        Tool::Claude => {
            let config = claude::parse_json(files.main()?).ok()?;
            checked(config["env"]["ANTHROPIC_AUTH_TOKEN"].as_str()?)
        }
        Tool::Codex => {
            let config = claude::parse_json(files.auth()?).ok()?;
            checked(config["OPENAI_API_KEY"].as_str()?)
        }
        Tool::Grok => {
            let config = files.main()?.parse::<toml_edit::DocumentMut>().ok()?;
            let alias = config.get("models")?.get("default")?.as_str()?;
            checked(config.get("model")?.get(alias)?.get("api_key")?.as_str()?)
        }
        Tool::AntigravityCli => {
            let config = claude::parse_json(files.main()?).ok()?;
            checked(config["gateway"]["apiKey"].as_str()?)
        }
        _ => None,
    }
}

// Read the model from the active entry, never a fallback. The destination
// always comes from the trusted session and its recorded line.
fn verified_model(files: &Snapshot, tool: Tool, realm: Realm, line: Line) -> Option<String> {
    let main = files.main()?;
    let model = previous_model(tool, Some(main)).ok()??;
    let key = read_key(files, tool)?;
    if !model_choices::valid_id(&model) || model.contains(key.as_str()) {
        return None;
    }
    let relay = Relay {
        base_url: endpoint(tool, realm, line).ok()?,
        key: &key,
        model: Some(&model),
    };
    let verified = match tool {
        Tool::Claude => claude::verify(main, &relay),
        Tool::Codex => codex::verify(main, files.auth()?, &relay),
        Tool::Grok => grok::verify(main, &relay),
        Tool::AntigravityCli => {
            let config = claude::parse_json(main).ok()?;
            let menu = config["models"]["list"]
                .as_array()?
                .iter()
                .map(|entry| entry["modelId"].as_str())
                .collect::<Option<Vec<_>>>()?;
            menu.first().copied() == Some(model.as_str())
                && agy::verify_with_models(main, &relay, &menu)
        }
        _ => false,
    };
    verified.then_some(model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auto_apply::{Material, Request};
    use std::{fs, sync::atomic::AtomicBool};
    use tempfile::tempdir;
    use xingmang_account_core::AccountId;

    const KEY: &str = "synthetic-launch-fixture";
    const CLI: [Tool; 4] = [Tool::Claude, Tool::Codex, Tool::Grok, Tool::AntigravityCli];

    fn login() -> Scope {
        Scope {
            account: AccountId::new(Realm::Legacy, 17).unwrap(),
            generation: 3,
        }
    }

    fn linked(base: &Path, tool: Tool) -> Ownership {
        let book = Ownership::default();
        let result = book.sync(
            base,
            Request::installed(tool, login(), 8),
            Line::Primary,
            || true,
            &AtomicBool::new(false),
            || {
                Ok(Material {
                    key: Zeroizing::new(KEY.to_owned()),
                    key_id: (tool == Tool::Codex).then_some(42),
                    model: Some(crate::default_model(tool)?.to_owned()),
                    menu: if tool == Tool::AntigravityCli {
                        vec!["gemini-4-neon".to_owned(), "gemini-4-carbon".to_owned()]
                    } else {
                        vec![]
                    },
                })
            },
        );
        assert!(result.report.linked());
        book
    }

    #[test]
    fn confirmed_launch_isolates_each_cli_and_copies_only_the_managed_advice() {
        use crate::{instructions::Editor, standing};
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        for tool in CLI {
            let book = linked(base, tool);
            let (folder, original, advice) = match tool {
                Tool::Claude => ("claude", "settings.json", Some("CLAUDE.md")),
                Tool::Codex => ("codex", "config.toml", Some(standing::OVERRIDE)),
                Tool::Grok => ("grok", "config.toml", Some(standing::AGENTS)),
                _ => ("antigravity", "config.json", None),
            };
            let dir = base.join("profiles").join(folder);
            if let Some(name) = advice {
                fs::write(dir.join(name), "unrelated personal text\n").unwrap();
                let editor = Editor::open(base).unwrap();
                assert!(
                    editor
                        .review("保留测试")
                        .unwrap()
                        .apply()
                        .unwrap()
                        .remembered
                );
            }
            let profile = capture(base, tool, login(), &book).unwrap();
            let plan = HomePlan::capture(&profile, base).unwrap();
            let home = plan.prepare(&profile, base, || true).unwrap();
            let run = home.path().join(if advice.is_none() {
                ".gemini/config".to_owned()
            } else {
                format!(".{folder}")
            });
            assert!(fs::read(run.join(original)).unwrap() == fs::read(dir.join(original)).unwrap());
            assert!(!run.starts_with(&dir));
            if let Some(name) = advice {
                let text = fs::read_to_string(run.join(name)).unwrap();
                assert!(text.contains("保留测试") && !text.contains("personal"));
                fs::write(dir.join(name), "new text").unwrap();
                assert!(plan.check().is_err());
                assert!(HomePlan::capture(&profile, base).is_err());
            }
        }
    }

    #[test]
    fn language_seed_and_preference_versions_are_checked_at_confirmation() {
        use crate::{instructions::Editor, standing, standing_store};
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let tool = Tool::Codex;
        let book = linked(base, tool);
        assert!(standing_store::managed_language_present(base, tool));
        let p = capture(base, tool, login(), &book).unwrap();
        let plan = HomePlan::capture(&p, base).unwrap();
        assert!(plan.prepare(&p, base, || false).is_err());
        assert!(!base.join("terminals").exists());
        let home = plan.prepare(&p, base, || true).unwrap();
        assert_eq!(
            fs::read_to_string(home.path().join(".codex/AGENTS.md")).unwrap(),
            standing::LANGUAGE
        );
        drop(home);
        Editor::open(base)
            .unwrap()
            .review("test")
            .unwrap()
            .apply()
            .unwrap();
        assert!(plan.prepare(&p, base, || true).is_err());
    }

    #[test]
    fn reads_only_the_installed_cli_and_does_not_require_an_automatic_key_id() {
        for tool in CLI {
            let tmp = tempdir().unwrap();
            let base = tmp.path();
            let book = linked(base, tool);
            let config = store(base, tool).unwrap();
            let before = config.snapshot().unwrap();
            let profile = capture(base, tool, login(), &book).unwrap();
            assert_eq!(profile.tool(), tool);
            assert_eq!(profile.realm(), Realm::Legacy);
            assert_eq!(profile.line(), Line::Primary);
            assert_eq!(profile.model(), crate::default_model(tool).unwrap());
            assert_eq!(profile.key_id(), (tool == Tool::Codex).then_some(42));
            assert!(profile.pin() == &before.pin());
            assert_eq!(profile.matches_key(KEY), Ok(true));
            assert_eq!(profile.matches_key("another-synthetic-key"), Ok(false));
            assert_eq!(profile.matches_key(&format!(" {KEY} ")), Ok(false));
            profile.current().unwrap();
            profile.still_owned(login(), &book).unwrap();
            assert!(config.snapshot().unwrap() == before);
            for other in xingmang_tool_planner::TOOLS
                .into_iter()
                .filter(|t| *t != tool)
            {
                assert_eq!(capture(base, other, login(), &book).err(), Some(RESELECT));
            }
        }
    }

    #[test]
    fn selected_key_uses_the_active_grok_alias_and_the_recorded_account_line() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let tool = Tool::Grok;
        let config = store(base, tool).unwrap();
        config
            .commit(
                &config.snapshot().unwrap(),
                "[models]\ndefault = 'team.alias'\n[model.'team.alias']\nmodel = 'old-model'\n",
                None,
            )
            .unwrap();
        crate::prepare(
            base,
            tool,
            Realm::Xingmang,
            Line::Direct,
            KEY,
            Some("grok-custom"),
        )
        .unwrap()
        .apply()
        .unwrap();
        let files = config.snapshot().unwrap();
        let scope = Scope {
            account: AccountId::new(Realm::Xingmang, 17).unwrap(),
            ..login()
        };
        let book = Ownership::default();
        // A manually entered relay is not authorization, even at the right URL.
        assert_eq!(capture(base, tool, scope, &book).err(), Some(RESELECT));
        for (owner, line) in [(login(), Line::Direct), (scope, Line::Primary)] {
            book.confirm(owner, tool, &files, line, Origin::Selected(7))
                .unwrap();
            assert_eq!(capture(base, tool, owner, &book).err(), Some(RESELECT));
        }
        book.confirm(scope, tool, &files, Line::Direct, Origin::Selected(7))
            .unwrap();
        let profile = capture(base, tool, scope, &book).unwrap();
        assert_eq!(profile.model(), "grok-custom");
        assert_eq!(profile.key_id(), Some(7));
        assert_eq!(profile.matches_key(KEY), Ok(true));
        assert_eq!(profile.realm(), Realm::Xingmang);
        assert_eq!(profile.line(), Line::Direct);
        profile.still_owned(scope, &book).unwrap();
    }

    #[test]
    fn a_changed_login_or_reissued_ownership_invalidates_the_confirmation_without_file_edits() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let tool = Tool::Claude;
        let book = linked(base, tool);
        let profile = capture(base, tool, login(), &book).unwrap();
        for changed in [
            Scope {
                generation: 4,
                ..login()
            },
            Scope {
                account: AccountId::new(Realm::Legacy, 18).unwrap(),
                ..login()
            },
            Scope {
                account: AccountId::new(Realm::Xingmang, 17).unwrap(),
                ..login()
            },
        ] {
            assert_eq!(capture(base, tool, changed, &book).err(), Some(RESELECT));
            assert_eq!(profile.still_owned(changed, &book), Err(RESELECT));
        }
        assert_eq!(
            profile.still_owned(login(), &Ownership::default()),
            Err(RESELECT)
        );
        let files = store(base, tool).unwrap().snapshot().unwrap();
        for origin in [Origin::Selected(12), Origin::Automatic(None)] {
            book.confirm(login(), tool, &files, Line::Primary, origin)
                .unwrap();
            profile.current().unwrap();
            assert_eq!(profile.still_owned(login(), &book), Err(RESELECT));
        }
        capture(base, tool, login(), &book)
            .unwrap()
            .still_owned(login(), &book)
            .unwrap();
    }

    #[test]
    fn identical_replacement_of_either_codex_file_invalidates_the_pin() {
        for name in ["config.toml", "auth.json"] {
            let tmp = tempdir().unwrap();
            let base = tmp.path();
            let tool = Tool::Codex;
            let book = linked(base, tool);
            let profile = capture(base, tool, login(), &book).unwrap();
            let path = base.join("profiles/codex").join(name);
            let old = path.with_extension("old-copy");
            fs::rename(&path, &old).unwrap();
            fs::copy(old, &path).unwrap();
            assert_eq!(profile.matches_key(KEY), Err(RESELECT));
            assert_eq!(profile.current(), Err(RESELECT));
            assert_eq!(profile.still_owned(login(), &book), Err(RESELECT));
            assert_eq!(capture(base, tool, login(), &book).err(), Some(RESELECT));
        }
    }

    #[test]
    fn an_external_model_edit_or_a_line_change_requires_new_confirmation() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let tool = Tool::Claude;
        let book = linked(base, tool);
        let first = capture(base, tool, login(), &book).unwrap();
        book.follow(base, login(), tool, Line::Direct, || true)
            .unwrap()
            .unwrap();
        assert_eq!(first.current(), Err(RESELECT));
        let next = capture(base, tool, login(), &book).unwrap();
        assert_eq!(next.line(), Line::Direct);
        let path = base.join("profiles/claude/settings.json");
        let edited = fs::read_to_string(&path)
            .unwrap()
            .replace(next.model(), "other-model");
        fs::write(&path, &edited).unwrap();
        assert_eq!(next.still_owned(login(), &book), Err(RESELECT));
        assert_eq!(capture(base, tool, login(), &book).err(), Some(RESELECT));
        assert!(fs::read_to_string(path).unwrap() == edited);
    }

    #[test]
    fn official_login_and_deepseek_cannot_launch_even_with_a_misclassified_pin() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let tool = Tool::Codex;
        let config = store(base, tool).unwrap();
        let book = Ownership::default();
        let denied = || {
            let files = config.snapshot().unwrap();
            book.confirm(login(), tool, &files, Line::Primary, Origin::Selected(7))
                .unwrap();
            assert_eq!(capture(base, tool, login(), &book).err(), Some(RESELECT));
            assert!(config.snapshot().unwrap() == files);
        };
        config
            .commit(
                &config.snapshot().unwrap(),
                "model = 'gpt-test'\n",
                Some(r#"{"auth_mode":"chatgpt"}"#),
            )
            .unwrap();
        denied();
        crate::deepseek::prepare(base, "sk-synthetic_for_local_test_only", None)
            .unwrap()
            .apply()
            .unwrap();
        denied();
    }
}
