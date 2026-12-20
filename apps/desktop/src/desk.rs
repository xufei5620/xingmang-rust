//! Native desktop front door. No implicit disk scan and no session restoration.
mod account;
#[cfg(feature = "ui-tests")]
pub(crate) mod checks;
mod guide;
mod history;
mod home;
mod nav;
mod palette;
mod tools;

use crate::{
    chrome::*,
    paint::*,
    studio::{FileCmd, Intent},
    windows,
};
use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::{
    input::{Input, InputEvent, InputState},
    tooltip::Tooltip,
};
use gpui_kit::assets::IconName as I;
use nav::{Navigation, Page, Target};
use std::sync::Arc;
use xingmang_tool_planner::{self as planner, Detection, Evidence, RUNTIMES, TOOLS, Tool};

const MINT: u32 = 0x82ceb4;
const BLUE: u32 = 0x9db8fa;
const HOTKEY: &str = if cfg!(target_os = "macos") {
    "⌘ K"
} else {
    "Ctrl K"
};

pub(crate) struct Desk {
    nav: Navigation,
    focus: FocusHandle,
    compact_sidebar: bool,
    drawer: bool,
    scrolls: [ScrollHandle; Page::ALL.len()],
    account: account::Panel,
    command: palette::CommandBox,
    manager: tools::Manager,
    tools: Vec<Tool>,
    selected: Vec<Tool>,
    scanning: bool,
    scan: Option<Detection>,
    history: history::History,
    covers: [Arc<RenderImage>; 2],
    pub(crate) notice: Option<&'static str>,
}

fn page_icon(page: Page) -> I {
    match page {
        Page::Home => I::House,
        Page::Create => I::Palette,
        Page::Guide => I::BookOpen,
        Page::History => I::MessagesSquare,
        Page::Inspect => I::Activity,
        Page::Account => I::CircleUserRound,
        Page::Manage => I::Wrench,
    }
}

fn interactive(
    id: impl Into<ElementId>,
    handler: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + Copy + 'static,
    cx: &Context<Desk>,
) -> Stateful<Div> {
    row()
        .id(id)
        .gap(px(8.))
        .cursor_pointer()
        .rounded(px(8.))
        .flex_shrink_0()
        .focusable()
        .tab_index(0)
        .hover(|s| s.bg(rgb(ROLL)).text_color(rgb(TEXT)))
        .focus_visible(|s| s.bg(rgb(ROLL)).text_color(rgb(GOLD)))
        .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, c| {
            if e.keystroke.modifiers == Modifiers::default()
                && matches!(e.keystroke.key.as_str(), "enter" | "space")
            {
                handler(s, w, c);
                c.stop_propagation();
            }
        }))
        .on_click(cx.listener(move |s, _, w, c| handler(s, w, c)))
}

fn go(id: impl Into<ElementId>, target: Target, cx: &Context<Desk>) -> Stateful<Div> {
    interactive(id, move |s, w, c| s.run(target, w, c), cx)
}
fn control(view: Stateful<Div>, icon: I, caption: &'static str, accent: bool) -> Stateful<Div> {
    view.px(px(14.))
        .h(px(35.))
        .justify_center()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .when(accent, |d| {
            d.bg(rgb(GOLD))
                .text_color(rgb(0x261e11))
                .hover(|s| s.bg(rgb(0xf8d599)).text_color(rgb(0x261e11)))
        })
        .when(!accent, |d| d.bg(rgb(0x253044)).text_color(rgb(TEXT)))
        .child(glyph(icon, 16.))
        .child(caption)
}

