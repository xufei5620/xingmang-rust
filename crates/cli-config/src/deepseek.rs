//! Explicit DeepSeek Open Platform selection for the shared, isolated Codex profile.
//! Previewing or dropping a plan never writes a key. Only Prepared::apply commits
//! the pair. The local checks here make no claim about a key's online validity.

use crate::codex::{fill_feature, has_private_route, machine_defaults, reserved, set};
use crate::{Prepared, PreparedFiles, Relay, Result, clean, codex, store};
use std::path::Path;
use toml_edit::{DocumentMut, Item, Table, TableLike};
use xingmang_account_core::Realm;
use xingmang_route_policy::Line;
use xingmang_tool_planner::Tool;
use zeroize::Zeroizing;

pub const BASE_URL: &str = "https://api.deepseek.com";
pub const MODELS_URL: &str = "https://api.deepseek.com/models";
pub const API_KEYS_URL: &str = "https://platform.deepseek.com/api_keys";
pub const MODELS: [&str; 2] = ["deepseek-flash", "deepseek-v4-pro"];
pub const DEFAULT_MODEL: &str = MODELS[0];
const CONFIG_ERROR: &str = "Codex config.toml 无法安全合并，请检查配置格式和登录限制。";
const AUTH_ERROR: &str = "Codex auth.json 必须是有效的 JSON 对象。";
const EMPTY: &str = "请输入 DeepSeek 密钥";
const FORMAT: &str = "DeepSeek 密钥格式不正确，请复制完整的密钥";
const CATALOG: &str = "xingmang-deepseek-models.json";

/// Match only the root and /v1 variants used by the platform's setup guides.
pub fn is_platform_url(input: &str) -> bool {
    let url = input.trim();
    url.get(..BASE_URL.len())
        .is_some_and(|origin| origin.eq_ignore_ascii_case(BASE_URL))
        && matches!(&url[BASE_URL.len()..], "" | "/" | "/v1" | "/v1/")
}

fn is_relay_url(input: &str) -> bool {
    let url = input.trim();
    let url = url.strip_suffix('/').unwrap_or(url);
    [Realm::Xingmang, Realm::Legacy].iter().any(|&realm| {
        [Line::Primary, Line::Direct].iter().any(|&line| {
            crate::endpoint(Tool::Codex, realm, line).is_ok_and(|base| {
                url.eq_ignore_ascii_case(base)
                    || base
                        .strip_suffix("/v1")
                        .is_some_and(|root| url.eq_ignore_ascii_case(root))
            })
        })
    })
}

fn valid_key(input: &str) -> bool {
    input.strip_prefix("sk-").is_some_and(|tail| {
        (16..=200).contains(&tail.len())
            && tail
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    })
}

fn pasted_key(input: &str) -> Result<Zeroizing<String>> {
    if input.encode_utf16().take(4097).count() > 4096 {
        return Err(FORMAT);
    }
    // Clean the same paste artifacts as the dialog. Tabs and newlines in
    // the middle of a key remain invalid, even after removing zero-width text.
    let mut cleaned = Zeroizing::new(String::with_capacity(input.len()));
    cleaned.extend(input.chars().filter(|c| {
        !matches!(
            *c,
            ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
                ..='\u{200d}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202f}'
                    | '\u{205f}'
                    | '\u{2060}'
                    | '\u{3000}'
                    | '\u{feff}'
        )
    }));
    let trimmed = cleaned.trim();
    if !trimmed.is_empty() && !valid_key(trimmed) {
        return Err(FORMAT);
    }
    Ok(Zeroizing::new(trimmed.to_owned()))
}

// A ChatGPT login or mixed auth object can be backed up during an explicit
// replacement, but cannot supply a key for a change of model.
fn saved_key(auth: Option<&str>) -> Result<Option<Zeroizing<String>>> {
    let Some(raw) = clean(auth) else {
        return Ok(None);
    };
    let mut value = crate::claude::parse_json(raw).map_err(|_| AUTH_ERROR)?;
    let object = value.as_object_mut().ok_or(AUTH_ERROR)?;
    if object.len() != 1 {
        return Ok(None);
    }
    let Some(serde_json::Value::String(key)) = object.remove("OPENAI_API_KEY") else {
        return Ok(None);
    };
    let key = Zeroizing::new(key);
    Ok(valid_key(&key).then_some(key))
}

