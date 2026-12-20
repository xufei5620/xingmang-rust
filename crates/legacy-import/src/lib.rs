//! Read-only import of graph and text from earlier desktop canvas files.
//! The caller selects and reads the file. Nothing here resolves a URI,
//! starts a workflow, follows a path, or writes a project.
mod format;
mod pictures;

use format::{OldNode, Position, valid_id, valid_string};
use std::collections::{HashMap, HashSet};
use std::fmt;
use xingmang_canvas_core::{Board, DocumentError, Kind, MAX_NAME_BYTES, MAX_TEXT_BYTES, Node};

/// Bound the caller's file read too, before allocating a large buffer.
pub const MAX_INPUT_BYTES: usize = 96 * 1024 * 1024;

pub struct Imported {
    pub board: Board,
    pub warnings: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ImportError(&'static str);

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for ImportError {}

/// Import a v1 project package, v3 local project record or v2 workflow.
/// The board is independent of the original. Present warnings before saving.
pub fn import(bytes: &[u8]) -> Result<Imported, ImportError> {
    let (graph, images) = format::read(bytes)?;
    let mut indices = HashMap::with_capacity(graph.nodes.len());
    for (index, node) in graph.nodes.iter().enumerate() {
        node.validate()?;
        if indices.insert(node.id.as_str(), index).is_some() {
            return Err(ImportError("旧画布中有重复的节点标识"));
        }
    }

    let positions = absolute_positions(&graph.nodes, &indices)?;
    let mut board = Board::blank();
    let mut groups = 0;
    let mut unsupported = 0;
    let mut transforms = 0;
    for (old, pos) in graph.nodes.iter().zip(positions) {
        // Old saves omit dimensions for cards that were never resized.
        let (kind, label, default_w, default_h) = match old.kind.as_str() {
            "text" => (Kind::Prompt, "文本", 240., 180.),
            "prompt" => (Kind::Prompt, "提示词", 288., 176.),
            "text-generate" => (Kind::Prompt, "生成文本", 320., 360.),
            "note" => (Kind::Prompt, "便签", 260., 180.),
            "image-input" => (Kind::Image, "图像素材", 280., 340.),
            "image" | "image-generate" => (Kind::Image, "生成图像", 280., 280.),
            "image-edit" => (Kind::Image, "编辑图像", 280., 280.),
            "image-crop" | "image-collage" | "image-grid-split" | "image-tile" | "image-layer"
            | "image-compare" | "image-panorama" | "frame-extract" => {
                transforms += 1;
                (Kind::Image, "图像处理结果", 280., 280.)
            }
            "output" => (Kind::Preview, "输出", 240., 182.),
            "gallery" => (Kind::Preview, "图库", 360., 300.),
            "group" => {
                groups += 1;
                (Kind::Prompt, "分组", 224., 64.)
            }
            other => {
                unsupported += 1;
                (Kind::Prompt, other, 224., 148.)
            }
        };
        let title = old
            .data
            .settings
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(label);
        if title.len() > MAX_NAME_BYTES {
            return Err(ImportError("节点标题超过新版 1 KiB 上限，未截断导入"));
        }

        // A full-size opaque group card would cover its children.
        let (width, height) = if old.kind == "group" {
            (default_w, default_h)
        } else {
            (
                old.width.unwrap_or(default_w),
                old.height.unwrap_or(default_h),
            )
        };
        let mut node = Node::new(pos.x, pos.y, width, height, title, kind, board.nodes.len());
        node.text = text_for(old)?;
        node.missing_media = matches!(kind, Kind::Image | Kind::Preview)
            || old.data.result.is_some()
            || !old.data.candidate_asset_ids.is_empty();
        board.nodes.push(node);
    }

    let mut edge_ids = HashSet::with_capacity(graph.edges.len());
    let mut pairs = HashSet::with_capacity(graph.edges.len());
    let mut skipped = 0;
    for edge in &graph.edges {
        if !valid_id(&edge.id)
            || !edge_ids.insert(&edge.id)
            || !valid_id(&edge.source_handle)
            || !valid_id(&edge.target_handle)
        {
            return Err(ImportError("旧画布的连线标识重复或端口无效"));
        }
        let (Some(&from), Some(&to)) = (
            indices.get(edge.source.as_str()),
            indices.get(edge.target.as_str()),
        ) else {
            return Err(ImportError("旧画布的连线指向不存在的节点"));
        };
        if from == to || !pairs.insert((from, to)) {
            skipped += 1;
        } else {
            board.links.push((from, to));
        }
    }
    board.selection = graph.nodes.iter().position(|n| n.kind != "group");
    board.fit();

    let mut warnings = vec![
        "副本保留静态节点图和文字。原工作流的模型、运行参数、端口、锁定状态和视图不会恢复。"
            .to_owned(),
    ];
    pictures::restore(&mut board, &graph.nodes, &images, &mut warnings);
    if transforms > 0 {
        warnings.push(format!(
            "{transforms} 个图像处理节点已转成静态图像节点，编辑步骤未恢复。"
        ));
    }
    if graph.has_timeline {
        warnings.push("未导入时间线、字幕和剪辑信息。".into());
    }
    if groups > 0 {
        warnings.push(format!(
            "{groups} 个分组已转成标题卡，子节点已换算为画布坐标。"
        ));
    }
    if unsupported > 0 {
        warnings.push(format!(
            "{unsupported} 个暂不支持的节点已转成文字占位，专用设置未保留。"
        ));
    }
    if skipped > 0 {
        warnings.push(format!("已略过 {skipped} 条自连线或方向相同的重复连线。"));
    }
    // A valid graph and 20 MiB of originals may together exceed the native
    // 32 MiB document budget after Base64 encoding. Fail before handing off.
    board.encode().map_err(|error| match error {
        DocumentError::TooLarge => ImportError("导入后的画布超过 32 MiB，请在旧版中拆分项目后重试"),
        _ => ImportError("导入结果无法保存为新版画布，原项目未改动"),
    })?;
    Ok(Imported { board, warnings })
}

fn text_for(node: &OldNode) -> Result<String, ImportError> {
    let data = &node.data;
    let mut text = String::new();
    let extra = match node.kind.as_str() {
        "note" => data.settings.text.as_deref(),
        "drama-bible" => data.settings.style_prompt.as_deref(),
        _ => None,
    };
    if let Some(body) = extra {
        if !valid_string(body, 100_000) {
            return Err(ImportError("旧画布便签或风格说明无效或过长"));
        }
        text.push_str(body);
    }
    for (label, section) in [
        ("提示词", data.prompt.as_str()),
        ("输出文字", data.output_text.as_deref().unwrap_or_default()),
    ] {
        if section.is_empty() {
            continue;
        }
        if !text.is_empty() {
            text.push_str(&format!("\n\n【{label}】\n"));
        }
        text.push_str(section);
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(ImportError("节点正文超过新版 256 KiB 上限，未截断导入"));
    }
    Ok(text)
}

// A group may appear after its children. Memoize completed paths so that a
// long chain takes linear time without a recursive walk on the UI thread.
fn absolute_positions(
    nodes: &[OldNode],
    indices: &HashMap<&str, usize>,
) -> Result<Vec<Position>, ImportError> {
    let mut absolute = vec![Position { x: 0., y: 0. }; nodes.len()];
    let mut visiting = vec![false; nodes.len()];
    let mut done = vec![false; nodes.len()];
    let mut path = Vec::new();
    for start in 0..nodes.len() {
        let mut cursor = start;
        let mut origin = loop {
            if done[cursor] {
                break absolute[cursor];
            }
            if visiting[cursor] {
                return Err(ImportError("旧画布存在循环嵌套的分组"));
            }
            visiting[cursor] = true;
            path.push(cursor);
            let Some(parent) = nodes[cursor].parent_id.as_deref() else {
                break Position { x: 0., y: 0. };
            };
            cursor = *indices
                .get(parent)
                .ok_or(ImportError("旧画布节点的父分组不存在"))?;
            if nodes[cursor].kind != "group" {
                return Err(ImportError("旧画布节点的父对象不是分组"));
            }
        };
        while let Some(index) = path.pop() {
            origin.x += nodes[index].position.x;
            origin.y += nodes[index].position.y;
            absolute[index] = origin;
            visiting[index] = false;
            done[index] = true;
        }
    }
    Ok(absolute)
}

#[cfg(test)]
mod tests;
