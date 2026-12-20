//! Move a verified account-owned profile to another line of the same site.
//! The caller binds the account and tool to `owned`. A recognizable URL or a
//! syntactically valid key is never evidence of ownership on its own.

use crate::{Prepared, PreparedFiles, Relay, Result, agy, claude, clean, codex, endpoint, store};
use serde::de::IgnoredAny;
use std::ops::Range;
use std::path::Path;
use toml_edit::{ImDocument, Item, Table};
use xingmang_account_core::Realm;
use xingmang_route_policy::Line;
use xingmang_storage::profile_tx::Snapshot;
use xingmang_tool_planner::Tool;
use zeroize::Zeroizing;

const CHANGED: &str = "工具配置或备份已变化，请重新检查后再换线路。";
const INVALID: &str = "无法确认当前工具的账号或线路设置，已保留原配置。";
const SIZE: usize = 2 * 1024 * 1024;

pub(crate) fn prepare(
    base: &Path,
    tool: Tool,
    realm: Realm,
    from: Line,
    to: Line,
    owned: &Snapshot,
) -> Result<Prepared> {
    let tool = match tool {
        Tool::Claude | Tool::Codex | Tool::Grok | Tool::AntigravityCli => tool,
        _ => return Err(crate::UNSUPPORTED),
    };
    let store = store(base, tool)?;
    let expected = store.snapshot()?;
    if &expected != owned {
        return Err(CHANGED);
    }
    let original = expected.main().ok_or(INVALID)?;
    let text = clean(Some(original)).ok_or(INVALID)?;
    let route = Route {
        source: endpoint(tool, realm, from)?,
        target: endpoint(tool, realm, to)?,
        realm,
        tool,
        from,
    };
    let main = match tool {
        Tool::Claude | Tool::AntigravityCli => route.json(original, text)?,
        Tool::Codex | Tool::Grok => route.toml(original, text, clean(expected.auth()))?,
        _ => return Err(crate::UNSUPPORTED),
    };
    let files = PreparedFiles::Settings {
        main,
        // The transaction compares both files. Passing the exact former bytes
        // leaves auth.json in place and still catches any concurrent change.
        auth: expected.auth().map(|s| Zeroizing::new(s.to_owned())),
    };
    Ok(Prepared {
        tool,
        store,
        expected,
        files,
        model_label: "沿用原型号".to_owned(),
    })
}

struct Route {
    source: &'static str,
    target: &'static str,
    realm: Realm,
    tool: Tool,
    from: Line,
}

impl Route {
    // Older releases wrote this test endpoint for the direct Xingmang line.
    // It is recognized only on input. No output or request may target it.
    fn retired(&self, current: &str) -> bool {
        let alias = match self.tool {
            Tool::Codex | Tool::Grok => "https://38.147.105.28:8443/v1",
            _ => "https://38.147.105.28:8443",
        };
        self.realm == Realm::Xingmang && current == alias
    }

    fn check_source(&self, current: &str) -> Result<()> {
        if current == self.source || (self.from == Line::Direct && self.retired(current)) {
            Ok(())
        } else {
            Err(INVALID)
        }
    }

    fn json(&self, original: &str, text: &str) -> Result<Zeroizing<String>> {
        let mut root = claude::parse_json(text)?;
        let (block, field, credential) = match self.tool {
            Tool::Claude => ("env", "ANTHROPIC_BASE_URL", "ANTHROPIC_AUTH_TOKEN"),
            Tool::AntigravityCli => ("gateway", "url", "apiKey"),
            _ => return Err(crate::UNSUPPORTED),
        };
        let current = root[block][field].as_str().ok_or(INVALID)?;
        self.check_source(current)?;
        let outer = json_member(text, block)?;
        let inner = json_member(&text[outer.clone()], field)?;
        let span = outer.start + inner.start..outer.start + inner.end;
        let edit = literal(text, span, current)?;
        let out = self.patch(original, text, vec![edit])?;
        let after = clean(Some(&out)).ok_or(INVALID)?;
        root[block][field] = self.target.into();
        if claude::parse_json(after)? != root {
            return Err(INVALID);
        }
        let relay = self.relay(root[block][credential].as_str())?;
        let verified = if self.tool == Tool::Claude {
            claude::verify(after, &relay)
        } else {
            let ids = root["models"]["list"]
                .as_array()
                .ok_or(INVALID)?
                .iter()
                .map(|v| v["modelId"].as_str().ok_or(INVALID))
                .collect::<Result<Vec<_>>>()?;
            agy::verify_with_models(after, &relay, &ids)
        };
        if !verified {
            return Err(INVALID);
        }
        Ok(out)
    }