fn text<'a>(table: &'a dyn TableLike, key: &str) -> Option<&'a str> {
    table.get(key).and_then(Item::as_str)
}

fn active(doc: &DocumentMut) -> Option<(&str, &dyn TableLike)> {
    let id = text(doc.as_table(), "model_provider")?;
    let table = doc.get("model_providers")?.get(id)?.as_table_like()?;
    Some((id, table))
}

/// Source detection also covers user-managed connections. This alone never
/// authorizes reusing a key or deleting a table.
pub fn is_active(doc: &DocumentMut) -> bool {
    active(doc).is_some_and(|(_, table)| text(table, "base_url").is_some_and(is_platform_url))
}

fn reusable(entry: &dyn TableLike) -> bool {
    text(entry, "base_url").is_some_and(is_platform_url) && !has_private_route(entry)
}

fn managed(entry: &dyn TableLike) -> bool {
    reusable(entry)
        && text(entry, "wire_api") == Some("responses")
        && entry.get("requires_openai_auth").and_then(Item::as_bool) == Some(true)
        && text(entry, "name").is_some_and(|s| !s.trim().is_empty())
        && entry.get("supports_websockets").is_some_and(Item::is_bool)
}

pub(crate) fn declared_model(doc: &DocumentMut) -> Option<&'static str> {
    let (id, entry) = active(doc)?;
    let root = doc.as_table();
    if reserved(id)
        || id.is_empty()
        || id.trim() != id
        || id.chars().any(char::is_control)
        || !managed(entry)
        || root.contains_key("profile")
        || root
            .get("forced_login_method")
            .is_some_and(|v| v.as_str() != Some("api"))
        || root
            .get("cli_auth_credentials_store")
            .is_some_and(|v| v.as_str() != Some("file"))
    {
        return None;
    }
    MODELS.into_iter().find(|&model| {
        text(root, "model") == Some(model) && text(root, "review_model") == Some(model)
    })
}

fn parse_config(input: Option<&str>) -> Result<DocumentMut> {
    clean(input)
        .unwrap_or_default()
        .parse::<DocumentMut>()
        .map_err(|_| CONFIG_ERROR)
}

/// Only report one of the two known model IDs. Never echo strings from disk.
pub fn inspect(base: &Path) -> Result<Option<&'static str>> {
    let snapshot = store(base, Tool::Codex)?.snapshot()?;
    let doc = parse_config(snapshot.main())?;
    if let Some(model) = declared_model(&doc)
        && saved_key(snapshot.auth())?.is_some()
    {
        return Ok(Some(model));
    }
    Ok(None)
}

fn provider_id(providers: &dyn TableLike, selected: Option<&str>) -> Result<String> {
    if let Some(id) = selected
        && !reserved(id)
        && providers
            .get(id)
            .and_then(Item::as_table_like)
            .is_some_and(reusable)
    {
        return Ok(id.to_owned());
    }
    (1..=providers.len() + 1)
        .map(|n| {
            if n == 1 {
                "deepseek".to_owned()
            } else {
                format!("deepseek-{n}")
            }
        })
        .find(|id| {
            providers
                .get(id)
                .is_none_or(|v| v.as_table_like().is_some_and(reusable))
        })
        .ok_or(CONFIG_ERROR)
}

fn official_alias(entry: &dyn TableLike) -> bool {
    entry.len() == 3
        && text(entry, "name") == Some("OpenAI")
        && text(entry, "wire_api") == Some("responses")
        && entry.get("requires_openai_auth").and_then(Item::as_bool) == Some(true)
}

