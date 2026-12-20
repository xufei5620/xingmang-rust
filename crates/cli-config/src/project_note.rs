//! One-time, opt-in project instructions for a confirmed CLI launch.
//! No global preference or user-profile discovery. An unfinished reservation
//! is deliberately inconclusive, so a deleted note is never silently restored.

use crate::project::{self, Preflight, Presence};
use crate::workspace_plan::{History, Instructions};
use crate::{Result, TOOLS};
use sha2::{Digest, Sha256};
use std::fmt::Write;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use xingmang_storage::profile_tx::standing_io::{AGENTS, directory_id};
use xingmang_storage::{MAX_DIRECTORY_ENTRIES, create_markdown_checked, tools};
use xingmang_tool_planner::Tool;

type Identity = (u64, u64);
const DIRECTORY: &str = "project-instructions";
const GENERATED: &[u8] = b"XM-PROJECT-INSTRUCTIONS-1\n";
const CHANGED: &str = "项目、生成记录或账号已变化，未添加项目说明。";
const FAILED: &str = "未能添加项目说明，可以继续打开。";

// Frozen bundled-catalog/project-instructions/AGENTS.zh-CN.md, normalized to LF.
const TEMPLATE: &str = r#"# 项目说明

<!-- 这份文件是写给 AI 编程工具看的项目规矩，Claude Code、Codex 打开这个目录时都会自动读它。
     下面每一段都可以按自己项目的情况改，用不到的整段删掉即可。这份模板只在目录里原先没有任何说明文件时生成一次，之后不再改动，随你修改。 -->

## 怎么和我沟通

- 用中文回复。
- 需求不清楚时先问一句，不要自己猜着往下做。

<!-- 想换成别的语言，或者希望回答更简短 / 更详细，改这一段就行。 -->

## 动手之前

- 改代码前先说清楚打算怎么改、会动哪些文件，等我确认再写。
- 一次只做一件事，不要顺手改旁边不相关的代码。

<!-- 如果你更希望它小改动直接做、大改动才先说方案，把这一段改成对应的说法。 -->

## 不要动的地方

<!-- 把不想让 AI 碰的文件或目录列在下面，一行一个，比如密钥文件、线上配置、自动生成的产物。留空表示没有特别限制。 -->

-
-

## 提交信息

- 用一句中文说清这次改了什么、为什么改。
- 一次提交只包含一件事。

<!-- 如果项目有固定格式（例如以 feat: / fix: 开头），把示例写在这一段。 -->

## 怎么自测

<!-- 把跑测试、类型检查、构建的命令填在下面，AI 改完会照着自己验证；留空它就不会乱猜命令。 -->

- 在 Windows 的 PowerShell 里调用 npm、npx、pnpm 时，写成 npm.cmd、npx.cmd、pnpm.cmd。
-
-
"#;

fn digest(bytes: &[u8]) -> String {
    let mut name = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(&mut name, "{byte:02x}").expect("writing to String");
    }
    name
}

fn normalized(path: &Path) -> Result<PathBuf> {
    tools::check_directory(path)?;
    let path = fs::canonicalize(path).map_err(|_| CHANGED)?;
    tools::check_directory(&path)?;
    let text = path.to_str().ok_or(CHANGED)?;
    if cfg!(any(windows, target_os = "macos")) {
        Ok(PathBuf::from(text.to_lowercase()))
    } else {
        Ok(path)
    }
}

fn existing(path: &Path) -> Result<Option<Identity>> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err(CHANGED),
        Ok(_) => directory_id(path).map(Some),
    }
}

