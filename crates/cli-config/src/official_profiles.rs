//! Pure official-account previews. A saved pre-connection profile is a whole
//! document, including its absence. It is distinct from a rotating write backup.
//! The caller owns the file transaction, account binding and confirmation UI.

use crate::{Result, clean, endpoint};
use serde_json::Value as Json;
use std::collections::BTreeSet;
use toml_edit::{DocumentMut, Item, TableLike, Value};
use xingmang_account_core::Realm;
use xingmang_route_policy::Line;
use xingmang_tool_planner::Tool;

const UNKNOWN: &str = "无法确认当前配置使用星芒中转，已取消切换。";
const INVALID: &str = "工具配置或接入前的快照无法安全读取，已取消切换。";
const UNSAFE: &str = "切回后仍可能使用中转地址或密钥，已保留原配置。";
const BASE: &str = "ANTHROPIC_BASE_URL";
const TOKEN: &str = "ANTHROPIC_AUTH_TOKEN";
const DEFAULT_MODEL: &str = "ANTHROPIC_DEFAULT_MODEL";

fn source(text: &str) -> Result<&str> {
    if text.len() > 2 * 1024 * 1024 {
        return Err(INVALID);
    }
    clean(Some(text)).ok_or(INVALID)
}

// Only the scheme and hostname are case-insensitive. In particular a URL
// prefix, query, userinfo or a different path cannot establish ownership.
fn site(tool: Tool, url: &str) -> Option<Realm> {
    let url = url.trim_end_matches('/');
    let origin = match tool {
        Tool::Claude => url,
        Tool::Grok => url.strip_suffix("/v1")?,
        _ => return None,
    };
    if origin.eq_ignore_ascii_case("https://38.147.105.28:8443") {
        return Some(Realm::Xingmang);
    }
    let origin = origin.strip_suffix(":443").unwrap_or(origin);
    [Realm::Xingmang, Realm::Legacy].into_iter().find(|&realm| {
        [Line::Primary, Line::Direct].into_iter().any(|line| {
            endpoint(Tool::Claude, realm, line).is_ok_and(|base| origin.eq_ignore_ascii_case(base))
        })
    })
}

// A noncanonical URL cannot authorize a switch. It still must not become a
// destination for an official login when a profile is restored.
pub(crate) fn protected_origin(url: &str) -> Option<Realm> {
    let (_, address) = url.trim().split_once("://")?;
    let authority = address
        .split(['/', '?', '#', '\\'])
        .next()?
        .rsplit('@')
        .next()?;
    let host = authority.split(':').next()?.trim_end_matches('.');
    if host == "38.147.105.28" {
        return Some(Realm::Xingmang);
    }
    site(Tool::Claude, &format!("https://{host}"))
}

fn relay_key(key: Option<&str>) -> Result<zeroize::Zeroizing<String>> {
    let key = key.ok_or(UNKNOWN)?;
    let normalized = crate::normalized_key(key).map_err(|_| UNKNOWN)?;
    if normalized.as_str() != key {
        return Err(UNKNOWN);
    }
    Ok(normalized)
}

fn claude_document(text: &str) -> Result<Json> {
    let root = crate::claude::parse_json(source(text)?)?;
    if !root.is_object()
        || root.get("model").is_some_and(|v| !v.is_string())
        || root.get("apiKeyHelper").is_some_and(|v| !v.is_string())
    {
        return Err(INVALID);
    }
    if let Some(env) = root.get("env") {
        for (name, value) in env.as_object().ok_or(INVALID)? {
            let upper = name.to_ascii_uppercase();
            if matches!(
                upper.as_str(),
                BASE | TOKEN
                    | DEFAULT_MODEL
                    | "ANTHROPIC_API_KEY"
                    | "CLAUDE_CODE_OAUTH_TOKEN"
                    | "ANTHROPIC_CUSTOM_HEADERS"
            ) && (name != &upper || !value.is_string())
            {
                return Err(INVALID);
            }
        }
    }
    if let Some(permissions) = root.get("permissions") {
        let entries = permissions.as_object().ok_or(INVALID)?;
        if let Some(deny) = entries.get("deny")
            && !deny
                .as_array()
                .is_some_and(|v| v.iter().all(Json::is_string))
        {
            return Err(INVALID);
        }
    }
    Ok(root)
}

