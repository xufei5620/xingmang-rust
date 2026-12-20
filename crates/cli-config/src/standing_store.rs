//! Preview and confirm global CLI instructions in the supplied trial root.
//! No home lookup, account lookup, UI storage or CLI execution. The host owns
//! the saved preference and uses SaveResult::remember after confirmation.

use crate::standing::{self, Change, Outcome, SaveResult};
use crate::{Result, TOOLS, UNSUPPORTED};
use std::path::Path;
use xingmang_storage::profile_tx::{
    Profile,
    standing_io::{Document, Purpose},
};
use xingmang_tool_planner::Tool;
use zeroize::Zeroizing;

fn profile(tool: Tool) -> Result<Profile> {
    match tool {
        Tool::Claude => Ok(Profile::Claude),
        Tool::Codex => Ok(Profile::Codex),
        Tool::Grok => Ok(Profile::Grok),
        _ => Err(UNSUPPORTED),
    }
}

/// Planned result, not a claim that any write has occurred. Never displays
/// the existing document or an absolute path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Preview {
    pub tool: Tool,
    pub name: Option<&'static str>,
    pub outcome: Outcome,
    pub removes_file: bool,
    pub backup: bool,
}

enum Operation {
    None,
    Check(Document),
    Write(Document, Zeroizing<String>),
    Remove(Document),
}

struct Step {
    preview: Preview,
    operation: Operation,
}

impl Step {
    fn prepare(base: &Path, tool: Tool, text: &str) -> Self {
        let mut preview = Preview {
            tool,
            name: None,
            outcome: Outcome::Unchanged,
            removes_file: false,
            backup: false,
        };
        let operation = (|| -> Result<Operation> {
            let document = Document::read(base, profile(tool)?, Purpose::Standing)?;
            let name = standing::file_name(tool, document.name() == standing::OVERRIDE);
            if name != Some(document.name()) {
                return Err(UNSUPPORTED);
            }
            preview.name = name;
            let change = standing::plan(document.bytes(), text)?;
            preview.outcome = change.outcome(text);
            preview.removes_file = matches!(change, Change::Remove);
            preview.backup =
                document.bytes().is_some() && matches!(change, Change::Write(_) | Change::Remove);
            Ok(match change {
                Change::Unchanged => Operation::Check(document),
                Change::Write(next) => Operation::Write(document, Zeroizing::new(next)),
                Change::Remove => Operation::Remove(document),
                Change::Skipped(_) => Operation::None,
            })
        })()
        .unwrap_or_else(|reason| {
            preview.outcome = Outcome::Failed(reason);
            Operation::None
        });
        Self { preview, operation }
    }

    fn apply(self) -> Outcome {
        let result = match self.operation {
            Operation::None => return self.preview.outcome,
            Operation::Check(document) => document.check(),
            Operation::Write(document, next) => document.commit(Some(next.as_str()), || true),
            Operation::Remove(document) => document.commit(None, || true),
        };
        match result {
            Ok(()) => self.preview.outcome,
            Err(reason) => Outcome::Failed(reason),
        }
    }
}

/// A single-use confirmation is bound to each original file, including its
/// identity and the presence or absence of a Codex override.
pub struct Prepared {
    text: Zeroizing<String>,
    steps: [Step; 3],
}

pub fn prepare(base: &Path, text: &str) -> Result<Prepared> {
    let text = Zeroizing::new(standing::validate(text)?);
    let steps = TOOLS.map(|tool| Step::prepare(base, tool, &text));
    Ok(Prepared { text, steps })
}

impl Prepared {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn preview(&self) -> [Preview; 3] {
        self.steps.each_ref().map(|step| step.preview)
    }

    /// Supply the preference currently held by the workbench. A failure for
    /// one tool never undoes or prevents a successful independent write.
    #[must_use]
    pub fn apply(self, previous: &str) -> SaveResult {
        let outcomes = self.steps.map(Step::apply);
        standing::summarize(previous, &self.text, outcomes)
    }
}

pub struct PreparedLanguage {
    tool: Tool,
    document: Document,
    next: Zeroizing<String>,
}

