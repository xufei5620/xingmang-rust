//! File dialogs live on the foreground thread. Reads, encoding and writes run
//! on the background executor, with one owner until the completion is handled.
use super::Studio;
use crate::project::{Loaded, Project};
use gpui::*;
use std::path::PathBuf;
use xingmang_tool_planner::Tool;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Intent {
    New,
    Example,
    Open,
    Import,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileCmd {
    Replace(Intent),
    Save,
    SaveAs,
    SaveFirst,
    Discard,
    Library,
    Tools,
    Toggle(Tool),
    Back,
}

#[derive(Default)]
pub enum Dialog {
    #[default]
    None,
    Library,
    Tools,
    Confirm(Intent),
    Busy(&'static str),
    Report {
        title: &'static str,
        lines: Vec<String>,
        save_copy: bool,
    },
}

pub struct Files {
    pub dialog: Dialog,
    pub tools: Vec<Tool>,
    projects: [Project; 5],
}

impl Files {
    pub fn new() -> Self {
        Self {
            projects: std::array::from_fn(Project::example),
            tools: vec![Tool::Claude, Tool::Codex],
            dialog: Dialog::None,
        }
    }
}

impl Studio {
    pub fn project(&self) -> &Project {
        &self.files.projects[self.board.scale]
    }

    pub fn dirty_count(&self) -> usize {
        (0..self.files.projects.len())
            .filter(|&slot| self.slot_dirty(slot))
            .count()
    }

    fn slot_dirty(&self, slot: usize) -> bool {
        if slot == self.board.scale {
            self.project().dirty(&self.board)
        } else {
            self.others[slot]
                .as_ref()
                .is_some_and(|b| self.files.projects[slot].dirty(b))
        }
    }

    pub fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if matches!(self.files.dialog, Dialog::Busy(_)) {
            self.status = "文件操作完成后再关闭窗口".into();
            cx.notify();
            return false;
        }
        if self.live.is_some() {
            self.stop_test(false, window, cx);
        }
        if self.composing(cx) || !self.apply_fields(window, cx) {
            return false;
        }
        self.cancel_gesture();
        self.help = false;
        self.results = None;
        let Some(mut index) = (0..self.files.projects.len()).find(|&i| self.slot_dirty(i)) else {
            return true;
        };
        if self.slot_dirty(self.board.scale) {
            index = self.board.scale;
        }
        self.switch(index, window, cx);
        self.files.dialog = Dialog::Confirm(Intent::Close);
        window.focus(&self.focus, cx);
        cx.notify();
        false
    }

    pub fn file_cmd(&mut self, cmd: FileCmd, w: &mut Window, cx: &mut Context<Self>) {
        use FileCmd::*;
        if matches!(self.files.dialog, Dialog::Busy(_)) || self.live.is_some() || self.composing(cx)
        {
            return;
        }
        if !matches!(self.files.dialog, Dialog::None) {
            // Prevent keyboard shortcuts from acting on the hidden canvas.
            let allowed = match self.files.dialog {
                Dialog::Confirm(_) => matches!(cmd, Back | Discard | SaveFirst),
                Dialog::Report { save_copy, .. } => cmd == Back || (cmd == SaveAs && save_copy),
                Dialog::Tools => matches!(cmd, Toggle(_) | Back),
                Dialog::Library => matches!(cmd, Replace(_) | Save | SaveAs | Back),
                _ => false,
            };
            if !allowed {
                return;
            }
        } else if matches!(cmd, Back | Discard | SaveFirst | Toggle(_)) || !self.apply_fields(w, cx)
        {
            return;
        }
        self.cancel_gesture();
        w.focus(&self.focus, cx);
        self.status.clear();
        let prior = std::mem::take(&mut self.files.dialog);
        match cmd {
            Back => {}
            Library => self.files.dialog = Dialog::Library,
            Tools => self.files.dialog = Dialog::Tools,
            Toggle(tool) => {
                let tools = &mut self.files.tools;
                if tools.contains(&tool) {
                    tools.retain(|x| *x != tool);
                } else {
                    tools.push(tool)
                }
                self.files.dialog = Dialog::Tools;
            }
            Save | SaveAs => self.begin_save(cmd == SaveAs, None, w, cx),
            SaveFirst => {
                if let Dialog::Confirm(action) = prior {
                    self.begin_save(false, Some(action), w, cx)
                }
            }
            Discard => {
                if let Dialog::Confirm(action) = prior {
                    self.proceed(action, w, cx)
                }
            }
            Replace(action) => {
                // The four stress scenes are independent scratch documents.
                // File operations replacing the working project target slot 0.
                if action != Intent::Close {
                    self.switch(0, w, cx);
                }
                if self.slot_dirty(self.board.scale) {
                    self.files.dialog = Dialog::Confirm(action);
                } else {
                    self.proceed(action, w, cx);
                }
            }
        }
        cx.notify()
    }

    fn proceed(&mut self, action: Intent, w: &mut Window, cx: &mut Context<Self>) {
        match action {
            Intent::Close => w.remove_window(),
            Intent::New => self.accept_loaded(Ok(Loaded::blank()), w, cx),
            Intent::Example => self.accept_loaded(Ok(Loaded::sample()), w, cx),
            Intent::Open | Intent::Import => {
                let legacy = action == Intent::Import;
                self.files.dialog = Dialog::Busy("请选择一个本地工程");
                let picker = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some(
                        if legacy {
                            "导入旧工程"
                        } else {
                            "打开画布"
                        }
                        .into(),
                    ),
                });
                cx.spawn_in(w, async move |this, cx| {
                    let path = match picker.await {
                        Ok(Ok(Some(mut selected))) if selected.len() == 1 => selected.remove(0),
                        other => {
                            let canceled = matches!(other, Ok(Ok(None)));
                            let _ = this.update_in(cx, |s, _, c| s.picker_ended(canceled, c));
                            return;
                        }
                    };
                    if this
                        .update_in(cx, |s, _, c| {
                            s.files.dialog = Dialog::Busy("正在读取并检查工程…");
                            c.notify()
                        })
                        .is_err()
                    {
                        return;
                    }
                    let loaded = cx
                        .background_executor()
                        .spawn(async move { Loaded::open(&path, legacy) })
                        .await;
                    let _ = this.update_in(cx, |s, w, c| s.accept_loaded(loaded, w, c));
                })
                .detach();
            }
        }
    }

    pub(crate) fn picker_ended(&mut self, canceled: bool, cx: &mut Context<Self>) {
        self.files.dialog = if canceled {
            Dialog::None
        } else {
            Dialog::Report {
                title: "未能打开文件选择器",
                lines: vec!["编辑内容仍然保留，请再试一次。".into()],
                save_copy: false,
            }
        };
        self.status = if canceled {
            "已取消，当前画布保持不变".into()
        } else {
            String::new()
        };
        cx.notify()
    }

    pub(crate) fn accept_loaded(
        &mut self,
        result: Result<Loaded, String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files.dialog = Dialog::None;
        match result {
            Err(error) => {
                self.files.dialog = Dialog::Report {
                    title: "无法打开工程",
                    lines: vec![error, "当前画布保持不变。".into()],
                    save_copy: false,
                }
            }
            Ok(Loaded {
                mut board,
                project,
                notes,
            }) => {
                self.switch(0, w, cx);
                board.resize(self.board.view.width as f32, self.board.view.height as f32);
                self.board = board;
                self.files.projects[0] = project;
                self.hand = false;
                self.inline = false;
                self.brush.clear_map(w);
                self.sync_name(w, cx);
                if !notes.is_empty() {
                    self.files.dialog = Dialog::Report {
                        title: "已作为副本打开",
                        lines: notes,
                        save_copy: false,
                    };
                }
                self.status = if self.board.nodes.is_empty() {
                    "按 T 添加文本，按 I 添加图像"
                } else {
                    "已打开画布"
                }
                .into();
            }
        }
        w.focus(&self.focus, cx);
        cx.notify()
    }

    fn begin_save(
        &mut self,
        copy: bool,
        after: Option<Intent>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = self.project();
        if !copy && project.path().is_some() {
            self.write_document(None, after, w, cx);
            return;
        }
        let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let dir = project
            .path()
            .and_then(|p| p.parent())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os(home).map(PathBuf::from))
            .unwrap_or_default();
        let picker = cx.prompt_for_new_path(&dir, Some(&project.suggestion(copy)));
        self.files.dialog = Dialog::Busy("请选择新的 .xmcanvas 文件名");
        cx.spawn_in(w, async move |this, cx| {
            let picked = picker.await;
            let _ = this.update_in(cx, |s, w, c| match picked {
                Ok(Ok(Some(path))) => s.write_document(Some(path), after, w, c),
                other => s.picker_ended(matches!(other, Ok(Ok(None))), c),
            });
        })
        .detach()
    }

    fn write_document(
        &mut self,
        path: Option<PathBuf>,
        after: Option<Intent>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files.dialog = Dialog::Busy("正在保存画布…");
        let project = self.project().clone();
        let snapshot = self.board.snapshot();
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { project.write(&snapshot, path) })
                .await;
            let _ = this.update_in(cx, |s, w, c| s.accept_saved(result, after, w, c));
        })
        .detach();
    }

    pub(crate) fn accept_saved(
        &mut self,
        result: Result<Project, String>,
        after: Option<Intent>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files.dialog = Dialog::None;
        match result {
            Err(error) => {
                self.files.dialog = Dialog::Report {
                    title: "未能保存",
                    lines: vec![error, "当前编辑还在，可以返回画布或另存到新文件。".into()],
                    save_copy: true,
                }
            }
            Ok(project) => {
                self.files.projects[self.board.scale] = project;
                self.status = "已保存到本地".into();
                if let Some(action) = after
                    && (action != Intent::Close || self.should_close(w, cx))
                {
                    self.proceed(action, w, cx);
                }
            }
        }
        cx.notify()
    }
}
