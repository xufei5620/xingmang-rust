//! Restore an isolated, already identified Codex relay profile. The caller
//! owns both snapshots, confirms the switch and commits the two files together.

use crate::{Result, claude, clean, codex, endpoint};
use serde_json::Value as Json;
use toml_edit::{DocumentMut, ImDocument, Item, Table, TableLike};
use xingmang_account_core::Realm;
use xingmang_route_policy::Line;
use xingmang_tool_planner::Tool;

const CONFIG: &str = "无法确认 Codex 配置的来源，已保留原配置。";
const AUTH: &str = "无法安全恢复 Codex 登录信息，已保留原配置。";
const PROVIDERS: &str = "model_providers";
const SELECTOR: &str = "model_provider";
const API_KEY: &str = "OPENAI_API_KEY";

fn parse(raw: &str) -> Result<DocumentMut> {
    clean(Some(raw)).ok_or(CONFIG)?.parse().map_err(|_| CONFIG)
}

fn json(raw: Option<&str>) -> Result<Option<Json>> {
    let Some(text) = clean(raw) else {
        return Ok(None);
    };
    let value = claude::parse_json(text).map_err(|_| AUTH)?;
    if !value.is_object()
        || value
            .get(API_KEY)
            .is_some_and(|v| !v.is_null() && !v.is_string())
    {
        return Err(AUTH);
    }
    Ok(Some(value))
}

fn login(value: &Json) -> Option<Json> {
    let tokens = value.get("tokens")?;
    for field in ["id_token", "access_token"] {
        if tokens.get(field)?.as_str()?.trim().is_empty() {
            return None;
        }
    }
    // A mixed file may already contain a newer login than the saved one.
    // Project only the ChatGPT fields. Never rename the relay's API key.
    let mut result = serde_json::json!({"auth_mode": "chatgpt", "tokens": tokens});
    if let Some(refresh) = value.get("last_refresh").and_then(Json::as_str)
        && !refresh.is_empty()
    {
        result["last_refresh"] = Json::from(refresh);
    }
    Some(result)
}

fn contains_key_material(value: &Json, keys: &[&str]) -> bool {
    match value {
        Json::Object(fields) => fields.iter().any(|(name, field)| {
            name.eq_ignore_ascii_case(API_KEY) || contains_key_material(field, keys)
        }),
        Json::Array(items) => items.iter().any(|v| contains_key_material(v, keys)),
        Json::String(text) => keys.iter().any(|key| text.contains(*key)),
        _ => false,
    }
}

fn official_auth(active: Option<&str>, old: Option<&str>, config: &str) -> Result<Option<String>> {
    let current = json(active)?;
    let saved = json(old)?;
    let inputs = [current.as_ref(), saved.as_ref()];
    let keys: Vec<&str> = inputs
        .into_iter()
        .flatten()
        .filter_map(|input| input.get(API_KEY)?.as_str())
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .collect();
    if keys.iter().any(|key| config.contains(*key)) {
        return Err(AUTH);
    }
    if let Some(login) = inputs.into_iter().flatten().find_map(login) {
        if contains_key_material(&login, &keys) {
            return Err(AUTH);
        }
        let mut text = serde_json::to_string_pretty(&login).map_err(|_| AUTH)?;
        text.push('\n');
        return Ok(Some(text));
    }
    // Unknown shapes may belong to a different client. Never discard them or
    // guess which of their fields can be forwarded to the official account.
    for input in inputs.into_iter().flatten() {
        if input.as_object().ok_or(AUTH)?.keys().any(|field| {
            !matches!(
                field.as_str(),
                API_KEY | "auth_mode" | "tokens" | "last_refresh"
            )
        }) {
            return Err(AUTH);
        }
    }
    // An empty auth.json is interpreted as an invalid ChatGPT login.
    Ok(None)
}

// Only the scheme and host are case insensitive. Do not accept userinfo,
// redirects, URL suffixes, or a case-folded /V1 as proof of ownership.
fn matches_base(url: &str, expected: &str) -> bool {
    let Some(origin) = url.trim_end_matches('/').strip_suffix("/v1") else {
        return false;
    };
    let Some(known) = expected.strip_suffix("/v1") else {
        return false;
    };
    origin.eq_ignore_ascii_case(known)
        || origin
            .strip_suffix(":443")
            .is_some_and(|value| !known.ends_with(":8443") && value.eq_ignore_ascii_case(known))
}

