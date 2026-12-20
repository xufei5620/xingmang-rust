//! Claude Desktop 独立配置预览。目录身份与配置 UUID 由隔离事务层确定。
//! 预览不会读取系统策略、启动客户端或检测连接，返回值只交给受信任的配置事务。

use std::collections::HashSet;

use serde_json::{Value, json};
use xingmang_storage::profile_tx::{CLAUDE_DESKTOP_ID, ConfigStore, Snapshot};
use zeroize::{Zeroize, Zeroizing};

use super::{Relay, Result, claude::parse_json, model_choices::valid_id, normalized_key};

const MAX_BYTES: usize = 512 * 1024;
const MAX_ENTRIES: usize = 1000;
const CC_SWITCH: &str = "00000000-0000-4000-8000-000000157210";
const INVALID: &str = "Claude Desktop 配置格式无效，已保留原配置。";
const LIBRARY: &str = "Claude Desktop 配置目录无效或存在冲突，已保留原配置。";
const OWNER: &str = "无法确认 Claude Desktop 配置归属，已保留原配置。";
const SIZE: &str = "Claude Desktop 配置超过大小上限。";

/// None 表示无法确定策略。仅当调用方已确认没有管理策略时才传入空列表。
/// Windows 传入有效注册表分支的策略名，macOS 传入两份受管偏好的键名并集。
pub(super) type Policy<'a> = Option<&'a [&'a str]>;

pub(super) struct Input<'a> {
    pub profile_directory: &'a str,
    pub candidate_id: &'a str,
    pub desktop: Option<&'a str>,
    pub developer: Option<&'a str>,
    pub metadata: Option<&'a str>,
    /// 星芒私有的归属记录。不可用配置库里的名称推测归属。
    pub owner: Option<&'a str>,
    /// 只传候选或已登记的目标文件，带上文件对应的 UUID，防止混入用户当前选中的配置。
    pub gateway: Option<(&'a str, &'a str)>,
    pub policy: Policy<'a>,
    /// 仅限本次账号、密钥和线路下已通过启动检查的附加型号，离线时传空列表。
    pub checked_models: &'a [&'a str],
}

pub(super) struct Preview {
    pub profile_id: String,
    pub desktop: Zeroizing<String>,
    pub developer: Zeroizing<String>,
    pub metadata: Zeroizing<String>,
    pub owner: Zeroizing<String>,
    pub gateway: Zeroizing<String>,
}

impl Preview {
    pub(super) fn matches(&self, snapshot: &Snapshot) -> bool {
        self.profile_id == CLAUDE_DESKTOP_ID
            && snapshot.desktop() == Some(self.desktop.as_str())
            && snapshot.developer() == Some(self.developer.as_str())
            && snapshot.metadata() == Some(self.metadata.as_str())
            && snapshot.gateway() == Some(self.gateway.as_str())
            && snapshot.owner() == Some(self.owner.as_str())
    }
}

pub(super) fn prepare_isolated(
    store: &ConfigStore,
    expected: &Snapshot,
    relay: &Relay<'_>,
) -> Result<Preview> {
    let directory = store.desktop_directory()?;
    let input = Input {
        profile_directory: directory.to_str().ok_or(OWNER)?,
        candidate_id: CLAUDE_DESKTOP_ID,
        desktop: expected.desktop(),
        developer: expected.developer(),
        metadata: expected.metadata(),
        owner: expected.owner(),
        gateway: expected.gateway().map(|text| (CLAUDE_DESKTOP_ID, text)),
        // The isolated profile has no system policies or online model checks.
        // Never use these defaults for a real client profile.
        policy: Some(&[]),
        checked_models: &[],
    };
    prepare(input, relay)
}

fn check_policy(policy: Policy<'_>) -> Result<()> {
    let names = policy.ok_or("无法确认 Claude Desktop 的管理策略，已停止配置。")?;
    if names.len() > 2000
        || names.iter().any(|&name| {
            !matches!(
                name,
                "disableAutoUpdates"
                    | "autoUpdaterEnforcementHours"
                    | "updateViaUpdatesHost"
                    | "relaunchEnforcementHours"
                    | "configRecheckIntervalMinutes"
                    | "egressProxyUrl"
                    | "egressProxyPacUrl"
            )
        })
    {
        return Err("Claude Desktop 存在推理限制或未知管理策略，已停止配置。");
    }
    Ok(())
}

