//! Keep the backup byte-for-byte importable. Its small companion file is both
//! the interprocess lock and the record distinguishing our backup from a user's
//! unrelated file. Two digest slots allow interruption on either side of rename.

use super::{Result, StorageError, append, backup_path, install, local, read, stage};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8] = b"XM-CANVAS-BACKUP-1\n";
const HASH_LEN: usize = 32;
const RECORD_LEN: usize = MAGIC.len() + 2 * HASH_LEN;

pub(super) struct Backup {
    path: PathBuf,
    record: File,
}

fn current_digest(path: &Path) -> Result<Option<[u8; HASH_LEN]>> {
    if !local::exists(path)? {
        return Ok(None);
    }
    Ok(Some(Sha256::digest(read(path)?).into()))
}

impl Backup {
    pub(super) fn lock(path: &Path) -> Result<Self> {
        let path = backup_path(path);
        let marker = append(&path, ".meta");
        if !local::exists(&marker)? {
            if local::exists(&path)? {
                return Err(StorageError::BackupOccupied);
            }
            let mut initial = [0; RECORD_LEN];
            initial[..MAGIC.len()].copy_from_slice(MAGIC);
            install(stage(&marker, &initial)?, &marker, false)?;
        }
        let record = local::open(&marker, true)?;
        record.try_lock().map_err(|_| StorageError::Conflict)?;
        Ok(Self { path, record })
    }

    pub(super) fn rotate(&mut self, previous: &[u8]) -> Result<()> {
        let bytes =
            local::contents(&self.record, RECORD_LEN).map_err(|_| StorageError::BackupOccupied)?;
        let hashes = bytes
            .strip_prefix(MAGIC)
            .filter(|slots| slots.len() == 2 * HASH_LEN)
            .ok_or(StorageError::BackupOccupied)?;

        let file = stage(&self.path, previous)?;
        let current = current_digest(&self.path)?;
        // Never change the only slot matching the backup currently on disk.
        let offset = match current {
            None => 0,
            Some(hash) if hashes[..HASH_LEN] == hash => HASH_LEN,
            Some(hash) if hashes[HASH_LEN..] == hash => 0,
            Some(_) => return Err(StorageError::BackupOccupied),
        };
        self.record
            .seek(SeekFrom::Start((MAGIC.len() + offset) as u64))?;
        self.record.write_all(&Sha256::digest(previous))?;
        self.record.sync_all()?;

        if current_digest(&self.path)? != current {
            return Err(StorageError::BackupOccupied);
        }
        install(file, &self.path, current.is_some())?;
        Ok(())
    }
}
