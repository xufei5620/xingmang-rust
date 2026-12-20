//! Borrow the package, including embedded image payloads, from the file
//! buffer. No asset location or workspace path becomes part of the board.
use crate::{ImportError, MAX_INPUT_BYTES};
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;

const MAX_WORKFLOW_BYTES: usize = 20 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Envelope<'a> {
    #[serde(borrow, default, deserialize_with = "provided")]
    format: Option<&'a str>,
    #[serde(default, deserialize_with = "provided")]
    package_version: Option<u32>,
    #[serde(default, deserialize_with = "provided")]
    version: Option<u32>,
    id: Option<&'a str>,
    #[serde(default, deserialize_with = "provided")]
    schema_version: Option<u32>,
    #[serde(borrow, default, deserialize_with = "provided")]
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
    #[serde(deserialize_with = "object_rows")]
    pub nodes: Vec<OldNode>,
    #[serde(deserialize_with = "object_rows")]
    pub edges: Vec<OldEdge>,
    #[serde(skip)]
    pub has_timeline: bool,
    #[serde(skip)]
    pub migration: Option<V1Migration>,
}

#[derive(Default)]
pub(crate) struct V1Migration {
    pub results: usize,
    pub unsupported_outputs: usize,
}

// A derived struct also accepts positional arrays. The legacy JSON reader
// requires records, particularly for v1 where every data field is optional.
fn parse_object<'de, T: Deserialize<'de>, E: serde::de::Error>(raw: &'de RawValue) -> Result<T, E> {
    if !raw.get().starts_with('{') {
        return Err(E::custom("expected a JSON object"));
    }
    serde_json::from_str(raw.get()).map_err(E::custom)
}

fn object<'de, D: Deserializer<'de>, T: Deserialize<'de>>(input: D) -> Result<T, D::Error> {
    parse_object(<&RawValue>::deserialize(input)?)
}

fn object_rows<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Vec<T>, D::Error> {
    // WorkflowHeader already checked both row counts before this allocation.
    Vec::<&RawValue>::deserialize(input)?
        .into_iter()
        .map(parse_object)
        .collect()
}

// A missing field is allowed. An explicit null must not silently detach a
// child from its group or discard a supplied label or dimension.
fn provided<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

// The v1 migrator replaces this field regardless of its previous contents.
// In v2 a missing, ill-typed or zero version must still fail validation.
fn definition_version<'de, D: Deserializer<'de>>(input: D) -> Result<u64, D::Error> {
    let raw = <&RawValue>::deserialize(input)?;
    Ok(serde_json::from_str(raw.get()).unwrap_or(0))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OldNode {
    pub id: String,
    pub kind: String,
    #[serde(default, deserialize_with = "definition_version")]
    pub definition_version: u64,
    #[serde(default, deserialize_with = "provided")]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub disabled: bool,
    #[serde(deserialize_with = "object")]
    pub position: Position,
    #[serde(default, deserialize_with = "provided")]
    pub width: Option<f64>,
    #[serde(default, deserialize_with = "provided")]
    pub height: Option<f64>,
    #[serde(deserialize_with = "object")]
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
    #[serde(default, deserialize_with = "provided")]
    pub prompt: Option<String>,
    #[serde(default, deserialize_with = "provided")]
    model: Option<String>,
    // The model routing override is unrelated to canvas membership.
    #[serde(default, deserialize_with = "provided")]
    pub group: Option<String>,
    #[serde(default, deserialize_with = "provided")]
    pub output_text: Option<String>,
    #[serde(default, deserialize_with = "object")]
    pub settings: Settings,
    #[serde(default, deserialize_with = "object")]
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
    #[serde(default, deserialize_with = "provided")]
    task_id: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Settings {
    #[serde(default, deserialize_with = "provided")]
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

pub(crate) fn valid_asset_id(id: &str) -> bool {
    id.len() == 43
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

impl OldNode {
    pub fn validate(&self) -> Result<(), ImportError> {
        if !valid_id(&self.id)
            || self.kind.is_empty()
            || !valid_string(&self.kind, 128)
            || !(1..=10_000).contains(&self.definition_version)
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
        if self
            .data
            .prompt
            .as_deref()
            .is_none_or(|s| !valid_string(s, 100_000))
            || self
                .data
                .model
                .as_deref()
                .is_none_or(|s| !valid_string(s, 512))
            || self
                .data
                .group
                .as_deref()
                .is_some_and(|s| !valid_string(s, 128))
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

// Match migrateWorkflowDocument followed by the legacy v2 reader. Only the
// document name, nodes and edges survive that migration. Runtime fields and
// remote URLs are never deserialized into the native graph.
fn migrate_v1(nodes: &mut [OldNode]) -> Result<V1Migration, ImportError> {
    let mut report = V1Migration::default();
    for node in nodes {
        node.definition_version = 1;
        let data = &mut node.data;
        data.prompt.get_or_insert_default();
        data.model.get_or_insert_default();
        if !matches!(node.kind.as_str(), "text-generate" | "output")
            && data.output_text.take().is_some_and(|s| !s.is_empty())
        {
            report.unsupported_outputs += 1;
        }
        if node.width.is_some_and(|v| v < 80.) || node.height.is_some_and(|v| v < 40.) {
            return Err(ImportError("第 1 版工作流的节点尺寸小于旧版支持的下限"));
        }
        if let Some(mut result) = data.result.take() {
            if node.kind == "group"
                || !matches!(result.kind.as_str(), "image" | "video" | "audio")
                || result
                    .task_id
                    .as_deref()
                    .is_some_and(|s| !valid_string(s, 512))
            {
                return Err(ImportError("第 1 版工作流的素材类型、归属或任务标识无效"));
            }
            report.results += 1;
            let saved_asset = result.asset_id.as_deref().is_some_and(valid_asset_id)
                || result
                    .local_url
                    .as_deref()
                    .and_then(|url| url.strip_prefix("xingmang-asset://"))
                    .and_then(|path| path.split_once('/'))
                    .is_some_and(|(kind, id)| kind == result.kind && valid_asset_id(id));
            let saved_task = result.task_id.as_deref().is_some_and(|id| !id.is_empty());
            // Preserve the missing-media indication for a saved asset or an
            // unfinished job, never the identifier, a URL or resumable state.
            if saved_asset || saved_task {
                result.asset_id = None;
                result.local_url = None;
                result.mime_type = None;
                result.task_id = None;
                data.result = Some(result);
            }
        }
    }
    Ok(report)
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
        (None, None, None, Some(1 | 2)) if envelope.workflow.is_none() => None,
        _ => {
            return Err(ImportError(
                "仅支持旧版画布项目包 v1、本地项目记录 v3 或独立工作流 v1、v2",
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
    let bare_v1 = envelope.schema_version == Some(1);
    if header.schema_version != 2 && !bare_v1 {
        return Err(ImportError("旧版项目包和本地记录内必须是第 2 版画布工作流"));
    }
    if !valid_id(&header.name) || header.nodes.len() > 5_000 || header.edges.len() > 20_000 {
        return Err(ImportError(
            "工作流名称无效，或超过 5,000 个节点、20,000 条连线的上限",
        ));
    }
    let mut graph: Graph = serde_json::from_str(workflow)
        .map_err(|_| ImportError("旧画布的节点或连线字段格式错误"))?;
    graph.has_timeline = !header.sequences.is_empty();
    if bare_v1 {
        graph.migration = Some(migrate_v1(&mut graph.nodes)?);
    }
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
