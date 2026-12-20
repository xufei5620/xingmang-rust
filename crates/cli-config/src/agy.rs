//! Antigravity CLI / Desktop 共用的 .gemini/config/config.json。
//! 只处理已确认的 Gemini 分组与型号。调用方负责隔离旧的 AGY_LLM_GATEWAY_* 覆盖项。

pub(crate) mod google_return;

use std::collections::HashSet;

use serde_json::{Value, json};

use super::{Relay, claude::parse_json};

const LIMIT: usize = 2 * 1024 * 1024;
const INVALID: &str = "Antigravity 设置格式有误，未修改";
const CONFLICT: &str = "Antigravity 已有其他网关或模型设置，未覆盖";
const TOO_LARGE: &str = "Antigravity 设置超过大小限制";
const NO_MODEL: &str = "缺少已确认可用的 Antigravity 模型";
const NEON: &str = "gemini-4-neon";
const HYDROGEN: &str = "gemini-4-hydrogen";
const OFFICIAL: [&str; 3] = [NEON, "gemini-4-carbon", HYDROGEN];
const IMAGE: [&str; 3] = [
    "gemini-3.1-flash-image",
    "gemini-3-pro-image",
    "gemini-2.5-flash-image",
];

// Antigravity 自己拼 /v1beta/models/...，配置里只能是站点裸域。
fn realm(origin: &str) -> Option<&'static str> {
    match origin {
        "https://xm.solov.cc" | "https://xm-direct.solov.cc" => Some("solov"),
        "https://api.solov.cc" | "https://api-direct.solov.cc" => Some("solov-api"),
        _ => None,
    }
}

fn valid_model(id: &str) -> bool {
    id.len() <= 128
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:/@+-".contains(&b))
}

pub(super) fn menu<'a>(available: &[&'a str]) -> Vec<&'a str> {
    let mut seen = HashSet::new();
    let listed: Vec<_> = available
        .iter()
        .map(|id| id.trim())
        .filter(|id| valid_model(id) && seen.insert(*id))
        .collect();
    let mut ids: Vec<_> = OFFICIAL
        .into_iter()
        .filter(|id| seen.contains(id))
        .collect();
    if ids.is_empty() {
        return listed;
    }
    if seen.contains(NEON) && seen.contains(HYDROGEN) {
        ids.push("gemini-pro-orchestrator");
    }
    if let Some(image) = IMAGE.into_iter().find(|id| seen.contains(id)) {
        ids.push(image);
    }
    ids
}

fn blocks(origin: &str, key: &str, available: &[&str]) -> Result<Value, &'static str> {
    realm(origin).ok_or("Antigravity 网关地址无效")?;
    let key = key.trim_matches(' ');
    if !(8..=256).contains(&key.len())
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._~+/=-".contains(&b))
    {
        return Err("Antigravity 密钥格式无效");
    }
    let ids = menu(available);
    let default = ids.first().ok_or(NO_MODEL)?;
    let list: Vec<_> = ids.iter().map(|id| json!({ "modelId": id })).collect();
    Ok(json!({
        "gateway": { "enabled": true, "url": origin, "apiKey": key, "wireProtocol": "genai" },
        "models": { "defaultModelId": default, "list": list },
    }))
}

fn expected(relay: &Relay<'_>, available: &[&str]) -> Result<Value, &'static str> {
    let origin = relay.base_url.strip_suffix('/').unwrap_or(relay.base_url);
    blocks(origin, relay.key, available)
}

fn parse(text: &str) -> Result<Value, &'static str> {
    let root = parse_json(text).map_err(|_| INVALID)?;
    let object = root.as_object().ok_or(INVALID)?;
    if object.keys().any(|name| {
        ["gateway", "models"]
            .iter()
            .any(|key| name != *key && name.eq_ignore_ascii_case(key))
    }) {
        return Err(CONFLICT);
    }
    Ok(root)
}

fn matches(root: &Value, target: &Value) -> bool {
    root.get("gateway") == target.get("gateway") && root.get("models") == target.get("models")
}

// 旧文件必须是同站点、整套可识别的设置。绝不继承 customHeaders，
// 也不擅自删除用户自定义的字段、改写已禁用的网关或覆盖半份配置。
fn can_replace(root: &Value, target: &Value) -> bool {
    let Some(origin) = root["gateway"]["url"].as_str() else {
        return false;
    };
    let Some(key) = root["gateway"]["apiKey"].as_str() else {
        return false;
    };
    let Some(list) = root["models"]["list"].as_array() else {
        return false;
    };
    if realm(origin) != target["gateway"]["url"].as_str().and_then(realm) {
        return false;
    }
    let ids: Vec<_> = list
        .iter()
        .filter_map(|entry| entry["modelId"].as_str())
        .collect();
    blocks(origin, key, &ids).is_ok_and(|old| matches(root, &old))
}

fn pretty(value: &Value) -> Result<String, &'static str> {
    serde_json::to_string_pretty(value).map_err(|_| INVALID)
}

