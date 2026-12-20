//! Global instructions (TLS-137/138). The caller supplies bounded, verified snapshots,
//! holds the config write lock and commits each tool independently. Never interpret
//! a read error or a redirected file as absence. No paths or file bodies go to logs.

use crate::{Result, TOOLS};
use std::borrow::Cow;
use xingmang_tool_planner::Tool;

pub const MAX_LENGTH: usize = 2_000;
pub const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_LANGUAGE_BYTES: usize = 64 * 1024;
pub const AGENTS: &str = "AGENTS.md";
pub const OVERRIDE: &str = "AGENTS.override.md";
pub const MARKER: &str = "星芒AI管理工具：给 AI 的长期嘱咐";
pub const MARKER_BROKEN: &str =
    "文件中由星芒维护的段落标记已被修改，为避免改动您自行编写的内容，本次未写入。";
pub const NOT_UTF8: &str = "文件编码无法识别，为避免内容出现乱码，本次未写入。";
const TOO_LARGE: &str = "工具全局说明超过 2048 KB 安全上限";
const BOM: &str = "\u{feff}";
const START_TAG: &str = "星芒AI管理工具：给 AI 的长期嘱咐（开始）";
const END_TAG: &str = "星芒AI管理工具：给 AI 的长期嘱咐（结束）";

// 兼容第一版全局说明。再发布新版本时，保留旧版原文供 managed_language_present 识别。
pub const LANGUAGE: &str = concat!(
    "# 回复语言\n\n",
    "- 始终用简体中文回复，包括计划、进度说明和最后的总结。\n",
    "- 代码、命令、文件路径和报错原文保持原样，不要翻译。\n\n",
    "<!-- 这份文件是星芒AI管理工具放的，对所有项目都生效。想换成别的语言，直接改上面两句；改过以后星芒不会再动它。 -->\n",
);

/// Relative to the selected tool's config root, including a custom Codex home.
/// An inaccessible override must not silently redirect writes to AGENTS.md.
pub fn file_name(tool: Tool, codex_override_exists: bool) -> Option<&'static str> {
    match tool {
        Tool::Claude => Some("CLAUDE.md"),
        Tool::Codex if codex_override_exists => Some(OVERRIDE),
        Tool::Codex | Tool::Grok => Some(AGENTS),
        _ => None,
    }
}

// Match String.trim in the original settings editor (U+FEFF, excluding U+0085).
fn trim(text: &str) -> &str {
    text.trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
}

