//! Account key metadata and model names are selected in different steps.
//! Neither step can issue a key. The last step re-reads both before writing.
use super::*;
use xingmang_account_service::{
    Client,
    installation::Installation,
    provision::{KeyMenu, ModelMenu},
};

const PAGE: usize = 4;
pub(super) enum Query {
    Keys(Installation, u64, Line),
    Choose(Box<KeyMenu>, u64),
    Manual(Client, Line, Zeroizing<String>),
}
pub(super) enum Dialog {
    Keys(Box<KeyMenu>, usize),
    Models(Box<ModelMenu>, usize),
}
pub(super) struct Choice {
    pub menu: Box<ModelMenu>,
    pub id: String,
}
impl Choice {
    pub fn apply(self, stop: &AtomicBool) -> Result<Receipt> {
        let summary = self.menu.confirm(&self.id, stop)?;
        Ok(Receipt::Status(
            summary,
            "已复核密钥和可用型号，配置回读一致。请重启已打开的工具。",
        ))
    }
}
impl Query {
    pub fn run(self, root: &Path, tool: Tool, stop: &AtomicBool) -> Result<Receipt> {
        let dialog = match self {
            Self::Keys(session, generation, line) => {
                let menu = session.key_menu(root, tool, generation, line, stop)?;
                if menu.keys().is_empty() {
                    return Err("没有可选的密钥，请检查分组、额度和有效期。");
                }
                Dialog::Keys(Box::new(menu), 0)
            }
            Self::Choose(menu, id) => Dialog::Models(Box::new(menu.choose(id, stop)?), 0),
            Self::Manual(client, line, key) => Dialog::Models(
                Box::new(client.manual_models(root, tool, line, &key, stop)?),
                0,
            ),
        };
        Ok(Receipt::Pending(Pending::Picker(dialog)))
    }
}
impl Dialog {
    fn page(&self) -> usize {
        match self {
            Self::Keys(_, n) | Self::Models(_, n) => *n,
        }
    }
    fn count(&self) -> usize {
        match self {
            Self::Keys(m, _) => m.keys().len(),
            Self::Models(m, _) => m.ids().len(),
        }
    }
    fn active(&self) -> bool {
        match self {
            Self::Keys(m, _) => m.active(),
            Self::Models(m, _) => m.active(),
        }
    }
    fn row(&self, index: usize, cx: &Context<Desk>) -> Stateful<Div> {
        let (name, detail, mark) = match self {
            Self::Keys(keys, _) => {
                let k = &keys.keys()[index];
                (
                    k.name().to_owned(),
                    format!("{}   ·   {}", k.group(), k.masked()),
                    if Some(k.id()) == keys.current() {
                        "正在使用"
                    } else {
                        "查型号"
                    },
                )
            }
            Self::Models(menu, _) => (
                menu.ids()[index].clone(),
                menu.chosen()
                    .map(|k| k.group().to_owned())
                    .unwrap_or_else(|| "手动密钥".into()),
                "预览变更",
            ),
        };
        interactive(
            ("key-choice", index),
            move |s, w, c| s.pick_from_menu(index, w, c),
            cx,
        )
        .aria_label(format!("{name} {detail} {mark}"))
        .w_full()
        .h(px(54.))
        .bg(rgb(NIGHT))
        .hover(|s| s.bg(rgb(ACTIVE)))
        .rounded(px(8.))
        .px(px(13.))
        .gap(px(12.))
        .child(
            stack()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(div().truncate().child(name))
                .child(small(detail).truncate()),
        )
        .child(small(mark).text_color(rgb(BLUE)))
    }
    pub(super) fn render(&self, tool: Tool, cx: &Context<Desk>) -> Div {
        let caption = match self {
            Self::Keys(..) => "选择已有密钥",
            Self::Models(..) => "选择可用型号",
        };
        let page = self.page();
        let count = self.count();
        let mut card = home::frame().gap(px(10.)).child(
            row()
                .gap(px(10.))
                .child(heading(caption))
                .child(badge(tool.title(), GOLD))
                .child(gap())
                .child(control(
                    interactive("picker-dismiss", Desk::dismiss_tool, cx),
                    I::X,
                    "取消",
                    false,
                )),
        );
        if !self.active() {
            return card.child(small("登录已失效，请取消后重新登录。").text_color(rgb(GOLD)));
        }
        let detail = match self {
            Self::Keys(..) => "选择后会用这把密钥查询可用型号，不会创建密钥或改动文件。",
            Self::Models(..) => "选择后可预览设置。确认写入时将再次核对可用型号。",
        };
        card = card
            .child(small(detail))
            .children((page * PAGE..count.min((page + 1) * PAGE)).map(|index| self.row(index, cx)));
        if count > PAGE {
            card = card.child(
                row()
                    .gap(px(10.))
                    .child(small(format!(
                        "第 {} / {} 页",
                        page + 1,
                        count.div_ceil(PAGE)
                    )))
                    .child(gap())
                    .when(page > 0, |r| {
                        r.child(
                            interactive(
                                "picker-prev",
                                move |s, _, c| s.picker_page(page - 1, c),
                                cx,
                            )
                            .h(px(30.))
                            .px(px(8.))
                            .text_color(rgb(BLUE))
                            .child("上一页"),
                        )
                    })
                    .when((page + 1) * PAGE < count, |r| {
                        r.child(
                            interactive(
                                "picker-next",
                                move |s, _, c| s.picker_page(page + 1, c),
                                cx,
                            )
                            .h(px(30.))
                            .px(px(8.))
                            .text_color(rgb(BLUE))
                            .child("下一页"),
                        )
                    }),
            );
        }
        card
    }
}

