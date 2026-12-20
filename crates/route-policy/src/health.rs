use serde_json::Value;

/// Transport requirements for a public health probe, never an account request.
pub const PROBE_TIMEOUT_MS: u64 = 10_000;
pub const PROBE_BODY_LIMIT: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaType {
    Json,
    Html,
    Other,
}

impl MediaType {
    pub fn classify(content_type: &str) -> Self {
        let mime = content_type
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match mime.as_str() {
            "text/html" | "application/xhtml+xml" => Self::Html,
            "application/json" => Self::Json,
            value
                if value
                    .strip_prefix("application/")
                    .and_then(|subtype| subtype.strip_suffix("+json"))
                    .is_some_and(|prefix| {
                        !prefix.is_empty()
                            && prefix
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
                    }) =>
            {
                Self::Json
            }
            _ => Self::Other,
        }
    }
}

/// Only issue a probe if this describes the actual host transport.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProbeTransport {
    pub https: bool,
    pub sends_credentials: bool,
    pub follows_redirects: bool,
}

impl ProbeTransport {
    pub const ANONYMOUS_HTTPS: Self = Self {
        https: true,
        sends_credentials: false,
        follows_redirects: false,
    };

    pub fn allowed(self) -> bool {
        self == Self::ANONYMOUS_HTTPS
    }

    /// The host must cap the read before buffering it, and reject opaque or
    /// followed redirects even if an intermediary changed the final status.
    pub fn evaluate(self, status: u16, redirected: bool, media: MediaType, body: &[u8]) -> Health {
        if self.allowed()
            && status == 200
            && !redirected
            && media == MediaType::Json
            && body.len() <= PROBE_BODY_LIMIT
            && matches!(
                serde_json::from_slice(body),
                Ok(Value::Object(_) | Value::Array(_))
            )
        {
            Health::Up
        } else {
            Health::Down
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Health {
    Up,
    Down,
    /// A move between networks, a disconnect or suspended network I/O.
    Uncertain,
}
