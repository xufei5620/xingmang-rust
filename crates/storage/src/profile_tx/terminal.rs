//! Persistent homes for explicitly confirmed, account-bound CLI launches.
//! The caller owns the account check and renders only managed instructions.
//! The preview profile remains the source. Never import changes from a CLI.

use super::{
    BUSY, CONFLICT, COUNT, ConfigStore, Contents, Guard, HISTORY, Identity, LIMIT, MAIN, OLD_AUTH,
    OLD_GATEWAY, OLD_MAIN, OLD_METADATA, OLD_OWNER, Profile, Result, SIZE, SLOTS, Snapshot,
    SnapshotPin, digest_marker, directory, local,
    standing_io::{AGENTS, OVERRIDE, directory_id},
    storage,
};
use sha2::{Digest, Sha256};
use std::fmt::Write;
use std::path::{Path, PathBuf};

const RUN_LOCK: &str = ".terminal.lock";
const STAMP: &str = ".xm-terminal-state";
const STALE: &str = "登录或工具配置已变化，请重新确认后再启动。";
const CHANGED: &str = "预览终端的配置、说明或备份已有改动，请检查后再启动，未自动覆盖。";
const RUNNING: &str = "此账号的该工具正在运行，请先关闭已打开的预览终端。";
const UNSUPPORTED: &str = "该工具不支持预览终端。";
const BAD_DOCUMENT: &str = "预览终端的工具说明与所选工具不匹配。";

pub(super) fn parent_dir(home: &Path, kind: Profile) -> PathBuf {
    if kind == Profile::Antigravity {
        home.join(".gemini")
    } else {
        home.to_owned()
    }
}

pub(super) fn config_dir(home: &Path, kind: Profile) -> PathBuf {
    if kind == Profile::Antigravity {
        parent_dir(home, kind).join("config")
    } else {
        home.join(format!(".{}", kind.name()))
    }
}

fn documents(kind: Profile) -> [Option<&'static str>; 2] {
    match kind {
        Profile::Claude => [Some("CLAUDE.md"), None],
        Profile::Codex => [Some(AGENTS), Some(OVERRIDE)],
        Profile::Grok => [Some(AGENTS), None],
        _ => [None, None],
    }
}

// Terminal stores have no original-account slots. Use those three slots for
// instructions and the ownership stamp, inside the same rollback journal as
// config.toml and auth.json. Both Codex names must participate, even if absent.
pub(super) fn extend_paths(store: &ConfigStore, paths: &mut [Option<PathBuf>; COUNT]) {
    let folder = store.folder();
    let [document, alternate] = documents(store.kind);
    for (first, dir) in [(OLD_MAIN, folder.join(HISTORY)), (MAIN, folder)] {
        paths[first + OLD_METADATA] = document.map(|name| dir.join(name));
        paths[first + OLD_GATEWAY] = alternate.map(|name| dir.join(name));
        paths[first + OLD_OWNER] = Some(dir.join(STAMP));
    }
}

fn account_dir(realm: &str, user: u64) -> Result<String> {
    if !matches!(realm, "xm" | "legacy") || user == 0 {
        return Err(STALE);
    }
    let mut hash = Sha256::new();
    hash.update(b"XM-TERMINAL-ACCOUNT-1\0");
    hash.update(realm.as_bytes());
    hash.update([0]);
    hash.update(user.to_le_bytes());
    let mut name = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(&mut name, "{byte:02x}").expect("writing to String");
    }
    Ok(name)
}

fn check_current(current: &impl Fn() -> bool) -> Result<()> {
    if current() { Ok(()) } else { Err(STALE) }
}

fn check_pin(pin: &SnapshotPin, changed: &'static str) -> Result<()> {
    if &pin.owner.snapshot()?.pin() != pin {
        return Err(changed);
    }
    Ok(())
}

// This lock is outside HOME and independent of each short-lived profile lock.
// Keep directory identities too, including ancestors above the CLI's home.
struct Lease {
    guard: Guard,
    directories: Vec<(PathBuf, Identity)>,
}

