use super::Relay;
use toml_edit::{Array, DocumentMut, Item, Table, TableLike, Value};

const DEFAULT_MODEL: &str = "grok-4.6";
const DEFAULT_ALIAS: &str = "grok";
const INVALID: &str = "Grok 配置格式有误，无法安全合并";
const MISSING_MODEL: &str = "Grok 配置中找不到默认模型表";
const BLOCKED: &str = "Grok 允许的模型列表未包含默认模型";

fn section<'a>(
    parent: &'a mut dyn TableLike,
    key: &str,
) -> Result<&'a mut dyn TableLike, &'static str> {
    if !parent.contains_key(key) {
        let mut table = Table::new();
        table.set_implicit(true);
        parent.insert(key, Item::Table(table));
    }
    parent
        .get_mut(key)
        .and_then(Item::as_table_like_mut)
        .ok_or(INVALID)
}

enum Policy {
    Fill,
    Replace,
}

// 就地替换值，保留键的拼写、前后注释和空白。结构冲突时不覆盖原表。
fn put(
    table: &mut dyn TableLike,
    key: &str,
    next: impl Into<Value>,
    policy: Policy,
) -> Result<(), &'static str> {
    let mut next = next.into();
    if let Some(item) = table.get_mut(key) {
        let old = item.as_value_mut().ok_or(INVALID)?;
        if std::mem::discriminant(old) != std::mem::discriminant(&next) {
            return Err(INVALID);
        }
        if matches!(policy, Policy::Replace) {
            *next.decor_mut() = old.decor().clone();
            *old = next;
        }
    } else {
        table.insert(key, Item::Value(next));
    }
    Ok(())
}

fn allows(list: &Array, alias: &str) -> bool {
    list.iter().all(Value::is_str) && list.iter().any(|entry| entry.as_str() == Some(alias))
}