fn has_active_cloud_backend(env: &Json) -> bool {
    env.as_object().is_some_and(|map| {
        map.iter().any(|(name, value)| {
            matches!(
                name.to_ascii_uppercase().as_str(),
                "CLAUDE_CODE_USE_BEDROCK"
                    | "CLAUDE_CODE_USE_VERTEX"
                    | "CLAUDE_CODE_USE_FOUNDRY"
                    | "CLAUDE_CODE_USE_ANTHROPIC_AWS"
                    | "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD"
            ) && match value {
                Json::Bool(enabled) => *enabled,
                Json::Number(number) => number.as_f64() != Some(0.0),
                Json::String(s) => !matches!(
                    s.trim().to_ascii_lowercase().as_str(),
                    "" | "0" | "false" | "off" | "no"
                ),
                _ => true,
            }
        })
    })
}

pub(crate) fn json_contains(value: &Json, secret: &str) -> bool {
    match value {
        Json::String(s) => s.contains(secret),
        Json::Array(items) => items.iter().any(|item| json_contains(item, secret)),
        Json::Object(map) => map
            .iter()
            .any(|(k, v)| k.contains(secret) || json_contains(v, secret)),
        _ => false,
    }
}

// The old model picker wrote both the canonical label and the complete id.
// A customer-edited label, description or extra property makes it user owned.
fn picker_label(model: &str) -> String {
    let mut words = Vec::new();
    let mut version = Vec::new();
    for part in model[7..].split('-').filter(|s| !s.is_empty()) {
        if part.bytes().all(|b| b.is_ascii_digit()) && part.len() == 8 {
            continue;
        }
        if part.bytes().all(|b| b.is_ascii_digit()) && part.len() <= 2 {
            version.push(part);
        } else if part.as_bytes()[0].is_ascii_alphabetic()
            && part.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            let mut word = part.to_ascii_lowercase();
            word[..1].make_ascii_uppercase();
            words.push(word);
        } else {
            return model.to_owned();
        }
    }
    if words.is_empty() {
        return model.to_owned();
    }
    if !version.is_empty() {
        words.insert(1, version.join("."));
    }
    words.join(" ")
}

fn managed_picker(picker: &Json) -> bool {
    let Some(rows) = picker.get("options").and_then(Json::as_array) else {
        return false;
    };
    picker.as_object().is_some_and(|o| o.len() == 2)
        && picker["replaceBuiltInOptions"] == true
        && (1..=20).contains(&rows.len())
        && rows.iter().all(|row| {
            let Some(id) = row.get("model").and_then(Json::as_str) else {
                return false;
            };
            row.as_object().is_some_and(|o| o.len() == 3)
                && id
                    .get(..7)
                    .is_some_and(|p| p.eq_ignore_ascii_case("claude-"))
                && row["description"] == id
                && row["label"] == picker_label(id)
        })
}

fn withdraw_claude(root: &mut Json) -> Result<()> {
    let root = root.as_object_mut().ok_or(INVALID)?;
    let env = root
        .get_mut("env")
        .and_then(Json::as_object_mut)
        .ok_or(INVALID)?;
    env.shift_remove(BASE);
    env.shift_remove(TOKEN);
    let default = env.shift_remove(DEFAULT_MODEL);
    if env.is_empty() {
        root.shift_remove("env");
    }
    // A manually changed model and the fallback list are independent choices.
    if default.is_some() && root.get("model") == default.as_ref() {
        root.shift_remove("model");
    }
    if root.get("modelPicker").is_some_and(managed_picker) {
        root.shift_remove("modelPicker");
    }
    if root.get("skipWebFetchPreflight").and_then(Json::as_bool) == Some(true) {
        root.shift_remove("skipWebFetchPreflight");
    }
    if let Some(permissions) = root.get_mut("permissions").and_then(Json::as_object_mut)
        && let Some(deny) = permissions.get_mut("deny").and_then(Json::as_array_mut)
        && deny.iter().any(|item| item == "Artifact")
        && deny.iter().any(|item| item == "DesignSync")
    {
        deny.retain(|entry| entry != "Artifact" && entry != "DesignSync");
        if deny.is_empty() {
            permissions.shift_remove("deny");
        }
        if permissions.is_empty() {
            root.shift_remove("permissions");
        }
    }
    Ok(())
}

