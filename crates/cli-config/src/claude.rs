//! Claude Code 的 settings.json 合并。只处理传入的文本，备份及文件事务由调用方负责。

use std::fmt;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

use super::Relay;

const INVALID_JSON: &str = "配置文件的 JSON 格式无效或存在重复字段。";
const INVALID_SETTINGS: &str = "Claude Code 的 settings.json 结构有误，无法合并。";
const AUTH_CONFLICT: &str = "Claude Code 已设置其他认证方式，无法合并。";
const CLOUD_CONFLICT: &str = "Claude Code 已启用云服务商后端，无法合并。";
const MODEL_CONFLICT: &str = "Claude Code 的环境变量会覆盖所选模型，无法合并。";

const TOKEN: &str = "ANTHROPIC_AUTH_TOKEN";
const BASE_URL: &str = "ANTHROPIC_BASE_URL";
const DENIED_TOOLS: [&str; 2] = ["Artifact", "DesignSync"];
const CLOUD_SWITCHES: [&str; 5] = [
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_ANTHROPIC_AWS",
    "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
];

// 直接反序列化成 Value 会只保留同名字段中的最后一个，写回时可能丢失用户配置。
// 遍历所有层级，包括数组内的对象。解码后的键参与比较，错误不携带键名或原文。
struct UniqueJson(Value);

impl<'de> Deserialize<'de> for UniqueJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(JsonVisitor).map(Self)
    }
}

struct JsonVisitor;

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JSON with unique object keys")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| E::custom("invalid number"))
    }

    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        while let Some(UniqueJson(value)) = seq.next_element()? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut fields = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if fields.contains_key(&key) {
                return Err(de::Error::custom("duplicate key"));
            }
            let UniqueJson(value) = map.next_value()?;
            fields.insert(key, value);
        }
        Ok(Value::Object(fields))
    }
}

/// 各工具自行决定是否允许 BOM 及根节点类型。
pub(super) fn parse_json(text: &str) -> Result<Value, &'static str> {
    serde_json::from_str::<UniqueJson>(text)
        .map(|parsed| parsed.0)
        .map_err(|_| INVALID_JSON)
}

fn switch_enabled(value: &Value) -> bool {
    match value {
        Value::Bool(on) => *on,
        Value::String(text) => !matches!(
            text.trim().to_ascii_lowercase().as_str(),
            "" | "0" | "false" | "no" | "off"
        ),
        Value::Number(number) => number.as_f64() != Some(0.0),
        _ => true,
    }
}

