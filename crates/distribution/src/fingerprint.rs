//! Pin an entire expanded installation including companion executables,
//! notices and resources. Re-check the tree immediately before use.
use crate::{Result, Spec, running};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use xingmang_storage::tools;

const INVALID: &str = "安装文件不完整或内容已变更，已停止启动。";
const MAX_ENTRIES: usize = 1024;
const MAX_BYTES: u64 = 1024 * 1024 * 1024;

fn collect(path: &Path, depth: u8, files: &mut Vec<PathBuf>, limit: usize) -> Result<()> {
    if depth > 24 {
        return Err(INVALID);
    }
    tools::check_directory(path)?;
    for entry in fs::read_dir(path).map_err(|_| INVALID)? {
        if files.len() >= limit {
            return Err(INVALID);
        }
        let item = entry.map_err(|_| INVALID)?;
        let kind = item.file_type().map_err(|_| INVALID)?;
        let path = item.path();
        if !kind.is_dir() && !kind.is_file() {
            return Err(INVALID);
        }
        files.push(path.clone());
        if kind.is_dir() {
            collect(&path, depth + 1, files, limit)?;
        }
    }
    Ok(())
}

pub(super) fn digest(root: &Path, cancel: &AtomicBool) -> Result<String> {
    digest_with(root, cancel, MAX_ENTRIES)
}

#[cfg(windows)]
pub(super) fn node_runtime(root: &Path, cancel: &AtomicBool) -> Result<()> {
    // Computed independently from the signed-off v24.22.1 win-x64 zip,
    // covering the relative paths and contents of the 2,387 extracted entries.
    const EXPECTED: &str = "6QizpObUOMiTOO5YIV6p2GYyl1X7p/IGijb9EDQubZU=";
    if digest_with(root, cancel, 2387)? != EXPECTED {
        return Err("Node.js 或 npm 文件和已验证的官方包不一致。");
    }
    let exe = root.join("node.exe");
    let file = tools::open_source(&exe)?;
    crate::publisher::verify_node(&exe)?;
    tools::same_file(&exe, &file)?;
    running(cancel)
}

fn digest_with(root: &Path, cancel: &AtomicBool, limit: usize) -> Result<String> {
    let mut files = Vec::new();
    collect(root, 0, &mut files, limit)?;
    files.sort_unstable();
    if files.is_empty() {
        return Err(INVALID);
    }
    let mut hash = Sha256::new();
    hash.update(b"XM-CLI-TREE-1\n");
    let mut buffer = vec![0; 128 * 1024];
    let mut total = 0u64;
    for path in files {
        running(cancel)?;
        let name = path
            .strip_prefix(root)
            .map_err(|_| INVALID)?
            .to_str()
            .ok_or(INVALID)?;
        let name = name.replace(std::path::MAIN_SEPARATOR, "/");
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        let meta = fs::symlink_metadata(&path).map_err(|_| INVALID)?;
        if meta.is_dir() {
            tools::check_directory(&path)?;
            hash.update(b"D");
            continue;
        }
        let mut file = tools::open_source(&path)?;
        hash.update(b"F");
        hash.update(meta.len().to_le_bytes());
        let mut size = 0;
        loop {
            running(cancel)?;
            let n = file.read(&mut buffer).map_err(|_| INVALID)?;
            if n == 0 {
                break;
            }
            size += n as u64;
            total += n as u64;
            if total > MAX_BYTES || size > meta.len() {
                return Err(INVALID);
            }
            hash.update(&buffer[..n]);
        }
        if size != meta.len() {
            return Err(INVALID);
        }
        tools::same_file(&path, &file)?;
    }
    Ok(STANDARD.encode(hash.finalize()))
}

pub(super) fn publisher(path: &Path, spec: &Spec) -> Result<()> {
    #[cfg(windows)]
    {
        crate::publisher::verify(path, spec.tool)
    }
    #[cfg(target_os = "macos")]
    {
        crate::mac_publisher::verify(path, spec.tool)
    }
    #[cfg(target_os = "linux")]
    {
        crate::linux_artifact::verify(path, spec)
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        let _ = (path, spec);
        Err("当前平台尚未启用可执行文件签名校验。")
    }
}

pub(super) fn verify(root: &Path, spec: &Spec, cancel: &AtomicBool) -> Result<PathBuf> {
    if digest(root, cancel)? != spec.tree {
        return Err(INVALID);
    }
    let exe = root.join(spec.entry());
    let f = tools::open_source(&exe)?;
    publisher(&exe, spec)?;
    tools::same_file(&exe, &f)?;
    running(cancel)?;
    Ok(exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binds_companion_files_names_and_empty_directories() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let hash = || digest(dir, &AtomicBool::new(false)).unwrap();
        fs::write(dir.join("entry"), b"entry").unwrap();
        fs::write(dir.join("resource"), b"bytes").unwrap();
        let original = hash();
        fs::rename(dir.join("resource"), dir.join("helper")).unwrap();
        assert_ne!(hash(), original);
        let newer = hash();
        fs::write(dir.join("helper"), b"other").unwrap();
        assert_ne!(newer, hash());
        fs::write(dir.join("helper"), b"bytes").unwrap();
        fs::create_dir(dir.join("extra")).unwrap();
        assert_ne!(newer, hash());
        fs::hard_link(dir.join("helper"), dir.join("other")).unwrap();
        assert!(digest(dir, &AtomicBool::new(false)).is_err());
    }
}