pub(crate) fn claude(
    current: Option<&str>,
    previous: Option<Option<&str>>,
) -> Result<Option<String>> {
    let original = current.ok_or(UNKNOWN)?;
    let mut active = claude_document(original)?;
    let env = &active["env"];
    site(Tool::Claude, env[BASE].as_str().ok_or(UNKNOWN)?).ok_or(UNKNOWN)?;
    let key = relay_key(env[TOKEN].as_str())?;
    // These are rejected by the preview writer as well. An ambiguous current
    // authentication source must never authorize replacing the file.
    if has_active_cloud_backend(env)
        || ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"]
            .iter()
            .any(|name| env[*name].as_str().is_some_and(|value| !value.is_empty()))
        || active["apiKeyHelper"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        || env["ANTHROPIC_CUSTOM_HEADERS"]
            .as_str()
            .is_some_and(|headers| {
                headers.lines().any(|line| {
                    line.split_once(':').is_some_and(|(name, _)| {
                        name.trim().eq_ignore_ascii_case("authorization")
                            || name.trim().eq_ignore_ascii_case("x-api-key")
                    })
                })
            })
    {
        return Err(UNKNOWN);
    }
    if let Some(snapshot) = previous {
        let Some(text) = snapshot else {
            return Ok(None);
        };
        let saved = claude_document(text)?;
        if saved["env"][BASE]
            .as_str()
            .and_then(protected_origin)
            .is_some()
            || json_contains(&saved, &key)
        {
            return Err(UNSAFE);
        }
        return Ok(Some(text.to_owned()));
    }

    withdraw_claude(&mut active)?;
    if json_contains(&active, &key) {
        return Err(UNSAFE);
    }
    let mut out = serde_json::to_string_pretty(&active).map_err(|_| INVALID)?;
    if original.starts_with('\u{feff}') {
        out.insert(0, '\u{feff}');
    }
    out.push('\n');
    if original.contains("\r\n") {
        out = out.replace('\n', "\r\n");
    }
    if claude_document(&out)? != active {
        return Err(INVALID);
    }
    Ok(Some(out))
}

fn grok_document(text: &str) -> Result<DocumentMut> {
    let doc = source(text)?.parse::<DocumentMut>().map_err(|_| INVALID)?;
    for name in ["models", "model", "endpoints"] {
        if doc.get(name).is_some_and(|entry| !entry.is_table_like()) {
            return Err(INVALID);
        }
    }
    if let Some(models) = doc.get("models") {
        for role in [
            "default",
            "web_search",
            "session_summary",
            "image_description",
        ] {
            if let Some(value) = models.get(role) {
                let id = value.as_str().ok_or(INVALID)?;
                if id.trim() != id || id.is_empty() || id.chars().any(char::is_control) {
                    return Err(INVALID);
                }
            }
        }
        if let Some(list) = models.get("allowed_models")
            && !list.as_array().is_some_and(|a| a.iter().all(Value::is_str))
        {
            return Err(INVALID);
        }
    }
    if let Some(tables) = doc.get("model").and_then(Item::as_table_like) {
        for (_, entry) in tables.iter() {
            let entry = entry.as_table_like().ok_or(INVALID)?;
            for field in ["base_url", "api_key", "model"] {
                if entry.get(field).is_some_and(|item| !item.is_str()) {
                    return Err(INVALID);
                }
            }
        }
    }
    if image_url(&doc).is_some_and(|item| !item.is_str()) {
        return Err(INVALID);
    }
    Ok(doc)
}

fn image_url(doc: &DocumentMut) -> Option<&Item> {
    doc.get("endpoints")?.get("xai_api_base_url")
}

struct GrokRelay<'a> {
    realm: Realm,
    aliases: BTreeSet<&'a str>,
    keys: BTreeSet<&'a str>,
}

