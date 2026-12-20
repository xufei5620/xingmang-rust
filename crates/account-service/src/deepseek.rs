//! An explicitly selected Codex source. No relay line or user identity travels
//! with this request. The caller receives only known model IDs or a fixed error.
use crate::{Client, transport::Response};
use std::path::Path;
use xingmang_cli_config::{Prepared, Summary, deepseek};

const LIMIT: usize = 256 * 1024;
const UNAVAILABLE: &str = "无法连接 DeepSeek 服务，请检查网络连接后重试。";
const INVALID: &str = "DeepSeek 密钥无效，请前往 DeepSeek 开放平台核对后重新输入。";
const BALANCE: &str = "DeepSeek 账户余额不足，请前往 DeepSeek 开放平台充值。";
const CHANGED: &str = "账号已变化，已保留原配置。";
type Result<T> = std::result::Result<T, &'static str>;

fn models(response: Response) -> Result<Vec<&'static str>> {
    match response.status {
        401 | 403 => return Err(INVALID),
        402 => return Err(BALANCE),
        200..=299 if response.body.len() <= LIMIT => (),
        _ => return Err(UNAVAILABLE),
    }
    let reply: serde_json::Value =
        serde_json::from_slice(&response.body).map_err(|_| UNAVAILABLE)?;
    let mut ids = Vec::new();
    for item in reply
        .get("data")
        .and_then(|v| v.as_array())
        .ok_or(UNAVAILABLE)?
    {
        let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        if let Some(label) = deepseek::MODELS.into_iter().find(|s| *s == id)
            && !ids.contains(&label)
        {
            ids.push(label);
        }
    }
    Ok(ids)
}

impl Client {
    fn check_platform_input(&self, input: &str) -> Result<Vec<&'static str>> {
        models(self.wire.deepseek_models(input).map_err(|_| UNAVAILABLE)?)
    }
    pub fn check_deepseek(&self, base: &Path, input: &str) -> Result<Vec<&'static str>> {
        deepseek::verify_input(base, input, |key| self.check_platform_input(key))
    }
    /// Check again immediately before the write, even after a successful
    /// explicit check. The existing settings are compared under the store lock.
    pub fn save_deepseek(&self, plan: Prepared, current: impl Fn() -> bool) -> Result<Summary> {
        if !current() {
            return Err(CHANGED);
        }
        deepseek::verify_target(&plan, |key| self.check_platform_input(key))?;
        if !current() {
            return Err(CHANGED);
        }
        plan.apply()
    }
}

