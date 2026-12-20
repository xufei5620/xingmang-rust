//! The independent native canvas window. Rendering stays entirely inside GPUI.
use crate::{
    board::{Kind, PALETTES, SERIES},
    motion::{CASES, FRAMES, WARM, pct},
    paint::*,
    studio::{Cmd, Dialog, Drag, FileCmd, Intent, Studio},
};
use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_component::{
    input::{Input, Textarea},
    tooltip::Tooltip,
};
use gpui_kit::assets::IconName as I;

pub(crate) mod crop;
mod dialogs;
pub(crate) mod find;
mod group;
mod inspect;
pub(crate) mod outline;
mod projects;
mod recovery;
mod tools;

use crate::chrome::*;
const LABELS: [&str; 5] = ["山海来信", "1,000", "2,000", "5,000", "10,000"];
fn flat(id: &'static str, cmd: Cmd, cx: &Context<Studio>) -> Stateful<Div> {
    row()
        .id(id)
        .gap(px(7.))
        .justify_center()
        .flex_shrink_0()
        .rounded(px(7.))
        .cursor_pointer()
        .text_color(rgb(0xbccadc))
        .hover(|s| s.bg(rgb(ROLL)).text_color(rgb(TEXT)))
        .active(|s| s.bg(rgb(0x34435b)))
        .on_click(cx.listener(move |s, _, w, c| s.exec(cmd, w, c)))
}
fn icon_button(
    id: &'static str,
    icon: I,
    hint: &'static str,
    cmd: Cmd,
    selected: bool,
    cx: &Context<Studio>,
) -> Stateful<Div> {
    flat(id, cmd, cx)
        .size(px(35.))
        .child(glyph(icon, 17.))
        .when(selected, |el| el.bg(rgb(ACTIVE)).text_color(rgb(GOLD)))
        .tooltip(move |w, c| Tooltip::new(hint).build(w, c))
}
fn action(
    id: &'static str,
    cmd: Cmd,
    caption: &'static str,
    asset: I,
    cx: &Context<Studio>,
) -> Stateful<Div> {
    flat(id, cmd, cx)
        .px(px(13.))
        .h(px(35.))
        .bg(rgb(GOLD))
        .text_color(rgb(0x251e11))
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(|s| s.bg(rgb(0xf6d499)).text_color(rgb(0x15120b)))
        .child(glyph(asset, 16.))
        .child(caption)
}
impl Studio {
    fn top(&self, width: f32, cx: &Context<Self>) -> Div {
        use FileCmd::*;
        let compact = width < 1000.;
        let live = self.live.is_some();
        let dirty = self.project().dirty(&self.board) || self.draft_changed(cx);
        let label = self.project().label.clone();
        let file_button = |id, icon, hint, job, caption: &'static str| {
            flat(id, Cmd::File(job), cx)
                .h(px(35.))
                .px(px(if compact { 8. } else { 11. }))
                .text_size(px(13.))
                .child(glyph(icon, 16.))
                .when(!compact, |d| d.child(caption))
                .tooltip(move |w, c| Tooltip::new(hint).build(w, c))
        };
        row()
            .w_full()
            .h(px(65.))
            .flex_shrink_0()
            .px(px(if compact { 12. } else { 19. }))
            .gap(px(if compact { 7. } else { 12. }))
            .bg(rgb(RAIL))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                row()
                    .id("back-to-desk")
                    .cursor_pointer()
                    .tooltip(|w, c| Tooltip::new("显示工作台").build(w, c))
                    .on_click(|_, _, cx| crate::windows::show_desk(cx))
                    .gap(px(9.))
                    .flex_shrink_0()
                    .child(star())
                    .when(width >= 850., |d| {
                        d.child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(17.))
                                .child("星芒 AI"),
                        )
                    }),
            )
            .child(split())
            .child(
                flat("library", Cmd::File(Library), cx)
                    .px(px(9.))
                    .h(px(36.))
                    .text_size(px(13.))
                    .bg(rgb(0x212c3d))
                    .child(glyph(I::Layers, 16.).text_color(rgb(GOLD)))
                    .child("画布")
                    .child(glyph(I::ChevronDown, 13.))
                    .tooltip(|w, c| Tooltip::new("项目、示例与性能测试").build(w, c)),
            )
            .child(
                flat("tools", Cmd::File(Tools), cx)
                    .h(px(35.))
                    .px(px(8.))
                    .text_size(px(13.))
                    .child(glyph(I::Boxes, 16.))
                    .child("工具"),
            )
            .child(icon_button(
                "find-node",
                I::Search,
                "查找节点  Ctrl + F",
                Cmd::File(Find(false)),
                false,
                cx,
            ))
            .child(gap())
            .child(
                row()
                    .min_w_0()
                    .max_w(px(265.))
                    .gap(px(8.))
                    .overflow_hidden()
                    .when(dirty, |d| d.child(dot(GOLD, 6.)))
                    .child(
                        div()
                            .min_w_0()
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(label),
                    )
                    .when(width > 1190. && dirty, |d| {
                        d.child(small("未保存").flex_shrink_0().text_color(rgb(GOLD)))
                    }),
            )
            .child(gap())
            .child(
                row()
                    .gap(px(2.))
                    .flex_shrink_0()
                    .when(width >= 880., |d| {
                        d.child(
                            icon_button(
                                "undo",
                                I::Undo2,
                                "撤销  Ctrl + Z",
                                Cmd::History(false),
                                false,
                                cx,
                            )
                            .when(!self.board.can_undo(), |d| d.opacity(0.36)),
                        )
                        .child(
                            icon_button(
                                "redo",
                                I::Redo2,
                                "重做  Ctrl + Y",
                                Cmd::History(true),
                                false,
                                cx,
                            )
                            .when(!self.board.can_redo(), |d| d.opacity(0.36)),
                        )
                        .child(split())
                    })
                    .child(file_button(
                        "new",
                        I::FilePlus,
                        "新建画布  Ctrl + N",
                        Replace(Intent::New),
                        "新建",
                    ))
                    .child(file_button(
                        "open",
                        I::FolderOpen,
                        "打开画布或备份  Ctrl + O",
                        Replace(Intent::Open),
                        "打开",
                    ))
                    .child(file_button(
                        "import",
                        I::FileInput,
                        "导入旧工程  Ctrl + Shift + I",
                        Replace(Intent::Import),
                        "导入",
                    ))
                    .child(icon_button(
                        "copy-to",
                        I::SavePen,
                        "另存为  Ctrl + Shift + S",
                        Cmd::File(SaveAs),
                        false,
                        cx,
                    ))
                    .child(icon_button(
                        "panel",
                        if self.panel {
                            I::PanelRightClose
                        } else {
                            I::PanelRightOpen
                        },
                        "显示或收起属性",
                        Cmd::Panel,
                        false,
                        cx,
                    ))
                    .child(div().ml(px(7.)).child(if live {
                        action("stop", Cmd::Benchmark, "停止测试", I::Square, cx)
                    } else {
                        action("save", Cmd::File(Save), "保存", I::Save, cx)
                            .tooltip(|w, c| Tooltip::new("保存到本地  Ctrl + S").build(w, c))
                    })),
            )
    }
    fn rail(&self, height: f32, cx: &Context<Self>) -> Div {
        let button = |id, icon, hint, cmd, active| {
            icon_button(id, icon, hint, cmd, active, cx).size(px(if height < 580. {
                33.
            } else {
                38.
            }))
        };
        stack()
            .items_center()
            .w(px(62.))
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(rgb(BORDER))
            .bg(rgb(RAIL))
            .py(px(16.))
            .gap(px(8.))
            .child(button(
                "select",
                I::MousePointer2,
                "选择节点  V",
                Cmd::Tool(false),
                !self.hand,
            ))
            .child(button(
                "hand",
                I::Hand,
                "平移画布  H",
                Cmd::Tool(true),
                self.hand,
            ))
            .child(div().w(px(26.)).my(px(6.)).child(rule()))
            .child(button(
                "add-text",
                I::Type,
                "添加文本节点  T",
                Cmd::Insert(Kind::Prompt),
                false,
            ))
            .child(button(
                "add-image",
                I::ImagePlus,
                "添加图像节点  I",
                Cmd::Insert(Kind::Image),
                false,
            ))
            .child(button(
                "add-palette",
                I::Palette,
                "添加色板节点",
                Cmd::Insert(Kind::Palette),
                false,
            ))
            .when(height >= 590., |d| {
                d.child(button(
                    "quick-node",
                    I::Plus,
                    "快速添加  Ctrl + K",
                    Cmd::File(FileCmd::Find(true)),
                    false,
                ))
            })
            .when(height >= 635., |d| {
                d.child(button(
                    "outline",
                    I::ListTree,
                    "资源树  Ctrl + E",
                    Cmd::File(FileCmd::Outline),
                    false,
                ))
            })
            .child(gap())
            .child(button(
                "inspect",
                I::CircleCheck,
                "检查画布和连接顺序",
                Cmd::File(FileCmd::Inspect),
                false,
            ))
            .when(height >= 550., |d| {
                d.child(button(
                    "test",
                    I::Activity,
                    "在示例上测试性能  B",
                    Cmd::Benchmark,
                    self.live.is_some(),
                ))
            })
            .child(button(
                "key-help",
                I::CircleQuestionMark,
                "操作说明与快捷键  /",
                Cmd::Help,
                false,
            ))
    }
    fn inspector(&self, width: f32, height: f32, cx: &Context<Self>) -> Div {
        let w = if width < 995. {
            237.
        } else if width < 1220. {
            260.
        } else {
            286.
        };
        let short = height < 740.;
        let pad = if short { 14. } else { 18. };
        let iw = w - 2. * pad - 1.;
        let batch = self.multi.active() && self.live.is_none();
        let mut panel = stack()
            .w(px(w))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(RAIL))
            .border_l_1()
            .border_color(rgb(BORDER))
            .child(
                row()
                    .h(px(55.))
                    .flex_shrink_0()
                    .px(px(pad))
                    .gap(px(9.))
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(glyph(I::SlidersHorizontal, 16.).text_color(rgb(GREY)))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(if batch {
                        "多选编辑"
                    } else {
                        "节点属性"
                    }))
                    .child(gap())
                    .when_some(self.board.current().filter(|_| !batch), |d, n| {
                        d.child(
                            row()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .text_color(rgb(n.kind.color()))
                                .child(dot(n.kind.color(), 6.))
                                .child(if n.group_id.is_some() {
                                    "分组"
                                } else {
                                    n.kind.label()
                                }),
                        )
                    }),
            );
        if batch {
            return panel.child(self.group_panel(cx));
        }
        let Some(item) = self.board.current() else {
            return panel.child(
                stack()
                    .p(px(pad))
                    .gap(px(12.))
                    .child("未选择节点")
                    .child(small("点击卡片查看属性，或使用左侧工具添加节点。")),
            );
        };
        if self.selected_locked() {
            return panel.child(self.readonly_node(item, pad, iw, cx));
        }
        let value = self.editor.read(cx).value();
        let len = value.trim().len();
        let ok = (1..=crate::board::MAX_NAME_BYTES).contains(&len)
            && !value.chars().any(char::is_control);
        let changed = self.draft_changed(cx);
        let input = Styled::h(
            Input::new(&self.editor)
                .aria_label("节点名称")
                .disabled(self.locked()),
            px(36.),
        )
        .w_full()
        .bg(rgb(NIGHT))
        .font_family(FONT)
        .text_size(px(13.))
        .rounded(px(7.));
        let editor = stack()
            .gap(px(8.))
            .child(
                row().justify_between().child(small("节点名称")).child(
                    small(if len >= 850 {
                        format!("{len} / 1024 B")
                    } else if changed {
                        "编辑中".into()
                    } else {
                        String::new()
                    })
                    .text_color(rgb(if ok { SUBTLE } else { 0xff918f })),
                ),
            )
            .child(
                row()
                    .gap(px(6.))
                    .child(div().flex_1().min_w_0().child(input))
                    .child(
                        flat("apply", Cmd::Rename, cx)
                            .w(px(49.))
                            .h(px(35.))
                            .bg(rgb(if ok && changed { ACTIVE } else { CARD }))
                            .text_size(px(12.))
                            .text_color(rgb(if ok && changed { GOLD } else { GREY }))
                            .child("应用"),
                    ),
            )
            .when(!ok, |d| {
                d.child(small("请使用 1 到 1,024 字节的名称").text_color(rgb(0xf69887)))
            });
        let mut body = stack()
            .p(px(pad))
            .gap(px(if short { 14. } else { 19. }))
            .flex_shrink_0()
            .when(!self.inline, |d| d.child(editor))
            .when(self.inline, |d| {
                d.child(
                    row()
                        .gap(px(7.))
                        .child(glyph(I::Pen, 15.).text_color(rgb(GOLD)))
                        .child(small("正在画布中编辑名称")),
                )
            })
            .child(rule());
        if (item.kind == Kind::Prompt && item.group_id.is_none()) || !item.text.is_empty() {
            let text_field = Styled::h(
                Textarea::new(&self.body)
                    .aria_label("节点正文")
                    .disabled(self.locked()),
                px(if short { 120. } else { 171. }),
            )
            .w_full()
            .text_size(px(13.))
            .font_family(FONT)
            .bg(rgb(NIGHT))
            .rounded(px(7.));
            body = body.child(
                stack()
                    .gap(px(9.))
                    .child(
                        row().justify_between().child(small("正文")).child(
                            small(format!("{} 字", self.body.read(cx).value().chars().count()))
                                .text_color(rgb(SUBTLE)),
                        ),
                    )
                    .child(text_field)
                    .child(small("换行用 Enter，切换节点时自动应用。").text_color(rgb(SUBTLE))),
            );
        }
        if item.kind != Kind::Prompt {
            if matches!(item.kind, Kind::Image | Kind::Preview) {
                let attached = item.media_id.is_some();
                body = body.child(
                    stack()
                        .gap(px(7.))
                        .child(
                            flat("local-image", Cmd::File(FileCmd::Attach), cx)
                                .w_full()
                                .h(px(35.))
                                .bg(rgb(CARD))
                                .border_1()
                                .border_color(rgb(BORDER))
                                .text_size(px(13.))
                                .child(glyph(I::FolderOpen, 15.).text_color(rgb(GOLD)))
                                .child(if attached {
                                    "更换本地图片"
                                } else {
                                    "从本地选择图片"
                                }),
                        )
                        .when(!attached && !item.missing_media, |d| {
                            d.child(
                                flat("edit-example", Cmd::File(FileCmd::UseExample), cx)
                                    .w_full()
                                    .h(px(32.))
                                    .bg(rgb(ACTIVE))
                                    .text_color(rgb(GOLD))
                                    .text_size(px(12.))
                                    .child("载入示例原图  ·  1280 × 720")
                                    .tooltip(|w, c| {
                                        Tooltip::new("重新绘制选中的示例，用于裁剪、旋转和导出")
                                            .build(w, c)
                                    }),
                            )
                        })
                        .child(small("直接保存会保留原图的元数据。").text_color(rgb(SUBTLE))),
                );
            }
            if item.missing_media || self.brush.preview(item).is_none() {
                body = body.child(
                    stack()
                        .gap(px(9.))
                        .p(px(13.))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .rounded(px(8.))
                        .bg(rgb(NIGHT))
                        .child(
                            row()
                                .gap(px(8.))
                                .text_color(rgb(GOLD))
                                .child(glyph(I::ImageOff, 16.))
                                .child("原素材未导入"),
                        )
                        .child(small("可重新选择本地原图，或使用下方示例。")),
                );
            } else if let Some(asset) = item
                .media_id
                .as_deref()
                .and_then(|id| self.board.picture(id))
                && let Some(full) = self.brush.preview(item)
            {
                use xingmang_media::Transform::*;
                let (pw, ph) = asset.size();
                let adjust = |id, label: &'static str, op| {
                    flat(id, Cmd::File(FileCmd::Adjust(op)), cx)
                        .h(px(30.))
                        .flex_1()
                        .text_size(px(12.))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .child(label)
                };
                body = body.child(
                    stack()
                        .gap(px(9.))
                        .child(
                            row()
                                .justify_between()
                                .child(small("当前图片"))
                                .child(small(format!("{pw} × {ph}"))),
                        )
                        .child(small(format!(
                            "{}   ·   {:.1} KiB",
                            asset.mime(),
                            asset.original().len() as f64 / 1024.
                        )))
                        .child(
                            row()
                                .gap(px(6.))
                                .child(adjust("ccw", "左转 90°", Rotate270))
                                .child(adjust("cw", "右转 90°", Rotate90)),
                        )
                        .child(
                            row()
                                .gap(px(6.))
                                .child(adjust("flip-x", "左右镜像", FlipHorizontal))
                                .child(adjust("flip-y", "上下镜像", FlipVertical)),
                        )
                        .child(
                            flat("photo-edit", Cmd::File(FileCmd::EditPhoto), cx)
                                .h(px(33.))
                                .w_full()
                                .bg(rgb(0x243449))
                                .text_size(px(13.))
                                .child(glyph(I::Scan, 15.))
                                .child("裁剪与宫格切片"),
                        )
                        .child(
                            small("编辑会生成不含原始元数据的 PNG，可撤销。")
                                .text_color(rgb(SUBTLE)),
                        )
                        .child(
                            flat("export-image", Cmd::File(FileCmd::ExportPhoto), cx)
                                .w_full()
                                .h(px(32.))
                                .bg(rgb(ACTIVE))
                                .text_color(rgb(GOLD))
                                .text_size(px(12.))
                                .child(format!(
                                    "另存图片  ·  {}",
                                    asset.extension().to_ascii_uppercase()
                                )),
                        )
                        .child(
                            img(full)
                                .w(px(iw))
                                .h(px(iw * 0.64))
                                .rounded(px(8.))
                                .object_fit(ObjectFit::Contain),
                        ),
                );
            } else if height >= 655. {
                let preview = img(self.brush.images[item.art].clone())
                    .w(px(iw))
                    .h(px(iw * 9. / 16.))
                    .rounded(px(8.))
                    .object_fit(ObjectFit::Cover);
                body = body.child(
                    stack()
                        .gap(px(9.))
                        .child(
                            row()
                                .justify_between()
                                .child(small("素材预览"))
                                .child(small("16 ∶ 9")),
                        )
                        .child(preview)
                        .child(
                            row().w_full().gap(px(4.)).children(
                                PALETTES[item.art]
                                    .into_iter()
                                    .map(|c| div().flex_1().h(px(9.)).rounded(px(2.)).bg(rgb(c))),
                            ),
                        ),
                );
            }
            let thumbs = SERIES.iter().enumerate().map(|(i, &t)| {
                let chosen = !item.missing_media && item.media_id.is_none() && i == item.art;
                let wide = (iw - 14.) / 3.;
                stack()
                    .id(("art", i))
                    .w(px(wide))
                    .gap(px(6.))
                    .items_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(wide))
                            .p(px(2.))
                            .border_1()
                            .border_color(rgb(if chosen { GOLD } else { BORDER }))
                            .rounded(px(7.))
                            .hover(|s| s.border_color(rgb(GREY)))
                            .child(
                                img(self.brush.images[i].clone())
                                    .w(px(wide - 6.))
                                    .h(px((wide - 6.) * 0.68))
                                    .rounded(px(4.))
                                    .object_fit(ObjectFit::Cover),
                            ),
                    )
                    .child(small(t).text_size(px(11.)).text_color(rgb(if chosen {
                        GOLD
                    } else {
                        GREY
                    })))
                    .on_click(cx.listener(move |s, _, win, c| s.exec(Cmd::Picture(i), win, c)))
            });
            body = body.child(
                stack()
                    .gap(px(10.))
                    .child(small("切换示例素材"))
                    .child(row().gap(px(7.)).children(thumbs)),
            );
        }
        body = body.child(self.organize(cx));
        if height >= 780. && item.group_id.is_none() {
            let id = self.board.selection.unwrap_or(0);
            let n_in = self
                .board
                .links
                .iter()
                .filter(|&&(a, b)| b == id && !self.board.nodes[a].hidden)
                .count();
            let n_out = self
                .board
                .links
                .iter()
                .filter(|&&(a, b)| a == id && !self.board.nodes[b].hidden)
                .count();
            body = body.child(rule()).child(
                row()
                    .gap(px(8.))
                    .child(glyph(I::Link2, 15.).text_color(rgb(GREY)))
                    .child(small("节点连接"))
                    .child(gap())
                    .child(small(format!("{n_in} 入   ·   {n_out} 出"))),
            );
        }
        let btn = |id, icon, caption: &'static str, cmd| {
            flat(id, cmd, cx)
                .h(px(33.))
                .flex_1()
                .border_1()
                .border_color(rgb(BORDER))
                .text_size(px(12.5))
                .child(glyph(icon, 14.))
                .child(caption)
        };
        panel = panel.child(
            div()
                .id("props")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(body),
        );
        panel.child(
            stack()
                .gap(px(12.))
                .px(px(pad))
                .pb(px(pad))
                .flex_shrink_0()
                .child(rule())
                .child(
                    row()
                        .gap(px(8.))
                        .child(btn("dup", I::Copy, "复制", Cmd::Duplicate))
                        .child(btn("delete", I::Trash, "删除", Cmd::Remove)),
                ),
        )
    }
    fn workspace(&self, cx: &Context<Self>) -> Div {
        let owner = cx.entity();
        let paint = canvas(
            |_, _, _| (),
            move |area, _, w, c| {
                owner.update(c, |s, c| {
                    s.origin = [area.origin.x.into(), area.origin.y.into()];
                    s.board
                        .resize(area.size.width.into(), area.size.height.into());
                    let wire = if let Some(Drag::Wire { from, tip }) = s.drag {
                        Some((from, tip))
                    } else {
                        None
                    };
                    s.brush.paint(&s.board, area, wire, w, c);
                    s.paint_group(area, w);
                    s.paint_guides(area, w);
                })
            },
        )
        .size_full();
        let cursor = if matches!(self.drag, Some(Drag::Wire { .. } | Drag::Marquee { .. })) {
            CursorStyle::Crosshair
        } else if self.drag.is_some() {
            CursorStyle::ClosedHand
        } else if self.hand || self.space_pan {
            CursorStyle::OpenHand
        } else {
            CursorStyle::Arrow
        };
        let pad = div()
            .size_full()
            .overflow_hidden()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::down))
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::up))
            .on_mouse_up_out(MouseButton::Right, cx.listener(Self::up))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::up))
            .on_scroll(cx.listener(Self::wheel))
            .on_pinch(cx.listener(|s, e: &PinchEvent, _, cx| {
                if !s.locked() && !s.inline && s.drag.is_none() {
                    s.board.zoom(s.local(e.position), 1. + e.delta as f64);
                    cx.notify()
                }
            }))
            .child(paint);
        let z = self.board.view.z;
        let zoom_bar = row()
            .absolute()
            .left(px(18.))
            .bottom(px(16.))
            .p(px(4.))
            .bg(rgb(RAIL))
            .border_1()
            .border_color(rgb(BORDER))
            .rounded(px(10.))
            .occlude()
            .child(
                icon_button("out", I::Minus, "缩小  −", Cmd::Zoom(1. / 1.22), false, cx)
                    .size(px(30.)),
            )
            .child(
                flat("zlabel", Cmd::Detail, cx)
                    .w(px(56.))
                    .h(px(29.))
                    .text_size(px(12.))
                    .child(if z < 0.1 {
                        format!("{:.1}%", 100. * z)
                    } else {
                        format!("{:.0}%", 100. * z)
                    })
                    .tooltip(|w, c| Tooltip::new("聚焦选中节点  0").build(w, c)),
            )
            .child(icon_button("in", I::Plus, "放大  +", Cmd::Zoom(1.22), false, cx).size(px(30.)))
            .child(split())
            .child(
                flat("fit", Cmd::Fit, cx)
                    .h(px(29.))
                    .px(px(8.))
                    .text_size(px(12.))
                    .child(glyph(I::Scan, 15.))
                    .child("全览"),
            )
            .child(
                flat("detail", Cmd::Detail, cx)
                    .h(px(29.))
                    .px(px(8.))
                    .text_size(px(12.))
                    .child("近看"),
            )
            .child(split())
            .child(
                flat("snap-drag", Cmd::Snap, cx)
                    .h(px(29.))
                    .px(px(7.))
                    .text_size(px(12.))
                    .when(self.snapping, |d| d.bg(rgb(ACTIVE)).text_color(rgb(GOLD)))
                    .child("吸附")
                    .tooltip(|w, c| Tooltip::new("拖动节点时自动对齐").build(w, c)),
            );
        let mut wrap = div()
            .relative()
            .flex_1()
            .h_full()
            .min_w_0()
            .overflow_hidden()
            .bg(rgb(NIGHT))
            .child(pad)
            .child(zoom_bar);
        if self.board.visible_nodes().next().is_none() {
            wrap = wrap.child(
                row()
                    .absolute()
                    .inset_0()
                    .bottom(px(44.))
                    .justify_center()
                    .child(
                        stack()
                            .items_center()
                            .gap(px(13.))
                            .child(glyph(I::Layers, 34.).text_color(rgb(GOLD)))
                            .child(
                                div()
                                    .text_size(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("画布还是空的"),
                            )
                            .child(small("从一个想法开始，或导入已有的星芒工程。"))
                            .child(
                                row()
                                    .gap(px(10.))
                                    .mt(px(7.))
                                    .child(action(
                                        "empty-text",
                                        Cmd::Insert(Kind::Prompt),
                                        "添加文本",
                                        I::Type,
                                        cx,
                                    ))
                                    .child(
                                        flat(
                                            "empty-open",
                                            Cmd::File(FileCmd::Replace(Intent::Import)),
                                            cx,
                                        )
                                        .px(px(10.))
                                        .h(px(35.))
                                        .child(glyph(I::FileInput, 15.))
                                        .child("导入工程"),
                                    ),
                            ),
                    ),
            );
        }
        if let Some(live) = &self.live {
            let idx = live.scenario.min(3);
            let title = format!(
                "测试中    {} / 4    ·    {}     {}%",
                idx + 1,
                CASES[idx].label(),
                (idx * (FRAMES + WARM) + live.i) * 100 / (CASES.len() * (FRAMES + WARM))
            );
            wrap = wrap.child(
                row()
                    .absolute()
                    .top(px(16.))
                    .left(px(17.))
                    .p(px(10.))
                    .gap(px(8.))
                    .rounded(px(8.))
                    .bg(rgb(CARD))
                    .text_size(px(12.))
                    .text_color(rgb(GOLD))
                    .child(glyph(I::Activity, 16.))
                    .child(title),
            )
        }
        if self.board.scale != 0 && !self.board.view.overview() {
            let entity = cx.entity();
            let mini = canvas(
                |_, _, _| (),
                move |b, _, window, c| {
                    let s = entity.read(c);
                    let v = s.board.view;
                    let Some([l, t, r, bot]) = s.board.extent() else {
                        return;
                    };
                    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                    let sf = ((w - 12.) as f64 / (r - l).max(1.))
                        .min((h - 12.) as f64 / (bot - t).max(1.));
                    let x = f64::from(f32::from(b.center().x));
                    let y = f64::from(f32::from(b.center().y));
                    let q = |a: f64, k: f64| {
                        point(
                            px((x + (a - (r + l) * 0.5) * sf) as f32),
                            px((y + (k - (bot + t) * 0.5) * sf) as f32),
                        )
                    };
                    window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
                        for (_, n) in s.board.nodes.iter().enumerate().filter(|(i, n)| {
                            !n.hidden
                                && (i.wrapping_mul(2654435761) ^ (i.wrapping_mul(747796405) >> 10))
                                    % s.board.nodes.len()
                                    < 750
                        }) {
                            window.paint_quad(fill(
                                Bounds::new(q(n.x, n.y), size(px(2.), px(1.7))),
                                rgb(0x465b78),
                            ));
                        }
                        let rect = Bounds::new(
                            q(v.x - v.width / v.z * 0.5, v.y - v.height / v.z * 0.5),
                            size(
                                px((v.width * sf / v.z).max(2.) as f32),
                                px((v.height * sf / v.z).max(2.) as f32),
                            ),
                        );
                        window.paint_quad(
                            fill(rect, rgba(0xeac17d24))
                                .border_widths(px(1.))
                                .border_color(rgb(GOLD)),
                        );
                    });
                },
            )
            .size_full();
            wrap = wrap.child(
                div()
                    .absolute()
                    .right(px(16.))
                    .bottom(px(16.))
                    .w(px(126.))
                    .h(px(78.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .bg(rgb(RAIL))
                    .occlude()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, c| s.exec(Cmd::Fit, w, c)),
                    )
                    .child(mini),
            );
        }
        if self.inline
            && let Some(current) = self.board.current()
        {
            let [x, y, w, _] = self.board.view.rect(current);
            let width = (w + 66.)
                .clamp(264., 360.)
                .min(self.board.view.width as f32 - 16.);
            let left = (x + w * 0.5 - width * 0.5)
                .clamp(8., (self.board.view.width as f32 - width - 8.).max(8.));
            let top = (y - 8.).clamp(8., (self.board.view.height as f32 - 64.).max(8.));
            let edit = Styled::h(
                Input::new(&self.editor).aria_label("在画布上修改名称"),
                px(36.),
            )
            .w_full()
            .bg(rgb(NIGHT))
            .font_family(FONT)
            .text_size(px(14.))
            .rounded(px(6.));
            wrap = wrap.child(
                row()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(width))
                    .p(px(6.))
                    .gap(px(3.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(GOLD))
                    .bg(rgb(RAIL))
                    .occlude()
                    .child(div().flex_1().min_w_0().child(edit))
                    .child(icon_button(
                        "accept-inline",
                        I::Check,
                        "应用名称  Enter",
                        Cmd::Rename,
                        true,
                        cx,
                    ))
                    .child(icon_button(
                        "cancel-inline",
                        I::X,
                        "取消  Esc",
                        Cmd::Dismiss,
                        false,
                        cx,
                    )),
            );
        }
        wrap
    }
    fn foot(&self, width: f32, cx: &Context<Self>) -> Div {
        let (n, m) = self.board.counts();
        let idle = if self.board.view.overview() {
            "双击节点近看    ·    滚轮缩放"
        } else {
            "左拖框选    ·    右拖平移    ·    从圆点拖出连线"
        };
        let hint = if self.inline && self.status.is_empty() {
            "输入名称后按 Enter 应用，Esc 取消"
        } else if self.live.is_some() {
            "按 Esc 停止测试"
        } else if self.status.is_empty() {
            idle
        } else {
            &self.status
        };
        row()
            .h(px(35.))
            .flex_shrink_0()
            .w_full()
            .border_t_1()
            .border_color(rgb(BORDER))
            .bg(rgb(RAIL))
            .px(px(18.))
            .gap(px(12.))
            .child(
                row()
                    .gap(px(7.))
                    .child(dot(0x6aceae, 6.))
                    .child(small("本地画布")),
            )
            .child(split())
            .child(small(format!("{n} 节点")))
            .child(small(format!("{m} 连线")))
            .when(self.multi.active() && self.live.is_none(), |d| {
                d.child(small(format!("已选 {}", self.multi.group.len())).text_color(rgb(GOLD)))
            })
            .when(width >= 1050., |d| {
                d.child(split()).child(small(if self.board.view.overview() {
                    "简图模式"
                } else {
                    "精细模式"
                }))
            })
            .when(
                self.board.scale == 0 && self.live.is_none() && self.recovery.available(),
                |d| {
                    let (label, warning) = self.recovery.caption();
                    d.child(split()).child(
                        flat("drafts-status", Cmd::File(FileCmd::Recovery), cx)
                            .text_size(px(12.5))
                            .px(px(4.))
                            .h(px(25.))
                            .text_color(rgb(if warning { GOLD } else { GREY }))
                            .child(glyph(
                                if warning { I::ClockAlert } else { I::FileClock },
                                14.,
                            ))
                            .child(label)
                            .tooltip(|w, c| {
                                Tooltip::new("本机恢复草稿仅保护工作画布。按 Ctrl+S 保存工程。")
                                    .build(w, c)
                            }),
                    )
                },
            )
            .child(gap())
            .child(
                small(hint.to_string())
                    .truncate()
                    .text_color(rgb(if self.status.is_empty() { GREY } else { GOLD })),
            )
            .when(width >= 1100., |d| {
                d.child(split())
                    .child(small("Rust   /   GPUI").text_color(rgb(SUBTLE)))
            })
    }
    fn overlay(&self, height: f32, cx: &Context<Self>) -> Div {
        let has_perf = self.results.is_some();
        let mut inner = stack()
            .rounded(px(14.))
            .w(px(466.))
            .gap(px(14.))
            .bg(rgb(RAIL))
            .border_1()
            .border_color(rgb(0x39465a))
            .p(px(22.))
            .occlude()
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        glyph(if has_perf { I::Activity } else { I::Keyboard }, 20.)
                            .text_color(rgb(GOLD)),
                    )
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if has_perf {
                                "窗口帧间隔"
                            } else {
                                "画布操作"
                            }),
                    )
                    .child(gap())
                    .child(icon_button(
                        "close",
                        I::X,
                        "关闭  Esc",
                        Cmd::Dismiss,
                        false,
                        cx,
                    )),
            );
        if let Some((scale, data)) = &self.results {
            inner = inner
                .child(small(format!(
                    "{}   /   每项 {} 帧   /   毫秒，越低越好",
                    LABELS[*scale], FRAMES
                )))
                .child(rule())
                .child(
                    row()
                        .justify_between()
                        .children(["操作", "中位数", "P95", "最长间隔"].into_iter().map(small)),
                );
            for (mode, times) in CASES.into_iter().zip(data) {
                inner = inner.child(
                    row()
                        .text_size(px(13.))
                        .child(div().w(px(111.)).child(mode.label()))
                        .child(div().w(px(108.)).child(format!("{:.2}", pct(times, 50))))
                        .child(
                            div()
                                .w(px(92.))
                                .text_color(rgb(GOLD))
                                .child(format!("{:.2}", pct(times, 95))),
                        )
                        .child(gap())
                        .child(format!("{:.2}", pct(times, 100))),
                );
            }
            inner = inner
                .child(rule())
                .child(small(
                    "窗口回调间隔受屏幕刷新率和系统调度影响。测试已结束，画布恢复到测试前的状态。",
                ))
                .child(
                    row()
                        .justify_end()
                        .gap(px(12.))
                        .child(
                            flat("again", Cmd::Benchmark, cx)
                                .h(px(34.))
                                .px(px(12.))
                                .child("再测一次"),
                        )
                        .child(action("ok", Cmd::Dismiss, "返回画布", I::Check, cx)),
                );
        } else {
            let mut hints = stack()
                .id("help-scroller")
                .gap(px(9.))
                .overflow_y_scroll()
                .max_h(px((height - 200.).max(110.)));
            for (hint, key) in [
                ("选择  /  平移工具", "V  /  H"),
                ("添加文本  /  图像", "T  /  I"),
                ("查找节点  /  快速添加", "Ctrl + F  /  Ctrl + K"),
                ("打开资源树", "Ctrl + E"),
                ("成组  /  解组", "Ctrl + G  /  Ctrl + Shift + G"),
                ("锁定  /  解锁", "Ctrl + Shift + L"),
                ("框选  /  增减选择", "左键拖动  /  Shift + 单击"),
                ("平移画布", "右键拖动  /  按住空格拖动"),
                ("全选  /  复制  /  粘贴", "Ctrl + A  /  C  /  V"),
                ("创建副本  /  拖出副本", "Ctrl + D  /  Alt + 拖动"),
                ("复制并保留选区外的输入", "Shift + Alt + 拖动"),
                ("删除  /  取消操作", "Delete  /  Esc"),
                ("撤销  /  重做", "Ctrl + Z  /  Ctrl + Y"),
                ("全览  /  近看", "F  /  0"),
                ("自动排列整图", "Ctrl + L"),
                ("在指定位置快速添加", "双击空白处"),
                ("压力图  /  工作画布", "1 ～ 4  /  5"),
                ("新建  /  打开  /  保存", "Ctrl + N  /  O  /  S"),
                ("导入  /  另存为", "Ctrl + Shift + I  /  S"),
                ("重命名  /  性能测试", "F2  /  B"),
            ] {
                hints = hints.child(
                    row()
                        .flex_shrink_0()
                        .justify_between()
                        .text_size(px(13.))
                        .child(hint)
                        .child(small(key).text_color(rgb(GOLD))),
                );
            }
            inner = inner.child(hints).child(rule()).child(small(
                "滚动查看全部快捷键。拖动节点右侧圆点可连接，再连一次断开。macOS 用 ⌘ 代替 Ctrl。",
            ));
        }
        row()
            .absolute()
            .inset_0()
            .justify_center()
            .bg(rgba(0x050b15ae))
            .occlude()
            .child(inner)
    }
}
impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.watch_draft(window, cx);
        if self.live.is_none() {
            self.brush.sync_pictures(&self.board, window);
        }
        let screen = window.viewport_size();
        let width = f32::from(screen.width);
        let height = f32::from(screen.height);
        let mut root = stack()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(NIGHT))
            .font_family(FONT)
            .text_size(px(14.))
            .text_color(rgb(TEXT))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::capture))
            .capture_key_up(cx.listener(Self::release_key))
            .on_key_down(cx.listener(Self::key))
            .child(self.top(width, cx))
            .child(
                row()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.rail(height, cx))
                    .child(self.workspace(cx))
                    .when(self.panel, |d| d.child(self.inspector(width, height, cx))),
            )
            .child(self.foot(width, cx));
        if self.help || self.results.is_some() {
            root = root.child(self.overlay(height, cx));
        }
        if !matches!(self.files.dialog, Dialog::None) {
            root = root.child(self.file_dialog(width, height, cx));
        }
        root
    }
}