pub(super) fn render(config: Option<&str>, relay: &Relay<'_>) -> Result<String, &'static str> {
    use Policy::{Fill, Replace};

    let mut doc = config
        .unwrap_or_default()
        .parse::<DocumentMut>()
        .map_err(|_| INVALID)?;
    let root = doc.as_table_mut();
    put(section(root, "cli")?, "auto_update", false, Replace)?;

    let models = section(root, "models")?;
    let current = match models.get("default") {
        None => "",
        Some(item) => item.as_str().ok_or(INVALID)?,
    };
    let create = current.is_empty();
    let alias = if create { DEFAULT_ALIAS } else { current }.to_owned();
    if alias.trim().is_empty() {
        return Err(INVALID);
    }
    if create {
        put(models, "default", DEFAULT_ALIAS, Replace)?;
        if models.get("web_search").and_then(Item::as_str) == Some("") {
            put(models, "web_search", DEFAULT_ALIAS, Replace)?;
        } else {
            put(models, "web_search", DEFAULT_ALIAS, Fill)?;
        }
    }
    match models.get("allowed_models") {
        Some(item) if !item.as_array().is_some_and(|list| allows(list, &alias)) => {
            return Err(BLOCKED);
        }
        Some(_) => {}
        None => {
            let allowed = Array::from_iter([alias.as_str()]);
            models.insert("allowed_models", Item::Value(allowed.into()));
        }
    }
    for role in ["session_summary", "image_description"] {
        put(models, role, alias.as_str(), Fill)?;
    }

    // 别名可以含点号，按完整键访问。已有默认项指向不存在的表时，不能改写其他模型。
    let tables = section(root, "model")?;
    if !create && !tables.contains_key(&alias) {
        return Err(MISSING_MODEL);
    }
    let active = section(tables, &alias)?;
    let model = relay.model.unwrap_or(DEFAULT_MODEL);
    put(active, "model", model, Replace)?;
    put(active, "base_url", relay.base_url, Replace)?;
    if config.is_none() {
        put(active, "name", model, Fill)?;
    }
    put(active, "api_key", relay.key, Replace)?;
    if create {
        put(active, "api_backend", "responses", Fill)?;
        put(active, "context_window", 1_000_000_i64, Fill)?;
        put(active, "supports_backend_search", true, Fill)?;
    }

    // 出图和视频与对话共用同一个密钥，但走独立地址。
    put(
        section(root, "endpoints")?,
        "xai_api_base_url",
        relay.base_url,
        Replace,
    )?;
    put(section(root, "features")?, "video_gen", false, Fill)?;
    Ok(doc.to_string())
}

pub(super) fn verify(config: &str, relay: &Relay<'_>) -> bool {
    let Ok(doc) = config.parse::<DocumentMut>() else {
        return false;
    };
    let Some(models) = doc.get("models") else {
        return false;
    };
    let Some(alias) = models.get("default").and_then(Item::as_str) else {
        return false;
    };
    let Some(active) = doc.get("model").and_then(|table| table.get(alias)) else {
        return false;
    };
    !alias.trim().is_empty()
        && models
            .get("allowed_models")
            .and_then(Item::as_array)
            .is_some_and(|list| allows(list, alias))
        && ["session_summary", "image_description"]
            .iter()
            .all(|role| models.get(*role).is_some_and(Item::is_str))
        && active.get("model").and_then(Item::as_str) == Some(relay.model.unwrap_or(DEFAULT_MODEL))
        && active.get("api_key").and_then(Item::as_str) == Some(relay.key)
        && active.get("base_url").and_then(Item::as_str) == Some(relay.base_url)
        && doc
            .get("endpoints")
            .and_then(|item| item.get("xai_api_base_url"))
            .and_then(Item::as_str)
            == Some(relay.base_url)
        && doc
            .get("cli")
            .and_then(|item| item.get("auto_update"))
            .and_then(Item::as_bool)
            == Some(false)
        && doc
            .get("features")
            .and_then(|item| item.get("video_gen"))
            .is_some_and(Item::is_bool)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Relay<'static> {
        Relay {
            base_url: "https://relay.example.invalid/v1",
            key: "synthetic-test-key",
            model: None,
        }
    }

    #[test]
    fn fresh_config_routes_chat_titles_and_images_together() {
        let relay = fixture();
        let rendered = render(None, &relay).unwrap();
        assert!(verify(&rendered, &relay));
        let doc = rendered.parse::<DocumentMut>().unwrap();
        let models = &doc["models"];
        for role in [
            "default",
            "web_search",
            "session_summary",
            "image_description",
        ] {
            assert_eq!(models[role].as_str(), Some("grok"));
        }
        assert_eq!(models["allowed_models"].as_array().unwrap().len(), 1);
        assert_eq!(models["allowed_models"][0].as_str(), Some("grok"));
        let active = &doc["model"]["grok"];
        assert_eq!(active["model"].as_str(), Some("grok-4.6"));
        assert_eq!(active["name"].as_str(), Some("grok-4.6"));
        assert_eq!(active["api_backend"].as_str(), Some("responses"));
        assert_eq!(active["context_window"].as_integer(), Some(1_000_000));
        assert_eq!(active["supports_backend_search"].as_bool(), Some(true));
        assert_eq!(doc["features"]["video_gen"].as_bool(), Some(false));
        assert!(doc.get("permissions").is_none());
        assert!(doc.get("hooks").is_none());
        assert_eq!(render(Some(&rendered), &relay).unwrap(), rendered);
    }

    #[test]
    fn updates_only_the_selected_alias_and_keeps_user_choices() {
        let relay = Relay {
            model: Some("synthetic-model"),
            ..fixture()
        };
        let original = r#"# user settings
permissions = { mode = "ask" }
cli = { auto_update = true, show_tips = true }
features.video_gen = true
[models]
default = "my.route"
allowed_models = ["other", "my.route"] # keep both
image_description = "vision"
[model."my.route"]
name = "my label"
api_key = "synthetic-old-key" # active
base_url = "https://old.example.invalid/v1"
model = "synthetic-old-model"
custom_option = true
[model.other]
model = "synthetic-other"
base_url = "https://other.example.invalid/v1"
[endpoints]
xai_api_base_url = "https://old.example.invalid/v1"
feedback_base_url = "https://feedback.example.invalid"
"#;
        let rendered = render(Some(original), &relay).unwrap();
        assert!(verify(&rendered, &relay));
        assert!(!rendered.contains("synthetic-old-key"));
        assert!(rendered.contains("# user settings"));
        assert!(rendered.contains("# active"));
        assert!(rendered.contains("# keep both"));
        let doc = rendered.parse::<DocumentMut>().unwrap();
        assert_eq!(doc["permissions"]["mode"].as_str(), Some("ask"));
        assert_eq!(doc["cli"]["show_tips"].as_bool(), Some(true));
        assert_eq!(doc["features"]["video_gen"].as_bool(), Some(true));
        assert_eq!(doc["models"]["allowed_models"][0].as_str(), Some("other"));
        assert_eq!(doc["models"]["session_summary"].as_str(), Some("my.route"));
        assert_eq!(doc["models"]["image_description"].as_str(), Some("vision"));
        assert!(doc["models"].get("web_search").is_none());
        let active = &doc["model"]["my.route"];
        assert_eq!(active["name"].as_str(), Some("my label"));
        assert_eq!(active["custom_option"].as_bool(), Some(true));
        assert_eq!(active["model"].as_str(), relay.model);
        assert_eq!(
            doc["model"]["other"]["model"].as_str(),
            Some("synthetic-other")
        );
        assert_eq!(
            doc["endpoints"]["feedback_base_url"].as_str(),
            Some("https://feedback.example.invalid")
        );
        assert_eq!(render(Some(&rendered), &relay).unwrap(), rendered);
    }

    #[test]
    fn restores_missing_managed_model_without_replacing_other_tables() {
        let original = r#"
models = { allowed_models = ["other", "grok"], web_search = "other" }
model = { other = { model = "synthetic-other" } }
[features]
custom = true
"#;
        let relay = fixture();
        let rendered = render(Some(original), &relay).unwrap();
        assert!(verify(&rendered, &relay));
        let doc = rendered.parse::<DocumentMut>().unwrap();
        assert_eq!(doc["models"]["web_search"].as_str(), Some("other"));
        assert_eq!(
            doc["model"]["other"]["model"].as_str(),
            Some("synthetic-other")
        );
        assert_eq!(
            doc["model"]["grok"]["api_backend"].as_str(),
            Some("responses")
        );
        assert_eq!(doc["features"]["custom"].as_bool(), Some(true));
        assert_eq!(doc["features"]["video_gen"].as_bool(), Some(false));
    }

    #[test]
    fn rejects_malformed_or_conflicting_settings_without_echoing_content() {
        let relay = fixture();
        for original in [
            "[synthetic-private-input",
            "models = 3",
            "models.default = false",
            "models.default = 'absent'\n[model.other]\nmodel = 'synthetic-other'",
            "models.allowed_models = 'grok'",
            "models.allowed_models = []",
            "models.allowed_models = ['other']",
            "models.allowed_models = ['grok', 3]",
            "model.grok.api_key = { nested = 'synthetic-private-input' }",
            "endpoints = ['synthetic-private-input']",
            "features.video_gen = 3",
            "cli.auto_update = 'yes'",
        ] {
            let error = render(Some(original), &relay).unwrap_err();
            assert!(matches!(error, INVALID | MISSING_MODEL | BLOCKED));
            assert!(!verify(original, &relay));
        }
    }

    #[test]
    fn verification_detects_wrong_key_model_or_either_route() {
        let relay = fixture();
        let rendered = render(None, &relay).unwrap();
        for key in ["model", "api_key", "base_url"] {
            let mut doc = rendered.parse::<DocumentMut>().unwrap();
            doc["model"]["grok"][key] = toml_edit::value("synthetic-mismatch");
            assert!(!verify(&doc.to_string(), &relay));
        }
        let mut doc = rendered.parse::<DocumentMut>().unwrap();
        doc["endpoints"]["xai_api_base_url"] = toml_edit::value("https://other.example.invalid");
        assert!(!verify(&doc.to_string(), &relay));
        let blocked = rendered.replace("allowed_models = [\"grok\"]", "allowed_models = []");
        assert!(!verify(&blocked, &relay));
    }
}