// 整份已通过 parse_json 的语法和重复键检查。只用流式解码器定位字节边界，
// 不重新序列化用户的插件和设置（大整数、小数写法、转义及顺序都应保留）。
fn prefix(text: &str) -> Result<(Value, &str), &'static str> {
    let mut stream = serde_json::Deserializer::from_str(text).into_iter::<Value>();
    let value = stream.next().ok_or(INVALID)?.map_err(|_| INVALID)?;
    Ok((value, &text[stream.byte_offset()..]))
}

fn replace(text: &str, target: &Value) -> Result<String, &'static str> {
    let mut tail = text.trim_start().strip_prefix('{').ok_or(INVALID)?;
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    let mut replaced = 0;
    loop {
        let (key, rest) = prefix(tail.trim_start())?;
        let value = rest
            .trim_start()
            .strip_prefix(':')
            .ok_or(INVALID)?
            .trim_start();
        let (_, after) = prefix(value)?;
        if let Some(block) = target.get(key.as_str().ok_or(INVALID)?) {
            output.push_str(&text[copied..text.len() - value.len()]);
            output.push_str(&pretty(block)?.replace('\n', "\n  "));
            copied = text.len() - after.len();
            replaced += 1;
            if replaced == 2 {
                output.push_str(&text[copied..]);
                return Ok(output);
            }
        }
        tail = after.trim_start().strip_prefix(',').ok_or(INVALID)?;
    }
}

fn append(text: &str, target: &Value) -> Result<String, &'static str> {
    let close = text.rfind('}').ok_or(INVALID)?;
    let head = text[..close].trim_end();
    let tail = &text[head.len()..];
    let formatted = pretty(target)?;
    let body = formatted
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .ok_or(INVALID)?;
    let comma = if head.ends_with('{') { "" } else { "," };
    let body = if tail.starts_with(['\r', '\n']) {
        body.trim_end()
    } else {
        body
    };
    Ok(format!("{head}{comma}{body}{tail}"))
}

/// available 是当前 Gemini 密钥已确认的清单，按 Antigravity 自己的优先级选默认值。
pub(super) fn render_with_models(
    config: Option<&str>,
    relay: &Relay<'_>,
    available: &[&str],
) -> Result<String, &'static str> {
    let original = config.unwrap_or_default();
    if original.len() > LIMIT {
        return Err(TOO_LARGE);
    }
    let target = expected(relay, available)?;
    let text = original.strip_prefix('\u{feff}').unwrap_or(original);
    let output = if text.trim().is_empty() {
        format!("{}\n", pretty(&target)?)
    } else {
        let root = parse(text)?;
        if matches(&root, &target) {
            return Ok(original.to_owned());
        }
        if root.get("gateway").is_none() && root.get("models").is_none() {
            append(text, &target)?
        } else if can_replace(&root, &target) {
            replace(text, &target)?
        } else {
            return Err(CONFLICT);
        }
    };
    if output.len() > LIMIT {
        return Err(TOO_LARGE);
    }
    Ok(output)
}

pub(super) fn verify_with_models(config: &str, relay: &Relay<'_>, available: &[&str]) -> bool {
    if config.len() > LIMIT {
        return false;
    }
    let Ok(target) = expected(relay, available) else {
        return false;
    };
    parse(config.strip_prefix('\u{feff}').unwrap_or(config))
        .is_ok_and(|root| matches(&root, &target))
}

