//! 一次只处理一个版本的 models.json。由调用方确认要写的版本、账号和模型，
//! 分别传入各自的文件，再成组提交。这里的同名更新只用于用户确认后的保存。

use std::collections::HashSet;

use serde_json::{Value, json};

use super::{Relay, claude::parse_json};

const DEFAULT_MODEL: &str = "gpt-5.2";
const INVALID_MODELS: &str = "WorkBuddy 的模型列表无效或含重复的模型 ID";
const INVALID_ACCESS: &str = "WorkBuddy 的 availableModels 必须是非空字符串组成的数组";

struct Target<'a> {
    model: &'a str,
    key: &'a str,
    endpoint: String,
}

fn target<'a>(relay: &Relay<'a>) -> Result<Target<'a>, &'static str> {
    // Never derive the destination from an existing model or a user-provided URL.
    let base = relay.base_url.trim_end_matches('/');
    if !matches!(
        base,
        "https://xm.solov.cc/v1"
            | "https://xm-direct.solov.cc/v1"
            | "https://api.solov.cc/v1"
            | "https://api-direct.solov.cc/v1"
    ) {
        return Err("WorkBuddy 需要当前账号对应的星芒 API 线路");
    }
    let raw = relay.model.unwrap_or(DEFAULT_MODEL);
    let model = raw.trim();
    if model.is_empty()
        || raw.chars().any(char::is_control)
        || model.chars().any(char::is_whitespace)
        || model.encode_utf16().count() > 256
    {
        return Err("WorkBuddy 的模型 ID 无效");
    }
    let key = relay.key.trim();
    if key.is_empty()
        || relay.key.chars().any(char::is_control)
        || key.starts_with("{env:")
        || key.starts_with("{file:")
    {
        return Err("WorkBuddy 需要有效的单行 API 密钥");
    }
    Ok(Target {
        model,
        key,
        endpoint: format!("{base}/chat/completions"),
    })
}

// 桌面版新建的是数组。旧对象中的空白名单和缺省白名单都表示允许所有模型。
fn visible(root: &Value, id: &str) -> Result<bool, &'static str> {
    let Some(allowed) = root.get("availableModels") else {
        return Ok(true);
    };
    let allowed = allowed.as_array().ok_or(INVALID_ACCESS)?;
    if allowed
        .iter()
        .any(|item| item.as_str().is_none_or(|s| s.trim().is_empty()))
    {
        return Err(INVALID_ACCESS);
    }
    Ok(allowed.is_empty() || allowed.iter().any(|entry| entry.as_str() == Some(id)))
}

fn models(root: &mut Value) -> Result<&mut Vec<Value>, &'static str> {
    match root {
        Value::Array(list) => Ok(list),
        Value::Object(object) => object
            .entry("models")
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or(INVALID_MODELS),
        _ => Err("WorkBuddy 配置根节点必须是数组或对象"),
    }
}

fn selected(list: &[Value], model: &str) -> Result<Option<usize>, &'static str> {
    // Validate the whole list even after a match. Later duplicate IDs are ambiguous.
    let mut seen = HashSet::new();
    let mut found = None;
    for (index, record) in list.iter().enumerate() {
        let id = record
            .get("id")
            .and_then(Value::as_str)
            .ok_or(INVALID_MODELS)?;
        if id.trim().is_empty() || !seen.insert(id) {
            return Err(INVALID_MODELS);
        }
        if id == model {
            found = Some(index);
        }
    }
    Ok(found)
}