fn connect(root: &mut Table) -> Result<()> {
    let selected = root
        .get("model_provider")
        .map(|v| v.as_str().ok_or(CONFIG_ERROR))
        .transpose()?
        .map(str::to_owned);
    if selected
        .as_deref()
        .is_some_and(|s| s.trim() != s || s.is_empty() || s.chars().any(char::is_control))
    {
        return Err(CONFIG_ERROR);
    }
    let providers = root
        .entry("model_providers")
        .or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            Item::Table(table)
        })
        .as_table_like_mut()
        .ok_or(CONFIG_ERROR)?;
    // Old conversations retain their provider IDs. An old relay or official
    // alias using auth.json could otherwise send the new key to the wrong host.
    let mut obsolete = Vec::new();
    for (id, item) in providers.iter() {
        let entry = item.as_table_like().ok_or(CONFIG_ERROR)?;
        if official_alias(entry)
            || (!has_private_route(entry)
                && text(entry, "base_url").is_some_and(is_relay_url)
                && (selected.as_deref() == Some(id)
                    || entry.get("requires_openai_auth").and_then(Item::as_bool) == Some(true)))
        {
            obsolete.push(id.to_owned());
        }
    }
    for id in obsolete {
        providers.remove(&id);
    }
    let id = provider_id(providers, selected.as_deref())?;
    if !providers.contains_key(&id) {
        providers.insert(&id, Item::Table(Table::new()));
    }
    let entry = providers
        .get_mut(&id)
        .and_then(Item::as_table_like_mut)
        .ok_or(CONFIG_ERROR)?;
    if text(entry, "name").is_none_or(|s| s.trim().is_empty()) {
        set(entry, "name", "DeepSeek")?;
    }
    set(entry, "base_url", BASE_URL)?;
    set(entry, "wire_api", "responses")?;
    set(entry, "requires_openai_auth", true)?;
    if !entry.contains_key("supports_websockets") {
        set(entry, "supports_websockets", false)?;
    }
    set(root, "model_provider", id.as_str())
}

// Keep manual settings and comments. Only retire the exact legacy template
// values. In particular, never move network_access into the sandbox table.
fn refresh_defaults(root: &mut Table, fresh: bool) -> Result<()> {
    for key in ["disable_response_storage", "windows_wsl_setup_acknowledged"] {
        if root.get(key).and_then(Item::as_bool) == Some(true) {
            root.remove(key);
        }
    }
    if text(root, "network_access") == Some("enabled") {
        root.remove("network_access");
    }
    if let Some(desktop) = root.get_mut("desktop").and_then(Item::as_table_like_mut)
        && text(desktop, "conversationDetailMode") == Some("STEPS_PROSE")
    {
        set(desktop, "conversationDetailMode", "STEPS_COMMANDS")?;
    }
    if root
        .get("otel")
        .and_then(|t| t.get("metrics_exporter"))
        .is_none()
        && root
            .get("analytics")
            .and_then(Item::as_table_like)
            .is_some_and(|table| {
                table.len() == 1 && table.get("enabled").and_then(Item::as_bool) == Some(false)
            })
    {
        root.remove("analytics");
    }
    if !root.contains_key("permission_profile") && !root.contains_key("default_permissions") {
        for (key, default) in [
            ("approval_policy", "on-request"),
            ("sandbox_mode", "workspace-write"),
        ] {
            if !root.contains_key(key) {
                set(root, key, default)?;
            }
        }
    }
    machine_defaults(root)?;
    if fresh {
        fill_feature(root, "features", "goals", true)?;
    }
    if root
        .get("features")
        .and_then(|v| v.get("defer_mailbox_preemption"))
        .and_then(Item::as_bool)
        == Some(true)
        && !root.contains_key("suppress_unstable_features_warning")
    {
        set(root, "suppress_unstable_features_warning", true)?;
    }
    fill_feature(root, "otel", "metrics_exporter", "none")
}

