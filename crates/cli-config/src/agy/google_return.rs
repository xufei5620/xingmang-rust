//! Withdraw only the two blocks produced by the isolated Antigravity writer.
//! A preview edit cannot attest to a Google login or to an OS environment.

use super::{INVALID, LIMIT, TOO_LARGE, can_replace, parse, prefix};
use crate::{Result, clean, normalized_key, official_profiles::json_contains};

const UNKNOWN: &str = "无法确认 Antigravity 使用的是星芒写入的完整网关和型号，已保留原配置。";
const RESIDUE: &str = "Antigravity 预览配置里仍有中转凭据或旧版网关设置，未切换。";

// The caller has already rejected malformed JSON and duplicate keys. Use
// decoded member names, but copy all retained members from the source bytes.
// Re-encoding the whole object would change unrelated numbers and escapes.
fn without_blocks(original: &str, text: &str) -> Result<String> {
    let mut tail = text.trim_start().strip_prefix('{').ok_or(INVALID)?;
    let mut output = String::with_capacity(original.len());
    output.push_str(&original[..original.len() - tail.len()]);
    let mut kept = false;
    loop {
        let (key, rest) = prefix(tail.trim_start())?;
        let value = rest
            .trim_start()
            .strip_prefix(':')
            .ok_or(INVALID)?
            .trim_start();
        let (_, after) = prefix(value)?;
        let delimiter = after.trim_start();
        let next = delimiter.strip_prefix(',');
        if !matches!(key.as_str(), Some("gateway" | "models")) {
            if kept {
                output.push(',');
            }
            let end = if next.is_some() { delimiter } else { after };
            output.push_str(&tail[..tail.len() - end.len()]);
            kept = true;
        }
        let Some(next) = next else {
            output.push_str(after);
            return Ok(output);
        };
        tail = next;
    }
}

/// Return a write candidate for the existing preview transaction. No source
/// checkpoint is needed since the writer refuses to replace third-party
/// blocks. An absent or unrecognized gateway never produces a success receipt.
pub(crate) fn restore(current: Option<&str>) -> Result<Option<String>> {
    let original = current.ok_or(UNKNOWN)?;
    if original.len() > LIMIT {
        return Err(TOO_LARGE);
    }
    let text = clean(current).ok_or(UNKNOWN)?;
    let mut root = parse(text)?;
    if !can_replace(&root, &root) {
        return Err(UNKNOWN);
    }
    let fields = root.as_object_mut().ok_or(INVALID)?;
    let gateway = fields.shift_remove("gateway").ok_or(UNKNOWN)?;
    fields.shift_remove("models").ok_or(UNKNOWN)?;
    let key = gateway["apiKey"].as_str().ok_or(UNKNOWN)?;
    if normalized_key(key).map_err(|_| UNKNOWN)?.as_str() != key {
        return Err(UNKNOWN);
    }
    if json_contains(&root, key) || has_legacy_overrides(&root) {
        return Err(RESIDUE);
    }
    let output = without_blocks(original, text)?;
    if parse(clean(Some(&output)).ok_or(INVALID)?)? != root {
        return Err(INVALID);
    }
    Ok(Some(output))
}

