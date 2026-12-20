//! Live picture storage is separate from the undo stack and serialized graph.
use super::{Board, DocumentError, Kind, Node};
use xingmang_media::Picture;

pub const MAX_PICTURES: usize = 64;
pub const MAX_PICTURE_BYTES: usize = 20 * 1024 * 1024;

pub(super) fn valid_media_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

pub(super) fn picture_node(node: &Node) -> bool {
    matches!(node.kind, Kind::Image | Kind::Preview)
}

impl Board {
    /// Lookup includes pictures staged by an importer, but never undo/redo data.
    pub fn picture(&self, id: &str) -> Option<&Picture> {
        self.pictures.get(id)
    }

    /// Iterate the live registry without visiting every node in the graph.
    pub fn pictures(&self) -> impl Iterator<Item = &Picture> {
        self.pictures.values()
    }

    /// Register an immutable source for a graph under construction. An importer
    /// assigns the returned ID to one or more nodes before handing off the board.
    pub fn register_picture(&mut self, picture: Picture) -> Result<String, DocumentError> {
        self.check_registration(&picture, None)?;
        let id = picture.id().to_owned();
        self.pictures.entry(id.clone()).or_insert(picture);
        Ok(id)
    }

    fn check_registration(
        &self,
        picture: &Picture,
        replacing: Option<&str>,
    ) -> Result<(), DocumentError> {
        if self.pictures.contains_key(picture.id()) {
            return Ok(());
        }
        let mut count = 1;
        let mut bytes = picture.original().len();
        for existing in self.pictures() {
            if Some(existing.id()) != replacing {
                count += 1;
                bytes += existing.original().len();
            }
        }
        if count > MAX_PICTURES {
            return Err(DocumentError::TooManyPictures);
        }
        if bytes > MAX_PICTURE_BYTES {
            return Err(DocumentError::PictureBytes);
        }
        Ok(())
    }

    /// The complete edit is preflighted before touching registration, history or
    /// the selected node. Replacing a sole reference works even at the limit.
    pub fn attach_picture(&mut self, picture: Picture) -> Result<bool, DocumentError> {
        let node = self
            .current()
            .filter(|n| picture_node(n))
            .ok_or(DocumentError::PictureTarget)?;
        let index = self.selection.ok_or(DocumentError::PictureTarget)?;
        self.check_unlocked(&[index])?;
        let id = picture.id().to_owned();
        if node.media_id.as_deref() == Some(id.as_str())
            && !node.missing_media
            && self.pictures.contains_key(&id)
        {
            return Ok(false);
        }
        let replacing = node.media_id.as_deref().filter(|old| {
            !self
                .visible_nodes()
                .any(|(i, n)| Some(i) != self.selection && n.media_id.as_deref() == Some(*old))
        });
        self.check_registration(&picture, replacing)?;
        let mut replacement = node.clone();
        replacement.media_id = Some(id.clone());
        replacement.missing_media = false;
        self.check_node_change(index, &replacement, Some(&picture))?;
        self.pictures.entry(id).or_insert(picture);
        self.commit_node(index, replacement);
        Ok(true)
    }
}
