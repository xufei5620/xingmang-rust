//! The file boundary deliberately excludes window size, revision, demo settings,
//! undo history and deleted nodes. Links and selection use zero-based file indices.
use super::{Board, Node, PALETTES};
use serde::de::{SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::io::{self, Write};
use std::marker::PhantomData;

const SCHEMA: &str = "xingmang.canvas";
const VERSION: u32 = 1;
pub const MAX_DOCUMENT_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_NODES: usize = 20_000;
pub const MAX_LINKS: usize = 100_000;
pub const MAX_NAME_BYTES: usize = 1024;
pub const MAX_TEXT_BYTES: usize = 256 * 1024;
const MAX_COORD: f64 = 1.0e12;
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

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document<N> {
    schema: String,
    version: u32,
    view: Camera,
    selection: Option<usize>,
    nodes: Items<N, MAX_NODES>,
    links: Items<(usize, usize), MAX_LINKS>,
}

fn valid_position(x: f64, y: f64) -> bool {
    x.abs() <= MAX_COORD && y.abs() <= MAX_COORD
}

fn check_node(i: usize, n: &Node) -> Result<(), DocumentError> {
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
    Ok(())
}

impl<N> Document<N> {
    fn check_graph(&self) -> Result<(), DocumentError> {
        if self.schema != SCHEMA {
            return Err(DocumentError::Schema);
        }
        if self.version != VERSION {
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
struct Output(Vec<u8>);
impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_DOCUMENT_BYTES - self.0.len() {
            return Err(io::Error::other("画布文件过大"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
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
        snapshot
    }

    /// Save live nodes without changing in-memory undo indices.
    pub fn encode(&self) -> Result<Vec<u8>, DocumentError> {
        let doc = self.document(|node| node);
        doc.check_graph()?;
        for (i, node) in doc.nodes.0.iter().enumerate() {
            check_node(i, node)?;
        }
        let mut output = Output(Vec::new());
        serde_json::to_writer(&mut output, &doc).map_err(|_| DocumentError::TooLarge)?;
        Ok(output.0)
    }

    /// Decode into a fresh board. Resizing the window must not refit a saved view.
    pub fn decode(bytes: &[u8]) -> Result<Self, DocumentError> {
        if bytes.len() > MAX_DOCUMENT_BYTES {
            return Err(DocumentError::TooLarge);
        }
        let doc: Document<Node> = serde_json::from_slice(bytes).map_err(|err| {
            // Do not echo user input (including arbitrary field names) in UI errors.
            DocumentError::Malformed {
                line: err.line(),
                column: err.column(),
            }
        })?;
        doc.check_graph()?;
        for (i, n) in doc.nodes.0.iter().enumerate() {
            check_node(i, n)?;
        }
        let mut board = Self::blank();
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