impl<'a> GrokRelay<'a> {
    fn identify(doc: &'a DocumentMut) -> Result<Self> {
        let selected = doc
            .get("models")
            .and_then(|m| m.get("default"))
            .and_then(Item::as_str)
            .ok_or(UNKNOWN)?;
        let tables = doc
            .get("model")
            .and_then(Item::as_table_like)
            .ok_or(UNKNOWN)?;
        let active = tables.get(selected).ok_or(UNKNOWN)?;
        let realm = active
            .get("base_url")
            .and_then(Item::as_str)
            .and_then(|url| site(Tool::Grok, url))
            .ok_or(UNKNOWN)?;
        relay_key(active.get("api_key").and_then(Item::as_str))?;
        let mut aliases = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for (alias, entry) in tables.iter() {
            let Some(url) = entry.get("base_url").and_then(Item::as_str) else {
                continue;
            };
            if site(Tool::Grok, url) == Some(realm) {
                aliases.insert(alias);
                if let Some(key) = entry.get("api_key").and_then(Item::as_str)
                    && !key.trim().is_empty()
                {
                    keys.insert(key.trim());
                }
            }
        }
        // Limit the number of complete output scans for adversarial profiles.
        if keys.len() > 64 {
            return Err(INVALID);
        }
        Ok(Self {
            realm,
            aliases,
            keys,
        })
    }

    fn withdraw(&self, doc: &mut DocumentMut) -> Result<()> {
        let tables = doc
            .get_mut("model")
            .and_then(Item::as_table_like_mut)
            .ok_or(INVALID)?;
        for alias in &self.aliases {
            tables.remove(alias);
        }
        if tables.is_empty() {
            doc.remove("model");
        }

        let models = doc
            .get_mut("models")
            .and_then(Item::as_table_like_mut)
            .ok_or(INVALID)?;
        // Old Grok builds used additional selector names. Only exact references
        // to withdrawn tables should go, including quoted names containing dots.
        let references: Vec<_> = models
            .iter()
            .filter(|(_, value)| value.as_str().is_some_and(|id| self.aliases.contains(id)))
            .map(|(key, _)| key.to_owned())
            .collect();
        for key in references {
            models.remove(&key);
        }
        if let Some(list) = models
            .get_mut("allowed_models")
            .and_then(Item::as_array_mut)
        {
            list.retain(|item| !item.as_str().is_some_and(|id| self.aliases.contains(id)));
            if list.is_empty() {
                models.remove("allowed_models");
            }
        }
        if models.is_empty() {
            doc.remove("models");
        }

        // The image API can carry the official login independently of chat.
        if let Some(url) = image_url(doc).and_then(Item::as_str) {
            if site(Tool::Grok, url) != Some(self.realm) {
                return Err(UNSAFE);
            }
            let endpoints = doc
                .get_mut("endpoints")
                .and_then(Item::as_table_like_mut)
                .ok_or(INVALID)?;
            endpoints.remove("xai_api_base_url");
            if endpoints.is_empty() {
                doc.remove("endpoints");
            }
        }
        Ok(())
    }

    fn validate_output(&self, text: &str, snapshot: bool) -> Result<()> {
        let doc = grok_document(text)?;
        if self.keys.iter().any(|key| text.contains(*key))
            || table_contains_key(doc.as_table(), &self.keys)
        {
            return Err(UNSAFE);
        }
        let prohibited =
            |url: &str| protected_origin(url).is_some_and(|realm| snapshot || realm == self.realm);
        if image_url(&doc)
            .and_then(Item::as_str)
            .is_some_and(prohibited)
        {
            return Err(UNSAFE);
        }
        if let Some(tables) = doc.get("model").and_then(Item::as_table_like) {
            for (_, entry) in tables.iter() {
                if entry
                    .get("base_url")
                    .and_then(Item::as_str)
                    .is_some_and(prohibited)
                {
                    return Err(UNSAFE);
                }
            }
        }
        Ok(())
    }
}

// Raw substring checks alone miss escaped API keys in TOML basic strings.
fn table_contains_key(table: &dyn TableLike, keys: &BTreeSet<&str>) -> bool {
    table.iter().any(|(name, item)| {
        keys.contains(name)
            || match item {
                Item::None => false,
                Item::Value(v) => value_contains_key(v, keys),
                Item::Table(t) => table_contains_key(t, keys),
                Item::ArrayOfTables(a) => a.iter().any(|t| table_contains_key(t, keys)),
            }
    })
}