#[cfg(feature = "https")]
pub(crate) fn request(key: &str) -> std::result::Result<Response, crate::Failure> {
    use crate::{
        Failure,
        transport::{bounded, network},
    };
    use reqwest::{blocking::Client as Http, header::ACCEPT, redirect::Policy};
    use std::time::{Duration, Instant};
    let timeout = Duration::from_secs(10);
    let deadline = Instant::now() + timeout;
    let client = Http::builder()
        .https_only(true)
        .no_proxy()
        .redirect(Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
        .build()
        .map_err(network)?;
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .ok_or(Failure::Timeout)?;
    let response = client
        .get(deepseek::MODELS_URL)
        .timeout(remaining)
        .header(ACCEPT, "application/json")
        .bearer_auth(key)
        .send()
        .map_err(network)?;
    if response.url().as_str() != deepseek::MODELS_URL {
        return Err(Failure::Network);
    }
    let status = response.status().as_u16();
    let body = if response.status().is_success() {
        if response.content_length().is_some_and(|n| n > LIMIT as u64) {
            return Err(Failure::Network);
        }
        bounded(response, LIMIT, deadline)?
    } else {
        crate::Body::new(Vec::new())
    };
    Ok(Response { status, body })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Body, Call, Exchange, Failure, Route};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tempfile::tempdir;
    use xingmang_account_core::Realm;
    use xingmang_route_policy::Line;

    const LIST: &str = r#"{"data":[0,{"id":"deepseek-v4-pro"},{"id":"extra"},{"id":"deepseek-v4-pro"},{"id":"deepseek-flash"}]}"#;
    fn reply(status: u16, data: &str) -> Response {
        Response {
            status,
            body: Body::new(data.as_bytes().to_vec()),
        }
    }
    #[test]
    fn handles_status_and_boundaries_without_copying_server_error_text() {
        for (status, msg) in [
            (401, INVALID),
            (403, INVALID),
            (402, BALANCE),
            (429, UNAVAILABLE),
            (302, UNAVAILABLE),
            (503, UNAVAILABLE),
        ] {
            assert_eq!(models(reply(status, "private response")), Err(msg));
        }
        assert_eq!(
            models(reply(200, LIST)),
            Ok(vec!["deepseek-v4-pro", "deepseek-flash"])
        );
        assert_eq!(models(reply(200, r#"{"data":[]}"#)), Ok(vec![]));
        for input in ["{}", r#"{"data":true}"#, "html", ""] {
            assert_eq!(models(reply(200, input)), Err(UNAVAILABLE));
        }
        let mut exact = LIST.to_owned();
        exact.push_str(&" ".repeat(LIMIT - LIST.len()));
        assert!(models(reply(200, &exact)).is_ok());
        assert_eq!(models(reply(200, &(exact + " "))), Err(UNAVAILABLE));
    }

    struct Fake {
        count: AtomicUsize,
        status: AtomicUsize,
    }
    const INPUT: &str = "sk-trial-only-trial-only";
    impl Exchange for Fake {
        fn send(&self, _: Route, _: Call<'_>) -> std::result::Result<Response, Failure> {
            panic!("platform check must not use a relay route")
        }
        fn deepseek_models(&self, key: &str) -> std::result::Result<Response, Failure> {
            assert!(key == INPUT);
            self.count.fetch_add(1, Ordering::Relaxed);
            Ok(reply(self.status.load(Ordering::Relaxed) as u16, LIST))
        }
    }
    fn setup() -> (Client, Arc<Fake>) {
        let wire = Arc::new(Fake {
            count: AtomicUsize::new(0),
            status: AtomicUsize::new(200),
        });
        (
            Client {
                route: Route {
                    realm: Realm::Xingmang,
                    line: Line::Direct,
                },
                wire: wire.clone(),
            },
            wire,
        )
    }
    #[test]
    fn independent_check_is_read_only_and_save_asks_again() {
        let root = tempdir().unwrap();
        let base = root.path();
        let (client, wire) = setup();
        assert_eq!(
            client
                .check_deepseek(base, &format!("  {INPUT}  "))
                .unwrap()
                .len(),
            2
        );
        assert_eq!(base.read_dir().unwrap().count(), 0);
        assert!(client.check_deepseek(base, "").is_err());
        let plan = || deepseek::prepare(base, INPUT, None).unwrap();
        wire.status.store(402, Ordering::Relaxed);
        assert_eq!(client.save_deepseek(plan(), || true), Err(BALANCE));
        assert_eq!(deepseek::inspect(base), Ok(None));
        wire.status.store(200, Ordering::Relaxed);
        assert_eq!(
            client.save_deepseek(plan(), || wire.count.load(Ordering::Relaxed) < 3),
            Err(CHANGED)
        );
        assert_eq!(deepseek::inspect(base), Ok(None));
        assert!(client.save_deepseek(plan(), || true).unwrap().has_auth);
        assert!(client.check_deepseek(base, "").is_ok());
        assert_eq!(wire.count.load(Ordering::Relaxed), 5);
    }
    #[test]
    fn never_use_a_relay_plan_or_reuse_a_relay_key_for_the_direct_platform() {
        let dir = tempdir().unwrap();
        let base = dir.path();
        let (client, wire) = setup();
        let plan = || {
            xingmang_cli_config::prepare(
                base,
                xingmang_cli_config::Destination::from(xingmang_install_core::Tool::Codex),
                Realm::Xingmang,
                Line::Direct,
                INPUT,
                None,
            )
            .unwrap()
        };
        assert!(client.save_deepseek(plan(), || true).is_err());
        let stale = deepseek::prepare(base, INPUT, None).unwrap();
        plan().apply().unwrap();
        assert!(client.check_deepseek(base, "").is_err());
        assert!(client.save_deepseek(stale, || true).is_err());
        assert_eq!(wire.count.load(Ordering::Relaxed), 0);
    }
}