pub(super) fn render(config: Option<&str>, relay: &Relay<'_>) -> Result<String, &'static str> {
    let target = target(relay)?;
    let mut root = match config {
        Some(text) => parse_json(text).map_err(|_| "WorkBuddy 配置无法解析或包含重复字段")?,
        None => Value::Array(Vec::new()),
    };
    if !visible(&root, target.model)? {
        root.get_mut("availableModels")
            .and_then(Value::as_array_mut)
            .ok_or(INVALID_ACCESS)?
            .push(Value::from(target.model));
    }
    let list = models(&mut root)?;
    let index = match selected(list, target.model)? {
        Some(index) => index,
        None => {
            list.push(json!({ "id": target.model }));
            list.len() - 1
        }
    };
    let entry = &mut list[index];
    for (field, default) in [
        ("name", Value::from(target.model)),
        ("vendor", Value::from("Custom")),
        ("supportsToolCall", Value::Bool(true)),
        ("supportsImages", Value::Bool(false)),
        ("supportsReasoning", Value::Bool(false)),
        ("useCustomProtocol", Value::Bool(false)),
    ] {
        if entry[field].is_null() {
            entry[field] = default;
        }
    }
    entry["url"] = Value::String(target.endpoint);
    entry["apiKey"] = Value::from(target.key);

    let mut output = serde_json::to_string_pretty(&root).map_err(|_| "无法生成 WorkBuddy 配置")?;
    output.push('\n');
    if config.is_some_and(|text| text.contains("\r\n")) {
        output = output.replace('\n', "\r\n");
    }
    Ok(output)
}

pub(super) fn verify(config: &str, relay: &Relay<'_>) -> bool {
    let (Ok(target), Ok(mut root)) = (target(relay), parse_json(config)) else {
        return false;
    };
    if visible(&root, target.model) != Ok(true) {
        return false;
    }
    let Ok(list) = models(&mut root) else {
        return false;
    };
    let Ok(Some(index)) = selected(list, target.model) else {
        return false;
    };
    let entry = &list[index];
    entry["apiKey"].as_str() == Some(target.key)
        && entry["url"]
            .as_str()
            .is_some_and(|url| url.trim_end_matches('/') == target.endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relay(model: Option<&str>) -> Relay<'_> {
        Relay {
            base_url: "https://xm.solov.cc/v1",
            key: "fixture-only",
            model,
        }
    }

    #[test]
    fn defaults_to_desktop_array_and_chat_completions_on_each_route() {
        for base in [
            "https://xm.solov.cc/v1",
            "https://xm-direct.solov.cc/v1",
            "https://api.solov.cc/v1",
            "https://api-direct.solov.cc/v1",
        ] {
            let relay = Relay {
                base_url: base,
                ..relay(None)
            };
            let text = render(None, &relay).unwrap();
            let root = parse_json(&text).unwrap();
            assert_eq!(root.as_array().unwrap().len(), 1);
            let entry = &root[0];
            assert_eq!(entry["id"], "gpt-5.2");
            assert_eq!(entry["name"], "gpt-5.2");
            assert_eq!(entry["vendor"], "Custom");
            assert_eq!(entry["url"], format!("{base}/chat/completions"));
            assert_eq!(entry["supportsToolCall"], true);
            assert_eq!(entry["supportsImages"], false);
            assert_eq!(entry["supportsReasoning"], false);
            assert_eq!(entry["useCustomProtocol"], false);
            assert!(verify(&text, &relay));
        }
    }

    #[test]
    fn updates_only_the_selected_record_and_extends_a_restricted_list_once() {
        let relay = relay(Some("pick"));
        let input = r#"{
            "custom":{"keep":1},"availableModels":["other"],
            "models":[{"id":"other","unknown":[1,2]},{
                "id":"pick","name":"原名","vendor":"Existing","apiKey":"old",
                "supportsToolCall":false,"supportsImages":true,"supportsReasoning":true,
                "useCustomProtocol":true,"reasoning":{"budget":9000}
            }]
        }"#;
        let text = render(Some(input), &relay).unwrap();
        assert!(verify(&text, &relay));
        assert!(render(Some(&text), &relay).unwrap() == text);
        let root = parse_json(&text).unwrap();
        assert_eq!(root["custom"], json!({"keep":1}));
        assert_eq!(root["availableModels"], json!(["other", "pick"]));
        let list = root["models"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0], json!({"id":"other","unknown":[1,2]}));
        let entry = &list[1];
        assert_eq!(entry["name"], "原名");
        assert_eq!(entry["vendor"], "Existing");
        assert_eq!(entry["supportsToolCall"], false);
        assert_eq!(entry["supportsImages"], true);
        assert_eq!(entry["supportsReasoning"], true);
        assert_eq!(entry["useCustomProtocol"], true);
        assert_eq!(entry["reasoning"], json!({"budget":9000}));
    }

    #[test]
    fn leaves_unrestricted_lists_unrestricted_and_keeps_editions_independent() {
        let relay = relay(Some("pick"));
        let domestic = render(Some("[{\"id\":\"local\"}]\r\n"), &relay).unwrap();
        let overseas = render(Some(r#"{"availableModels":[]}"#), &relay).unwrap();
        assert!(domestic.ends_with("\r\n"));
        assert_eq!(parse_json(&domestic).unwrap()[1]["id"], "pick");
        let foreign = parse_json(&overseas).unwrap();
        assert_eq!(foreign["models"].as_array().unwrap().len(), 1);
        assert_eq!(foreign["models"][0]["id"], "pick");
        assert_eq!(foreign["availableModels"], json!([]));
        let omitted = render(Some("{}"), &relay).unwrap();
        assert!(
            parse_json(&omitted)
                .unwrap()
                .get("availableModels")
                .is_none()
        );
        assert!(verify(&domestic, &relay) && verify(&overseas, &relay));
    }

    #[test]
    fn verification_requires_the_selected_visible_record_key_and_route() {
        let expected = relay(Some("pick"));
        let saved = render(Some(r#"{"models":[]}"#), &expected).unwrap();
        let mut root = parse_json(&saved).unwrap();
        let other = relay(Some("another"));
        assert!(!verify(&saved, &other));
        assert!(!verify(
            &saved,
            &Relay {
                key: "changed",
                ..relay(Some("pick"))
            }
        ));
        root["availableModels"] = json!(["another"]);
        assert!(!verify(&root.to_string(), &expected));
        root["availableModels"] = json!(["pick"]);
        for url in [
            "https://api.solov.cc/v1/chat/completions",
            "https://xm.solov.cc/v1/responses",
            "https://xm.solov.cc.example/v1/chat/completions",
        ] {
            root["models"][0]["url"] = Value::from(url);
            assert!(!verify(&root.to_string(), &expected));
        }
    }

    #[test]
    fn rejects_invalid_or_ambiguous_input_instead_of_replacing_it() {
        let relay = relay(None);
        for text in [
            "",
            "null",
            "42",
            "[null]",
            "[{}]",
            "[/* comment */]",
            "[{},]",
            r#"{"models":{}}"#,
            r#"{"models":null}"#,
            r#"{"models":[],"models":[]}"#,
            r#"[{"id":"a","id":"b"}]"#,
            r#"[{"id":" "}]"#,
            r#"{"models":[{"id":"a"},{"id":"a"}]}"#,
            r#"{"availableModels":"all"}"#,
            r#"{"availableModels":["ok"," "]}"#,
            r#"{"availableModels":[null]}"#,
        ] {
            assert!(render(Some(text), &relay).is_err());
            assert!(!verify(text, &relay));
        }
    }

    #[test]
    fn rejects_invalid_relays_and_does_not_disclose_key_in_errors() {
        for base_url in [
            "https://xm.solov.cc.example/v1",
            "http://xm.solov.cc/v1",
            "https://xm.solov.cc/v1/responses",
            "https://xm.solov.cc/v1?x=1",
        ] {
            let bad = Relay {
                base_url,
                ..relay(None)
            };
            assert!(render(None, &bad).is_err());
        }
        for key in ["", "  ", "fixture\nkey", "{env:OTHER}", "{file:OTHER}"] {
            let bad = Relay { key, ..relay(None) };
            assert!(render(None, &bad).is_err());
        }
        for model in ["", "  ", "a b", "a\n", &"a".repeat(257)] {
            assert!(render(None, &relay(Some(model))).is_err());
        }
        let relay = relay(None);
        let err = render(Some("invalid"), &relay).err().unwrap();
        assert!(!err.contains(relay.key));
    }
}