fn object(raw: Option<&str>) -> Result<Value> {
    let Some(raw) = raw else {
        return Ok(json!({}));
    };
    if raw.len() > MAX_BYTES {
        return Err(SIZE);
    }
    let value = parse_json(raw.strip_prefix('\u{feff}').unwrap_or(raw)).map_err(|_| INVALID)?;
    if !value.is_object() {
        return Err(INVALID);
    }
    Ok(value)
}

fn encode(value: &Value) -> Result<Zeroizing<String>> {
    let mut text = Zeroizing::new(serde_json::to_string_pretty(value).map_err(|_| INVALID)?);
    text.push('\n');
    if text.len() > MAX_BYTES {
        return Err(SIZE);
    }
    Ok(text)
}

fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

fn target(input: &Input<'_>, marker: &Value) -> Result<String> {
    let directory = input.profile_directory;
    if directory.trim().is_empty()
        || directory.len() > 32768
        || directory.chars().any(char::is_control)
    {
        return Err(OWNER);
    }
    let id = if input.owner.is_some() {
        let id = marker["id"].as_str().ok_or(OWNER)?;
        if marker["version"] != 1
            || marker["profileDirectory"] != directory
            || input.gateway.map(|(file_id, _)| file_id) != Some(id)
        {
            return Err(OWNER);
        }
        id
    } else {
        if input.gateway.is_some() {
            return Err(OWNER);
        }
        input.candidate_id
    };
    if !uuid(id) || id.eq_ignore_ascii_case(CC_SWITCH) {
        return Err(OWNER);
    }
    Ok(id.to_owned())
}

fn merge_library(raw: Option<&str>, id: &str, reuse: bool) -> Result<Value> {
    let mut meta = object(raw)?;
    if raw.is_none() {
        meta["entries"] = json!([]);
    }
    let entries = meta["entries"].as_array().ok_or(LIBRARY)?;
    if entries.len() > MAX_ENTRIES || (!reuse && entries.len() == MAX_ENTRIES) {
        return Err(LIBRARY);
    }
    let mut ids = HashSet::new();
    let mut registered = false;
    for entry in entries {
        let item = entry["id"].as_str().ok_or(LIBRARY)?;
        let name = entry["name"].as_str().ok_or(LIBRARY)?;
        if !uuid(item)
            || !ids.insert(item.to_ascii_lowercase())
            || name.trim().is_empty()
            || name.encode_utf16().count() > 512
            || name.chars().any(char::is_control)
        {
            return Err(LIBRARY);
        }
        registered |= item == id;
    }
    // 即使目标的文件名大小写不同，也不能接管另一条登记。
    if reuse != registered || (!reuse && ids.contains(&id.to_ascii_lowercase())) {
        return Err(OWNER);
    }
    if !meta["hybridPointer"].is_null() {
        return Err("Claude Desktop 正在使用混合配置，已保留原配置。");
    }
    if !meta["appliedId"].is_null() {
        let active = meta["appliedId"].as_str().ok_or(LIBRARY)?;
        if !uuid(active) || !ids.contains(&active.to_ascii_lowercase()) {
            return Err(LIBRARY);
        }
        if active.eq_ignore_ascii_case(CC_SWITCH) {
            return Err("Claude Desktop 正在使用 CC Switch，请先选择保留或恢复配置。");
        }
    }
    if !reuse {
        meta["entries"]
            .as_array_mut()
            .ok_or(LIBRARY)?
            .push(json!({ "id": id, "name": "星芒 AI" }));
    }
    meta["appliedId"] = json!(id);
    Ok(meta)
}

fn claude_model(id: &str) -> bool {
    id.len() > 7
        && id
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("claude-"))
        && valid_id(id)
}

