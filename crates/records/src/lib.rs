//! Offline previews and Markdown exports of explicitly selected conversation
//! backups. The caller supplies bounded bytes and owns all file I/O.

mod demo;
mod export;
mod parser;
mod text;

pub use demo::demo;
pub use export::{Export, ExportError, MAX_EXPORT_BYTES, demo_markdown, export_markdown};
pub use parser::parse;

use sha2::{Digest, Sha256};
use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::fmt;

pub const MAX_INPUT_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_PREVIEW_BYTES: usize = 96 * 1024;
pub const PAGE_SIZE: usize = 20;
pub const BODY_SEARCH_LIMIT: usize = 100;
pub const PRIVACY_NOTICE: &str =
    "只在本机预览所选备份。对话正文和标题可能含有私人信息，无法保证全部遮盖。";

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Tool {
    Codex,
    Claude,
    Grok,
}

impl Tool {
    pub const ALL: [Self; 3] = [Self::Codex, Self::Claude, Self::Grok];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Grok => "Grok CLI",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Role {
    User,
    Assistant,
}

impl Role {
    pub const fn label(self) -> &'static str {
        match self {
            Self::User => "您",
            Self::Assistant => "AI",
        }
    }
}

#[derive(Clone)]
pub struct Message {
    pub role: Role,
    pub text: String,
}

#[derive(Clone)]
pub struct Record {
    pub title: String,
    pub tool: Tool,
    pub project: Option<String>,
    pub model: Option<String>,
    /// Human-readable UTC timestamps. Missing times are never invented.
    pub started_at: Option<String>,
    pub updated_at: Option<String>,
    pub messages: Vec<Message>,
    /// At least one damaged row, oversized message or additional message was omitted.
    pub truncated: bool,
    updated_ns: Option<i128>,
    identity: u64,
    source_id: [u8; 32],
}

impl Record {
    /// Identifies the exact selected bytes, independent of session deduplication.
    /// This key belongs only in the caller's in-memory source lookup.
    pub fn source_id(&self) -> [u8; 32] {
        self.source_id
    }

    pub fn matches_source(&self, bytes: &[u8]) -> bool {
        bytes.len() <= MAX_INPUT_BYTES && source_digest(bytes) == self.source_id
    }
}

fn source_digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

// Neither debug output nor errors should include personal conversation text.
impl fmt::Debug for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Record")
            .field("tool", &self.tool)
            .field("message_count", &self.messages.len())
            .field("truncated", &self.truncated)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParseError {
    TooLarge,
    InvalidUtf8,
    InvalidJson,
    Unsupported,
    NoMessages,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooLarge => "单份对话备份不能超过 8 MiB。",
            Self::InvalidUtf8 => "对话备份需要使用 UTF-8 编码。",
            Self::InvalidJson => "无法读取这份备份，请检查 JSON 或 JSONL 格式。",
            Self::Unsupported => "请选择一份 Codex、Claude Code 或 Grok CLI 对话原文备份。",
            Self::NoMessages => "未找到可预览的用户或助手消息，请选择包含对话原文的备份。",
        })
    }
}

impl std::error::Error for ParseError {}

/// Keep the newest backup of each conversation. For equal activity times
/// prefer intact, more complete previews, preserving input order on ties.
pub fn dedup_sort(records: &mut Vec<Record>) {
    records.sort_by_key(|r| {
        (
            Reverse(r.updated_ns),
            r.truncated,
            Reverse(r.messages.len()),
        )
    });
    let mut seen = BTreeSet::new();
    records.retain(|r| seen.insert((r.tool, r.identity)));
}

pub struct Page<'a> {
    pub items: Vec<&'a Record>,
    pub total: usize,
    /// Zero-based, clamped to the last page. An empty result has index 0 and 0 pages.
    pub index: usize,
    pub pages: usize,
}

/// Call after [dedup_sort]. Body search is limited to visible preview text
/// from the latest 100 records in the selected tool, never hidden fields.
pub fn page<'a>(
    records: &'a [Record],
    tool: Option<Tool>,
    query: &str,
    full_text: bool,
    page_index: usize,
) -> Page<'a> {
    let needle = query.trim().to_lowercase();
    let contains = |s: &str| s.to_lowercase().contains(&needle);
    let mut remaining = if full_text { BODY_SEARCH_LIMIT } else { 0 };
    let matches: Vec<_> = records
        .iter()
        .filter(|r| tool.is_none_or(|t| r.tool == t))
        .filter(|r| {
            let check_body = remaining > 0 && !r.messages.is_empty();
            if check_body {
                remaining -= 1;
            }
            needle.is_empty()
                || contains(&r.title)
                || r.project.as_deref().is_some_and(contains)
                || r.model.as_deref().is_some_and(contains)
                || (check_body && r.messages.iter().any(|m| contains(&m.text)))
        })
        .collect();
    let total = matches.len();
    let pages = total.div_ceil(PAGE_SIZE);
    let index = page_index.min(pages.saturating_sub(1));
    let start = index * PAGE_SIZE;
    Page {
        items: matches[start..total.min(start + PAGE_SIZE)].to_vec(),
        total,
        index,
        pages,
    }
}