fn relay(url: &str) -> bool {
    crate::deepseek::is_platform_url(url)
        || matches_base(url, "https://38.147.105.28:8443/v1")
        || [Realm::Xingmang, Realm::Legacy].into_iter().any(|realm| {
            [Line::Primary, Line::Direct].into_iter().any(|line| {
                endpoint(Tool::Codex, realm, line).is_ok_and(|base| matches_base(url, base))
            })
        })
}

fn text<'a>(table: &'a dyn TableLike, key: &str) -> Result<Option<&'a str>> {
    table.get(key).map(|v| v.as_str().ok_or(CONFIG)).transpose()
}

fn private(entry: &dyn TableLike) -> bool {
    codex::has_private_route(entry)
        || entry.iter().any(|(key, _)| {
            key.eq_ignore_ascii_case(API_KEY) || key.eq_ignore_ascii_case("api_key")
        })
}

fn provider<'a>(doc: &'a DocumentMut, id: &str) -> Option<&'a dyn TableLike> {
    doc.get(PROVIDERS)?.get(id)?.as_table_like()
}

fn selector(doc: &DocumentMut) -> Result<Option<&str>> {
    let root = doc.as_table();
    if root.contains_key("profile")
        || [
            "openai_base_url",
            "chatgpt_base_url",
            "chatgpt_backend_url",
            "base_url",
            "api_key",
            "openai_api_key",
            API_KEY,
        ]
        .iter()
        .any(|field| root.contains_key(field))
        || !matches!(
            text(root, "forced_login_method")?,
            None | Some("api" | "chatgpt")
        )
    {
        return Err(CONFIG);
    }
    let selected = text(root, SELECTOR)?;
    if selected
        .is_some_and(|id| id.is_empty() || id.trim() != id || id.chars().any(char::is_control))
    {
        return Err(CONFIG);
    }
    Ok(selected)
}

fn relay_id(doc: &DocumentMut) -> Result<&str> {
    let id = selector(doc)?.ok_or(CONFIG)?;
    let entry = provider(doc, id).ok_or(CONFIG)?;
    let url = text(entry, "base_url")?.ok_or(CONFIG)?;
    if codex::reserved(id)
        || private(entry)
        || !relay(url)
        || (crate::deepseek::is_platform_url(url) && crate::deepseek::declared_model(doc).is_none())
        || !matches!(text(entry, "wire_api")?, None | Some("responses"))
        || entry
            .get("requires_openai_auth")
            .is_some_and(|v| v.as_bool() != Some(true))
        || !matches!(
            text(doc.as_table(), "cli_auth_credentials_store")?,
            None | Some("file")
        )
    {
        return Err(CONFIG);
    }
    Ok(id)
}

// An unselected custom provider is the user's own table. An active one or
// one which explicitly sends this account's credentials needs a known route.
fn check_official(doc: &DocumentMut) -> Result<()> {
    let selected = selector(doc)?;
    if text(doc.as_table(), "forced_login_method")? == Some("api") {
        return Err(CONFIG);
    }
    if let Some(id) = selected
        && id != "openai"
        && provider(doc, id).is_none()
    {
        return Err(CONFIG);
    }
    if let Some(all) = doc.get(PROVIDERS) {
        for (id, item) in all.as_table_like().ok_or(CONFIG)?.iter() {
            let entry = item.as_table_like().ok_or(CONFIG)?;
            let url = text(entry, "base_url")?;
            let official_login = entry
                .get("requires_openai_auth")
                .map(|v| v.as_bool().ok_or(CONFIG))
                .transpose()?
                == Some(true);
            if url.is_some_and(relay) {
                return Err(CONFIG);
            }
            if (selected == Some(id) || official_login)
                && (private(entry)
                    || !url.map_or(official_login, |base| {
                        matches_base(base, "https://api.openai.com/v1")
                    }))
            {
                return Err(CONFIG);
            }
        }
    }
    Ok(())
}

