//! Merge the active Codex relay in memory. The caller backs up and commits both files.

use super::Relay;
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

const CONFIG_ERROR: &str = "Codex config.toml 无法安全合并，请检查配置格式和登录限制。";
const AUTH_ERROR: &str = "Codex auth.json 必须是有效的 JSON 对象。";
const DEFAULT_PROVIDER: &str = "XingmangAI";
const DISPLAY_NAME: &str = "OpenAI";

// These fields can send a different secret or extra request parameters to the
// new endpoint. Leave the entire table untouched and use a separate provider.
const PRIVATE_ROUTE_FIELDS: &[&str] = &[
    "env_key",
    "env_key_instructions",
    "experimental_bearer_token",
    "auth",
    "gateway_oauth",
    "aws",
    "http_headers",
    "env_http_headers",
    "query_params",
];

pub(super) fn has_private_route(provider: &dyn TableLike) -> bool {
    PRIVATE_ROUTE_FIELDS
        .iter()
        .any(|key| provider.contains_key(key))
}

pub(super) fn reserved(name: &str) -> bool {
    matches!(name, "openai" | "ollama" | "lmstudio")
}

fn uses_websockets(model: &str) -> bool {
    model
        .trim()
        .to_ascii_lowercase()
        .split(['/', ':'])
        .any(|part| {
            if part == "openai" {
                return true;
            }
            for prefix in ["gpt", "chatgpt", "codex"] {
                if let Some(rest) = part.strip_prefix(prefix) {
                    return matches!(
                        rest.as_bytes().first(),
                        None | Some(b'-' | b'_' | b'.' | b'0'..=b'9')
                    );
                }
            }
            let Some(rest) = part.strip_prefix('o') else {
                return false;
            };
            let suffix = rest.trim_start_matches(|c: char| c.is_ascii_digit());
            suffix.len() < rest.len()
                && matches!(suffix.as_bytes().first(), None | Some(b'-' | b'_' | b'.'))
        })
}

fn text<'a>(table: &'a dyn TableLike, key: &str) -> Result<Option<&'a str>, &'static str> {
    table
        .get(key)
        .map(|item| item.as_str().ok_or(CONFIG_ERROR))
        .transpose()
}

// Mutate the value in place. Replacing the key would discard its leading
// comments, and replacing the value without its decor would lose inline ones.
pub(super) fn set(
    table: &mut dyn TableLike,
    key: &str,
    next: impl Into<Value>,
) -> Result<(), &'static str> {
    let mut next = next.into();
    if let Some(item) = table.get_mut(key) {
        let current = item.as_value_mut().ok_or(CONFIG_ERROR)?;
        if current.type_name() != next.type_name() {
            return Err(CONFIG_ERROR);
        }
        if current.as_str() == next.as_str() && current.as_bool() == next.as_bool() {
            return Ok(());
        }
        *next.decor_mut() = current.decor().clone();
        *current = next;
    } else {
        table.insert(key, Item::Value(next));
    }
    Ok(())
}

fn is_alias(provider: &dyn TableLike) -> bool {
    provider.get("requires_openai_auth").and_then(Item::as_bool) == Some(true)
        && !provider.contains_key("base_url")
        && !has_private_route(provider)
}

pub(super) fn fill_feature(
    root: &mut dyn TableLike,
    table: &str,
    name: &str,
    value: impl Into<Value>,
) -> Result<(), &'static str> {
    if !root.contains_key(table) {
        root.insert(table, Item::Table(Table::new()));
    }
    let group = root
        .get_mut(table)
        .and_then(Item::as_table_like_mut)
        .ok_or(CONFIG_ERROR)?;
    if !group.contains_key(name) {
        set(group, name, value)?;
    }
    Ok(())
}

pub(super) fn machine_defaults(root: &mut dyn TableLike) -> Result<(), &'static str> {
    if !root.contains_key("check_for_update_on_startup") {
        set(root, "check_for_update_on_startup", false)?;
    }
    for (name, value) in [
        ("prevent_idle_sleep", true),
        ("daemon_auto_start", false),
        ("instant_interrupt", false),
        ("defer_mailbox_preemption", true),
    ] {
        fill_feature(root, "features", name, value)?;
    }
    #[cfg(windows)]
    fill_feature(root, "windows", "sandbox", "unelevated")?;
    Ok(())
}

