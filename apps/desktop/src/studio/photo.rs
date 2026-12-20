//! Local transformations work on immutable originals. The document changes
//! only when the completed picture fits, so history keeps the prior pixels.
use super::{Dialog, Studio};
use gpui::{Context, Window};
use std::path::PathBuf;
use xingmang_media::{Picture, Transform};

pub(crate) fn export_to(mut path: PathBuf, picture: &Picture) -> Result<PathBuf, String> {
    let ext = picture.extension();
    if !path.is_absolute() || path.file_name().is_none() {
        return Err("请选择本地图片文件名。".into());
    }
    if path.extension().is_none() {
        path.as_mut_os_string().push(format!(".{ext}"));
    }
    // Save the exact bytes, not the 448 px thumbnail. This path never overwrites.
    xingmang_storage::create_picture(&path, picture).map_err(|e| match e {
        xingmang_storage::StorageError::ImageExtension => {
            format!("请使用 .{ext} 扩展名，或只填写文件名。")
        }
        _ => e.to_string(),
    })?;
    Ok(path)
}

impl Studio {
    pub(super) fn render_example(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.board.current().filter(|n| {
            matches!(
                n.kind,
                crate::board::Kind::Image | crate::board::Kind::Preview
            ) && n.media_id.is_none()
                && !n.missing_media
        }) else {
            return;
        };
        let art = n.art;
        self.files.dialog = Dialog::Busy("正在绘制示例原图…");
        cx.spawn_in(w, async move |this, cx| {
            let pic = cx
                .background_executor()
                .spawn(async move {
                    crate::paint::example_png(art)
                        .map_err(|_| "无法生成示例原图".to_string())
                        .and_then(|bytes| Picture::decode(bytes).map_err(|e| e.to_string()))
                })
                .await;
            let _ = this.update_in(cx, |s, w, c| s.accept_picture(pic, w, c));
        })
        .detach();
    }

    pub(crate) fn selected_picture(&self) -> Option<&Picture> {
        self.board
            .picture(self.board.current()?.media_id.as_deref()?)
    }

    pub(super) fn adjust_picture(&mut self, op: Transform, w: &mut Window, cx: &mut Context<Self>) {
        let Some(src) = self.selected_picture().cloned() else {
            return;
        };
        self.files.dialog = Dialog::Busy("正在处理全尺寸图片…");
        let initial = src.id().to_owned();
        cx.spawn_in(w, async move |this, cx| {
            let changed = cx
                .background_executor()
                .spawn(async move { src.transform(op).map_err(|e| e.to_string()) })
                .await;
            let _ = this.update_in(cx, |s, w, c| s.accept_transform(&initial, changed, w, c));
        })
        .detach()
    }

    pub(crate) fn accept_transform(
        &mut self,
        source: &str,
        value: Result<Picture, String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files.dialog = Dialog::None;
        let result = value.and_then(|p| {
            if self.selected_picture().map(Picture::id) != Some(source) {
                return Err("原节点已更改，请重新选择。".into());
            }
            self.board.attach_picture(p).map_err(|e| e.to_string())
        });
        match result {
            Ok(true) => self.status = "已更新此节点的图片，可撤销。原文件保持不变".into(),
            Ok(false) => self.status = "图片没有变化".into(),
            Err(e) => {
                self.files.dialog = Dialog::Report {
                    title: "图片未更改",
                    lines: vec![e, "原图仍然保留。".into()],
                    save_copy: false,
                }
            }
        }
        w.focus(&self.focus, cx);
        cx.notify()
    }

    pub(super) fn export_picture(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(pic) = self.selected_picture().cloned() else {
            return;
        };
        let name = format!("星芒图片.{}", pic.extension());
        let picker = cx.prompt_for_new_path(&self.project().dialog_directory(), Some(&name));
        self.files.dialog = Dialog::Busy("请选择新的图片文件名");
        cx.spawn_in(w, async move |this, cx| {
            let path = match picker.await {
                Ok(Ok(Some(path))) => path,
                other => {
                    let _ = this.update_in(cx, |s, _, c| {
                        s.picker_ended(matches!(other, Ok(Ok(None))), c)
                    });
                    return;
                }
            };
            if this
                .update_in(cx, |s, _, c| {
                    s.files.dialog = Dialog::Busy("正在另存图片…");
                    c.notify()
                })
                .is_err()
            {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move { export_to(path, &pic) })
                .await;
            let _ = this.update_in(cx, |s, w, c| {
                s.files.dialog = Dialog::None;
                match result {
                    Ok(_) => s.status = "图片已另存，画布保持不变".into(),
                    Err(e) => {
                        s.files.dialog = Dialog::Report {
                            title: "图片未另存",
                            lines: vec![e, "请选择尚未使用的文件名。".into()],
                            save_copy: false,
                        }
                    }
                }
                w.focus(&s.focus, c);
                c.notify();
            });
        })
        .detach()
    }
}
