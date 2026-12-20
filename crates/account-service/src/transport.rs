//! Fixed operations only. None of the destinations, paths or headers come
//! from a project, a CLI configuration or a server-supplied URL.
use super::{Bearer, Legal, provision::Op, reports::ReportKind};
use std::borrow::Cow;
use xingmang_account_core::{Failure, Realm};
use xingmang_route_policy::Line;
use zeroize::Zeroizing;

#[derive(Clone, Copy)]
pub(super) struct Route {
    pub realm: Realm,
    pub line: Line,
}

impl Route {
    pub(super) fn host(self) -> &'static str {
        match (self.realm, self.line) {
            (Realm::Xingmang, Line::Primary) => "xm.solov.cc",
            (Realm::Xingmang, Line::Direct) => "xm-direct.solov.cc",
            (Realm::Legacy, Line::Primary) => "api.solov.cc",
            (Realm::Legacy, Line::Direct) => "api-direct.solov.cc",
        }
    }
}

pub(super) type Body = Zeroizing<Vec<u8>>;

pub(super) enum Call<'a> {
    Login(Body),
    Verify(Body),
    User(&'a Bearer),
    Report(&'a Bearer, ReportKind),
    Logout(&'a Bearer),
    Legal(Legal),
    Status,
    Mail(&'a str),
    Register(Body),
    Tool(&'a Bearer, Op),
    /// API key for the model directory only. Never substitute an account login.
    Models(Realm, &'a str),
}

impl Call<'_> {
    // Each route is a short, closed allowlist. A route for the other package
    // must be rejected even when the client's public method already checked.
    pub(super) fn path(&self, realm: Realm) -> Result<Cow<'static, str>, Failure> {
        use Realm::*;
        if let Self::User(auth) | Self::Logout(auth) | Self::Report(auth, _) | Self::Tool(auth, _) =
            self
            && auth.account.realm() != realm
        {
            return Err(Failure::WrongRealm);
        }
        Ok(Cow::Borrowed(match (realm, self) {
            (_, Self::Tool(_, op)) => return op.path(realm),
            (_, Self::Models(owner, _)) if *owner == realm => "/v1/models",
            (_, Self::Models(..)) => return Err(Failure::WrongRealm),
            (_, Self::Report(_, kind)) => kind.path(realm)?,
            (Xingmang, Self::Login(_)) => "/api/user/login",
            (Xingmang, Self::Verify(_)) => "/api/user/login/2fa",
            (Xingmang, Self::User(_)) => "/api/user/self",
            (Xingmang, Self::Logout(_)) => "/api/user/auth/logout",
            (Xingmang, Self::Status) => "/api/status",
            (Xingmang, Self::Mail(_)) => "/api/verification",
            (Xingmang, Self::Register(_)) => "/api/user/register",
            (Xingmang, Self::Legal(Legal::Terms)) => "/api/user-agreement",
            (Xingmang, Self::Legal(Legal::Privacy)) => "/api/privacy-policy",
            (Legacy, Self::Login(_)) => "/api/v1/auth/login",
            (Legacy, Self::User(_)) => "/api/v1/auth/me",
            (Legacy, _) => return Err(Failure::WrongRealm),
        }))
    }

    pub(super) fn limit(&self) -> usize {
        if matches!(self, Self::Logout(_)) {
            16 * 1024
        } else {
            512 * 1024
        }
    }

    pub(super) fn validate(&self, route: Route) -> Result<(), Failure> {
        self.path(route.realm)?;
        if matches!(self, Self::Legal(_)) && route.line != Line::Primary {
            return Err(Failure::WrongRealm);
        }
        match self {
            Self::Login(b) | Self::Verify(b) | Self::Register(b)
                if b.is_empty() || b.len() > 64 * 1024 =>
            {
                Err(Failure::InvalidIdentifier)
            }
            Self::Mail(v) if v.len() > 320 || v.chars().any(char::is_control) => {
                Err(Failure::InvalidEmail)
            }
            Self::Models(_, v)
                if !(8..=4096).contains(&v.len())
                    || v.contains('*')
                    || v.contains("...")
                    || !v.bytes().all(|b| b.is_ascii_graphic()) =>
            {
                Err(Failure::InvalidIdentifier)
            }
            Self::User(v) | Self::Logout(v) | Self::Report(v, _) | Self::Tool(v, _)
                if v.token.is_empty()
                    || v.token.len() > 8192
                    || !v.token.bytes().all(|b| b.is_ascii_graphic()) =>
            {
                Err(Failure::SessionLost)
            }
            _ => Ok(()),
        }
    }
}

pub(super) struct Response {
    pub status: u16,
    pub body: Body,
}

pub(super) trait Exchange: Send + Sync {
    fn online(&self) -> bool {
        false
    }
    fn deepseek_models(&self, _key: &str) -> Result<Response, Failure> {
        Err(Failure::Offline)
    }
    fn ticket(&self, _auth: &Bearer, _key: &str) -> Result<crate::installation::Answer, Failure> {
        Err(Failure::Offline)
    }
    fn send(&self, route: Route, call: Call<'_>) -> Result<Response, Failure>;
}

#[cfg(feature = "https")]
pub(super) struct Https;

#[cfg(feature = "https")]
pub(crate) use tls::{bounded, network};

#[cfg(feature = "https")]
mod tls {
    use super::*;
    use reqwest::{
        Url,
        blocking::{Body as HttpBody, Client},
        header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue},
    };
    use std::{
        io::{self, Read},
        time::{Duration, Instant},
    };

    pub(super) fn destination(route: Route, call: &Call<'_>) -> Result<Url, Failure> {
        call.validate(route)?;
        let path = call.path(route.realm)?;
        let mut url =
            Url::parse(&format!("https://{}{path}", route.host())).map_err(|_| Failure::Network)?;
        let pairs = match call {
            Call::Mail(email) => vec![("email", (*email).to_owned())],
            Call::Report(_, kind) => kind.pairs(),
            Call::Tool(_, op) => op.query(route.realm),
            _ => Vec::new(),
        };
        if !pairs.is_empty() {
            url.query_pairs_mut()
                .extend_pairs(pairs.iter().map(|(name, value)| (*name, value.as_str())));
        }
        if url.scheme() != "https"
            || url.host_str() != Some(route.host())
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.path() != path
            || (url.query().is_none() != pairs.is_empty())
            || url.as_str().len() > 8192
        {
            return Err(Failure::Network);
        }
        Ok(url)
    }

    // Retain the serialised body only for the lifetime of the request.
    struct Upload {
        body: Body,
        offset: usize,
    }

    impl Read for Upload {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = (&self.body[self.offset..]).read(buf)?;
            self.offset += n;
            Ok(n)
        }
    }

    pub(crate) fn network(err: reqwest::Error) -> Failure {
        if err.is_timeout() {
            Failure::Timeout
        } else {
            Failure::Network
        }
    }

    pub(crate) fn bounded(
        mut reader: impl Read,
        limit: usize,
        deadline: Instant,
    ) -> Result<Body, Failure> {
        let mut data = Body::new(Vec::new());
        let mut block = Zeroizing::new([0u8; 8192]);
        loop {
            if Instant::now() >= deadline {
                return Err(Failure::Timeout);
            }
            let n = reader.read(block.as_mut()).map_err(|e| {
                if e.kind() == io::ErrorKind::TimedOut {
                    Failure::Timeout
                } else {
                    Failure::Network
                }
            })?;
            if Instant::now() >= deadline {
                return Err(Failure::Timeout);
            }
            if n == 0 {
                return Ok(data);
            }
            if n > limit.saturating_sub(data.len()) {
                return Err(Failure::Network);
            }
            data.extend_from_slice(&block[..n]);
        }
    }

    impl Exchange for Https {
        fn online(&self) -> bool {
            true
        }
        fn deepseek_models(&self, key: &str) -> Result<Response, Failure> {
            crate::deepseek::request(key)
        }
        fn ticket(&self, auth: &Bearer, key: &str) -> Result<crate::installation::Answer, Failure> {
            Self::download_ticket(auth, key)
        }
        fn send(&self, route: Route, call: Call<'_>) -> Result<Response, Failure> {
            let url = destination(route, &call)?;
            let limit = call.limit();
            let timeout = Duration::from_secs(if matches!(call, Call::Logout(_)) {
                3
            } else {
                10
            });
            let deadline = Instant::now() + timeout;
            // No cookie jar, implicit proxy, alternate line, or retry of a mutation.
            let client = Client::builder()
                .https_only(true)
                .no_proxy()
                .referer(false)
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .timeout(timeout)
                .connect_timeout(timeout.min(Duration::from_secs(5)))
                .build()
                .map_err(network)?;
            let method = match &call {
                Call::Tool(_, op) => op.method(route.realm),
                Call::User(_)
                | Call::Legal(_)
                | Call::Mail(_)
                | Call::Status
                | Call::Report(..)
                | Call::Models(..) => reqwest::Method::GET,
                _ => reqwest::Method::POST,
            };
            let mut request = client
                .request(method, url)
                .header(ACCEPT, "application/json")
                .header(reqwest::header::CACHE_CONTROL, "no-store");
            let credentials = match &call {
                Call::User(auth)
                | Call::Logout(auth)
                | Call::Report(auth, _)
                | Call::Tool(auth, _) => {
                    if route.realm == Realm::Xingmang {
                        request =
                            request.header("New-Api-User", auth.account.user_id().to_string());
                    }
                    Some(auth.token.as_str())
                }
                Call::Models(_, key) => Some(*key),
                _ => None,
            };
            if let Some(value) = credentials {
                let secret = Zeroizing::new(format!("Bearer {value}"));
                let mut h =
                    HeaderValue::from_bytes(secret.as_bytes()).map_err(|_| Failure::SessionLost)?;
                h.set_sensitive(true);
                request = request.header(AUTHORIZATION, h);
            }
            let upload = match call {
                Call::Login(body) | Call::Verify(body) | Call::Register(body) => Some(body),
                Call::Tool(_, op) => op.body(),
                _ => None,
            };
            if let Some(body) = upload {
                let len = body.len() as u64;
                request = request
                    .header(CONTENT_TYPE, "application/json")
                    .body(HttpBody::sized(Upload { body, offset: 0 }, len));
            }
            let time_left = deadline
                .checked_duration_since(Instant::now())
                .ok_or(Failure::Timeout)?;
            let response = request.timeout(time_left).send().map_err(network)?;
            if response.status().is_redirection()
                || response.content_length().is_some_and(|n| n > limit as u64)
            {
                return Err(Failure::Network);
            }
            let status = response.status().as_u16();
            let body = bounded(response, limit, deadline)?;
            Ok(Response { status, body })
        }
    }

    #[test]
    fn address_remains_a_single_query_value_on_an_exact_https_origin() {
        let email = "a+b&x=?#@example.test";
        for line in [Line::Direct, Line::Primary] {
            let route = Route {
                realm: Realm::Xingmang,
                line,
            };
            let url = destination(route, &Call::Mail(email)).unwrap();
            assert_eq!(url.host_str(), Some(route.host()));
            assert_eq!(url.path(), "/api/verification");
            assert_eq!(
                url.query_pairs().collect::<Vec<_>>(),
                [("email".into(), email.into())]
            );
            assert!(url.fragment().is_none());
            assert!(
                destination(
                    Route {
                        realm: Realm::Legacy,
                        line
                    },
                    &Call::Mail(email)
                )
                .is_err()
            );
        }
    }

    #[test]
    fn limit_also_applies_without_content_length() {
        let later = Instant::now() + Duration::from_secs(5);
        assert_eq!(bounded(&b"body"[..], 4, later).unwrap().len(), 4);
        assert!(matches!(
            bounded(&b"extra"[..], 4, later),
            Err(Failure::Network)
        ));
        assert!(matches!(
            bounded(&b""[..], 4, Instant::now()),
            Err(Failure::Timeout)
        ));
    }
}
