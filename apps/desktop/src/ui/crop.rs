//! Modal local photo editor. Source pixels, thumbnail coordinates and the
//! numeric output size are kept separate. Only Apply can replace a picture.
use super::*;
use crate::studio::crop::{Aspect, Edit, Frame, Size, target};
use gpui_component::input::{InputEvent, InputState};
use gpui_kit::base::FocusTrapElement;
use xingmang_media::{CropRect, MAX_EDIT_EDGE, Picture};

mod drawing;
use drawing::Surface;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Adjust {
    Ratio(Aspect),
    FromCrop,
    ToCrop,
    Reset,
    Crop,
    Grid,
    Rows(i32),
    Columns(i32),
    Lock,
}

pub(crate) struct PhotoEditor {
    pub frame: Frame,
    id: String,
    surface: Option<Surface>,
    fields: [Entity<InputState>; 4],
    _events: Vec<Subscription>,
    lock: Option<Size>,
    trap: FocusHandle,
}
impl PhotoEditor {
    pub fn new(pic: &Picture, w: &mut Window, cx: &mut Context<Studio>) -> Self {
        let frame = Frame::new(pic.size());
        let (width, height) = frame.output();
        let fields = [width, height, 0, 0].map(|n| {
            cx.new(|c| {
                InputState::new(w, c)
                    .default_value(n.to_string())
                    .validate(|s, _| s.len() <= 4 && s.bytes().all(|v| v.is_ascii_digit()))
            })
        });
        let events = fields
            .iter()
            .enumerate()
            .map(|(i, f)| {
                cx.subscribe_in(f, w, move |s, _, ev, w, c| {
                    if let Dialog::Photo(editor) = &mut s.files.dialog
                        && matches!(ev, InputEvent::Change)
                    {
                        editor.changed(i, w, c);
                        c.notify()
                    }
                })
            })
            .collect();
        Self {
            frame,
            id: pic.id().to_string(),
            fields,
            _events: events,
            lock: Some(pic.size()),
            trap: cx.focus_handle().tab_stop(false),
            surface: None,
        }
    }
    pub fn composing(&self, cx: &App) -> bool {
        self.fields
            .iter()
            .any(|field| field.read(cx).is_composing())
    }
    fn read(&self, field: usize, cx: &App) -> Option<u32> {
        self.fields[field].read(cx).value().parse().ok()
    }
    fn write(&self, field: usize, value: Option<u32>, w: &mut Window, cx: &mut Context<Studio>) {
        let text = value.map(|n| n.to_string()).unwrap_or_default();
        if self.fields[field].read(cx).value().as_ref() != text {
            self.fields[field].update(cx, |f, c| f.set_value(text, w, c));
        }
    }
    fn changed(&mut self, field: usize, w: &mut Window, cx: &mut Context<Studio>) {
        let n = self.read(field, cx);
        match field {
            2 => self.frame.grid.gap = n.unwrap_or(513),
            3 => self.frame.grid.padding = n.unwrap_or(513),
            axis => {
                if let Some(ratio) = self.lock {
                    let other = n
                        .filter(|&i| (1..=MAX_EDIT_EDGE).contains(&i))
                        .map(|i| {
                            let (width, height) = target(axis, i, ratio);
                            if axis == 0 { height } else { width }
                        })
                        .filter(|&i| i <= MAX_EDIT_EDGE);
                    self.write(1 - axis, other, w, cx);
                }
            }
        }
    }
    pub fn output(&self, cx: &App) -> Option<Size> {
        let (x, y) = (self.read(0, cx)?, self.read(1, cx)?);
        if (1..=MAX_EDIT_EDGE).contains(&x) && (1..=MAX_EDIT_EDGE).contains(&y) {
            Some((x, y))
        } else {
            None
        }
    }
    pub fn operation(&self, cx: &App) -> Result<Edit, String> {
        if let Some(i) = self.frame.tile {
            self.frame.current_tile().map_err(|e| e.to_string())?;
            Ok(Edit::Cell(self.frame.grid, i))
        } else {
            self.output(cx)
                .map(|size| Edit::Crop(self.frame.rect, size))
                .ok_or_else(|| format!("输出宽高须为 1 至 {MAX_EDIT_EDGE} 像素"))
        }
    }
    fn sync(&mut self, w: &mut Window, cx: &mut Context<Studio>) {
        let (x, y) = self.frame.output();
        self.write(0, Some(x), w, cx);
        self.write(1, Some(y), w, cx);
        self.lock = Some((self.frame.rect.width, self.frame.rect.height));
    }
    fn action(&mut self, action: Adjust, w: &mut Window, cx: &mut Context<Studio>) {
        use Adjust::*;
        self.frame.stop();
        match action {
            Reset => {
                self.frame = Frame::new(self.frame.source);
                self.write(2, Some(0), w, cx);
                self.write(3, Some(0), w, cx);
                self.sync(w, cx)
            }
            Ratio(mode) => {
                if self.frame.set_aspect(mode) {
                    self.sync(w, cx)
                }
            }
            ToCrop => {
                if let Some(ratio) = self.output(cx)
                    && self.frame.set_aspect(Aspect::Custom(ratio))
                {
                    self.lock = Some(ratio)
                }
            }
            FromCrop => self.sync(w, cx),
            Lock => {
                self.lock = if self.lock.is_some() {
                    None
                } else {
                    self.output(cx)
                }
            }
            Grid => self.frame.tile = Some(0),
            Crop => self.frame.tile = None,
            Rows(delta) | Columns(delta) => {
                let grid = &mut self.frame.grid;
                let slot = if matches!(action, Rows(_)) {
                    &mut grid.rows
                } else {
                    &mut grid.columns
                };
                *slot = slot.saturating_add_signed(delta).clamp(1, 4);
                self.frame.tile = Some(
                    self.frame
                        .tile
                        .unwrap_or(0)
                        .min((grid.rows * grid.columns - 1) as usize),
                );
            }
        }
    }
}

