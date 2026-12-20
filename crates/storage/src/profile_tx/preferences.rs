//! Fixed per-preview preferences. One guard serializes changes made by
//! different workbench instances. User documents have their own profile locks.
use super::{
    CONFLICT, Change, Guard, INVALID, Identity, Result, Version, image, read, replace,
    standing_io::directory_id, verify,
};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;
const LIMIT: usize = 8192;
#[derive(Clone, Copy)]
pub enum Item {
    Instructions,
    CodexLanguage,
    GrokLanguage,
}
impl Item {
    fn name(self) -> &'static str {
        match self {
            Self::Instructions => ".xm-standing.txt",
            Self::CodexLanguage => ".xm-codex-language",
            Self::GrokLanguage => ".xm-grok-language",
        }
    }
}
pub struct Preference {
    root: PathBuf,
    id: Identity,
    kind: Item,
    before: Option<Version>,
}
impl Preference {
    pub fn capture(root: &Path, kind: Item) -> Result<Self> {
        let id = directory_id(root)?;
        let before = read(&root.join(kind.name()))?;
        if before.as_ref().is_some_and(|v| v.data.len() > LIMIT) {
            return Err(INVALID);
        }
        let entry = Self {
            root: root.to_owned(),
            id,
            kind,
            before,
        };
        entry.check()?;
        Ok(entry)
    }
    pub fn value(&self) -> Option<&str> {
        self.before
            .as_ref()
            .and_then(|f| std::str::from_utf8(&f.data).ok())
    }
    pub fn check(&self) -> Result<()> {
        if directory_id(&self.root)? != self.id {
            return Err(CONFLICT);
        }
        verify(&self.root.join(self.kind.name()), image(&self.before))
    }
    fn write(&self, guard: &Guard, value: &str) -> Result<()> {
        if value.len() > LIMIT {
            return Err(INVALID);
        }
        self.check()?;
        let path = self.root.join(self.kind.name());
        let bytes = (!value.is_empty()).then_some(value.as_bytes());
        if self.before.as_ref().map(|v| v.data.as_slice()) == bytes {
            return Ok(());
        }
        let mut change = Change::prepare(0, path, image(&self.before), bytes)?;
        if let Some(stage) = &change.forward {
            verify(stage.path(), change.to)?;
        }
        guard.check()?;
        self.check()?;
        replace(&change.path, change.from, change.forward.take())?;
        guard.check()?;
        verify(&change.path, change.to)
    }
    /// Returns the outcome of the actual file operations even if the
    /// preference failed to persist. A stale preference stops the work early.
    pub fn update<T>(
        self,
        apply: impl FnOnce() -> (T, Option<Zeroizing<String>>),
    ) -> Result<(T, Result<()>)> {
        self.check()?;
        let guard =
            Guard::acquire(self.root.join(".xm-instructions.lock"), true)?.ok_or(CONFLICT)?;
        guard.check()?;
        self.check()?;
        let (result, next) = apply();
        let stored = next.map(|text| self.write(&guard, &text)).unwrap_or(Ok(()));
        Ok((result, stored))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    #[test]
    fn inspection_is_read_only_and_stale_work_never_runs() {
        let temp = tempdir().unwrap();
        let capture = || Preference::capture(temp.path(), Item::Instructions).unwrap();
        let old = capture();
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
        capture()
            .update(|| ((), Some(Zeroizing::new("上一次".into()))))
            .unwrap()
            .1
            .unwrap();
        assert!(old.update::<()>(|| panic!()).is_err());
        let entry = capture();
        assert_eq!(entry.value(), Some("上一次"));
        entry
            .update(|| ((), Some(Zeroizing::new(String::new()))))
            .unwrap()
            .1
            .unwrap();
        assert!(capture().value().is_none());
        std::fs::write(temp.path().join("unrelated"), b"unrelated").unwrap();
        std::fs::hard_link(
            temp.path().join("unrelated"),
            temp.path().join(Item::GrokLanguage.name()),
        )
        .unwrap();
        assert!(Preference::capture(temp.path(), Item::GrokLanguage).is_err());
    }
    #[test]
    fn a_failed_preference_update_does_not_hide_an_effect() {
        let temp = tempdir().unwrap();
        let capture = || Preference::capture(temp.path(), Item::CodexLanguage).unwrap();
        let (count, write) = capture()
            .update(|| (3, Some(Zeroizing::new("x".repeat(LIMIT + 1)))))
            .unwrap();
        assert_eq!(count, 3);
        assert!(write.is_err() && capture().value().is_none());
    }
}
