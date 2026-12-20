//! Read-only import of graph and text from earlier desktop canvas files.
//! The caller selects and reads the file. Nothing here resolves a URI,
//! starts a workflow, follows a path, or writes a project.
mod format;
mod groups;
mod pictures;

use format::{OldNode, valid_id, valid_string};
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

/// Import a v1 project package, v3 local project record or standalone v1/v2 workflow.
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

    let mut board = Board::blank();
    let mut groups = 0;
    let mut unsupported = 0;
    let mut unknown = HashSet::new();
    let mut transforms = 0;
    for (index, old) in graph.nodes.iter().enumerate() {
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
                (Kind::Prompt, "分组", 224., 48.)
            }
            other => {
                unsupported += 1;
                // The old registry knows these tools even though the native
                // editor can only show their text. Keep their links and flags.
                if !matches!(
                    other,
                    "video-input"
                        | "audio-input"
                        | "video-generate"
                        | "video"
                        | "router"
                        | "drama-bible"
                        | "drama-script"
                        | "drama-parse"
                        | "drama-character"
                        | "drama-scene"
                        | "drama-prop"
                        | "drama-shot"
                ) {
                    unknown.insert(index);
                }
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
        let pos = old.position;
        let mut node = Node::new(pos.x, pos.y, width, height, title, kind, index);
        if old.kind == "group" {
            // The workflow header limits the graph to 5,000 nodes.
            node.group_id = Some(index as u32 + 1);
        }
        node.text = text_for(old)?;
        node.missing_media = matches!(kind, Kind::Image | Kind::Preview)
            || old.data.result.is_some()
            || !old.data.candidate_asset_ids.is_empty();
        if node.group_id.is_some() && node.missing_media {
            return Err(ImportError("旧画布的分组标题不能承载素材或候选图"));
        }
        board.nodes.push(node);
    }
    let shifted = groups::restore(&mut board.nodes, &graph.nodes, &indices)?;

    let mut edge_ids = HashSet::with_capacity(graph.edges.len());
    let mut pairs = HashSet::with_capacity(graph.edges.len());
    let mut skipped = 0;
    let mut disconnected = 0;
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
        if board.nodes[from].group_id.is_some() || board.nodes[to].group_id.is_some() {
            return Err(ImportError("旧画布的分组标题没有端口，不能直接连接"));
        }
        if unknown.contains(&from) || unknown.contains(&to) {
            disconnected += 1;
        } else if from == to || !pairs.insert((from, to)) {
            skipped += 1;
        } else {
            board.links.push((from, to));
        }
    }
    board.selection = graph.nodes.iter().position(|n| n.kind != "group");
    board.fit();

    let mut warnings = vec![
        "副本保留静态节点图和文字。原工作流的模型、运行参数、端口、视图、项目元数据和未识别字段不会恢复。"
            .to_owned(),
    ];
    if let Some(report) = &graph.migration {
        warnings.push("已按第 1 版独立工作流迁移节点和连线。旧运行状态和错误信息未导入。".into());
        if report.results > 0 {
            warnings.push(format!(
                "{} 个节点带有旧素材结果。独立工作流不提供原图，未访问素材地址或恢复生成任务。",
                report.results
            ));
        }
        if report.unsupported_outputs > 0 {
            warnings.push(format!(
                "{} 个节点的类型不支持文字输出，已略过其额外输出字段。",
                report.unsupported_outputs
            ));
        }
    }
    pictures::restore(&mut board, &graph.nodes, &images, &mut warnings);
    // Hydrate the complete document before applying edit and run restrictions.
    // Keep only each node's own flags so unlocking a group can release children.
    for (index, (node, old)) in board.nodes.iter_mut().zip(&graph.nodes).enumerate() {
        node.locked = old.locked;
        node.disabled = old.disabled || unknown.contains(&index);
    }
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
            "已保留 {groups} 个分组及其层级。原分组框改用标题卡显示，框的尺寸和样式未保留。"
        ));
    }
    if shifted > 0 {
        warnings.push(format!(
            "为避免遮住组内内容，已向上移动 {shifted} 个组标题。普通节点的画布坐标未变。"
        ));
    }
    if graph
        .nodes
        .iter()
        .any(|n| n.data.group.as_deref().is_some_and(|s| !s.is_empty()))
    {
        warnings.push("节点的模型调用分组未导入。".into());
    }
    if unsupported > 0 {
        warnings.push(format!(
            "{unsupported} 个暂不支持的节点已转成文字占位，专用设置未保留。"
        ));
    }
    if !unknown.is_empty() {
        warnings.push(format!("已禁用 {} 个未知类型的占位节点。", unknown.len()));
    }
    if disconnected > 0 {
        warnings.push(format!("已略过未知节点关联的 {disconnected} 条连线。"));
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
        ("提示词", data.prompt.as_deref().unwrap_or_default()),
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

#[cfg(test)]
mod tests;