pub(super) fn render(config: Option<&str>, relay: &Relay<'_>) -> Result<String, &'static str> {
    render_with_models(config, relay, relay.model.as_slice())
}

pub(super) fn verify(config: &str, relay: &Relay<'_>) -> bool {
    verify_with_models(config, relay, relay.model.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relay() -> Relay<'static> {
        Relay {
            base_url: "https://xm.solov.cc",
            key: "synthetic-key",
            model: Some(NEON),
        }
    }

    #[test]
    fn both_realms_use_bare_origins_and_genai() {
        for origin in [
            "https://xm.solov.cc",
            "https://xm-direct.solov.cc",
            "https://api.solov.cc",
            "https://api-direct.solov.cc",
        ] {
            let route = Relay {
                base_url: origin,
                ..relay()
            };
            let text = render(None, &route).unwrap();
            assert!(verify(&text, &route));
            let config = parse(&text).unwrap();
            assert_eq!(config["gateway"]["url"], origin);
            assert_eq!(config["gateway"]["wireProtocol"], "genai");
            assert_eq!(config["gateway"]["enabled"], true);
            assert!(config["gateway"]["apiKey"] == route.key);
            assert_eq!(config["models"]["defaultModelId"], NEON);
            assert_eq!(config["models"]["list"], json!([{ "modelId": NEON }]));
        }
        let slash = Relay {
            base_url: "https://xm.solov.cc/",
            ..relay()
        };
        assert!(verify(
            &render(Some("\u{feff} \n"), &slash).unwrap(),
            &relay()
        ));
    }

    #[test]
    fn only_confirmed_models_contribute_to_the_menu() {
        let route = Relay {
            model: None,
            ..relay()
        };
        let available = [
            HYDROGEN,
            "gemini-3-pro-image",
            "gemini-4-neon-max",
            "gemini-4-carbon",
            "gemini-3.1-flash-image",
            NEON,
            NEON,
            "bad,name",
        ];
        let text = render_with_models(None, &route, &available).unwrap();
        assert!(verify_with_models(&text, &route, &available));
        assert!(!verify_with_models(&text, &route, &[NEON]));
        let models = &parse(&text).unwrap()["models"];
        assert_eq!(models["defaultModelId"], NEON);
        assert_eq!(
            models["list"],
            json!([
                {"modelId": NEON}, {"modelId": "gemini-4-carbon"}, {"modelId": HYDROGEN},
                {"modelId": "gemini-pro-orchestrator"}, {"modelId": "gemini-3.1-flash-image"}
            ])
        );
        assert_eq!(
            menu(&[HYDROGEN, "gemini-4-carbon"]),
            ["gemini-4-carbon", HYDROGEN]
        );
        assert_eq!(
            menu(&[" z-a ", "a/b:v-1", "z-a", "bad id"]),
            ["z-a", "a/b:v-1"]
        );
        assert!(render(None, &route).is_err());
        assert!(render_with_models(None, &relay(), &[]).is_err());
        assert!(render_with_models(None, &route, &["a,b", " ", "a b"]).is_err());
    }

    #[test]
    fn preserves_unrelated_text_across_addition_and_route_change() {
        let user = r#""userSettings" : {"seed":12345678901234567890,"scale":1.50,"title":"中文 } \" ]","gateway":{}}, "sidecars":[{},false,null], "port":0"#;
        let original = format!("\u{feff}{{\r\n  {user}\r\n}}\r\n");
        let first = render(Some(&original), &relay()).unwrap();
        assert!(first.contains(user));
        assert!(verify(&first, &relay()));
        assert!(render(Some(&first), &relay()).unwrap() == first);
        let direct = Relay {
            base_url: "https://xm-direct.solov.cc",
            key: "replacement-key",
            model: Some(HYDROGEN),
        };
        let escaped = first.replacen("\"gateway\": {", r#""gate\u0077ay": {"#, 1);
        let next = render(Some(&escaped), &direct).unwrap();
        assert!(next.contains(user));
        assert!(next.contains(r#""gate\u0077ay""#));
        assert!(verify(&next, &direct));
        assert!(!verify(&next, &relay()));
        assert!(!next.contains(relay().key));
    }

    #[test]
    fn accepts_desktop_key_reordering_but_refuses_extra_or_conflicting_settings() {
        let reordered = r#"{"models":{"list":[{"modelId":"gemini-4-neon"}],"defaultModelId":"gemini-4-neon"},"gateway":{"wireProtocol":"genai","url":"https://xm.solov.cc","apiKey":"synthetic-key","enabled":true}}"#;
        assert!(verify(reordered, &relay()));
        assert!(render(Some(reordered), &relay()).unwrap() == reordered);
        for changed in [
            reordered.replace("https://xm.solov.cc", "https://example.invalid"),
            reordered.replace("https://xm.solov.cc", "https://api.solov.cc"),
            reordered.replace("true", "false"),
            reordered.replace("genai", "openai"),
            reordered.replace(r#""enabled":true"#, r#""enabled":true,"customHeaders":{}"#),
            reordered.replace(r#""list":"#, r#""custom":true,"list":"#),
            reordered.replace(r#""gateway":"#, r#""Gateway":{},"gateway":"#),
        ] {
            assert!(render(Some(&changed), &relay()).is_err());
            assert!(!verify(&changed, &relay()));
        }
    }

    #[test]
    fn invalid_or_partial_input_is_never_overwritten() {
        for input in [
            "null",
            "[]",
            "{",
            "{}{}",
            r#"{"gateway":null}"#,
            r#"{"models":{}}"#,
            r#"{"a":1,"\u0061":2}"#,
            r#"{"plugin":{"flag":1,"flag":2}}"#,
        ] {
            assert!(render(Some(input), &relay()).is_err());
            assert!(!verify(input, &relay()));
        }
        let large = format!(r#"{{"text":"{}"}}"#, "x".repeat(LIMIT - 20));
        assert!(render(Some(&large), &relay()).is_err());
        assert!(render(Some(&" ".repeat(LIMIT + 1)), &relay()).is_err());
        for base_url in [
            "http://xm.solov.cc",
            "https://xm.solov.cc/v1",
            "https://xm.solov.cc/v1beta",
            "https://xm.solov.cc.evil.invalid",
            "https://user@xm.solov.cc",
            "https://xm.solov.cc/?x",
            "https://xm.solov.cc/#fragment",
        ] {
            assert!(
                render(
                    None,
                    &Relay {
                        base_url,
                        ..relay()
                    }
                )
                .is_err()
            );
        }
        for key in [
            "",
            "short",
            "synthetic key",
            "synthetic\nkey",
            "synthetic%key",
        ] {
            assert!(render(None, &Relay { key, ..relay() }).is_err());
        }
    }
}