/// Validate once before attempting any tool. The limit counts Unicode scalar
/// values, so one supplementary character consumes one position.
pub fn validate(input: &str) -> Result<String> {
    let text = trim(input).replace("\r\n", "\n").replace('\r', "\n");
    if text.chars().nth(MAX_LENGTH).is_some() {
        return Err("长期嘱咐最多 2000 个字");
    }
    if text.bytes().any(|b| matches!(b, 0..=8 | 11..=31 | 127)) {
        return Err("长期嘱咐中包含不支持的字符");
    }
    if text.contains(MARKER) {
        return Err("长期嘱咐中不能包含星芒的内部标记");
    }
    Ok(text)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Written,
    Removed,
    Unchanged,
    Skipped(&'static str),
    Failed(&'static str),
}

impl Outcome {
    pub fn reason(self) -> Option<&'static str> {
        match self {
            Self::Skipped(reason) | Self::Failed(reason) => Some(reason),
            Self::Written | Self::Removed | Self::Unchanged => None,
        }
    }
}

/// Contains customer text. Deliberately not printable.
#[must_use]
pub enum Change {
    Unchanged,
    Write(String),
    Remove,
    Skipped(&'static str),
}

impl Change {
    /// Only report this outcome after a successful commit. On an I/O failure
    /// report Outcome::Failed with a safe, user-facing message instead.
    pub fn outcome(&self, text: &str) -> Outcome {
        match self {
            Self::Unchanged => Outcome::Unchanged,
            Self::Write(_) if trim(text).is_empty() => Outcome::Removed,
            Self::Write(_) => Outcome::Written,
            Self::Remove => Outcome::Removed,
            Self::Skipped(reason) => Outcome::Skipped(reason),
        }
    }
}

pub struct SaveResult {
    pub text: String,
    /// Persist text only when true. Empty text clears the stored preference.
    pub remember: bool,
    pub tools: [(Tool, Outcome); 3],
}

/// Outcomes in crate::TOOLS order. A matching file counts as success, even
/// when the other two tools could not be changed. No account gate applies.
pub fn summarize(previous: &str, text: &str, outcomes: [Outcome; 3]) -> SaveResult {
    let accepted = outcomes
        .iter()
        .any(|outcome| outcome.reason().is_none())
        .then(|| validate(text).ok())
        .flatten();
    SaveResult {
        remember: accepted.is_some(),
        text: accepted.unwrap_or_else(|| previous.to_owned()),
        tools: std::array::from_fn(|i| (TOOLS[i], outcomes[i])),
    }
}

struct Block {
    start: usize,
    end: usize,
    terminator: &'static str,
}

fn eol_after(line: &str) -> &'static str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

/// Locate the two marked lines by byte offsets without allocating a table of
/// lines. Only a single ordered pair is safe to replace.
fn marked_block(body: &str) -> Result<Option<Block>> {
    let mut start = None;
    let mut block = None;
    let mut offset = 0;
    for line in body.split_inclusive('\n') {
        if let Some((_, rest)) = line.split_once(START_TAG) {
            if start.is_some() || rest.contains(START_TAG) {
                return Err(MARKER_BROKEN);
            }
            start = Some(offset);
        }
        if let Some((_, rest)) = line.split_once(END_TAG) {
            let first = start.ok_or(MARKER_BROKEN)?;
            if first == offset || block.is_some() || rest.contains(END_TAG) {
                return Err(MARKER_BROKEN);
            }
            block = Some(Block {
                start: first,
                end: offset + line.len(),
                terminator: eol_after(line),
            });
        }
        offset += line.len();
    }
    if start.is_some() && block.is_none() {
        return Err(MARKER_BROKEN);
    }
    Ok(block)
}

/// For recognizing a language template, keep the spacer and leave malformed
/// blocks intact. This projection must never be used as the result of clearing.
pub fn without_standing_instructions(content: &str) -> Cow<'_, str> {
    match marked_block(content) {
        Ok(Some(range)) => Cow::Owned(format!(
            "{}{}",
            &content[..range.start],
            &content[range.end..]
        )),
        _ => Cow::Borrowed(content),
    }
}

fn render_block(text: &str, eol: &str) -> String {
    let lines = text.replace('\n', eol);
    format!(
        "<!-- {START_TAG}。此段内容请在星芒「设置 › 工具管理」中修改，在此直接修改将在下次保存时被覆盖；此段以外的内容星芒不会改动。 -->{eol}{lines}{eol}<!-- {END_TAG} -->"
    )
}

/// None means confirmed absence. The same plan can be used before installation,
/// after switching to an official account, or with a manually configured key.
pub fn plan(existing: Option<&[u8]>, text: &str) -> Result<Change> {
    let text = validate(text)?;
    let raw = existing.unwrap_or_default();
    if raw.len() > MAX_FILE_BYTES {
        return Err(TOO_LARGE);
    }
    let Ok(original) = std::str::from_utf8(raw) else {
        return Ok(Change::Skipped(NOT_UTF8));
    };
    let (bom, body) = match original.strip_prefix(BOM) {
        Some(body) => (BOM, body),
        None => ("", original),
    };
    let eol = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let next = match marked_block(body) {
        Err(reason) => return Ok(Change::Skipped(reason)),
        Ok(None) if text.is_empty() => return Ok(Change::Unchanged),
        Ok(None) => {
            let block = render_block(&text, eol);
            if trim(body).is_empty() {
                format!("{bom}{block}{eol}")
            } else {
                format!("{bom}{body}{eol}{block}{eol}")
            }
        }
        Ok(Some(range)) => {
            let mut before = &body[..range.start];
            let after = &body[range.end..];
            if text.is_empty() {
                // Remove our spacer, or the terminator supplied for a final
                // unterminated line. Keep the boundary between two user lines.
                let previous = &before[..before.len() - eol_after(before).len()];
                if previous.is_empty() || previous.ends_with('\n') || after.is_empty() {
                    before = previous;
                }
                if trim(before).is_empty() && trim(after).is_empty() {
                    return Ok(Change::Remove);
                }
                format!("{bom}{before}{after}")
            } else {
                let block = render_block(&text, eol);
                let terminator = range.terminator;
                format!("{bom}{before}{block}{terminator}{after}")
            }
        }
    };
    if next == original {
        Ok(Change::Unchanged)
    } else if next.len() > MAX_FILE_BYTES {
        // Don't create a file too large to read back, replace or clear later.
        Err(TOO_LARGE)
    } else {
        Ok(Change::Write(next))
    }
}

fn language_names(tool: Tool) -> &'static [&'static str] {
    match tool {
        Tool::Codex => &[OVERRIDE, AGENTS],
        Tool::Grok => &[AGENTS, "AGENT.md", "CLAUDE.md", "CLAUDE.local.md"],
        _ => &[],
    }
}

