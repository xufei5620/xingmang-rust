use crate::{Role, Tool};
use serde::Deserialize;
use serde_json::value::RawValue;

/// Interpret both path separators regardless of the host running the viewer.
pub(crate) fn basename(path: &str) -> Option<String> {
    let path = path.trim().trim_end_matches(['/', '\\']);
    if path.contains("://") || path.contains(['?', '#']) {
        return None;
    }
    let name = path.rsplit(['/', '\\']).next()?;
    if matches!(name, "" | "." | "..")
        || name.contains([':', '@'])
        || name.chars().any(char::is_control)
    {
        return None;
    }
    Some(name.chars().take(120).collect())
}

pub(crate) fn model_name(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()
        && value.len() <= 96
        && !value.starts_with("sk-")
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:+()".contains(&b)))
    .then(|| value.to_owned())
}

pub(crate) fn title(value: &str) -> Option<String> {
    if hidden(value) {
        return None;
    }
    // A pasted title can be much larger than its visible portion.
    let text = value
        .split_whitespace()
        .take(160)
        .collect::<Vec<_>>()
        .join(" ");
    (!text.is_empty()).then(|| text.chars().take(160).collect())
}

// The CLI can wrap injected instructions, command output or environment data
// in a nominally user-authored text block. Drop the block, never its tags alone.
fn hidden(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let lower = lower.trim_start();
    lower.starts_with("# agents.md instructions")
        || lower.starts_with("<instructions>")
        || lower.starts_with("<turn_aborted>")
        || [
            "<environment_context",
            "<environment>",
            "<system>",
            "<developer>",
            "<system-reminder",
            "<system_message",
            "<local-command-",
            "<command-name>",
            "<command-message>",
            "<task-notification>",
            "<teammate-message",
            "<think>",
            "<thinking>",
            "<analysis>",
            "<reasoning>",
            "<tool_result",
            "<tool_use",
            "data:image/",
            ";base64,",
        ]
        .iter()
        .any(|tag| lower.contains(tag))
}

fn codex_request(text: &str) -> String {
    let files = text.strip_prefix("# Files mentioned by the user:");
    if files.is_none() && !text.starts_with("# Context from my IDE setup:") {
        return text.to_owned();
    }
    let delimiter = ["## My request for Codex:", "## My request:"]
        .into_iter()
        .filter_map(|d| text.split_once(d))
        .min_by_key(|(before, _)| before.len());
    if let Some((_, request)) = delimiter
        && !request.trim().is_empty()
    {
        return request.trim().to_owned();
    }
    // A file-only prompt should not reveal the attached file's parent path.
    files
        .unwrap_or_default()
        .split("## ")
        .skip(1)
        .filter_map(|line| line.split_once(':').map(|(name, _)| name.trim()))
        .filter(|name| !name.starts_with("My request"))
        .filter_map(basename)
        .take(8)
        .collect::<Vec<_>>()
        .join("、")
}

#[derive(Deserialize)]
struct Block<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(borrow)]
    text: Option<&'a RawValue>,
    #[serde(borrow)]
    input_text: Option<&'a RawValue>,
    #[serde(borrow)]
    output_text: Option<&'a RawValue>,
}

fn allowed_block<'a>(raw: &'a RawValue, role: Role) -> Option<&'a RawValue> {
    if !raw.get().starts_with('{') {
        return None;
    }
    let block: Block<'a> = serde_json::from_str(raw.get()).ok()?;
    match (block.kind, role) {
        ("text", _) => block.text,
        ("input_text", Role::User) => block.text.or(block.input_text),
        ("output_text", Role::Assistant) => block.text.or(block.output_text),
        _ => None,
    }
}

pub(crate) fn message(content: &RawValue, tool: Tool, role: Role, limit: usize) -> (String, bool) {
    let mut out = String::new();
    let mut clipped = false;
    let mut push = |value: &RawValue| {
        let Ok(text) = serde_json::from_str::<String>(value.get()) else {
            clipped = true;
            return;
        };
        let text = text.trim();
        if text.is_empty() || hidden(text) {
            return;
        }
        let request;
        let text = if tool == Tool::Codex && role == Role::User {
            request = codex_request(text);
            request.as_str()
        } else {
            text
        };
        if text.is_empty() {
            return;
        }
        let space = limit.saturating_sub(out.len() + usize::from(!out.is_empty()));
        let end = text.floor_char_boundary(space.min(text.len()));
        clipped |= end < text.len();
        if end > 0 {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&text[..end]);
        }
    };
    if content.get().starts_with('"') {
        push(content);
    } else if content.get().starts_with('[') {
        // Keeping block data borrowed means image sources and tool payloads
        // never become decoded strings or retained preview fields.
        let parsed = super::parser::visit_array(content.get(), |raw| {
            if let Some(text) = allowed_block(raw, role) {
                push(text);
            }
        });
        clipped |= parsed.is_err();
    } else {
        clipped = true;
    }
    (out, clipped)
}