fn third_party(id: &str, provider: Option<&dyn TableLike>) -> bool {
    id.eq_ignore_ascii_case("deepseek")
        || provider
            .and_then(|p| p.get("base_url"))
            .and_then(Item::as_str)
            .is_some_and(|url| {
                let url = url.trim().to_ascii_lowercase();
                matches!(
                    url.trim_end_matches('/'),
                    "https://api.deepseek.com" | "https://api.deepseek.com/v1"
                )
            })
}

fn select_provider(
    providers: &dyn TableLike,
    active: Option<&str>,
    fresh: bool,
    base_url: &str,
) -> Result<String, &'static str> {
    if providers.iter().any(|(_, value)| !value.is_table_like()) {
        return Err(CONFIG_ERROR);
    }
    let get = |id: &str| providers.get(id).and_then(Item::as_table_like);
    if let Some(id) = active {
        if id.trim().is_empty() || id.trim() != id || id.chars().any(char::is_control) {
            return Err(CONFIG_ERROR);
        }
        // Codex groups resumable conversations by this case-sensitive ID.
        if !reserved(id)
            && !third_party(id, get(id))
            && get(id).is_none_or(|entry| !has_private_route(entry))
        {
            return Ok(id.to_owned());
        }
    } else if !fresh {
        for (id, item) in providers.iter() {
            if !reserved(id) && !id.trim().is_empty() && item.as_table_like().is_some_and(is_alias)
            {
                return Ok(id.to_owned());
            }
        }
    }

    // Do not claim an unselected third-party table. For old configurations
    // without a selector, the desktop historically preferred the ID OpenAI.
    let available = |id: &str| {
        get(id).is_none_or(|entry| {
            is_alias(entry)
                || (!has_private_route(entry)
                    && entry.get("base_url").and_then(Item::as_str) == Some(base_url))
        })
    };
    if active.is_none() && !fresh && available(DISPLAY_NAME) {
        return Ok(DISPLAY_NAME.to_owned());
    }
    if available(DEFAULT_PROVIDER) {
        return Ok(DEFAULT_PROVIDER.to_owned());
    }
    (2..=providers.len() + 1)
        .map(|suffix| format!("{DEFAULT_PROVIDER}-{suffix}"))
        .find(|name| available(name))
        .ok_or(CONFIG_ERROR)
}

fn merge(doc: &mut DocumentMut, relay: &Relay<'_>) -> Result<(), &'static str> {
    super::deepseek::leave(doc)?;
    let fresh = doc.is_empty();
    let root = doc.as_table_mut();
    if root.contains_key("profile")
        || !matches!(text(root, "forced_login_method")?, None | Some("api"))
    {
        return Err(CONFIG_ERROR);
    }
    // OS credentials can otherwise take precedence over the new auth.json.
    match text(root, "cli_auth_credentials_store")? {
        None | Some("file") => {}
        Some("keyring" | "auto") => set(root, "cli_auth_credentials_store", "file")?,
        Some(_) => return Err(CONFIG_ERROR),
    }

    let old_model = text(root, "model")?;
    let review_model = text(root, "review_model")?;
    let old_transport = old_model.map(uses_websockets);
    let next_transport = relay.model.or(old_model).map(uses_websockets);
    let review_follows_model = review_model.is_none() || review_model == old_model;
    if let Some(model) = relay.model {
        set(root, "model", model)?;
        if review_follows_model {
            set(root, "review_model", model)?;
        }
    }

    let active = text(root, "model_provider")?.map(str::to_owned);
    let providers = root.entry("model_providers").or_insert_with(|| {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });
    let providers = providers.as_table_like_mut().ok_or(CONFIG_ERROR)?;
    let id = select_provider(providers, active.as_deref(), fresh, relay.base_url)?;
    if !providers.contains_key(&id) {
        providers.insert(&id, Item::Table(Table::new()));
    }
    let provider = providers
        .get_mut(&id)
        .and_then(Item::as_table_like_mut)
        .ok_or(CONFIG_ERROR)?;
    let name = text(provider, "name")?;
    let old_url = text(provider, "base_url")?;
    if name.is_none_or(|s| s.trim().is_empty())
        || (name == Some(DEFAULT_PROVIDER) && old_url == Some(relay.base_url))
    {
        set(provider, "name", DISPLAY_NAME)?;
    }
    set(provider, "base_url", relay.base_url)?;
    set(provider, "wire_api", "responses")?;
    set(provider, "requires_openai_auth", true)?;

    let transport = provider
        .get("supports_websockets")
        .map(|item| item.as_bool().ok_or(CONFIG_ERROR))
        .transpose()?;
    if let Some(next) = next_transport {
        // Only a setting that followed the old model may follow the new one.
        if transport.is_none() || transport == old_transport {
            set(provider, "supports_websockets", next)?;
        }
    }
    set(root, "model_provider", id.as_str())?;
    machine_defaults(root)
}

pub(super) fn render(
    config: Option<&str>,
    auth: Option<&str>,
    relay: &Relay<'_>,
) -> Result<(String, String), &'static str> {
    if let Some(raw) = auth
        && !super::claude::parse_json(raw).is_ok_and(|value| value.is_object())
    {
        return Err(AUTH_ERROR);
    }
    let mut doc = config
        .unwrap_or_default()
        .parse::<DocumentMut>()
        .map_err(|_| CONFIG_ERROR)?;
    merge(&mut doc, relay)?;
    let config = doc.to_string();
    // The complete prior login belongs to the caller's backup. Never copy
    // tokens, auth_mode, or arbitrary fields from it into this active file.
    let key = serde_json::to_string(relay.key).map_err(|_| AUTH_ERROR)?;
    let auth = format!("{{\n  \"OPENAI_API_KEY\": {key}\n}}\n");
    if !verify(&config, &auth, relay) {
        return Err(CONFIG_ERROR);
    }
    Ok((config, auth))
}

