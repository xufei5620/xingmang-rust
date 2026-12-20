//! Read-only text for the agreement viewer. Never create a link or an image resource.

use std::collections::HashSet;

const PAGE_SIZE: usize = 1_000;
const DISABLED: &str = "（链接已停用）";

pub(super) fn pages(source: &str) -> Vec<String> {
    // Keep labels only, so adjacent legal citations such as [1][2] are not
    // interpreted as a reference link unless a definition actually exists.
    let references: HashSet<_> = source
        .lines()
        .filter_map(|s| definition(s.trim()))
        .collect();
    let mut result = Vec::new();
    let mut page = String::new();
    let mut used = 0;
    let mut gap = 0;
    let mut fence = None;

    for raw in source.lines() {
        let line = raw.trim();
        if let Some((marker, length)) = fence {
            if line.len() >= length && line.trim_matches(marker).is_empty() {
                fence = None;
                gap = 2;
                continue;
            }
        } else if line.starts_with("```") || line.starts_with("~~~") {
            let marker = line.as_bytes()[0] as char;
            fence = Some((marker, line.len() - line.trim_start_matches(marker).len()));
            gap = 2;
            continue;
        }

        if line.is_empty() {
            gap = 2;
            continue;
        }
        let text = if fence.is_some() {
            raw.trim_end().to_owned()
        } else {
            block(line, &references)
        };
        if text.trim().is_empty() {
            continue;
        }

        // Prefer a line break to splitting a paragraph. Only split long lines at
        // Unicode scalar boundaries, and count separators in the page limit.
        if used > 0 && used + gap + text.chars().take(PAGE_SIZE).count() > PAGE_SIZE {
            result.push(std::mem::take(&mut page));
            used = 0;
        }
        if used > 0 {
            page.push_str(if gap == 2 { "\n\n" } else { "\n" });
            used += gap;
        }
        for ch in text.chars() {
            if used == PAGE_SIZE {
                if !page.trim().is_empty() {
                    result.push(std::mem::take(&mut page));
                } else {
                    page.clear();
                }
                used = 0;
            }
            page.push(ch);
            used += 1;
        }
        gap = 1;
    }
    if !page.trim().is_empty() {
        result.push(page);
    }
    result
}

fn definition(line: &str) -> Option<&str> {
    let (label, target) = line.strip_prefix('[')?.split_once("]:")?;
    let target = target.trim_start();
    if label.is_empty() || label.contains(['[', ']']) || target.is_empty() {
        return None;
    }
    if let Some((_, title)) = target.split_once(char::is_whitespace)
        && !title.trim_start().starts_with(['"', '\'', '('])
    {
        return None;
    }
    Some(label)
}

fn block(mut line: &str, references: &HashSet<&str>) -> String {
    if definition(line).is_some() {
        return String::new();
    }
    if let Some(quote) = line.strip_prefix("> ") {
        line = quote.trim_start();
    }
    if let Some((prefix, rest)) = line.split_once(char::is_whitespace) {
        if prefix.len() <= 6 && prefix.trim_matches('#').is_empty() {
            line = rest.trim_start();
            let title = line.trim_end_matches('#');
            if title.ends_with(char::is_whitespace) {
                line = title.trim_end();
            }
        } else if matches!(prefix, "-" | "*" | "+") {
            return format!("• {}", inline(rest.trim_start(), references));
        }
    }
    if matches!(line, "---" | "***" | "___" | "===") {
        return String::new();
    }
    inline(line, references)
}

// Walk the delimiters only. A destination can contain escaped and balanced
// parentheses. An unfinished destination leaves the remaining text intact.
fn after_destination(input: &str) -> Option<&str> {
    let mut chars = input.strip_prefix('(')?.chars();
    let mut depth = 1usize;
    let mut until = None;
    let mut boundary = true;
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                chars.next();
            }
            _ if until == Some(ch) => until = None,
            _ if until.is_some() => {}
            '<' if boundary => until = Some('>'),
            '"' | '\'' if boundary => until = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(chars.as_str());
                }
            }
            _ => {}
        }
        boundary = ch.is_whitespace();
    }
    None
}