impl Studio {
    pub(crate) fn photo_action(&mut self, change: Adjust, w: &mut Window, cx: &mut Context<Self>) {
        if let Dialog::Photo(editor) = &mut self.files.dialog
            && !editor.composing(cx)
        {
            editor.action(change, w, cx);
            w.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(crate) fn apply_photo(
        &mut self,
        editor: Box<PhotoEditor>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(operation) = editor.operation(cx) else {
            self.files.dialog = Dialog::Photo(editor);
            return;
        };
        let Some(src) = self
            .selected_picture()
            .filter(|p| p.id() == editor.id)
            .cloned()
        else {
            self.status = "选中的图片已变化，请重新打开".into();
            return;
        };
        self.files.dialog = Dialog::Busy("正在生成全尺寸 PNG 图片…");
        let identity = editor.id;
        cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { operation.apply(&src).map_err(|e| e.to_string()) })
                .await;
            let _ = this.update_in(cx, |s, w, c| s.accept_transform(&identity, result, w, c));
        })
        .detach()
    }
}

impl Studio {
    pub(super) fn photo_dialog(
        &self,
        editor: &PhotoEditor,
        width: f32,
        height: f32,
        cx: &Context<Self>,
    ) -> Div {
        use Adjust::*;
        use Aspect::*;
        let cw = (width - 44.).min(980.);
        let frame = &editor.frame;
        let crop = frame.tile.is_none();
        let body_h = (height - 223.).clamp(214., 500.);
        let group = || row().gap(px(6.)).flex_shrink_0().w_full();
        let button = |id: &'static str, label: &'static str, cmd: Adjust, on: bool| {
            row()
                .id(id)
                .justify_center()
                .flex_1()
                .min_w_0()
                .text_size(px(12.))
                .rounded(px(6.))
                .h(px(32.))
                .cursor_pointer()
                .text_color(rgb(0xbccadc))
                .bg(rgb(0x243043))
                .hover(|d| d.bg(rgb(ROLL)).text_color(rgb(TEXT)))
                .when(on, |d| d.bg(rgb(ACTIVE)).text_color(rgb(GOLD)))
                .on_click(cx.listener(move |s, _, w, c| s.photo_action(cmd, w, c)))
                .child(label)
        };
        let value = |i: usize, caption: &'static str| {
            stack()
                .gap(px(4.))
                .flex_1()
                .min_w_0()
                .child(small(caption))
                .child(
                    Styled::h(Input::new(&editor.fields[i]).aria_label(caption), px(33.))
                        .font_family(FONT)
                        .text_size(px(13.))
                        .w_full()
                        .rounded(px(6.))
                        .bg(rgb(NIGHT)),
                )
        };
        let mut settings = stack().gap(px(10.)).w_full().child(
            group()
                .child(button("photo-crop", "裁剪", Crop, crop))
                .child(button("photo-grid", "宫格切片", Grid, !crop)),
        );
        let note;
        if crop {
            let rect = frame.rect;
            let aspect = frame.aspect;
            settings = settings
                .child(
                    small(format!(
                        "选区   {} × {}  ·  起点  {}, {}",
                        rect.width, rect.height, rect.x, rect.y
                    ))
                    .text_color(rgb(GOLD)),
                )
                .child(
                    group()
                        .child(button("photo-free", "自由", Ratio(Free), aspect == Free))
                        .child(button(
                            "photo-original",
                            "原图比例",
                            Ratio(Original),
                            aspect == Original,
                        )),
                )
                .child(
                    group()
                        .child(button(
                            "photo-square",
                            "1 ∶ 1",
                            Ratio(Square),
                            aspect == Square,
                        ))
                        .child(button("photo-wide", "16 ∶ 9", Ratio(Wide), aspect == Wide))
                        .child(button("photo-tall", "9 ∶ 16", Ratio(Tall), aspect == Tall)),
                )
                .child(rule())
                .child(
                    group()
                        .child(value(0, "输出宽度"))
                        .child(value(1, "输出高度")),
                )
                .child(
                    group()
                        .child(button(
                            "link-shape",
                            if editor.lock.is_some() {
                                "已锁定比例"
                            } else {
                                "锁定比例"
                            },
                            Lock,
                            editor.lock.is_some(),
                        ))
                        .child(button("photo-source-size", "同步选区尺寸", FromCrop, false)),
                )
                .child(group().child(button(
                    "photo-custom",
                    "按输出比例重设选区",
                    ToCrop,
                    matches!(aspect, Custom(_)),
                )))
                .child(small(
                    "拖动选区会同步输出尺寸。解锁比例后可编辑宽高，再用输出比例重设选区。",
                ));
            note = "拖动金色角点缩放，拖动框内移动。";
        } else {
            let grid = frame.grid;
            let step = |name: &'static str, n: u32, minus, plus, down, up| {
                group()
                    .child(div().w(px(82.)).child(small(format!("{name}   {n}"))))
                    .child(button(minus, "−", down, false))
                    .child(button(plus, "＋", up, false))
            };
            settings = settings
                .child(step(
                    "行数",
                    grid.rows,
                    "row-sub",
                    "row-add",
                    Rows(-1),
                    Rows(1),
                ))
                .child(step(
                    "列数",
                    grid.columns,
                    "col-sub",
                    "col-add",
                    Columns(-1),
                    Columns(1),
                ))
                .child(
                    group()
                        .child(value(2, "间距 · 像素"))
                        .child(value(3, "外边距 · 像素")),
                )
                .child(rule())
                .when_some(frame.current_tile().ok(), |d, v| {
                    d.child(
                        small(format!(
                            "第 {} 格   ·   {} × {}",
                            frame.tile.unwrap_or(0) + 1,
                            v.width,
                            v.height
                        ))
                        .text_color(rgb(GOLD)),
                    )
                })
                .child(small(
                    "每行和每列最多 4 格。选中格会替换当前节点的图片，其他节点不受影响。",
                ));
            note = "点击图中任意一格，只输出选中格。";
        }
        let result = editor.operation(cx);
        let reason = match result {
            Err(e) => Some(e),
            Ok(Edit::Crop(r, (x, y)))
                if u64::from(x) * u64::from(r.height) != u64::from(y) * u64::from(r.width)
                    && editor.lock.is_none() =>
            {
                Some("输出比例与选区不同，成图会拉伸。".to_owned())
            }
            _ => None,
        };
        let apply = action(
            "commit-photo",
            Cmd::File(FileCmd::ApplyPhoto),
            if crop {
                "应用裁剪"
            } else {
                "提取选中格"
            },
            I::Check,
            cx,
        )
        .when(editor.operation(cx).is_err(), |d| d.opacity(0.4));
        let modal = dialogs::frame(I::Scan, "裁剪与宫格切片", cw, cx)
            .child(
                row()
                    .w_full()
                    .h(px(body_h))
                    .gap(px(18.))
                    .items_start()
                    .child(self.photo_stage(cx))
                    .child(
                        div()
                            .id("photo-options")
                            .w(px(248.))
                            .h_full()
                            .overflow_y_scroll()
                            .pr(px(4.))
                            .child(settings),
                    ),
            )
            .child(rule())
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        stack()
                            .flex_1()
                            .gap(px(3.))
                            .min_w_0()
                            .child(small(format!(
                                "原图  {} × {}   ·   输出 PNG   ·   可撤销",
                                frame.source.0, frame.source.1
                            )))
                            .child(
                                small(reason.clone().unwrap_or_else(|| note.to_owned()))
                                    .when(reason.is_some(), |d| d.text_color(rgb(GOLD))),
                            ),
                    )
                    .child(
                        div()
                            .w(px(68.))
                            .child(button("photo-reset", "重置", Reset, false)),
                    )
                    .child(
                        flat("cancel-photo", Cmd::File(FileCmd::Back), cx)
                            .h(px(34.))
                            .px(px(12.))
                            .child("取消"),
                    )
                    .child(apply),
            );
        div().child(modal.focus_trap("photo-modal", &editor.trap))
    }
}
