//! This list never discovers CLI folders. Bytes come from explicit multi-select
//! or from the bundled demo. Switching sets only happens after a successful read.
use super::*;
mod export;
type Sources = std::collections::BTreeMap<[u8; 32], PathBuf>;

#[derive(Default)]
pub(super) struct Visible {
    positions: Vec<usize>,
    pub(super) total: usize,
    index: usize,
    pages: usize,
}
use std::path::PathBuf;
use xingmang_records::{self as records, Record, Role, Tool as Source};

const MAX_FILES: usize = 128;
const MAX_BATCH: usize = 64 * 1024 * 1024;

pub(super) struct History {
    pub input: Entity<InputState>,
    _changed: Subscription,
    items: Vec<Record>,
    example: bool,
    busy: bool,
    filter: Option<Source>,
    pub(super) body: bool,
    pub(super) visible: Visible,
    sources: Sources,
    pub(super) writing: bool,
    receipt: Option<([u8; 32], String)>,
    pub open: Option<usize>,
    expanded: bool,
    warning: Option<String>,
    generation: u64,
}
struct Batch {
    sources: Sources,
    items: Vec<Record>,
    skipped: usize,
    first_issue: Option<String>,
}
fn read_files(paths: Vec<PathBuf>) -> Batch {
    let mut out = Batch {
        sources: Sources::new(),
        items: Vec::new(),
        skipped: 0,
        first_issue: None,
    };
    let mut left = MAX_BATCH;
    if paths.len() > MAX_FILES {
        out.skipped = paths.len();
        out.first_issue = Some("每次最多选择 128 份备份，请分批打开。".into());
        return out;
    }
    for path in paths {
        let result = (|| {
            if !path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("jsonl") || ext.eq_ignore_ascii_case("json")
                })
            {
                return Err("请选择 JSON 或 JSONL 对话备份。".to_owned());
            }
            let bytes = xingmang_storage::read_limited(&path, left.min(records::MAX_INPUT_BYTES))
                .map_err(|_| "有文件无法读取或超过容量限制。".to_string())?;
            left = left.saturating_sub(bytes.len());
            records::parse(&bytes).map_err(|e| e.to_string())
        })();
        match result {
            Ok(r) => {
                out.sources.entry(r.source_id()).or_insert(path);
                out.items.push(r)
            }
            Err(msg) => {
                out.skipped += 1;
                out.first_issue.get_or_insert(msg);
            }
        }
    }
    records::dedup_sort(&mut out.items);
    out.sources
        .retain(|id, _| out.items.iter().any(|r| r.source_id() == *id));
    out
}

impl History {
    pub fn new(w: &mut Window, cx: &mut Context<Desk>) -> Self {
        let input = cx.new(|c| {
            InputState::new(w, c)
                .placeholder("标题、项目或模型")
                .validate(|v, _| v.chars().count() <= 100)
        });
        let changed = cx.subscribe_in(&input, w, |s, _, ev, _, c| {
            if matches!(ev, InputEvent::Change) {
                s.filter_changed(c)
            }
        });
        Self {
            input,
            _changed: changed,
            items: Vec::new(),
            example: false,
            busy: false,
            filter: None,
            body: false,
            visible: Visible::default(),
            sources: Sources::new(),
            writing: false,
            receipt: None,
            open: None,
            expanded: false,
            warning: None,
            generation: 0,
        }
    }
    pub fn searchable(&self) -> bool {
        !self.items.is_empty() && self.open.is_none()
    }
    // Search only on committed changes. Moving the pointer must not scan
    // up to a hundred conversations on every repaint.
    fn refresh(&mut self, index: usize, cx: &App) {
        let page = records::page(
            &self.items,
            self.filter,
            self.input.read(cx).value().as_ref(),
            self.body,
            index,
        );
        let positions = page
            .items
            .into_iter()
            .filter_map(|r| self.items.iter().position(|entry| std::ptr::eq(r, entry)))
            .collect();
        self.visible = Visible {
            positions,
            total: page.total,
            index: page.index,
            pages: page.pages,
        };
        self.generation = self.generation.wrapping_add(1);
    }
}

