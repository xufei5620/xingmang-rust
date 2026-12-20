//! Return to the pre-relay source in the preview area. The source checkpoint
//! survives routine saves and is separate from the one-step undo slot.
use super::{
    ConfigStore, Prepared, PreparedFiles, Result, Snapshot, Summary, Tool, clean, official_codex,
    official_profiles, store,
};
use std::path::Path;
use zeroize::Zeroizing;

const OTHER: &str = "当前配置不属于可切换的来源，已保留文件。";
const CHECK: &str = "恢复来源后复核未通过，请检查配置和备份。";

pub fn supported(tool: Tool) -> bool {
    matches!(
        tool,
        Tool::Claude
            | Tool::Codex
            | Tool::CodexDesktop
            | Tool::Grok
            | Tool::AntigravityCli
            | Tool::AntigravityDesktop
    )
}

/// Do not save a relay profile from an older preview as an official source.
/// A recognized active relay without its original snapshot uses withdrawal.
fn capture(tool: Tool, prior: &Snapshot) -> Result<bool> {
    if !supported(tool)
        || matches!(tool, Tool::AntigravityCli | Tool::AntigravityDesktop)
        || prior.saved_source().is_some()
    {
        return Ok(false);
    }
    let Some(config) = clean(prior.main()) else {
        return Ok(true);
    };
    let active = match tool {
        Tool::Claude => super::claude::parse_json(config)?["env"]["ANTHROPIC_BASE_URL"]
            .as_str()
            .and_then(official_profiles::protected_origin)
            .is_some(),
        Tool::Grok | Tool::Codex | Tool::CodexDesktop => {
            let doc = config
                .parse::<toml_edit::DocumentMut>()
                .map_err(|_| OTHER)?;
            let lookup = if tool == Tool::Grok {
                (
                    doc.get("models").and_then(|m| m.get("default")),
                    doc.get("model"),
                )
            } else {
                (doc.get("model_provider"), doc.get("model_providers"))
            };
            lookup
                .0
                .and_then(|entry| entry.as_str())
                .and_then(|name| lookup.1?.get(name))
                .and_then(|p| p.get("base_url"))
                .and_then(|v| v.as_str())
                .is_some_and(|url| {
                    official_profiles::protected_origin(url).is_some()
                        || super::deepseek::is_platform_url(url)
                })
        }
        _ => false,
    };
    Ok(!active)
}

impl Prepared {
    pub(crate) fn save_settings(&self, current: impl Fn() -> bool) -> Result<()> {
        let PreparedFiles::Settings { main, auth } = &self.files else {
            return Err(super::UNSUPPORTED);
        };
        let auth = auth.as_deref().map(String::as_str);
        if capture(self.tool, &self.expected)? {
            self.store
                .commit_source_if(&self.expected, Some(main), auth, true, current)
        } else {
            self.store.commit_if(&self.expected, main, auth, current)
        }
    }
}