    fn relay<'a>(&self, key: Option<&'a str>) -> Result<Relay<'a>> {
        let key = key.ok_or(INVALID)?;
        if crate::normalized_key(key)?.as_str() != key {
            return Err(INVALID);
        }
        Ok(Relay {
            base_url: self.target,
            key,
            model: None,
        })
    }

    fn toml(&self, original: &str, text: &str, auth: Option<&str>) -> Result<Zeroizing<String>> {
        // DocumentMut discards source spans. Keep the immutable parse and
        // splice only the selected literal, even for dotted or inline tables.
        let doc = ImDocument::parse(text).map_err(|_| INVALID)?;
        let root = doc.as_table();
        let (group, id) = match self.tool {
            Tool::Codex => ("model_providers", root.get("model_provider")),
            Tool::Grok => ("model", root.get("models").and_then(|v| v.get("default"))),
            _ => return Err(crate::UNSUPPORTED),
        };
        let id = id.and_then(Item::as_str).ok_or(INVALID)?;
        if id.trim().is_empty() || id.trim() != id || id.chars().any(char::is_control) {
            return Err(INVALID);
        }
        let active = root.get(group).and_then(|v| v.get(id)).ok_or(INVALID)?;
        let base = active.get("base_url").ok_or(INVALID)?;
        let current = base.as_str().ok_or(INVALID)?;
        self.check_source(current)?;
        let mut edits = vec![literal(text, base.span().ok_or(INVALID)?, current)?];
        let mut image_moves = false;
        if self.tool == Tool::Grok
            && let Some(image) = image_url(root)
            && let Some(value) = image.as_str()
            && value != self.target
            && (value == endpoint(self.tool, self.realm, Line::Primary)?
                || value == endpoint(self.tool, self.realm, Line::Direct)?
                || self.retired(value))
        {
            edits.push(literal(text, image.span().ok_or(INVALID)?, value)?);
            image_moves = true;
        }
        let out = self.patch(original, text, edits)?;
        let after = clean(Some(&out)).ok_or(INVALID)?;
        if self.tool == Tool::Codex {
            let auth = auth.ok_or(INVALID)?;
            let login = claude::parse_json(auth)?;
            let relay = self.relay(login["OPENAI_API_KEY"].as_str())?;
            if id.eq_ignore_ascii_case("deepseek") || !codex::verify(after, auth, &relay) {
                return Err(INVALID);
            }
        } else {
            // Grok's image server is optional and may be user-selected. The
            // ordinary full-template verifier requires it to equal base_url.
            let relay = self.relay(active.get("api_key").and_then(Item::as_str))?;
            let next = ImDocument::parse(after).map_err(|_| INVALID)?;
            let next = next.as_table();
            let selected = next.get(group).and_then(|v| v.get(id)).ok_or(INVALID)?;
            if selected.get("base_url").and_then(Item::as_str) != Some(self.target)
                || selected.get("api_key").and_then(Item::as_str) != Some(relay.key)
                || (image_moves && image_url(next).and_then(Item::as_str) != Some(self.target))
            {
                return Err(INVALID);
            }
        }
        Ok(out)
    }

    fn patch(
        &self,
        original: &str,
        text: &str,
        mut edits: Vec<Range<usize>>,
    ) -> Result<Zeroizing<String>> {
        edits.sort_unstable_by_key(|range| range.start);
        let mut out = Zeroizing::new(String::with_capacity(
            original.len() + edits.len() * self.target.len(),
        ));
        out.push_str(&original[..original.len() - text.len()]);
        let mut copied = 0;
        for span in edits {
            out.push_str(text.get(copied..span.start).ok_or(INVALID)?);
            out.push_str(self.target);
            copied = span.end;
        }
        out.push_str(text.get(copied..).ok_or(INVALID)?);
        if out.len() > SIZE {
            return Err("换线后的工具配置超过 2 MiB，已保留原配置。");
        }
        Ok(out)
    }
}

fn image_url(root: &Table) -> Option<&Item> {
    root.get("endpoints")?.get("xai_api_base_url")
}

// Only an ordinary quoted URL is eligible. Keep the user's quote style and
// decline escaped or multiline spellings whose raw extent is ambiguous.
fn literal(text: &str, span: Range<usize>, current: &str) -> Result<Range<usize>> {
    let raw = text.get(span.clone()).ok_or(INVALID)?;
    let quote = raw.as_bytes().first().copied().ok_or(INVALID)?;
    if !matches!(quote, b'"' | b'\'')
        || raw.as_bytes().last() != Some(&quote)
        || raw.len() != current.len() + 2
        || &raw[1..raw.len() - 1] != current
    {
        return Err(INVALID);
    }
    Ok(span.start + 1..span.end - 1)
}

