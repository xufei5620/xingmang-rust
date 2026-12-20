use crate::{MAX_INPUT_BYTES, MAX_PREVIEW_BYTES, Message, ParseError, Record, Role, Tool, text};
use serde::de::{IgnoredAny, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use std::collections::BTreeSet;
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const MAX_MESSAGES: usize = 250;
const MAX_MESSAGE_BYTES: usize = 24 * 1024;
const MAX_ROWS: usize = 50_000;

#[derive(Default, PartialEq)]
enum Scope {
    #[default]
    Preview,
    Export,
}

/// Parse one UTF-8 JSON object, array of events or JSONL conversation.
/// No path or filename is used to infer a provider. Malformed JSONL rows are
/// skipped with a warning flag if enough of the transcript can still be read.
pub fn parse(bytes: &[u8]) -> Result<Record, ParseError> {
    read(bytes, Scope::Preview)
}

pub(super) fn parse_for_export(bytes: &[u8]) -> Result<Record, ParseError> {
    read(bytes, Scope::Export)
}

fn read(bytes: &[u8], scope: Scope) -> Result<Record, ParseError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(ParseError::TooLarge);
    }
    let source = std::str::from_utf8(bytes).map_err(|_| ParseError::InvalidUtf8)?;
    let source = source.trim_start_matches('\u{feff}').trim();
    let mut reader = Reader {
        scope,
        ..Reader::default()
    };
    if source.starts_with('[') {
        visit_array(source, |raw| reader.row(raw.get()))?;
    } else if source.contains('\n') && serde_json::from_str::<&RawValue>(source).is_ok() {
        reader.row(source);
    } else {
        let mut lines = source
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .peekable();
        while let Some(line) = lines.next() {
            // A broken pretty-printed object can still contain valid-looking
            // nested rows in tool results. A partial last row has no such risk.
            if line.starts_with('{')
                && line.ends_with(['[', '{', ':', ','])
                && lines.peek().is_some()
            {
                return Err(ParseError::InvalidJson);
            }
            reader.row(line);
        }
    }
    reader.finish(source, bytes)
}

// Process arrays one element at a time. A large attachment or a long list of
// small items must not allocate a full serde_json::Value tree.
pub(super) fn visit_array(source: &str, visit: impl FnMut(&RawValue)) -> Result<(), ParseError> {
    struct Array<F>(F);
    impl<'de, F: FnMut(&RawValue)> Visitor<'de> for Array<F> {
        type Value = ();

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("JSON 数组")
        }

        fn visit_seq<A: SeqAccess<'de>>(mut self, mut seq: A) -> Result<(), A::Error> {
            while let Some(item) = seq.next_element::<&RawValue>()? {
                (self.0)(item);
            }
            Ok(())
        }
    }
    let mut de = serde_json::Deserializer::from_str(source);
    de.deserialize_seq(Array(visit))
        .and_then(|()| de.end())
        .map_err(|_| ParseError::InvalidJson)
}

// Keep untrusted nested objects opaque until the tool, event kind and role
// have been checked. In particular, never descend into arbitrary "content".
#[derive(Deserialize)]
struct Event<'a> {
    #[serde(rename = "type")]
    kind: Option<&'a str>,
    role: Option<&'a str>,
    phase: Option<&'a str>,
    channel: Option<&'a str>,
    #[serde(borrow)]
    payload: Option<&'a RawValue>,
    #[serde(borrow)]
    message: Option<&'a RawValue>,
    #[serde(borrow)]
    content: Option<&'a RawValue>,
    #[serde(borrow)]
    timestamp: Option<&'a RawValue>,
    cwd: Option<String>,
    model: Option<String>,
    id: Option<&'a str>,
    uuid: Option<&'a str>,
    #[serde(rename = "sessionId", alias = "session_id")]
    session_id: Option<&'a str>,
    #[serde(rename = "isSidechain", alias = "is_sidechain")]
    sidechain: Option<bool>,
    #[serde(rename = "agentId", alias = "agent_id")]
    agent: Option<IgnoredAny>,
    #[serde(rename = "isMeta", alias = "is_meta")]
    meta: Option<bool>,
    #[serde(rename = "isCompactSummary", alias = "is_compact_summary")]
    compact: Option<bool>,
    #[serde(rename = "toolUseResult", alias = "tool_use_result")]
    tool_result: Option<IgnoredAny>,
    #[serde(rename = "customTitle")]
    custom_title: Option<String>,
    #[serde(rename = "aiTitle")]
    ai_title: Option<String>,
    model_id: Option<String>,
    current_model_id: Option<String>,
    generated_title: Option<String>,
    #[serde(borrow)]
    info: Option<&'a RawValue>,
    #[serde(borrow)]
    created_at: Option<&'a RawValue>,
    #[serde(borrow)]
    last_active_at: Option<&'a RawValue>,
    #[serde(borrow)]
    updated_at: Option<&'a RawValue>,
}