/// Optional, independent follow-up for verified current-account profiles only.
/// Missing/unreadable directories, unsafe files and other users' instructions
/// must never make ordinary CLI configuration fail. An absent directory under
/// a valid trial root is the fresh-install case.
pub fn prepare_language(
    base: &Path,
    tool: Tool,
    current_account: bool,
    seeded: bool,
) -> Option<PreparedLanguage> {
    if !current_account || seeded {
        return None;
    }
    standing::language_seed_key(tool)?;
    let document = Document::read(base, profile(tool).ok()?, Purpose::Language).ok()?;
    let names = document.names().collect::<Vec<_>>();
    let next = standing::language_plan(
        tool,
        current_account,
        seeded,
        Some(&names),
        document.bytes(),
    )?;
    Some(PreparedLanguage {
        tool,
        document,
        next: Zeroizing::new(next),
    })
}

impl PreparedLanguage {
    /// Recheck the account generation under the same lock as configuration
    /// writes. The callback must not try to reacquire that lock. Save the
    /// returned device-local key only after success.
    pub fn apply(self, current_account: impl Fn() -> bool) -> Result<&'static str> {
        let key = standing::language_seed_key(self.tool).ok_or(UNSUPPORTED)?;
        if !standing::managed_language_present(self.tool, Some(self.next.as_bytes())) {
            return Err("无法确认中文回复说明的内容，请重新预览。");
        }
        self.document.commit(Some(&self.next), current_account)?;
        Ok(key)
    }
}