// An alias must use the login-dependent endpoint chosen by Codex. A fixed
// api.openai.com address also breaks resumed chats with a ChatGPT login.
fn put_alias(doc: &mut DocumentMut, id: &str) -> Result<()> {
    let all = doc
        .as_table_mut()
        .entry(PROVIDERS)
        .or_insert_with(|| {
            let mut group = Table::new();
            group.set_implicit(true);
            Item::Table(group)
        })
        .as_table_like_mut()
        .ok_or(CONFIG)?;
    if !all.contains_key(id) {
        all.insert(id, Item::Table(Table::new()));
    }
    let entry = all
        .get_mut(id)
        .and_then(Item::as_table_like_mut)
        .ok_or(CONFIG)?;
    if private(entry) {
        return Err(CONFIG);
    }
    entry.remove("base_url");
    entry.remove("supports_websockets");
    codex::set(entry, "name", "OpenAI")?;
    codex::set(entry, "wire_api", "responses")?;
    codex::set(entry, "requires_openai_auth", true)
}

fn strip_overrides(root: &mut Table) -> Result<()> {
    for key in [SELECTOR, "model", "review_model"] {
        text(root, key)?;
        root.remove(key);
    }
    if matches!(
        text(root, "model_catalog_json")?,
        Some("xingmang-models.json" | "xingmang-deepseek-models.json")
    ) {
        root.remove("model_catalog_json");
    }
    for key in ["windows_wsl_setup_acknowledged", "disable_response_storage"] {
        if root.get(key).and_then(Item::as_bool) == Some(true) {
            root.remove(key);
        }
    }
    if root.get("network_access").and_then(Item::as_str) == Some("enabled") {
        root.remove("network_access");
    }
    if root
        .get("analytics")
        .and_then(Item::as_table_like)
        .is_some_and(|table| {
            table.len() == 1 && table.get("enabled").and_then(Item::as_bool) == Some(false)
        })
    {
        root.remove("analytics");
    }
    if root
        .get("otel")
        .and_then(Item::as_table_like)
        .is_some_and(|table| {
            table.len() == 1 && table.get("metrics_exporter").and_then(Item::as_str) == Some("none")
        })
    {
        root.remove("otel");
    }
    if let Some(args) = root.get("notify").and_then(Item::as_array)
        && args.len() == 4
        && args.iter().all(|v| v.is_str())
        && args
            .get(1)
            .and_then(|v| v.as_str())
            .is_some_and(|file| file.rsplit(['/', '\\']).next() == Some("xingmang-hook.cjs"))
        && args.get(2).and_then(|v| v.as_str()) == Some("codex")
    {
        root.remove("notify");
    }
    Ok(())
}

// Removing a TOML key also drops its attached comments. Collect only actual
// line comments next to the removed entries, using parser offsets rather than
// searching for key names inside user strings, quoted keys or nested tables.
fn keep_comments(
    source: &str,
    before: &dyn TableLike,
    after: Option<&dyn TableLike>,
    kept: &mut String,
) {
    for (key, item) in before.iter() {
        let next = after.and_then(|table| table.get(key));
        if let Some(inner) = item.as_table_like() {
            keep_comments(source, inner, next.and_then(Item::as_table_like), kept);
        }
        if next.is_some() {
            continue;
        }
        let Some(span) = item.span() else {
            continue;
        };
        let leading = &source[..span.start];
        let (prior, line) = leading.rsplit_once('\n').unwrap_or(("", leading));
        // The outer assignment already retains comments for an inline table.
        if line.contains('{') || line.matches('=').count() > 1 {
            continue;
        }
        let comments: Vec<_> = prior
            .lines()
            .rev()
            .take_while(|line| line.trim().is_empty() || line.trim_start().starts_with('#'))
            .filter(|line| line.trim_start().starts_with('#'))
            .collect();
        for comment in comments.into_iter().rev() {
            kept.push_str(comment);
            kept.push('\n');
        }
        if item.as_table_like().is_none()
            && let Some(comment) = source[span.end..].lines().next()
            && comment.trim_start().starts_with('#')
        {
            kept.push_str(comment.trim_start());
            kept.push('\n');
        }
    }
}

