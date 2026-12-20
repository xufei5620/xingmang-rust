//! The file boundary deliberately excludes window size, revision, demo settings,
//! undo history and deleted nodes. Links and selection use zero-based file indices.
use super::groups::Groups;
use super::pictures::{picture_node, valid_media_id};
use super::{Board, Kind, MAX_PICTURE_BYTES, MAX_PICTURES, Node, PALETTES};
use serde::de::{SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::io::{self, Write};
use std::marker::PhantomData;
use xingmang_media::Picture;

const SCHEMA: &str = "xingmang.canvas";
const VERSION: u32 = 1;
const PICTURE_VERSION: u32 = 2;
const GROUP_VERSION: u32 = 3;
pub const MAX_DOCUMENT_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_NODES: usize = 20_000;
pub const MAX_LINKS: usize = 100_000;
pub const MAX_NAME_BYTES: usize = 1024;
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
pub(super) const MAX_COORD: f64 = 1.0e12;
const MAX_SIZE: f64 = 1.0e6;

#[derive(Debug, PartialEq, Eq)]
pub enum DocumentError {
    TooLarge,
    Malformed { line: usize, column: usize },
    Schema,
    Version(u32),
    View,
    TooManyNodes,
    TooManyLinks,
    Geometry(usize),
    Content(usize),
    Art(usize),
    Link(usize),
    Selection,
    PictureTarget,
    PictureReference(usize),
    PictureMissing,
    PictureFormat,
    PictureVersion,
    DuplicatePicture,
    UnusedPicture,
    TooManyPictures,
    PictureBytes,
    HistoryBytes,
    GroupVersion,
    Group(usize),
    GroupDepth,
    GroupSelection,
    GroupLayout,
    Locked(usize),
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(f, "画布文件不能超过 32 MiB"),
            Self::Malformed { line, column } => {
                write!(f, "画布文件格式错误，位于第 {line} 行第 {column} 列")
            }
            Self::Schema => write!(f, "请选择星芒画布文件"),
            Self::Version(version) => write!(f, "暂不支持版本 {version} 的画布文件"),
            Self::View => write!(f, "画布中心坐标或缩放比例超出范围"),
            Self::TooManyNodes => write!(f, "画布最多支持 {MAX_NODES} 个节点"),
            Self::TooManyLinks => write!(f, "画布最多支持 {MAX_LINKS} 条连线"),
            Self::Geometry(i) => write!(f, "第 {} 个节点的位置或尺寸超出范围", i + 1),
            Self::Content(i) => write!(f, "第 {} 个节点的标题或正文过长或含有空字符", i + 1),
            Self::Art(i) => write!(f, "第 {} 个节点的配色编号无效", i + 1),
            Self::Link(i) => write!(f, "第 {} 条连线的端点无效或连线重复", i + 1),
            Self::Selection => write!(f, "选中的节点不存在"),
            Self::PictureTarget => write!(f, "请先选择图像或预览节点"),
            Self::PictureReference(i) => write!(f, "第 {} 个节点的图片引用无效", i + 1),
            Self::PictureMissing => write!(f, "画布缺少节点引用的图片"),
            Self::PictureFormat => write!(f, "图片数据损坏，或图片类型、校验值不匹配"),
            Self::PictureVersion => write!(f, "画布版本与图片数据不匹配"),
            Self::DuplicatePicture => write!(f, "画布中存在重复的图片编号"),
            Self::UnusedPicture => write!(f, "画布中存在没有节点引用的图片"),
            Self::TooManyPictures => write!(f, "画布最多支持 {MAX_PICTURES} 张不同的图片"),
            Self::PictureBytes => write!(f, "画布内的原图总大小不能超过 20 MiB"),
            Self::HistoryBytes => write!(f, "本次操作需要的撤销空间超过 8 MiB，请分批处理"),
            Self::GroupVersion => write!(f, "画布版本与分组、锁定或禁用标记不匹配"),
            Self::Group(i) => write!(
                f,
                "第 {} 个节点的分组无效，组标题不能连接或作为普通节点编辑",
                i + 1
            ),
            Self::GroupDepth => write!(
                f,
                "分组不能嵌套超过 {} 层或形成循环",
                super::MAX_GROUP_DEPTH
            ),
            Self::GroupSelection => write!(f, "请选择同一层级中的节点成组，或选择一个组标题解组"),
            Self::GroupLayout => write!(f, "请先选中组内节点进行布局，或解组后再试"),
            Self::Locked(i) => write!(f, "请先解锁第 {} 个节点或其父组", i + 1),
        }
    }
}
impl std::error::Error for DocumentError {}

