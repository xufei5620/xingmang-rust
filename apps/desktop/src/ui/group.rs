//! Draw feedback in screen space. A preview must not dirty the board or
//! allocate a second document, even with all nodes selected.
use super::*;
use crate::{board::Arrangement, studio::SelectCmd};

const OUTLINE_LIMIT: usize = 384;

impl Studio {
    pub(super) fn paint_guides(&self, area: Bounds<Pixels>, w: &mut Window) {
        let Some(result) = self.snap_result else {
            return;
        };
        let v = self.board.view;
        let to_x = |value: f64| ((value - v.x) * v.z + v.width * 0.5) as f32;
        let to_y = |value: f64| ((value - v.y) * v.z + v.height * 0.5) as f32;
        w.with_content_mask(Some(ContentMask { bounds: area }), |w| {
            let mut mark = |x: f32, y: f32, a: f32, b: f32| {
                if a > 0. && b > 0. {
                    w.paint_quad(fill(
                        Bounds::new(
                            point(area.origin.x + px(x), area.origin.y + px(y)),
                            size(px(a), px(b)),
                        ),
                        rgba(0x7fdfe8e0),
                    ));
                }
            };
            if let Some(line) = result.guide_x {
                let (origin, end) = (
                    to_y(line.start).max(0.),
                    to_y(line.end).min(v.height as f32),
                );
                mark(to_x(line.position), origin, 1., end - origin);
            }
            if let Some(line) = result.guide_y {
                let (origin, end) = (to_x(line.start).max(0.), to_x(line.end).min(v.width as f32));
                mark(origin, to_y(line.position), end - origin, 1.);
            }
        });
    }

    pub(super) fn paint_group(&self, area: Bounds<Pixels>, w: &mut Window) {
        if self.live.is_some() {
            return;
        }
        let (offset, copy) = match self.drag {
            Some(Drag::Group { at, tip, mode, .. }) => (
                [tip[0] - at[0], tip[1] - at[1]],
                mode != crate::studio::GroupMode::Move,
            ),
            _ => ([0., 0.], false),
        };
        let moved = offset[0].hypot(offset[1]) >= 3.;
        let box_select = matches!(self.drag, Some(Drag::Marquee { .. }));
        if !self.multi.active() && !moved && !box_select {
            return;
        }
        let width: f32 = area.size.width.into();
        let height: f32 = area.size.height.into();
        w.with_content_mask(Some(ContentMask { bounds: area }), |w| {
            let mut outline = |[x, y, x2, y2]: [f32; 4], color: u32, alpha: u32| {
                if x2 < 0. || y2 < 0. || x > width || y > height {
                    return;
                }
                let left = x.max(-4.);
                let top = y.max(-4.);
                let right_edge = x2.min(width + 4.).max(left + 2.);
                let bottom_edge = y2.min(height + 4.).max(top + 2.);
                let r = Bounds::new(
                    point(area.origin.x + px(left), area.origin.y + px(top)),
                    size(px(right_edge - left), px(bottom_edge - top)),
                );
                w.paint_quad(
                    fill(r, rgba((color << 8) | alpha))
                        .border_widths(px(1.5))
                        .border_color(rgb(color))
                        .corner_radii(px(if box_select {
                            3.
                        } else {
                            (self.board.view.z as f32 * 12.)
                                .clamp(3., 24.)
                                .min((right_edge - left) * 0.5)
                                .min((bottom_edge - top) * 0.5)
                        })),
                );
            };
            if self.multi.active() || moved {
                let mut bounds = [
                    f32::INFINITY,
                    f32::INFINITY,
                    f32::NEG_INFINITY,
                    f32::NEG_INFINITY,
                ];
                let mut visible = Vec::new();
                let cards = match &self.drag {
                    Some(Drag::Group { preview, .. }) => preview.as_slice(),
                    _ => self.multi.group.as_slice(),
                };
                for &i in cards {
                    let Some(n) = self.board.nodes.get(i).filter(|n| !n.hidden) else {
                        continue;
                    };
                    let [x, y, a, b] = self.board.view.rect(n);
                    let (left, top) = (x + offset[0], y + offset[1]);
                    let (right, bottom) = (left + a, top + b);
                    bounds[0] = bounds[0].min(left);
                    bounds[1] = bounds[1].min(top);
                    bounds[2] = bounds[2].max(right);
                    bounds[3] = bounds[3].max(bottom);
                    if !moved && self.board.selection == Some(i) {
                        continue;
                    }
                    if visible.len() <= OUTLINE_LIMIT
                        && right >= 0.
                        && bottom >= 0.
                        && left <= width
                        && top <= height
                    {
                        visible.push([left, top, right, bottom]);
                    }
                }
                let color = if copy { 0x6aceae } else { GOLD };
                if visible.len() <= OUTLINE_LIMIT {
                    for r in visible {
                        outline(r, color, if moved { 0x33 } else { 0x0d })
                    }
                } else {
                    outline(bounds, color, 0x15);
                }
            }
            if let Some(Drag::Marquee { at, tip, .. }) = self.drag {
                outline(
                    [
                        at[0].min(tip[0]),
                        at[1].min(tip[1]),
                        at[0].max(tip[0]),
                        at[1].max(tip[1]),
                    ],
                    GOLD,
                    0x20,
                )
            }
        });
    }

