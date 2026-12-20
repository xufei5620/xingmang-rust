//! Process-crash recovery under the profile's existing lock. Only the prepared
//! files contain configuration bytes. The journal has no destination paths:
//! the store supplies the ordered slots, including the ones that did not change.
//! A checksum detects corruption and misbinding, not a hostile same-user writer.

use super::*;
use std::io::Write;

const LOG: &str = ".profile.pending";
const HEADER: &[u8] = b"XM-PROFILE-TX-1\n";
const SOURCE_HEADER: &[u8] = b"XM-PROFILE-TX-2\n";
const PREFIX: &str = ".xm-profile-stage-";
const NONCE: usize = 16;
const CHECKSUM: usize = 32;
const MAX_LOG: usize = 4096;
const DAMAGED: &str = "试用配置的恢复记录损坏或身份不符，已保留现场，请检查配置和备份。";
const CHANGED: &str = "中断后试用配置或暂存文件已变化，已停止自动恢复，请检查配置和备份。";
const MISSING: &str = "恢复所需的暂存文件缺失，已停止覆盖，请检查试用配置和备份。";

pub(super) fn stage_change(path: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let mut file = tempfile::Builder::new()
        .prefix(PREFIX)
        .rand_bytes(NONCE)
        .tempfile_in(local::parent(path).map_err(storage)?)
        .map_err(|e| storage(e.into()))?;
    file.write_all(bytes)
        .and_then(|()| file.as_file().sync_all())
        .map_err(|e| storage(e.into()))?;
    Ok(file)
}

fn log_path(store: &ConfigStore) -> PathBuf {
    store.folder().join(HISTORY).join(LOG)
}