/// Stable, device-local setting. Mark it only after verified readback and
/// never clear it when a user deletes a previously supplied template.
pub fn language_seed_key(tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::Codex => Some("codex:response-language"),
        Tool::Grok => Some("grok:response-language"),
        _ => None,
    }
}

fn language_text(raw: Option<&[u8]>) -> Option<&str> {
    let bytes = raw.filter(|b| b.len() <= MAX_LANGUAGE_BYTES)?;
    std::str::from_utf8(bytes).ok()
}

/// Plan AGENTS.md during current-account setup or template repair. No deletion
/// on switching away. Pass all directory entry names (including links), None
/// for an unreadable directory, Some(&[]) when confirmed absent. An unreadable
/// AGENTS.md with an existing entry must be passed as None, never as empty text.
pub fn language_plan(
    tool: Tool,
    current_account: bool,
    seeded: bool,
    entries: Option<&[&str]>,
    agents_md: Option<&[u8]>,
) -> Option<String> {
    let names = language_names(tool);
    if !current_account || seeded || names.is_empty() {
        return None;
    }
    let mut present = entries?
        .iter()
        .copied()
        .filter(|entry| names.iter().any(|name| name.eq_ignore_ascii_case(entry)));
    match present.next() {
        None if agents_md.is_none() => Some(LANGUAGE.to_owned()),
        Some(AGENTS) if present.next().is_none() => {
            let content = language_text(agents_md)?;
            if trim(content).is_empty() || !trim(&without_standing_instructions(content)).is_empty()
            {
                return None;
            }
            let next = format!("{LANGUAGE}\n{content}");
            (next.len() <= MAX_LANGUAGE_BYTES).then_some(next)
        }
        _ => None,
    }
}