fn inline(mut input: &str, references: &HashSet<&str>) -> String {
    let mut out = String::with_capacity(input.len());
    // Keep offsets into the output, not a recursive syntax tree. Unmatched or
    // excessively nested delimiters remain readable as literal punctuation.
    let mut open: Vec<(usize, &str)> = Vec::new();
    while !input.is_empty() {
        if let Some(tail) = input.strip_prefix('\\')
            && let Some(ch) = tail.chars().next().filter(char::is_ascii_punctuation)
        {
            out.push(ch);
            input = &tail[1..];
            continue;
        }
        if input.starts_with('`') {
            let code = input.trim_start_matches('`');
            let ticks = &input[..input.len() - code.len()];
            if let Some((value, tail)) = code.split_once(ticks) {
                out.push_str(value);
                input = tail;
                continue;
            }
            out.push_str(input);
            break;
        }
        if input.starts_with("<https://") || input.starts_with("<http://") {
            if let Some((_, tail)) = input.split_once('>') {
                out.push_str(DISABLED);
                input = tail;
                continue;
            }
            out.push_str(input);
            break;
        }
        if let Some(tail) = input.strip_prefix(']')
            && let Some(i) = open.iter().rposition(|(_, mark)| mark.ends_with('['))
        {
            let (start, mark) = open[i];
            open.truncate(i);
            let label = &out[start + mark.len()..];
            let rest = if tail.starts_with('(') {
                let Some(end) = after_destination(tail) else {
                    out.push_str(input);
                    break;
                };
                Some(end)
            } else if let Some((id, rest)) = tail.strip_prefix('[').and_then(|s| s.split_once(']'))
            {
                references
                    .contains(if id.is_empty() { label } else { id })
                    .then_some(rest)
            } else {
                references.contains(label).then_some(tail)
            };
            if let Some(rest) = rest {
                out.replace_range(start..start + mark.len(), "");
                if mark == "[" {
                    out.push_str(DISABLED);
                }
                input = rest;
                continue;
            }
        }
        if let Some(mark) = ["![", "[", "**", "__", "~~", "*", "_"]
            .into_iter()
            .find(|m| input.starts_with(*m))
        {
            let tail = &input[mark.len()..];
            if (mark.starts_with('_')
                && out.ends_with(char::is_alphanumeric)
                && tail.starts_with(char::is_alphanumeric))
                || (!mark.ends_with('[')
                    && out.ends_with(char::is_whitespace)
                    && tail.starts_with(char::is_whitespace))
            {
                out.push_str(mark);
                input = tail;
                continue;
            }
            if let Some(&(start, prior)) = open.last()
                && prior == mark
                && !mark.ends_with('[')
            {
                open.pop();
                out.replace_range(start..start + mark.len(), "");
                input = tail;
                continue;
            }
            if open.len() == 32 {
                open.remove(0);
            }
            open.push((out.len(), mark));
            out.push_str(mark);
            input = tail;
            continue;
        }
        let ch = input.chars().next().unwrap();
        out.push(ch);
        input = &input[ch.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_text_and_hides_destinations() {
        let source = "# 协议\r\n\r\n- **范围** [条款](https://example.invalid/a(b))\n\
                      + ![图例](file:///unused)\n1. `a_b`\n\n```txt\n  **原样**\n```\n结尾";
        assert_eq!(
            pages(source),
            ["协议\n\n• 范围 条款（链接已停用）\n• 图例\n1. a_b\n\n  **原样**\n\n结尾"]
        );
    }

    #[test]
    fn differentiates_citations_references_and_plain_punctuation() {
        let source = "[1][2] user_id_name 2 * 3 * 4\n[条文][a] ![图][b] [a]\n\
                      [a]: https://example.invalid/unused\n[b]: /unused.png\n\
                      [更多](<hidden)> \"标题 )\")完";
        assert_eq!(
            pages(source),
            [
                "[1][2] user_id_name 2 * 3 * 4\n条文（链接已停用） 图 a（链接已停用）\n更多（链接已停用）完"
            ]
        );
    }

    #[test]
    fn blanks_and_page_boundaries() {
        assert!(pages(" \t\r\n　\n").is_empty());
        let source = format!("首{}末", "\n".repeat(20_000));
        assert_eq!(pages(&source), ["首\n\n末"]);
        let source = format!("{}\n\n完", "甲".repeat(PAGE_SIZE - 1));
        assert_eq!(pages(&source), ["甲".repeat(PAGE_SIZE - 1), "完".into()]);
    }

    #[test]
    fn long_unicode_lines_and_deep_markup_keep_the_last_character() {
        let source = format!("{}末", "文🙂e\u{301}".repeat(10_000));
        let rendered = pages(&source);
        assert_eq!(rendered.concat(), source);
        assert!(rendered.iter().all(|s| s.chars().count() <= PAGE_SIZE));
        let source = format!(
            "{}x{}\n[未闭合]({}末",
            "[".repeat(10_000),
            "]".repeat(10_000),
            "(".repeat(50_000)
        );
        assert!(pages(&source).concat().ends_with("末"));
    }
}
