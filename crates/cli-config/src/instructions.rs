//! Per-tool instruction edits share one preview preference. Reopen the
//! preference on conflicts; never copy a document's unmarked customer text.
use super::{
    Result,
    standing::{self, Outcome},
    standing_store::{self, Preview},
};
use std::path::Path;
use xingmang_storage::profile_tx::preferences::{Item, Preference};
use xingmang_tool_planner::Tool;
use zeroize::Zeroizing;

pub struct Editor {
    base: std::path::PathBuf,
    saved: Preference,
}
pub struct Review {
    saved: Preference,
    plan: standing_store::Prepared,
}
pub struct Results {
    pub tools: [(Tool, Outcome); 3],
    pub remembered: bool,
}
impl Editor {
    pub fn open(base: &Path) -> Result<Self> {
        let saved = Preference::capture(base, Item::Instructions)?;
        let state = Self {
            base: base.to_path_buf(),
            saved,
        };
        if standing::validate(state.text())? != state.text() {
            return Err("长期嘱咐的偏好格式有变化，已保留原文件。");
        }
        Ok(state)
    }
    pub fn text(&self) -> &str {
        self.saved.value().unwrap_or_default()
    }
    pub fn review(self, text: &str) -> Result<Review> {
        self.saved.check()?;
        Ok(Review {
            saved: self.saved,
            plan: standing_store::prepare(&self.base, text)?,
        })
    }
}
impl Review {
    pub fn preview(&self) -> [Preview; 3] {
        self.plan.preview()
    }
    pub fn clear(&self) -> bool {
        self.plan.text().is_empty()
    }
    pub fn apply(self) -> Result<Results> {
        let previous = Zeroizing::new(self.saved.value().unwrap_or_default().to_owned());
        let (summary, status) = self.saved.update(|| {
            let output = self.plan.apply(&previous);
            let updated = Zeroizing::new(output.text);
            (
                (output.tools, output.remember),
                output.remember.then_some(updated),
            )
        })?;
        Ok(Results {
            tools: summary.0,
            remembered: summary.1 && status.is_ok(),
        })
    }
}

/// Called only after a verified, account-linked CLI write, outside the profile
/// transaction. A failed optional language document cannot undo the setup.
pub(crate) fn seed_once(base: &Path, tool: Tool, current: impl Fn() -> bool) -> Result<()> {
    let slot = match tool {
        Tool::Codex => Item::CodexLanguage,
        Tool::Grok => Item::GrokLanguage,
        _ => return Ok(()),
    };
    if !current() {
        return Ok(());
    }
    let flag = Preference::capture(base, slot)?;
    if flag.value().is_some() {
        return Ok(());
    }
    let (outcome, persisted) = flag.update(|| {
        if !current() {
            return (Ok(()), None);
        }
        let id = if standing_store::managed_language_present(base, tool) {
            standing::language_seed_key(tool)
        } else if let Some(plan) = standing_store::prepare_language(base, tool, true, false) {
            match plan.apply(&current) {
                Ok(id) => Some(id),
                Err(e) => return (Err(e), None),
            }
        } else {
            None
        };
        (Ok(()), id.map(|v| Zeroizing::new(v.to_owned())))
    })?;
    outcome?;
    persisted
}
#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    #[test]
    fn workbench_preferences_are_only_updated_for_a_fresh_accepted_review() {
        let root = tempdir().unwrap();
        let open = || Editor::open(root.path()).unwrap();
        let old = open().review("stale").unwrap();
        let fresh = open().review("  只用测试数据  ").unwrap();
        assert!(open().text().is_empty());
        assert!(fresh.apply().unwrap().remembered);
        assert!(old.apply().is_err());
        assert_eq!(open().text(), "只用测试数据");
        let clear = open().review("").unwrap();
        assert!(clear.preview().iter().all(|p| p.removes_file));
        assert!(clear.apply().unwrap().remembered);
        assert!(open().text().is_empty());
    }
    #[test]
    fn language_seeding_observes_deletion_other_tools_and_inactive_sessions() {
        let root = tempdir().unwrap();
        let base = root.path();
        let codex = base.join("profiles/codex/AGENTS.md");
        let grok = base.join("profiles/grok/AGENTS.md");
        seed_once(base, Tool::Codex, || false).unwrap();
        assert!(!codex.exists());
        seed_once(base, Tool::Codex, || true).unwrap();
        assert!(standing_store::managed_language_present(base, Tool::Codex));
        std::fs::remove_file(&codex).unwrap();
        seed_once(base, Tool::Codex, || true).unwrap();
        assert!(!codex.exists());
        seed_once(base, Tool::Grok, || true).unwrap();
        assert!(grok.is_file());
        assert!(
            Editor::open(base)
                .unwrap()
                .review("一条说明")
                .unwrap()
                .apply()
                .unwrap()
                .remembered
        );
        assert!(
            std::fs::read_to_string(grok)
                .unwrap()
                .contains(standing::LANGUAGE)
        );
        assert!(
            !std::fs::read_to_string(codex)
                .unwrap()
                .contains(standing::LANGUAGE)
        );
    }
}