impl Lease {
    fn acquire(
        base: &Path,
        account: &str,
        kind: Profile,
        current: &impl Fn() -> bool,
    ) -> Result<(Self, ConfigStore)> {
        let mut dirs = vec![(base.to_owned(), directory_id(base)?)];
        let mut root = base.to_owned();
        for component in ["terminals", account, kind.name()] {
            check_current(current)?;
            root.push(component);
            directory(&root, true)?;
            dirs.push((root.clone(), directory_id(&root)?));
        }
        check_current(current)?;
        let guard = Guard::acquire(root.join(RUN_LOCK), true)
            .map_err(|e| if e == BUSY { RUNNING } else { e })?
            .ok_or(RUNNING)?;
        let store = ConfigStore {
            base: root.join("home"),
            kind,
            terminal: true,
        };
        for path in [store.base.clone(), store.parent_dir(), store.folder()] {
            if dirs.last().is_some_and(|(previous, _)| previous == &path) {
                continue;
            }
            check_current(current)?;
            guard.check()?;
            directory(&path, true)?;
            let identity = directory_id(&path)?;
            dirs.push((path, identity));
        }
        let lease = Self {
            guard,
            directories: dirs,
        };
        lease.check()?;
        Ok((lease, store))
    }

    fn check(&self) -> Result<()> {
        for (index, (path, id)) in self.directories.iter().enumerate() {
            if (index != 0 && !directory(path, false)?) || directory_id(path)? != *id {
                return Err(CHANGED);
            }
        }
        self.guard.check()
    }
}

/// Hold until the child exits. No paths, identifiers or contents in diagnostics.
pub struct TerminalHome {
    lease: Lease,
    source: SnapshotPin,
    target: SnapshotPin,
}

impl TerminalHome {
    pub fn kind(&self) -> Profile {
        self.source.owner.kind
    }

    pub fn path(&self) -> &Path {
        &self.target.owner.base
    }

    /// Recheck just before spawn. The caller also checks the login generation.
    pub fn check(&self) -> Result<()> {
        self.lease.check()?;
        check_pin(&self.source, STALE)?;
        check_pin(&self.target, CHANGED)?;
        self.lease.check()
    }
}

// The stamp detects edits and accidental moves between accounts, not a
// malicious writer with the same OS privileges. It never authorizes a source.
fn stamp(kind: Profile, domain: &[u8], contents: Contents<'_>) -> String {
    digest_marker(kind, domain, "XM-TERMINAL-1\n", &contents[..OLD_OWNER])
}

fn check_previous(before: &Snapshot, domain: &[u8]) -> Result<()> {
    if before.files.iter().all(Option::is_none) {
        return Ok(());
    }
    let files = before.group(MAIN);
    if !before.has_backup()
        || files[OLD_OWNER] != Some(stamp(before.owner.kind, domain, files).as_bytes())
    {
        return Err(CHANGED);
    }
    Ok(())
}

fn planned<'a>(
    source: &'a Snapshot,
    instructions: Option<(&'static str, &'a str)>,
) -> Result<Contents<'a>> {
    let kind = source.owner.kind;
    if source.main().is_none_or(|text| text.trim().is_empty())
        || (kind == Profile::Codex && source.auth().is_none_or(|text| text.trim().is_empty()))
    {
        return Err("工具配置不完整，请重新配置后再启动。");
    }
    let mut next = [None; SLOTS];
    next[OLD_MAIN] = source.content(MAIN);
    if kind == Profile::Codex {
        next[OLD_AUTH] = source.content(MAIN + OLD_AUTH);
    }
    if let Some((name, text)) = instructions {
        let slot = documents(kind)
            .iter()
            .position(|allowed| *allowed == Some(name))
            .ok_or(BAD_DOCUMENT)?;
        if text.len() > LIMIT {
            return Err(SIZE);
        }
        if text.trim().is_empty() || text.contains('\0') {
            return Err(BAD_DOCUMENT);
        }
        next[OLD_METADATA + slot] = Some(text.as_bytes());
    }
    Ok(next)
}

