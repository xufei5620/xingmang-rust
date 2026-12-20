//! Recovery data belongs to the local, offline work canvas. A draft never
//! carries the path, write permission or account information of its source.
use super::{Board, Dialog, Intent, Studio};
use crate::project::Loaded;
use gpui::*;
use schedule::{Schedule, Status, Step, Ticket};
use std::time::{Duration, Instant};
use xingmang_storage::drafts::{Active, Draft, Drafts};

mod library;
mod schedule;

#[derive(PartialEq, Eq)]
struct Version {
    content: u64,
    fields: Option<(usize, String, String)>,
}

pub(super) enum After {
    Keep,
    Close,
    Saved(Option<Intent>),
    Load(Box<Loaded>),
}

#[derive(Default)]
pub(crate) struct Recovery {
    store: Option<Drafts>,
    schedule: Schedule,
    active: Option<Active>,
    version: Option<Version>,
    serial: u64,
    timer: bool,
    after: Option<After>,
    invalid: bool,
    fault: Option<String>,
    listing: Vec<Draft>,
    loaded: bool,
    loading: bool,
    list_fault: Option<String>,
}

// Tests inject an isolated directory explicitly. Online builds must wait for
// per-account project ownership before enabling recovery.
fn directory() -> Option<Drafts> {
    if cfg!(any(test, feature = "ui-tests", feature = "online-account")) {
        return None;
    }
    #[cfg(windows)]
    let root = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    #[cfg(target_os = "macos")]
    let root = std::env::home_dir()?.join("Library/Application Support");
    #[cfg(not(any(windows, target_os = "macos")))]
    let root = std::env::home_dir()?;
    root.is_absolute().then(|| Drafts::new(root))
}

impl Recovery {
    pub(super) fn new() -> Self {
        Self {
            store: directory(),
            ..Default::default()
        }
    }
    pub(crate) fn available(&self) -> bool {
        self.store.is_some()
    }
    pub(crate) fn loading(&self) -> bool {
        self.loading
    }
    pub(crate) fn error(&self) -> Option<&str> {
        if self.invalid {
            Some("名称或正文不符合保存要求，请修正后继续。")
        } else {
            self.fault.as_deref().or(self.list_fault.as_deref())
        }
    }
    pub(crate) fn drafts(&self) -> &[Draft] {
        &self.listing
    }
    pub(super) fn occupied(&self) -> bool {
        self.active.is_some() || self.schedule.status() == Status::Writing
    }
    pub(crate) fn caption(&self) -> (&'static str, bool) {
        if self.error().is_some() {
            return ("草稿异常", true);
        }
        match self.schedule.status() {
            Status::Pending => ("草稿待保存", false),
            Status::Writing => ("正在保存草稿", false),
            Status::Protected => ("草稿已保存", false),
            Status::Failed => ("草稿未保存", true),
            Status::Clean if !self.listing.is_empty() => ("有恢复草稿", true),
            Status::Clean => ("恢复草稿", false),
        }
    }
    #[cfg(feature = "ui-tests")]
    pub(crate) fn isolated(root: &std::path::Path) -> Self {
        Self {
            store: Some(Drafts::new(root.to_owned())),
            ..Default::default()
        }
    }
    #[cfg(feature = "ui-tests")]
    pub(crate) fn protected(&self) -> bool {
        self.active.is_some() && self.schedule.status() == Status::Protected
    }
    fn record(&mut self, version: Option<Version>) {
        if self.version == version {
            return;
        }
        self.serial = self.serial.wrapping_add(1);
        self.version = version;
        // Committed IDs follow undo/redo. Keep transient form revisions in
        // a separate namespace so returning to a saved state cancels work.
        let key = self.version.as_ref().map(|v| {
            if v.fields.is_some() {
                (self.serial << 1) | 1
            } else {
                v.content << 1
            }
        });
        self.schedule.observe(key, Instant::now());
        if self.schedule.status() != Status::Failed {
            self.fault = None;
        }
    }

    fn reset(&mut self) {
        self.invalid = false;
        self.version = None;
        self.active = None;
        self.schedule = Schedule::default();
        self.fault = None;
    }
}

fn persist(
    store: Drafts,
    previous: Option<Active>,
    snapshot: Option<Board>,
    fields: Option<(usize, String, String)>,
) -> Result<Option<Active>, String> {
    if let Some(mut board) = snapshot {
        if let Some((_, name, text)) = fields {
            board
                .try_update_selected(|n| {
                    n.name = name;
                    n.text = text;
                })
                .map_err(|e| e.to_string())?;
        }
        let bytes = board.encode().map_err(|e| e.to_string())?;
        store
            .protect(previous.as_ref(), &bytes)
            .map(Some)
            .map_err(|e| e.to_string())
    } else {
        if let Some(previous) = previous {
            store.clear(&previous).map_err(|e| e.to_string())?;
        }
        Ok(None)
    }
}

impl Studio {
    fn work_board(&self) -> Option<&Board> {
        if self.board.scale == 0 {
            Some(&self.board)
        } else {
            self.others[0].as_ref()
        }
    }