fn menu(selected: Option<&str>, checked: &[&str]) -> Result<Value> {
    let first = selected
        .filter(|id| claude_model(id))
        .ok_or("请先选择有效的 Claude 型号。")?;
    let mut models = vec![first];
    for &id in checked {
        if claude_model(id) && !models.contains(&id) {
            models.push(id);
            if models.len() == 8 {
                break;
            }
        }
    }
    // 老版本用多个字符串表示待修复菜单，新版多选使用对象。
    if models.len() == 1 {
        Ok(json!(models))
    } else {
        Ok(Value::Array(
            models
                .into_iter()
                .map(|name| json!({ "name": name }))
                .collect(),
        ))
    }
}

fn relay_root(url: &str) -> bool {
    matches!(
        url,
        "https://xm.solov.cc"
            | "https://xm-direct.solov.cc"
            | "https://api.solov.cc"
            | "https://api-direct.solov.cc"
    )
}

fn clear_key(gateway: &mut Value) {
    if let Some(Value::String(key)) = gateway.get_mut("inferenceGatewayApiKey") {
        key.zeroize();
    }
}

/// The first menu entry is the saved choice. Offline previews cannot assert
/// that other models are still available to the new key.
pub(super) fn previous_model(raw: Option<&str>) -> Result<Option<String>> {
    let mut gateway = object(raw)?;
    clear_key(&mut gateway);
    let Some(menu) = gateway.get("inferenceModels") else {
        return Ok(None);
    };
    let Some(first) = menu.as_array().ok_or(INVALID)?.first() else {
        return Ok(None);
    };
    let model = first.as_str().or_else(|| first.get("name")?.as_str());
    Ok(Some(
        model
            .filter(|id| claude_model(id))
            .ok_or(INVALID)?
            .to_owned(),
    ))
}

fn render_gateway(input: &Input<'_>, relay: &Relay<'_>) -> Result<Zeroizing<String>> {
    if !relay_root(relay.base_url) {
        return Err("请选择当前账号对应的 Claude Desktop 线路。");
    }
    let key = normalized_key(relay.key)?;
    let models = menu(relay.model, input.checked_models)?;
    let mut gateway = object(input.gateway.map(|(_, text)| text))?;
    clear_key(&mut gateway);
    if input.gateway.is_some()
        && (gateway["inferenceProvider"] != "gateway"
            || !gateway["inferenceGatewayBaseUrl"]
                .as_str()
                .is_some_and(|url| relay_root(url.trim_end_matches('/'))))
    {
        return Err(OWNER);
    }
    // 仅在归属已核实的文件中清除会盖过静态密钥的旧动态选项。
    gateway.as_object_mut().ok_or(INVALID)?.retain(|name, _| {
        let lower = name.to_ascii_lowercase();
        !(lower.starts_with("bootstrap")
            || lower.starts_with("selfhosted")
            || (lower.starts_with("inference")
                && (lower.contains("helper") || lower.contains("oidc"))))
    });
    gateway["inferenceProvider"] = json!("gateway");
    gateway["inferenceGatewayBaseUrl"] = json!(relay.base_url);
    gateway["inferenceGatewayAuthScheme"] = json!("bearer");
    gateway["inferenceCredentialKind"] = json!("static");
    gateway["inferenceModels"] = models;
    gateway["inferenceGatewayApiKey"] = json!(key.as_str());
    let text = encode(&gateway);
    clear_key(&mut gateway);
    text
}