pub(super) fn supported(tool: Tool) -> bool {
    TOOLS_MANAGED.contains(&tool) || matches!(tool, Tool::CodexDesktop | Tool::AntigravityDesktop)
}
impl Desk {
    pub(super) fn open_choices(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let m = &self.manager;
        if m.busy()
            || m.confirming()
            || m.composing(cx)
            || !supported(m.tool)
            || m.mode.platform().is_some()
        {
            return;
        }
        let query = if m.mode == ProfileMode::Manual {
            let key = Zeroizing::new(m.fields.key.read(cx).value().to_string());
            if key.trim().is_empty() {
                self.manager.mark("请先输入密钥。", true);
                cx.notify();
                return;
            }
            let line = m.line;
            self.manager.fields = Fields::new(w, cx);
            Query::Manual(self.account.tool_client(), line, key)
        } else {
            let Some((permit, generation, _)) = self.account.installation() else {
                self.require_install_login(w, cx);
                return;
            };
            Query::Keys(permit, generation, m.line)
        };
        self.work_on_tool(Work::Query(Box::new(query)), w, cx);
    }
    fn picker_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let Some(Pending::Picker(menu)) = &mut self.manager.pending else {
            return;
        };
        if page >= menu.count().div_ceil(PAGE) {
            return;
        }
        let (Dialog::Keys(_, pos) | Dialog::Models(_, pos)) = menu;
        *pos = page;
        self.scrolls[Page::Manage as usize].scroll_to_item(0);
        cx.notify();
    }
    pub(super) fn pick_from_menu(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(Pending::Picker(p)) = &self.manager.pending else {
            return;
        };
        if index >= p.count() || index / PAGE != p.page() || self.manager.busy() {
            return;
        }
        let Some(Pending::Picker(p)) = self.manager.pending.take() else {
            return;
        };
        if !p.active() {
            self.manager.mark("登录已失效，请重新登录。", true);
            cx.notify();
            return;
        }
        match p {
            Dialog::Keys(keys, _) => {
                let id = keys.keys()[index].id();
                self.work_on_tool(Work::Query(Box::new(Query::Choose(keys, id))), w, cx);
            }
            Dialog::Models(menu, _) => {
                let id = menu.ids()[index].clone();
                self.manager.pending = Some(Pending::Choose(Box::new(Choice { menu, id })));
                self.scrolls[Page::Manage as usize].scroll_to_item(0);
                w.focus(&self.focus, cx);
                cx.notify();
            }
        }
    }
}