// Stop oversized lists during parsing. Even a small input can contain millions
// of short integer pairs and would otherwise allocate a large intermediate Vec.
#[derive(Serialize)]
#[serde(transparent)]
struct Items<T, const LIMIT: usize>(Vec<T>);

impl<'de, T: Deserialize<'de>, const LIMIT: usize> Deserialize<'de> for Items<T, LIMIT> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct List<T, const LIMIT: usize>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>, const LIMIT: usize> Visitor<'de> for List<T, LIMIT> {
            type Value = Items<T, LIMIT>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "长度不超过 {LIMIT} 的数组")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(value) = seq.next_element()? {
                    if values.len() == LIMIT {
                        return Err(serde::de::Error::invalid_length(LIMIT + 1, &self));
                    }
                    values.push(value);
                }
                Ok(Items(values))
            }
        }
        d.deserialize_seq(List::<T, LIMIT>(PhantomData))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Camera {
    x: f64,
    y: f64,
    z: f64,
}

// Preserve field presence until we know the document version. A legacy file
// cannot smuggle even explicit false/null v3 fields past the version check.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FileNode {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    name: String,
    text: String,
    kind: Kind,
    art: usize,
    #[serde(default)]
    missing_media: bool,
    media_id: Option<String>,
    #[serde(default, deserialize_with = "present")]
    group_id: Option<Option<u32>>,
    #[serde(default, deserialize_with = "present")]
    parent_group: Option<Option<u32>>,
    #[serde(default, deserialize_with = "present")]
    locked: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    disabled: Option<bool>,
}

