use super::nav::Hit;
use super::*;
use gpui_component::input;
use gpui_kit::base::FocusTrapElement;

pub(super) struct CommandBox {
    pub input: Entity<InputState>,
    pub active: Option<usize>,
    scroll: ScrollHandle,
    trap: FocusHandle,
    _changes: Subscription,
}

impl CommandBox {
    pub fn new(w: &mut Window, cx: &mut Context<Desk>) -> Self {
        let input = cx.new(|c| {
            InputState::new(w, c)
                .placeholder("搜索页面、工具或操作")
                .validate(|value, _| value.chars().count() <= 100)
        });
        let changes = cx.subscribe_in(&input, w, |d, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change) && d.command.active.is_some() {
                d.command.active = Some(0);
                d.command.scroll.scroll_to_item(0);
                cx.notify();
            }
        });
        Self {
            input,
            active: None,
            trap: cx.focus_handle().tab_stop(false),
            scroll: ScrollHandle::new(),
            _changes: changes,
        }
    }
}
fn target_icon(item: Target) -> I {
    match item {
        Target::Page(page) => page_icon(page),
        Target::Tool(_) => I::Box,
        Target::Manage(_) => I::Wrench,
        Target::Canvas => I::Layers,
        Target::Import => I::Import,
        Target::Open => I::FolderOpen,
        Target::New => I::FilePlus,
        Target::Projects => I::FolderSearch,
        Target::Detect => I::ScanLine,
    }
}

impl Desk {
    pub(super) fn show_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.composing(cx) {
            return;
        }
        self.drawer = false;
        self.command.active = Some(0);
        self.command.scroll.scroll_to_item(0);
        self.command.input.update(cx, |input, c| {
            input.set_value("", w, c);
            input.focus(w, c);
        });
        cx.notify();
    }
    pub(super) fn matches(&self, cx: &App) -> Vec<Hit> {
        self.nav
            .matches(self.command.input.read(cx).value().as_ref(), &self.tools)
    }
    pub(super) fn palette_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.command.active else {
            return;
        };
        if self.command.input.read(cx).is_composing() {
            return;
        }
        let hits = self.matches(cx);
        let count = hits.len();
        match key {
            "escape" => {
                self.command.active = None;
                w.focus(&self.focus, cx);
            }
            "enter" => {
                if let Some(hit) = hits.get(index) {
                    self.run(hit.target, w, cx)
                }
            }
            "up" | "down" | "home" | "end" if count > 0 => {
                let next = match key {
                    "up" => (index + count - 1) % count,
                    "down" => (index + 1) % count,
                    "home" => 0,
                    _ => count - 1,
                };
                self.command.active = Some(next);
                self.command.scroll.scroll_to_item(next);
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
    pub(super) fn palette(&self, height: f32, cx: &Context<Self>) -> Div {
        let hits = self.matches(cx);
        let count = hits.len();
        let rows = hits.into_iter().enumerate().map(|(i, hit)| {
            let on = self.command.active == Some(i);
            row()
                .id(("desk-hit", i))
                .flex_shrink_0()
                .h(px(44.))
                .px(px(13.))
                .gap(px(12.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(ROLL)))
                .when(on, |d| d.bg(rgb(ACTIVE)).text_color(rgb(GOLD)))
                .child(glyph(target_icon(hit.target), 17.))
                .child(hit.title)
                .child(gap())
                .child(small(hit.hint))
                .when(on, |d| d.child(glyph(I::CornerDownLeft, 14.)))
                .on_click(cx.listener(move |s, _, w, c| {
                    if s.command.active.is_some() && s.matches(c).get(i) == Some(&hit) {
                        s.run(hit.target, w, c)
                    }
                }))
        });
        let input = Styled::h(
            Input::new(&self.command.input)
                .aria_label("搜索页面、工具或操作")
                .cleanable(true)
                .prefix(glyph(I::Search, 17.).text_color(rgb(GREY))),
            px(42.),
        )
        .w_full()
        .rounded(px(9.))
        .text_size(px(15.))
        .font_family(FONT)
        .bg(rgb(NIGHT));
        let modal = stack()
            .bg(rgb(RAIL))
            .w(px(568.))
            .p(px(16.))
            .gap(px(10.))
            .rounded(px(17.))
            .border_1()
            .border_color(rgb(BORDER))
            .shadow_lg()
            .capture_action(cx.listener(|s, _: &input::MoveUp, w, c| s.palette_key("up", w, c)))
            .capture_action(cx.listener(|s, _: &input::MoveDown, w, c| s.palette_key("down", w, c)))
            .capture_action(cx.listener(|s, _: &input::MoveHome, w, c| s.palette_key("home", w, c)))
            .capture_action(cx.listener(|s, _: &input::MoveEnd, w, c| s.palette_key("end", w, c)))
            .capture_action(cx.listener(|s, _: &input::Escape, w, c| s.palette_key("escape", w, c)))
            .capture_action(cx.listener(|s, e: &input::Enter, w, c| {
                if !e.secondary && !e.shift {
                    s.palette_key("enter", w, c)
                }
            }))
            .child(input)
            .child(
                stack()
                    .id("desk-results")
                    .overflow_y_scroll()
                    .track_scroll(&self.command.scroll)
                    .max_h(px((height - 235.).clamp(180., 370.)))
                    .gap(px(2.))
                    .children(rows)
                    .when(count == 0, |d| {
                        d.py(px(25.))
                            .items_center()
                            .child(small("没有匹配的页面或操作"))
                    }),
            )
            .child(rule())
            .child(
                row()
                    .gap(px(10.))
                    .child(small("/ 页面      > 操作与工具"))
                    .child(gap())
                    .child(small("↑ ↓ 选择     Enter 打开"))
                    .child(
                        interactive(
                            "dismiss-palette",
                            |s, w, c| s.palette_key("escape", w, c),
                            cx,
                        )
                        .px(px(7.))
                        .py(px(4.))
                        .child(small("Esc 关闭")),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x02070fc9))
            .flex()
            .justify_center()
            .pt(px((height * 0.13).min(130.)))
            .child(
                div()
                    .child(modal.focus_trap("desk-palette", &self.command.trap))
                    .on_mouse_down_out(cx.listener(|s, _, w, c| s.palette_key("escape", w, c))),
            )
    }
}
