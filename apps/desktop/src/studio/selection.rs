//! Selection is local to this view. Only the primary node is stored in the file.
//! A marquee or a group drag is a preview until the left button is released.
use super::{Dialog, Studio};
use crate::board::{Arrangement, Fragment};
use gpui::{Context, Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupMode {
    Move,
    Copy,
    CopyWithInputs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectCmd {
    All,
    MakeGroup,
    Ungroup,
    Lock(bool),
    Disable(bool),
    Parent,
    Copy,
    Paste,
    Arrange(Arrangement),
    Layout(crate::board::LayoutMode),
    Duplicate,
    Delete,
}

#[derive(Default)]
pub struct Selection {
    /// Empty when zero or one items are selected. For a group, includes the primary.
    pub group: Vec<usize>,
    clipboard: Option<Fragment>,
    repetition: usize,
}

impl Selection {
    pub fn clear(&mut self) {
        self.group.clear();
    }
    pub fn active(&self) -> bool {
        self.group.len() > 1
    }
}

pub fn box_valid(start: [f32; 2], tip: [f32; 2]) -> bool {
    (tip[0] - start[0]).hypot(tip[1] - start[1]) >= 3.
}

impl Studio {
    pub fn ids(&self) -> Vec<usize> {
        if self.multi.active() {
            self.multi.group.clone()
        } else {
            self.board.selection.into_iter().collect()
        }
    }

    pub fn jump_to(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.board.nodes.get(index).is_none_or(|n| n.hidden) {
            return;
        }
        self.files.dialog = Dialog::None;
        self.multi.clear();
        self.board.selection = Some(index);
        self.board.detail();
        self.inline = false;
        self.hand = false;
        self.sync_name(w, cx);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn set_group(
        &mut self,
        mut ids: Vec<usize>,
        primary: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        ids.sort_unstable();
        ids.dedup();
        self.board.selection = primary
            .filter(|i| ids.binary_search(i).is_ok())
            .or_else(|| ids.first().copied());
        self.multi.group = if ids.len() > 1 { ids } else { Vec::new() };
        self.sync_name(w, cx);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn toggle_card(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let mut ids = self.ids();
        let primary = if let Some(at) = ids.iter().position(|&x| i == x) {
            ids.remove(at);
            self.board.selection
        } else {
            ids.push(i);
            Some(i)
        };
        self.set_group(ids, primary, w, cx);
    }

    pub(super) fn select_rect(
        &mut self,
        at: [f32; 2],
        tip: [f32; 2],
        append: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut ids = if append { self.ids() } else { Vec::new() };
        if box_valid(at, tip) {
            let [x0, y0] = self.board.view.world(at);
            let [x1, y1] = self.board.view.world(tip);
            ids.extend(self.board.visible_nodes().filter_map(|(i, n)| {
                (n.x <= x0.max(x1)
                    && n.x + n.w >= x0.min(x1)
                    && n.y <= y0.max(y1)
                    && n.y + n.h >= y0.min(y1))
                .then_some(i)
            }));
        }
        self.set_group(ids, self.board.selection, w, cx);
    }

    pub(super) fn finish_group(
        &mut self,
        at: [f32; 2],
        tip: [f32; 2],
        mode: GroupMode,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !box_valid(at, tip) {
            return;
        }
        let z = self.board.view.z;
        let (dx, dy) = (f64::from(tip[0] - at[0]) / z, f64::from(tip[1] - at[1]) / z);
        let ids = self.ids();
        let count = self.board.expand_groups(&ids).len();
        if mode != GroupMode::Move {
            let result = if mode == GroupMode::CopyWithInputs {
                self.board.try_duplicate_with_inputs(&ids, dx, dy)
            } else {
                self.board.try_duplicate_at(&ids, dx, dy)
            };
            match result {
                Ok(indices) if !indices.is_empty() => {
                    self.board.snap_fit = false;
                    self.set_group(indices, self.board.selection, w, cx);
                    self.status = format!("已复制 {count} 个节点");
                }
                Ok(_) => {}
                Err(e) => self.status = e.to_string(),
            }
        } else {
            match self.board.try_translate(&ids, dx, dy) {
                Ok(true) => {
                    self.board.snap_fit = false;
                    self.status = format!("已移动 {count} 个节点")
                }
                Ok(false) => {}
                Err(e) => self.status = e.to_string(),
            }
        }
    }

    pub(super) fn group_cmd(&mut self, cmd: SelectCmd, w: &mut Window, cx: &mut Context<Self>) {
        use SelectCmd::*;
        let ids = self.ids();
        match cmd {
            Parent => {
                let parent = self.board.current().and_then(|n| n.parent_group);
                let index = parent.and_then(|group| {
                    self.board
                        .nodes
                        .iter()
                        .position(|n| !n.hidden && n.group_id == Some(group))
                });
                if let Some(i) = index {
                    self.jump_to(i, w, cx);
                } else {
                    self.status = "已在最外层".into();
                }
            }
            MakeGroup => {
                if ids.len() < 2 {
                    self.status = "按住 Shift 选择同一层的两个或更多节点再成组".into();
                    return;
                }
                match self.board.try_group(&ids) {
                    Ok(index) => {
                        self.set_group(vec![index], Some(index), w, cx);
                        self.hand = false;
                        self.board.fit();
                        self.status = "已成组，拖动组标题可移动所有成员".into();
                    }
                    Err(e) => self.status = e.to_string(),
                }
            }
            Ungroup => {
                let [id] = ids.as_slice() else {
                    self.status = "请单击组标题再解组".into();
                    return;
                };
                match self.board.try_ungroup(*id) {
                    Ok(items) => {
                        self.set_group(items, None, w, cx);
                        self.status = "已解组，成员和连线已保留".into();
                    }
                    Err(e) => self.status = e.to_string(),
                }
            }
            Lock(value) | Disable(value) => {
                let lock = matches!(cmd, Lock(_));
                let result = if lock {
                    self.board.try_set_locked(&ids, value)
                } else {
                    self.board.try_set_disabled(&ids, value)
                };
                self.status = match result {
                    Ok(true) => match (lock, value) {
                        (true, true) => "已锁定，解锁后可编辑",
                        (true, false) => "已解除所选节点的锁定",
                        (false, true) => "已禁用，保留内容和连线",
                        (false, false) => "已启用所选节点",
                    }
                    .into(),
                    Ok(false) => "状态未变化".into(),
                    Err(e) => e.to_string(),
                };
                self.sync_name(w, cx);
            }
            All => {
                let all = self.board.visible_nodes().map(|(i, _)| i).collect();
                self.set_group(all, self.board.selection, w, cx);
            }
            Copy => {
                if let Some(selection) = self.board.copy_set(&ids) {
                    self.multi.clipboard = Some(selection);
                    self.multi.repetition = 0;
                    self.status = format!(
                        "已复制 {} 个节点，可在本窗口内粘贴",
                        self.board.expand_groups(&ids).len()
                    );
                } else {
                    self.status = "请先选中要复制的节点".into()
                }
            }
            Paste | Duplicate => {
                let result = if cmd == Paste {
                    let Some(data) = self.multi.clipboard.as_ref() else {
                        self.status = "请先在此窗口内复制节点".into();
                        return;
                    };
                    let offset = 36. * (self.multi.repetition % 32 + 1) as f64;
                    self.board.try_paste(data, offset, offset)
                } else {
                    self.board.try_duplicate_set(&ids)
                };
                match result {
                    Ok(items) if !items.is_empty() => {
                        self.status = format!("已添加 {} 个节点", items.len());
                        if cmd == Paste {
                            self.multi.repetition = self.multi.repetition.wrapping_add(1)
                        }
                        self.set_group(items, self.board.selection, w, cx);
                        self.hand = false;
                        if let Some(n) = self.board.current() {
                            let [x, y, width, height] = self.board.view.rect(n);
                            if x + width < 0.
                                || y + height < 0.
                                || x > self.board.view.width as f32
                                || y > self.board.view.height as f32
                            {
                                self.board.detail();
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(e) => self.status = e.to_string(),
                }
            }
            Delete => {
                let count = self.board.expand_groups(&ids).len();
                match self.board.try_remove_set(&ids) {
                    Ok(true) => {
                        self.multi.clear();
                        self.sync_name(w, cx);
                        self.status = format!("已删除 {count} 个节点，可撤销");
                    }
                    Ok(false) => {}
                    Err(e) => self.status = e.to_string(),
                }
            }
            Layout(mode) => match self.board.try_layout(&ids, mode) {
                Ok(true) => {
                    self.board.fit();
                    self.status = format!("已排列 {} 个节点，可撤销", ids.len())
                }
                Ok(false) => self.status = "节点位置没有变化".into(),
                Err(e) => self.status = e.to_string(),
            },
            Arrange(mode) => match self.board.try_arrange(&ids, mode) {
                Ok(true) => self.status = format!("已整理 {} 个节点，可撤销", ids.len()),
                Ok(false) => self.status = "节点位置没有变化".into(),
                Err(e) => self.status = e.to_string(),
            },
        }
    }
}

impl Studio {
    pub(crate) fn locate_outline_range(
        &mut self,
        mut ids: Vec<usize>,
        primary: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.files.dialog, Dialog::Outline) {
            return;
        }
        ids.retain(|&i| self.board.nodes.get(i).is_some_and(|n| !n.hidden));
        if !ids.contains(&primary) {
            return;
        }
        self.jump_to(primary, w, cx);
        self.set_group(ids, Some(primary), w, cx);
        self.status = format!("已从资源树选择 {} 项", self.ids().len());
    }
}
