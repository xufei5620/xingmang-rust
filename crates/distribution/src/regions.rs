//! Automatic order probes only on an explicit network install. Keep the
//! region for ten minutes. Never retain/log an IP or the raw response.
use crate::transfer::metadata;
use std::{
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Auto,
    MirrorFirst,
    OfficialFirst,
}
impl Order {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动判断",
            Self::MirrorFirst => "国内镜像",
            Self::OfficialFirst => "官方源",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::MirrorFirst,
            Self::MirrorFirst => Self::OfficialFirst,
            Self::OfficialFirst => Self::Auto,
        }
    }
}

const PROBES: [(&str, usize); 4] = [
    ("https://www.cloudflare.com/cdn-cgi/trace", 32 * 1024),
    ("https://myip.ipip.net/", 256),
    ("https://ipapi.co/json/", 8 * 1024),
    ("https://ipinfo.io/json", 8 * 1024),
];
const BUDGET: Duration = Duration::from_millis(2500);
const TTL: Duration = Duration::from_secs(600);
static REGION: Mutex<Option<(Instant, Order)>> = Mutex::new(None);

fn country(value: &str) -> Option<Order> {
    let code = value.trim();
    if code.len() != 2 || !code.bytes().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(if code.eq_ignore_ascii_case("CN") {
        Order::MirrorFirst
    } else {
        Order::OfficialFirst
    })
}

fn parse(index: usize, input: &[u8]) -> Option<(Order, bool)> {
    let body = std::str::from_utf8(input).ok()?.trim();
    match index {
        0 => {
            let field = |prefix: &str| {
                body.lines()
                    .find_map(|line| line.trim().strip_prefix(prefix))
            };
            let order = country(field("loc=")?)?;
            Some((
                order,
                field("ip=").is_some_and(|ip| ip.parse::<IpAddr>().is_ok()),
            ))
        }
        1 => {
            let text = body.to_ascii_lowercase();
            let ip = text
                .split_once("ip")?
                .1
                .trim_start()
                .strip_prefix([':', '：'])?
                .split_whitespace()
                .next()?;
            ip.parse::<IpAddr>().ok()?;
            let order = if text.contains("中国") || text.contains("china") {
                Order::MirrorFirst
            } else if [
                "美国",
                "united states",
                "usa",
                "日本",
                "japan",
                "新加坡",
                "singapore",
            ]
            .iter()
            .any(|s| text.contains(s))
            {
                Order::OfficialFirst
            } else {
                return None;
            };
            Some((order, true))
        }
        2 | 3 => {
            #[derive(serde::Deserialize)]
            struct Location<'a> {
                ip: &'a str,
                country_code: Option<&'a str>,
                country: Option<&'a str>,
            }
            let item: Location = serde_json::from_slice(input).ok()?;
            item.ip.trim().parse::<IpAddr>().ok()?;
            Some((country(item.country_code.or(item.country)?)?, true))
        }
        _ => None,
    }
}

async fn probe(index: usize, budget: Duration) -> Option<(Order, bool)> {
    let (url, limit) = PROBES[index];
    let bytes = metadata(url, limit, budget, "text/plain").await.ok()?;
    parse(index, &bytes)
}

async fn detect() -> Order {
    let primary = probe(0, BUDGET).await;
    if let Some((order, true)) = primary {
        return order;
    }
    let start = Instant::now();
    for i in 1..PROBES.len() {
        let Some(left) = BUDGET.checked_sub(start.elapsed()) else {
            break;
        };
        if left < Duration::from_millis(20) {
            break;
        }
        if let Some((order, true)) = probe(i, left).await {
            return order;
        }
    }
    primary.map(|x| x.0).unwrap_or(Order::MirrorFirst)
}

pub(super) async fn resolve(order: Order) -> Order {
    if order != Order::Auto {
        return order;
    }
    if let Some((when, found)) = REGION.lock().ok().and_then(|r| *r)
        && when.elapsed() < TTL
    {
        return found;
    }
    let result = detect().await;
    if let Ok(mut cache) = REGION.lock() {
        *cache = Some((Instant::now(), result));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probes_accept_only_a_country_with_a_valid_address_except_for_partial_trace() {
        assert_eq!(
            parse(0, b"loc=CN\nip=192.0.2.1"),
            Some((Order::MirrorFirst, true))
        );
        assert_eq!(
            parse(0, b"ip=2001:db8::1\nloc=HK"),
            Some((Order::OfficialFirst, true))
        );
        assert_eq!(parse(0, b"loc=jp"), Some((Order::OfficialFirst, false)));
        assert_eq!(parse(0, b"loc=CHN"), None);
        assert_eq!(
            parse(1, "当前 IP：192.0.2.1  来自 中国".as_bytes()),
            Some((Order::MirrorFirst, true))
        );
        assert_eq!(
            parse(1, b"IP: 192.0.2.9  Singapore"),
            Some((Order::OfficialFirst, true))
        );
        assert_eq!(parse(1, b"IP: invalid China"), None);
        assert_eq!(
            parse(2, br#"{"country_code":"US","ip":"192.0.2.6"}"#),
            Some((Order::OfficialFirst, true))
        );
        assert_eq!(
            parse(3, br#"{"country":"CN","ip":"2001:db8::3"}"#),
            Some((Order::MirrorFirst, true))
        );
        assert_eq!(parse(3, br#"{"country":"CN"}"#), None);
    }
    #[test]
    fn explicit_order_does_not_need_a_runtime_or_network() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        for choice in [Order::MirrorFirst, Order::OfficialFirst] {
            assert_eq!(rt.block_on(resolve(choice)), choice);
        }
        assert_eq!(Order::Auto.next().next().next(), Order::Auto);
    }
}
