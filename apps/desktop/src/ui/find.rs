//! Canvas-local find and quick insert share one native input and a paged list.
//! Searches never touch the node editors or the document's undo history.
use super::*;
use gpui_component::input::{self, InputEvent, InputState};
use gpui_kit::base::FocusTrapElement;

mod results;
use results::{Hit, KINDS, Results, excerpt};

pub(crate) struct Finder {
    pub(crate) preferred: Option<[f64; 2]>,
    input: Entity<InputState>,
    trap: FocusHandle,
    results: Results,
    scroll: ScrollHandle,
    _changes: Subscription,
}

impl Finder {
    pub(crate) fn new(w: &mut Window, cx: &mut Context<Studio>) -> Self {
        let input = cx.new(|c| InputState::new(w, c).validate(|s, _| s.chars().count() <= 120));
        // Change is emitted for committed text, not the IME preedit.
        let changes = cx.subscribe_in(&input, w, |s, field, event, _, c| {
            if matches!(event, InputEvent::Change) && matches!(s.files.dialog, Dialog::Find) {
                let value = field.read(c).value();
                let quick = s.finder.is_quick();
                s.finder.results.search(&s.board, value.as_ref(), quick);
                s.finder.scroll.scroll_to_item(0);
                c.notify();
            }
        });
        Self {
            preferred: None,
            input,
            trap: cx.focus_handle().tab_stop(false),
            results: Results::default(),
            scroll: ScrollHandle::new(),
            _changes: changes,
        }
    }

    pub(crate) fn is_quick(&self) -> bool {
        self.results.quick
    }

    pub(crate) fn result_count(&self) -> usize {
        self.results.items.len()
    }

    /// Board index in find mode, or index in KINDS in insert mode.
    pub(crate) fn selected_index(&self) -> Option<usize> {
        self.results.items.get(self.results.active).map(|h| h.index)
    }
}