impl From<FileNode> for Node {
    fn from(n: FileNode) -> Self {
        Self {
            x: n.x,
            y: n.y,
            w: n.w,
            h: n.h,
            name: n.name,
            text: n.text,
            kind: n.kind,
            art: n.art,
            missing_media: n.missing_media,
            media_id: n.media_id,
            group_id: n.group_id.flatten(),
            parent_group: n.parent_group.flatten(),
            locked: n.locked.unwrap_or(false),
            disabled: n.disabled.unwrap_or(false),
            hidden: false,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EmbeddedPicture {
    bytes_base64: String,
    mime_type: String,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document<N> {
    schema: String,
    version: u32,
    view: Camera,
    selection: Option<usize>,
    nodes: Items<N, MAX_NODES>,
    links: Items<(usize, usize), MAX_LINKS>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pictures: Option<Items<EmbeddedPicture, MAX_PICTURES>>,
}

pub(super) fn valid_position(x: f64, y: f64) -> bool {
    x.abs() <= MAX_COORD && y.abs() <= MAX_COORD
}

pub(super) fn check_node(i: usize, n: &Node) -> Result<(), DocumentError> {
    if !valid_position(n.x, n.y)
        || !(1.0..=MAX_SIZE).contains(&n.w)
        || !(1.0..=MAX_SIZE).contains(&n.h)
    {
        return Err(DocumentError::Geometry(i));
    }
    if n.name.len() > MAX_NAME_BYTES
        || n.text.len() > MAX_TEXT_BYTES
        || n.name.contains('\0')
        || n.text.contains('\0')
    {
        return Err(DocumentError::Content(i));
    }
    if n.art >= PALETTES.len() {
        return Err(DocumentError::Art(i));
    }
    if let Some(id) = &n.media_id
        && (!picture_node(n) || n.missing_media || !valid_media_id(id))
    {
        return Err(DocumentError::PictureReference(i));
    }
    Ok(())
}

fn picture_ids<'a>(
    nodes: impl Iterator<Item = &'a Node>,
) -> Result<BTreeSet<&'a str>, DocumentError> {
    let mut ids = BTreeSet::new();
    for (i, node) in nodes.enumerate() {
        check_node(i, node)?;
        if let Some(id) = node.media_id.as_deref() {
            ids.insert(id);
            if ids.len() > MAX_PICTURES {
                return Err(DocumentError::TooManyPictures);
            }
        }
    }
    Ok(ids)
}

impl<N> Document<N> {
    fn check_graph(&self) -> Result<(), DocumentError> {
        if self.schema != SCHEMA {
            return Err(DocumentError::Schema);
        }
        if !matches!(self.version, VERSION | PICTURE_VERSION | GROUP_VERSION) {
            return Err(DocumentError::Version(self.version));
        }
        if !valid_position(self.view.x, self.view.y) || !(0.01..=2.5).contains(&self.view.z) {
            return Err(DocumentError::View);
        }
        let count = self.nodes.0.len();
        if count > MAX_NODES {
            return Err(DocumentError::TooManyNodes);
        }
        if self.links.0.len() > MAX_LINKS {
            return Err(DocumentError::TooManyLinks);
        }
        if self.selection.is_some_and(|index| index >= count) {
            return Err(DocumentError::Selection);
        }
        let mut unique = HashSet::with_capacity(self.links.0.len());
        for (i, &(a, b)) in self.links.0.iter().enumerate() {
            if a >= count || b >= count || a == b || !unique.insert((a, b)) {
                return Err(DocumentError::Link(i));
            }
        }
        Ok(())
    }
}

// The encoded length includes JSON escaping. Enforce the byte limit while
// writing instead of first allocating a potentially much larger buffer.
struct Output<W> {
    writer: W,
    remaining: usize,
}

#[derive(Clone, Copy)]
enum WriteMode<'a> {
    Save,
    Measure(Option<&'a Picture>),
    Paste(&'a BTreeMap<String, Picture>),
}
impl<W: Write> Write for Output<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.remaining {
            return Err(io::Error::other("画布文件过大"));
        }
        let written = self.writer.write(bytes)?;
        self.remaining -= written;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}

impl Board {
    /// Share index compaction between direct serialization and background saves.
    /// Invalid references must remain invalid so a snapshot cannot hide errors.
    fn document<'a, N>(&'a self, mut copy_node: impl FnMut(&'a Node) -> N) -> Document<N> {
        let mut remap = vec![None; self.nodes.len()];
        let mut nodes = Vec::new();
        for (i, node) in self.visible_nodes() {
            remap[i] = Some(nodes.len());
            nodes.push(copy_node(node));
        }
        let mut links = Vec::new();
        for &(a, b) in &self.links {
            match (remap.get(a), remap.get(b)) {
                (Some(Some(source)), Some(Some(target))) => links.push((*source, *target)),
                (None, _) | (_, None) => links.push((a, b)),
                _ => {}
            }
        }
        let selection = self
            .selection
            .and_then(|i| remap.get(i).copied().unwrap_or(Some(i)));
        Document {
            schema: SCHEMA.into(),
            version: VERSION,
            view: Camera {
                x: self.view.x,
                y: self.view.y,
                z: self.view.z,
            },
            selection,
            nodes: Items(nodes),
            links: Items(links),
            pictures: None,
        }
    }

    /// Capture a self-contained board for background encoding. No edit history
    /// or tombstones are copied, and validation still occurs on the save thread.
    pub fn snapshot(&self) -> Self {
        let mut snapshot = Self {
            view: self.view,
            snap_fit: false,
            content_id: self.content_id,
            last_issued_id: self.last_issued_id,
            ..Self::blank()
        };
        if self.nodes.iter().all(|node| !node.hidden) {
            snapshot.nodes = self.nodes.clone();
            snapshot.links = self.links.clone();
            snapshot.selection = self.selection;
        } else {
            let doc = self.document(Node::clone);
            snapshot.nodes = doc.nodes.0;
            snapshot.links = doc.links.0;
            snapshot.selection = doc.selection;
        }
        for id in snapshot.nodes.iter().filter_map(|n| n.media_id.as_ref()) {
            if !snapshot.pictures.contains_key(id)
                && let Some(picture) = self.picture(id)
            {
                snapshot.pictures.insert(id.clone(), picture.clone());
            }
        }
        snapshot
    }

    fn write_document(
        &self,
        mut doc: Document<&Node>,
        mode: WriteMode<'_>,
        writer: impl Write,
    ) -> Result<(), DocumentError> {
        doc.check_graph()?;
        if doc
            .nodes
            .0
            .iter()
            .any(|n| n.group_id.is_some() || n.parent_group.is_some() || n.locked || n.disabled)
        {
            doc.version = GROUP_VERSION;
            check_groups(&doc.nodes.0, &doc.links.0)?;
        }
        let ids = picture_ids(doc.nodes.0.iter().copied())?;
        let mut raw_bytes = 0;
        let mut remaining = MAX_DOCUMENT_BYTES;
        if !matches!(mode, WriteMode::Save) {
            // Selection and camera are not history edits. Measure with
            // fixed short values, reserving space for any future camera
            // (three f64 values, <= 25 bytes each) and five-digit index.
            doc.view = Camera {
                x: 0.,
                y: 0.,
                z: 1.,
            };
            doc.selection = None;
            remaining -= 72;
        }
        let mut pictures = Vec::with_capacity(ids.len());
        for id in ids {
            let picture = match mode {
                WriteMode::Save => None,
                WriteMode::Measure(candidate) => candidate.filter(|p| p.id() == id),
                WriteMode::Paste(pictures) => pictures.get(id),
            }
            .or_else(|| self.picture(id))
            .ok_or(DocumentError::PictureMissing)?;
            raw_bytes += picture.original().len();
            if raw_bytes > MAX_PICTURE_BYTES {
                return Err(DocumentError::PictureBytes);
            }
            // The Base64 alphabet never needs JSON escaping. During an edit
            // count the exact payload size without encoding or copying images.
            let bytes_base64 = if !matches!(mode, WriteMode::Save) {
                let encoded_size = picture.original().len().div_ceil(3) * 4;
                remaining = remaining
                    .checked_sub(encoded_size)
                    .ok_or(DocumentError::TooLarge)?;
                String::new()
            } else {
                picture.encoded()
            };
            pictures.push(EmbeddedPicture {
                bytes_base64,
                mime_type: picture.mime().to_owned(),
                sha256: id.to_owned(),
            });
        }
        if !pictures.is_empty() {
            doc.version = doc.version.max(PICTURE_VERSION);
            doc.pictures = Some(Items(pictures));
        }
        serde_json::to_writer(Output { writer, remaining }, &doc)
            .map_err(|_| DocumentError::TooLarge)
    }

    // A conservative upper bound for the current schema avoids serialization
    // on ordinary edits. Six bytes cover any JSON escape; the fixed portions
    // include keys, punctuation, finite numbers, IDs, and array separators.
    // Counting both old and new nodes and even pending pictures is safe: a
    // near-limit result falls through to the exact, compacted document below.
    fn fits_without_serializing(&self, added: Option<&Node>, picture: Option<&Picture>) -> bool {
        let mut upper = 512 + (self.links.len() + 1) * 16;
        for n in self.nodes.iter().chain(added) {
            if !n.hidden {
                upper += 512 + 6 * (n.name.len() + n.text.len());
            }
        }
        for p in self.pictures().chain(picture) {
            upper += 256 + 6 * p.mime().len() + p.original().len().div_ceil(3) * 4;
        }
        upper <= MAX_DOCUMENT_BYTES
    }

    fn file_index(&self, index: usize) -> usize {
        self.nodes[..index].iter().filter(|n| !n.hidden).count()
    }

    pub(super) fn check_node_change(
        &self,
        index: usize,
        replacement: &Node,
        picture: Option<&Picture>,
    ) -> Result<(), DocumentError> {
        // Removing a visible node also removes its incident links from the
        // document and can never increase the saved size.
        if replacement.hidden {
            return Ok(());
        }
        check_node(index, replacement)?;
        if let Some(id) = replacement.media_id.as_deref()
            && picture.is_none_or(|p| p.id() != id)
            && self.picture(id).is_none()
        {
            return Err(DocumentError::PictureMissing);
        }
        if self.fits_without_serializing(Some(replacement), picture) {
            return Ok(());
        }
        let mut doc = self.document(|node| node);
        if index == self.nodes.len() {
            doc.nodes.0.push(replacement);
        } else {
            doc.nodes.0[self.file_index(index)] = replacement;
        }
        self.write_document(doc, WriteMode::Measure(picture), io::sink())
    }

    pub(super) fn check_added_link(&self, (a, b): (usize, usize)) -> Result<(), DocumentError> {
        if self.links.len() >= MAX_LINKS && self.visible_links().count() >= MAX_LINKS {
            return Err(DocumentError::TooManyLinks);
        }
        if self.fits_without_serializing(None, None) {
            return Ok(());
        }
        let mut doc = self.document(|node| node);
        doc.links.0.push((self.file_index(a), self.file_index(b)));
        self.write_document(doc, WriteMode::Measure(None), io::sink())
    }

    pub(super) fn check_position_batch(&self) -> Result<(), DocumentError> {
        if self.fits_without_serializing(None, None) {
            return Ok(());
        }
        self.write_document(self.document(|n| n), WriteMode::Measure(None), io::sink())
    }

    pub(super) fn check_group_change(&self) -> Result<(), DocumentError> {
        self.write_document(self.document(|n| n), WriteMode::Measure(None), io::sink())
    }

    pub(super) fn check_fragment(
        &self,
        nodes: &[Node],
        links: &[(usize, usize)],
        pictures: &BTreeMap<String, Picture>,
    ) -> Result<(), DocumentError> {
        let mut doc = self.document(|n| n);
        // Incoming links can start on the existing board. Compact both the
        // old and the proposed slots in one pass, including gaps from deletes.
        let mut remap = vec![None; self.nodes.len()];
        for (file_id, (slot, _)) in self.visible_nodes().enumerate() {
            remap[slot] = Some(file_id);
        }
        let base = doc.nodes.0.len();
        remap.extend((base..base + nodes.len()).map(Some));
        doc.nodes.0.extend(nodes);
        for &(a, b) in links {
            let (Some(Some(source)), Some(Some(target))) = (remap.get(a), remap.get(b)) else {
                return Err(DocumentError::Link(doc.links.0.len()));
            };
            doc.links.0.push((*source, *target));
        }
        self.write_document(doc, WriteMode::Paste(pictures), io::sink())
    }

    /// Save live nodes without changing in-memory undo indices.
    pub fn encode(&self) -> Result<Vec<u8>, DocumentError> {
        let mut bytes = Vec::new();
        self.write_document(self.document(|node| node), WriteMode::Save, &mut bytes)?;
        Ok(bytes)
    }

    fn restore_pictures(&mut self, doc: &Document<Node>) -> Result<(), DocumentError> {
        let ids = picture_ids(doc.nodes.0.iter())?;
        if doc.version == GROUP_VERSION && ids.is_empty() && doc.pictures.is_none() {
            return Ok(());
        }
        if doc.version == VERSION {
            if !ids.is_empty() || doc.pictures.is_some() {
                return Err(DocumentError::PictureVersion);
            }
            return Ok(());
        }
        let records = &doc
            .pictures
            .as_ref()
            .ok_or(DocumentError::PictureMissing)?
            .0;
        if records.is_empty() && ids.is_empty() {
            return Err(DocumentError::PictureVersion);
        }
        // Check the complete reference set before decoding any large payloads.
        let mut seen = HashSet::new();
        for record in records {
            if !seen.insert(record.sha256.as_str()) {
                return Err(DocumentError::DuplicatePicture);
            }
            if !ids.contains(record.sha256.as_str()) {
                return Err(DocumentError::UnusedPicture);
            }
        }
        if seen.len() != ids.len() {
            return Err(DocumentError::PictureMissing);
        }
        let mut remaining = MAX_PICTURE_BYTES;
        for record in records {
            if record.bytes_base64.len() > remaining.div_ceil(3) * 4 {
                return Err(DocumentError::PictureBytes);
            }
            let picture =
                Picture::from_base64(&record.bytes_base64, &record.mime_type, &record.sha256)
                    .map_err(|_| DocumentError::PictureFormat)?;
            if picture.id() != record.sha256 || picture.mime() != record.mime_type {
                return Err(DocumentError::PictureFormat);
            }
            remaining = remaining
                .checked_sub(picture.original().len())
                .ok_or(DocumentError::PictureBytes)?;
            self.pictures.insert(record.sha256.clone(), picture);
        }
        Ok(())
    }

    /// Decode into a fresh board. Resizing the window must not refit a saved view.
    pub fn decode(bytes: &[u8]) -> Result<Self, DocumentError> {
        if bytes.len() > MAX_DOCUMENT_BYTES {
            return Err(DocumentError::TooLarge);
        }
        let doc: Document<FileNode> = serde_json::from_slice(bytes).map_err(|err| {
            // Do not echo user input (including arbitrary field names) in UI errors.
            DocumentError::Malformed {
                line: err.line(),
                column: err.column(),
            }
        })?;
        doc.check_graph()?;
        if doc.version != GROUP_VERSION
            && doc.nodes.0.iter().any(|n| {
                n.group_id.is_some()
                    || n.parent_group.is_some()
                    || n.locked.is_some()
                    || n.disabled.is_some()
            })
        {
            return Err(DocumentError::GroupVersion);
        }
        let doc = Document::<Node> {
            schema: doc.schema,
            version: doc.version,
            view: doc.view,
            selection: doc.selection,
            nodes: Items(doc.nodes.0.into_iter().map(Node::from).collect()),
            links: doc.links,
            pictures: doc.pictures,
        };
        if doc.version == GROUP_VERSION {
            let nodes: Vec<_> = doc.nodes.0.iter().collect();
            check_groups(&nodes, &doc.links.0)?;
        }
        let mut board = Self::blank();
        board.restore_pictures(&doc)?;
        board.nodes = doc.nodes.0;
        board.links = doc.links.0;
        board.selection = doc.selection;
        board.view.x = doc.view.x;
        board.view.y = doc.view.y;
        board.view.z = doc.view.z;
        board.snap_fit = false;
        Ok(board)
    }
}

// Call after graph validation: both endpoints refer to live document slots.
fn check_groups(nodes: &[&Node], links: &[(usize, usize)]) -> Result<(), DocumentError> {
    Groups::build(nodes.iter().copied().enumerate())?;
    for (i, &(a, b)) in links.iter().enumerate() {
        if nodes[a].group_id.is_some() || nodes[b].group_id.is_some() {
            return Err(DocumentError::Link(i));
        }
    }
    Ok(())
}
