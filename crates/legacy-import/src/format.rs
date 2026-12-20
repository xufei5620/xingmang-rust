//! Borrow the package, including embedded image payloads, from the file
//! buffer. No asset location or workspace path becomes part of the board.
use crate::{ImportError, MAX_INPUT_BYTES};
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::value::RawValue;

const MAX_WORKFLOW_BYTES: usize = 20 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope<'a> {
    format: Option<&'a str>,
    package_version: Option<u32>,
    version: Option<u32>,
    id: Option<&'a str>,
    schema_version: Option<u32>,
    #[serde(borrow)]
    workflow: Option<&'a RawValue>,
    assets: Option<Vec<IgnoredAny>>,
    provenance: Option<Vec<IgnoredAny>>,
    licenses: Option<Vec<IgnoredAny>>,
}

#[derive(Deserialize)]
struct PackageImages<'a> {
    #[serde(borrow)]
    assets: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkflowHeader {
    schema_version: u32,
    name: String,
    nodes: Vec<IgnoredAny>,
    edges: Vec<IgnoredAny>,
    #[serde(default)]
    sequences: Vec<IgnoredAny>,
}

#[derive(Deserialize)]
pub(crate) struct Graph {
    pub nodes: Vec<OldNode>,
    pub edges: Vec<OldEdge>,
    #[serde(skip)]
    pub has_timeline: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OldNode {
    pub id: String,
    pub kind: String,
    pub definition_version: u64,
    pub parent_id: Option<String>,
    pub position: Position,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub data: Data,
}

#[derive(Deserialize, Clone, Copy)]
pub(crate) struct Position {
    pub x: f64,
    pub y: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Data {
    pub prompt: String,
    model: String,
    pub output_text: Option<String>,
    #[serde(default)]
    pub settings: Settings,
    pub result: Option<AssetRef>,
    #[serde(default)]
    pub candidate_asset_ids: Vec<IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AssetRef {
    pub kind: String,
    pub asset_id: Option<String>,
    pub mime_type: Option<String>,
    pub local_url: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Settings {
    pub title: Option<String>,
    pub text: Option<String>,
    pub style_prompt: Option<String>,
    pub adopted_asset_id: Option<IgnoredAny>,
    pub image_edit_mask: Option<IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OldEdge {
    pub id: String,
    pub source: String,
    pub target: String,
    pub source_handle: String,
    pub target_handle: String,
}

// The desktop schema counts JavaScript UTF-16 code units, the native format
// counts UTF-8 bytes. Check both instead of cutting a multibyte character.
pub(crate) fn valid_string(s: &str, limit: usize) -> bool {
    !s.contains('\0') && s.encode_utf16().count() <= limit
}

pub(crate) fn valid_id(s: &str) -> bool {
    !s.is_empty() && valid_string(s, 256)
}

impl OldNode {
    pub fn validate(&self) -> Result<(), ImportError> {
        if !valid_id(&self.id)
            || self.kind.is_empty()
            || !valid_string(&self.kind, 128)
            || self.definition_version == 0
            || self.parent_id.as_deref().is_some_and(|id| !valid_id(id))
        {
            return Err(ImportError("旧画布节点标识或类型无效"));
        }
        if [self.position.x, self.position.y]
            .iter()
            .any(|v| !v.is_finite() || v.abs() > 10_000_000.)
            || [self.width, self.height]
                .into_iter()
                .flatten()
                .any(|v| !(1.0..=100_000.0).contains(&v))
        {
            return Err(ImportError("旧画布节点的位置或尺寸超出支持范围"));
        }
        if !valid_string(&self.data.prompt, 100_000)
            || !valid_string(&self.data.model, 512)
            || self
                .data
                .output_text
                .as_deref()
                .is_some_and(|s| !valid_string(s, 32_000))
            || self
                .data
                .settings
                .title
                .as_deref()
                .is_some_and(|s| !valid_string(s, 10_000))
        {
            return Err(ImportError("旧画布节点文字无效或过长"));
        }
        Ok(())
    }
}

fn is_project_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-')
}

pub(crate) fn read(bytes: &[u8]) -> Result<(Graph, Vec<&RawValue>), ImportError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(ImportError("旧画布项目不能超过 96 MiB"));
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let content =
        std::str::from_utf8(bytes).map_err(|_| ImportError("旧画布项目须为 UTF-8 JSON"))?;
    if !content.trim_start().starts_with('{') {
        return Err(ImportError("请选择旧版 .xingcanvas 项目或工作流 JSON 文件"));
    }
    let envelope: Envelope<'_> =
        serde_json::from_str(content).map_err(|_| ImportError("旧画布项目 JSON 或文件头无效"))?;
    let workflow = match (
        envelope.format,
        envelope.package_version,
        envelope.version,
        envelope.schema_version,
    ) {
        (Some("xingmang-canvas-project"), Some(1), None, None) => {
            // The desktop exporter includes assets and provenance, while the
            // lightweight v1 exporter includes only license notices.
            match (&envelope.assets, &envelope.provenance, &envelope.licenses) {
                (Some(assets), Some(notices), None)
                    if assets.len() <= 64 && notices.len() <= 64 => {}
                (None, None, Some(notices)) if notices.len() <= 64 => {}
                _ => return Err(ImportError("旧画布项目的素材或来源清单无效")),
            }
            envelope.workflow
        }
        (None, None, Some(3), None) if envelope.id.is_some_and(is_project_id) => envelope.workflow,
        (None, None, None, Some(2)) if envelope.workflow.is_none() => None,
        _ => {
            return Err(ImportError(
                "仅支持旧版画布项目包 v1、本地项目记录 v3 或工作流 v2",
            ));
        }
    };
    if workflow.is_none() && envelope.schema_version.is_none() {
        return Err(ImportError("旧画布项目缺少工作流"));
    }
    let workflow = workflow.map_or(content, RawValue::get);
    if workflow.len() > MAX_WORKFLOW_BYTES {
        return Err(ImportError("旧画布工作流不能超过 20 MiB"));
    }
    if !workflow.trim_start().starts_with('{') {
        return Err(ImportError("旧画布工作流格式错误"));
    }

    // Count rows using zero-sized IgnoredAny entries before allocating the
    // typed graph. Large ignored arrays cannot inflate into a JSON value tree.
    let header: WorkflowHeader = serde_json::from_str(workflow)
        .map_err(|_| ImportError("旧画布工作流缺少版本、名称、节点或连线列表"))?;
    if header.schema_version != 2 {
        return Err(ImportError("只支持第 2 版画布工作流"));
    }
    if !valid_id(&header.name) || header.nodes.len() > 5_000 || header.edges.len() > 20_000 {
        return Err(ImportError(
            "工作流名称无效，或超过 5,000 个节点、20,000 条连线的上限",
        ));
    }
    let mut graph: Graph = serde_json::from_str(workflow)
        .map_err(|_| ImportError("旧画布的节点或连线字段格式错误"))?;
    graph.has_timeline = !header.sequences.is_empty();
    // Only a recognized v1 desktop container may supply image bytes. The
    // envelope pass already bounded this array to 64 before allocation.
    let images =
        if envelope.format.is_some() && envelope.assets.is_some_and(|assets| !assets.is_empty()) {
            serde_json::from_str::<PackageImages<'_>>(content)
                .map_err(|_| ImportError("旧画布项目的素材清单无效"))?
                .assets
        } else {
            Vec::new()
        };
    Ok((graph, images))
}
