//! A desktop v1 package carries images inline. Only a node's explicit
//! image result binds to an original. Do not infer one from adjacent assets,
//! candidate order, local URLs, settings, or another node's links.
use crate::format::OldNode;
use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::HashMap;
use xingmang_canvas_core::{Board, Kind, MAX_PICTURE_BYTES};
use xingmang_media::{MAX_BASE64_BYTES, Picture};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record<'a> {
    #[serde(borrow)]
    asset_id: &'a RawValue,
    #[serde(borrow)]
    mime_type: Option<&'a RawValue>,
    #[serde(borrow)]
    bytes_base64: Option<&'a RawValue>,
    #[serde(borrow)]
    sha256: Option<&'a RawValue>,
}

// Hash the entire tuple once per referenced manifest record. A claimed
// digest alone is insufficient evidence that two payloads are identical.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
struct Payload<'a> {
    encoded: &'a str,
    mime: &'a str,
    digest: &'a str,
}

fn valid_asset_id(id: &str) -> bool {
    id.len() == 43
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

fn field(value: Option<&RawValue>) -> Option<&str> {
    // The v1 exporter emits plain ASCII here. Never unescape a giant payload
    // into a second buffer. Any non-Base64 input still fails media validation.
    value?.get().strip_prefix('"')?.strip_suffix('"')
}

impl<'a> Record<'a> {
    fn parse(row: &'a RawValue) -> Option<Self> {
        if !row.get().starts_with('{') {
            return None;
        }
        serde_json::from_str(row.get()).ok()
    }

    fn id(&self) -> Option<String> {
        let raw = self.asset_id.get();
        // Bound even a fully Unicode-escaped 43-character ID before allocation.
        if raw.len() > 43 * 6 + 2 {
            return None;
        }
        let id: String = serde_json::from_str(raw).ok()?;
        valid_asset_id(&id).then_some(id)
    }

    fn payload(&self) -> Option<Payload<'a>> {
        let mime = field(self.mime_type)?;
        let digest = field(self.sha256)?;
        if !matches!(mime, "image/png" | "image/jpeg" | "image/webp")
            || digest.len() != 64
            || !digest
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return None;
        }
        Some(Payload {
            encoded: field(self.bytes_base64)?,
            mime,
            digest,
        })
    }
}

enum Problem {
    Invalid,
    Budget,
}

fn register(
    board: &mut Board,
    image: Payload<'_>,
    remaining: &mut usize,
) -> Result<String, Problem> {
    let len = image.encoded.len();
    if len < 4 || !len.is_multiple_of(4) {
        return Err(Problem::Invalid);
    }
    let padding =
        usize::from(image.encoded.ends_with('=')) + usize::from(image.encoded.ends_with("=="));
    if len > MAX_BASE64_BYTES || len / 4 * 3 - padding > *remaining {
        return Err(Problem::Budget);
    }
    let picture = Picture::from_base64(image.encoded, image.mime, image.digest)
        .map_err(|_| Problem::Invalid)?;
    let left = remaining
        .checked_sub(picture.original().len())
        .ok_or(Problem::Budget)?;
    let id = board
        .register_picture(picture)
        .map_err(|_| Problem::Budget)?;
    *remaining = left;
    Ok(id)
}

pub(crate) fn restore(
    board: &mut Board,
    nodes: &[OldNode],
    rows: &[&RawValue],
    warnings: &mut Vec<String>,
) {
    let mut by_id = HashMap::new();
    let mut originals = Vec::with_capacity(rows.len());
    let mut invalid = false;
    let mut duplicate = false;
    for row in rows {
        let Some(record) = Record::parse(row) else {
            invalid = true;
            continue;
        };
        let Some(id) = record.id() else {
            invalid = true;
            continue;
        };
        // Disable the entire ID even when only one of its rows is readable.
        by_id
            .entry(id)
            .and_modify(|index| {
                *index = None;
                duplicate = true;
            })
            .or_insert(Some(originals.len()));
        let payload = record.payload();
        invalid |= payload.is_none();
        originals.push((payload, Vec::new()));
    }

    let mut secondary = false;
    let mut unsupported = false;
    for (index, node) in nodes.iter().enumerate() {
        secondary |= !node.data.candidate_asset_ids.is_empty()
            || node.data.settings.adopted_asset_id.is_some()
            || node.data.settings.image_edit_mask.is_some();
        let Some(result) = &node.data.result else {
            continue;
        };
        if result.kind != "image" || !matches!(board.nodes[index].kind, Kind::Image | Kind::Preview)
        {
            unsupported = true;
            continue;
        }
        let Some(id) = result.asset_id.as_deref() else {
            continue;
        };
        if !valid_asset_id(id)
            || result
                .local_url
                .as_deref()
                .is_some_and(|url| url.strip_prefix("xingmang-asset://image/") != Some(id))
        {
            invalid = true;
            continue;
        }
        let Some(&Some(slot)) = by_id.get(id) else {
            continue;
        };
        let (Some(payload), targets) = &mut originals[slot] else {
            continue;
        };
        if result
            .mime_type
            .as_deref()
            .is_some_and(|mime| mime != payload.mime)
        {
            invalid = true;
            continue;
        }
        targets.push(index);
    }

    // Preserve manifest order when only some originals fit. Shared references
    // and duplicate byte-identical records (including failed ones) decode once.
    let mut cache = HashMap::new();
    let mut remaining = MAX_PICTURE_BYTES;
    let mut over_budget = false;
    let mut unused = false;
    for (payload, targets) in originals {
        let Some(image) = payload else {
            continue;
        };
        if targets.is_empty() {
            unused = true;
            continue;
        }
        match cache
            .entry(image)
            .or_insert_with(|| register(board, image, &mut remaining))
        {
            Ok(id) => {
                for target in targets {
                    let node = &mut board.nodes[target];
                    node.media_id = Some(id.clone());
                    node.missing_media = false;
                }
            }
            Err(Problem::Invalid) => invalid = true,
            Err(Problem::Budget) => over_budget = true,
        }
    }
    if duplicate {
        warnings.push("项目包有重复的素材标识，对应主图未导入。".into());
    }
    if invalid {
        warnings.push("部分素材引用无效或图片校验失败，已跳过。".into());
    }
    if over_budget {
        warnings.push("原图合计最多 20 MiB，超出容量的图片已跳过。".into());
    }
    if unused || secondary {
        warnings.push("仅导入节点主图，候选图、采纳状态、编辑蒙版和未引用素材未导入。".into());
    }
    if unsupported {
        warnings.push("视频、音频和非图像节点的素材未导入。".into());
    }
    let missing = board.nodes.iter().filter(|node| node.missing_media).count();
    if missing > 0 {
        warnings.push(format!("{missing} 个节点缺少可用素材，已保留占位。"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_is_checked_before_decoding_and_includes_base64_padding() {
        let mut board = Board::blank();
        for (encoded, length) in [("AA==", 1), ("AAA=", 2), ("AAAA", 3)] {
            // Deliberately not an image. At the boundary the media decoder
            // must reject it; below it we must not even attempt decoding.
            let image = Payload {
                encoded,
                mime: "image/png",
                digest: "",
            };
            let mut remaining = length - 1;
            assert!(matches!(
                register(&mut board, image, &mut remaining),
                Err(Problem::Budget)
            ));
            remaining = length;
            assert!(matches!(
                register(&mut board, image, &mut remaining),
                Err(Problem::Invalid)
            ));
            assert_eq!(remaining, length);
        }
        assert_eq!(board.pictures().count(), 0);
    }
}
