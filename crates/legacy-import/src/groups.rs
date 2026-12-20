//! Old positions are local to the parent. Native group membership is separate
//! from geometry, so restore world coordinates before fitting any title cards.
use crate::{ImportError, OldNode};
use std::collections::HashMap;
use xingmang_canvas_core::{MAX_GROUP_DEPTH, Node};

pub(crate) fn restore(
    nodes: &mut [Node],
    source: &[OldNode],
    indices: &HashMap<&str, usize>,
) -> Result<usize, ImportError> {
    let mut children = vec![Vec::new(); nodes.len()];
    let mut order = Vec::with_capacity(nodes.len());
    for (index, old) in source.iter().enumerate() {
        if let Some(id) = old.parent_id.as_deref() {
            let &parent = indices
                .get(id)
                .ok_or(ImportError("旧画布节点的父分组不存在"))?;
            let group = nodes[parent]
                .group_id
                .ok_or(ImportError("旧画布节点的父对象不是分组"))?;
            nodes[index].parent_group = Some(group);
            children[parent].push(index);
        } else {
            order.push(index);
        }
    }

    // Visit roots first without reordering node slots, links or images. Each
    // child has exactly one parent, so a component without a root is cyclic.
    let mut cursor = 0;
    let mut ancestors = vec![0; nodes.len()];
    while let Some(&index) = order.get(cursor) {
        cursor += 1;
        if nodes[index].group_id.is_none() {
            continue;
        }
        if ancestors[index] >= MAX_GROUP_DEPTH {
            return Err(ImportError("旧画布的分组嵌套超过新版 16 层上限"));
        }
        let (x, y) = (nodes[index].x, nodes[index].y);
        for &child in &children[index] {
            nodes[child].x += x;
            nodes[child].y += y;
            ancestors[child] = ancestors[index] + 1;
            order.push(child);
        }
    }
    if order.len() != nodes.len() {
        return Err(ImportError("旧画布存在循环嵌套的分组"));
    }
    Ok(fit_titles(nodes, &children, &order))
}

// Some early layouts left less space than the current title needs. Move only
// overlapping headers, from inner to outer. Each descendant is checked at most
// MAX_GROUP_DEPTH times and no child position depends on the adjusted header.
fn fit_titles(nodes: &mut [Node], children: &[Vec<usize>], order: &[usize]) -> usize {
    let mut moved = 0;
    let mut pending = Vec::new();
    for &index in order.iter().rev() {
        let header = &nodes[index];
        if children[index].is_empty() {
            continue;
        }
        let mut overlap = false;
        let mut top = f64::INFINITY;
        pending.extend_from_slice(&children[index]);
        while let Some(child) = pending.pop() {
            pending.extend_from_slice(&children[child]);
            let node = &nodes[child];
            if node.x < header.x + header.w && node.x + node.w > header.x {
                top = top.min(node.y);
                overlap |= node.y < header.y + header.h && node.y + node.h > header.y;
            }
        }
        if overlap {
            nodes[index].y = top - header.h - 16.;
            moved += 1;
        }
    }
    moved
}
