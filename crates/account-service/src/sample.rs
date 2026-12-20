//! Self-contained synthetic responses. This transport has no reference to
//! the HTTPS implementation, the network or the filesystem.
use super::{Legal, transport::*};
use xingmang_account_core::{Failure, Realm};

pub(super) struct Offline;

const HISTORY: &str = r#"{"id":71,"username":"归航计划","email":"preview@example.test","status":"active","balance":12.5}"#;

impl Exchange for Offline {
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
