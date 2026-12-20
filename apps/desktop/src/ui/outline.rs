//! Native resource tree. Row selection stays local until the user locates it.
use super::*;
use gpui_component::input::{self, InputEvent, InputState};
use gpui_kit::base::FocusTrapElement;

mod tree;
use tree::{PAGE, Tree};

pub(crate) struct Outline {
    input: Entity<InputState>,
    trap: FocusHandle,
    tree: Tree,
    scroll: ScrollHandle,
    _changes: Subscription,
}

impl Outline {
    pub(crate) fn new(w: &mut Window, cx: &mut Context<Studio>) -> Self {
        let input = cx.new(|c| InputState::new(w, c).validate(|s, _| s.chars().count() <= 120));
        let changes = cx.subscribe_in(&input, w, |s, field, event, _, c| {
            if matches!(event, InputEvent::Change) && matches!(s.files.dialog, Dialog::Outline) {
                let value = field.read(c).value();
                s.filter_outline(value.as_ref(), c);
            }
        });
        Self {
            input,
            trap: cx.focus_handle().tab_stop(false),
            tree: Tree::default(),
            scroll: ScrollHandle::new(),
            _changes: changes,
        }
    }

    fn reveal(&self) {
        self.scroll.scroll_to_item(self.tree.active % PAGE);
    }

    #[cfg(feature = "ui-tests")]
    pub(crate) fn selected_index(&self) -> Option<usize> {
        self.tree.row(self.tree.active).map(|entry| entry.index)
    }

    #[cfg(feature = "ui-tests")]
    pub(crate) fn row_count(&self) -> usize {
        self.tree.len()
    }
}

impl Studio {
    pub(crate) fn open_outline(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.outline.tree = Tree::new(&self.board);
        self.outline.input.update(cx, |field, c| {
            field.set_placeholder("搜索名称或节点编号，如 #12", w, c);
            field.set_value(String::new(), w, c);
            field.focus(w, c);
        });
        self.outline.reveal();
        cx.notify();
    }