// The whole document has already passed the duplicate-key check. Use a
// streaming parser to find exact byte offsets without serializing siblings.
fn json_member(text: &str, field: &str) -> Result<Range<usize>> {
    let mut rest = text.trim_start().strip_prefix('{').ok_or(INVALID)?;
    loop {
        rest = rest.trim_start();
        let mut keys = serde_json::Deserializer::from_str(rest).into_iter::<String>();
        let key = keys.next().ok_or(INVALID)?.map_err(|_| INVALID)?;
        rest = rest[keys.byte_offset()..]
            .trim_start()
            .strip_prefix(':')
            .ok_or(INVALID)?
            .trim_start();
        let mut values = serde_json::Deserializer::from_str(rest).into_iter::<IgnoredAny>();
        values.next().ok_or(INVALID)?.map_err(|_| INVALID)?;
        let len = values.byte_offset();
        if key == field {
            let start = text.len() - rest.len();
            return Ok(start..start + len);
        }
        rest = rest[len..].trim_start().strip_prefix(',').ok_or(INVALID)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;
    use xingmang_account_core::Realm::{Legacy, Xingmang};
    use xingmang_route_policy::Line::{Direct, Primary};
    use xingmang_tool_planner::Tool::{AntigravityCli, Claude, Codex, Grok};

    const KEY: &str = "synthetic-route-key";
    const ORIGIN: &str = "https://xm.solov.cc";
    const DIRECT: &str = "https://xm-direct.solov.cc";
    const AUTH: &str = "\u{feff}{  \"OPENAI_API_KEY\" : \"synthetic-route-key\" }\r\n";
    const CODEX: &str = concat!(
        "\u{feff}# https://xm.solov.cc/v1\r\n",
        "model_provider = 'my.relay'\r\nmodel = 'model-kept'\r\n",
        "review_model = 'my-review'\r\n\r\n",
        "[model_providers.\"my.relay\"]\r\nname = 'My relay'\r\n",
        "base_url  = 'https://xm.solov.cc/v1'   # same spacing\r\n",
        "requires_openai_auth = true\r\nwire_api = 'responses'\r\n",
        "supports_websockets = false\r\n",
        "[model_providers.other]\r\nbase_url = 'https://xm.solov.cc/v1'\r\n"
    );

    fn put(base: &Path, tool: Tool, main: &str, auth: Option<&str>) -> Snapshot {
        let profile = store(base, tool).unwrap();
        profile
            .commit(&profile.snapshot().unwrap(), main, auth)
            .unwrap();
        profile.snapshot().unwrap()
    }

    fn plan(base: &Path, tool: Tool, before: &Snapshot) -> Result<Prepared> {
        prepare(base, tool, Xingmang, Primary, Direct, before)
    }

    fn refused(base: &Path, tool: Tool, before: &Snapshot) {
        let reason = plan(base, tool, before).err().unwrap();
        assert!(!reason.contains(KEY) && !reason.contains(ORIGIN));
        assert!(store(base, tool).unwrap().snapshot().unwrap() == *before);
    }

    #[test]
    fn prepared_moves_round_trip_all_profiles_in_both_realms_without_reissuing() {
        for realm in [Xingmang, Legacy] {
            for tool in [Claude, Codex, Grok, AntigravityCli] {
                let tmp = tempdir().unwrap();
                let base = tmp.path();
                let menu: &[&str] = if tool == AntigravityCli {
                    &["gemini-4-neon", "gemini-4-hydrogen", "gemini-3-pro-image"]
                } else {
                    &[]
                };
                crate::prepare_checked(
                    base,
                    tool,
                    realm,
                    Primary,
                    KEY,
                    menu.first().copied(),
                    menu,
                )
                .unwrap()
                .apply()
                .unwrap();
                let profile = store(base, tool).unwrap();
                let before = profile.snapshot().unwrap();
                let change = prepare(base, tool, realm, Primary, Direct, &before).unwrap();
                assert!(!change.unchanged());
                assert_eq!(change.model_label(), "沿用原型号");
                assert!(profile.snapshot().unwrap() == before);
                change.apply().unwrap();
                let moved = profile.snapshot().unwrap();
                let from = endpoint(tool, realm, Primary).unwrap();
                let to = endpoint(tool, realm, Direct).unwrap();
                assert_eq!(
                    moved.main().unwrap(),
                    before.main().unwrap().replace(from, to)
                );
                assert_eq!(moved.auth(), before.auth());
                let noop = prepare(base, tool, realm, Direct, Direct, &moved).unwrap();
                assert!(noop.unchanged());
                noop.apply().unwrap();
                assert!(profile.snapshot().unwrap() == moved);
                prepare(base, tool, realm, Direct, Primary, &moved)
                    .unwrap()
                    .apply()
                    .unwrap();
                let back = profile.snapshot().unwrap();
                assert_eq!(back.main(), before.main());
                assert_eq!(back.auth(), before.auth());
            }
        }
    }

    #[test]
    fn codex_preserves_auth_bom_line_endings_comments_and_inactive_provider() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let owned = put(base, Codex, CODEX, Some(AUTH));
        plan(base, Codex, &owned).unwrap().apply().unwrap();
        let after = store(base, Codex).unwrap().snapshot().unwrap();
        assert_eq!(
            after.main().unwrap(),
            CODEX.replace(
                "base_url  = 'https://xm.solov.cc/v1'",
                "base_url  = 'https://xm-direct.solov.cc/v1'"
            )
        );
        assert_eq!(after.auth(), Some(AUTH));
    }

    #[test]
    fn json_moves_the_selected_field_only_even_when_values_and_names_repeat() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let input = concat!(
            "\u{feff}{\r\n   \"model\": \"model-kept\", \"plugins\": [{",
            "\"ANTHROPIC_BASE_URL\":\"https://xm.solov.cc\", \"id\": 12345678901234567890}],\r\n",
            "\"env\": { \"OTHER\": \"https://xm.solov.cc\", ",
            "\"ANTHROPIC_AUTH_TOKEN\":\"synthetic-route-key\", ",
            "\"ANTHROPIC_BASE_URL\" : \"https://xm.solov.cc\" },\r\n",
            "\"permissions\":{\"deny\":[\"Artifact\",\"DesignSync\"]} }\r\n"
        );
        let owned = put(base, Claude, input, None);
        plan(base, Claude, &owned).unwrap().apply().unwrap();
        let after = store(base, Claude).unwrap().snapshot().unwrap();
        assert_eq!(
            after.main().unwrap(),
            input.replace(
                "\"ANTHROPIC_BASE_URL\" : \"https://xm.solov.cc\"",
                "\"ANTHROPIC_BASE_URL\" : \"https://xm-direct.solov.cc\""
            )
        );
        let old = input.replace(
            " : \"https://xm.solov.cc\"",
            " : \"https://38.147.105.28:8443\"",
        );
        let retired = put(base, Claude, &old, None);
        refused(base, Claude, &retired);
        prepare(base, Claude, Xingmang, Direct, Direct, &retired)
            .unwrap()
            .apply()
            .unwrap();
        assert_eq!(
            store(base, Claude).unwrap().snapshot().unwrap().main(),
            after.main()
        );
    }

    #[test]
    fn grok_follows_only_the_active_alias_and_same_site_image_server() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        for image in [
            ORIGIN,
            DIRECT,
            "https://images.example.test",
            "https://api.solov.cc",
        ] {
            let main = format!(
                "[endpoints]\nxai_api_base_url = '{image}/v1'\n\
                 [models]\ndefault = 'my.model'\n\
                 [model]\n'my.model' = {{model='kept', api_key='{KEY}', base_url='{ORIGIN}/v1'}}\n\
                 other.base_url = '{ORIGIN}/v1'\n"
            );
            let owned = put(base, Grok, &main, None);
            plan(base, Grok, &owned).unwrap().apply().unwrap();
            let expected = main
                .replace(
                    "base_url='https://xm.solov.cc/v1'",
                    "base_url='https://xm-direct.solov.cc/v1'",
                )
                .replace(
                    "xai_api_base_url = 'https://xm.solov.cc/v1'",
                    "xai_api_base_url = 'https://xm-direct.solov.cc/v1'",
                );
            let profile = store(base, Grok).unwrap();
            assert_eq!(profile.snapshot().unwrap().main(), Some(expected.as_str()));
            if image == ORIGIN {
                let half = main.replacen(
                    "base_url='https://xm.solov.cc",
                    "base_url='https://xm-direct.solov.cc",
                    1,
                );
                let owned = put(base, Grok, &half, None);
                prepare(base, Grok, Xingmang, Direct, Direct, &owned)
                    .unwrap()
                    .apply()
                    .unwrap();
                assert_eq!(profile.snapshot().unwrap().main(), Some(expected.as_str()));
            }
        }
    }

    #[test]
    fn stale_data_wrong_profile_foreign_realm_and_unexpected_source_are_refused() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let profile = store(base, Codex).unwrap();
        let empty = profile.snapshot().unwrap();
        refused(base, Codex, &empty);
        assert!(!base.join("profiles").exists());
        let before = put(base, Codex, CODEX, Some(AUTH));
        let other = tempdir().unwrap();
        let copied = put(other.path(), Codex, CODEX, Some(AUTH));
        assert!(plan(base, Codex, &copied).is_err());
        assert!(plan(base, Grok, &before).is_err());
        assert!(prepare(base, Codex, Legacy, Primary, Direct, &before).is_err());
        assert!(prepare(base, Codex, Xingmang, Direct, Primary, &before).is_err());
        for tool in [Tool::ClaudeDesktop, Tool::WorkBuddy] {
            assert!(plan(base, tool, &before).is_err());
        }
        assert!(profile.snapshot().unwrap() == before);
        let pending = plan(base, Codex, &before).unwrap();
        fs::write(
            base.join("profiles/codex/auth.json"),
            AUTH.replace(KEY, "synthetic-edited"),
        )
        .unwrap();
        let changed = profile.snapshot().unwrap();
        assert!(plan(base, Codex, &before).is_err());
        assert!(pending.apply().is_err());
        assert!(profile.snapshot().unwrap() == changed);
        let pending = plan(base, Codex, &changed).unwrap();
        fs::write(
            base.join("profiles/codex/config.toml"),
            format!("{CODEX}# edited"),
        )
        .unwrap();
        let edited = profile.snapshot().unwrap();
        assert!(pending.apply().is_err());
        assert!(profile.snapshot().unwrap() == edited);
    }

    #[test]
    fn rejects_conflicting_credentials_broken_files_and_ambiguous_routes() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        for config in [
            CODEX.replace("my.relay", "openai"),
            CODEX.replace("my.relay", "DeepSeek"),
            CODEX.replace(ORIGIN, "https://xm.solov.cc.example.test"),
            CODEX.replace(ORIGIN, "https://api.solov.cc"),
            CODEX.replace(ORIGIN, "https://xm.solov.cc?x=1"),
            CODEX.replace("wire_api =", "env_key = 'manual'\nwire_api ="),
            CODEX.replace("model_provider =", "profile = 'manual'\nmodel_provider ="),
            CODEX.replace("base_url  =", "base_url = 'duplicate'\nbase_url  ="),
            CODEX.replace("'https://xm.solov.cc/v1'", "'''\nhttps://xm.solov.cc/v1'''"),
            "model_provider = [".to_owned(),
        ] {
            refused(base, Codex, &put(base, Codex, &config, Some(AUTH)));
        }
        for auth in [
            r#"{"OPENAI_API_KEY":"synthetic-route-key","auth_mode":"chatgpt"}"#,
            r#"{"OPENAI_API_KEY":"masked***"}"#,
            r#"{"OPENAI_API_KEY":"synthetic-route-key","OPENAI_API_KEY":"other"}"#,
            "{}",
        ] {
            refused(base, Codex, &put(base, Codex, CODEX, Some(auth)));
        }
        for json in [
            r#"{"env":{},"env":{"ANTHROPIC_BASE_URL":"https://xm.solov.cc"}}"#,
            r#"{"env":{"ANTHROPIC_BASE_URL":"https://xm.solov.cc"}}"#,
            r#"{"apiKeyHelper":"manual","env":{"ANTHROPIC_AUTH_TOKEN":"synthetic-route-key","ANTHROPIC_BASE_URL":"https://xm.solov.cc"},"permissions":{"deny":["Artifact","DesignSync"]}}"#,
        ] {
            refused(base, Claude, &put(base, Claude, json, None));
        }
        for main in [
            "[models]\ndefault='other'\n[model.grok]\nbase_url='https://xm.solov.cc/v1'",
            "[models]\ndefault='mine'\n[model.mine]\nbase_url='https://xm.solov.cc/v1'",
        ] {
            refused(base, Grok, &put(base, Grok, main, None));
        }
        let original = r#"{"gateway":{"enabled":true,"url":"https://xm.solov.cc","apiKey":"synthetic-route-key","wireProtocol":"genai"},"models":{"defaultModelId":"gemini-4-neon","list":[{"modelId":"gemini-4-neon"}]}}"#;
        for main in [
            original.replace("true", "false"),
            original.replace("genai", "other"),
            original.replace("modelId", "missing"),
            original.replace("\"enabled\":true", "\"enabled\":true,\"customHeaders\":{}"),
        ] {
            refused(
                base,
                AntigravityCli,
                &put(base, AntigravityCli, &main, None),
            );
        }
    }
}