/// Also recognize an already present, unmodified template on older profiles.
/// A false result never clears a previously persisted seed.
pub fn managed_language_present(base: &Path, tool: Tool) -> bool {
    let Ok(kind) = profile(tool) else {
        return false;
    };
    Document::read(base, kind, Purpose::Language)
        .is_ok_and(|document| standing::managed_language_present(tool, document.bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use tempfile::tempdir;
    use xingmang_storage::profile_tx::ConfigStore;
    use xingmang_storage::tools::ensure_private;

    fn folder(base: &Path, name: &str) -> PathBuf {
        let profiles = base.join("profiles");
        ensure_private(&profiles).unwrap();
        let folder = profiles.join(name);
        ensure_private(&folder).unwrap();
        folder
    }

    fn backups(folder: &Path, name: &str) -> Vec<Vec<u8>> {
        fs::read_dir(folder.join(".previous"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(&format!("{name}.bak."))
            })
            .map(|path| fs::read(path).unwrap())
            .collect()
    }

    #[test]
    fn preview_is_read_only_even_on_a_fresh_root_and_a_cancelled_save() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        assert!(prepare(base, standing::MARKER).is_err());
        let pending = prepare(base, " 甲\r\n乙 ").unwrap();
        assert_eq!(pending.text(), "甲\n乙");
        let tools = pending.preview();
        assert_eq!(tools.map(|p| p.tool), TOOLS);
        assert_eq!(
            tools.map(|p| p.name),
            [Some("CLAUDE.md"), Some("AGENTS.md"), Some("AGENTS.md")]
        );
        assert!(
            tools
                .iter()
                .all(|p| p.outcome == Outcome::Written && !p.backup)
        );
        drop(pending);
        assert_eq!(fs::read_dir(base).unwrap().count(), 0);
        let cleared = prepare(base, "").unwrap().apply("old");
        assert!(cleared.remember);
        assert!(
            cleared
                .tools
                .iter()
                .all(|(_, result)| *result == Outcome::Unchanged)
        );
        assert_eq!(fs::read_dir(base).unwrap().count(), 0);
    }

    #[test]
    fn confirms_independent_writes_and_clears_only_marked_content() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let claude = folder(base, "claude");
        let codex = folder(base, "codex");
        let user = "\u{feff}我写的\r\n\n";
        fs::write(claude.join("CLAUDE.md"), user).unwrap();
        fs::write(codex.join(standing::AGENTS), "不应改动").unwrap();
        fs::write(codex.join(standing::OVERRIDE), "旧规则").unwrap();
        let preview = prepare(base, "保存").unwrap();
        assert_eq!(preview.preview()[1].name, Some(standing::OVERRIDE));
        assert_eq!(preview.preview().map(|p| p.backup), [true, true, false]);
        let saved = preview.apply("");
        assert!(saved.remember);
        assert!(
            saved
                .tools
                .iter()
                .all(|(_, outcome)| *outcome == Outcome::Written)
        );
        assert_eq!(
            fs::read_to_string(codex.join(standing::AGENTS)).unwrap(),
            "不应改动"
        );
        assert!(
            fs::read_to_string(codex.join(standing::OVERRIDE))
                .unwrap()
                .contains("保存")
        );
        assert_eq!(backups(&claude, "CLAUDE.md"), [user.as_bytes().to_vec()]);
        let grok = base.join("profiles/grok/AGENTS.md");
        assert!(fs::read_to_string(&grok).unwrap().contains("保存"));
        let no_op = prepare(base, "保存").unwrap().apply("保存");
        assert!(
            no_op
                .tools
                .iter()
                .all(|(_, outcome)| *outcome == Outcome::Unchanged)
        );
        assert_eq!(backups(&claude, "CLAUDE.md").len(), 1);
        let clear = prepare(base, " \r\n").unwrap();
        assert_eq!(
            clear.preview().map(|p| p.removes_file),
            [false, false, true]
        );
        let cleared = clear.apply("保存");
        assert!(cleared.remember && cleared.text.is_empty());
        assert!(
            cleared
                .tools
                .iter()
                .all(|(_, outcome)| *outcome == Outcome::Removed)
        );
        assert_eq!(fs::read_to_string(claude.join("CLAUDE.md")).unwrap(), user);
        assert_eq!(
            fs::read_to_string(codex.join(standing::OVERRIDE)).unwrap(),
            "旧规则"
        );
        assert!(!grok.exists());
        assert_eq!(backups(&claude, "CLAUDE.md").len(), 2);
        assert_eq!(backups(grok.parent().unwrap(), "AGENTS.md").len(), 1);
    }

    #[test]
    fn changed_bytes_same_bytes_with_new_identity_and_new_override_are_rejected() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let claude = folder(base, "claude").join("CLAUDE.md");
        let codex = folder(base, "codex");
        let grok = folder(base, "grok").join(standing::AGENTS);
        fs::write(&claude, "first").unwrap();
        fs::write(&grok, "copy").unwrap();
        let pending = prepare(base, "新说明").unwrap();
        fs::write(&claude, "edited").unwrap();
        fs::write(codex.join(standing::OVERRIDE), "new").unwrap();
        fs::rename(&grok, grok.with_extension("old")).unwrap();
        fs::write(&grok, "copy").unwrap();
        let saved = pending.apply("旧说明");
        assert!(!saved.remember);
        assert_eq!(saved.text, "旧说明");
        assert!(
            saved
                .tools
                .iter()
                .all(|(_, outcome)| matches!(outcome, Outcome::Failed(_)))
        );
        assert_eq!(fs::read_to_string(claude).unwrap(), "edited");
        assert_eq!(fs::read_to_string(grok).unwrap(), "copy");
        assert_eq!(
            fs::read_to_string(codex.join(standing::OVERRIDE)).unwrap(),
            "new"
        );
        assert!(!codex.join(standing::AGENTS).exists());
    }

    #[test]
    fn unchanged_confirmations_are_checked_and_partial_failure_is_reported() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let claude = folder(base, "claude").join("CLAUDE.md");
        let codex = folder(base, "codex").join(standing::AGENTS);
        fs::write(&claude, [0xd6, 0xd0, 0xce, 0xc4]).unwrap();
        fs::write(&codex, format!("{}（开始）", standing::MARKER)).unwrap();
        let partial = prepare(base, "新说明").unwrap().apply("旧说明");
        assert!(partial.remember);
        assert_eq!(partial.text, "新说明");
        assert_eq!(partial.tools[0].1, Outcome::Skipped(standing::NOT_UTF8));
        assert_eq!(
            partial.tools[1].1,
            Outcome::Skipped(standing::MARKER_BROKEN)
        );
        assert_eq!(partial.tools[2].1, Outcome::Written);
        let same = prepare(base, "新说明").unwrap();
        assert_eq!(same.preview()[2].outcome, Outcome::Unchanged);
        let grok = base.join("profiles/grok/AGENTS.md");
        fs::write(&grok, "changed").unwrap();
        let failed = same.apply("之前");
        assert!(!failed.remember);
        assert_eq!(failed.text, "之前");
        assert!(matches!(failed.tools[2].1, Outcome::Failed(_)));
        assert_eq!(fs::read_to_string(grok).unwrap(), "changed");
    }

    #[test]
    fn unsafe_override_and_large_or_non_regular_documents_never_redirect_writes() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let outside = base.join("unrelated.md");
        fs::write(&outside, "keep").unwrap();
        let codex = folder(base, "codex");
        fs::hard_link(&outside, codex.join(standing::OVERRIDE)).unwrap();
        fs::create_dir(folder(base, "claude").join("CLAUDE.md")).unwrap();
        let grok = folder(base, "grok").join(standing::AGENTS);
        fs::File::create(&grok)
            .unwrap()
            .set_len(standing::MAX_FILE_BYTES as u64 + 1)
            .unwrap();
        let saved = prepare(base, "新说明").unwrap().apply("旧说明");
        assert!(!saved.remember);
        assert!(
            saved
                .tools
                .iter()
                .all(|(_, result)| matches!(result, Outcome::Failed(_)))
        );
        assert!(!codex.join(standing::AGENTS).exists());
        assert_eq!(fs::read_to_string(outside).unwrap(), "keep");
        assert_eq!(
            fs::metadata(grok).unwrap().len(),
            standing::MAX_FILE_BYTES as u64 + 1
        );
    }

    #[test]
    fn instruction_backups_never_consume_the_profile_restore_slot() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let store = ConfigStore::new(base.to_owned(), Profile::Claude);
        store
            .commit(&store.snapshot().unwrap(), "{}", None)
            .unwrap();
        store
            .commit(&store.snapshot().unwrap(), "{\n}", None)
            .unwrap();
        let before = store.snapshot().unwrap();
        assert!(before.has_backup());
        for text in ["一", "二", ""] {
            let result = prepare(base, text).unwrap().apply("");
            assert!(result.remember);
            assert!(store.snapshot().unwrap() == before);
        }
        store.restore(&before).unwrap();
        assert_eq!(store.snapshot().unwrap().main(), Some("{}"));
    }

    #[test]
    fn language_is_optional_rechecks_the_account_and_respects_the_seed() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let tool = Tool::Codex;
        assert!(prepare_language(base, Tool::Claude, true, false).is_none());
        assert!(prepare_language(base, tool, false, false).is_none());
        let cancelled = prepare_language(base, tool, true, false).unwrap();
        assert!(cancelled.apply(|| false).is_err());
        assert!(!base.join("profiles").exists());
        let prepared = prepare_language(base, tool, true, false).unwrap();
        let codex = folder(base, "codex");
        fs::write(codex.join("aGeNtS.override.md"), "user").unwrap();
        assert!(prepared.apply(|| true).is_err());
        assert!(!codex.join(standing::AGENTS).exists());
        assert!(prepare_language(base, tool, true, false).is_none());
        let tool = Tool::Grok;
        let pending = prepare_language(base, tool, true, false).unwrap();
        assert_eq!(pending.apply(|| true).unwrap(), "grok:response-language");
        assert!(managed_language_present(base, tool));
        let file = base.join("profiles/grok/AGENTS.md");
        fs::remove_file(&file).unwrap();
        assert!(prepare_language(base, tool, true, true).is_none());
        assert!(!file.exists());
    }

    #[test]
    fn language_and_standing_instructions_share_one_global_document() {
        let tmp = tempdir().unwrap();
        let base = tmp.path();
        let save = prepare(base, "简短").unwrap().apply("");
        assert!(save.remember);
        let lang = prepare_language(base, Tool::Codex, true, false).unwrap();
        assert!(lang.apply(|| true).is_ok());
        assert!(managed_language_present(base, Tool::Codex));
        let clear = prepare(base, "").unwrap().apply("简短");
        assert_eq!(clear.tools[1].1, Outcome::Removed);
        assert_eq!(
            fs::read_to_string(base.join("profiles/codex/AGENTS.md")).unwrap(),
            standing::LANGUAGE
        );
    }
}
