//! File dialogs live on the foreground thread. Reads, encoding and writes run
//! on the background executor, with one owner until the completion is handled.
use super::{Studio, recovery::After};
use crate::project::{Loaded, Project};
use gpui::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use xingmang_account_core::Realm;
use xingmang_media::{Picture, Transform};
use xingmang_tool_planner::Tool;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Intent {
    New,
    Example,
    Open,
    Import,
    Project(usize),
    Draft(usize),
    Initial,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileCmd {
    Replace(Intent),
    Find(bool),
    Outline,
    Save,
    SaveAs,
    Attach,
    Adjust(Transform),
    ExportPhoto,
    EditPhoto,
    UseExample,
    ApplyPhoto,
    AcceptCopy,
    SaveFirst,
    KeepDraft,
    Recovery,
    AskRemove(usize),
    Remove(usize),
    RetryDraft,
    Discard,
    Library,
    Tools,
    Toggle(Tool),
    PreviewRealm(Realm),
    Detect,
    Projects,
    ChooseFolder,
    RefreshFolder,
    ShowPage(usize),
    Inspect,
    InspectThrough,
    InspectFrom,
    Locate(usize),
    Page(usize),
    Back,
}

#[derive(Default)]
pub enum Dialog {
    #[default]
    None,
    Library,
    Tools,
    Find,
    Outline,
    Photo(Box<crate::ui::crop::PhotoEditor>),
    Recovery(Option<usize>),
    Projects {
        page: usize,
    },
    Inspection {
        scope: xingmang_flow::Scope,
        report: Box<xingmang_flow::Report>,
        page: usize,
    },
    Confirm(Intent),
    Review(Box<Loaded>, Instant),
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
    pub preview_realm: Realm,
    pub folder: Option<(PathBuf, xingmang_storage::ProjectListing)>,
    pub initial: Option<crate::project::Initial>,
    pub detected: Option<xingmang_tool_planner::Detection>,
    pub detecting: bool,
    pub(super) projects: [Project; 5],
    pub(super) chosen: Option<PathBuf>,
}

impl Files {
    pub fn new() -> Self {
        Self {
            projects: std::array::from_fn(Project::example),
            tools: vec![Tool::Claude, Tool::Codex],
            preview_realm: Realm::Xingmang,
            folder: None,
            initial: None,
            chosen: None,
            detected: None,
            detecting: false,
            dialog: Dialog::None,
        }
    }
}

#[derive(Clone, Copy)]
enum Selection {
    Native,
    Legacy,
    Picture,
}

/// Reads only the explicit file selected by the user. No source path is retained.
pub(crate) fn read_picture(path: &std::path::Path) -> Result<Picture, String> {
    let bytes = xingmang_storage::read_limited(path, xingmang_media::MAX_IMAGE_BYTES)
        .map_err(|e| e.to_string())?;
    Picture::decode(bytes).map_err(|e| e.to_string())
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
        if matches!(
            self.files.dialog,
            Dialog::Confirm(_) | Dialog::Recovery(Some(_))
        ) {
            return false;
        }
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
            if self.recovery.occupied() {
                self.settle(After::Close, window, cx);
                return false;
            }
            return true;
        };
        if self.slot_dirty(self.board.scale) {
            index = self.board.scale;
        }
        self.switch(index, window, cx);
        self.files.chosen = None;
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
        if matches!(
            cmd,
            Attach | UseExample | Adjust(_) | EditPhoto | ApplyPhoto
        ) && self.selected_locked()
        {
            self.status = "当前节点已锁定，解锁后才能编辑图片".into();
            cx.notify();
            return;
        }
        if !matches!(self.files.dialog, Dialog::None) {
            // Prevent keyboard shortcuts from acting on the hidden canvas.
            let allowed = match self.files.dialog {
                Dialog::Review(..) => matches!(cmd, Back | AcceptCopy),
                Dialog::Inspection { .. } => matches!(
                    cmd,
                    Inspect | InspectThrough | InspectFrom | Locate(_) | Page(_) | Back
                ),
                Dialog::Find => cmd == Back,
                Dialog::Outline => matches!(cmd, Back | Locate(_)),
                Dialog::Photo(ref editor) => {
                    matches!(cmd, Back | ApplyPhoto) && !editor.composing(cx)
                }
                Dialog::Confirm(which) => {
                    matches!(cmd, Back | Discard | SaveFirst)
                        || (cmd == KeepDraft && which == Intent::Close && self.can_keep_draft())
                }
                Dialog::Recovery(Some(i)) => {
                    matches!(cmd, Back | Recovery) || (cmd == Remove(i) && self.check_draft(i))
                }
                Dialog::Recovery(None) => match cmd {
                    Back | Recovery | RetryDraft => true,
                    AskRemove(i) | Replace(Intent::Draft(i)) => self.check_draft(i),
                    _ => false,
                },
                Dialog::Report { save_copy, .. } => cmd == Back || (cmd == SaveAs && save_copy),
                Dialog::Tools => matches!(cmd, Toggle(_) | Back | Detect | PreviewRealm(_)),
                Dialog::Library => matches!(
                    cmd,
                    Replace(
                        Intent::Open
                            | Intent::Import
                            | Intent::New
                            | Intent::Initial
                            | Intent::Example
                    ) | Save
                        | SaveAs
                        | Back
                        | Projects
                        | Recovery
                ),
                Dialog::Projects { .. } => matches!(
                    cmd,
                    Replace(Intent::Project(_))
                        | Replace(Intent::Open)
                        | ChooseFolder
                        | RefreshFolder
                        | ShowPage(_)
                        | Back
                ),
                _ => false,
            };
            if !allowed {
                return;
            }
        } else if matches!(
            cmd,
            Back | Discard
                | SaveFirst
                | KeepDraft
                | RetryDraft
                | AskRemove(_)
                | Remove(_)
                | Replace(Intent::Draft(_))
                | Toggle(_)
                | PreviewRealm(_)
                | ApplyPhoto
                | Detect
                | ChooseFolder
                | RefreshFolder
                | ShowPage(_)
                | Replace(Intent::Project(_))
                | Locate(_)
                | Page(_)
                | AcceptCopy
        ) || !self.apply_fields(w, cx)
        {
            return;
        }
        self.cancel_gesture();
        w.focus(&self.focus, cx);
        self.status.clear();
        let prior = std::mem::take(&mut self.files.dialog);
        match cmd {
            Back => {
                self.files.chosen = None;
                if matches!(prior, Dialog::Review(..)) {
                    self.status = "已取消导入，原画布保持不变".into();
                }
            }
            AcceptCopy => {
                if let Dialog::Review(mut loaded, since) = prior {
                    if since.elapsed() >= Duration::from_secs(600) {
                        self.files.dialog = Dialog::Report {
                            title: "预览已过期",
                            lines: vec![
                                "预览已超过 10 分钟，请重新选择文件。当前画布保持不变。".into(),
                            ],
                            save_copy: false,
                        };
                        cx.notify();
                        return;
                    }
                    loaded.notes.clear();
                    self.accept_loaded(Ok(*loaded), w, cx);
                    self.status = "已打开独立副本，请另选文件名保存".into();
                }
            }
            Library => self.files.dialog = Dialog::Library,
            Tools => self.files.dialog = Dialog::Tools,
            PreviewRealm(realm) => {
                self.files.dialog = Dialog::Tools;
                self.files.preview_realm = realm;
            }
            Find(quick) => self.open_find(quick, w, cx),
            Outline => {
                self.files.dialog = Dialog::Outline;
                self.open_outline(w, cx);
            }
            Projects => {
                if let Some((path, _)) = &self.files.folder {
                    self.load_folder(path.clone(), w, cx)
                } else {
                    self.choose_folder(w, cx)
                }
            }
            ShowPage(page) => self.files.dialog = Dialog::Projects { page },
            ChooseFolder => self.choose_folder(w, cx),
            RefreshFolder => {
                if let Some((path, _)) = &self.files.folder {
                    self.load_folder(path.clone(), w, cx);
                }
            }
            Attach => self.choose(Selection::Picture, w, cx),
            Adjust(op) => self.adjust_picture(op, w, cx),
            ExportPhoto => self.export_picture(w, cx),
            UseExample => self.render_example(w, cx),
            EditPhoto => {
                if let Some(pic) = self.selected_picture() {
                    self.files.dialog =
                        Dialog::Photo(Box::new(crate::ui::crop::PhotoEditor::new(pic, w, cx)));
                }
            }
            ApplyPhoto => {
                if let Dialog::Photo(editor) = prior {
                    self.apply_photo(editor, w, cx);
                }
            }
            Inspect | InspectThrough | InspectFrom => {
                use xingmang_flow::Scope;
                let scope = match (cmd, self.board.selection) {
                    (InspectThrough, Some(i)) => Scope::Through(i),
                    (InspectFrom, Some(i)) => Scope::From(i),
                    _ => Scope::All,
                };
                let report = Box::new(xingmang_flow::inspect(&self.board, scope));
                self.files.dialog = Dialog::Inspection {
                    scope,
                    report,
                    page: 0,
                };
            }
            Page(page) => {
                if let Dialog::Inspection { scope, report, .. } = prior {
                    self.files.dialog = Dialog::Inspection {
                        scope,
                        report,
                        page,
                    }
                }
            }
            Locate(i) => {
                let allowed = match prior {
                    Dialog::Inspection { report, .. } => {
                        report.ordered.contains(&i)
                            || report.issues.iter().any(|e| e.node == i)
                            || report.skipped.iter().any(|s| s.node == i)
                    }
                    Dialog::Outline => true,
                    _ => false,
                };
                if allowed && self.board.nodes.get(i).is_some_and(|n| !n.hidden) {
                    self.jump_to(i, w, cx);
                    self.status = "已定位到节点".into()
                }
            }
            Detect => {
                self.files.dialog = Dialog::Tools;
                if !self.files.detecting && xingmang_tool_planner::current_platform().is_some() {
                    self.files.detecting = true;
                    cx.spawn_in(w, async move |this, cx| {
                        let result = cx
                            .background_executor()
                            .spawn(async { xingmang_tool_planner::detect_local() })
                            .await;
                        let _ = this.update_in(cx, |s, _, c| {
                            s.files.detecting = false;
                            s.files.detected = Some(result);
                            c.notify();
                        });
                    })
                    .detach()
                }
            }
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
            Recovery => {
                self.files.dialog = Dialog::Recovery(None);
                self.list_drafts(w, cx);
            }
            RetryDraft => {
                self.files.dialog = Dialog::Recovery(None);
                self.retry_draft(w, cx);
            }
            AskRemove(i) => self.files.dialog = Dialog::Recovery(Some(i)),
            Remove(i) => self.remove_draft(i, w, cx),
            KeepDraft => self.settle(After::Keep, w, cx),
            SaveFirst => {
                if let Dialog::Confirm(action) = prior {
                    self.begin_save(self.protect_backup(action), Some(action), w, cx)
                }
            }
            Discard => {
                if let Dialog::Confirm(action) = prior {
                    self.proceed(action, w, cx)
                }
            }
            // Choose the destination of an open operation *before* deciding
            // how to save the current document. Saving can rotate its backup.
            Replace(Intent::Open) => self.choose(Selection::Native, w, cx),
            Replace(Intent::Import) => self.choose(Selection::Legacy, w, cx),
            Replace(action) => self.request_switch(action, w, cx),
        }
        cx.notify()
    }

    pub(crate) fn accept_path(
        &mut self,
        path: PathBuf,
        legacy: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files.chosen = Some(path);
        self.request_switch(if legacy { Intent::Import } else { Intent::Open }, w, cx);
        cx.notify();
    }
    fn request_switch(&mut self, action: Intent, w: &mut Window, cx: &mut Context<Self>) {
        let slot = if action == Intent::Close {
            self.board.scale
        } else {
            0
        };
        if self.slot_dirty(slot) {
            self.switch(slot, w, cx);
            self.files.dialog = Dialog::Confirm(action);
        } else {
            self.proceed(action, w, cx);
        }
    }
    // Avoid relying on string equality for a path that may have multiple
    // spellings. A selected backup always means save the edit to a new file.
    pub fn protect_backup(&self, action: Intent) -> bool {
        let target = match action {
            Intent::Open | Intent::Import => self.files.chosen.as_ref(),
            Intent::Project(i) => self
                .files
                .folder
                .as_ref()
                .and_then(|(_, list)| list.entries.get(i))
                .map(|entry| &entry.path),
            _ => None,
        };
        target
            .and_then(|p| p.extension())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("bak"))
    }
    fn proceed(&mut self, action: Intent, w: &mut Window, cx: &mut Context<Self>) {
        match action {
            Intent::Close => self.settle(After::Close, w, cx),
            Intent::Draft(i) => self.load_draft(i, w, cx),
            Intent::New => self.accept_loaded(Ok(Loaded::blank()), w, cx),
            Intent::Example => self.accept_loaded(Ok(Loaded::sample()), w, cx),
            Intent::Initial => {
                let Some(initial) = self.files.initial.clone() else {
                    return;
                };
                self.files.dialog = Dialog::Busy("正在读取本次初始版本…");
                cx.spawn_in(w, async move |this, cx| {
                    let loaded = cx
                        .background_executor()
                        .spawn(async move { initial.review() })
                        .await;
                    let _ = this.update_in(cx, |s, w, c| s.accept_loaded(loaded, w, c));
                })
                .detach()
            }
            Intent::Open | Intent::Import => {
                if let Some(path) = self.files.chosen.take() {
                    self.load_path(path, action == Intent::Import, w, cx);
                }
            }
            Intent::Project(i) => self.load_list_item(i, w, cx),
        }
    }

    fn choose(&mut self, kind: Selection, w: &mut Window, cx: &mut Context<Self>) {
        let (label, prompt) = match kind {
            Selection::Native => ("请选择一个本地工程", "打开画布"),
            Selection::Legacy => ("请选择旧工程或工作流 JSON", "导入旧工程"),
            Selection::Picture => ("请选择 PNG、JPEG 或静态 WebP", "选择原图"),
        };
        self.files.dialog = Dialog::Busy(label);
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let path = match picker.await {
                Ok(Ok(Some(mut selected))) if selected.len() == 1 => selected.remove(0),
                other => {
                    let canceled = matches!(other, Ok(Ok(None)))
                        || matches!(&other,Ok(Ok(Some(v))) if v.is_empty());
                    let _ = this.update_in(cx, |s, _, c| s.picker_ended(canceled, c));
                    return;
                }
            };
            if this
                .update_in(cx, |s, _, c| {
                    s.files.dialog = Dialog::Busy("正在读取并检查文件…");
                    c.notify()
                })
                .is_err()
            {
                return;
            }
            if matches!(kind, Selection::Picture) {
                let photo = cx
                    .background_executor()
                    .spawn(async move { read_picture(&path) })
                    .await;
                let _ = this.update_in(cx, |s, w, c| s.accept_picture(photo, w, c));
            } else {
                let _ = this.update_in(cx, |s, w, c| {
                    s.accept_path(path, matches!(kind, Selection::Legacy), w, c)
                });
            }
        })
        .detach()
    }

    pub(crate) fn accept_picture(
        &mut self,
        result: Result<Picture, String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.files.dialog = Dialog::None;
        match result.and_then(|photo| self.board.attach_picture(photo).map_err(|e| e.to_string())) {
            Ok(changed) => {
                self.status = if changed {
                    "已替换图片，保存时会保留原图"
                } else {
                    "已在使用这张图片"
                }
                .into();
            }
            Err(err) => {
                self.files.dialog = Dialog::Report {
                    title: "图片未导入",
                    lines: vec![
                        err,
                        "原节点没有改动。请选择大小合适的 PNG、JPEG 或静态 WebP。".into(),
                    ],
                    save_copy: false,
                }
            }
        }
        w.focus(&self.focus, cx);
        cx.notify()
    }

    pub(crate) fn picker_ended(&mut self, canceled: bool, cx: &mut Context<Self>) {
        self.files.chosen = None;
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
            Ok(loaded) if !loaded.notes.is_empty() => {
                self.files.dialog = Dialog::Review(Box::new(loaded), Instant::now());
            }
            Ok(loaded) => self.settle(After::Load(Box::new(loaded)), w, cx),
        }
        w.focus(&self.focus, cx);
        cx.notify()
    }

    pub(super) fn replace_document(
        &mut self,
        loaded: Loaded,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Loaded {
            mut board, project, ..
        } = loaded;
        self.switch(0, w, cx);
        board.resize(self.board.view.width as f32, self.board.view.height as f32);
        self.multi.clear();
        self.board = board;
        self.files.initial = project.initial();
        self.files.projects[0] = project;
        self.hand = false;
        self.inline = false;
        self.brush.clear_map(w);
        self.sync_name(w, cx);
        self.status = if self.board.nodes.is_empty() {
            "按 T 添加文本，按 I 添加图像"
        } else {
            "已打开画布"
        }
        .into();

        w.focus(&self.focus, cx);
        cx.notify()
    }

    pub(crate) fn can_keep_draft(&self) -> bool {
        self.board.scale == 0 && self.recovery.available() && self.dirty_count() == 1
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
        let dir = project.dialog_directory();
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

    pub(super) fn resume_saved(
        &mut self,
        after: Option<Intent>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(action) = after
            && (action != Intent::Close || self.should_close(w, cx))
        {
            self.proceed(action, w, cx)
        }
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
                self.files.chosen = None;
                self.files.dialog = Dialog::Report {
                    title: "未能保存",
                    lines: vec![error, "当前编辑还在，可以返回画布或另存到新文件。".into()],
                    save_copy: true,
                }
            }
            Ok(project) => {
                if self.board.scale == 0 && self.files.initial.is_none() {
                    self.files.initial = project.initial()
                }
                self.files.projects[self.board.scale] = project;
                self.status = "已保存到本地".into();
                if self.board.scale == 0 {
                    self.settle(After::Saved(after), w, cx)
                } else {
                    self.resume_saved(after, w, cx)
                }
            }
        }
        cx.notify()
    }
}