fn render(source: &str, mut doc: DocumentMut, id: &str, fallback: bool) -> Result<String> {
    let original = clean(Some(source)).ok_or(CONFIG)?;
    if fallback {
        strip_overrides(doc.as_table_mut())?;
    }
    let previous_entry = provider(&doc, id);
    if let Some(entry) = previous_entry {
        if !text(entry, "base_url")?.is_some_and(relay) {
            check_official(&doc)?;
            return Ok(source.to_owned());
        }
    } else if !fallback {
        // Keep every byte of a normal official snapshot, even CRLF and EOF
        // comments. Let the TOML writer quote dotted or unusual provider IDs.
        let mut alias = parse("")?;
        put_alias(&mut alias, id)?;
        let newline = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let mut appended = source.to_owned();
        if !source.is_empty() && !source.ends_with('\n') {
            appended.push_str(newline);
        }
        appended.push_str(&alias.to_string().replace('\n', newline));
        if let Ok(check) = parse(&appended)
            && provider(&check, id).is_some()
        {
            check_official(&check)?;
            return Ok(appended);
        }
        // An inline model_providers table cannot be extended with a header.
    }
    put_alias(&mut doc, id)?;
    let mut output = String::new();
    if original != source {
        output.push('\u{feff}');
    }
    if original.contains('#') {
        let before = ImDocument::parse(original).map_err(|_| CONFIG)?;
        keep_comments(
            original,
            before.as_table(),
            Some(doc.as_table()),
            &mut output,
        );
    }
    output.push_str(&doc.to_string());
    let check = parse(&output)?;
    check_official(&check)?;
    if provider(&check, id).is_none() {
        return Err(CONFIG);
    }
    Ok(output)
}