impl Event<'_> {
    fn hidden(&self) -> bool {
        self.sidechain == Some(true)
            || self.agent.is_some()
            || self.meta == Some(true)
            || self.compact == Some(true)
            || self.tool_result.is_some()
            || !matches!(self.channel, None | Some("final" | "commentary"))
            || !matches!(self.phase, None | Some("final_answer" | "commentary"))
    }
}

fn fingerprint(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn timestamp(value: &RawValue) -> Option<i128> {
    let value = value.get();
    if value.starts_with('"') {
        let iso = serde_json::from_str::<&str>(value).ok()?;
        return OffsetDateTime::parse(iso, &Rfc3339)
            .ok()
            .map(|date| date.unix_timestamp_nanos());
    }
    let n = value.parse::<i64>().ok()?;
    let scale = if n.unsigned_abs() < 10_000_000_000 {
        1_000_000_000
    } else {
        1_000_000
    };
    let ns = i128::from(n) * scale;
    OffsetDateTime::from_unix_timestamp_nanos(ns)
        .ok()
        .map(|_| ns)
}

fn display_time(ns: i128) -> Option<String> {
    let t = OffsetDateTime::from_unix_timestamp_nanos(ns).ok()?;
    Some(format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        t.year(),
        t.month() as u8,
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    ))
}

#[derive(Default)]
struct Reader {
    scope: Scope,
    tool: Option<Tool>,
    unsupported: bool,
    rows: usize,
    valid_rows: usize,
    truncated: bool,
    grok_marker: bool,
    grok_user: bool,
    grok_assistant: bool,
    identity: Option<u64>,
    project: Option<String>,
    model: Option<String>,
    title: Option<String>,
    started: Option<i128>,
    updated: Option<i128>,
    seen: BTreeSet<u64>,
    messages: Vec<Message>,
    used: usize,
}

impl Reader {
    fn claim(&mut self, tool: Tool) {
        if *self.tool.get_or_insert(tool) != tool {
            self.unsupported = true;
        }
    }

    fn time(&mut self, value: Option<&RawValue>) {
        if let Some(t) = value.and_then(timestamp) {
            self.started = Some(self.started.map_or(t, |prev| prev.min(t)));
            self.updated = Some(self.updated.map_or(t, |prev| prev.max(t)));
        }
    }

    fn metadata(&mut self, e: &Event<'_>, id: Option<&str>) {
        if let Some(id) = id.filter(|s| !s.is_empty() && s.len() <= 128) {
            // Claude can change sessionId during a conversation. Only keep a
            // process-local comparison key for the most recent main session.
            self.identity = Some(fingerprint((true, id)));
        }
        if self.project.is_none() {
            self.project = e.cwd.as_deref().and_then(text::basename);
        }
        self.time(e.timestamp);
    }

    fn row(&mut self, source: &str) {
        if self.unsupported || (self.scope == Scope::Preview && self.rows >= MAX_ROWS) {
            self.truncated = true;
            return;
        }
        self.rows += 1;
        let Some(e) = object(source) else {
            self.truncated = true;
            return;
        };
        self.valid_rows += 1;
        if e.hidden() {
            return;
        }
        match e.kind.or(e.role) {
            Some("session_meta" | "turn_context" | "response_item") => self.codex(&e),
            Some("custom-title" | "ai-title") => {
                self.claim(Tool::Claude);
                if e.kind == Some("custom-title") {
                    self.title = e
                        .custom_title
                        .as_deref()
                        .and_then(text::title)
                        .or(self.title.take());
                } else if self.title.is_none() {
                    self.title = e.ai_title.as_deref().and_then(text::title);
                }
            }
            Some("user" | "assistant") if e.message.is_some() => self.claude(&e),
            Some("user" | "assistant") if e.content.is_some() => self.grok(&e),
            Some("gemini") => self.unsupported = true,
            None if e.current_model_id.is_some() && e.info.is_some() => {
                self.claim(Tool::Grok);
                self.grok_marker = true;
                self.title = e.generated_title.as_deref().and_then(text::title);
                self.model = e.current_model_id.as_deref().and_then(text::model_name);
                self.time(e.created_at);
                self.time(e.last_active_at.or(e.updated_at));
                if let Some(info) = nested(e.info) {
                    self.metadata(&info, info.id);
                }
            }
            _ => {}
        }
    }

