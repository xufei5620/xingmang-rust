//! Document identity and storage transactions without window or account state.
//! The desktop chooses a path. An import never inherits a writable destination.
use crate::board::{Board, SCALES};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use xingmang_legacy_import as legacy;
use xingmang_storage as store;

pub enum Source {
    Native,
    Legacy,
    Backup,
}

pub struct Loaded {
    pub board: Board,
    pub project: Project,
    pub notes: Vec<String>,
}

/// Share the first native save/open bytes, without retaining its disk path.
/// Repeated saves advance the on-disk backup independently of this anchor.
#[derive(Clone)]
pub(crate) struct Initial {
    label: String,
    bytes: Arc<[u8]>,
}
impl Initial {
    pub(crate) fn review(self) -> Result<Loaded, String> {
        let board = Board::decode(&self.bytes).map_err(|e| e.to_string())?;
        let project = Project {
            label: format!("{} 初始副本", self.label),
            document: None,
            clean_id: None,
        };
        Ok(Loaded {
            board,
            project,
            notes: vec![
                "将打开本次载入或首次保存时的版本。请另存为新文件，当前磁盘文件和备份保持不变。"
                    .into(),
            ],
        })
    }
}

#[derive(Clone)]
pub struct Project {
    pub label: String,
    // Keep the path and comparison bytes inseparable. Without both we only create.
    document: Option<(PathBuf, Arc<[u8]>)>,
    clean_id: Option<u64>,
}

impl Project {
    pub fn example(index: usize) -> Self {
        let label = if index == 0 {
            "山海来信".into()
        } else {
            format!("{} 节点示例", SCALES[index])
        };
        Self {
            label,
            document: None,
            clean_id: Some(1),
        }
    }

    pub(crate) fn initial(&self) -> Option<Initial> {
        let (_, bytes) = self.document.as_ref()?;
        Some(Initial {
            label: self.label.clone(),
            bytes: bytes.clone(),
        })
    }
    pub fn dirty(&self, board: &Board) -> bool {
        Some(board.content_id()) != self.clean_id
    }

    pub fn path(&self) -> Option<&Path> {
        self.document.as_ref().map(|(p, _)| p.as_path())
    }

    pub fn dialog_directory(&self) -> PathBuf {
        let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        self.path()
            .and_then(|p| p.parent())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os(home).map(PathBuf::from))
            .unwrap_or_default()
    }

    pub fn suggestion(&self, copy: bool) -> String {
        let suffix = if copy && self.document.is_some() {
            " 副本"
        } else {
            ""
        };
        format!(
            "{}{suffix}.xmcanvas",
            self.label.chars().take(60).collect::<String>()
        )
    }

    /// Run on a worker with an immutable snapshot of the visible document.
    /// Passing a path is always Save As, even if a system dialog offered overwrite.
    pub fn write(&self, board: &Board, target: Option<PathBuf>) -> Result<Self, String> {
        let (path, expected) = match (target, &self.document) {
            (Some(path), _) => (destination(path)?, None),
            (None, Some((path, original))) => (path.clone(), Some(original.as_ref())),
            _ => return Err("请先选择保存位置。".into()),
        };
        let bytes = board.encode().map_err(|e| e.to_string())?;
        store::save(&path, &bytes, expected).map_err(|e| e.to_string())?;
        Ok(Self {
            label: title(&path),
            document: Some((path, bytes.into())),
            clean_id: Some(board.content_id()),
        })
    }
}

fn extension(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case(ext))
}

fn title(path: &Path) -> String {
    let s = path.file_stem().unwrap_or_default().to_string_lossy();
    let s: String = s.chars().filter(|c| !c.is_control()).collect();
    if s.trim().is_empty() {
        "未命名画布".into()
    } else {
        s
    }
}

fn destination(mut path: PathBuf) -> Result<PathBuf, String> {
    if !path.is_absolute() || path.file_name().is_none() {
        return Err("请选择本地画布文件。".into());
    }
    if !extension(&path, "xmcanvas") {
        if extension(&path, "xingcanvas") || extension(&path, "json") || extension(&path, "bak") {
            return Err("请使用新的文件名，保存为 .xmcanvas。".into());
        }
        // A dot can be part of a versioned project name. Do not strip it.
        path.as_mut_os_string().push(".xmcanvas");
    }
    Ok(path)
}

impl Loaded {
    pub(crate) fn recovered(bytes: &[u8]) -> Result<Self, String> {
        let board = Board::decode(bytes).map_err(|e| e.to_string())?;
        let mut notes = Vec::new();
        if let Some(node) = board.current().or_else(|| board.nodes.first()) {
            let title: String = node.name.chars().take(48).collect();
            notes.push(format!("节点示例「{title}」"));
        }
        notes.push("将打开独立副本。请另存为新文件，原草稿仍保留在恢复列表中。".into());
        Ok(Self {
            board,
            project: Project {
                label: "已恢复的画布".into(),
                document: None,
                clean_id: None,
            },
            notes,
        })
    }
    pub fn blank() -> Self {
        let board = Board::blank();
        let project = Project {
            label: "未命名画布".into(),
            document: None,
            clean_id: Some(board.content_id()),
        };
        Self {
            board,
            project,
            notes: vec![],
        }
    }

    pub fn sample() -> Self {
        Self {
            board: Board::new(0),
            project: Project::example(0),
            notes: vec![],
        }
    }

    pub fn open(path: &Path, legacy_only: bool) -> Result<Self, String> {
        let source = if extension(path, "json") || extension(path, "xingcanvas") {
            Source::Legacy
        } else if legacy_only {
            return Err("请选择旧版 .xingcanvas 工程或工作流 .json。".into());
        } else if extension(path, "xmcanvas") {
            Source::Native
        } else if extension(path, "bak") && extension(&path.with_extension(""), "xmcanvas") {
            Source::Backup
        } else {
            return Err("请选择 .xmcanvas 画布、.xmcanvas.bak 备份或旧版工程。".into());
        };
        let mut label = title(path);
        let (board, document, notes) = match source {
            Source::Legacy => {
                let bytes = store::read_limited(path, legacy::MAX_INPUT_BYTES)
                    .map_err(|e| e.to_string())?;
                let legacy::Imported { board, warnings } =
                    legacy::import(&bytes).map_err(|e| e.to_string())?;
                label.push_str(" 导入副本");
                (board, None, warnings)
            }
            Source::Native | Source::Backup => {
                let bytes = store::read(path).map_err(|e| e.to_string())?;
                let board = Board::decode(&bytes).map_err(|e| e.to_string())?;
                if matches!(source, Source::Backup) {
                    label = format!("{} 恢复副本", title(&path.with_extension("")));
                    (
                        board,
                        None,
                        vec![
                            "将从备份恢复一个独立副本。请另选文件名保存，原文件和备份保持不变。"
                                .into(),
                        ],
                    )
                } else {
                    (board, Some((path.to_path_buf(), bytes.into())), Vec::new())
                }
            }
        };
        let clean_id = document.as_ref().map(|_| board.content_id());
        let project = Project {
            label,
            document,
            clean_id,
        };
        Ok(Self {
            board,
            project,
            notes,
        })
    }
}

#[cfg(test)]
mod tests;