/// No source history means clean the current settings in place. An explicit
/// empty profile has no settings to inherit, but old chats still require their
/// exact case-sensitive provider ID. None on output means remove that file.
pub(crate) fn restore(
    current: Option<&str>,
    auth: Option<&str>,
    previous: Option<(Option<&str>, Option<&str>)>,
) -> crate::Result<(Option<String>, Option<String>)> {
    let current = current.ok_or(CONFIG)?;
    let active = parse(current)?;
    let id = relay_id(&active)?.to_owned();
    let (old, saved_login) = previous.unwrap_or_default();
    let config = match old {
        Some(source) => {
            let doc = parse(source)?;
            let selected = selector(&doc)?;
            if selected.is_some_and(|name| name != "openai" && provider(&doc, name).is_none()) {
                return Err(CONFIG);
            }
            if selected
                .and_then(|name| provider(&doc, name))
                .and_then(|entry| entry.get("base_url"))
                .and_then(Item::as_str)
                .is_some_and(relay)
            {
                // A previous version could mistake a different relay site for
                // the official account. Never restore that route or its key.
                relay_id(&doc)?;
                render(current, active, &id, true)?
            } else {
                render(source, doc, &id, false)?
            }
        }
        None if previous == Some((None, None)) => render("", parse("")?, &id, false)?,
        None => render(current, active, &id, true)?,
    };
    let auth = official_auth(auth, saved_login, &config)?;
    Ok((Some(config), auth))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = r#"{"OPENAI_API_KEY":"synthetic-relay-only"}"#;
    const LOGIN: &str = r#"{"auth_mode":"chatgpt","tokens":{"id_token":"synthetic-id","access_token":"synthetic-access","refresh_token":"synthetic-refresh","account_id":"synthetic-account"},"last_refresh":"2026-08-12T00:00:00Z"}"#;
    const ACTIVE: &str = "\
model_provider = 'OpenAI'
model = 'relay-only'
review_model = 'relay-review'
[model_providers.OpenAI]
name = 'OpenAI'
base_url = 'https://xm.solov.cc/v1'
requires_openai_auth = true
wire_api = 'responses'
supports_websockets = true
";

    fn assert_alias(config: &str, name: &str) {
        let doc = parse(config).unwrap();
        let entry = doc["model_providers"][name].as_table_like().unwrap();
        assert_eq!(entry.len(), 3);
        assert_eq!(entry.get("name").unwrap().as_str(), Some("OpenAI"));
        assert_eq!(entry.get("wire_api").unwrap().as_str(), Some("responses"));
        assert_eq!(
            entry.get("requires_openai_auth").unwrap().as_bool(),
            Some(true)
        );
    }

    #[test]
    fn removes_the_relay_only_and_keeps_the_live_chatgpt_login() {
        let current = format!(
            "# user's header\n\
             model_catalog_json = 'xingmang-models.json'\n\
             network_access = 'enabled'\n\
             windows_wsl_setup_acknowledged = true\n\
             disable_response_storage = true\n\
             approval_policy  = 'never' # user's choice\n\
             sandbox_mode = 'workspace-write'\n\
             {ACTIVE}\n\
             [features]\nmemories = true\n\
             [sandbox_workspace_write]\nnetwork_access = true\n\
             [analytics]\nenabled = false\n\
             [otel]\nmetrics_exporter = 'none'\n\
             [projects.'test.project']\nmodel = 'mine'\n\
             [model_providers.mine]\nbase_url = 'https://custom.invalid/v1'\n"
        );
        let mut mixed = serde_json::from_str::<Json>(LOGIN).unwrap();
        mixed["OPENAI_API_KEY"] = Json::from("synthetic-relay-only");
        let (config, login) = restore(Some(&current), Some(&mixed.to_string()), None).unwrap();
        let text = config.unwrap();
        assert_alias(&text, "OpenAI");
        assert!(text.contains("# user's header"));
        assert!(text.contains("approval_policy  = 'never' # user's choice"));
        assert!(!text.contains("xm.solov.cc"));
        let doc = parse(&text).unwrap();
        for field in [
            "model_provider",
            "model",
            "review_model",
            "model_catalog_json",
            "disable_response_storage",
            "windows_wsl_setup_acknowledged",
            "network_access",
            "analytics",
            "otel",
        ] {
            assert!(!doc.contains_key(field));
        }
        assert_eq!(
            doc["projects"]["test.project"]["model"].as_str(),
            Some("mine")
        );
        assert_eq!(doc["features"]["memories"].as_bool(), Some(true));
        assert_eq!(
            doc["sandbox_workspace_write"]["network_access"].as_bool(),
            Some(true)
        );
        assert_eq!(
            doc["model_providers"]["mine"]["base_url"].as_str(),
            Some("https://custom.invalid/v1")
        );
        assert_eq!(json(login.as_deref()).unwrap(), json(Some(LOGIN)).unwrap());
    }

    #[test]
    fn every_supported_site_is_detached_without_creating_empty_auth() {
        for url in [
            "https://xm.solov.cc/v1",
            "https://xm-direct.solov.cc/v1/",
            "https://api.solov.cc/v1",
            "https://api-direct.solov.cc/v1",
            "https://38.147.105.28:8443/v1",
        ] {
            let current = ACTIVE.replace("https://xm.solov.cc/v1", url);
            let (config, login) = restore(Some(&current), Some(KEY), None).unwrap();
            assert!(login.is_none());
            let config = config.unwrap();
            assert_alias(&config, "OpenAI");
            assert!(!config.contains(url));
        }
    }

    #[test]
    fn restores_official_text_and_adds_a_quoted_history_alias_only_once() {
        let active = ACTIVE
            .replace("OpenAI", "team.one")
            .replace("[model_providers.team.one]", "[model_providers.'team.one']");
        let source = "# official\r\nmodel   = 'official-model'\r\n[projects.mine]\r\ntrust_level = 'untrusted'\r\n# end";
        let (config, auth) =
            restore(Some(&active), Some(KEY), Some((Some(source), Some(LOGIN)))).unwrap();
        let next = config.unwrap();
        assert!(next.starts_with(source));
        assert_alias(&next, "team.one");
        assert_eq!(json(auth.as_deref()).unwrap(), json(Some(LOGIN)).unwrap());
        let again = restore(Some(&active), Some(KEY), Some((Some(&next), Some(LOGIN)))).unwrap();
        assert_eq!(again, (Some(next), auth));
    }

    #[test]
    fn distinguishes_absent_history_from_an_explicitly_empty_profile() {
        let active = format!("approval_policy = 'on-request'\n{ACTIVE}");
        let (fallback, _) = restore(Some(&active), Some(KEY), None).unwrap();
        assert!(fallback.unwrap().contains("approval_policy"));
        let (config, auth) = restore(Some(&active), Some(KEY), Some((None, None))).unwrap();
        let config = config.unwrap();
        assert_alias(&config, "OpenAI");
        assert!(!config.contains("approval_policy"));
        assert!(auth.is_none());
    }

    #[test]
    fn respects_user_owned_and_existing_official_tables_and_comments() {
        for source in [
            "# before\n[model_providers.OpenAI]\nname = 'mine'\nbase_url = 'https://custom.invalid/v1'\n",
            "model_provider = 'OpenAI'\n[model_providers.OpenAI]\nname = 'OpenAI'\nbase_url = 'https://api.openai.com/v1'\n",
            "[model_providers.OpenAI]\nrequires_openai_auth = true # already here\n",
        ] {
            let (config, _) = restore(Some(ACTIVE), Some(KEY), Some((Some(source), None))).unwrap();
            assert_eq!(config.as_deref(), Some(source));
        }
    }

    #[test]
    fn supports_inline_tables_and_detaches_routes_in_old_snapshots() {
        for source in [
            "model_providers = { mine = { name = 'mine' } } # inline\n",
            "model_providers.mine.name = 'mine'\n[model_providers.OpenAI]\nbase_url = 'https://api.solov.cc/v1'\nrequires_openai_auth = true\n",
        ] {
            let (config, _) = restore(Some(ACTIVE), Some(KEY), Some((Some(source), None))).unwrap();
            let config = config.unwrap();
            assert_alias(&config, "OpenAI");
            assert!(!config.contains("solov.cc"));
            assert_eq!(
                parse(&config).unwrap()["model_providers"]["mine"]["name"].as_str(),
                Some("mine")
            );
        }
        let stale = ACTIVE.replace("xm.solov.cc", "api.solov.cc");
        let (config, login) =
            restore(Some(ACTIVE), Some(KEY), Some((Some(&stale), Some(KEY)))).unwrap();
        let config = config.unwrap();
        assert_alias(&config, "OpenAI");
        assert!(!config.contains("solov.cc"));
        assert!(login.is_none());
    }

    #[test]
    fn prefers_a_complete_current_login_and_discards_incomplete_residue() {
        let prior = LOGIN.replace("synthetic-id", "older-id");
        let (_, auth) = restore(Some(ACTIVE), Some(LOGIN), Some((None, Some(&prior)))).unwrap();
        assert_eq!(json(auth.as_deref()).unwrap(), json(Some(LOGIN)).unwrap());
        for residue in [
            None,
            Some("{}"),
            Some(r#"{"tokens":{},"last_refresh":"stale"}"#),
            Some(KEY),
        ] {
            let (_, auth) = restore(Some(ACTIVE), residue, None).unwrap();
            assert!(auth.is_none());
        }
    }

    #[test]
    fn refuses_unknown_ownership_and_credentials_without_echoing_contents() {
        assert!(restore(None, Some(KEY), None).is_err());
        for bad in [
            ACTIVE.replace("xm.solov.cc", "xm.solov.cc.invalid"),
            ACTIVE.replace("xm.solov.cc", "api.deepseek.com"),
            ACTIVE.replace("/v1", "/v1?redirect=unsafe"),
            ACTIVE.replace("/v1", "/other"),
            ACTIVE.replace("OpenAI", "openai"),
            format!("profile = 'other'\n{ACTIVE}"),
            format!("openai_base_url = 'https://custom.invalid/'\n{ACTIVE}"),
            format!("{ACTIVE}env_key = 'private'\n"),
            format!("{ACTIVE}http_headers = {{ Authorization = 'private' }}\n"),
        ] {
            let error = restore(Some(&bad), Some(KEY), Some((None, None))).unwrap_err();
            assert!(!error.contains("synthetic"));
            assert!(!error.contains("private"));
        }
        let foreign = ACTIVE.replace("xm.solov.cc", "custom.invalid");
        for source in [
            "[broken",
            &foreign,
            "profile = 'unknown'",
            "model_providers = 1",
            "model_provider = 'OpenAI'",
        ] {
            assert!(restore(Some(ACTIVE), Some(KEY), Some((Some(source), Some(LOGIN)))).is_err());
        }
        for auth in [
            "[]",
            "{broken",
            r#"{"tokens":{},"tokens":{}}"#,
            r#"{"tokens":{"id_token":"synthetic-relay-only","access_token":"fake"}}"#,
        ] {
            assert!(restore(Some(ACTIVE), Some(KEY), Some((None, Some(auth)))).is_err());
        }
    }
}