pub(super) fn verify(config: &str, auth: &str, relay: &Relay<'_>) -> bool {
    let Ok(auth) = super::claude::parse_json(auth) else {
        return false;
    };
    if !auth.as_object().is_some_and(|object| {
        object.len() == 1
            && object
                .get("OPENAI_API_KEY")
                .and_then(serde_json::Value::as_str)
                == Some(relay.key)
    }) {
        return false;
    }
    let Ok(doc) = config.parse::<DocumentMut>() else {
        return false;
    };
    let root = doc.as_table();
    let Some(id) = root.get("model_provider").and_then(Item::as_str) else {
        return false;
    };
    let Some(provider) = root
        .get("model_providers")
        .and_then(|all| all.get(id))
        .and_then(Item::as_table_like)
    else {
        return false;
    };
    !id.trim().is_empty()
        && !reserved(id)
        && !has_private_route(provider)
        && !root.contains_key("profile")
        && matches!(text(root, "forced_login_method"), Ok(None | Some("api")))
        && matches!(
            text(root, "cli_auth_credentials_store"),
            Ok(None | Some("file"))
        )
        && relay
            .model
            .is_none_or(|model| root.get("model").and_then(Item::as_str) == Some(model))
        && provider
            .get("name")
            .and_then(Item::as_str)
            .is_some_and(|s| !s.trim().is_empty())
        && provider.get("base_url").and_then(Item::as_str) == Some(relay.base_url)
        && provider.get("wire_api").and_then(Item::as_str) == Some("responses")
        && provider.get("requires_openai_auth").and_then(Item::as_bool) == Some(true)
        && provider
            .get("supports_websockets")
            .is_none_or(Item::is_bool)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(model: Option<&str>) -> Relay<'_> {
        Relay {
            base_url: "https://relay.example.invalid/v1",
            key: "fixture-only",
            model,
        }
    }

    #[test]
    fn fresh_config_has_only_the_relay_contract_and_no_permission_overrides() {
        let relay = fixture(Some("gpt-5"));
        let (config, auth) = render(None, None, &relay).unwrap();
        assert!(verify(&config, &auth, &relay));
        assert!(!config.contains(relay.key));
        let doc = config.parse::<DocumentMut>().unwrap();
        assert_eq!(doc["model_provider"].as_str(), Some(DEFAULT_PROVIDER));
        assert_eq!(doc["review_model"].as_str(), relay.model);
        assert_eq!(
            doc["model_providers"][DEFAULT_PROVIDER]["supports_websockets"].as_bool(),
            Some(true)
        );
        assert!(!doc.contains_key("approval_policy"));
        assert!(!doc.contains_key("sandbox_mode"));
        assert!(!doc.contains_key("model_catalog_json"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&auth).unwrap(),
            serde_json::json!({"OPENAI_API_KEY": "fixture-only"})
        );
    }

    #[test]
    fn preserves_comments_quoted_ids_and_user_scope_while_separating_official_auth() {
        let original = r#"# user header
model_provider = 'team.alpha'
model = 'gpt-5' # user preference
review_model = 'other-review'
approval_policy = 'on-request'
sandbox_mode = 'read-only'
cli_auth_credentials_store = 'auto' # login storage
[model_providers.'team.alpha']
name = 'custom'
base_url = 'https://old.example.invalid/v1' # route
wire_api = 'chat'
request_max_retries = 2
supports_websockets = true
[projects.'fixture.name']
model = 'local'
trust_level = 'untrusted'
[profiles.demo]
model_provider = 'other'
"#;
        let prior = r#"{"auth_mode":"chatgpt","tokens":{},"custom":"placeholder"}"#;
        let relay = fixture(Some("other-model"));
        let (config, auth) = render(Some(original), Some(prior), &relay).unwrap();
        let doc = config.parse::<DocumentMut>().unwrap();
        assert_eq!(doc["model_provider"].as_str(), Some("team.alpha"));
        let provider = &doc["model_providers"]["team.alpha"];
        assert_eq!(provider["name"].as_str(), Some("custom"));
        assert_eq!(provider["request_max_retries"].as_integer(), Some(2));
        assert_eq!(provider["supports_websockets"].as_bool(), Some(false));
        assert_eq!(doc["review_model"].as_str(), Some("other-review"));
        assert_eq!(doc["cli_auth_credentials_store"].as_str(), Some("file"));
        assert_eq!(
            doc["projects"]["fixture.name"]["model"].as_str(),
            Some("local")
        );
        assert_eq!(
            doc["profiles"]["demo"]["model_provider"].as_str(),
            Some("other")
        );
        for kept in [
            "# user header",
            "# user preference",
            "# route",
            "# login storage",
            "approval_policy = 'on-request'",
            "sandbox_mode = 'read-only'",
            "trust_level = 'untrusted'",
        ] {
            assert!(config.contains(kept));
        }
        assert!(!auth.contains("tokens"));
        assert!(!auth.contains("auth_mode"));
        assert_eq!(
            render(Some(&config), Some(&auth), &relay).unwrap(),
            (config, auth)
        );
    }

    #[test]
    fn leaves_model_and_manual_streaming_choice_alone_when_only_the_route_changes() {
        let original = "model_provider = 'OpenAI'\nmodel = 'gpt-5'\n[model_providers.OpenAI]\nsupports_websockets = false\n";
        let (config, _) = render(Some(original), None, &fixture(None)).unwrap();
        assert!(config.contains("model = 'gpt-5'"));
        assert!(config.contains("supports_websockets = false"));
        assert!(!config.contains("review_model"));
        let (new, _) = render(None, None, &fixture(None)).unwrap();
        assert!(!new.parse::<DocumentMut>().unwrap().contains_key("model"));
    }

    #[test]
    fn supports_inline_and_dotted_provider_tables_without_flattening_them() {
        for table in [
            "model_providers = { custom = { request_max_retries = 7 } }",
            "model_providers.custom.request_max_retries = 7",
            "[model_providers]\ncustom = { request_max_retries = 7 }",
        ] {
            let original = format!("model_provider = 'custom'\n{table}\n");
            let (config, _) = render(Some(&original), None, &fixture(None)).unwrap();
            let doc = config.parse::<DocumentMut>().unwrap();
            assert_eq!(
                doc["model_providers"]["custom"]["request_max_retries"].as_integer(),
                Some(7)
            );
            assert!(doc.get("request_max_retries").is_none());
        }
    }

    #[test]
    fn isolates_foreign_providers_and_finds_a_free_non_reserved_name() {
        for field in PRIVATE_ROUTE_FIELDS {
            let original = format!(
                "model_provider = 'foreign'\n[model_providers.foreign]\n{field} = 'placeholder'\n\
                 [model_providers.XingmangAI]\nname = 'taken'\n\
                 [model_providers.XingmangAI-2]\nname = 'also taken'\n"
            );
            let (config, _) = render(Some(&original), None, &fixture(None)).unwrap();
            let doc = config.parse::<DocumentMut>().unwrap();
            assert_eq!(doc["model_provider"].as_str(), Some("XingmangAI-3"));
            assert_eq!(
                doc["model_providers"]["foreign"][*field].as_str(),
                Some("placeholder")
            );
            assert!(doc["model_providers"]["foreign"].get("base_url").is_none());
            assert!(doc["model_providers"]["XingmangAI-3"].get(*field).is_none());
        }
        for id in ["openai", "ollama", "lmstudio"] {
            let original = format!("model_provider = '{id}'\n");
            let (config, _) = render(Some(&original), None, &fixture(None)).unwrap();
            assert_eq!(
                config.parse::<DocumentMut>().unwrap()["model_provider"].as_str(),
                Some(DEFAULT_PROVIDER)
            );
        }
        let original = "[model_providers.user]\nname = 'untouched'\n";
        let (config, _) = render(Some(original), None, &fixture(None)).unwrap();
        assert_eq!(
            config.parse::<DocumentMut>().unwrap()["model_provider"].as_str(),
            Some("OpenAI")
        );
    }

    #[test]
    fn managed_websockets_follow_model_changes_both_ways() {
        for model in [
            "GPT-5",
            "openai/other",
            "vendor:o4-mini",
            "chatgpt4",
            "codex_auto",
            "gpt",
        ] {
            assert!(uses_websockets(model));
        }
        for model in ["gptx", "o", "o3test", "oss", "other-provider"] {
            assert!(!uses_websockets(model));
        }
        let (first, _) = render(None, None, &fixture(Some("gpt-5"))).unwrap();
        let (second, _) = render(Some(&first), None, &fixture(Some("other"))).unwrap();
        assert!(second.contains("supports_websockets = false"));
        let (third, _) = render(Some(&second), None, &fixture(Some("o3"))).unwrap();
        assert!(third.contains("supports_websockets = true"));
        assert_eq!(
            third.parse::<DocumentMut>().unwrap()["review_model"].as_str(),
            Some("o3")
        );
    }

    #[test]
    fn rejects_unsafe_merges_without_echoing_input() {
        let relay = fixture(None);
        for config in [
            "[broken-placeholder",
            "profile = 'selected'",
            "forced_login_method = 'chatgpt'",
            "model_provider = 2",
            "model_providers = []",
            "model_provider = 'mine'\nmodel_providers.mine = false",
            "model_provider = 'mine'\n[model_providers.mine]\nbase_url = []",
            "model_provider = 'mine'\n[model_providers.mine]\nsupports_websockets = 1",
        ] {
            assert_eq!(
                render(Some(config), None, &relay).unwrap_err(),
                CONFIG_ERROR
            );
        }
        for auth in ["{broken-placeholder", "null", "[]", "42"] {
            assert_eq!(render(None, Some(auth), &relay).unwrap_err(), AUTH_ERROR);
        }
    }

    #[test]
    fn verification_checks_both_active_files_and_rejects_mixed_auth() {
        let relay = fixture(Some("gpt-5"));
        let (config, auth) = render(None, None, &relay).unwrap();
        for altered in [
            config.replace("/v1", "/other"),
            config.replace("responses", "chat"),
            config.replace("gpt-5", "other"),
            config.replace("wire_api = ", "env_key = 'PLACEHOLDER'\nwire_api = "),
            config.replace(
                "requires_openai_auth = true",
                "requires_openai_auth = false",
            ),
        ] {
            assert!(!verify(&altered, &auth, &relay));
        }
        assert!(!verify(
            &config,
            r#"{"OPENAI_API_KEY":"different"}"#,
            &relay
        ));
        assert!(!verify(
            &config,
            r#"{"OPENAI_API_KEY":"fixture-only","tokens":{}}"#,
            &relay
        ));
    }

    #[test]
    fn preserves_deepseek_tables_and_user_machine_choices() {
        let raw = r#"model_provider = 'personal'
check_for_update_on_startup = true
[features]
instant_interrupt = true
daemon_auto_start = true
[model_providers.personal]
base_url = 'https://api.deepseek.com/v1'
"#;
        let (next, _) = render(Some(raw), None, &fixture(Some("gpt-test"))).unwrap();
        let doc = next.parse::<DocumentMut>().unwrap();
        assert_eq!(
            doc["model_providers"]["personal"]["base_url"].as_str(),
            Some("https://api.deepseek.com/v1")
        );
        assert_eq!(doc["model_provider"].as_str(), Some(DEFAULT_PROVIDER));
        assert_eq!(doc["check_for_update_on_startup"].as_bool(), Some(true));
        assert_eq!(doc["features"]["instant_interrupt"].as_bool(), Some(true));
        assert_eq!(doc["features"]["daemon_auto_start"].as_bool(), Some(true));
    }
}