fn value_contains_key(value: &Value, keys: &BTreeSet<&str>) -> bool {
    match value {
        Value::String(s) => keys.iter().any(|key| s.value().contains(*key)),
        Value::Array(a) => a.iter().any(|v| value_contains_key(v, keys)),
        Value::InlineTable(t) => table_contains_key(t, keys),
        _ => false,
    }
}

fn grok_text(original: &str, doc: &DocumentMut) -> Result<String> {
    let mut out = doc.to_string().replace("\r\n", "\n");
    // toml_edit stores the file header with the first table, which might
    // itself be withdrawn. Preserve that comment and the file's line style.
    let text = source(original)?;
    let header: String = text
        .split_inclusive('\n')
        .take_while(|line| line.trim().is_empty() || line.trim_start().starts_with('#'))
        .collect();
    let header = header.replace("\r\n", "\n");
    if header.contains('#') && !out.starts_with(&header) {
        out.insert_str(0, &header);
    }
    if original.starts_with('\u{feff}') {
        out.insert(0, '\u{feff}');
    }
    if !text.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    if text.contains("\r\n") {
        out = out.replace('\n', "\r\n");
    }
    Ok(out)
}

pub(crate) fn grok(
    current: Option<&str>,
    previous: Option<Option<&str>>,
) -> Result<Option<String>> {
    let original = current.ok_or(UNKNOWN)?;
    let doc = grok_document(original)?;
    let relay = GrokRelay::identify(&doc)?;
    if let Some(snapshot) = previous {
        if let Some(text) = snapshot {
            relay.validate_output(text, true)?;
        }
        return Ok(snapshot.map(str::to_owned));
    }
    let mut next = doc.clone();
    relay.withdraw(&mut next)?;
    let text = grok_text(original, &next)?;
    relay.validate_output(&text, false)?;
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Relay;
    use serde_json::json;

    const SECRET: &str = "synthetic-relay-token";
    const CLAUDE: &str = r#"{"env":{"ANTHROPIC_AUTH_TOKEN":"synthetic-relay-token","ANTHROPIC_BASE_URL":"https://xm.solov.cc"}}"#;
    const GROK: &str = "\
[models]
default = 'grok'
[model.grok]
base_url = 'https://xm.solov.cc/v1'
api_key = 'synthetic-relay-token'
";

    #[test]
    fn restore_pre_connection_documents_byte_for_byte_including_bom_and_absence() {
        let old = concat!(
            "\u{feff}{\r\n",
            r#" "model":"opus", "env":{"ANTHROPIC_BASE_URL":"https://custom.invalid/anthropic","#,
            r#" "ANTHROPIC_AUTH_TOKEN":"synthetic-foreign-token","ANTHROPIC_MODEL":"external"},"#,
            r#" "apiKeyHelper":"custom-helper","permissions":{"deny":["Artifact"]}}"#,
            "\r\n"
        );
        assert_eq!(
            claude(Some(CLAUDE), Some(Some(old))).unwrap().as_deref(),
            Some(old)
        );
        let old = "\u{feff}# 原有设置\r\n[cli]\r\nauto_update = true # 保留";
        assert_eq!(
            grok(Some(GROK), Some(Some(old))).unwrap().as_deref(),
            Some(old)
        );
        assert_eq!(claude(Some(CLAUDE), Some(None)).unwrap(), None);
        assert_eq!(grok(Some(GROK), Some(None)).unwrap(), None);
        assert_eq!(
            grok(Some(GROK), Some(Some(""))).unwrap().as_deref(),
            Some("")
        );
        assert!(claude(Some(CLAUDE), None).unwrap().is_some());
        assert!(grok(Some(GROK), None).unwrap().is_some());
    }

    #[test]
    fn claude_takes_back_the_paired_model_and_its_menu_only() {
        let mut settings = claude_document(CLAUDE).unwrap();
        settings["env"][DEFAULT_MODEL] = json!("claude-sonnet-4-6");
        settings["env"]["DISABLE_AUTOUPDATER"] = json!("1");
        settings["env"]["CUSTOM"] = json!("keep");
        settings["model"] = json!("claude-sonnet-4-6");
        settings["skipWebFetchPreflight"] = json!(true);
        settings["fallbackModel"] = json!(["claude-opus-5"]);
        settings["permissions"] = json!({
            "defaultMode": "plan", "allow": ["Read"],
            "deny": ["Artifact", "Bash(curl:*)", "DesignSync"]
        });
        settings["modelPicker"] = json!({
            "replaceBuiltInOptions": true, "options": [
                {"model": "claude-sonnet-4-6", "label": "Sonnet 4.6", "description": "claude-sonnet-4-6"},
                {"model": "claude-3-7-sonnet-20250219", "label": "Sonnet 3.7", "description": "claude-3-7-sonnet-20250219"}
            ]
        });
        let text = claude(Some(&settings.to_string()), None).unwrap().unwrap();
        assert_eq!(
            claude_document(&text).unwrap(),
            json!({
                "env": {"DISABLE_AUTOUPDATER":"1", "CUSTOM":"keep"},
                "fallbackModel": ["claude-opus-5"],
                "permissions": {"defaultMode":"plan","allow":["Read"],"deny":["Bash(curl:*)"]}
            })
        );
        settings["model"] = json!("user-model");
        settings["modelPicker"]["options"][0]["label"] = json!("My own label");
        settings["permissions"]["deny"] = json!(["Artifact"]);
        let text = claude(Some(&settings.to_string()), None).unwrap().unwrap();
        let kept = claude_document(&text).unwrap();
        assert_eq!(kept["model"], "user-model");
        assert_eq!(kept["modelPicker"], settings["modelPicker"]);
        assert_eq!(kept["permissions"], settings["permissions"]);
        assert!(claude(Some(&text), None).is_err());
    }

    #[test]
    fn grok_removes_selected_site_only_across_routes_and_model_aliases() {
        let original = r#"# My profile
[models]
default = "my.route"
session_summary = 'grok'
web_search = "old"
image_description = "mine"
allowed_models = ["my.route", "old", "mine", "grok"] # keep my choices
[model."my.route"]
base_url = "https://xm-direct.solov.cc/v1"
api_key = "synthetic-relay-token"
[model.grok]
base_url = "HTTPS://XM.SOLOV.CC/v1/"
[model.old]
base_url = "https://38.147.105.28:8443/v1"
api_key = "synthetic-old-token"
[model.history]
base_url = "https://api.solov.cc/v1"
api_key = "synthetic-history-token"
# My own route
[model.mine]
base_url = "https://my.invalid/v1"
api_key = 'synthetic-custom-token' # mine
[endpoints]
xai_api_base_url = "https://xm.solov.cc/v1/"
feedback_base_url = "https://feedback.invalid"
[features]
video_gen = false
"#;
        let original = format!("\u{feff}{}", original.replace('\n', "\r\n"));
        let text = grok(Some(&original), None).unwrap().unwrap();
        let after = grok_document(&text).unwrap();
        let models = &after["models"];
        assert_eq!(models["allowed_models"].as_array().unwrap().len(), 1);
        assert_eq!(models["allowed_models"][0].as_str(), Some("mine"));
        assert_eq!(models["image_description"].as_str(), Some("mine"));
        assert!(models.get("default").is_none() && models.get("web_search").is_none());
        assert!(models.get("session_summary").is_none());
        assert!(after["model"].get("history").is_some());
        assert!(image_url(&after).is_none());
        assert_eq!(after["features"]["video_gen"].as_bool(), Some(false));
        assert!(text.starts_with("\u{feff}# My profile\r\n"));
        assert!(text.contains("# My own route\r\n[model.mine]\r\n"));
        assert!(text.contains("api_key = 'synthetic-custom-token' # mine\r\n"));
        assert!(text.contains("# keep my choices"));
        assert!(text.contains("feedback_base_url"));
        assert!(!text.contains("synthetic-old-token") && !text.contains(SECRET));
        assert!(grok(Some(&text), None).is_err());
    }

    #[test]
    fn grok_handles_inline_tables_and_quoted_legacy_aliases() {
        let input = r#"models = {default = 'a.b', allowed_models = ['a.b']}
model = { 'a.b' = {base_url = 'https://api-direct.solov.cc/v1', api_key = 'synthetic-key'} }
endpoints.xai_api_base_url = 'https://api.solov.cc/v1'
[cli]
auto_update = false # keep"#;
        let text = grok(Some(input), None).unwrap().unwrap();
        assert!(text.contains("auto_update = false # keep"));
        let doc = grok_document(&text).unwrap();
        assert_eq!(doc.as_table().len(), 1);
        assert!(doc.contains_key("cli"));
    }

    #[test]
    fn only_verified_current_relay_profiles_can_authorize_a_switch() {
        for bad in [
            "https://xm.solov.cc.invalid",
            "https://xm.solov.cc@other.invalid",
            "https://xm.solov.cc/?x",
            "http://xm.solov.cc",
            "https://xm.solov.cc:444",
        ] {
            let claude_text = CLAUDE.replace("https://xm.solov.cc", bad);
            let grok_text = GROK.replace("https://xm.solov.cc", bad);
            assert!(claude(Some(&claude_text), Some(None)).is_err());
            assert!(grok(Some(&grok_text), Some(None)).is_err());
        }
        for input in [None, Some("{}"), Some("[]"), Some(r#"{"env":{},"env":{}}"#)] {
            assert!(claude(input, None).is_err());
        }
        for input in [None, Some(""), Some("[models]"), Some("model = [1]")] {
            assert!(grok(input, Some(None)).is_err());
        }
        assert!(claude(Some(&CLAUDE.replace(SECRET, "")), None).is_err());
        assert!(grok(Some(&GROK.replace(SECRET, "")), None).is_err());
        assert!(grok(Some(&GROK.replace("/v1", "/V1")), None).is_err());
        assert!(
            grok(
                Some(&GROK.replace("default =", "default = false\nother =")),
                None
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_corrupt_or_stale_snapshots_and_disguised_copies_of_relay_keys() {
        for snapshot in [
            CLAUDE,
            "{",
            r#"{"env":null}"#,
            r#"{"env":{"ANTHROPIC_API_KEY":"synthetic-\u0072elay-token"}}"#,
            r#"{"env":{"ANTHROPIC_BASE_URL":"https://api-direct.solov.cc"}}"#,
        ] {
            let error = claude(Some(CLAUDE), Some(Some(snapshot))).unwrap_err();
            assert!(!error.contains(SECRET));
        }
        for snapshot in [
            GROK,
            "[model",
            "models = false",
            r#"model.mine.api_key = "synthetic-\u0072elay-token""#,
            "endpoints.xai_api_base_url='https://38.147.105.28:8443/v1'",
            "model.old.base_url='https://xm.solov.cc/v1?legacy=1'",
        ] {
            let error = grok(Some(GROK), Some(Some(snapshot))).unwrap_err();
            assert!(!error.contains(SECRET));
        }
        let claude_copy =
            CLAUDE.replace("\"env\":", "\"extra\":\"synthetic-relay-token\",\"env\":");
        let grok_copy = format!("{GROK}\n[model.mine]\napi_key = '{SECRET}'\n");
        assert_eq!(claude(Some(&claude_copy), None), Err(UNSAFE));
        assert_eq!(grok(Some(&grok_copy), None), Err(UNSAFE));
    }

    #[test]
    fn every_current_writer_can_reconnect_after_withdrawal() {
        for realm in [Realm::Legacy, Realm::Xingmang] {
            for line in [Line::Primary, Line::Direct] {
                let relay = Relay {
                    base_url: endpoint(Tool::Claude, realm, line).unwrap(),
                    key: SECRET,
                    model: Some("claude-sonnet-5"),
                };
                let current = crate::claude::render(None, &relay).unwrap();
                let old = claude(Some(&current), None).unwrap().unwrap();
                assert!(!old.contains(SECRET));
                let next = crate::claude::render(Some(&old), &relay).unwrap();
                assert!(crate::claude::verify(&next, &relay));
                let relay = Relay {
                    base_url: endpoint(Tool::Grok, realm, line).unwrap(),
                    key: SECRET,
                    model: None,
                };
                let current = crate::grok::render(None, &relay).unwrap();
                let old = grok(Some(&current), None).unwrap().unwrap();
                assert!(!old.contains(SECRET));
                let next = crate::grok::render(Some(&old), &relay).unwrap();
                assert!(crate::grok::verify(&next, &relay));
            }
        }
    }
}