    fn codex(&mut self, e: &Event<'_>) {
        // event_msg often mirrors response_item. Only the latter is canonical.
        let Some(body) = nested(e.payload) else {
            self.truncated = true;
            return;
        };
        self.claim(Tool::Codex);
        match e.kind {
            Some("session_meta" | "turn_context") => {
                let id = (e.kind == Some("session_meta"))
                    .then_some(body.id)
                    .flatten();
                self.metadata(&body, id);
                self.time(e.timestamp);
                if let Some(model) = body.model.as_deref().and_then(text::model_name) {
                    self.model = Some(model);
                }
            }
            Some("response_item") if body.kind == Some("message") && !body.hidden() => {
                if let Some(role) = role(body.role) {
                    self.time(e.timestamp);
                    self.push(Tool::Codex, role, body.content, body.id);
                }
            }
            _ => {}
        }
    }

    fn claude(&mut self, e: &Event<'_>) {
        let Some(body) = nested(e.message) else {
            self.truncated = true;
            return;
        };
        let Some(role) = role(e.kind) else {
            return;
        };
        if body.hidden()
            || !matches!(body.kind, None | Some("message"))
            || (body.role.is_some() && body.role != e.kind)
            || (e.role.is_some() && e.role != e.kind)
        {
            return;
        }
        self.claim(Tool::Claude);
        self.metadata(e, e.session_id);
        if self.model.is_none() {
            self.model = body.model.as_deref().and_then(text::model_name);
        }
        self.push(Tool::Claude, role, body.content, e.uuid);
    }

    fn grok(&mut self, e: &Event<'_>) {
        if e.kind.is_some() && e.role.is_some() && e.kind != e.role {
            return;
        }
        let Some(role) = role(e.kind.or(e.role)) else {
            return;
        };
        self.claim(Tool::Grok);
        self.metadata(e, e.session_id);
        // A generic single {role, content} message is not a tool backup.
        self.grok_user |= e.kind == Some("user");
        self.grok_assistant |= e.kind == Some("assistant");
        if let Some(model) = e.model_id.as_deref().and_then(text::model_name)
            && model.to_ascii_lowercase().starts_with("grok")
        {
            self.grok_marker = true;
            self.model.get_or_insert(model);
        }
        self.push(Tool::Grok, role, e.content, e.id);
    }

    fn push(&mut self, tool: Tool, role: Role, content: Option<&RawValue>, id: Option<&str>) {
        let Some(content) = content else { return };
        // Only retention limits differ. Classification, filtering and duplicate
        // handling are shared, even for messages beyond the on-screen preview.
        let available = match self.scope {
            Scope::Preview => {
                if self.messages.len() >= MAX_MESSAGES || self.used >= MAX_PREVIEW_BYTES {
                    self.truncated = true;
                    return;
                }
                MAX_MESSAGE_BYTES.min(MAX_PREVIEW_BYTES - self.used)
            }
            Scope::Export => MAX_INPUT_BYTES,
        };
        let (body, clipped) = text::message(content, tool, role, available);
        self.truncated |= clipped;
        if body.is_empty() {
            return;
        }
        if let Some(id) = id.filter(|s| !s.is_empty())
            && !self.seen.insert(fingerprint((role, id, &body)))
        {
            return;
        }
        self.used += body.len();
        self.messages.push(Message { role, text: body });
    }

    fn finish(self, source: &str, bytes: &[u8]) -> Result<Record, ParseError> {
        if self.valid_rows == 0 {
            return Err(ParseError::InvalidJson);
        }
        let tool = self.tool.ok_or(ParseError::Unsupported)?;
        if self.unsupported
            || (tool == Tool::Grok
                && !(self.grok_marker || (self.grok_user && self.grok_assistant)))
        {
            return Err(ParseError::Unsupported);
        }
        if self.messages.is_empty() {
            return Err(ParseError::NoMessages);
        }
        let title = self
            .title
            .or_else(|| {
                self.messages
                    .iter()
                    .find(|m| m.role == Role::User)
                    .and_then(|m| text::title(&m.text))
            })
            .unwrap_or_else(|| "未命名对话".to_owned());
        Ok(Record {
            title,
            tool,
            project: self.project,
            model: self.model,
            started_at: self.started.and_then(display_time),
            updated_at: self.updated.and_then(display_time),
            messages: self.messages,
            truncated: self.truncated,
            updated_ns: self.updated,
            identity: self
                .identity
                .unwrap_or_else(|| fingerprint((false, source))),
            source_id: crate::source_digest(bytes),
        })
    }
}

fn nested(value: Option<&RawValue>) -> Option<Event<'_>> {
    object(value?.get())
}

fn object(source: &str) -> Option<Event<'_>> {
    // serde also accepts positional arrays for structs. Tool events must
    // have explicit, named fields so positions can never assign a role.
    if !source.starts_with('{') {
        return None;
    }
    serde_json::from_str(source).ok()
}

fn role(name: Option<&str>) -> Option<Role> {
    match name? {
        "user" => Some(Role::User),
        "assistant" => Some(Role::Assistant),
        _ => None,
    }
}