// A supplied preview may include legacy overrides. Never erase them, infer
// ownership from a single variable, or claim they have been retired.
fn has_legacy_overrides(root: &serde_json::Value) -> bool {
    const NAMES: [&str; 4] = [
        "AGY_LLM_GATEWAY_URL",
        "AGY_LLM_GATEWAY_API_KEY",
        "AGY_LLM_GATEWAY_WIRE_PROTOCOL",
        "AGY_LLM_GATEWAY_MODELS",
    ];
    [root, &root["env"]].into_iter().any(|block| {
        block.as_object().is_some_and(|fields| {
            fields
                .keys()
                .any(|name| NAMES.iter().any(|key| name.eq_ignore_ascii_case(key)))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agy::{HYDROGEN, NEON, Relay, render_with_models, verify_with_models};

    fn relay() -> Relay<'static> {
        Relay {
            base_url: "https://xm.solov.cc",
            key: "synthetic-relay-key",
            model: Some(NEON),
        }
    }

    fn fixture() -> String {
        render_with_models(None, &relay(), &[NEON, HYDROGEN]).unwrap()
    }

    #[test]
    fn both_realms_and_lines_withdraw_only_once_and_can_reconnect() {
        for base_url in [
            "https://xm.solov.cc",
            "https://xm-direct.solov.cc",
            "https://api.solov.cc",
            "https://api-direct.solov.cc",
        ] {
            let route = Relay {
                base_url,
                ..relay()
            };
            let menu = [NEON, HYDROGEN, "gemini-3.1-flash-image"];
            let before = render_with_models(None, &route, &menu).unwrap();
            let after = restore(Some(&before)).unwrap().unwrap();
            assert_eq!(parse(&after).unwrap(), serde_json::json!({}));
            assert!(restore(Some(&after)).is_err());
            let next = render_with_models(Some(&after), &route, &menu).unwrap();
            assert!(verify_with_models(&next, &route, &menu));
        }
    }

    #[test]
    fn keeps_unrelated_members_in_place_across_escaped_and_reordered_blocks() {
        let root = parse(&fixture()).unwrap();
        let gateway = format!(r#""gate\u0077ay":{}"#, root["gateway"]);
        let models = format!(r#""mode\u006cs" : {}"#, root["models"]);
        let first = r#""custom" : {"gateway":{},"models":[1.50,12345678901234567890],"text":"中文 } , \" ]"}"#;
        let second = r#""theme" : "\u0041", "env":{"AGY_LLM_GATEWAY_HEADERS":"X-Team: demo"}"#;
        let (gateway, models) = (gateway.as_str(), models.as_str());
        for members in [
            [gateway, models, first, second],
            [first, models, second, gateway],
            [models, first, gateway, second],
            [first, second, gateway, models],
        ] {
            let input = format!("\u{feff} {{\r\n  {}\r\n}}\r\n", members.join(",\r\n  "));
            let output = restore(Some(&input)).unwrap().unwrap();
            assert_eq!(
                output,
                format!("\u{feff} {{\r\n  {first},\r\n  {second}\r\n}}\r\n")
            );
        }
    }

    #[test]
    fn never_authorizes_a_partial_custom_disabled_or_ambiguous_gateway() {
        let current = fixture();
        for changed in [
            current.replace(relay().base_url, "https://gateway.example.invalid"),
            current.replace(relay().base_url, "https://xm.solov.cc.evil.invalid"),
            current.replace(relay().base_url, "https://xm.solov.cc/v1"),
            current.replace("true", "false"),
            current.replace("genai", "openai"),
            current.replace(
                r#""enabled": true"#,
                r#""enabled": true, "customHeaders": {}"#,
            ),
            current.replace(r#""list":"#, r#""other":true,"list":"#),
            current.replace(r#""models":"#, r#""Models":{},"models":"#),
            current.replace(r#""gateway":"#, r#""gate\u0077ay":{},"gateway":"#),
            current.replace(relay().key, "masked...value"),
        ] {
            assert!(restore(Some(&changed)).is_err());
        }
        for missing in [
            None,
            Some(""),
            Some("{}"),
            Some("{"),
            Some(r#"{"models":{}}"#),
        ] {
            assert!(restore(missing).is_err());
        }
        assert_eq!(restore(Some(&" ".repeat(LIMIT + 1))), Err(TOO_LARGE));
    }

    #[test]
    fn does_not_report_success_with_unresolved_overrides_or_copied_secrets() {
        for extra in [
            r#""env":{"agy_llm_gateway_URL":"https://xm.solov.cc"}"#,
            r#""AGY_LLM_GATEWAY_API_KEY":"other-value""#,
            r#""env":{"AGY_LLM_GATEWAY_WIRE_PROTOCOL":"genai"}"#,
            r#""AGY_LLM_GATEWAY_MODELS":"gemini-4-neon""#,
            r#""notes":["synthetic-\u0072elay-key"]"#,
            r#""synthetic-relay-key":false"#,
        ] {
            let input = fixture().replacen('{', &format!("{{{extra},"), 1);
            assert_eq!(restore(Some(&input)), Err(RESIDUE));
            assert!(!RESIDUE.contains(relay().key));
        }
    }
}
