//! A directory is only enumerated on an explicit request and stays in memory.
//! The list gives no write access. Opening rechecks each file just like File > Open.
use super::{Dialog, Studio};
use crate::project::Loaded;
use gpui::*;
use std::path::PathBuf;
use xingmang_storage::{ProjectListing, StorageError, list_projects};

impl Studio {
    pub(super) fn choose_folder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.files.dialog = Dialog::Busy("请选择存放画布的文件夹");
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("查看项目".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = picker.await;
            let _ = this.update_in(cx, |s, w, c| match result {
                Ok(Ok(Some(mut v))) if v.len() == 1 => s.load_folder(v.remove(0), w, c),
                other => {
                    let canceled = matches!(other, Ok(Ok(None)))
                        || matches!(&other,Ok(Ok(Some(v))) if v.is_empty());
                    s.picker_ended(canceled, c);
                    if canceled {
                        s.files.dialog = if s.files.folder.is_some() {
                            Dialog::Projects { page: 0 }
                        } else {
                            Dialog::Library
                        };
                    }
                }
            });
        })
        .detach();
    }
    pub(super) fn load_folder(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        self.files.dialog = Dialog::Busy("正在读取项目列表…");
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let (path, result) = cx
                .background_executor()
                .spawn(async move {
                    let result = list_projects(&path);
                    (path, result)
                })
                .await;
            let _ = this.update_in(cx, |s, _, c| s.accept_folder(path, result, c));
        })
        .detach();
    }
    pub(crate) fn accept_folder(
        &mut self,
        path: PathBuf,
        result: Result<ProjectListing, StorageError>,
        cx: &mut Context<Self>,
    ) {
        self.files.dialog = match result {
            Ok(list) => {
                self.files.folder = Some((path, list));
                Dialog::Projects { page: 0 }
            }
            Err(e) => {
                self.files.folder = None;
                Dialog::Report {
                    title: "无法浏览项目",
                    lines: vec![
                        e.to_string(),
                        "请选择其他本地文件夹，或直接打开单个工程文件。".into(),
                    ],
                    save_copy: false,
                }
            }
        };
        cx.notify()
    }

    pub(super) fn load_list_item(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let path = self
            .files
            .folder
            .as_ref()
            .and_then(|(_, list)| list.entries.get(i))
            .map(|item| item.path.clone());
        let Some(path) = path else {
            self.status = "项目列表已变化，请重新读取".into();
            return;
        };
        self.load_path(path, false, w, cx)
    }

    pub(super) fn load_path(
        &mut self,
        path: PathBuf,
        legacy: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files.dialog = Dialog::Busy("正在打开所选画布…");
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Loaded::open(&path, legacy) })
                .await;
            let _ = this.update_in(cx, |s, w, c| s.accept_loaded(result, w, c));
        })
        .detach()
    }
}