fn sync_parent(path: &Path) {
    // Match install's best-effort directory durability on supported filesystems.
    #[cfg(unix)]
    if let Ok(parent) = local::parent(path) {
        let _ = File::open(parent).and_then(|dir| dir.sync_all());
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[derive(Copy, Clone, PartialEq, Eq)]
struct Stamp {
    id: Identity,
    hash: [u8; CHECKSUM],
}

fn stamp(value: Image<'_>) -> Option<Stamp> {
    value.map(|(id, bytes)| Stamp {
        id,
        hash: Sha256::digest(bytes).into(),
    })
}

fn write_id(out: &mut Vec<u8>, id: Identity) {
    out.extend(id.0.to_le_bytes());
    out.extend(id.1.to_le_bytes());
}

fn write_stamp(out: &mut Vec<u8>, value: Image<'_>) {
    if let Some(tag) = stamp(value) {
        out.push(1);
        write_id(out, tag.id);
        out.extend(tag.hash);
    } else {
        out.push(0);
    }
}

fn take<const N: usize>(input: &mut &[u8]) -> Result<[u8; N]> {
    let (bytes, rest) = input.split_first_chunk::<N>().ok_or(DAMAGED)?;
    *input = rest;
    Ok(*bytes)
}

fn read_id(input: &mut &[u8]) -> Result<Identity> {
    Ok((
        u64::from_le_bytes(take(input)?),
        u64::from_le_bytes(take(input)?),
    ))
}

fn read_stamp(input: &mut &[u8]) -> Result<Option<Stamp>> {
    match take::<1>(input)? {
        [0] => Ok(None),
        [1] => Ok(Some(Stamp {
            id: read_id(input)?,
            hash: take(input)?,
        })),
        _ => Err(DAMAGED),
    }
}

fn seal(
    store: &ConfigStore,
    guard: &Guard,
    id: Identity,
    body: &[u8],
    paths: &[Option<PathBuf>; COUNT],
) -> Result<[u8; CHECKSUM]> {
    let mut hash = Sha256::new();
    hash.update(store.kind.name().as_bytes());
    for (volume, number) in [local::identity(&guard.file).map_err(storage)?, id] {
        hash.update(volume.to_le_bytes());
        hash.update(number.to_le_bytes());
    }
    for (index, path) in paths.iter().enumerate() {
        if let Some(path) = path {
            hash.update((index as u64).to_le_bytes());
            let relative = path.strip_prefix(store.folder()).map_err(|_| INVALID)?;
            hash.update(relative.as_os_str().as_encoded_bytes());
            hash.update([0]);
        }
    }
    hash.update(body);
    Ok(hash.finalize().into())
}

fn write_stage(
    out: &mut Vec<u8>,
    path: &Path,
    file: Option<&NamedTempFile>,
    data: &[u8],
    forward: Option<Identity>,
) -> Result<()> {
    let file = file.ok_or(MISSING)?;
    let id = local::identity(file.as_file()).map_err(storage)?;
    let suffix = file
        .path()
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|name| name.strip_prefix(PREFIX))
        .ok_or(INVALID)?;
    if file.path().parent() != path.parent()
        || suffix.len() != NONCE
        || !suffix.bytes().all(|c| c.is_ascii_alphanumeric())
        || forward.is_some_and(|expected| id != expected)
    {
        return Err(INVALID);
    }
    verify(file.path(), Some((id, data)))?;
    if forward.is_none() {
        write_id(out, id);
    }
    out.extend(suffix.as_bytes());
    Ok(())
}

pub(super) struct Journal {
    path: PathBuf,
    id: Identity,
    data: Zeroizing<Vec<u8>>,
}

impl Journal {
    fn load(path: PathBuf) -> Result<Self> {
        let file = local::open(&path, false).map_err(|_| DAMAGED)?;
        let id = local::identity(&file).map_err(|_| DAMAGED)?;
        let data = Zeroizing::new(local::contents(&file, MAX_LOG).map_err(|_| DAMAGED)?);
        Ok(Self { path, id, data })
    }

    fn check(&self, guard: &Guard) -> Result<()> {
        guard.check()?;
        let current = Self::load(self.path.clone())?;
        if self.id != current.id || self.data != current.data {
            return Err(DAMAGED);
        }
        Ok(())
    }

    // Ordinary errors use the caller's existing in-memory rollback semantics.
    // Dropping a Journal alone must never disarm crash recovery.
    pub(super) fn finish(self, guard: &Guard) -> Result<()> {
        writable(&self.path)?;
        self.check(guard)?;
        fs::remove_file(&self.path).map_err(|e| storage(e.into()))?;
        sync_parent(&self.path);
        Ok(())
    }
}

pub(super) fn begin(store: &ConfigStore, guard: &Guard, changes: &[Change<'_>]) -> Result<Journal> {
    guard.check()?;
    let path = log_path(store);
    // A source snapshot in either generation must participate even when
    // unchanged. With six empty source slots, emit the original v1 record.
    let legacy = store.legacy_paths();
    let extended = changes.iter().any(|change| {
        legacy.get(change.index).is_some_and(Option::is_none)
            && (change.from.is_some() || change.to.is_some())
    });
    let (header, paths) = if extended {
        (SOURCE_HEADER, store.paths())
    } else {
        (HEADER, legacy)
    };
    let mut data = Zeroizing::new(header.to_vec());
    let mut steps = changes.iter();
    for (index, target) in store.paths().into_iter().enumerate() {
        let Some(target) = target else { continue };
        let change = steps.next().ok_or(INVALID)?;
        if change.index != index || change.path != target {
            return Err(INVALID);
        }
        if paths[index].is_none() {
            continue;
        }
        write_stamp(&mut data, change.from);
        write_stamp(&mut data, change.to);
        if change.from != change.to {
            if let Some((_, bytes)) = change.from {
                write_stage(&mut data, &target, change.reverse.as_ref(), bytes, None)?;
            }
            if let Some((id, bytes)) = change.to {
                write_stage(&mut data, &target, change.forward.as_ref(), bytes, Some(id))?;
            }
        }
    }
    if steps.next().is_some() || data.len() + CHECKSUM > MAX_LOG {
        return Err(INVALID);
    }
    let mut file = NamedTempFile::new_in(local::parent(&path).map_err(storage)?)
        .map_err(|e| storage(e.into()))?;
    let id = local::identity(file.as_file()).map_err(storage)?;
    let sum = seal(store, guard, id, &data, &paths)?;
    data.extend(sum);
    file.write_all(&data)
        .and_then(|()| file.as_file().sync_all())
        .map_err(|e| storage(e.into()))?;
    sync_parent(&store.folder().join(HISTORY));
    guard.check()?;
    install(file, &path, false).map_err(storage)?;
    let journal = Journal { path, id, data };
    journal.check(guard)?;
    Ok(journal)
}

struct Prepared {
    path: PathBuf,
    tag: Stamp,
}

impl Prepared {
    fn decode(input: &mut &[u8], target: &Path, tag: Stamp) -> Result<Self> {
        let nonce = take::<NONCE>(input)?;
        if !nonce.iter().all(u8::is_ascii_alphanumeric) {
            return Err(DAMAGED);
        }
        let nonce = std::str::from_utf8(&nonce).map_err(|_| DAMAGED)?;
        let path = target.with_file_name(format!("{PREFIX}{nonce}"));
        Ok(Self { path, tag })
    }

    fn checked(&self) -> Result<Option<Version>> {
        let data = read(&self.path).map_err(|_| CHANGED)?;
        if data.is_some() {
            if stamp(image(&data)) != Some(self.tag) {
                return Err(CHANGED);
            }
            writable(&self.path)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if fs::symlink_metadata(&self.path)
                    .map_err(|_| CHANGED)?
                    .mode()
                    & 0o077
                    != 0
                {
                    return Err(CHANGED);
                }
            }
        }
        Ok(data)
    }

    fn reopen(&self) -> Result<NamedTempFile> {
        self.checked()?.ok_or(MISSING)?;
        let file = local::open(&self.path, false).map_err(|_| CHANGED)?;
        if local::identity(&file).map_err(storage)? != self.tag.id {
            return Err(CHANGED);
        }
        // Failure before a successful install must leave the inverse for retry.
        let mut path = tempfile::TempPath::try_from_path(self.path.clone()).map_err(|_| INVALID)?;
        path.disable_cleanup(true);
        Ok(NamedTempFile::from_parts(file, path))
    }
}

struct Entry {
    path: PathBuf,
    before: Option<Stamp>,
    after: Option<Stamp>,
    reverse: Option<Prepared>,
    forward: Option<Prepared>,
}

impl Entry {
    fn decode(path: PathBuf, input: &mut &[u8]) -> Result<Self> {
        let before = read_stamp(input)?;
        let after = read_stamp(input)?;
        let mut reverse = None;
        let mut forward = None;
        if before != after {
            if let Some(mut tag) = before {
                tag.id = read_id(input)?;
                reverse = Some(Prepared::decode(input, &path, tag)?);
            }
            if let Some(tag) = after {
                forward = Some(Prepared::decode(input, &path, tag)?);
            }
        }
        Ok(Self {
            path,
            before,
            after,
            reverse,
            forward,
        })
    }

    fn stages(&self) -> impl Iterator<Item = &Prepared> {
        self.reverse.iter().chain(&self.forward)
    }

    fn current(&self) -> Result<Option<Stamp>> {
        Ok(stamp(image(&read(&self.path).map_err(|_| CHANGED)?)))
    }

    fn undo(&self) -> Result<()> {
        let current = read(&self.path).map_err(|_| CHANGED)?;
        if stamp(image(&current)) != self.after {
            return Err(CHANGED);
        }
        let previous = self.reverse.as_ref().map(Prepared::reopen).transpose()?;
        replace(&self.path, image(&current), previous)?;
        sync_parent(&self.path);
        Ok(())
    }
}

fn decode(store: &ConfigStore, guard: &Guard, journal: &Journal) -> Result<Vec<Entry>> {
    let (body, checksum) = journal.data.split_last_chunk::<CHECKSUM>().ok_or(DAMAGED)?;
    let (mut input, paths) = if let Some(input) = body.strip_prefix(HEADER) {
        (input, store.legacy_paths())
    } else if store.kind.tracks_source() {
        (
            body.strip_prefix(SOURCE_HEADER).ok_or(DAMAGED)?,
            store.paths(),
        )
    } else {
        return Err(DAMAGED);
    };
    if &seal(store, guard, journal.id, body, &paths)? != checksum {
        return Err(DAMAGED);
    }
    let mut entries = Vec::new();
    let mut ids = std::collections::HashSet::new();
    let mut names = std::collections::HashSet::new();
    for (index, path) in store.paths().into_iter().enumerate() {
        let Some(path) = path else { continue };
        if paths[index].is_none() {
            // A v1 journal cannot account for any source file. Refuse a
            // mixed installation before touching a destination or stage.
            if read(&path).map_err(|_| CHANGED)?.is_some() {
                return Err(CHANGED);
            }
            continue;
        }
        let entry = Entry::decode(path, &mut input)?;
        // Every changed slot has distinct single-link originals and stages.
        if let Some(old) = entry.before
            && !ids.insert(old.id)
        {
            return Err(DAMAGED);
        }
        for file in entry.stages() {
            if !ids.insert(file.tag.id) || !names.insert(file.path.clone()) {
                return Err(DAMAGED);
            }
        }
        entries.push(entry);
    }
    if !input.is_empty() || entries.iter().all(|entry| entry.before == entry.after) {
        return Err(DAMAGED);
    }
    Ok(entries)
}

// An interrupted forward pass and an interrupted reverse pass both leave
// a prefix of changed destinations in the new state. A reverse rename has
// the original bytes but its own recorded file ID, never an arbitrary ID.
pub(super) fn recover(store: &ConfigStore, guard: Option<&Guard>) -> Result<()> {
    let path = log_path(store);
    local::parent(&path).map_err(storage)?;
    if !local::exists(&path).map_err(|_| DAMAGED)? {
        return Ok(());
    }
    let guard = guard.ok_or(DAMAGED)?;
    let journal = Journal::load(path)?;
    journal.check(guard)?;
    // A transaction prepares all private subdirectories before it creates
    // the journal. Never recreate a missing hierarchy during recovery.
    if store.available_paths(true, false).map_err(|_| CHANGED)? != store.paths() {
        return Err(CHANGED);
    }
    let entries = decode(store, guard, &journal)?;
    let mut pending = Vec::new();
    let mut final_state = Vec::new();
    let mut seen_old = false;
    let mut seen_original = false;
    for entry in &entries {
        let current = entry.current()?;
        if current == entry.before {
            if entry.before != entry.after {
                seen_old = true;
                // A deleted insertion is indistinguishable from an initial
                // absence. Only a present original proves the untouched suffix.
                seen_original |= current.is_some();
            }
        } else if !seen_original
            && entry
                .reverse
                .as_ref()
                .is_some_and(|s| Some(s.tag) == current)
        {
            seen_old = true;
        } else if current == entry.after && !seen_old {
            pending.push(entry);
        } else {
            return Err(CHANGED);
        }
        final_state.push(current);
        for file in entry.stages() {
            let _ = file.checked()?;
        }
    }

    // All-new is already committed. All-old needs only cleanup. For a mixed
    // set preflight every inverse before reverting even one destination.
    if seen_old && !pending.is_empty() {
        for entry in &pending {
            if let Some(file) = &entry.reverse
                && file.checked()?.is_none()
            {
                return Err(MISSING);
            }
            if entry.after.is_some() {
                writable(&entry.path)?;
            }
        }
        for entry in pending.into_iter().rev() {
            journal.check(guard)?;
            entry.undo()?;
        }
        for (entry, value) in entries.iter().zip(&mut final_state) {
            if entry.before != entry.after && *value == entry.after {
                *value = entry.reverse.as_ref().map(|file| file.tag);
            }
        }
    }
    for (entry, expected) in entries.iter().zip(final_state) {
        if entry.current()? != expected {
            return Err(CHANGED);
        }
    }
    for file in entries.iter().flat_map(Entry::stages) {
        let leftover = file.checked()?;
        if leftover.is_some() {
            journal.check(guard)?;
            replace(&file.path, image(&leftover), None)?;
            sync_parent(&file.path);
        }
    }
    journal.finish(guard)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "synthetic-auth-from-previous-version";

    fn profile() -> (tempfile::TempDir, ConfigStore) {
        let root = tempfile::tempdir().unwrap();
        let store = ConfigStore::new(root.path().to_path_buf(), Profile::Codex);
        (root, store)
    }

    // A second isolated store supplies valid before/after manifests via the
    // public API. These tests do not duplicate the manifest format.
    fn pair(store: &ConfigStore, next: bool) -> Snapshot {
        store
            .commit(&store.snapshot().unwrap(), "first", Some(KEY))
            .unwrap();
        store
            .commit(&store.snapshot().unwrap(), "second", Some("second-auth"))
            .unwrap();
        if next {
            store
                .commit(&store.snapshot().unwrap(), "third", Some("third-auth"))
                .unwrap();
        }
        store.snapshot().unwrap()
    }

    fn crash(store: &ConfigStore, target: &Snapshot, writes: usize, undos: usize) -> Vec<Entry> {
        let start = store.snapshot().unwrap();
        store.prepare_folders(true).unwrap();
        let previous = store.folder().join(HISTORY);
        directory(&previous, true).unwrap();
        let guard = Guard::acquire(previous.join(LOCK), true).unwrap().unwrap();
        let mut changes = Vec::new();
        for (index, path) in store
            .available_paths(true, true)
            .unwrap()
            .into_iter()
            .enumerate()
        {
            if let Some(path) = path {
                changes.push(
                    Change::prepare(
                        index,
                        path,
                        image(&start.files[index]),
                        target.content(index),
                    )
                    .unwrap(),
                );
            }
        }
        let journal = begin(store, &guard, &changes).unwrap();
        assert!(
            !journal
                .data
                .windows(KEY.len())
                .any(|slice| slice == KEY.as_bytes())
        );
        let entries = decode(store, &guard, &journal).unwrap();
        for step in changes.iter_mut().filter(|s| s.from != s.to).take(writes) {
            replace(&step.path, step.from, step.forward.take()).unwrap();
            step.applied = true;
        }
        for step in changes.iter_mut().rev().filter(|s| s.applied).take(undos) {
            replace(&step.path, step.to, step.reverse.take()).unwrap();
        }
        // Simulate process exit without running the tempfile destructors.
        for step in &mut changes {
            for file in step.forward.iter_mut().chain(&mut step.reverse) {
                file.disable_cleanup(true);
            }
        }
        entries
    }

    fn assert_reopened(store: &ConfigStore, expected: &Snapshot, entries: &[Entry]) {
        let actual = store.snapshot().unwrap();
        for index in 0..COUNT {
            assert_eq!(actual.content(index), expected.content(index));
        }
        assert!(!log_path(store).exists());
        assert!(
            entries
                .iter()
                .flat_map(Entry::stages)
                .all(|file| !file.path.exists())
        );
        assert!(store.snapshot().unwrap() == actual);
    }

    fn switched(store: &ConfigStore, official: bool) -> Snapshot {
        store
            .commit(&store.snapshot().unwrap(), "original", Some(KEY))
            .unwrap();
        store
            .commit_source_if(
                &store.snapshot().unwrap(),
                Some("relay"),
                Some("relay-auth"),
                true,
                || true,
            )
            .unwrap();
        if official {
            let current = store.snapshot().unwrap();
            let (main, auth) = current.saved_source().unwrap();
            store
                .commit_source_if(&current, main, auth, false, || true)
                .unwrap();
        }
        store.snapshot().unwrap()
    }

    #[test]
    fn source_switch_and_restore_recover_every_boundary_in_both_directions() {
        for official in [true, false] {
            let (_reference, other) = profile();
            let target = switched(&other, official);
            for (writes, undos) in (0..=COUNT).map(|index| (index, 0)).chain([
                (COUNT, 1),
                (COUNT, SLOTS),
                (COUNT, MAIN + 1),
                (COUNT, COUNT),
            ]) {
                let (_root, store) = profile();
                let original = switched(&store, !official);
                assert!((0..COUNT).all(|i| original.content(i) != target.content(i)));
                let entries = crash(&store, &target, writes, undos);
                assert_eq!(entries.len(), COUNT);
                assert!(
                    fs::read(log_path(&store))
                        .unwrap()
                        .starts_with(SOURCE_HEADER)
                );
                let committed = writes == COUNT && undos == 0;
                let expected = if committed { &target } else { &original };
                assert_reopened(&store, expected, &entries);
                let reopened = store.snapshot().unwrap();
                assert_eq!(reopened.saved_source(), expected.saved_source());
                store.restore(&reopened).unwrap();
                let restored = store.snapshot().unwrap();
                assert_eq!(restored.group(MAIN), expected.group(OLD_MAIN));
                assert_eq!(restored.group(OLD_MAIN), expected.group(MAIN));
            }
        }
    }

    #[test]
    fn interrupted_legacy_journal_keeps_the_pre_source_path_order_and_checksum() {
        let (_reference, other) = profile();
        let target = pair(&other, true);
        let (_root, store) = profile();
        let before = pair(&store, false);
        let entries = crash(&store, &target, 4, 0);
        assert_eq!(entries.len(), 5);
        let journal = Journal::load(log_path(&store)).unwrap();
        let (body, checksum) = journal.data.split_last_chunk::<CHECKSUM>().unwrap();
        assert!(body.starts_with(b"XM-PROFILE-TX-1\n"));
        // Bind the original indices and relative names independently of
        // legacy_paths(). The file and lock IDs are machine-specific.
        let guard = Guard::acquire(store.folder().join(".previous/.profile.lock"), false)
            .unwrap()
            .unwrap();
        let mut hash = Sha256::new();
        hash.update(b"codex");
        for (volume, number) in [local::identity(&guard.file).unwrap(), journal.id] {
            hash.update(volume.to_le_bytes());
            hash.update(number.to_le_bytes());
        }
        for (slot, path) in [
            (0u64, Path::new(".previous").join("config.toml")),
            (1, Path::new(".previous").join("auth.json")),
            (5, Path::new(".previous").join("manifest")),
            (6, PathBuf::from("config.toml")),
            (7, PathBuf::from("auth.json")),
        ] {
            hash.update(slot.to_le_bytes());
            hash.update(path.as_os_str().as_encoded_bytes());
            hash.update([0]);
        }
        hash.update(body);
        let calculated: [u8; CHECKSUM] = hash.finalize().into();
        assert_eq!(&calculated, checksum);
        drop(guard);
        let unexpected = store.folder().join(SOURCE_MAIN_FILE);
        fs::write(&unexpected, b"outside legacy journal").unwrap();
        assert!(matches!(store.snapshot(), Err(CHANGED)));
        assert_eq!(
            fs::read(store.folder().join("config.toml")).unwrap(),
            b"third"
        );
        assert!(log_path(&store).exists());
        fs::remove_file(unexpected).unwrap();
        assert_reopened(&store, &before, &entries);
    }

    #[test]
    fn unchanged_saved_original_is_still_bound_to_the_journal() {
        let (_reference, other) = profile();
        let prior = switched(&other, false);
        other.commit(&prior, "new", Some("new-auth")).unwrap();
        let target = other.snapshot().unwrap();
        let (_root, store) = profile();
        let before = switched(&store, false);
        let entries = crash(&store, &target, 1, 0);
        let path = store.folder().join(SOURCE_AUTH_FILE);
        fs::write(&path, b"changed").unwrap();
        assert!(matches!(store.snapshot(), Err(CHANGED)));
        assert!(log_path(&store).exists());
        fs::write(&path, KEY).unwrap();
        assert_reopened(&store, &before, &entries);
    }

    #[test]
    fn every_save_boundary_and_interrupted_rollback_preserve_a_complete_pair() {
        let (_reference, other) = profile();
        let target = pair(&other, true);
        let count = other.legacy_paths().iter().flatten().count();
        for writes in 0..=count {
            let (_root, store) = profile();
            let original = pair(&store, false);
            let entries = crash(&store, &target, writes, 0);
            let expected = if writes == count { &target } else { &original };
            assert_reopened(&store, expected, &entries);
            store.restore(&store.snapshot().unwrap()).unwrap();
            assert_eq!(
                store.snapshot().unwrap().main(),
                expected
                    .content(OLD_MAIN)
                    .map(|bytes| std::str::from_utf8(bytes).unwrap())
            );
        }
        for undos in 1..=count {
            let (_root, store) = profile();
            let original = pair(&store, false);
            let entries = crash(&store, &target, count, undos);
            assert_reopened(&store, &original, &entries);
        }
    }

    #[test]
    fn desktop_interruption_recovers_every_boundary_across_all_eleven_slots() {
        fn desktop() -> (tempfile::TempDir, ConfigStore) {
            let root = tempfile::tempdir().unwrap();
            let store = ConfigStore::new(root.path().to_owned(), Profile::ClaudeDesktop);
            (root, store)
        }

        fn write(store: &ConfigStore, version: &str) -> Snapshot {
            let values: [String; SLOTS] = std::array::from_fn(|slot| format!("{version}-{slot}"));
            let [desktop, developer, metadata, gateway, owner] = values.each_ref();
            store
                .commit_desktop(
                    &store.snapshot().unwrap(),
                    desktop,
                    developer,
                    metadata,
                    gateway,
                    owner,
                )
                .unwrap();
            store.snapshot().unwrap()
        }

        let (_reference, other) = desktop();
        write(&other, "second");
        let target = write(&other, "third");
        for (writes, undos) in (0..=COUNT).map(|index| (index, 0)).chain([
            (COUNT, 1),
            (COUNT, SLOTS),
            (COUNT, MAIN + 1),
        ]) {
            let (_root, store) = desktop();
            write(&store, "first");
            let original = write(&store, "second");
            let entries = crash(&store, &target, writes, undos);
            assert_eq!(entries.len(), COUNT);
            let expected = if writes == COUNT && undos == 0 {
                &target
            } else {
                &original
            };
            assert_reopened(&store, expected, &entries);
        }
    }

    #[test]
    fn creates_and_deletions_preserve_empty_versus_missing() {
        let (_reference, other) = profile();
        other
            .commit(&other.snapshot().unwrap(), "", Some(KEY))
            .unwrap();
        let saved = other.snapshot().unwrap();
        other.restore(&saved).unwrap();
        let removed = other.snapshot().unwrap();
        for target in [&saved, &removed] {
            let (_root, store) = profile();
            if target.main().is_none() {
                store
                    .commit(&store.snapshot().unwrap(), "", Some(KEY))
                    .unwrap();
            }
            let initial = store.snapshot().unwrap();
            let changed = (0..COUNT)
                .filter(|&i| initial.content(i) != target.content(i))
                .count();
            let entries = crash(&store, target, changed - 1, 0);
            assert_reopened(&store, &initial, &entries);
            let entries = crash(&store, target, changed, 0);
            assert_reopened(&store, target, &entries);
        }
    }

    #[test]
    fn missing_or_changed_inverse_stops_before_any_destination_is_reverted() {
        let (_reference, other) = profile();
        let target = pair(&other, true);
        for missing in [false, true] {
            let (_root, store) = profile();
            let _ = pair(&store, false);
            let count = store.legacy_paths().iter().flatten().count();
            let entries = crash(&store, &target, count - 1, 0);
            let inverse = &entries.first().unwrap().reverse.as_ref().unwrap().path;
            if missing {
                fs::remove_file(inverse).unwrap();
            } else {
                fs::write(inverse, b"external").unwrap();
            }
            let expected = if missing { MISSING } else { CHANGED };
            assert!(matches!(store.snapshot(), Err(reason) if reason == expected));
            assert!(log_path(&store).exists());
            assert_eq!(
                fs::read(store.folder().join(store.kind.main())).unwrap(),
                b"third"
            );
        }
    }

    #[test]
    fn a_replaced_unchanged_file_blocks_even_a_write_with_the_original_snapshot() {
        let (_reference, other) = profile();
        let (_root, store) = profile();
        let original = pair(&store, false);
        let prior = pair(&other, false);
        other.commit(&prior, "third", prior.auth()).unwrap();
        let target = other.snapshot().unwrap();
        let _ = crash(&store, &target, 1, 0);
        let paths = store.paths();
        let path = paths[AUTH].as_ref().unwrap();
        install(
            stage(path, original.content(AUTH).unwrap()).unwrap(),
            path,
            true,
        )
        .unwrap();
        assert_eq!(store.commit(&original, "fourth", Some("new")), Err(CHANGED));
        assert!(log_path(&store).exists());
        assert_eq!(
            fs::read(paths[OLD_MAIN].as_ref().unwrap()).unwrap(),
            b"second"
        );
    }

    #[test]
    fn out_of_order_installs_and_hard_linked_stages_preserve_the_evidence() {
        let (_reference, other) = profile();
        let target = pair(&other, true);
        for linked in [false, true] {
            let (root, store) = profile();
            let _ = pair(&store, false);
            let entries = crash(&store, &target, 1, 0);
            let first = entries.first().unwrap();
            let last = entries.last().unwrap();
            if linked {
                fs::hard_link(
                    &first.reverse.as_ref().unwrap().path,
                    root.path().join("stage-alias"),
                )
                .unwrap();
            } else {
                // Correct bytes and file ID, but an impossible commit order.
                let next = last.forward.as_ref().unwrap().reopen().unwrap();
                install(next, &last.path, true).unwrap();
            }
            assert!(matches!(store.snapshot(), Err(CHANGED)));
            assert!(log_path(&store).exists());
            assert_eq!(fs::read(&first.path).unwrap(), b"second");
            assert!(first.reverse.as_ref().unwrap().path.exists());
        }
    }

    #[test]
    fn damaged_oversized_or_replaced_journals_are_never_consumed() {
        let (_reference, other) = profile();
        let target = pair(&other, true);
        for fault in 0..3 {
            let (_root, store) = profile();
            let _ = pair(&store, false);
            let entries = crash(&store, &target, 1, 0);
            let path = log_path(&store);
            let mut data = fs::read(&path).unwrap();
            match fault {
                0 => {
                    data[0] ^= 1;
                    fs::write(&path, &data).unwrap();
                }
                1 => fs::write(&path, vec![0; MAX_LOG + 1]).unwrap(),
                _ => drop(install(stage(&path, &data).unwrap(), &path, true).unwrap()),
            }
            assert!(matches!(store.snapshot(), Err(DAMAGED)));
            assert!(path.exists());
            assert!(
                entries
                    .first()
                    .unwrap()
                    .reverse
                    .as_ref()
                    .unwrap()
                    .path
                    .exists()
            );
        }
    }

    #[test]
    fn stage_tokens_cannot_supply_paths_and_recovery_requires_the_original_lock() {
        let (_reference, other) = profile();
        let (_root, store) = profile();
        let _ = pair(&store, false);
        let target = pair(&other, true);
        let entries = crash(&store, &target, 1, 0);
        let first = entries.first().unwrap();
        for byte in [b'/', b'\\', b':', b'.', 0, 0xff] {
            let token = [byte; NONCE];
            assert!(matches!(
                Prepared::decode(&mut token.as_slice(), &first.path, first.before.unwrap()),
                Err(DAMAGED)
            ));
        }
        let lock = store.folder().join(HISTORY).join(LOCK);
        let guard = Guard::acquire(lock.clone(), false).unwrap().unwrap();
        assert!(matches!(store.snapshot(), Err(BUSY)));
        drop(guard);
        fs::remove_file(&lock).unwrap();
        assert!(matches!(store.snapshot(), Err(DAMAGED)));
        assert!(!lock.exists());
        assert!(log_path(&store).exists());
    }
}