/// Only call after explicit confirmation and a verified account-to-pin match.
/// No lookup of HOME, account credentials, or arbitrary source files.
pub fn prepare(
    base: &Path,
    kind: Profile,
    realm: &str,
    user: u64,
    pin: &SnapshotPin,
    instructions: Option<(&'static str, &str)>,
    current: impl Fn() -> bool,
) -> Result<TerminalHome> {
    if !matches!(
        kind,
        Profile::Claude | Profile::Codex | Profile::Grok | Profile::Antigravity
    ) {
        return Err(UNSUPPORTED);
    }
    let account = account_dir(realm, user)?;
    check_current(&current)?;
    let preview = ConfigStore::new(base.to_owned(), kind);
    if preview != pin.owner {
        return Err(STALE);
    }
    let source = preview.snapshot()?;
    let source_pin = source.pin();
    if &source_pin != pin {
        return Err(STALE);
    }
    let mut next = planned(&source, instructions)?;
    let (lease, target) = Lease::acquire(base, &account, kind, &current)?;
    let (volume, number) = local::identity(&lease.guard.file).map_err(storage)?;
    let domain = format!("XM-TERMINAL-1\n{account}\n{volume}:{number}\n");
    let before = target.snapshot()?;
    check_previous(&before, domain.as_bytes())?;
    let marker = stamp(kind, domain.as_bytes(), next);
    next[OLD_OWNER] = Some(marker.as_bytes());
    if before.group(MAIN) != next {
        target
            .transact(&before, next, |_| {
                check_current(&current)?;
                lease.check()?;
                check_pin(pin, STALE)
            })
            .map_err(|e| if e == CONFLICT { CHANGED } else { e })?;
    }
    check_current(&current)?;
    let after = target.snapshot()?;
    if after.group(MAIN) != next || !after.has_backup() {
        return Err(CHANGED);
    }
    let home = TerminalHome {
        lease,
        source: source_pin,
        target: after.pin(),
    };
    home.check()?;
    check_current(&current)?;
    Ok(home)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn save(base: &Path, kind: Profile, text: &str, auth: Option<&str>) -> SnapshotPin {
        let store = ConfigStore::new(base.to_owned(), kind);
        store
            .commit(&store.snapshot().unwrap(), text, auth)
            .unwrap();
        store.snapshot().unwrap().pin()
    }

    fn open(pin: &SnapshotPin, doc: Option<(&'static str, &str)>) -> Result<TerminalHome> {
        prepare(&pin.owner.base, pin.owner.kind, "xm", 42, pin, doc, || true)
    }

    #[test]
    fn mirrors_only_the_requested_files_and_keeps_cli_state_across_launches() {
        let root = tempdir().unwrap();
        let base = root.path();
        for (kind, file, doc) in [
            (Profile::Claude, ".claude/settings.json", Some("CLAUDE.md")),
            (Profile::Codex, ".codex/config.toml", Some(OVERRIDE)),
            (Profile::Grok, ".grok/config.toml", Some(AGENTS)),
            (Profile::Antigravity, ".gemini/config/config.json", None),
        ] {
            let auth = (kind == Profile::Codex).then_some("synthetic-auth");
            let pin = save(base, kind, "original", auth);
            let store = &pin.owner;
            fs::write(store.folder().join("unrelated"), "leave behind").unwrap();
            if kind.tracks_source() {
                store
                    .commit_source_if(&store.snapshot().unwrap(), Some("new"), auth, true, || true)
                    .unwrap();
            }
            let pin = store.snapshot().unwrap().pin();
            let instructions = doc.map(|name| (name, "managed"));
            let home = open(&pin, instructions).unwrap();
            let path = home.path().join(file);
            let dir = path.parent().unwrap();
            let expected = if kind.tracks_source() {
                "new"
            } else {
                "original"
            };
            assert_eq!(fs::read_to_string(&path).unwrap(), expected);
            assert!(!home.path().join("profiles").exists());
            assert!(!dir.join("unrelated").exists());
            assert!(!dir.join(super::super::SOURCE_MAIN_FILE).exists());
            assert_eq!(dir.join("auth.json").exists(), auth.is_some());
            if let Some(name) = doc {
                assert_eq!(fs::read(dir.join(name)).unwrap(), b"managed");
            }
            let cache = home.path().join("session");
            fs::write(&cache, "preserve").unwrap();
            let pristine = home.target.owner.snapshot().unwrap().pin();
            drop(home);
            let reopened = open(&pin, instructions).unwrap();
            assert!(reopened.target == pristine);
            assert_eq!(fs::read(cache).unwrap(), b"preserve");
            assert!(store.snapshot().unwrap().pin() == pin);
        }
    }

    #[test]
    fn per_account_and_tool_lock_releases_on_drop_and_pins_the_source() {
        let root = tempdir().unwrap();
        let base = root.path();
        let pin = save(base, Profile::Claude, "first", None);
        let home = open(&pin, None).unwrap();
        let path = home.path().to_owned();
        assert_eq!(open(&pin, None).err(), Some(RUNNING));
        for (realm, user) in [("legacy", 42), ("xm", 43)] {
            let other = prepare(base, Profile::Claude, realm, user, &pin, None, || true).unwrap();
            assert_ne!(other.path(), path);
        }
        let grok = open(&save(base, Profile::Grok, "other", None), None).unwrap();
        assert_ne!(grok.path(), path);
        home.check().unwrap();
        let next = save(base, Profile::Claude, "second", None);
        assert_eq!(home.check(), Err(STALE));
        drop(home);
        assert_eq!(open(&next, None).unwrap().path(), path);
        assert_eq!(
            fs::read(path.join(".claude/settings.json")).unwrap(),
            b"second"
        );
    }

    #[test]
    fn invalid_or_stale_confirmation_never_creates_a_terminal_directory() {
        let root = tempdir().unwrap();
        let base = root.path();
        let kind = Profile::Grok;
        let pin = save(base, kind, "first", None);
        for (realm, user) in [("other", 1), ("../xm", 2), ("xm", 0)] {
            assert!(prepare(base, kind, realm, user, &pin, None, || true).is_err());
        }
        assert!(prepare(base, kind, "xm", 42, &pin, None, || false).is_err());
        for other in [Profile::ClaudeDesktop, Profile::WorkBuddy, Profile::Codex] {
            assert!(prepare(base, other, "xm", 42, &pin, None, || true).is_err());
        }
        for name in [OVERRIDE, "../AGENTS.md", "config.toml"] {
            assert_eq!(open(&pin, Some((name, "text"))).err(), Some(BAD_DOCUMENT));
        }
        let long = "x".repeat(LIMIT + 1);
        assert_eq!(open(&pin, Some((AGENTS, &long))).err(), Some(SIZE));
        let empty = save(base, Profile::Codex, "data", Some(" "));
        assert!(open(&empty, None).is_err());
        save(base, kind, "changed", None);
        assert_eq!(open(&pin, None).err(), Some(STALE));
        assert!(!base.join("terminals").exists());
    }

    #[test]
    fn codex_pair_instructions_and_stamp_roll_back_together_on_revocation() {
        let root = tempdir().unwrap();
        let base = root.path();
        let pin = save(base, Profile::Codex, "one", Some("a1"));
        let home = open(&pin, Some((AGENTS, "old"))).unwrap();
        let target = home.target.owner.clone();
        let before = target.snapshot().unwrap();
        let main = target.folder().join("config.toml");
        drop(home);
        let pin = save(base, Profile::Codex, "two", Some("a2"));
        let revoked = prepare(
            base,
            Profile::Codex,
            "xm",
            42,
            &pin,
            Some((OVERRIDE, "new")),
            || fs::read(&main).unwrap() != b"two",
        );
        assert_eq!(revoked.err(), Some(STALE));
        let reverted = target.snapshot().unwrap();
        assert!(reverted.group(MAIN) == before.group(MAIN));
        assert!(reverted.group(OLD_MAIN) == before.group(OLD_MAIN));
        drop(open(&pin, Some((OVERRIDE, "new"))).unwrap());
        let after = target.snapshot().unwrap();
        assert_eq!(after.auth(), Some("a2"));
        assert!(after.group(OLD_MAIN) == before.group(MAIN));
        assert!(!target.folder().join(AGENTS).exists());
        assert_eq!(fs::read(target.folder().join(OVERRIDE)).unwrap(), b"new");
        drop(open(&pin, None).unwrap());
        assert!(!target.folder().join(OVERRIDE).exists());
    }

    #[test]
    fn external_changes_are_never_adopted_or_overwritten() {
        for name in ["config.toml", "auth.json", AGENTS, OVERRIDE, STAMP] {
            let root = tempdir().unwrap();
            let base = root.path();
            let pin = save(base, Profile::Codex, "one", Some("a1"));
            let home = open(&pin, Some((AGENTS, "old"))).unwrap();
            let path = home.path().join(".codex").join(name);
            fs::write(&path, "outside").unwrap();
            assert!(home.check().is_err());
            drop(home);
            let pin = save(base, Profile::Codex, "two", Some("a2"));
            assert_eq!(open(&pin, None).err(), Some(CHANGED));
            assert_eq!(fs::read(path).unwrap(), b"outside");
        }
    }

    #[test]
    fn refuses_preexisting_documents_and_linked_roots() {
        let root = tempdir().unwrap();
        let base = root.path();
        let pin = save(base, Profile::Grok, "one", None);
        let (lease, target) = Lease::acquire(
            base,
            &account_dir("xm", 42).unwrap(),
            Profile::Grok,
            &|| true,
        )
        .unwrap();
        drop(lease);
        let external = target.folder().join(AGENTS);
        fs::write(&external, "existing").unwrap();
        assert_eq!(open(&pin, None).err(), Some(CHANGED));
        assert!(!target.folder().join("config.toml").exists());
        fs::hard_link(&external, base.join("alias")).unwrap();
        assert!(open(&pin, Some((AGENTS, "new"))).is_err());
        assert_eq!(fs::read(external).unwrap(), b"existing");
        #[cfg(unix)]
        {
            let other = tempdir().unwrap();
            let pin = save(other.path(), Profile::Claude, "one", None);
            let outside = tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), other.path().join("terminals")).unwrap();
            assert!(open(&pin, None).is_err());
            assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
        }
    }
}