impl Studio {
    pub(crate) fn open_find(&mut self, quick: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Dialog::None) {
            return;
        }
        self.files.dialog = Dialog::Find;
        self.finder.results.quick = quick;
        self.finder.preferred = None;
        self.finder.input.update(cx, |field, c| {
            let placeholder = if quick {
                "输入节点类型，如文本、图像、色板或预览"
            } else {
                "输入节点名称、正文或类型"
            };
            field.set_placeholder(placeholder, w, c);
            field.focus(w, c);
        });
        self.set_find_query("", w, cx);
    }

    /// Programmatic changes, including opening the panel, do not emit Change.
    pub(crate) fn set_find_query(&mut self, query: &str, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Dialog::Find) {
            return;
        }
        let value = self.finder.input.update(cx, |field, c| {
            field.set_value(query.to_string(), w, c);
            field.value()
        });
        let quick = self.finder.is_quick();
        self.finder
            .results
            .search(&self.board, value.as_ref(), quick);
        self.finder.scroll.scroll_to_item(0);
        cx.notify();
    }

    pub(crate) fn find_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let mods = e.keystroke.modifiers;
        if !mods.alt && !mods.control && !mods.platform && !mods.shift {
            self.find_command(&e.keystroke.key, w, cx);
        }
    }

    fn find_command(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.files.dialog, Dialog::Find) || self.finder.input.read(cx).is_composing() {
            return;
        }
        match key {
            "escape" => self.file_cmd(FileCmd::Back, w, cx),
            "enter" => self.choose_hit(None, w, cx),
            "up" | "down" | "home" | "end" | "pageup" | "pagedown" => {
                self.finder.results.refresh(&self.board);
                let list = &mut self.finder.results;
                list.navigate(key);
                self.finder
                    .scroll
                    .scroll_to_item(list.active - list.page().start);
                w.focus(&self.finder.input.read(cx).focus_handle(cx), cx);
                cx.notify();
            }
            // Leave typing, caret movement, undo, clipboard and selection to Input.
            _ => return,
        }
        cx.stop_propagation();
    }

    fn choose_hit(
        &mut self,
        clicked: Option<(usize, Hit)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.files.dialog, Dialog::Find) || self.finder.input.read(cx).is_composing() {
            return;
        }
        self.finder.results.refresh(&self.board);
        if let Some((row, hit)) = clicked {
            // A pointer event for a row that has moved must not choose its replacement.
            if self.finder.results.items.get(row) != Some(&hit) {
                cx.notify();
                return;
            }
            self.finder.results.active = row;
        }
        let Some(index) = self.finder.selected_index() else {
            cx.notify();
            return;
        };
        if self.finder.is_quick() {
            self.files.dialog = Dialog::None;
            let cmd = self
                .finder
                .preferred
                .take()
                .map_or(Cmd::Insert(KINDS[index]), |p| {
                    Cmd::InsertAt(KINDS[index], p)
                });
            self.exec(cmd, w, cx);
        } else if self.board.nodes.get(index).is_some_and(|n| !n.hidden) {
            self.jump_to(index, w, cx);
        }
    }

    pub(super) fn find_dialog(&self, height: f32, cx: &Context<Self>) -> Div {
        let finder = &self.finder;
        let list = &finder.results;
        let quick = finder.is_quick();
        let (icon, title, action) = if quick {
            (I::Plus, "快速添加", "添加")
        } else {
            (I::Search, "查找画布", "定位")
        };
        let input = Styled::h(
            Input::new(&finder.input)
                .aria_label(title)
                .cleanable(true)
                .prefix(glyph(I::Search, 16.).text_color(rgb(GREY))),
            px(39.),
        )
        .w_full()
        .bg(rgb(NIGHT))
        .font_family(FONT)
        .text_size(px(14.))
        .rounded(px(8.));
        let count = finder.result_count();
        let page = list.page();
        let rows = page.clone().filter_map(|position| {
            let hit = list.items[position];
            let (kind, name, detail) = if quick {
                let kind = KINDS[hit.index];
                let help = match kind {
                    Kind::Prompt => "记录提示词和创作笔记",
                    Kind::Image => "放置参考图或本地图片",
                    Kind::Palette => "整理画面配色",
                    Kind::Preview => "查看画面效果",
                };
                (kind, format!("{}节点", kind.label()), help.to_owned())
            } else {
                let node = self.board.nodes.get(hit.index).filter(|n| !n.hidden)?;
                let detail = match hit.body_at {
                    Some(at) => excerpt(&node.text, at, &list.query),
                    None if node.group_id.is_some() => format!("分组  ·  #{}", hit.index + 1),
                    None => format!("{}节点  ·  #{}", node.kind.label(), hit.index + 1),
                };
                (node.kind, node.name.clone(), detail)
            };
            let symbol = match kind {
                Kind::Prompt => I::Type,
                Kind::Image => I::ImagePlus,
                Kind::Palette => I::Palette,
                Kind::Preview => I::Eye,
            };
            let selected = position == list.active;
            Some(
                row()
                    .id(("find-result", position))
                    .h(px(53.))
                    .px(px(12.))
                    .gap(px(12.))
                    .w_full()
                    .flex_shrink_0()
                    .rounded(px(8.))
                    .bg(rgb(if selected { ACTIVE } else { NIGHT }))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ROLL)))
                    .child(glyph(symbol, 17.).text_color(rgb(kind.color())))
                    .child(
                        stack()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .text_color(rgb(if selected { GOLD } else { TEXT }))
                                    .child(name),
                            )
                            .child(small(detail).truncate()),
                    )
                    .when(selected, |d| {
                        d.child(small(action).text_color(rgb(GOLD)))
                            .child(glyph(I::CornerDownLeft, 14.).text_color(rgb(GOLD)))
                    })
                    .on_click(
                        cx.listener(move |s, _, w, c| s.choose_hit(Some((position, hit)), w, c)),
                    ),
            )
        });
        let visible = if quick {
            4.
        } else {
            ((height - 236.) / 58.).floor().clamp(4., 7.)
        };
        let body = stack()
            .id("find-results")
            .gap(px(5.))
            .h(px(visible * 58. - 5.))
            .overflow_y_scroll()
            .track_scroll(&finder.scroll)
            .children(rows)
            .when(count == 0, |d| {
                d.justify_center().items_center().child(
                    small(if list.query.is_empty() {
                        "输入关键词，查找当前画布上的节点"
                    } else if quick {
                        "没有匹配的节点类型"
                    } else {
                        "没有匹配的节点"
                    })
                    .text_size(px(14.)),
                )
            });
        let page_button =
            |id: &'static str, label: &'static str, key: &'static str, enabled: bool| {
                row()
                    .id(id)
                    .h(px(28.))
                    .px(px(9.))
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(if enabled { TEXT } else { SUBTLE }))
                    .child(label)
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(rgb(ROLL)))
                            .on_click(cx.listener(move |s, _, w, c| s.find_command(key, w, c)))
                    })
            };
        // GPUI dispatches Input's bound actions before the raw key listener.
        // Capture just these actions on the modal, never on the application.
        let modal = dialogs::frame(icon, title, 580., cx)
            .capture_action(cx.listener(|s, _: &input::MoveUp, w, c| s.find_command("up", w, c)))
            .capture_action(
                cx.listener(|s, _: &input::MoveDown, w, c| s.find_command("down", w, c)),
            )
            .capture_action(
                cx.listener(|s, _: &input::MoveHome, w, c| s.find_command("home", w, c)),
            )
            .capture_action(cx.listener(|s, _: &input::MoveEnd, w, c| s.find_command("end", w, c)))
            .capture_action(
                cx.listener(|s, _: &input::MovePageUp, w, c| s.find_command("pageup", w, c)),
            )
            .capture_action(
                cx.listener(|s, _: &input::MovePageDown, w, c| s.find_command("pagedown", w, c)),
            )
            .capture_action(
                cx.listener(|s, _: &input::Escape, w, c| s.find_command("escape", w, c)),
            )
            .capture_action(cx.listener(|s, key: &input::Enter, w, c| {
                if !key.secondary && !key.shift {
                    s.find_command("enter", w, c);
                }
            }))
            .child(input)
            .child(body)
            .child(
                row()
                    .gap(px(6.))
                    .h(px(28.))
                    .child(small(format!("↑ ↓ 选择     Enter {action}     Esc 关闭")))
                    .child(gap())
                    .when(count != 0, |d| {
                        d.child(
                            small(format!("{} / {count}", list.active + 1)).text_color(rgb(GOLD)),
                        )
                    })
                    .when(count > results::PAGE, |d| {
                        d.child(page_button("find-prev", "上一页", "pageup", page.start > 0))
                            .child(page_button(
                                "find-next",
                                "下一页",
                                "pagedown",
                                page.end < count,
                            ))
                    }),
            );
        // The inspector's text fields are still mounted behind the modal.
        div().child(modal.focus_trap("find-modal", &finder.trap))
    }
}
