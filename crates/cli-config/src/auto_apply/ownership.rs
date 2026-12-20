//! Session-only ownership. Nothing can reconstruct a permission from an
//! arbitrary file on disk. Sign-out drops this registry with the session.
use crate::{
    PreparedFiles, Result, Summary,
    post_install::{Scope, Source},
    route_change, store,
};
use std::{path::Path, sync::Mutex};
use xingmang_route_policy::Line;
use xingmang_storage::profile_tx::{Snapshot, SnapshotPin};
use xingmang_tool_planner::Tool;

const CHANGED: &str = "工具配置、备份或登录已变化，保留现有设置。";

#[derive(Default)]
pub struct Ownership(Mutex<Book>);
#[derive(Default)]
struct Book {
    entries: Vec<Entry>,
    serial: u64,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Origin {
    Automatic(Option<u64>),
    Selected(u64),
}
struct Entry {
    origin: Origin,
    tool: Tool,
    scope: Scope,
    line: Line,
    pin: SnapshotPin,
    revision: u64,
}

impl Ownership {
    pub(super) fn lookup(
        &self,
        scope: Scope,
        tool: Tool,
        files: &Snapshot,
    ) -> Option<(u64, Line, Origin)> {
        let pin = files.pin();
        self.0
            .lock()
            .ok()?
            .entries
            .iter()
            .find(|e| e.scope == scope && e.tool == tool && e.pin == pin)
            .map(|e| (e.revision, e.line, e.origin))
    }

    pub(super) fn classify(&self, scope: Scope, tool: Tool, files: &Snapshot) -> (Source, u64) {
        if Summary::from(files) == Summary::default() {
            return (Source::Missing, 0);
        }
        self.lookup(scope, tool, files)
            .map_or((Source::Unknown, 0), |(serial, _, origin)| {
                // A hand-picked key may follow a line change. It must never be
                // replaced as part of an automatic installation or repair.
                let source = match origin {
                    Origin::Automatic(_) => Source::Managed(scope.account),
                    Origin::Selected(_) => Source::Matched(scope.account),
                };
                (source, serial)
            })
    }

    pub(super) fn current_id(&self, scope: Scope, tool: Tool, files: &Snapshot) -> Option<u64> {
        match self.lookup(scope, tool, files)?.2 {
            Origin::Selected(id) => Some(id),
            Origin::Automatic(id) => id,
        }
    }

    pub(super) fn confirm(
        &self,
        scope: Scope,
        tool: Tool,
        files: &Snapshot,
        line: Line,
        origin: Origin,
    ) -> Option<u64> {
        let pin = files.pin();
        let mut book = self.0.lock().ok()?;
        if let Some(old) = book.entries.iter().find(|entry| {
            entry.tool == tool
                && entry.scope == scope
                && entry.line == line
                && entry.pin == pin
                && entry.origin == origin
        }) {
            return Some(old.revision);
        }
        let revision = book.serial.checked_add(1)?;
        book.serial = revision;
        book.entries.retain(|e| e.tool != tool);
        book.entries.push(Entry {
            origin,
            scope,
            tool,
            line,
            revision,
            pin,
        });
        Some(revision)
    }

    /// A route-only change must never trigger credential issuance or reset
    /// the current model. Ok(None) leaves first association to the caller.
    pub fn follow(
        &self,
        base: &Path,
        scope: Scope,
        tool: Tool,
        to: Line,
        current: impl Fn() -> bool,
    ) -> Result<Option<Summary>> {
        if !current() {
            return Err(CHANGED);
        }
        let files = store(base, tool)?.snapshot()?;
        let Some((revision, from, origin)) = self.lookup(scope, tool, &files) else {
            return Ok(None);
        };
        if from == to {
            return Ok(None);
        }
        let prepared = route_change::prepare(base, tool, scope.account.realm(), from, to, &files)?;
        let PreparedFiles::Settings { main, auth } = &prepared.files else {
            return Err(CHANGED);
        };
        let live = || {
            current()
                && self.0.lock().ok().is_some_and(|book| {
                    book.entries
                        .iter()
                        .any(|e| e.scope == scope && e.tool == tool && e.revision == revision)
                })
        };
        prepared
            .store
            .commit_if(&files, main, auth.as_deref().map(String::as_str), live)?;
        let actual = prepared.store.snapshot()?;
        if !live() || !prepared.files.matches(&actual) {
            return Err("线路写入后未能确认，请重新检查配置与备份。");
        }
        self.confirm(scope, tool, &actual, to, origin)
            .ok_or(CHANGED)?;
        Ok(Some(Summary::from(&actual)))
    }
}
