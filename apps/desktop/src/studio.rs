use crate::{
    board::{Board, Kind, Node},
    motion::Live,
    paint::Brush,
};
pub(crate) mod crop;
mod files;
mod photo;
mod projects;
pub(crate) mod recovery;
mod selection;
#[cfg(feature = "ui-tests")]
pub(crate) use files::read_picture;
pub use files::{Dialog, FileCmd, Files, Intent};
use gpui::*;
use gpui_component::input::TextareaState;
use gpui_component::input::{InputEvent, InputState};
#[cfg(feature = "ui-tests")]
pub(crate) use photo::export_to;
pub use selection::{GroupMode, SelectCmd, Selection};
use std::time::Instant;

pub struct Studio {
    pub board: Board,
    others: [Option<Board>; 5],
    pub brush: Brush,
    pub origin: [f32; 2],
    pub focus: FocusHandle,
    pub editor: Entity<InputState>,
    pub body: Entity<TextareaState>,
    pub files: Files,
    pub(crate) recovery: recovery::Recovery,
    pub finder: crate::ui::find::Finder,
    pub outline: crate::ui::outline::Outline,
    pub multi: Selection,
    pub space_pan: bool,
    pub snapping: bool,
    pub snap_result: Option<crate::board::SnapResult>,
    pub drag: Option<Drag>,
    pub hand: bool,
    pub panel: bool,
    pub inline: bool,
    draft: Option<(String, String)>,
    pub help: bool,
    pub status: String,
    pub live: Option<Live>,
    pub results: Option<(usize, [Vec<f64>; 4])>,
    epoch: u64,
    _subs: Vec<Subscription>,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Cmd {
    File(FileCmd),
    Select(SelectCmd),
    Scale(usize),
    Fit,
    Detail,
    Zoom(f64),
    History(bool),
    Tool(bool),
    Snap,
    Insert(Kind),
    InsertAt(Kind, [f64; 2]),
    ArrangeAll,
    Duplicate,
    Remove,
    Picture(usize),
    Rename,
    Panel,
    Help,
    Benchmark,
    Dismiss,
    FocusName,
}
pub enum Drag {
    Marquee {
        at: [f32; 2],
        tip: [f32; 2],
        append: bool,
    },
    Group {
        at: [f32; 2],
        tip: [f32; 2],
        mode: GroupMode,
        preview: Vec<usize>,
    },
    Pan {
        at: [f32; 2],
        center: [f64; 2],
    },
    Card {
        index: usize,
        at: [f32; 2],
        old: Node,
    },
    Wire {
        from: usize,
        tip: [f32; 2],
    },
}
impl Studio {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let board = Board::new(0);
        let title = board.current().unwrap().name.clone();
        let editor = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("输入节点名称")
                .default_value(title)
        });
        let body = cx.new(|c| {
            TextareaState::new(window, c)
                .placeholder("写下提示词或创作笔记…")
                .rows(6)
                .soft_wrap(true)
                .default_value(board.current().map(|n| n.text.clone()).unwrap_or_default())
        });
        let body_events = cx.subscribe_in(&body, window, |_, _, ev, _, c| {
            if matches!(ev, InputEvent::Change) {
                c.notify()
            }
        });
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |w, c| {
            weak.update(c, |s, c| s.should_close(w, c)).unwrap_or(true)
        });
        let focus = cx.focus_handle();
        let edits = cx.subscribe_in(&editor, window, |this, _, ev, win, cx| match ev {
            InputEvent::PressEnter { .. } => {
                if !this.editor.read(cx).is_composing() {
                    this.exec(Cmd::Rename, win, cx)
                }
            }
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.space_pan = false;
                if let Dialog::Photo(editor) = &mut this.files.dialog {
                    editor.frame.stop()
                }
                this.cancel_gesture();
                if this.live.is_some() {
                    this.stop_test(false, window, cx);
                    this.status = "窗口失焦，已停止测试".into()
                }
                cx.notify();
            }
        });
        window.focus(&focus, cx);
        Self {
            board,
            others: std::array::from_fn(|_| None),
            brush: Brush::new(),
            origin: [0.; 2],
            focus,
            editor,
            body,
            files: Files::new(),
            recovery: recovery::Recovery::new(),
            finder: crate::ui::find::Finder::new(window, cx),
            outline: crate::ui::outline::Outline::new(window, cx),
            multi: Selection::default(),
            space_pan: false,
            snapping: true,
            snap_result: None,
            drag: None,
            hand: false,
            panel: true,
            inline: false,
            draft: None,
            help: false,
            status: String::new(),
            live: None,
            results: None,
            epoch: 0,
            _subs: vec![edits, body_events, activation],
        }
    }
    pub fn sync_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.board.current().map(|n| n.name.as_str()).unwrap_or("");
        if self.editor.read(cx).value().as_ref() != title {
            self.editor.update(cx, |input, cx| {
                input.set_value(title.to_string(), window, cx)
            });
        }
        let text = self.board.current().map(|n| n.text.as_str()).unwrap_or("");
        if self.body.read(cx).value().as_ref() != text {
            self.body
                .update(cx, |i, c| i.set_value(text.to_string(), window, c));
        }
    }
    pub fn composing(&self, cx: &App) -> bool {
        self.editor.read(cx).is_composing() || self.body.read(cx).is_composing()
    }
    pub fn editing(&self, w: &Window, cx: &App) -> bool {
        self.inline
            || self.editor.read(cx).focus_handle(cx).is_focused(w)
            || self.body.read(cx).focus_handle(cx).is_focused(w)
    }
    pub fn draft_changed(&self, cx: &App) -> bool {
        self.board.current().is_some_and(|n| {
            self.editor.read(cx).value().as_ref() != n.name
                || self.body.read(cx).value().as_ref() != n.text
        })
    }

    fn apply_fields(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.composing(cx) {
            return false;
        }
        if !self.draft_changed(cx) {
            self.inline = false;
            return true;
        }
        let raw = self.editor.read(cx).value();
        let text = self.body.read(cx).value();
        let changed_title = self.board.current().is_some_and(|n| n.name != raw.as_ref());
        let title = if changed_title {
            raw.trim()
        } else {
            raw.as_ref()
        };
        if changed_title
            && (title.is_empty()
                || title.len() > crate::board::MAX_NAME_BYTES
                || title.chars().any(char::is_control))
        {
            self.status = "请填写名称，最多 1,024 字节。按 Esc 取消修改".into();
            w.focus(&self.editor.read(cx).focus_handle(cx), cx);
            cx.notify();
            return false;
        }
        if text.len() > crate::board::MAX_TEXT_BYTES || text.contains('\0') {
            self.status = "正文最多 256 KiB，不能包含空字符。按 Esc 取消修改".into();
            w.focus(&self.body.read(cx).focus_handle(cx), cx);
            cx.notify();
            return false;
        }
        if let Err(e) = self.board.try_update_selected(|n| {
            n.name = title.to_owned();
            n.text = text.to_string();
        }) {
            self.status = format!("{e}。请缩短内容或按 Esc 取消。");
            w.focus(&self.body.read(cx).focus_handle(cx), cx);
            cx.notify();
            return false;
        }
        self.inline = false;
        self.sync_name(w, cx);
        true
    }

    pub fn switch(&mut self, k: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.board.scale == k || k >= self.others.len() {
            return;
        }
        self.multi.clear();
        let mut new = self.others[k].take().unwrap_or_else(|| Board::new(k));
        new.resize(self.board.view.width as f32, self.board.view.height as f32);
        let idx = self.board.scale;
        self.others[idx] = Some(std::mem::replace(&mut self.board, new));
        self.hand = false;
        self.brush.clear_map(window);
        self.sync_name(window, cx);
    }
    pub fn exec(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        use Cmd::*;
        if self.live.is_some() {
            if matches!(cmd, Benchmark | Dismiss) {
                self.stop_test(false, window, cx);
            }
            return;
        }
        if (self.help || self.results.is_some()) && !matches!(cmd, Dismiss | Help | Benchmark) {
            return;
        }
        if self.composing(cx) {
            return;
        }
        if let File(action) = cmd {
            self.file_cmd(action, window, cx);
            return;
        }
        if !matches!(self.files.dialog, Dialog::None) {
            match cmd {
                Dismiss => self.file_cmd(FileCmd::Back, window, cx),
                Scale(_) | Benchmark if matches!(self.files.dialog, Dialog::Library) => {
                    self.files.dialog = Dialog::None
                }
                _ => return,
            }
            if cmd == Dismiss {
                return;
            }
        }
        // Close the top layer first. Closing help must not cancel a name
        // that was being edited when the overlay opened.
        if cmd == Dismiss && (self.help || self.results.is_some()) {
            self.help = false;
            self.results = None;
            if self.inline {
                window.focus(&self.editor.read(cx).focus_handle(cx), cx);
            }
            cx.notify();
            return;
        }
        if cmd == Dismiss && self.drag.is_some() {
            self.cancel_gesture();
            cx.notify();
            return;
        }
        if self.inline && matches!(cmd, Dismiss) {
            self.inline = false;
            self.sync_name(window, cx);
        } else if !matches!(cmd, Benchmark | Dismiss | Help | FocusName)
            && !self.apply_fields(window, cx)
        {
            return;
        }
        self.cancel_gesture();
        self.status.clear();
        window.focus(&self.focus, cx);
        match cmd {
            File(_) => return,
            Select(mode) => self.group_cmd(mode, window, cx),
            Scale(k) => self.switch(k, window, cx),
            Fit => self.board.fit(),
            Detail => self.board.detail(),
            Zoom(s) => self.board.zoom(self.board.view.center(), s),
            History(redo) => {
                if self.board.history(redo) {
                    self.multi.clear();
                    self.sync_name(window, cx);
                    self.status = if redo { "已重做" } else { "已撤销" }.into();
                }
            }
            Tool(hand) => self.hand = hand,
            Snap => {
                self.snapping = !self.snapping;
                self.status = if self.snapping {
                    "已开启节点吸附"
                } else {
                    "已关闭节点吸附"
                }
                .into();
            }
            Duplicate
                if self.multi.active()
                    || self
                        .board
                        .current()
                        .is_some_and(|n| n.group_id.is_some() || n.parent_group.is_some()) =>
            {
                self.group_cmd(SelectCmd::Duplicate, window, cx)
            }
            Remove
                if self.multi.active()
                    || self
                        .board
                        .current()
                        .is_some_and(|n| n.group_id.is_some() || n.parent_group.is_some()) =>
            {
                self.group_cmd(SelectCmd::Delete, window, cx)
            }
            Insert(_) | InsertAt(..) | Duplicate
                if self.board.counts().0 >= crate::board::MAX_NODES =>
            {
                self.status = "本画布已达到节点上限".into()
            }
            ArrangeAll => match self.board.try_layout(&[], crate::board::LayoutMode::Smart) {
                Ok(changed) => {
                    self.board.fit();
                    self.status = if changed {
                        "已自动排列整图，可撤销"
                    } else {
                        "已适配全部节点"
                    }
                    .into();
                }
                Err(e) => self.status = e.to_string(),
            },
            Insert(k) | InsertAt(k, _) => {
                let preferred = if let InsertAt(_, at) = cmd {
                    at
                } else {
                    [self.board.view.x, self.board.view.y]
                };
                match self.board.try_insert_at(k, preferred) {
                    Ok(()) => {
                        self.sync_name(window, cx);
                        self.hand = false;
                        self.multi.clear();
                        self.status = "已添加节点".into()
                    }
                    Err(e) => self.status = e.to_string(),
                }
            }
            Duplicate => {
                if let Some(n) = self.board.current() {
                    match self.board.try_insert(n.kind, true) {
                        Ok(()) => {
                            self.sync_name(window, cx);
                            self.status = "已复制节点".into();
                        }
                        Err(e) => self.status = e.to_string(),
                    }
                }
            }
            Remove => match self.board.try_update_selected(|n| n.hidden = true) {
                Ok(true) => {
                    self.sync_name(window, cx);
                    self.status = "节点已删除，可撤销".into()
                }
                Ok(false) => {}
                Err(e) => self.status = e.to_string(),
            },
            FocusName | Picture(_) if self.selected_locked() => {
                self.status = "当前节点已锁定，请在属性栏解锁".into();
            }
            Picture(i) => {
                match self.board.try_update_selected(|n| {
                    n.art = i % 3;
                    n.media_id = None;
                    n.missing_media = false;
                }) {
                    Ok(true) => self.status = "已更换素材".into(),
                    Ok(false) => {}
                    Err(e) => self.status = e.to_string(),
                }
            }
            Rename => self.status = "已应用节点编辑".into(),
            Panel => self.panel = !self.panel,
            Help => {
                self.results = None;
                self.help = !self.help;
            }
            Dismiss => {
                self.multi.clear();
                self.help = false;
                self.results = None;
            }
            FocusName => {
                self.multi.clear();
                if self.board.current().is_some() {
                    let r = self.board.view.rect(self.board.current().unwrap());
                    if self.board.view.z < 0.8
                        || r[0] < 0.
                        || r[1] < 0.
                        || r[0] + r[2] > self.board.view.width as f32
                        || r[1] + r[3] > self.board.view.height as f32
                    {
                        self.board.detail()
                    }
                    self.inline = true;
                    let handle = self.editor.read(cx).focus_handle(cx);
                    window.focus(&handle, cx);
                    self.editor.update(cx, |i, c| i.select_all(window, c));
                }
            }
            Benchmark => {
                self.help = false;
                self.results = None;
                self.epoch = self.epoch.wrapping_add(1);
                let token = self.epoch;
                self.draft = Some((
                    self.editor.read(cx).value().to_string(),
                    self.body.read(cx).value().to_string(),
                ));
                self.inline = false;
                self.live = Some(Live::begin(&mut self.board, token));
                self.brush.clear_map(window);
                self.sync_name(window, cx);
                cx.on_next_frame(window, move |s, w, c| s.tick(token, w, c));
            }
        }
        cx.notify();
    }
    fn tick(&mut self, epoch: u64, win: &mut Window, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        if live.epoch != epoch {
            return;
        }
        if live.size != (self.board.view.width, self.board.view.height) {
            self.stop_test(false, win, cx);
            self.status = "窗口尺寸变化，请重新测试".into();
            return;
        }
        if live.advance(&mut self.board, Instant::now()) {
            self.stop_test(true, win, cx);
        } else {
            cx.notify();
            cx.on_next_frame(win, move |s, w, c| s.tick(epoch, w, c));
        }
    }
    fn stop_test(&mut self, success: bool, win: &mut Window, cx: &mut Context<Self>) {
        if let Some(live) = self.live.take() {
            self.board = live.previous;
            self.brush.clear_map(win);
            if success {
                self.results = Some((self.board.scale, live.series));
            } else {
                self.status = "测试已取消，编辑内容已恢复".into();
            }
            if let Some((title, text)) = self.draft.take() {
                self.editor.update(cx, |i, c| i.set_value(title, win, c));
                self.body.update(cx, |i, c| i.set_value(text, win, c));
            } else {
                self.sync_name(win, cx)
            }
            cx.notify();
        }
    }
    pub fn local(&self, point: Point<Pixels>) -> [f32; 2] {
        [
            f32::from(point.x) - self.origin[0],
            f32::from(point.y) - self.origin[1],
        ]
    }
    pub fn locked(&self) -> bool {
        self.help
            || self.results.is_some()
            || self.live.is_some()
            || !matches!(self.files.dialog, Dialog::None)
    }
    pub fn selected_locked(&self) -> bool {
        self.board
            .selection
            .is_some_and(|id| self.board.is_locked(id))
    }

    pub fn down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked() || !self.apply_fields(window, cx) {
            return;
        }
        self.cancel_gesture();
        window.focus(&self.focus, cx);
        self.status.clear();
        let p = self.local(e.position);
        if self.hand || self.space_pan || e.button != MouseButton::Left {
            self.drag = Some(Drag::Pan {
                at: p,
                center: [self.board.view.x, self.board.view.y],
            });
        } else if let Some((index, port)) = self.board.hit(p, 10.) {
            if e.modifiers.shift && !e.modifiers.alt {
                self.toggle_card(index, window, cx);
                return;
            }
            let multiple =
                self.multi.group.binary_search(&index).is_ok() && !port && e.click_count < 2;
            if !multiple {
                self.multi.clear()
            }
            if self.board.selection != Some(index) {
                self.board.selection = Some(index);
                self.sync_name(window, cx)
            }
            if e.click_count >= 2 {
                if self.board.view.z >= 0.70 {
                    self.exec(Cmd::FocusName, window, cx)
                } else {
                    self.board.detail()
                }
            } else if self.board.is_locked(index) && !e.modifiers.alt {
                self.status = "已锁定，仍可查看和复制".into();
            } else if port && self.board.nodes[index].group_id.is_none() {
                self.drag = Some(Drag::Wire {
                    from: index,
                    tip: p,
                });
                self.status = "拖到目标卡片连接，再连一次可断开".into();
            } else if multiple || e.modifiers.alt || self.board.nodes[index].group_id.is_some() {
                let mode = match (e.modifiers.alt, e.modifiers.shift) {
                    (true, true) => GroupMode::CopyWithInputs,
                    (true, false) => GroupMode::Copy,
                    _ => GroupMode::Move,
                };
                let preview = self.board.expand_groups(&self.ids());
                if mode == GroupMode::Move {
                    let flags = self.board.inherited_flags();
                    if preview.iter().any(|&id| flags[id].0) {
                        self.status = "选区内有已锁定的节点，无法一起移动".into();
                        cx.notify();
                        return;
                    }
                }
                self.drag = Some(Drag::Group {
                    preview,
                    at: p,
                    tip: p,
                    mode,
                });
                self.status = match mode {
                    GroupMode::CopyWithInputs => "松开复制并保留上游输入，Esc 取消",
                    GroupMode::Copy => "松开复制节点，Esc 取消",
                    GroupMode::Move => "松开移动选区，Esc 取消",
                }
                .into();
            } else {
                self.drag = Some(Drag::Card {
                    index,
                    at: p,
                    old: self.board.nodes[index].clone(),
                });
            }
        } else if e.click_count >= 2 {
            self.file_cmd(FileCmd::Find(true), window, cx);
            self.finder.preferred = Some(self.board.view.world(p));
        } else {
            self.drag = Some(Drag::Marquee {
                at: p,
                tip: p,
                append: e.modifiers.shift,
            });
        }
        cx.notify();
    }
    pub fn moved(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_none() {
            return;
        }
        if e.pressed_button.is_none() {
            self.cancel_gesture();
            cx.notify();
            return;
        }
        let p = self.local(e.position);
        if let Some(drag) = &mut self.drag {
            let v = &mut self.board.view;
            match drag {
                Drag::Pan { at, center } => {
                    self.board.snap_fit = false;
                    let zoom = v.z;
                    self.board.set_view_center(
                        center[0] - ((p[0] - at[0]) as f64) / zoom,
                        center[1] - ((p[1] - at[1]) as f64) / zoom,
                    );
                }
                Drag::Card { at, index, old } => {
                    let z = v.z;
                    if (p[0] - at[0]).hypot(p[1] - at[1]) < 3. {
                        self.snap_result = None;
                        self.board.preview_move(*index, old.x, old.y);
                        cx.notify();
                        return;
                    }
                    let snapped = self.board.snap_drag(
                        &[*index],
                        old.x + f64::from(p[0] - at[0]) / z,
                        old.y + f64::from(p[1] - at[1]) / z,
                        if self.snapping { 6. } else { -1. },
                    );
                    self.snap_result = Some(snapped);
                    self.board.preview_move(*index, snapped.x, snapped.y);
                    self.board.snap_fit = false;
                }
                Drag::Marquee { tip, .. } | Drag::Group { tip, .. } | Drag::Wire { tip, .. } => {
                    *tip = p;
                }
            }
            cx.notify();
        }
    }
    pub fn up(&mut self, e: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else { return };
        self.snap_result = None;
        let tip = self.local(e.position);
        match drag {
            Drag::Marquee { at, append, .. } => self.select_rect(at, tip, append, w, cx),
            Drag::Group { at, mode, .. } => {
                self.status.clear();
                self.finish_group(at, tip, mode, w, cx)
            }
            Drag::Card { index, old, .. } => {
                if let Err(e) = self.board.try_finish_drag(index, old) {
                    self.status = e.to_string();
                }
            }
            Drag::Wire { from, .. } => {
                let p = self.local(e.position);
                let hit = self
                    .board
                    .hit(p, 0.)
                    .or_else(|| self.board.hit([p[0] + 6., p[1]], 0.));
                let result = hit.map_or(Ok(None), |(target, _)| self.board.try_link(from, target));
                self.status = match result {
                    Ok(Some(true)) => "已连接节点".into(),
                    Ok(Some(false)) => "已断开连接".into(),
                    Ok(None) => "已取消连线".into(),
                    Err(e) => e.to_string(),
                };
            }
            Drag::Pan { .. } => {}
        }
        cx.notify()
    }
    pub fn cancel_gesture(&mut self) {
        self.snap_result = None;
        match self.drag.take() {
            Some(Drag::Card { index, old, .. }) => {
                self.board.nodes[index] = old;
                self.board.changed();
            }
            Some(Drag::Wire { .. } | Drag::Group { .. }) => self.status.clear(),
            _ => {}
        }
    }
    pub fn wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.locked() || self.drag.is_some() || self.inline {
            return;
        }
        let p = self.local(e.position);
        let delta = e.delta.pixel_delta(px(16.));
        let dy = f32::from(delta.y);
        if !dy.is_finite() {
            return;
        }
        if e.modifiers.shift {
            self.board.snap_fit = false;
            let v = &self.board.view;
            self.board
                .set_view_center(v.x - (dy + f32::from(delta.x)) as f64 / v.z, v.y);
        } else {
            self.board
                .zoom(p, ((dy as f64 * 0.0035).clamp(-0.58, 0.58)).exp());
        }
        self.status.clear();
        cx.stop_propagation();
        cx.notify();
    }
    pub fn release_key(&mut self, e: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.space_pan && e.keystroke.key.as_str() == "space" {
            self.space_pan = false;
            cx.notify()
        }
    }

    pub fn capture(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if let Dialog::Photo(editor) = &self.files.dialog {
            if !editor.composing(cx) {
                match e.keystroke.key.as_str() {
                    "escape" => {
                        self.file_cmd(FileCmd::Back, w, cx);
                        cx.stop_propagation()
                    }
                    "enter" => {
                        self.file_cmd(FileCmd::ApplyPhoto, w, cx);
                        cx.stop_propagation()
                    }
                    _ => {}
                }
            }
            return;
        }
        if matches!(self.files.dialog, Dialog::Outline) {
            self.outline_key(e, w, cx);
            return;
        }
        if matches!(self.files.dialog, Dialog::Find) {
            self.find_key(e, w, cx);
            return;
        }
        let mods = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        if self.composing(cx) {
            return;
        }
        if !matches!(self.files.dialog, Dialog::None) {
            if key == "escape" {
                self.file_cmd(FileCmd::Back, w, cx);
            }
            cx.stop_propagation();
            return;
        }
        if !self.locked() && !mods.alt && (mods.control || mods.platform) {
            let cmd = match key {
                "s" if mods.shift => FileCmd::SaveAs,
                "s" => FileCmd::Save,
                "o" => FileCmd::Replace(Intent::Open),
                "n" => FileCmd::Replace(Intent::New),
                "e" if !self.editing(w, cx) => FileCmd::Outline,
                "f" if !self.editing(w, cx) => FileCmd::Find(false),
                "k" if !self.editing(w, cx) => FileCmd::Find(true),
                "i" if mods.shift => FileCmd::Replace(Intent::Import),
                "enter" if self.editing(w, cx) => {
                    self.exec(Cmd::Rename, w, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => return,
            };
            self.file_cmd(cmd, w, cx);
            cx.stop_propagation();
            return;
        }
        if key == "escape" && (self.help || self.results.is_some()) {
            self.exec(Cmd::Dismiss, w, cx);
            cx.stop_propagation();
            return;
        }
        if key == "escape" && self.editing(w, cx) {
            self.inline = false;
            self.sync_name(w, cx);
            w.focus(&self.focus, cx);
            self.status.clear();
            cx.stop_propagation();
            cx.notify()
        }
    }
    pub fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        use Cmd::*;
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        if matches!(
            self.files.dialog,
            Dialog::Find | Dialog::Outline | Dialog::Photo(_)
        ) || self.editing(window, cx)
            || self.composing(cx)
        {
            return;
        }
        let command = if mods.control || mods.platform {
            match key {
                "z" => History(mods.shift),
                "y" => History(true),
                "d" => Duplicate,
                "g" if mods.shift => Select(SelectCmd::Ungroup),
                "g" => Select(SelectCmd::MakeGroup),
                "l" if mods.shift => Select(SelectCmd::Lock(!self.all_selected_locked())),
                "l" => ArrangeAll,
                "a" => Select(SelectCmd::All),
                "c" => Select(SelectCmd::Copy),
                "v" => Select(SelectCmd::Paste),
                _ => return,
            }
        } else if mods.alt {
            return;
        } else {
            match key {
                "escape" => Dismiss,
                "f" => Fit,
                "z" => {
                    if self.board.snap_fit {
                        Detail
                    } else {
                        Fit
                    }
                }
                "space" if !self.locked() => {
                    self.space_pan = true;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "0" => Detail,
                "1" => Scale(1),
                "2" => Scale(2),
                "3" => Scale(3),
                "4" => Scale(4),
                "5" => Scale(0),
                "v" => Tool(false),
                "h" => Tool(true),
                "t" => Insert(Kind::Prompt),
                "i" => Insert(Kind::Image),
                "f2" => FocusName,
                "delete" | "backspace" => Remove,
                "=" | "+" => Zoom(1.2),
                "-" => Zoom(1. / 1.2),
                "b" => Benchmark,
                "/" | "?" => Help,
                _ => return,
            }
        };
        self.exec(command, window, cx);
        cx.stop_propagation()
    }
}