    pub(super) fn group_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        use Arrangement::*;
        let count = self.multi.group.len();
        let layout = |id, label: &'static str, mode| {
            flat(id, Cmd::Select(SelectCmd::Layout(mode)), cx)
                .h(px(34.))
                .flex_1()
                .min_w_0()
                .text_size(px(13.))
                .bg(rgb(0x24344a))
                .child(label)
        };
        let align = |id, caption: &'static str, mode| {
            let disabled = count < 3 && matches!(mode, DistributeX | DistributeY);
            let button = if disabled {
                row()
                    .id(id)
                    .justify_center()
                    .opacity(0.4)
                    .tooltip(|w, c| Tooltip::new("至少选择三个节点才能分布").build(w, c))
            } else {
                flat(id, Cmd::Select(SelectCmd::Arrange(mode)), cx)
            };
            button
                .flex_1()
                .min_w_0()
                .h(px(35.))
                .bg(rgb(0x222e40))
                .rounded(px(6.))
                .text_size(px(13.))
                .child(caption)
        };
        let line = || row().gap(px(6.)).w_full().flex_shrink_0();
        let caption = |name| small(name).my(px(4.)).text_color(rgb(0xb9c8db));
        stack()
            .id("group-panel")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(16.))
            .gap(px(8.))
            .child(
                row()
                    .gap(px(9.))
                    .child(glyph(I::Layers, 17.).text_color(rgb(GOLD)))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(GOLD))
                            .child(format!("已选择 {count} 个节点")),
                    ),
            )
            .child(small("拖动一起移动，Alt 拖动创建副本。").mb(px(6.)))
            .child(self.organize(cx))
            .child(rule())
            .child(caption("对齐"))
            .child(
                line()
                    .child(align("left", "左对齐", Left))
                    .child(align("center-x", "水平居中", CenterX))
                    .child(align("right", "右对齐", Right)),
            )
            .child(
                line()
                    .child(align("top", "顶对齐", Top))
                    .child(align("center-y", "垂直居中", CenterY))
                    .child(align("bottom", "底对齐", Bottom)),
            )
            .child(caption("等距分布"))
            .child(
                line()
                    .child(align("spread-x", "水平分布", DistributeX))
                    .child(align("spread-y", "垂直分布", DistributeY)),
            )
            .child(caption("排列"))
            .child(line().child(layout(
                "arrange-flow",
                "依照连线自动整理",
                crate::board::LayoutMode::Smart,
            )))
            .child(
                line()
                    .child(layout(
                        "arrange-x",
                        "水平排列",
                        crate::board::LayoutMode::Horizontal,
                    ))
                    .child(layout(
                        "arrange-y",
                        "垂直排列",
                        crate::board::LayoutMode::Vertical,
                    )),
            )
            .child(div().my(px(6.)).child(rule()))
            .child(
                line()
                    .child(
                        flat("copy-group", Cmd::Select(SelectCmd::Copy), cx)
                            .h(px(35.))
                            .flex_1()
                            .bg(rgb(0x222e40))
                            .child(glyph(I::Copy, 15.))
                            .child("复制"),
                    )
                    .child(
                        flat("paste-group", Cmd::Select(SelectCmd::Paste), cx)
                            .h(px(35.))
                            .flex_1()
                            .bg(rgb(0x222e40))
                            .child("粘贴"),
                    ),
            )
            .child(small("仅限当前窗口，保留选区内部连线。"))
            .child(
                flat("delete-group", Cmd::Remove, cx)
                    .h(px(35.))
                    .w_full()
                    .text_color(rgb(0xf3a59a))
                    .child(glyph(I::Trash, 15.))
                    .child("删除选中节点"),
            )
            .child(
                flat("exit-group", Cmd::Dismiss, cx)
                    .w_full()
                    .h(px(32.))
                    .child(small("结束多选  Esc")),
            )
    }
}

impl Studio {
    pub(crate) fn all_selected_locked(&self) -> bool {
        if self.multi.active() {
            self.multi.group.iter().all(|&i| self.board.nodes[i].locked)
        } else {
            self.board.current().is_some_and(|n| n.locked)
        }
    }

