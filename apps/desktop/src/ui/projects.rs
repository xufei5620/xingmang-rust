use super::*;
use std::time::SystemTime;
use xingmang_storage::{MAX_DIRECTORY_ENTRIES, ProjectKind};
const PAGE_LEN: usize = 32;

fn age(modified: Option<SystemTime>) -> String {
    let Some(secs) = modified.and_then(|t| t.elapsed().ok()).map(|d| d.as_secs()) else {
        return "时间未知".into();
    };
    match secs {
        0..60 => "刚刚".into(),
        60..3600 => format!("{} 分钟前", secs / 60),
        3600..86400 => format!("{} 小时前", secs / 3600),
        _ => format!("{} 天前", secs / 86400),
    }
}
impl Studio {
    pub(super) fn projects_dialog(&self, page: usize, height: f32, cx: &Context<Self>) -> Div {
        use FileCmd::*;
        let shell = dialogs::frame(I::FolderOpen, "本地项目", 655., cx);
        let Some((path, list)) = &self.files.folder else {
            return shell;
        };
        let current = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "所选目录".into());
        let n = list.entries.len();
        let count = n.div_ceil(PAGE_LEN).max(1);
        let page = page.min(count - 1);
        let label = |id, text: &'static str, cmd| {
            flat(id, Cmd::File(cmd), cx)
                .text_size(px(13.))
                .px(px(9.))
                .h(px(33.))
                .child(text)
        };
        let items = list
            .entries
            .iter()
            .enumerate()
            .skip(page * PAGE_LEN)
            .take(PAGE_LEN)
            .map(|(i, item)| {
                let (kind, color) = match item.kind {
                    ProjectKind::Canvas => ("画布", 0x6aceae),
                    ProjectKind::Backup => ("备份", GOLD),
                    ProjectKind::Legacy => ("旧版", 0xada4ff),
                };
                let name = item
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let size = if item.bytes < 1024 * 1024 {
                    format!("{:.1} KiB", item.bytes as f64 / 1024.)
                } else {
                    format!("{:.1} MiB", item.bytes as f64 / 1048576.)
                };
                row()
                    .id(("file", i))
                    .gap(px(13.))
                    .h(px(43.))
                    .px(px(12.))
                    .rounded(px(8.))
                    .bg(rgb(NIGHT))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ROLL)))
                    .child(small(kind).text_color(rgb(color)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .child(name),
                    )
                    .child(small(size))
                    .child(small(age(item.modified)).w(px(84.)))
                    .child(
                        small(if item.kind == ProjectKind::Canvas {
                            "打开"
                        } else {
                            "预览"
                        })
                        .text_color(rgb(GOLD)),
                    )
                    .on_click(cx.listener(move |s, _, w, c| {
                        s.exec(Cmd::File(Replace(Intent::Project(i))), w, c)
                    }))
            });
        shell
            .child(
                row()
                    .gap(px(7.))
                    .child(
                        div()
                            .truncate()
                            .min_w_0()
                            .flex_1()
                            .text_color(rgb(GOLD))
                            .child(current),
                    )
                    .child(small(format!("{n} 个文件，最近修改在前")))
                    .child(label("refresh-list", "刷新", RefreshFolder))
                    .child(label("choose-folder", "换文件夹", ChooseFolder)),
            )
            .child(small(if list.truncated {
                format!("目录较大，只检查了前 {MAX_DIRECTORY_ENTRIES} 项。也可直接打开单个文件。")
            } else {
                "仅列出本层画布和备份。旧工程与备份会打开为独立副本。".into()
            }))
            .when(n == 0, |d| {
                d.child(
                    small("当前文件夹没有可以列出的画布。可直接打开工作流 JSON。")
                        .text_color(rgb(GOLD)),
                )
            })
            .child(
                div()
                    .id(("folder-page", page))
                    .max_h(px((height - 265.).min(416.)))
                    .overflow_y_scroll()
                    .child(stack().gap(px(5.)).children(items)),
            )
            .child(rule())
            .child(
                row()
                    .gap(px(8.))
                    .child(label("return-board", "返回画布", Back))
                    .child(gap())
                    .when(count > 1, |d| {
                        d.when(page > 0, |d| {
                            d.child(label(
                                "file-prev",
                                "上一页",
                                ShowPage(page.saturating_sub(1)),
                            ))
                        })
                        .child(small(format!("{} / {count}", page + 1)))
                        .when(page + 1 < count, |d| {
                            d.child(label("file-next", "下一页", ShowPage(page + 1)))
                        })
                    })
                    .child(action(
                        "open-file",
                        Cmd::File(Replace(Intent::Open)),
                        "打开单个文件",
                        I::FolderOpen,
                        cx,
                    )),
            )
    }
}