fn merge(doc: &mut DocumentMut, model: &str) -> Result<()> {
    let fresh = doc.is_empty();
    let root = doc.as_table_mut();
    if root.contains_key("profile") {
        return Err(CONFIG_ERROR);
    }
    if let Some(method) = root.get("forced_login_method") {
        match method.as_str() {
            Some("api") => {}
            Some(name) if name.trim().eq_ignore_ascii_case("chatgpt") => {
                root.remove("forced_login_method");
            }
            _ => return Err(CONFIG_ERROR),
        }
    }
    if let Some(storage) = root.get("cli_auth_credentials_store") {
        match storage.as_str() {
            Some("file") => {}
            Some("auto" | "keyring") => set(root, "cli_auth_credentials_store", "file")?,
            _ => return Err(CONFIG_ERROR),
        }
    }
    // No catalog is supplied by the isolated store. Never open a path found
    // here, or point DeepSeek at the account's managed model list.
    if text(root, "model_catalog_json") == Some("xingmang-models.json") {
        root.remove("model_catalog_json");
    }
    connect(root)?;
    set(root, "model", model)?;
    set(root, "review_model", model)?;
    if !matches!(
        text(root, "model_reasoning_effort"),
        Some("low" | "high" | "max")
    ) {
        set(root, "model_reasoning_effort", "high")?;
    }
    refresh_defaults(root, fresh)
}

/// Before handing auth.json back to a relay, detach our DeepSeek routes.
/// Bare URL-only tables and private routes are user configuration. Leave their
/// IDs visible to the relay selector, which already avoids third-party IDs.
pub(super) fn leave(doc: &mut DocumentMut) -> Result<bool> {
    let was_active = is_active(doc);
    let root = doc.as_table_mut();
    let active_id = text(root, "model_provider").map(str::to_owned);
    let mut removed_active = false;
    if let Some(providers) = root
        .get_mut("model_providers")
        .and_then(Item::as_table_like_mut)
    {
        let obsolete: Vec<String> = providers
            .iter()
            .filter(|(_, v)| v.as_table_like().is_some_and(managed))
            .map(|(id, _)| id.to_owned())
            .collect();
        for id in obsolete {
            removed_active |= active_id.as_deref() == Some(id.as_str());
            providers.remove(&id);
        }
    }
    if removed_active {
        root.remove("model_provider");
    }
    if was_active {
        let model = text(root, "model");
        if model.is_some_and(|name| MODELS.contains(&name)) {
            if text(root, "review_model") == model {
                root.remove("review_model");
            }
            root.remove("model");
        }
        if text(root, "model_reasoning_effort") == Some("max") {
            set(root, "model_reasoning_effort", "xhigh")?;
        }
        if text(root, "model_catalog_json") == Some(CATALOG) {
            root.remove("model_catalog_json");
        }
    }
    Ok(was_active)
}

/// Calling this API explicitly selects the DeepSeek source. A missing model
/// selects the shipped recommendation. Discard the returned plan to cancel.
pub fn prepare(base: &Path, key: &str, model: Option<&str>) -> Result<Prepared> {
    let model = model.unwrap_or(DEFAULT_MODEL);
    if !MODELS.contains(&model) {
        return Err("请选择默认模型。");
    }
    let explicitly_typed = !key.trim().is_empty();
    let mut key = pasted_key(key)?;
    if explicitly_typed && key.is_empty() {
        return Err(FORMAT);
    }
    let store = store(base, Tool::Codex)?;
    let expected = store.snapshot()?;
    let mut doc = parse_config(expected.main())?;
    let previous = saved_key(expected.auth())?;
    if key.is_empty() {
        if declared_model(&doc).is_none() {
            return Err(EMPTY);
        }
        key = previous.ok_or(EMPTY)?;
    }
    merge(&mut doc, model)?;
    let main = Zeroizing::new(doc.to_string());
    // The input alphabet contains no JSON escapes. Do not format the key into
    // a temporary, non-zeroizing string or carry over any old login fields.
    let mut auth = Zeroizing::new(String::with_capacity(key.len() + 32));
    auth.push_str("{\n  \"OPENAI_API_KEY\": \"");
    auth.push_str(&key);
    auth.push_str("\"\n}\n");
    let target = Relay {
        base_url: BASE_URL,
        key: &key,
        model: Some(model),
    };
    if main.contains(key.as_str())
        || !codex::verify(&main, &auth, &target)
        || declared_model(&parse_config(Some(&main))?) != Some(model)
    {
        return Err(CONFIG_ERROR);
    }
    Ok(Prepared {
        tool: Tool::Codex,
        store,
        expected,
        files: PreparedFiles::Settings {
            main,
            auth: Some(auth),
        },
        model_label: model.to_owned(),
    })
}