    pub(super) fn organize(&self, cx: &Context<Self>) -> Div {
        let Some(item) = self.board.current() else {
            return stack();
        };
        let batch = self.multi.active();
        let locked = self.all_selected_locked();
        let disabled = if batch {
            self.multi
                .group
                .iter()
                .all(|&i| self.board.nodes[i].disabled)
        } else {
            item.disabled
        };
        let header = item.group_id.is_some() && !batch;
        let has_parent = item.parent_group.is_some() && !batch;
        let inherited_lock = has_parent && !locked && self.selected_locked();
        let toggle = |id, caption: &'static str, command, on| {
            flat(id, Cmd::Select(command), cx)
                .flex_1()
                .min_w_0()
                .h(px(33.))
                .text_size(px(12.5))
                .bg(rgb(if on { ACTIVE } else { CARD }))
                .text_color(rgb(if on { GOLD } else { TEXT }))
                .child(caption)
        };
        let buttons = || row().w_full().gap(px(6.)).flex_shrink_0();
        stack()
            .gap(px(8.))
            .flex_shrink_0()
            .when(header, |d| {
                let count = self
                    .board
                    .group_members(self.board.selection.unwrap_or_default())
                    .len()
                    .saturating_sub(1);
                d.child(small(format!("分组内有 {count} 项，拖动标题一起移动。")))
            })
            .when(header || has_parent || batch, |d| {
                d.child(
                    buttons()
                        .when(batch, |d| {
                            d.child(toggle("make-group", "选区成组", SelectCmd::MakeGroup, true))
                        })
                        .when(header && !self.selected_locked(), |d| {
                            d.child(toggle("ungroup", "解组", SelectCmd::Ungroup, false))
                        })
                        .when(has_parent, |d| {
                            d.child(toggle(
                                "parent",
                                "选中父组",
                                SelectCmd::Parent,
                                inherited_lock,
                            ))
                        }),
                )
            })
            .when(inherited_lock, |d| {
                d.child(small("上层分组已锁定，请先选中父组解锁。"))
            })
            .when(!inherited_lock, |d| {
                d.child(
                    buttons()
                        .child(toggle(
                            "lock",
                            if locked { "解锁" } else { "锁定" },
                            SelectCmd::Lock(!locked),
                            locked,
                        ))
                        .when(batch || !locked, |d| {
                            d.child(toggle(
                                "disable",
                                if disabled { "启用" } else { "禁用" },
                                SelectCmd::Disable(!disabled),
                                disabled,
                            ))
                        }),
                )
            })
            .when(
                !batch
                    && self
                        .board
                        .selection
                        .is_some_and(|i| self.board.is_disabled(i)),
                |d| {
                    d.child(
                        small(if disabled {
                            "已禁用，检查时跳过，连线保留。"
                        } else {
                            "上层分组已禁用，将跳过此项。"
                        })
                        .text_color(rgb(GOLD)),
                    )
                },
            )
    }

    pub(super) fn readonly_node(
        &self,
        item: &crate::board::Node,
        pad: f32,
        width: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let photo = item
            .media_id
            .as_deref()
            .and_then(|id| self.board.picture(id));
        stack()
            .id("locked-props")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(pad))
            .gap(px(14.))
            .child(
                row()
                    .gap(px(7.))
                    .text_color(rgb(GOLD))
                    .child(glyph(I::Lock, 15.))
                    .child("已锁定"),
            )
            .child(
                div()
                    .w_full()
                    .text_ellipsis()
                    .overflow_hidden()
                    .child(item.name.clone()),
            )
            .child(self.organize(cx))
            .when(!item.text.is_empty(), |d| {
                d.child(small("正文  ·  只读")).child(
                    Styled::h(
                        Textarea::new(&self.body)
                            .aria_label("只读正文")
                            .disabled(true),
                        px(152.),
                    )
                    .w_full()
                    .font_family(FONT)
                    .bg(rgb(NIGHT))
                    .rounded(px(6.)),
                )
            })
            .when_some(photo, |d, _| {
                d.when_some(self.brush.preview(item), |d, img_data| {
                    d.child(
                        img(img_data)
                            .w(px(width))
                            .h(px(width * 0.64))
                            .object_fit(ObjectFit::Contain),
                    )
                })
                .child(
                    flat("export-locked", Cmd::File(FileCmd::ExportPhoto), cx)
                        .h(px(32.))
                        .bg(rgb(CARD))
                        .child("另存图片"),
                )
            })
            .child(
                flat("copy-locked", Cmd::Select(SelectCmd::Copy), cx)
                    .h(px(32.))
                    .bg(rgb(CARD))
                    .child("复制到画布剪贴板"),
            )
    }
}