impl Desk {
    fn history_top(&self) {
        self.scrolls[Page::History as usize].scroll_to_item(0)
    }
    pub(super) fn filter_changed(&mut self, cx: &mut Context<Self>) {
        self.history.open = None;
        self.history.refresh(0, cx);
        self.history_top();
        cx.notify()
    }
    fn replace_records(
        &mut self,
        items: Vec<Record>,
        example: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = &mut self.history;
        h.input.update(cx, |f, c| f.set_value("", w, c));
        h.items = items;
        h.sources.clear();
        h.receipt = None;
        h.example = example;
        h.warning = None;
        h.filter = None;
        h.body = false;
        h.expanded = false;
        self.filter_changed(cx);
        if self.nav.page() == Page::History && self.command.active.is_none() {
            w.focus(&self.focus, cx)
        }
    }
    pub(super) fn load_examples(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.history.busy || !self.history.items.is_empty() {
            return;
        }
        self.replace_records(records::demo(), true, w, cx)
    }
    pub(super) fn clear_records(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.history.busy {
            self.replace_records(Vec::new(), false, w, cx)
        }
    }
    #[cfg(feature = "ui-tests")]
    pub(super) fn check_failed_read(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.finish_batch(
            Batch {
                sources: Sources::new(),
                items: vec![],
                skipped: 1,
                first_issue: Some("读取失败".into()),
            },
            w,
            cx,
        );
    }
    fn finish_batch(&mut self, batch: Batch, w: &mut Window, cx: &mut Context<Self>) {
        self.history.busy = false;
        let replaced = !batch.items.is_empty();
        if replaced {
            self.replace_records(batch.items, false, w, cx);
            self.history.sources = batch.sources;
        }
        if let Some(why) = batch.first_issue {
            let suffix = if !replaced && !self.history.items.is_empty() {
                " 当前列表已保留。"
            } else {
                ""
            };
            self.history.warning = Some(format!("有 {} 份未读入。{why}{suffix}", batch.skipped));
        }
        cx.notify();
    }
    fn pick_records(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.history.busy || self.composing(cx) {
            return;
        }
        self.history.busy = true;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("查看对话备份".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let paths = match picker.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) => Vec::new(),
                _ => {
                    let _ = this.update_in(cx, |s, _, c| {
                        s.history.busy = false;
                        s.history.warning = Some("未能打开文件选择器，请稍后重试。".into());
                        c.notify()
                    });
                    return;
                }
            };
            if paths.is_empty() {
                let _ = this.update_in(cx, |s, _, c| {
                    s.history.busy = false;
                    c.notify()
                });
                return;
            }
            if this.upgrade().is_none() {
                return;
            }
            let batch = cx
                .background_executor()
                .spawn(async move { read_files(paths) })
                .await;
            let _ = this.update_in(cx, |s, w, c| s.finish_batch(batch, w, c));
        })
        .detach();
        cx.notify()
    }
    pub(super) fn show_record(&mut self, n: usize, w: &mut Window, cx: &mut Context<Self>) {
        if n >= self.history.items.len() || self.composing(cx) {
            return;
        }
        self.history.open = Some(n);
        self.history.expanded = false;
        self.history_top();
        w.focus(&self.focus, cx);
        cx.notify()
    }
    fn record_view(&self, r: &Record, cx: &Context<Self>) -> Div {
        let mut info = header(r);
        if let Some(when) = &r.started_at {
            info = info.child(small(format!("开始于 {when}")))
        }
        let n = r.messages.len();
        let take = if self.history.expanded { n } else { n.min(2) };
        stack()
            .gap(px(16.))
            .child(
                row()
                    .child(control(
                        interactive(
                            "to-records",
                            |s, _, c| {
                                s.history.open = None;
                                s.history_top();
                                c.notify()
                            },
                            cx,
                        ),
                        I::ArrowLeft,
                        "返回列表",
                        false,
                    ))
                    .gap(px(10.))
                    .child(gap())
                    .child(badge(r.tool.label(), BLUE))
                    .when(self.history.example, |d| d.child(badge("内置示例", GOLD)))
                    .child(control(
                        interactive("record-export", Self::export_record, cx),
                        I::ArrowDownToLine,
                        if self.history.writing {
                            "正在导出…"
                        } else {
                            "导出 Markdown"
                        },
                        false,
                    )),
            )
            .when_some(
                self.history
                    .receipt
                    .as_ref()
                    .filter(|(id, _)| *id == r.source_id()),
                |d, (_, message)| d.child(small(message.clone()).text_color(rgb(GOLD))),
            )
            .child(heading(r.title.clone()))
            .child(info)
            .when(r.truncated, |d| {
                d.child(small("内容较长，以下只显示部分消息或片段。").text_color(rgb(GOLD)))
            })
            .children(r.messages.iter().take(take).map(|message| {
                let user = matches!(message.role, Role::User);
                stack()
                    .gap(px(10.))
                    .rounded(px(12.))
                    .p(px(18.))
                    .bg(rgb(if user { 0x1b2a40 } else { RAIL }))
                    .child(
                        row()
                            .gap(px(9.))
                            .child(dot(if user { BLUE } else { MINT }, 6.))
                            .child(small(message.role.label()).text_color(rgb(if user {
                                BLUE
                            } else {
                                MINT
                            }))),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(14.))
                            .line_height(px(23.))
                            .overflow_hidden()
                            .child(message.text.clone()),
                    )
            }))
            .when(n > take, |d| {
                d.child(
                    interactive(
                        "more-record",
                        |s, _, c| {
                            s.history.expanded = true;
                            c.notify()
                        },
                        cx,
                    )
                    .h(px(38.))
                    .px(px(16.))
                    .justify_center()
                    .bg(rgb(CARD))
                    .child(format!("查看其余 {} 条消息", n - take)),
                )
            })
    }

    pub(super) fn records(&self, width: f32, cx: &Context<Self>) -> Div {
        let h = &self.history;
        if let Some(r) = h.open.and_then(|i| h.items.get(i)) {
            return self.record_view(r, cx);
        }
        let mut root = stack()
            .gap(px(16.))
            .child(
                row()
                    .gap(px(14.))
                    .child(heading("工具对话记录"))
                    .when(h.example, |d| d.child(badge("内置示例", GOLD)))
                    .child(gap())
                    .when(!h.items.is_empty(), |d| {
                        d.child(control(
                            interactive("clear-records", Self::clear_records, cx),
                            I::Close,
                            "清空预览",
                            false,
                        ))
                    })
                    .child(control(
                        interactive("pick-records", Self::pick_records, cx),
                        I::FolderOpen,
                        if h.busy {
                            "读取中…"
                        } else if h.items.is_empty() {
                            "选择备份"
                        } else {
                            "换一批备份"
                        },
                        true,
                    )),
            )
            .child(small(records::PRIVACY_NOTICE))
            .when_some(h.warning.clone(), |d, message| {
                d.child(small(message).text_color(rgb(GOLD)))
            });
        if h.items.is_empty() {
            return root.child(
                stack()
                    .mt(px(10.))
                    .p(px(32.))
                    .rounded(px(15.))
                    .bg(rgb(RAIL))
                    .gap(px(14.))
                    .items_center()
                    .child(glyph(I::MessagesSquare, 36.).text_color(rgb(BLUE)))
                    .child(heading("从备份中查找对话"))
                    .child(small(
                        "选择 Codex、Claude Code 或 Grok CLI 的 JSONL 或 JSON 文件。",
                    ))
                    .child(small(
                        "每次最多 128 份，单份不超过 8 MiB，总计不超过 64 MiB。",
                    ))
                    .child(control(
                        interactive("sample-records", Self::load_examples, cx),
                        I::BookOpen,
                        "先看三份示例",
                        false,
                    )),
            );
        }
        let items = &h.visible;
        let input = Styled::h(
            Input::new(&h.input)
                .aria_label("搜索记录")
                .cleanable(true)
                .prefix(glyph(I::Search, 16.)),
            px(37.),
        )
        .w_full()
        .rounded(px(8.))
        .font_family(FONT)
        .text_size(px(14.));
        root = root
            .child(
                row()
                    .gap(px(18.))
                    .child(div().min_w_0().flex_1().child(input))
                    .child(
                        interactive(
                            "record-body",
                            |s, _, c| {
                                s.history.body = !s.history.body;
                                s.filter_changed(c)
                            },
                            cx,
                        )
                        .px(px(7.))
                        .h(px(33.))
                        .child(
                            glyph(if h.body { I::CircleCheck } else { I::Circle }, 16.)
                                .text_color(rgb(if h.body { GOLD } else { GREY })),
                        )
                        .child("同时搜索正文"),
                    ),
            )
            .child(
                row().gap(px(7.)).children(
                    std::iter::once(None)
                        .chain(Source::ALL.map(Some))
                        .enumerate()
                        .map(|(i, tool)| {
                            let n = h
                                .items
                                .iter()
                                .filter(|r| tool.is_none_or(|t| r.tool == t))
                                .count();
                            let name = tool.map_or("全部", |v| v.label());
                            interactive(
                                ("source", i),
                                move |s, _, c| {
                                    s.history.filter = tool;
                                    s.filter_changed(c)
                                },
                                cx,
                            )
                            .h(px(31.))
                            .px(px(if width < 740. { 8. } else { 12. }))
                            .text_size(px(13.))
                            .when(h.filter == tool, |d| {
                                d.bg(rgb(ACTIVE)).text_color(rgb(GOLD))
                            })
                            .child(format!("{name}  {n}"))
                        }),
                ),
            )
            .when(h.body, |d| {
                d.child(small("正文只搜索当前筛选下最近 100 份可见预览。"))
            })
            .when(h.example, |d| {
                d.child(small("可以搜索「灯塔」，再比较勾选正文搜索前后的结果。"))
            })
            .when(items.total == 0, |d| {
                d.child(small("没有匹配的记录，试试更换工具或清空搜索。"))
            });
        let epoch = h.generation;
        let rows = items.positions.iter().filter_map(|&n| {
            let r = h.items.get(n)?;
            Some(
                interactive(
                    ("record", n),
                    move |s, w, c| {
                        if s.history.generation == epoch {
                            s.show_record(n, w, c)
                        }
                    },
                    cx,
                )
                .px(px(16.))
                .py(px(13.))
                .bg(rgb(RAIL))
                .gap(px(12.))
                .child(
                    stack()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.))
                        .child(
                            row().gap(px(11.)).child(badge(r.tool.label(), BLUE)).child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(r.title.clone()),
                            ),
                        )
                        .child(header(r)),
                )
                .child(glyph(I::ChevronRight, 16.).text_color(rgb(GREY))),
            )
        });
        root.child(stack().gap(px(9.)).children(rows))
            .when(items.pages > 1, |d| {
                let mut actions = row().gap(px(10.)).justify_center();
                for (id, i, title, icon) in [
                    (
                        "earlier",
                        items.index.checked_sub(1),
                        "上一页",
                        I::ChevronLeft,
                    ),
                    ("later", Some(items.index + 1), "下一页", I::ChevronRight),
                ] {
                    if let Some(i) = i.filter(|i| *i < items.pages) {
                        actions = actions.child(control(
                            interactive(
                                id,
                                move |s, _, c| {
                                    s.history.refresh(i, c);
                                    s.history_top();
                                    c.notify()
                                },
                                cx,
                            ),
                            icon,
                            title,
                            false,
                        ));
                    }
                }
                d.child(actions.child(small(format!("{} / {}", items.index + 1, items.pages))))
            })
    }
}

fn header(r: &Record) -> Div {
    let dir = r.project.as_deref().unwrap_or("项目未知");
    let model = r.model.as_deref().unwrap_or("模型未知");
    let stamp = r.updated_at.as_deref().unwrap_or("时间未知");
    row()
        .gap(px(10.))
        .overflow_hidden()
        .child(small(format!("{dir}   ·   {model}")).min_w_0().truncate())
        .child(gap())
        .child(small(stamp.to_owned()).flex_shrink_0())
}