/// 显式保存预览。提交方还须复查策略、账号与文件快照，并将五份结果作为一个事务处理。
pub(super) fn prepare(input: Input<'_>, relay: &Relay<'_>) -> Result<Preview> {
    check_policy(input.policy)?;
    let mut owner = object(input.owner)?;
    let id = target(&input, &owner)?;
    let metadata = merge_library(input.metadata, &id, input.owner.is_some())?;
    let mut desktop = object(input.desktop)?;
    let mut developer = object(input.developer)?;
    if let Some(mode) = desktop.get("deploymentMode")
        && !matches!(mode.as_str(), Some("1p" | "3p"))
    {
        return Err(INVALID);
    }
    desktop["deploymentMode"] = json!("3p");
    if developer.get("allowDevTools").is_none() {
        developer["allowDevTools"] = json!(true);
    }
    owner["version"] = json!(1);
    owner["profileDirectory"] = json!(input.profile_directory);
    owner["id"] = json!(id);
    Ok(Preview {
        profile_id: id,
        desktop: encode(&desktop)?,
        developer: encode(&developer)?,
        metadata: encode(&metadata)?,
        owner: encode(&owner)?,
        gateway: render_gateway(&input, relay)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "aaaaaaaa-1111-4333-8444-555555555555";
    const USER: &str = "bbbbbbbb-1111-4333-8444-555555555555";
    const DIRECTORY: &str = "/fixture/Claude-3p";

    fn blank<'a>() -> Input<'a> {
        Input {
            profile_directory: DIRECTORY,
            candidate_id: ID,
            desktop: None,
            developer: None,
            metadata: None,
            owner: None,
            gateway: None,
            policy: Some(&[]),
            checked_models: &[],
        }
    }

    fn relay() -> Relay<'static> {
        Relay {
            base_url: "https://xm.solov.cc",
            key: "sk-synthetic-example",
            model: Some("claude-opus-5-5"),
        }
    }

    fn existing(previous: &Preview) -> Input<'_> {
        Input {
            candidate_id: USER,
            desktop: Some(&previous.desktop),
            developer: Some(&previous.developer),
            metadata: Some(&previous.metadata),
            owner: Some(&previous.owner),
            gateway: Some((&previous.profile_id, &previous.gateway)),
            ..blank()
        }
    }

    #[test]
    fn isolates_user_profiles_and_sensitive_fields() {
        let entry = json!({ "id": USER, "name": "星芒 AI", "custom": 17 });
        let metadata = json!({ "entries": [entry], "appliedId": USER, "extra": true }).to_string();
        let input = Input {
            desktop: Some(r#"{"deploymentMode":"1p","mcpServers":{"example":{"port":99}}}"#),
            developer: Some(r#"{"allowDevTools":false,"theme":"dark"}"#),
            metadata: Some(&metadata),
            ..blank()
        };
        let result = prepare(input, &relay()).unwrap();
        assert_eq!(result.profile_id, ID);
        let meta = parse_json(&result.metadata).unwrap();
        assert_eq!(
            meta["entries"],
            json!([entry, {"id": ID, "name": "星芒 AI"}])
        );
        assert_eq!(meta["extra"], json!(true));
        assert_eq!(meta["appliedId"], ID);
        let desktop = parse_json(&result.desktop).unwrap();
        assert_eq!(desktop["mcpServers"]["example"]["port"], 99);
        assert_eq!(desktop["deploymentMode"], "3p");
        assert_eq!(
            parse_json(&result.developer).unwrap(),
            json!({"allowDevTools":false,"theme":"dark"})
        );
        let gateway = parse_json(&result.gateway).unwrap();
        assert_eq!(gateway["inferenceModels"], json!(["claude-opus-5-5"]));
        assert_eq!(gateway["inferenceGatewayApiKey"], relay().key);
        assert_eq!(gateway["inferenceGatewayBaseUrl"], relay().base_url);
        assert_eq!(gateway["inferenceGatewayAuthScheme"], "bearer");
        for text in [
            &result.owner,
            &result.metadata,
            &result.desktop,
            &result.developer,
        ] {
            assert!(!text.contains(relay().key));
        }
    }

    #[test]
    fn reuses_only_the_marked_profile_and_keeps_custom_settings() {
        let first = prepare(blank(), &relay()).unwrap();
        let same = prepare(existing(&first), &relay()).unwrap();
        assert!(same.gateway.as_str() == first.gateway.as_str());
        assert!(same.metadata.as_str() == first.metadata.as_str());
        let mut gateway = parse_json(&first.gateway).unwrap();
        gateway["custom"] = json!({"keep": true});
        gateway["bootstrapUrl"] = json!("unused");
        gateway["inferenceOAuthHelper"] = json!("unused");
        let raw = gateway.to_string();
        let input = Input {
            gateway: Some((ID, &raw)),
            checked_models: &["gpt-6", "claude-opus-5-5", "claude-haiku-4-5"],
            ..existing(&first)
        };
        let next = Relay {
            base_url: "https://xm-direct.solov.cc",
            key: "sk-other-fixture",
            ..relay()
        };
        let result = prepare(input, &next).unwrap();
        assert_eq!(result.profile_id, ID);
        assert_eq!(
            previous_model(Some(&result.gateway)).unwrap().as_deref(),
            next.model
        );
        let gateway = parse_json(&result.gateway).unwrap();
        assert_eq!(gateway["custom"]["keep"], json!(true));
        assert!(
            gateway.get("bootstrapUrl").is_none() && gateway.get("inferenceOAuthHelper").is_none()
        );
        assert_eq!(gateway["inferenceGatewayBaseUrl"], next.base_url);
        assert_eq!(gateway["inferenceGatewayApiKey"], next.key);
        assert_eq!(
            gateway["inferenceModels"],
            json!([{"name":"claude-opus-5-5"},{"name":"claude-haiku-4-5"}])
        );
        assert!(!result.gateway.contains(relay().key));
    }

    #[test]
    fn rejects_ambiguous_or_foreign_targets() {
        let first = prepare(blank(), &relay()).unwrap();
        let reject = |input: Input<'_>| assert!(prepare(input, &relay()).is_err());
        for candidate_id in ["../unsafe", CC_SWITCH] {
            let mut input = blank();
            input.candidate_id = candidate_id;
            reject(input);
        }
        let mut fresh = blank();
        fresh.metadata = Some(&first.metadata);
        reject(fresh);
        let mut conflict = blank();
        conflict.gateway = Some((ID, "{}"));
        reject(conflict);
        let mut moved = existing(&first);
        moved.profile_directory = "other";
        reject(moved);
        let mut orphan = existing(&first);
        orphan.metadata = None;
        reject(orphan);
        for gateway in [
            None,
            Some((USER, "{}")),
            Some((ID, r#"{"inferenceProvider":"other"}"#)),
        ] {
            let mut input = existing(&first);
            input.gateway = gateway;
            reject(input);
        }
        for meta in [
            json!({"entries":[{"id":CC_SWITCH,"name":"other"}],"appliedId":CC_SWITCH}),
            json!({"entries":[{"id":USER,"name":"A"},{"id":USER.to_uppercase(),"name":"B"}]}),
            json!({"entries":[],"hybridPointer":{"id":USER}}),
            json!({"entries":[],"appliedId":USER}),
            json!({"entries":[{"id":"../private","name":"A"}]}),
        ] {
            let raw = meta.to_string();
            let mut input = blank();
            input.metadata = Some(&raw);
            reject(input);
        }
    }

    #[test]
    fn policy_rejects_unknown_and_enforced_settings() {
        for policy in [
            None,
            Some(&["inferenceProvider"][..]),
            Some(&["egressProxyCredentials"][..]),
        ] {
            assert!(prepare(Input { policy, ..blank() }, &relay()).is_err());
        }
        let policy = Some(&["disableAutoUpdates", "egressProxyUrl"][..]);
        assert!(prepare(Input { policy, ..blank() }, &relay()).is_ok());
    }

    #[test]
    fn rejects_bad_inputs_without_echoing_them() {
        let invalid = r#"{"nested":{"sk-example":true,"\u0073k-example":false}}"#;
        let huge = " ".repeat(MAX_BYTES + 1);
        for text in [invalid, &huge, "null", "[]", "{"] {
            let mut input = blank();
            input.developer = Some(text);
            let Err(error) = prepare(input, &relay()) else {
                panic!("invalid JSON was accepted");
            };
            assert!(!error.contains("sk-example"));
        }
        let mut target = relay();
        target.key = "sk-***";
        assert!(prepare(blank(), &target).is_err());
        for model in [None, Some("gpt-6")] {
            assert!(prepare(blank(), &Relay { model, ..relay() }).is_err());
        }
        for base_url in ["https://xm.solov.cc.example", "https://xm.solov.cc/v1"] {
            let mut target = relay();
            target.base_url = base_url;
            assert!(prepare(blank(), &target).is_err());
        }
    }
}