    // An uncommitted, valid text edit is applied only to the snapshot. Never
    // force focus, commit an IME composition or capture a drag preview.
    fn observe_draft(&mut self, cx: &App) -> bool {
        if self.recovery.after.is_some()
            || self.live.is_some()
            || (self.board.scale == 0 && (self.drag.is_some() || self.composing(cx)))
        {
            return false;
        }
        let Some(work) = self.work_board() else {
            return false;
        };
        let fields = if self.board.scale == 0 && self.draft_changed(cx) {
            let Some(index) = work.selection else {
                return false;
            };
            let current = &work.nodes[index];
            let name = self.editor.read(cx).value();
            let text = self.body.read(cx).value();
            let name = if name.as_ref() == current.name {
                name.as_ref()
            } else {
                name.trim()
            };
            if name.is_empty()
                || name.len() > crate::board::MAX_NAME_BYTES
                || name.chars().any(char::is_control)
                || text.len() > crate::board::MAX_TEXT_BYTES
                || text.contains('\0')
            {
                self.recovery.invalid = true;
                return false;
            }
            Some((index, name.to_owned(), text.to_string()))
        } else {
            None
        };
        let next = (fields.is_some() || self.files.projects[0].dirty(work)).then(|| Version {
            content: work.content_id(),
            fields,
        });
        self.recovery.invalid = false;
        self.recovery.record(next);
        true
    }

    pub(crate) fn watch_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery.available() || self.live.is_some() {
            return;
        }
        if !self.recovery.loaded && !self.recovery.loading {
            self.list_drafts(w, cx);
        }
        if self.observe_draft(cx) {
            self.drive_draft(w, cx)
        }
    }

    fn drive_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let force = self.recovery.after.is_some();
        let Some(ticket) = self.recovery.schedule.begin(Instant::now(), force) else {
            match self.recovery.schedule.status() {
                Status::Writing => {}
                Status::Pending => {
                    if self.recovery.timer {
                        return;
                    }
                    self.recovery.timer = true;
                    cx.spawn_in(w, async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(160))
                            .await;
                        let _ = this.update_in(cx, |s, w, c| {
                            s.recovery.timer = false;
                            if s.observe_draft(c) {
                                s.drive_draft(w, c);
                            }
                            c.notify()
                        });
                    })
                    .detach()
                }
                Status::Failed if force => self.fail_transition(),
                _ if force => self.complete_transition(w, cx),
                _ => {}
            }
            return;
        };
        let put = matches!(ticket.step, Step::Put(_));
        let snapshot = if put {
            self.work_board().map(Board::snapshot)
        } else {
            None
        };
        let fields = self
            .recovery
            .version
            .as_ref()
            .and_then(|v| v.fields.clone());
        let Some(store) = self
            .recovery
            .store
            .clone()
            .filter(|_| !put || snapshot.is_some())
        else {
            self.finish_draft(ticket, Err("无法访问恢复草稿。".into()), w, cx);
            return;
        };
        let previous = self.recovery.active.clone();
        cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { persist(store, previous, snapshot, fields) })
                .await;
            let _ = this.update_in(cx, |s, w, c| s.finish_draft(ticket, result, w, c));
        })
        .detach();
    }

    fn finish_draft(
        &mut self,
        ticket: Ticket,
        result: Result<Option<Active>, String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.recovery.schedule.finish(ticket, result.is_ok()) {
            return;
        }
        match result {
            Ok(active) => {
                self.recovery.active = active;
                self.recovery.fault = None;
            }
            Err(e) if self.recovery.schedule.status() == Status::Failed => {
                self.recovery.fault = Some(e)
            }
            _ => {}
        }
        if self.recovery.after.is_some() || self.observe_draft(cx) {
            self.drive_draft(w, cx)
        }
        cx.notify();
    }

    pub(super) fn settle(&mut self, after: After, w: &mut Window, cx: &mut Context<Self>) {
        if self.recovery.after.is_some() {
            return;
        }
        if matches!(after, After::Keep) {
            if !self.recovery.available()
                || !self.observe_draft(cx)
                || self.recovery.version.is_none()
            {
                self.status = "当前内容无法保存为恢复草稿，请手动保存。".into();
                return;
            }
        } else {
            self.recovery.record(None);
        }
        self.recovery.schedule.retry();
        self.recovery.after = Some(after);
        self.files.dialog = Dialog::Busy("正在完成本地草稿操作…");
        self.drive_draft(w, cx);
        cx.notify();
    }

    fn fail_transition(&mut self) {
        let Some(job) = self.recovery.after.take() else {
            return;
        };
        let message = self
            .recovery
            .fault
            .clone()
            .unwrap_or_else(|| "本地草稿操作没有完成。".into());
        if !matches!(job, After::Keep) {
            // A stale draft must no longer be a target. Keep it discoverable,
            // leave the current document open and require a fresh decision.
            self.recovery.reset();
            self.recovery.loaded = false;
        }
        self.files.chosen = None;
        self.files.dialog = Dialog::Report {
            title: if matches!(job, After::Saved(_)) {
                "工程已保存，未能清理草稿"
            } else {
                "恢复草稿操作失败"
            },
            lines: vec![
                message,
                "当前画布保持打开。可回到画布手动保存，再检查恢复草稿。".into(),
            ],
            save_copy: false,
        };
    }

    fn complete_transition(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(job) = self.recovery.after.take() else {
            return;
        };
        if matches!(job, After::Keep) && self.recovery.active.is_none() {
            self.files.dialog = Dialog::Confirm(Intent::Close);
            return;
        }
        self.recovery.reset();
        self.files.dialog = Dialog::None;
        match job {
            After::Keep | After::Close => w.remove_window(),
            After::Saved(after) => self.resume_saved(after, w, cx),
            After::Load(loaded) => self.replace_document(*loaded, w, cx),
        }
    }
    pub(super) fn retry_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.observe_draft(cx) {
            self.recovery.schedule.retry();
            self.drive_draft(w, cx);
        }
        if self.recovery.schedule.status() != Status::Writing {
            self.list_drafts(w, cx);
        }
    }
}