pub struct Return {
    shared_gateway: bool,
    store: ConfigStore,
    expected: Snapshot,
    main: Option<Zeroizing<String>>,
    auth: Option<Zeroizing<String>>,
}
pub fn prepare(base: &Path, tool: Tool) -> Result<Return> {
    let store = store(base, tool)?;
    let expected = store.snapshot()?;
    let input = expected.main();
    let prior = expected.saved_source();
    let original = prior.map(|(main, _)| main);
    let (main, auth) = match tool {
        Tool::Claude => (official_profiles::claude(input, original)?, None),
        Tool::Grok => (official_profiles::grok(input, original)?, None),
        Tool::AntigravityCli | Tool::AntigravityDesktop => {
            (super::agy::google_return::restore(input)?, None)
        }
        Tool::Codex | Tool::CodexDesktop => official_codex::restore(input, expected.auth(), prior)?,
        _ => return Err(super::UNSUPPORTED),
    };
    if main.as_deref() == input && auth.as_deref() == expected.auth() {
        return Err(OTHER);
    }
    Ok(Return {
        shared_gateway: matches!(tool, Tool::AntigravityCli | Tool::AntigravityDesktop),
        store,
        expected,
        main: main.map(Zeroizing::new),
        auth: auth.map(Zeroizing::new),
    })
}
impl Return {
    pub fn shared_gateway(&self) -> bool {
        self.shared_gateway
    }
    pub fn has_snapshot(&self) -> bool {
        self.expected.saved_source().is_some()
    }
    pub fn restores_login(&self) -> bool {
        self.auth.is_some()
    }
    pub fn apply(self) -> Result<Summary> {
        let main = self.main.as_deref().map(String::as_str);
        let auth = self.auth.as_deref().map(String::as_str);
        if self.shared_gateway {
            self.store
                .commit_if(&self.expected, main.ok_or(CHECK)?, None, || true)?;
        } else {
            self.store
                .commit_source_if(&self.expected, main, auth, false, || true)?;
        }
        let actual = self.store.snapshot().map_err(|_| CHECK)?;
        if actual.main() != main
            || actual.auth() != auth
            || actual.saved_source().is_some()
            || !actual.has_backup()
        {
            return Err(CHECK);
        }
        Ok(Summary::from(&actual))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    use xingmang_account_core::Realm;
    use xingmang_route_policy::Line;
    fn put_gateway(dir: &Path, key: &str) {
        super::super::prepare(
            dir,
            Tool::AntigravityCli,
            Realm::Xingmang,
            Line::Direct,
            key,
            Some("gemini-4-neon"),
        )
        .unwrap()
        .apply()
        .unwrap();
    }

    #[test]
    fn google_withdrawal_is_one_reversible_transaction_for_both_cards() {
        for tool in [Tool::AntigravityCli, Tool::AntigravityDesktop] {
            let dir = tempdir().unwrap();
            let path = dir.path();
            let db = store(path, Tool::AntigravityCli).unwrap();
            assert!(supported(tool) && prepare(path, tool).is_err());
            put_gateway(path, "demo-relay-credential");
            let original = db.snapshot().unwrap();
            assert!(original.saved_source().is_none());
            let review = prepare(path, tool).unwrap();
            assert!(review.shared_gateway() && !review.restores_login() && !review.has_snapshot());
            drop(review);
            assert_eq!(db.snapshot().unwrap().main(), original.main());
            let state = prepare(path, tool).unwrap().apply().unwrap();
            assert!(state.has_backup && state.has_main && !state.has_auth);
            let after = db.snapshot().unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(after.main().unwrap()).unwrap(),
                serde_json::json!({})
            );
            assert!(after.saved_source().is_none() && prepare(path, tool).is_err());
            db.restore(&after).unwrap();
            assert_eq!(db.snapshot().unwrap().main(), original.main());
        }
    }

    #[test]
    fn stale_desktop_preview_cannot_remove_a_newer_cli_link() {
        let dir = tempdir().unwrap();
        let path = dir.path();
        put_gateway(path, "demo-relay-before");
        let stale = prepare(path, Tool::AntigravityDesktop).unwrap();
        put_gateway(path, "demo-relay-after");
        assert!(stale.apply().is_err());
        let latest = store(path, Tool::AntigravityCli)
            .unwrap()
            .snapshot()
            .unwrap();
        assert!(latest.main().unwrap().contains("demo-relay-after"));
    }

    fn update(dir: &Path, tool: Tool, value: &str) {
        super::super::prepare(dir, tool, Realm::Xingmang, Line::Direct, value, None)
            .unwrap()
            .apply()
            .unwrap();
    }
    #[test]
    fn no_original_files_does_not_require_a_login_or_an_account_query() {
        for tool in [Tool::Claude, Tool::Codex, Tool::Grok] {
            let dir = tempdir().unwrap();
            let path = dir.path();
            let db = store(path, tool).unwrap();
            update(path, tool, "demo-relay-credential");
            let plan = prepare(path, tool).unwrap();
            assert!(plan.has_snapshot() && !plan.restores_login());
            let state = plan.apply().unwrap();
            assert!(!state.has_auth && state.has_backup);
            let after = db.snapshot().unwrap();
            if tool == Tool::Codex {
                let config = after.main().unwrap();
                assert!(!config.contains("solov.cc") && !config.contains("demo-relay-credential"));
            } else {
                assert!(!state.has_main);
            }
            assert!(after.saved_source().is_none());
            assert!(prepare(path, tool).is_err());
            db.restore(&after).unwrap();
            let relay = db.snapshot().unwrap();
            assert!(relay.saved_source() == Some((None, None)));
            assert!(relay.main().unwrap().contains("xm-direct.solov.cc"));
            prepare(path, tool).unwrap().apply().unwrap();
        }
    }