/// The frozen release shipped just one version. Direct comparison against its
/// normalized text recognizes exactly that version without a hashing dependency.
pub fn managed_language_present(tool: Tool, agents_md: Option<&[u8]>) -> bool {
    if language_names(tool).is_empty() {
        return false;
    }
    let Some(content) = language_text(agents_md) else {
        return false;
    };
    let normalized = without_standing_instructions(content).replace("\r\n", "\n");
    normalized.ends_with('\n')
        && normalized.trim_end_matches('\n') == LANGUAGE.trim_end_matches('\n')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(existing: Option<&str>, text: &str) -> Change {
        plan(existing.map(str::as_bytes), text).unwrap()
    }

    fn written(existing: Option<&str>, text: &str) -> String {
        let Change::Write(next) = edit(existing, text) else {
            panic!("expected a write")
        };
        next
    }

    #[test]
    fn chooses_only_the_three_cli_instruction_files() {
        assert_eq!(file_name(Tool::Claude, true), Some("CLAUDE.md"));
        assert_eq!(file_name(Tool::Codex, false), Some("AGENTS.md"));
        assert_eq!(file_name(Tool::Codex, true), Some("AGENTS.override.md"));
        assert_eq!(file_name(Tool::Grok, true), Some("AGENTS.md"));
        assert_eq!(file_name(Tool::CodexDesktop, false), None);
        assert_eq!(file_name(Tool::WorkBuddy, false), None);
    }

    #[test]
    fn validates_normalized_unicode_and_rejects_control_or_marker_injection() {
        assert_eq!(
            validate("\u{feff} 甲\r\n乙\r丙\t丁 \n"),
            Ok("甲\n乙\n丙\t丁".into())
        );
        assert_eq!(validate(" \r\n\t"), Ok(String::new()));
        let limit = "🌟".repeat(MAX_LENGTH);
        assert_eq!(validate(&limit).unwrap(), limit);
        assert!(validate(&format!("{limit}字")).is_err());
        for bad in ["a\0b", "a\u{b}b", "a\u{1f}b", "a\u{7f}b", MARKER, START_TAG] {
            assert!(validate(bad).is_err());
            assert!(plan(None, bad).is_err());
        }
    }

    #[test]
    fn matches_published_markers_and_keeps_mixed_boundaries_and_bom() {
        let original = "\u{feff}# 自己写的\r\n- 用 pnpm\n";
        let first = written(Some(original), "旧的嘱咐");
        assert!(first.starts_with(&format!("{original}\r\n<!-- {MARKER}（开始）。")));
        assert!(first.ends_with(&format!("\r\n旧的嘱咐\r\n<!-- {MARKER}（结束） -->\r\n")));
        let with_footer = format!("{first}我的补充\n下一行");
        let next = written(Some(&with_footer), "其它\r第二行");
        assert_eq!(next, with_footer.replace("旧的嘱咐", "其它\r\n第二行"));
        assert!(matches!(
            edit(Some(&next), "其它\n第二行"),
            Change::Unchanged
        ));
        assert_eq!(
            written(Some(&next), ""),
            format!("{original}我的补充\n下一行")
        );
    }

    #[test]
    fn keeps_a_missing_final_newline_and_does_not_join_unrelated_lines() {
        let block = written(None, "旧");
        let unterminated = format!("前\n{}", block.trim_end());
        let changed = written(Some(&unterminated), "新");
        assert_eq!(changed, unterminated.replace('旧', "新"));
        assert_eq!(written(Some(&changed), ""), "前");
        let surrounded = format!("前\n{block}后");
        assert_eq!(written(Some(&surrounded), ""), "前\n后");
        assert_eq!(without_standing_instructions(&surrounded), "前\n后");
    }

    #[test]
    fn repeated_edits_and_clear_restore_each_nonempty_original_byte_for_byte() {
        for first in ["", BOM, "标题\n", "标题\r\n"] {
            for mid in ["x", "<!-- 自己的注释 -->", "你好！\r\n🌟\n# -\t文字"] {
                for ending in ["", "  ", "\n", "\r\n", "\n\n", "\r\n\n", "\n\r\n"] {
                    let original = format!("{first}{mid}{ending}");
                    let once = written(Some(&original), "甲");
                    let twice = written(Some(&once), "乙\n丙");
                    assert!(twice.starts_with(&original));
                    assert!(matches!(edit(Some(&twice), "乙\r\n丙"), Change::Unchanged));
                    assert_eq!(written(Some(&twice), ""), original);
                }
            }
        }
    }

    #[test]
    fn clearing_only_removes_a_file_that_has_our_block_and_no_user_text() {
        assert!(matches!(edit(None, ""), Change::Unchanged));
        assert!(matches!(edit(Some("mine\n"), ""), Change::Unchanged));
        assert!(matches!(edit(Some(" \n"), ""), Change::Unchanged));
        let only = written(None, "我的嘱咐");
        assert!(matches!(edit(Some(&only), " \r\n"), Change::Remove));
        assert_eq!(edit(Some(&only), "").outcome(""), Outcome::Removed);
        let more = written(Some("mine"), "旧");
        assert_eq!(edit(Some(&more), "").outcome(""), Outcome::Removed);
        assert_eq!(edit(Some(&more), "新").outcome("新"), Outcome::Written);
    }

    #[test]
    fn never_guesses_a_malformed_or_ambiguous_range() {
        let valid = written(None, "旧");
        for malformed in [
            format!("mine\n{START_TAG}\nx"),
            format!("mine\n{END_TAG}\n"),
            format!("{END_TAG}\n{START_TAG}"),
            format!("{valid}{valid}"),
            format!("{START_TAG} {END_TAG}"),
            format!("{START_TAG}{START_TAG}\n{END_TAG}"),
        ] {
            for text in ["新", ""] {
                assert!(matches!(
                    edit(Some(&malformed), text),
                    Change::Skipped(MARKER_BROKEN)
                ));
            }
            assert_eq!(
                without_standing_instructions(&malformed),
                malformed.as_str()
            );
        }
    }

    #[test]
    fn does_not_lossily_decode_or_emit_an_unreadable_file() {
        let gbk = [0xd6, 0xd0, 0xce, 0xc4, b'\n'];
        let change = plan(Some(&gbk), "新").unwrap();
        assert_eq!(change.outcome("新"), Outcome::Skipped(NOT_UTF8));
        assert!(matches!(edit(Some("\u{fffd}"), "新"), Change::Write(_)));
        let full = vec![b'x'; MAX_FILE_BYTES];
        assert!(plan(Some(&full), "新").is_err());
        assert!(matches!(plan(Some(&full), ""), Ok(Change::Unchanged)));
        assert!(plan(Some(&vec![b'x'; MAX_FILE_BYTES + 1]), "").is_err());
    }

    #[test]
    fn keeps_last_preference_only_if_no_tool_accepted_the_change() {
        let fail = Outcome::Failed("写入失败");
        let skip = Outcome::Skipped(NOT_UTF8);
        let failed = summarize("上次", "新的", [fail, skip, fail]);
        assert!(!failed.remember);
        assert_eq!(failed.text, "上次");
        assert_eq!(
            failed.tools,
            [
                (Tool::Claude, fail),
                (Tool::Codex, skip),
                (Tool::Grok, fail)
            ]
        );
        let partial = summarize("上次", " 新的\r\n一行 ", [skip, Outcome::Unchanged, fail]);
        assert!(partial.remember);
        assert_eq!(partial.text, "新的\n一行");
        let cleared = summarize("上次", "", [Outcome::Removed, fail, skip]);
        assert!(cleared.remember);
        assert_eq!(cleared.text, "");
    }

    #[test]
    fn seeds_only_current_unseeded_codex_and_grok_and_keeps_official_files() {
        for tool in [Tool::Codex, Tool::Grok] {
            let planned = language_plan(tool, true, false, Some(&[]), None).unwrap();
            assert_eq!(planned, LANGUAGE);
            assert!(planned.contains("始终用简体中文回复"));
            assert!(managed_language_present(tool, Some(planned.as_bytes())));
            assert!(language_plan(tool, true, true, Some(&[]), None).is_none());
            assert!(language_plan(tool, false, false, Some(&[]), None).is_none());
            assert!(
                language_plan(
                    tool,
                    false,
                    false,
                    Some(&[AGENTS]),
                    Some(planned.as_bytes())
                )
                .is_none()
            );
            assert!(language_plan(tool, true, false, None, None).is_none());
        }
        assert_eq!(
            language_seed_key(Tool::Codex),
            Some("codex:response-language")
        );
        assert_eq!(
            language_seed_key(Tool::Grok),
            Some("grok:response-language")
        );
        assert_eq!(language_seed_key(Tool::Claude), None);
        assert!(language_plan(Tool::Claude, true, false, Some(&[]), None).is_none());
        assert!(!managed_language_present(
            Tool::Claude,
            Some(LANGUAGE.as_bytes())
        ));
    }

    #[test]
    fn any_recognized_name_or_unreadable_file_blocks_initial_generation() {
        for (tool, names) in [
            (Tool::Codex, &["agents.override.md", "AGENTS.MD"][..]),
            (
                Tool::Grok,
                &["AGENT.md", "agents.md", "claude.md", "CLAUDE.Local.md"][..],
            ),
        ] {
            for &name in names {
                assert!(language_plan(tool, true, false, Some(&[name]), None).is_none());
            }
            let unreadable: [Option<&[u8]>; 5] =
                [None, Some(b""), Some(b" \n"), Some(b"\xff"), Some(b"mine")];
            for bytes in unreadable {
                assert!(language_plan(tool, true, false, Some(&[AGENTS]), bytes).is_none());
            }
            let too_big = vec![b' '; MAX_LANGUAGE_BYTES + 1];
            assert!(language_plan(tool, true, false, Some(&[AGENTS]), Some(&too_big)).is_none());
            assert!(!managed_language_present(tool, Some(&too_big)));
        }
    }

    #[test]
    fn places_language_before_a_lone_block_and_clearing_restores_language() {
        let block = written(None, "保持简短");
        for tool in [Tool::Codex, Tool::Grok] {
            let combined =
                language_plan(tool, true, false, Some(&[AGENTS]), Some(block.as_bytes())).unwrap();
            assert_eq!(combined, format!("{LANGUAGE}\n{block}"));
            assert_eq!(written(Some(LANGUAGE), "保持简短"), combined);
            assert!(managed_language_present(tool, Some(combined.as_bytes())));
            assert_eq!(written(Some(&combined), ""), LANGUAGE);
            assert!(
                language_plan(
                    tool,
                    true,
                    false,
                    Some(&[AGENTS]),
                    Some(combined.as_bytes())
                )
                .is_none()
            );
            let mine = format!("用英文\n{block}");
            assert!(
                language_plan(tool, true, false, Some(&[AGENTS]), Some(mine.as_bytes())).is_none()
            );
            assert!(!managed_language_present(tool, Some(mine.as_bytes())));
        }
        assert!(
            language_plan(
                Tool::Codex,
                true,
                false,
                Some(&[AGENTS, OVERRIDE]),
                Some(block.as_bytes())
            )
            .is_none()
        );
    }

    #[test]
    fn only_normalizes_newlines_when_recognizing_the_published_template() {
        let windows = LANGUAGE.replace('\n', "\r\n");
        let trailing = format!("{windows}\r\n\n");
        assert!(managed_language_present(
            Tool::Grok,
            Some(trailing.as_bytes())
        ));
        let modified = format!("{windows}- 回答短一点。\n");
        assert!(!managed_language_present(
            Tool::Grok,
            Some(modified.as_bytes())
        ));
        assert!(!managed_language_present(Tool::Grok, None));
        assert!(!managed_language_present(Tool::Grok, Some(b"\xff")));
    }
}