    #[cfg(feature = "ui-tests")]
    pub(crate) fn set_outline_query(
        &mut self,
        query: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.files.dialog, Dialog::Outline) {
            let value = self.outline.input.update(cx, |field, c| {
                field.set_value(query.to_owned(), w, c);
                field.value()
            });
            self.filter_outline(value.as_ref(), cx);
        }
    }

    fn filter_outline(&mut self, query: &str, cx: &mut Context<Self>) {
        self.outline.tree.refresh(&self.board);
        self.outline.tree.search(&self.board, query);
        self.outline.reveal();
        cx.notify();
    }

    pub(crate) fn outline_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let mods = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        if !mods.alt
            && !mods.control
            && !mods.platform
            && (!mods.shift || matches!(key, "up" | "down" | "pageup" | "pagedown"))
        {
            self.outline_command(key, mods.shift, w, cx);
        }
    }

    fn outline_command(&mut self, key: &str, extend: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Dialog::Outline)
            || self.outline.input.read(cx).is_composing()
        {
            return;
        }
        let tree = &mut self.outline.tree;
        match key {
            "escape" => self.exec(Cmd::File(FileCmd::Back), w, cx),
            "enter" => {
                if tree.refresh(&self.board) {
                    self.outline.reveal();
                    cx.notify();
                } else if let Some(entry) = tree.row(tree.active) {
                    if tree.selection().len() > 1 {
                        let indices = tree.selected_indices();
                        self.locate_outline_range(indices, entry.index, w, cx);
                    } else {
                        self.exec(Cmd::File(FileCmd::Locate(entry.index)), w, cx);
                    }
                }
            }
            // Horizontal arrows edit the search field while it contains text.
            "left" | "right" if !self.outline.input.read(cx).value().is_empty() => return,
            "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown" => {
                tree.refresh(&self.board);
                tree.navigate(key, extend);
                self.outline.reveal();
                w.focus(&self.outline.input.read(cx).focus_handle(cx), cx);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn outline_click(
        &mut self,
        pos: usize,
        index: usize,
        click: Option<&MouseDownEvent>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.files.dialog, Dialog::Outline)
            || self.outline.input.read(cx).is_composing()
        {
            return;
        }
        let tree = &mut self.outline.tree;
        if tree.refresh(&self.board) || tree.row(pos).is_none_or(|e| e.index != index) {
            self.outline.reveal();
            cx.notify();
            return;
        }
        if let Some(event) = click {
            tree.select(pos, event.modifiers.shift);
            if event.click_count >= 2 && !event.modifiers.shift {
                self.outline_command("enter", false, w, cx);
                return;
            }
        } else {
            tree.toggle(pos);
        }
        self.outline.reveal();
        w.focus(&self.outline.input.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    pub(crate) fn outline_dialog(&self, height: f32, cx: &Context<Self>) -> Div {
        let tree = &self.outline.tree;
        let filtering = !tree.query.is_empty();
        let selection = tree.selection();
        let page = tree.page();
        let rows = page.clone().filter_map(|pos| {
            let entry = tree.row(pos)?;
            let index = entry.index;
            let node = self.board.nodes.get(index).filter(|n| !n.hidden)?;
            let group = node.group_id.is_some();
            let (icon, color) = if group {
                (I::Layers, GOLD)
            } else {
                let icon = match node.kind {
                    Kind::Prompt => I::Type,
                    Kind::Image => I::ImagePlus,
                    Kind::Palette => I::Palette,
                    Kind::Preview => I::Eye,
                };
                (icon, node.kind.color())
            };
            let selected = selection.contains(&pos);
            let active = pos == tree.active;
            let fold = row()
                .id(("outline-fold", index))
                .size(px(26.))
                .flex_shrink_0()
                .justify_center()
                .rounded(px(5.))
                .when(entry.children != 0 && !filtering, |d| {
                    let icon = if entry.folded {
                        I::ChevronRight
                    } else {
                        I::ChevronDown
                    };
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgb(BORDER)))
                        .child(glyph(icon, 15.).text_color(rgb(TEXT)))
                        .on_click(
                            cx.listener(move |s, _, w, c| s.outline_click(pos, index, None, w, c)),
                        )
                })
                .when(filtering && !entry.matched, |d| {
                    d.child(glyph(I::ChevronDown, 14.).text_color(rgb(SUBTLE)))
                });
            let name = if node.name.trim().is_empty() {
                if group {
                    "未命名分组"
                } else {
                    "未命名节点"
                }
                .to_owned()
            } else {
                node.name.clone()
            };
            let label = row()
                .flex_1()
                .min_w_0()
                .h_full()
                .gap(px(9.))
                .cursor_pointer()
                .child(glyph(icon, 15.).text_color(rgb(color)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.5))
                        .text_color(rgb(if selected {
                            GOLD
                        } else if filtering && !entry.matched {
                            GREY
                        } else {
                            TEXT
                        }))
                        .child(name),
                )
                .when(group, |d| d.child(small(format!("{} 项", entry.children))))
                .when(entry.locked, |d| {
                    d.child(small("锁定").text_color(rgb(GOLD)))
                })
                .when(entry.disabled, |d| {
                    d.child(small("禁用").text_color(rgb(0xf29984)))
                })
                .child(small(format!("#{}", index + 1)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, event, w, c| {
                        s.outline_click(pos, index, Some(event), w, c);
                        c.stop_propagation();
                    }),
                );
            Some(
                row()
                    .id(("outline-row", index))
                    .w_full()
                    .h(px(36.))
                    .flex_shrink_0()
                    .pl(px(5.
                        + entry.depth.min(crate::board::MAX_GROUP_DEPTH) as f32
                            * 13.))
                    .pr(px(11.))
                    .gap(px(5.))
                    .rounded(px(7.))
                    .bg(rgb(if selected { ACTIVE } else { NIGHT }))
                    .hover(|s| s.bg(rgb(ROLL)))
                    .child(fold)
                    .child(label)
                    .when(active, |d| d.child(dot(GOLD, 5.))),
            )
        });
        let body = stack()
            .id("outline-list")
            .gap(px(4.))
            .h(px((height - 254.).clamp(116., 436.)))
            .overflow_y_scroll()
            .track_scroll(&self.outline.scroll)
            .children(rows)
            .when(tree.len() == 0, |d| {
                d.justify_center().items_center().child(small(if filtering {
                    "未找到匹配的节点，试试名称或 #编号"
                } else {
                    "画布暂无节点，添加节点后就能在这里查看"
                }))
            });
        let input = Styled::h(
            Input::new(&self.outline.input)
                .aria_label("搜索资源树")
                .cleanable(true)
                .prefix(glyph(I::Search, 16.).text_color(rgb(GREY))),
            px(39.),
        )
        .w_full()
        .bg(rgb(NIGHT))
        .font_family(FONT)
        .text_size(px(14.))
        .rounded(px(8.));
        let button = |id: &'static str, label: &'static str, key: &'static str, enabled: bool| {
            row()
                .id(id)
                .h(px(30.))
                .px(px(10.))
                .rounded(px(6.))
                .text_size(px(13.))
                .text_color(rgb(if enabled { TEXT } else { SUBTLE }))
                .child(label)
                .when(enabled, |d| {
                    d.cursor_pointer().hover(|s| s.bg(rgb(ROLL))).on_click(
                        cx.listener(move |s, _, w, c| s.outline_command(key, false, w, c)),
                    )
                })
        };
        let summary = if filtering {
            format!("匹配 {} 项", tree.matches)
        } else {
            format!("显示 {} 项", tree.len())
        };
        let hint = if selection
            .clone()
            .any(|pos| tree.row(pos).is_some_and(|e| e.children > 0))
        {
            "选中分组后，移动时会带上整组成员"
        } else if filtering {
            "搜索时临时展开上级分组，清空后恢复"
        } else {
            "↑ ↓ 选择    ← → 收展    Shift 连选    双击或 Enter 定位"
        };
        let footer = row()
            .gap(px(7.))
            .child(small(summary))
            .when(selection.len() > 1, |d| {
                d.child(small(format!("已选 {} 项", selection.len())).text_color(rgb(GOLD)))
            })
            .child(gap())
            .when(tree.len() > PAGE, |d| {
                d.child(button("outline-prev", "上一页", "pageup", page.start > 0))
                    .child(small(format!(
                        "{} / {}",
                        1 + page.start / PAGE,
                        tree.len().div_ceil(PAGE)
                    )))
                    .child(button(
                        "outline-next",
                        "下一页",
                        "pagedown",
                        page.end < tree.len(),
                    ))
            })
            .child(
                button("outline-locate", "定位  ↵", "enter", tree.len() > 0)
                    .when(tree.len() > 0, |d| d.bg(rgb(ACTIVE)).text_color(rgb(GOLD))),
            );
        // Capture GPUI's bound input actions as well as the raw keys. Leave
        // editing, clipboard commands and IME composition to the input itself.
        let modal = dialogs::frame(I::ListTree, "资源树", 610., cx)
            .capture_action(
                cx.listener(|s, _: &input::MoveUp, w, c| s.outline_command("up", false, w, c)),
            )
            .capture_action(
                cx.listener(|s, _: &input::MoveDown, w, c| s.outline_command("down", false, w, c)),
            )
            .capture_action(
                cx.listener(|s, _: &input::MoveLeft, w, c| s.outline_command("left", false, w, c)),
            )
            .capture_action(
                cx.listener(|s, _: &input::MoveRight, w, c| {
                    s.outline_command("right", false, w, c)
                }),
            )
            .capture_action(
                cx.listener(|s, _: &input::MoveHome, w, c| s.outline_command("home", false, w, c)),
            )
            .capture_action(
                cx.listener(|s, _: &input::MoveEnd, w, c| s.outline_command("end", false, w, c)),
            )
            .capture_action(cx.listener(|s, _: &input::MovePageUp, w, c| {
                s.outline_command("pageup", false, w, c)
            }))
            .capture_action(cx.listener(|s, _: &input::MovePageDown, w, c| {
                s.outline_command("pagedown", false, w, c)
            }))
            .capture_action(
                cx.listener(|s, _: &input::Escape, w, c| s.outline_command("escape", false, w, c)),
            )
            .capture_action(cx.listener(|s, key: &input::Enter, w, c| {
                if !key.secondary && !key.shift {
                    s.outline_command("enter", false, w, c);
                }
            }))
            .child(input)
            .child(body)
            .child(small(hint).truncate())
            .child(footer);
        div().child(modal.focus_trap("outline-modal", &self.outline.trap))
    }
}