    #[test]
    fn model_edits_never_rotate_away_the_original_settings_and_login() {
        for (tool, initial, login) in [
            (
                Tool::Claude,
                r#"{"model":"original","env":{"LABEL":"Keep"},"someSetting":true}"#,
                None,
            ),
            (Tool::Grok, "# hello\n[ui]\ncolor = 'blue'\n", None),
            (
                Tool::Codex,
                "# hello\nmodel = 'original'\n",
                Some(
                    r#"{"auth_mode":"chatgpt","tokens":{"id_token":"synthetic-id","access_token":"synthetic-access","refresh_token":"synthetic-refresh","account_id":"synthetic-account"}}"#,
                ),
            ),
        ] {
            let dir = tempdir().unwrap();
            let path = dir.path();
            let db = store(path, tool).unwrap();
            db.commit(&db.snapshot().unwrap(), initial, login).unwrap();
            update(path, tool, "demo-key-one");
            let stale = prepare(path, tool).unwrap();
            update(path, tool, "demo-key-two");
            assert!(stale.apply().is_err());
            let current = db.snapshot().unwrap();
            assert!(current.saved_source() == Some((Some(initial), login)));
            let plan = prepare(
                path,
                if tool == Tool::Codex {
                    Tool::CodexDesktop
                } else {
                    tool
                },
            )
            .unwrap();
            assert_eq!(plan.restores_login(), login.is_some());
            plan.apply().unwrap();
            let restored = db.snapshot().unwrap();
            assert!(restored.main().unwrap().starts_with(initial));
            assert!(!restored.main().unwrap().contains("demo-key"));
            if login.is_some() {
                assert!(restored.auth().unwrap().contains("synthetic-account"));
            }
            assert!(restored.saved_source().is_none());
        }
    }
    #[test]
    fn fallback_without_an_original_never_promotes_a_relay_to_official() {
        for tool in [Tool::Claude, Tool::Codex, Tool::Grok] {
            let dir = tempdir().unwrap();
            let path = dir.path();
            let db = store(path, tool).unwrap();
            let mock = super::super::prepare(
                path,
                tool,
                Realm::Legacy,
                Line::Primary,
                "old-relay-value",
                None,
            )
            .unwrap();
            let PreparedFiles::Settings { main, auth } = mock.files else {
                panic!()
            };
            db.commit(
                &db.snapshot().unwrap(),
                &main,
                auth.as_deref().map(String::as_str),
            )
            .unwrap();
            update(path, tool, "second-value");
            let plan = prepare(path, tool).unwrap();
            assert!(!plan.has_snapshot());
            plan.apply().unwrap();
            let result = db.snapshot().unwrap();
            assert!(result.auth().is_none());
            assert!(!result.main().unwrap_or_default().contains("second-value"));
        }
    }

    #[test]
    fn platform_selection_returns_to_the_source_behind_the_relay() {
        let dir = tempdir().unwrap();
        let path = dir.path();
        let db = store(path, Tool::Codex).unwrap();
        db.commit_source_if(
            &db.snapshot().unwrap(),
            Some("# original\nmodel = 'standard'\n"),
            None,
            false,
            || true,
        )
        .unwrap();
        update(path, Tool::Codex, "demo-key-one");
        let key = format!("sk-{}", "platform-only".repeat(3));
        crate::deepseek::prepare(path, &key, None)
            .unwrap()
            .apply()
            .unwrap();
        let restored = prepare(path, Tool::CodexDesktop).unwrap().apply().unwrap();
        assert!(!restored.has_auth);
        let result = db.snapshot().unwrap();
        let main = result.main().unwrap();
        assert!(
            main.contains("standard")
                && !main.contains("deepseek.com")
                && !main.contains("solov.cc")
        );
    }
}