// Check names only. Mixed-case names, directories, broken links and unreadable
// entries must not be mistaken for permission to install a second document.
fn has_note(path: &Path) -> Result<bool> {
    for (index, entry) in fs::read_dir(path).map_err(|_| CHANGED)?.enumerate() {
        if index >= MAX_DIRECTORY_ENTRIES {
            return Err(CHANGED);
        }
        let name = entry.map_err(|_| CHANGED)?.file_name();
        if [AGENTS, "CLAUDE.md", "GEMINI.md"]
            .iter()
            .any(|wanted| name.eq_ignore_ascii_case(wanted))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

struct Record {
    root: PathBuf,
    slot: PathBuf,
    before: Option<Identity>,
}

impl Record {
    fn inspect(base: &Path, project: &Path) -> Result<(Self, History)> {
        let device = normalized(base)?;
        let key = normalized(project)?;
        // The marker and lock must never be placed in the selected project.
        if key.starts_with(&device) || device.starts_with(&key) {
            return Err(CHANGED);
        }
        let root = base.join(DIRECTORY);
        let slot = root.join(digest(key.to_str().ok_or(CHANGED)?.as_bytes()));
        let before = existing(&root)?;
        let history = if before.is_none() || existing(&slot)?.is_none() {
            History::NeverCreated
        } else if tools::marker(&slot)?.as_deref() == Some(GENERATED) {
            History::Created
        } else {
            History::Unknown
        };
        Ok((Self { root, slot, before }, history))
    }
}

/// Read only the device-local record. No directory or lock is created here.
pub fn history(base: &Path, project: &Path) -> History {
    Record::inspect(base, project)
        .map(|(_, history)| history)
        .unwrap_or(History::Unknown)
}

// No Debug or Clone: neither the paths nor a reusable consent token belong in
// launch summaries. The caller must discard the plan on tool/account changes.
pub struct Prepared {
    instructions: Instructions,
    target: Option<Target>,
}

struct Target {
    project: PathBuf,
    identity: Identity,
    home: PathBuf,
    home_id: Identity,
    base: PathBuf,
    base_id: Identity,
    preflight: Preflight,
    record: Record,
}

impl Target {
    fn check(&self) -> Result<()> {
        if directory_id(&self.base)? != self.base_id
            || directory_id(&self.home)? != self.home_id
            || directory_id(&self.project)? != self.identity
            || project::inspect(&self.project, &self.home).map_err(|_| CHANGED)? != self.preflight
            || has_note(&self.project)?
            || directory_id(&self.project)? != self.identity
        {
            return Err(CHANGED);
        }
        Ok(())
    }
}

/// Capture the exact picker identity and the display decision before consent.
/// A caller may fall back to Instructions::Unknown on an inspection error.
pub fn prepare(
    base: &Path,
    project: &Path,
    identity: Identity,
    home: &Path,
    tool: Tool,
) -> Result<Prepared> {
    let skip = |instructions| {
        Ok(Prepared {
            instructions,
            target: None,
        })
    };
    if !TOOLS.contains(&tool) {
        return skip(Instructions::Skipped);
    }
    let home_id = directory_id(home)?;
    if directory_id(project)? != identity {
        return Err(CHANGED);
    }
    let preflight = project::inspect(project, home).map_err(|e| e.message())?;
    if preflight.needs_confirmation() {
        return skip(Instructions::Skipped);
    }
    if preflight.instructions == Presence::Present || has_note(project)? {
        return skip(Instructions::Existing);
    }
    if preflight.instructions != Presence::Absent {
        return skip(Instructions::Unknown);
    }
    let base_id = directory_id(base)?;
    let (record, history) = Record::inspect(base, project)?;
    match history {
        History::Created => return skip(Instructions::Removed),
        History::Unknown => return skip(Instructions::Unknown),
        History::NeverCreated => {}
    }
    let target = Target {
        project: project.to_owned(),
        identity,
        home: home.to_owned(),
        home_id,
        base: base.to_owned(),
        base_id,
        preflight,
        record,
    };
    target.check()?;
    Ok(Prepared {
        instructions: Instructions::Missing,
        target: Some(target),
    })
}

impl Prepared {
    pub fn instructions(&self) -> Instructions {
        self.instructions
    }

    /// True only after publishing a new AGENTS.md. The caller can continue
    /// launching on failure. Check the same login generation at every gate.
    pub fn commit(self, consent: bool, current: impl Fn() -> bool) -> Result<bool> {
        let Some(target) = self.target.filter(|_| consent) else {
            return Ok(false);
        };
        let record = &target.record;
        if !current() {
            return Err(CHANGED);
        }
        target.check()?;
        if existing(&record.root)? != record.before || !current() {
            return Err(CHANGED);
        }
        tools::ensure_private(&record.root)?;
        let root_id = directory_id(&record.root)?;
        if record.before.is_some_and(|old| old != root_id) || !current() {
            return Err(CHANGED);
        }
        let lock = tools::Lock::acquire(&record.root)?;
        let check = || -> Result<()> {
            if !current() || directory_id(&record.root)? != root_id {
                return Err(CHANGED);
            }
            lock.check(&record.root)?;
            target.check()?;
            if existing(&record.slot)?.is_some() || !current() {
                return Err(CHANGED);
            }
            Ok(())
        };
        check()?;

        // Reserve only after the temporary document has been synced. A crash
        // between publication and the marker leaves an empty slot (Unknown).
        // Never roll back by deleting a file that may now belong to the user.
        let mut reservation = None;
        create_markdown_checked(&target.project.join(AGENTS), TEMPLATE, || {
            if check().is_err() || tools::ensure_private(&record.slot).is_err() {
                return false;
            }
            reservation = directory_id(&record.slot).ok();
            reservation.is_some()
                && matches!(tools::marker(&record.slot), Ok(None))
                && lock.check(&record.root).is_ok()
                && directory_id(&record.root) == Ok(root_id)
                && target.check().is_ok()
                && current()
        })
        .map_err(|_| FAILED)?;

        // Publication already succeeded. Failure to finalize the reservation
        // must not make the host retry or discard the new project snapshot.
        if current()
            && directory_id(&target.base) == Ok(target.base_id)
            && directory_id(&record.root) == Ok(root_id)
            && directory_id(&record.slot).ok() == reservation
            && lock.check(&record.root).is_ok()
        {
            let _ = tools::switch(&record.slot, None, GENERATED);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use tempfile::{TempDir, tempdir};

    struct Fixture {
        _temp: TempDir,
        home: PathBuf,
        base: PathBuf,
        path: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let temp = tempdir().unwrap();
            let home = temp.path().join("home");
            let path = home.join("客户的项目");
            let base = temp.path().join("device");
            // Stop the project's ancestor policy search inside the fixture.
            fs::create_dir_all(path.join(".git")).unwrap();
            fs::create_dir(&base).unwrap();
            Self {
                _temp: temp,
                base,
                home,
                path,
            }
        }

        fn plan(&self, tool: Tool) -> Prepared {
            prepare(
                &self.base,
                &self.path,
                directory_id(&self.path).unwrap(),
                &self.home,
                tool,
            )
            .unwrap()
        }

        fn slot(&self) -> PathBuf {
            Record::inspect(&self.base, &self.path).unwrap().0.slot
        }
    }

    #[test]
    fn preview_decline_and_inactive_login_do_not_create_anything() {
        let f = Fixture::new();
        let plan = f.plan(Tool::Claude);
        assert_eq!(plan.instructions(), Instructions::Missing);
        assert_eq!(history(&f.base, &f.path), History::NeverCreated);
        assert_eq!(fs::read_dir(&f.base).unwrap().count(), 0);
        assert_eq!(plan.commit(false, || panic!()), Ok(false));
        assert!(f.plan(Tool::Codex).commit(true, || false).is_err());
        assert!(!f.path.join(AGENTS).exists());
        assert_eq!(fs::read_dir(&f.base).unwrap().count(), 0);
    }

    #[test]
    fn writes_the_published_template_once_for_all_tools_and_logins() {
        assert_eq!(
            digest(TEMPLATE.as_bytes()),
            "9f62753f1e66d22e5595cab474dd6d73a1a4d996584329f5b580643844652cec"
        );
        let f = Fixture::new();
        let earlier = f.plan(Tool::Claude);
        assert_eq!(f.plan(Tool::Grok).commit(true, || true), Ok(true));
        let path = f.path.join(AGENTS);
        assert_eq!(fs::read_to_string(&path).unwrap(), TEMPLATE);
        assert_eq!(fs::read_dir(&f.path).unwrap().count(), 2);
        assert_eq!(history(&f.base, &f.path), History::Created);
        assert_eq!(f.plan(Tool::Claude).instructions(), Instructions::Existing);
        let slot = f.slot();
        let key = slot.file_name().unwrap().to_str().unwrap();
        assert_eq!(key.len(), 64);
        assert!(key.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(fs::read(slot.join("state")).unwrap(), GENERATED);

        fs::remove_file(&path).unwrap();
        let later = f.plan(Tool::Codex);
        assert_eq!(later.instructions(), Instructions::Removed);
        assert_eq!(later.commit(true, || true), Ok(false));
        assert!(earlier.commit(true, || true).is_err());
        assert!(!path.exists());

        let other = f.home.join("另一个项目");
        fs::create_dir_all(other.join(".git")).unwrap();
        assert_eq!(history(&f.base, &other), History::NeverCreated);
        let id = directory_id(&other).unwrap();
        let fresh = prepare(&f.base, &other, id, &f.home, Tool::Claude).unwrap();
        assert_eq!(fresh.commit(true, || true), Ok(true));
    }

    #[test]
    fn treats_existing_names_as_opaque_even_when_case_differs() {
        for name in [AGENTS, "aGentS.md", "CLAUDE.md", "Gemini.MD"] {
            let f = Fixture::new();
            let path = f.path.join(name);
            fs::write(&path, "客户的原文").unwrap();
            let plan = f.plan(Tool::Claude);
            assert_eq!(plan.instructions(), Instructions::Existing);
            assert_eq!(plan.commit(true, || true), Ok(false));
            assert_eq!(fs::read_to_string(&path).unwrap(), "客户的原文");
            assert_eq!(fs::read_dir(&f.path).unwrap().count(), 2);
            assert_eq!(fs::read_dir(&f.base).unwrap().count(), 0);
        }
        let f = Fixture::new();
        fs::create_dir(f.path.join("agents.md")).unwrap();
        assert_eq!(f.plan(Tool::Codex).instructions(), Instructions::Existing);
    }

    #[test]
    fn skips_sensitive_folders_and_unsupported_tools() {
        let f = Fixture::new();
        let desktop = f.home.join("Desktop");
        let config = f.home.join(".codex");
        fs::create_dir(&desktop).unwrap();
        fs::create_dir(&config).unwrap();
        for path in [&f.home, &desktop, &config] {
            let id = directory_id(path).unwrap();
            let plan = prepare(&f.base, path, id, &f.home, Tool::Codex).unwrap();
            assert_eq!(plan.instructions(), Instructions::Skipped);
            assert_eq!(plan.commit(true, || true), Ok(false));
            assert!(!path.join(AGENTS).exists());
        }
        for tool in [Tool::CodexDesktop, Tool::AntigravityCli] {
            assert_eq!(f.plan(tool).instructions(), Instructions::Skipped);
        }
        let id = directory_id(&f.path).unwrap();
        assert!(prepare(&f.path, &f.path, id, &f.home, Tool::Claude).is_err());
        assert!(prepare(&f.home, &f.path, id, &f.home, Tool::Claude).is_err());
        assert_eq!(fs::read_dir(&f.base).unwrap().count(), 0);
    }

    #[test]
    fn changed_project_and_mismatched_picker_identity_are_rejected() {
        let f = Fixture::new();
        let id = directory_id(&f.path).unwrap();
        let plan = f.plan(Tool::Codex);
        fs::rename(&f.path, f.home.join("previous")).unwrap();
        fs::create_dir_all(f.path.join(".git")).unwrap();
        assert!(prepare(&f.base, &f.path, id, &f.home, Tool::Codex).is_err());
        assert!(plan.commit(true, || true).is_err());
        let plan = f.plan(Tool::Claude);
        fs::write(f.path.join(".mcp.json"), "{}").unwrap();
        assert!(plan.commit(true, || true).is_err());
        let plan = f.plan(Tool::Grok);
        fs::write(f.path.join("claude.MD"), "later").unwrap();
        assert!(plan.commit(true, || true).is_err());
        assert!(!f.path.join(AGENTS).exists());
        assert_eq!(fs::read_dir(&f.base).unwrap().count(), 0);
    }

    #[test]
    fn rechecks_after_staging_before_publishing() {
        let f = Fixture::new();
        let plan = f.plan(Tool::Codex);
        let checked = Cell::new(false);
        let result = plan.commit(true, || {
            // The only other entry before staging is the fixture's .git.
            if fs::read_dir(&f.path).unwrap().count() > 1 && !checked.replace(true) {
                fs::write(f.path.join("GEMINI.md"), "我的说明").unwrap();
            }
            true
        });
        assert!(checked.get());
        assert!(result.is_err());
        assert!(!f.path.join(AGENTS).exists());
        assert_eq!(
            fs::read_to_string(f.path.join("GEMINI.md")).unwrap(),
            "我的说明"
        );
        assert_eq!(history(&f.base, &f.path), History::NeverCreated);

        let f = Fixture::new();
        let login = || fs::read_dir(&f.path).unwrap().count() == 1;
        assert!(f.plan(Tool::Codex).commit(true, login).is_err());
        assert_eq!(fs::read_dir(&f.path).unwrap().count(), 1);
        assert_eq!(history(&f.base, &f.path), History::NeverCreated);
    }

    #[test]
    fn damaged_interrupted_and_linked_markers_are_not_fresh_history() {
        let f = Fixture::new();
        let slot = f.slot();
        tools::ensure_private(slot.parent().unwrap()).unwrap();
        tools::ensure_private(&slot).unwrap();
        assert_eq!(history(&f.base, &f.path), History::Unknown);
        assert_eq!(f.plan(Tool::Codex).instructions(), Instructions::Unknown);
        let marker = slot.join("state");
        fs::write(&marker, "broken").unwrap();
        assert_eq!(history(&f.base, &f.path), History::Unknown);
        assert_eq!(f.plan(Tool::Codex).commit(true, || true), Ok(false));
        fs::hard_link(&marker, f.home.join("other")).unwrap();
        assert_eq!(history(&f.base, &f.path), History::Unknown);
        let id = directory_id(&f.path).unwrap();
        assert!(prepare(&f.base, &f.path, id, &f.home, Tool::Codex).is_err());
        assert_eq!(fs::read_to_string(marker).unwrap(), "broken");
        assert!(!f.path.join(AGENTS).exists());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_redirected_project_and_state_and_dangling_instruction_links() {
        use std::os::unix::fs::symlink;
        let f = Fixture::new();
        let id = directory_id(&f.path).unwrap();
        let alias = f.home.join("alias");
        symlink(&f.path, &alias).unwrap();
        assert!(prepare(&f.base, &alias, id, &f.home, Tool::Grok).is_err());
        let plan = f.plan(Tool::Grok);
        symlink(&f.home, f.base.join(DIRECTORY)).unwrap();
        assert!(plan.commit(true, || true).is_err());
        assert_eq!(history(&f.base, &f.path), History::Unknown);
        symlink(f.home.join("absent"), f.path.join("AGENTS.md")).unwrap();
        assert_eq!(f.plan(Tool::Grok).commit(true, || true), Ok(false));
        assert!(f.path.join(AGENTS).is_symlink());
        assert!(!f.home.join("absent").exists());
    }
}
