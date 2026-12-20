//! Self-contained synthetic responses. This transport has no reference to
//! the HTTPS implementation, the network or the filesystem.
use super::{Legal, transport::*};
use xingmang_account_core::{Failure, Realm};

pub(super) struct Offline;

const HISTORY: &str = r#"{"id":71,"username":"归航计划","email":"preview@example.test","status":"active","balance":12.5}"#;

impl Exchange for Offline {
    fn deepseek_models(&self, key: &str) -> Result<Response, Failure> {
        // Synthetic demo only. No real platform key can appear to have been
        // authenticated by the offline client.
        if key != format!("sk-{}", "trial-only-".repeat(3)) {
            return Err(Failure::Offline);
        }
        Ok(Response {
            status: 200,
            body: Body::new(
                br#"{"data":[{"id":"deepseek-flash"},{"id":"deepseek-v4-pro"}]}"#.to_vec(),
            ),
        })
    }
    fn send(&self, route: Route, call: Call<'_>) -> Result<Response, Failure> {
        use Realm::*;
        let user = super::reports::sample_profile();
        let body=match (route.realm,call) {
            // The bundled sign-up uses a username. A fresh form uses the
            // sample email to exercise the separate factor screen.
            (Xingmang,Call::Login(ref data)) if data.windows(b"\"username\":\"preview\"".len()).any(|s|s==b"\"username\":\"preview\"")=>
                format!(r#"{{"success":true,"data":{{"access_token":"local-example","user":{user}}}}}"#),
            (Xingmang,Call::Login(_))=>r#"{"success":true,"data":{"require_2fa":true,"flow_token":"offline-only"}}"#.to_owned(),
            (Xingmang,Call::Verify(_))=>format!(r#"{{"success":true,"data":{{"access_token":"local-example","user":{user}}}}}"#),
            (Xingmang,Call::User(_))=>format!(r#"{{"success":true,"data":{user}}}"#),
            (Legacy,Call::Login(_))=>format!(r#"{{"code":0,"data":{{"access_token":"example-legacy","token_type":"Bearer","user":{HISTORY}}}}}"#),
            (Legacy,Call::User(_))=>format!(r#"{{"code":0,"data":{HISTORY}}}"#),
            (_,Call::Tool(auth,op)) if auth.account.user_id()==71=>tool_reply(route.realm,op)?,
            (_,Call::Models(owner,key)) if owner==route.realm=>sample_models(owner,key)?,
            (_,Call::Report(_,kind))=>super::reports::sample(kind,route.realm)?,
            (Xingmang,Call::Status)=>r#"{"success":true,"data":{"quota_per_unit":500000,"register_enabled":true,"password_register_enabled":true,"email_verification":true}}"#.to_owned(),
            (Xingmang,Call::Legal(kind))=>{
                let message=match kind {
                    Legal::Terms=>"用户协议阅读练习。此处仅演示查看说明和返回表单。使用示例账号不会申请真实账号、订购服务或接受正式协议。",
                    Legal::Privacy=>"隐私政策阅读练习。当前页面使用本地示例，不读取已安装客户端的账号，也不会向外发送邮箱、密码或验证码。正式政策以服务端提供的完整文档为准。",
                };
                serde_json::json!({"success":true,"data":message}).to_string()
            }
            (Xingmang,Call::Logout(_)|Call::Mail(_)|Call::Register(_))=>r#"{"success":true}"#.to_owned(),
            _=>return Err(Failure::WrongRealm),
        };
        Ok(Response {
            status: 200,
            body: Body::new(body.into_bytes()),
        })
    }
}

// Deterministic managed keys are different on the two sites. The synthetic
// account always owns one key per supported CLI, so no mutation is required.
fn tool_reply(site: Realm, op: crate::provision::Op) -> Result<String, Failure> {
    use crate::provision::Op;
    use serde_json::{Value, json};
    use xingmang_cli_config::groups::managed_cli_profile;
    use xingmang_install_core::Tool::*;
    let legacy = site == Realm::Legacy;
    let mut current = serde_json::Map::new();
    let mut groups = vec![];
    let mut entries = vec![];
    for (n, (tool, platform)) in [
        (Claude, "anthropic"),
        (Codex, "openai"),
        (Grok, "grok"),
        (AntigravityCli, "gemini"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = 100 + n as u64;
        let profile = managed_cli_profile(tool, site).ok_or(Failure::WrongRealm)?;
        current.insert(profile.group.to_owned(), json!({"ratio":1}));
        groups.push(json!({"id":id,"name":profile.group,"status":"active","platform":platform}));
        entries.push(if legacy{
            json!({"id":id,"user_id":71,"group_id":id,"name":profile.key_name,"status":"active",
                "quota":0,"quota_used":0,"expires_at":null})
        }else{
            json!({"id":id,"user_id":71,"group":profile.group,"name":profile.key_name,"status":1,
                "unlimited_quota":true,"expired_time":-1,"model_limits_enabled":false,"allow_ips":null})
        });
    }
    for (index, entry) in entries.iter_mut().enumerate() {
        entry["key"] = json!(format!("****0{}", 100 + index));
    }
    let data = match op {
        Op::Groups if legacy => Value::Array(groups),
        Op::Groups => Value::Object(current),
        Op::Page(1) => json!({"items":entries,"page":1,"page_size":100,"total":entries.len()}),
        Op::Detail(id @ 100..=103) => {
            let mut selected = entries.swap_remove((id - 100) as usize);
            selected["key"] = json!(format!(
                "sample-{}-local-{id}",
                if legacy { "old" } else { "xm" }
            ));
            selected
        }
        _ => return Err(Failure::Offline),
    };
    Ok(if legacy {
        json!({"code":0,"data":data})
    } else {
        json!({"success":true,"data":data})
    }
    .to_string())
}

fn sample_models(site: Realm, key: &str) -> Result<String, Failure> {
    let prefix = if site == Realm::Legacy {
        "sample-old-local-"
    } else {
        "sk-sample-xm-local-"
    };
    if key == "preview-manual" {
        return Ok(serde_json::json!({"data":["claude-opus-5-5","claude-sonnet-5","gpt-6.3-astra","gpt-6-astra","grok-4.6","gemini-4-neon","gemini-4-hydrogen"]}).to_string());
    }
    let ids = match key.strip_prefix(prefix) {
        Some("100") => vec!["claude-opus-5-5", "claude-sonnet-5"],
        Some("101") => vec!["gpt-6.3-astra", "gpt-6-astra"],
        Some("102") => vec!["grok-4.6"],
        Some("103") => vec!["gemini-4-neon", "gemini-4-hydrogen", "gemini-3-pro-image"],
        _ => return Err(Failure::Restricted),
    };
    Ok(serde_json::json!({"data":ids}).to_string())
}
