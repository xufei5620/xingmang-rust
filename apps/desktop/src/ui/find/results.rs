//! Keep only graph indices and match locations. Excerpts belong to the visible page.
use crate::board::{Board, Kind};
use std::ops::Range;

pub(super) const PAGE: usize = 20;
pub(super) const KINDS: [Kind; 4] = [Kind::Prompt, Kind::Image, Kind::Palette, Kind::Preview];

fn matches_type(kind: Kind, needle: &str) -> bool {
    let names: &[&str] = match kind {
        Kind::Prompt => &["文本节点", "提示词", "笔记", "prompt", "text"],
        Kind::Image => &["图像节点", "图片", "image"],
        Kind::Palette => &["色板节点", "调色板", "配色", "palette"],
        Kind::Preview => &["预览节点", "preview"],
    };
    names.iter().any(|name| name.contains(needle))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Hit {
    pub index: usize,
    pub body_at: Option<usize>,
}

#[derive(Default)]
pub(super) struct Results {
    pub quick: bool,
    pub query: String,
    pub items: Vec<Hit>,
    pub active: usize,
    revision: u64,
}

impl Results {
    pub fn search(&mut self, board: &Board, value: &str, quick: bool) {
        self.quick = quick;
        self.query = value.trim().to_lowercase();
        self.active = 0;
        self.rebuild(board);
    }

    pub fn refresh(&mut self, board: &Board) {
        if !self.quick
            && (board.revision != self.revision
                || self
                    .items
                    .get(self.active)
                    .is_some_and(|h| board.nodes.get(h.index).is_none_or(|n| n.hidden)))
        {
            self.rebuild(board);
        }
    }

    fn rebuild(&mut self, board: &Board) {
        self.revision = board.revision;
        self.items.clear();
        let needle = self.query.as_str();
        if self.quick {
            for (index, kind) in KINDS.into_iter().enumerate() {
                if matches_type(kind, needle) {
                    self.items.push(Hit {
                        index,
                        body_at: None,
                    });
                }
            }
        } else if !needle.is_empty() {
            // Chinese searches don't need to lowercase every prompt in the document.
            let fold = needle.chars().any(char::is_lowercase);
            let matches_group = "分组 group".contains(needle);
            let types = KINDS.map(|kind| matches_type(kind, needle));
            let mut ranked = Vec::new();
            for (index, n) in board.visible_nodes() {
                let title = n.name.trim();
                let lower;
                let title = if fold {
                    lower = title.to_lowercase();
                    lower.as_str()
                } else {
                    title
                };
                let mut hit = Hit {
                    index,
                    body_at: None,
                };
                let rank = if title == needle {
                    0
                } else if title.starts_with(needle) {
                    1
                } else if title.contains(needle) {
                    2
                } else if n.group_id.map_or(types[n.kind as usize], |_| matches_group) {
                    3
                } else if let Some(at) = body_match(&n.text, needle, fold) {
                    hit.body_at = Some(at);
                    4
                } else {
                    continue;
                };
                ranked.push((rank, n.name.as_str(), hit));
            }
            ranked.sort_unstable_by_key(|&(rank, name, hit)| (rank, name, hit.index));
            self.items.extend(ranked.into_iter().map(|(_, _, hit)| hit));
        }
        self.active = self.active.min(self.items.len().saturating_sub(1));
    }

    pub fn page(&self) -> Range<usize> {
        let start = self.active / PAGE * PAGE;
        start..(start + PAGE).min(self.items.len())
    }

    pub fn navigate(&mut self, key: &str) {
        let count = self.items.len();
        if count == 0 {
            return;
        }
        self.active = match key {
            "home" => 0,
            "end" => count - 1,
            "up" => (self.active + count - 1) % count,
            "down" => (self.active + 1) % count,
            "pageup" => self.active.saturating_sub(PAGE),
            "pagedown" => (self.active + PAGE).min(count - 1),
            _ => self.active,
        };
    }
}

fn body_match(text: &str, needle: &str, fold: bool) -> Option<usize> {
    if !fold {
        return text.find(needle);
    }
    let at = text.to_lowercase().find(needle)?;
    if text.is_ascii() {
        return Some(at);
    }
    // Lowercasing can change the byte length (e.g. İ). Keep the original UTF-8
    // boundary, even if the query matches part of an expanded character.
    let mut folded_end = 0;
    for (offset, ch) in text.char_indices() {
        folded_end += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        if folded_end > at {
            return Some(offset);
        }
    }
    None
}

pub(super) fn excerpt(text: &str, at: usize, query: &str) -> String {
    const RADIUS: usize = 16;
    let Some(before) = text.get(..at) else {
        return String::new();
    };
    let start = before
        .char_indices()
        .rev()
        .nth(RADIUS - 1)
        .map_or(0, |(i, _)| i);
    let end = text[at..]
        .char_indices()
        .nth(query.chars().count() + RADIUS)
        .map_or(text.len(), |(i, _)| at + i);
    let mut line = String::new();
    if start > 0 {
        line.push('…');
    }
    line.extend(
        text[start..end]
            .chars()
            .map(|ch| if ch.is_whitespace() { ' ' } else { ch }),
    );
    if end < text.len() {
        line.push('…');
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Node;

    fn node(name: &str, kind: Kind, text: &str) -> Node {
        let mut n = Node::new(0., 0., 224., 148., name, kind, 0);
        n.text = text.to_owned();
        n
    }

    fn indices(results: &Results) -> Vec<usize> {
        results.items.iter().map(|hit| hit.index).collect()
    }

    #[test]
    fn search_ranks_visible_nodes_once_and_preserves_board_indices() {
        let mut b = Board::blank();
        b.nodes = vec![
            node("窗前图像", Kind::Image, "图像"),
            node("图像", Kind::Image, "图像"),
            node("图像参考", Kind::Image, ""),
            node("标题", Kind::Prompt, "画面中的图像"),
            node("图像", Kind::Image, ""),
            node("星空", Kind::Image, ""),
        ];
        b.nodes[1].hidden = true;
        let mut list = Results::default();
        list.search(&b, "   ", false);
        assert!(list.items.is_empty());
        list.search(&b, " 图像 ", false);
        assert_eq!(indices(&list), [4, 2, 0, 5, 3]);
        assert_eq!(list.items.last().unwrap().body_at, Some("画面中的".len()));
        list.search(&b, "IMAGE", false);
        assert_eq!(list.items.len(), 4);
        assert!(!indices(&list).contains(&1));
    }

    #[test]
    fn excerpt_keeps_original_multibyte_text_after_case_expansion() {
        let text = format!(
            "İ{}🌗MiXeD\n{}",
            "很长的前文".repeat(130),
            "尾声".repeat(18)
        );
        let at = body_match(&text, "mixed", true).unwrap();
        assert_eq!(text.get(at..at + 5), Some("MiXeD"));
        let snippet = excerpt(&text, at, "mixed");
        assert!(snippet.starts_with('…') && snippet.ends_with('…'));
        assert!(snippet.contains("🌗MiXeD 尾声"));
        assert_eq!(excerpt("黑猫坐在窗边", 0, "黑猫"), "黑猫坐在窗边");
    }

    #[test]
    fn navigation_reaches_every_page_wraps_and_clamps_after_deletion() {
        let mut b = Board::blank();
        b.nodes = vec![node("商品图", Kind::Image, ""); 124];
        let mut list = Results::default();
        list.search(&b, "商品", false);
        let mut visited = Vec::new();
        loop {
            let page = list.page();
            assert!(page.len() <= 20);
            visited.extend(page.clone());
            if page.end == list.items.len() {
                break;
            }
            list.navigate("pagedown");
        }
        assert_eq!(visited, (0..124).collect::<Vec<_>>());
        list.navigate("home");
        list.navigate("pagedown");
        assert_eq!(list.active, 20);
        list.navigate("pageup");
        assert_eq!(list.active, 0);
        list.navigate("up");
        assert_eq!(list.active, 123);
        list.navigate("down");
        assert_eq!(list.active, 0);
        list.navigate("end");
        b.nodes[123].hidden = true;
        b.changed();
        list.refresh(&b);
        assert_eq!(list.items[list.active].index, 122);
        b.nodes.clear();
        list.refresh(&b);
        list.navigate("down");
        assert!(list.items.is_empty() && list.page().is_empty());
    }

    #[test]
    fn quick_insert_filters_only_supported_kinds_and_resets_selection() {
        let b = Board::new(0);
        let mut list = Results::default();
        list.search(&b, "", true);
        assert_eq!(indices(&list), [0, 1, 2, 3]);
        list.navigate("end");
        list.search(&b, "调色板", true);
        assert_eq!(list.active, 0);
        assert_eq!(KINDS[list.items[0].index], Kind::Palette);
        list.search(&b, "预览", true);
        assert_eq!(KINDS[list.items[0].index], Kind::Preview);
        list.search(&b, "山湖暮色", true);
        assert!(list.items.is_empty());
        list.search(&b, "山湖暮色", false);
        assert_eq!(indices(&list), [2]);
    }
}