fn check_env(env: &Map<String, Value>, relay: &Relay<'_>) -> Result<(), &'static str> {
    for (key, value) in env {
        // Windows 上不同大小写的环境变量可能指向同一项，不能留下第二套地址或令牌。
        let upper = key.to_ascii_uppercase();
        match upper.as_str() {
            TOKEN | BASE_URL if key != &upper || !value.is_string() => {
                return Err(INVALID_SETTINGS);
            }
            "ANTHROPIC_API_KEY" | "CLAUDE_CODE_OAUTH_TOKEN" if value.as_str() != Some("") => {
                return Err(AUTH_CONFLICT);
            }
            "ANTHROPIC_CUSTOM_HEADERS" => {
                let headers = value.as_str().ok_or(INVALID_SETTINGS)?;
                if headers.lines().any(|line| {
                    line.split_once(':').is_some_and(|(name, _)| {
                        name.trim().eq_ignore_ascii_case("authorization")
                            || name.trim().eq_ignore_ascii_case("x-api-key")
                    })
                }) {
                    return Err(AUTH_CONFLICT);
                }
            }
            "ANTHROPIC_MODEL" => {
                let model = value.as_str().ok_or(INVALID_SETTINGS)?;
                if !model.is_empty() && relay.model.is_some_and(|chosen| chosen != model) {
                    return Err(MODEL_CONFLICT);
                }
            }
            name if CLOUD_SWITCHES.contains(&name) && switch_enabled(value) => {
                return Err(CLOUD_CONFLICT);
            }
            _ => {}
        }
    }
    Ok(())
}

fn settings(text: &str, relay: &Relay<'_>) -> Result<Map<String, Value>, &'static str> {
    let Value::Object(root) = parse_json(text.strip_prefix('\u{feff}').unwrap_or(text))? else {
        return Err(INVALID_SETTINGS);
    };
    if root
        .get("apiKeyHelper")
        .is_some_and(|v| v.as_str() != Some(""))
    {
        return Err(AUTH_CONFLICT);
    }
    if root.get("model").is_some_and(|v| !v.is_string()) {
        return Err(INVALID_SETTINGS);
    }
    if let Some(env) = root.get("env") {
        check_env(env.as_object().ok_or(INVALID_SETTINGS)?, relay)?;
    }
    if let Some(permissions) = root.get("permissions") {
        let permissions = permissions.as_object().ok_or(INVALID_SETTINGS)?;
        if let Some(deny) = permissions.get("deny") {
            let rules = deny.as_array().ok_or(INVALID_SETTINGS)?;
            if !rules.iter().all(Value::is_string) {
                return Err(INVALID_SETTINGS);
            }
        }
    }
    Ok(root)
}

fn group<'a>(
    root: &'a mut Map<String, Value>,
    key: &str,
) -> Result<&'a mut Map<String, Value>, &'static str> {
    root.entry(key)
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or(INVALID_SETTINGS)
}

pub(super) fn render(config: Option<&str>, relay: &Relay<'_>) -> Result<String, &'static str> {
    let mut root = settings(config.unwrap_or("{}"), relay)?;
    let env = group(&mut root, "env")?;
    env.insert(TOKEN.into(), relay.key.into());
    env.insert(BASE_URL.into(), relay.base_url.into());
    env.entry("DISABLE_AUTOUPDATER")
        .or_insert_with(|| Value::String("1".into()));
    if let Some(model) = relay.model {
        env.insert("ANTHROPIC_DEFAULT_MODEL".into(), model.into());
        root.insert("model".into(), model.into());
    }

    // 这两个工具只适用于 Claude 官方账号。保留用户原有规则、顺序和确认方式。
    let denied = group(&mut root, "permissions")?
        .entry("deny")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or(INVALID_SETTINGS)?;
    for tool in DENIED_TOOLS {
        if !denied.iter().any(|rule| rule == tool) {
            denied.push(tool.into());
        }
    }

    let mut output = serde_json::to_string_pretty(&root).map_err(|_| INVALID_SETTINGS)?;
    output.push('\n');
    Ok(output)
}

pub(super) fn verify(config: &str, relay: &Relay<'_>) -> bool {
    let Ok(root) = settings(config, relay) else {
        return false;
    };
    let Some(env) = root.get("env").and_then(Value::as_object) else {
        return false;
    };
    let Some(denied) = root
        .get("permissions")
        .and_then(|v| v.get("deny"))
        .and_then(Value::as_array)
    else {
        return false;
    };
    env.get(TOKEN).and_then(Value::as_str) == Some(relay.key)
        && env.get(BASE_URL).and_then(Value::as_str) == Some(relay.base_url)
        && relay.model.is_none_or(|model| {
            root.get("model").and_then(Value::as_str) == Some(model)
                && env.get("ANTHROPIC_DEFAULT_MODEL").and_then(Value::as_str) == Some(model)
        })
        && DENIED_TOOLS
            .iter()
            .all(|tool| denied.iter().any(|rule| rule == *tool))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn relay() -> Relay<'static> {
        Relay {
            base_url: "https://relay.invalid",
            key: "synthetic-test-key",
            model: Some("synthetic-selected-model"),
        }
    }

    #[test]
    fn fresh_config_only_contains_relay_settings_and_required_denials() {
        let relay = relay();
        let output = render(None, &relay).unwrap();
        assert!(output.ends_with('\n'));
        assert_eq!(
            parse_json(&output).unwrap(),
            json!({
                "env": {
                    "ANTHROPIC_AUTH_TOKEN": relay.key,
                    "ANTHROPIC_BASE_URL": relay.base_url,
                    "ANTHROPIC_DEFAULT_MODEL": relay.model,
                    "DISABLE_AUTOUPDATER": "1",
                },
                "model": relay.model,
                "permissions": { "deny": ["Artifact", "DesignSync"] },
            })
        );
        assert!(verify(&output, &relay));
        assert_eq!(render(Some(&output), &relay).unwrap(), output);
    }

    #[test]
    fn replaces_relay_fields_in_place_and_appends_only_missing_denials() {
        let mut expected = json!({
            "language": "japanese",
            "cleanupPeriodDays": 7,
            "model": "synthetic-old-model",
            "modelPicker": { "options": [{"model": "synthetic-custom-model"}] },
            "fallbackModel": ["synthetic-fallback"],
            "env": {
                "ANTHROPIC_AUTH_TOKEN": "synthetic-old-key",
                "ANTHROPIC_BASE_URL": "https://old.invalid",
                "ANTHROPIC_DEFAULT_HAIKU_MODEL": "synthetic-haiku",
                "CLAUDE_CODE_SUBAGENT_MODEL": "synthetic-subagent",
                "CLAUDE_CODE_USE_VERTEX": "off",
                "CLAUDE_CODE_USE_BEDROCK": false,
                "ANTHROPIC_CUSTOM_HEADERS": "X-Test: synthetic",
                "CUSTOM": "测试"
            },
            "permissions": {
                "deny": ["Read(synthetic)", "DesignSync"],
                "allow": ["Read"],
                "ask": ["Edit"],
                "defaultMode": "plan",
                "blockWritesOutsideWorkingDirectories": true
            },
            "statusLine": {"type": "command", "command": "synthetic-status"},
            "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "synthetic-hook"}]}]},
            "skipWebFetchPreflight": false,
            "skipDangerousModePermissionPrompt": false,
            "attribution": { "commit": "synthetic" },
            "extra": [null, true, -7, 0.5, {"a": "b"}]
        });
        let input = format!("\u{feff}{expected}");
        let relay = relay();
        let output = render(Some(&input), &relay).unwrap();
        expected["model"] = json!(relay.model);
        expected["env"][TOKEN] = json!(relay.key);
        expected["env"][BASE_URL] = json!(relay.base_url);
        expected["env"]["ANTHROPIC_DEFAULT_MODEL"] = json!(relay.model);
        expected["env"]["DISABLE_AUTOUPDATER"] = json!("1");
        expected["permissions"]["deny"] = json!(["Read(synthetic)", "DesignSync", "Artifact"]);
        assert_eq!(parse_json(&output).unwrap(), expected);
        assert!(verify(&output, &relay));
        assert_eq!(render(Some(&output), &relay).unwrap(), output);
    }

    #[test]
    fn no_model_choice_leaves_existing_model_and_environment_alone() {
        let relay = Relay {
            model: None,
            ..relay()
        };
        let fresh = render(None, &relay).unwrap();
        assert!(parse_json(&fresh).unwrap().get("model").is_none());
        let config = r#"{"model":"personal","env":{"ANTHROPIC_MODEL":"custom"}}"#;
        let output = render(Some(config), &relay).unwrap();
        let root = parse_json(&output).unwrap();
        assert_eq!(root["model"], "personal");
        assert_eq!(root["env"]["ANTHROPIC_MODEL"], "custom");
        assert!(verify(&output, &relay));
    }

    #[test]
    fn malformed_settings_are_never_replaced_with_empty_defaults() {
        let relay = relay();
        for invalid in [
            "",
            "null",
            "[]",
            r#"{"env":null}"#,
            r#"{"model":false}"#,
            r#"{"env":{"ANTHROPIC_BASE_URL":123}}"#,
            r#"{"permissions":[]}"#,
            r#"{"permissions":{"deny":"Read"}}"#,
            r#"{"permissions":{"deny":["Read",null]}}"#,
            r#"{"env":{"ANTHROPIC_AUTH_TOKEN":"synthetic-private",}}"#,
        ] {
            let error = render(Some(invalid), &relay).unwrap_err();
            assert!(matches!(error, INVALID_JSON | INVALID_SETTINGS));
            assert!(!verify(invalid, &relay));
        }
    }

    #[test]
    fn strict_json_rejects_decoded_duplicate_keys_at_any_depth_and_trailing_data() {
        for invalid in [
            r#"{"env":{},"env":{}}"#,
            r#"{"env":{"key":true,"k\u0065y":false}}"#,
            r#"[{"nested":{"synthetic-private":1,"synthetic-private":2}}]"#,
            r#"{"key":"synthetic-private"} {}"#,
            "\u{feff}{}",
        ] {
            assert_eq!(parse_json(invalid), Err(INVALID_JSON));
        }
        let separate = r#"[{"key":1},{"key":2}]"#;
        assert_eq!(parse_json(separate).unwrap(), json!([{"key":1},{"key":2}]));
    }

    #[test]
    fn rejects_conflicting_credentials_model_and_cloud_backends_on_save_and_readback() {
        let relay = relay();
        let output = render(None, &relay).unwrap();
        let base = parse_json(&output).unwrap();
        for (key, value) in [
            ("CLAUDE_CODE_USE_BEDROCK", json!(true)),
            ("claude_code_use_vertex", json!("yes")),
            ("CLAUDE_CODE_USE_FOUNDRY", json!("1")),
            ("CLAUDE_CODE_USE_ANTHROPIC_AWS", json!("on")),
            ("CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD", json!("true")),
            ("anthropic_api_key", json!("synthetic-other")),
            ("anthropic_auth_token", json!("synthetic-other")),
            ("anthropic_base_url", json!("https://other.invalid")),
            ("CLAUDE_CODE_OAUTH_TOKEN", json!("synthetic-other")),
            ("ANTHROPIC_CUSTOM_HEADERS", json!("X-Api-Key: synthetic")),
            ("ANTHROPIC_MODEL", json!("synthetic-other")),
        ] {
            let mut root = base.clone();
            root["env"][key] = value;
            let input = root.to_string();
            assert!(render(Some(&input), &relay).is_err());
            assert!(!verify(&input, &relay));
        }
        let mut helper = base;
        helper["apiKeyHelper"] = json!("synthetic-helper");
        let input = helper.to_string();
        assert_eq!(render(Some(&input), &relay), Err(AUTH_CONFLICT));
        assert!(!verify(&input, &relay));
    }

    #[test]
    fn verification_checks_each_managed_field_independently() {
        let relay = relay();
        let output = render(None, &relay).unwrap();
        let original = parse_json(&output).unwrap();
        for pointer in [
            "/env/ANTHROPIC_AUTH_TOKEN",
            "/env/ANTHROPIC_BASE_URL",
            "/model",
            "/permissions/deny/0",
            "/permissions/deny/1",
        ] {
            let mut changed = original.clone();
            *changed.pointer_mut(pointer).unwrap() = json!("synthetic-mismatch");
            assert!(!verify(&changed.to_string(), &relay));
        }
    }
}
