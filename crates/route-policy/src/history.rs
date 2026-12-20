use crate::{Line, REALMS, Realm, slot};
use serde_json::{Value, json};

const MAX_BYTES: usize = 4096;
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

fn key(realm: Realm) -> &'static str {
    match realm {
        Realm::Xingmang => "solov",
        Realm::Legacy => "solov-api",
    }
}

fn timestamp(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .filter(|v| (1..=MAX_SAFE_INTEGER).contains(v))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChangeReason {
    Startup,
    HealthFailed,
    LineDown,
    Recovered,
    PayloadTooLarge,
}

impl ChangeReason {
    pub fn name(self) -> &'static str {
        match self {
            Self::Startup => "startup",
            Self::HealthFailed => "health-failed",
            Self::LineDown => "line-down",
            Self::Recovered => "recovered",
            Self::PayloadTooLarge => "payload-too-large",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    pub from: Line,
    pub to: Line,
    pub reason: ChangeReason,
    pub trigger: Option<String>,
    pub at: u64,
}

impl Change {
    fn decode(value: &Value) -> Option<Self> {
        let reason = match value["reason"].as_str()? {
            "startup" => ChangeReason::Startup,
            "health-failed" => ChangeReason::HealthFailed,
            "line-down" => ChangeReason::LineDown,
            "recovered" => ChangeReason::Recovered,
            "payload-too-large" => ChangeReason::PayloadTooLarge,
            _ => return None,
        };
        let trigger = value["trigger"]
            .as_str()
            .filter(|text| {
                (1..=64).contains(&text.len())
                    && text
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
            })
            .map(str::to_owned);
        Some(Self {
            from: Line::parse(value["from"].as_str()?)?,
            to: Line::parse(value["to"].as_str()?)?,
            reason,
            trigger,
            at: timestamp(&value["at"])?,
        })
    }

    fn encode(&self) -> Value {
        let mut change = json!({
            "from": self.from.name(), "to": self.to.name(),
            "reason": self.reason.name(), "at": self.at
        });
        if let Some(trigger) = &self.trigger {
            change["trigger"] = json!(trigger);
        }
        change
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Record {
    pub line: Option<Line>,
    pub change: Option<Change>,
    pub hold_start: Option<u64>,
}

impl Record {
    fn decode(root: &Value, realm: Realm) -> Self {
        let site = key(realm);
        let line = root["lines"][site].as_str().and_then(Line::parse);
        let change = Change::decode(&root["changes"][site]);
        // Earlier clients chose Direct first on both sites. Without evidence
        // that Primary failed, that Legacy conclusion must be re-evaluated.
        if realm == Realm::Legacy
            && line == Some(Line::Direct)
            && !matches!(
                change,
                Some(Change {
                    to: Line::Direct,
                    reason: ChangeReason::HealthFailed
                        | ChangeReason::LineDown
                        | ChangeReason::PayloadTooLarge,
                    ..
                })
            )
        {
            return Self::default();
        }
        Self {
            line,
            change,
            hold_start: timestamp(&root["holds"][site]),
        }
    }
}

/// Bounded version-one cache. Reading bad input never changes site preferences.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Conclusions(pub(crate) [Record; 2]);

impl Conclusions {
    pub fn decode(bytes: &[u8]) -> Self {
        if bytes.len() > MAX_BYTES {
            return Self::default();
        }
        let Ok(root) = serde_json::from_slice::<Value>(bytes) else {
            return Self::default();
        };
        if root["version"] != 1 || !root["lines"].is_object() {
            return Self::default();
        }
        Self(REALMS.map(|realm| Record::decode(&root, realm)))
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut root = json!({"version": 1, "lines": {}});
        for realm in REALMS {
            let record = &self.0[slot(realm)];
            let site = key(realm);
            if let Some(line) = record.line {
                root["lines"][site] = json!(line.name());
            }
            if let Some(change) = &record.change
                && (1..=MAX_SAFE_INTEGER).contains(&change.at)
            {
                root["changes"][site] = change.encode();
            }
            if let Some(at) = record.hold_start
                && (1..=MAX_SAFE_INTEGER).contains(&at)
            {
                root["holds"][site] = json!(at);
            }
        }
        let mut bytes = root.to_string().into_bytes();
        bytes.push(b'\n');
        bytes
    }

    pub fn line(&self, realm: Realm) -> Option<Line> {
        self.0[slot(realm)].line
    }

    pub fn last_change(&self, realm: Realm) -> Option<&Change> {
        self.0[slot(realm)].change.as_ref()
    }
}

/// A write lease. Acknowledge it only when the host's write has finished.
#[derive(Debug)]
pub struct Save {
    pub(crate) revision: u64,
    pub snapshot: Conclusions,
}