/// Invoke the host's isolated platform transport. Never reuse a relay
/// credential, never resolve the endpoint from a configuration file and
/// never accept a plan prepared for a different tool.
pub fn verify_target<T>(plan: &Prepared, verify: impl FnOnce(&str) -> Result<T>) -> Result<T> {
    let PreparedFiles::Settings {
        main,
        auth: Some(auth),
    } = &plan.files
    else {
        return Err(CONFIG_ERROR);
    };
    if plan.tool != Tool::Codex
        || declared_model(&parse_config(Some(main))?) != Some(plan.model_label())
    {
        return Err(CONFIG_ERROR);
    }
    let secret = saved_key(Some(auth))?.ok_or(EMPTY)?;
    if plan.store.snapshot()? != plan.expected {
        return Err("工具配置已变化，请重新预览。");
    }
    verify(&secret)
}

/// Checking a typed key should still work when the existing user file is
/// unreadable. Empty input may only reuse a known DeepSeek configuration.
pub fn verify_input<T>(
    base: &Path,
    raw: &str,
    verify: impl FnOnce(&str) -> Result<T>,
) -> Result<T> {
    let key = pasted_key(raw)?;
    if !raw.trim().is_empty() {
        if key.is_empty() {
            return Err(FORMAT);
        }
        return verify(&key);
    }
    let snapshot = store(base, Tool::Codex)?.snapshot()?;
    let doc = parse_config(snapshot.main())?;
    if declared_model(&doc).is_none() {
        return Err(EMPTY);
    }
    let saved = saved_key(snapshot.auth())?.ok_or(EMPTY)?;
    verify(&saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    // Artificial fixtures. Never refer to a CLI home or the network.
    const KEY: &str = "sk-synthetic_for_local_test_only";
    const OTHER: &str = "sk-different_for_local_test_only";

    #[test]
    fn only_exact_platform_origins_and_supported_models_are_recognized() {
        for url in [
            BASE_URL,
            " https://API.DeepSeek.com/ ",
            "https://api.deepseek.com/v1",
            "https://api.deepseek.com/v1/",
        ] {
            assert!(is_platform_url(url));
        }
        for url in [
            "http://api.deepseek.com",
            "https://api.deepseek.com.invalid",
            "https://api.deepseek.com:8443",
            "https://user@api.deepseek.com",
            "https://api.deepseek.com?x",
            "https://api.deepseek.com/v1/#x",
            "https://api.deepseek.com/V1",
            "https://api.deepseek.com//",
            "https://api.deepseek.com/v2",
            "https://platform.deepseek.com",
            "模型/🔍",
            "",
        ] {
            assert!(!is_platform_url(url));
        }
        assert_eq!(MODELS, ["deepseek-flash", "deepseek-v4-pro"]);
        assert_eq!(DEFAULT_MODEL, MODELS[0]);
        assert_eq!(MODELS_URL, "https://api.deepseek.com/models");
        assert_eq!(API_KEYS_URL, "https://platform.deepseek.com/api_keys");
    }

    #[test]
    fn preview_can_be_discarded_and_confirmed_edits_are_shared_with_desktop() {
        let temp = tempdir().unwrap();
        let base = temp.path();
        let profile = crate::store(base, Tool::CodexDesktop).unwrap();
        let initial = profile.snapshot().unwrap();
        let preview = prepare(base, KEY, None).unwrap();
        assert_eq!(preview.model_label(), DEFAULT_MODEL);
        assert!(!preview.unchanged());
        drop(preview);
        assert!(profile.snapshot().unwrap() == initial);
        assert!(!base.join("profiles/codex").exists());
        assert_eq!(inspect(base).unwrap(), None);

        let cleaned = "\t sk-synthetic_ for_local\u{200b}_test_only \u{feff}\n";
        let saved = prepare(base, cleaned, None).unwrap().apply().unwrap();
        assert!(saved.has_main && saved.has_auth && saved.has_backup);
        assert_eq!(inspect(base).unwrap(), Some(DEFAULT_MODEL));
        let current = profile.snapshot().unwrap();
        let text = current.main().unwrap();
        assert!(!text.contains(KEY));
        let doc = text.parse::<DocumentMut>().unwrap();
        assert_eq!(doc["model_provider"].as_str(), Some("deepseek"));
        assert_eq!(doc["model"].as_str(), Some(DEFAULT_MODEL));
        assert_eq!(doc["review_model"].as_str(), Some(DEFAULT_MODEL));
        assert_eq!(doc["model_reasoning_effort"].as_str(), Some("high"));
        assert_eq!(doc["approval_policy"].as_str(), Some("on-request"));
        assert_eq!(doc["sandbox_mode"].as_str(), Some("workspace-write"));
        assert_eq!(doc["features"]["goals"].as_bool(), Some(true));
        assert_eq!(doc["otel"]["metrics_exporter"].as_str(), Some("none"));
        #[cfg(windows)]
        assert_eq!(doc["windows"]["sandbox"].as_str(), Some("unelevated"));
        let entry = &doc["model_providers"]["deepseek"];
        assert_eq!(entry["name"].as_str(), Some("DeepSeek"));
        assert_eq!(entry["base_url"].as_str(), Some(BASE_URL));
        assert_eq!(entry["wire_api"].as_str(), Some("responses"));
        assert_eq!(entry["requires_openai_auth"].as_bool(), Some(true));
        assert_eq!(entry["supports_websockets"].as_bool(), Some(false));
        assert!(
            saved_key(current.auth())
                .unwrap()
                .as_deref()
                .is_some_and(|s| s == KEY)
        );
        assert!(prepare(base, KEY, None).unwrap().unchanged());
        let pending = prepare(base, "", Some(MODELS[1])).unwrap();
        pending.apply().unwrap();
        assert_eq!(inspect(base).unwrap(), Some(MODELS[1]));
        let now = profile.snapshot().unwrap();
        assert!(now.auth() == current.auth());
        crate::prepare_restore(base, Tool::Codex)
            .unwrap()
            .apply()
            .unwrap();
        let restored = profile.snapshot().unwrap();
        assert!(restored.main() == current.main() && restored.auth() == current.auth());
    }

    #[test]
    fn collisions_keep_foreign_tables_custom_profiles_and_narrow_permissions() {
        let temp = tempdir().unwrap();
        let base = temp.path();
        let profile = crate::store(base, Tool::Codex).unwrap();
        let old = r#"# user header
model_provider = 'relay'
model = 'other' # selected
model_reasoning_effort = 'xhigh'
sandbox_mode = 'read-only'
approval_policy = 'untrusted'
cli_auth_credentials_store = 'auto'
model_catalog_json = 'my-local-list.json'
[model_providers.relay]
base_url = 'https://xm-direct.solov.cc/v1'
requires_openai_auth = true
[model_providers.official]
name = 'OpenAI'
wire_api = 'responses'
requires_openai_auth = true
[model_providers.deepseek]
name = "Mine"
base_url = 'https://api.deepseek.com/v1'
env_key = 'MY_OWN_PLACEHOLDER'
[model_providers.deepseek-2]
base_url = 'https://api.deepseek.com.invalid'
[features]
daemon_auto_start = true
[profiles.mine]
model = 'custom'
[projects.'user.project']
trust_level = 'untrusted'
"#;
        let login = r#"{"tokens":{},"auth_mode":"chatgpt"}"#;
        profile
            .commit(&profile.snapshot().unwrap(), old, Some(login))
            .unwrap();
        assert!(prepare(base, "", None).is_err());
        prepare(base, KEY, Some(MODELS[1]))
            .unwrap()
            .apply()
            .unwrap();
        let current = profile.snapshot().unwrap();
        let main = current.main().unwrap();
        assert!(main.contains("# user header") && main.contains("# selected"));
        assert!(!main.contains(KEY));
        let doc = main.parse::<DocumentMut>().unwrap();
        assert_eq!(doc["model_provider"].as_str(), Some("deepseek-3"));
        assert_eq!(doc["model_reasoning_effort"].as_str(), Some("high"));
        assert_eq!(doc["cli_auth_credentials_store"].as_str(), Some("file"));
        assert_eq!(doc["sandbox_mode"].as_str(), Some("read-only"));
        assert_eq!(doc["approval_policy"].as_str(), Some("untrusted"));
        assert_eq!(
            doc["model_catalog_json"].as_str(),
            Some("my-local-list.json")
        );
        assert_eq!(doc["features"]["daemon_auto_start"].as_bool(), Some(true));
        assert_eq!(doc["profiles"]["mine"]["model"].as_str(), Some("custom"));
        assert_eq!(
            doc["projects"]["user.project"]["trust_level"].as_str(),
            Some("untrusted")
        );
        let providers = &doc["model_providers"];
        assert!(providers.get("relay").is_none() && providers.get("official").is_none());
        assert_eq!(
            providers["deepseek"]["env_key"].as_str(),
            Some("MY_OWN_PLACEHOLDER")
        );
        assert_eq!(
            providers["deepseek-2"]["base_url"].as_str(),
            Some("https://api.deepseek.com.invalid")
        );
        assert!(saved_key(current.auth()).unwrap().is_some());
        assert!(prepare(base, "", Some(MODELS[1])).unwrap().unchanged());
        crate::prepare_restore(base, Tool::CodexDesktop)
            .unwrap()
            .apply()
            .unwrap();
        let restored = profile.snapshot().unwrap();
        assert!(restored.main() == Some(old) && restored.auth() == Some(login));
    }

    #[test]
    fn cancel_invalid_input_broken_config_and_stale_edit_never_replace_the_pair() {
        let temp = tempdir().unwrap();
        let base = temp.path();
        let profile = crate::store(base, Tool::Codex).unwrap();
        for key in [
            "",
            " \u{200B}",
            "sk-short",
            "sk-fake_malformed+secret",
            "sk-test0123456789\nabcdef",
            "Bearer sk-synthetic_for_local_test_only",
        ] {
            assert!(prepare(base, key, None).is_err());
        }
        assert!(prepare(base, &format!("sk-{}", "x".repeat(201)), None).is_err());
        assert!(prepare(base, &format!("sk-{}", "x".repeat(16)), None).is_ok());
        assert!(prepare(base, &format!("sk-{}", "x".repeat(200)), None).is_ok());
        for model in ["", "deepseek-chat", "deepseek-v4-flash", "gpt-5", KEY] {
            assert!(prepare(base, KEY, Some(model)).is_err());
        }
        let stale = prepare(base, KEY, None).unwrap();
        prepare(base, OTHER, Some(MODELS[1]))
            .unwrap()
            .apply()
            .unwrap();
        let expected = profile.snapshot().unwrap();
        assert!(stale.apply().is_err());
        assert!(expected == profile.snapshot().unwrap());
        for (config, auth) in [
            ("[bad", "{}"),
            ("model_providers = []", "{}"),
            ("profile = 'other'", "{}"),
            ("model_provider = 7", "{}"),
            ("model_providers.mine = false", "{}"),
            ("", "{bad"),
            ("", "[]"),
            ("", r#"{"a":1,"a":2}"#),
        ] {
            profile
                .commit(&profile.snapshot().unwrap(), config, Some(auth))
                .unwrap();
            let before = profile.snapshot().unwrap();
            assert!(prepare(base, KEY, None).is_err());
            assert!(before == profile.snapshot().unwrap());
        }
    }

    #[test]
    fn reuse_requires_an_unambiguous_managed_pair_and_an_exact_platform_host() {
        let temp = tempdir().unwrap();
        let base = temp.path();
        let profile = crate::store(base, Tool::Codex).unwrap();
        prepare(base, KEY, None).unwrap().apply().unwrap();
        let original = profile.snapshot().unwrap();
        let config = original.main().unwrap();
        for changed in [
            config.replace(BASE_URL, "https://api.deepseek.com.invalid"),
            config.replace(BASE_URL, "https://api.solov.cc/v1"),
            config.replace("wire_api = ", "env_key = 'CUSTOM'\nwire_api = "),
            config.replace(
                "requires_openai_auth = true",
                "requires_openai_auth = false",
            ),
            config.replace("wire_api = \"responses\"", "wire_api = \"chat\""),
            config.replace("review_model =", "other_review ="),
        ] {
            profile
                .commit(&profile.snapshot().unwrap(), &changed, original.auth())
                .unwrap();
            assert!(prepare(base, "", None).is_err());
            assert_eq!(inspect(base).unwrap(), None);
        }
        let mixed = format!(r#"{{"OPENAI_API_KEY":"{KEY}","tokens":{{}}}}"#);
        profile
            .commit(&profile.snapshot().unwrap(), config, Some(&mixed))
            .unwrap();
        assert!(prepare(base, "", None).is_err());
        assert_eq!(inspect(base).unwrap(), None);
    }

    #[test]
    fn old_owned_provider_keeps_its_id_and_user_choices_until_switched_away() {
        let mut doc = r#"model_provider = 'team.ds'
model_reasoning_effort = 'max'
model_providers = { 'team.ds' = { name = 'Team', base_url = 'https://api.deepseek.com/v1', request_max_retries = 2 }, deepseek = { env_key = 'OTHER' } }
[analytics]
enabled = false
[desktop]
conversationDetailMode = "STEPS_PROSE"
"#.parse::<DocumentMut>().unwrap();
        merge(&mut doc, MODELS[1]).unwrap();
        let mut doc = doc.to_string().parse::<DocumentMut>().unwrap();
        assert!(is_active(&doc));
        assert_eq!(doc["model_provider"].as_str(), Some("team.ds"));
        assert_eq!(
            doc["model_providers"]["team.ds"]["name"].as_str(),
            Some("Team")
        );
        assert_eq!(
            doc["model_providers"]["team.ds"]["request_max_retries"].as_integer(),
            Some(2)
        );
        assert_eq!(doc["model_reasoning_effort"].as_str(), Some("max"));
        assert_eq!(
            doc["desktop"]["conversationDetailMode"].as_str(),
            Some("STEPS_COMMANDS")
        );
        assert!(!doc.contains_key("analytics"));
        doc["analytics"]["enabled"] = toml_edit::value(false);
        merge(&mut doc, DEFAULT_MODEL).unwrap();
        assert_eq!(doc["analytics"]["enabled"].as_bool(), Some(false));
        assert!(leave(&mut doc).unwrap());
        assert!(!is_active(&doc));
        assert!(doc["model_providers"].get("team.ds").is_none());
        assert_eq!(
            doc["model_providers"]["deepseek"]["env_key"].as_str(),
            Some("OTHER")
        );
        assert_eq!(doc["model_reasoning_effort"].as_str(), Some("xhigh"));
        assert!(!leave(&mut doc).unwrap());
    }

    #[test]
    fn external_provider_fields_are_never_repurposed() {
        for field in [
            "env_key",
            "env_key_instructions",
            "experimental_bearer_token",
            "auth",
            "gateway_oauth",
            "aws",
            "http_headers",
            "env_http_headers",
            "query_params",
        ] {
            let mut doc = format!(
                "model_provider = 'deepseek'\n[model_providers.deepseek]\nbase_url = '{BASE_URL}'\n{field} = 'custom'\n"
            ).parse::<DocumentMut>().unwrap();
            merge(&mut doc, DEFAULT_MODEL).unwrap();
            assert_eq!(doc["model_provider"].as_str(), Some("deepseek-2"));
            assert_eq!(
                doc["model_providers"]["deepseek"][field].as_str(),
                Some("custom")
            );
            assert!(doc["model_providers"]["deepseek-2"].get(field).is_none());
        }
    }
}