fn heading(text: impl IntoElement) -> Div {
    div()
        .text_size(px(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

fn badge(text: impl IntoElement, tint: u32) -> Div {
    small(text)
        .flex_shrink_0()
        .px(px(8.))
        .py(px(3.))
        .text_color(rgb(tint))
        .bg(rgba(tint << 8 | 0x17))
        .rounded(px(6.))
}

impl Desk {
    pub fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |window, c| {
            weak.update(c, |s, c| {
                if s.manager.busy() {
                    s.notice = Some("请等工具操作结束，或在安装与配置页取消下载");
                    c.notify();
                    return false;
                }
                if s.manager.has_terminal() {
                    s.notice = Some("请先退出星芒打开的终端，再关闭工作台");
                    c.notify();
                    return false;
                }
                if s.history.writing {
                    s.notice = Some("导出完成后再关闭工作台");
                    c.notify();
                    return false;
                }
                s.account_close(window, c)
            })
            .unwrap_or(true)
        });
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        let tools = planner::current_platform()
            .map(|platform| {
                TOOLS
                    .into_iter()
                    .filter(|t| t.visible(platform, std::env::consts::ARCH))
                    .collect()
            })
            .unwrap_or_default();
        let command = palette::CommandBox::new(w, cx);
        let history = history::History::new(w, cx);
        let account = account::Panel::new(w, cx);
        Self {
            nav: Navigation::default(),
            focus,
            compact_sidebar: false,
            drawer: false,
            scrolls: std::array::from_fn(|_| ScrollHandle::new()),
            command,
            manager: tools::Manager::new(w, cx),
            tools,
            scan: None,
            selected: Vec::new(),
            scanning: false,
            history,
            account,
            covers: [panorama(1, home::INK), panorama(2, home::INK)],
            notice: None,
        }
    }
    fn composing(&self, cx: &App) -> bool {
        self.command.input.read(cx).is_composing()
            || self.history.input.read(cx).is_composing()
            || (self.nav.page() == Page::Account && self.account.composing(cx))
            || (self.nav.page() == Page::Manage && self.manager.composing(cx))
    }
    fn visit(&mut self, p: Page, w: &mut Window, cx: &mut Context<Self>) {
        if self.nav.page() == Page::Account && p != Page::Account && !self.leave_account(w, cx) {
            return;
        }
        if self.nav.page() == Page::Manage && p != Page::Manage {
            self.manager.leave(w, cx);
        }
        self.nav.visit(p);
        self.drawer = false;
        self.notice = None;
        w.focus(&self.focus, cx);
        cx.notify()
    }
    fn run(&mut self, t: Target, w: &mut Window, cx: &mut Context<Self>) {
        if self.composing(cx) {
            return;
        }
        self.drawer = false;
        self.command.active = None;
        self.notice = None;
        w.focus(&self.focus, cx);
        use Target::*;
        match t {
            Page(p) => self.visit(p, w, cx),
            Detect => self.detect(w, cx),
            Manage(tool) => {
                self.visit(nav::Page::Manage, w, cx);
                if self.nav.page() == nav::Page::Manage {
                    self.choose_manager_tool(tool, w, cx);
                }
            }
            Tool(tool) => {
                if self.tools.contains(&tool) {
                    if !self.selected.contains(&tool) {
                        self.selected.push(tool)
                    }
                    self.visit(nav::Page::Inspect, w, cx);
                    self.scrolls[nav::Page::Inspect as usize].scroll_to_item(0);
                }
            }
            target => {
                let command = match target {
                    Canvas => None,
                    Open => Some(FileCmd::Replace(Intent::Open)),
                    New => Some(FileCmd::Replace(Intent::New)),
                    Import => Some(FileCmd::Replace(Intent::Import)),
                    Projects => Some(FileCmd::Projects),
                    _ => unreachable!(),
                };
                self.notice = windows::show_canvas(command, cx);
            }
        }
        cx.notify()
    }
    fn detect(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { planner::detect_local() })
                .await;
            let _ = this.update_in(cx, |s, _, c| {
                s.scan = Some(result);
                s.scanning = false;
                c.notify()
            });
        })
        .detach();
        cx.notify()
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        if self.composing(cx) {
            return;
        }
        if self.command.active.is_some() {
            if !m.control && !m.alt && !m.platform && !m.shift {
                self.palette_key(k, w, cx)
            }
            return;
        }
        let cmd = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        };
        if self.nav.page() == Page::Account
            && !self.drawer
            && k == "escape"
            && self.account_back(w, cx)
        {
            cx.stop_propagation();
            return;
        }
        let editing = self.history.input.read(cx).focus_handle(cx).is_focused(w)
            || (self.nav.page() == Page::Account && self.account.editing(w, cx))
            || (self.nav.page() == Page::Manage && self.manager.editing(w, cx));
        if k == "escape" {
            if self.drawer {
                self.drawer = false
            } else if editing {
                w.focus(&self.focus, cx)
            } else if self.nav.page() == Page::Manage && self.manager.confirming() {
                self.dismiss_tool(w, cx);
            } else if self.nav.page() == Page::History && self.history.open.is_some() {
                self.history.open = None
            } else if self.notice.take().is_none() {
                return;
            }
        } else if editing {
            return;
        } else if cmd && !m.shift && !m.alt && k == "k" {
            self.show_palette(w, cx)
        } else if (cfg!(target_os = "macos") && m.platform && k == "[")
            || (!cfg!(target_os = "macos") && m.alt && k == "left")
        {
            self.drawer = false;
            if self.nav.page() == Page::Account && !self.leave_account(w, cx) {
                return;
            }
            if self.nav.page() == Page::Manage {
                self.manager.leave(w, cx);
            }
            if self.nav.back() {
                w.focus(&self.focus, cx);
                self.notice = None
            }
        } else if !m.shift
            && !m.alt
            && !m.platform
            && !m.control
            && k == "/"
            && self.nav.page() == Page::History
            && self.history.searchable()
        {
            self.history.input.update(cx, |f, c| f.focus(w, c));
        } else {
            return;
        }
        cx.notify();
        cx.stop_propagation();
    }
    fn rail(&self, slim: bool, cx: &Context<Self>) -> Div {
        let entries = Page::ALL.into_iter().enumerate().map(|(i, page)| {
            let active = page == self.nav.page();
            go(("desk-tab", i), Target::Page(page), cx)
                .aria_label(page.title())
                .h(px(42.))
                .px(px(13.))
                .gap(px(13.))
                .text_color(rgb(if active { GOLD } else { 0xb8c6d7 }))
                .when(active, |d| {
                    d.bg(rgb(ACTIVE)).font_weight(FontWeight::SEMIBOLD)
                })
                .child(glyph(page_icon(page), 18.))
                .when(!slim, |d| d.child(page.title()))
                .when(slim, |d| {
                    d.justify_center()
                        .tooltip(move |w, c| Tooltip::new(page.title()).build(w, c))
                })
        });
        stack()
            .h_full()
            .w(px(if slim { 72. } else { 185. }))
            .flex_shrink_0()
            .bg(rgb(RAIL))
            .border_r_1()
            .border_color(rgb(BORDER))
            .px(px(12.))
            .pb(px(18.))
            .child(
                row()
                    .h(px(81.))
                    .flex_shrink_0()
                    .gap(px(10.))
                    .when(slim, |d| d.justify_center())
                    .when(!slim, |d| d.pl(px(9.)))
                    .child(star())
                    .when(!slim, |d| d.child(heading("星芒 AI"))),
            )
            .child(stack().gap(px(5.)).children(entries))
            .child(gap())
            .child(rule())
            .child(
                row()
                    .mt(px(18.))
                    .gap(px(9.))
                    .justify_center()
                    .child(glyph(I::Monitor, 16.).text_color(rgb(GREY)))
                    .when(!slim, |d| d.child(small("本地开发预览"))),
            )
    }

    fn bar(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let folded = narrow || self.compact_sidebar;
        row()
            .h(px(62.))
            .px(px(23.))
            .flex_shrink_0()
            .gap(px(13.))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                interactive(
                    "desk-collapse",
                    move |s, _, c| {
                        if narrow {
                            s.drawer = true
                        } else {
                            s.compact_sidebar = !s.compact_sidebar
                        }
                        c.notify()
                    },
                    cx,
                )
                .aria_label("切换侧栏")
                .size(px(30.))
                .justify_center()
                .text_color(rgb(GREY))
                .child(glyph(
                    if folded {
                        I::PanelLeftOpen
                    } else {
                        I::PanelLeftClose
                    },
                    17.,
                )),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.))
                    .child(self.nav.page().title()),
            )
            .child(gap())
            .child(
                interactive("desk-global", Self::show_palette, cx)
                    .h(px(34.))
                    .px(px(11.))
                    .w(px(if narrow { 230. } else { 314. }))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .bg(rgb(RAIL))
                    .child(glyph(I::Search, 15.).text_color(rgb(GREY)))
                    .child(small("搜索页面和操作"))
                    .child(gap())
                    .child(
                        small(HOTKEY)
                            .text_size(px(11.))
                            .px(px(5.))
                            .bg(rgb(CARD))
                            .rounded(px(4.)),
                    ),
            )
    }
}

impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = f32::from(w.viewport_size().width);
        let height = f32::from(w.viewport_size().height);
        let narrow = width < 1010.;
        let slim = narrow || self.compact_sidebar;
        if !narrow {
            self.drawer = false
        }
        let margin = if narrow { 20. } else { 32. };
        let available = width - if slim { 72. } else { 185. } - 2. * margin;
        let page = self.nav.page();
        let content = match page {
            Page::Home => self.home(available, height, cx),
            Page::Create => self.create(available, cx),
            Page::Inspect => self.inspect(available, cx),
            Page::Guide => self.guide(available, cx),
            Page::History => self.records(available, cx),
            Page::Account => self.account_page(available, cx),
            Page::Manage => self.manage_page(available, cx),
        };
        let body = stack()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.bar(narrow, cx))
            .when_some(self.notice, |d, n| {
                d.child(
                    row()
                        .px(px(margin))
                        .h(px(33.))
                        .bg(rgb(ACTIVE))
                        .child(small(n).text_color(rgb(GOLD)))
                        .child(gap())
                        .child(
                            interactive(
                                "clear-notice",
                                |s, _, c| {
                                    s.notice = None;
                                    c.notify()
                                },
                                cx,
                            )
                            .aria_label("关闭提示")
                            .child(glyph(I::Close, 16.)),
                        ),
                )
            })
            .child(
                stack()
                    .id(("desk-main", page as usize))
                    .min_h_0()
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scrolls[page as usize])
                    .child(
                        content
                            .flex_shrink_0()
                            .w_full()
                            .px(px(margin))
                            .pt(px(if narrow { 18. } else { 25. }))
                            .pb(px(29.)),
                    ),
            );
        let mut root = row()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(rgb(NIGHT))
            .font_family(FONT)
            .text_size(px(14.))
            .text_color(rgb(TEXT))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .child(self.rail(slim, cx))
            .child(body);
        if self.drawer {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .bg(rgba(0x02070f90))
                    .child(self.rail(false, cx))
                    .child(gap().h_full().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, _, c| {
                            s.drawer = false;
                            c.notify()
                        }),
                    )),
            );
        }
        if self.command.active.is_some() {
            root = root.child(self.palette(height, cx))
        }
        root
    }
}
