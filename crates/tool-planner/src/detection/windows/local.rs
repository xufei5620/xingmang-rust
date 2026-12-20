//! 只接受本机硬盘上的普通目录，在每层目录处停止重解析。
use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DEVICE, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
    QueryDosDeviceW,
};

use super::Evidence;

const SKIP: u32 = FILE_ATTRIBUTE_DEVICE
    | FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

// 先在本机对象命名空间查询盘符，不向映射盘或 UNC 发文件请求。
#[allow(unsafe_code)]
fn local_drive(letter: u8) -> bool {
    let name = [u16::from(letter.to_ascii_uppercase()), b':' as u16, 0];
    let mut buffer = [0_u16; 1024];
    // SAFETY: name 以 NUL 结尾。输出为栈上的独占数组，容量单位为 UTF-16 码元。
    // 两个指针仅在同步调用期间借出，失败不读取结果。
    let count = unsafe { QueryDosDeviceW(name.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) };
    if count == 0 {
        return false;
    }
    let current = buffer.split(|n| *n == 0).next().unwrap_or_default();
    String::from_utf16(current).is_ok_and(|s| local_volume(&s))
}

fn local_volume(device: &str) -> bool {
    device
        .strip_prefix(r"\Device\HarddiskVolume")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn valid_part(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c))
    {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    if (lower.starts_with('.') && !matches!(lower.as_str(), ".local" | ".grok"))
        || matches!(
            lower.as_str(),
            "credentials"
                | "vault"
                | "system volume information"
                | "protect"
                | "secrets"
                | "crypto"
                | "config"
                | "onedrive"
                | "$recycle.bin"
        )
    {
        return false;
    }
    let stem = lower.split('.').next().unwrap_or_default().trim_end();
    !matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        && !["com", "lpt"].iter().any(|p| {
            stem.strip_prefix(p).is_some_and(|n| {
                n.len() == 1 && n.as_bytes()[0].is_ascii_digit() || matches!(n, "¹" | "²" | "³")
            })
        })
}

pub(super) fn valid_directory(dir: &Path) -> bool {
    let Some(raw) = dir.to_str() else {
        return false;
    };
    let raw = raw.trim_end_matches(['\\', '/']);
    let bytes = raw.as_bytes();
    if bytes.len() < 4
        || bytes.len() > 768
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !matches!(bytes[2], b'\\' | b'/')
    {
        return false;
    }
    let mut parts = raw[3..].split(['\\', '/']);
    if parts.clone().count() > 24 {
        return false;
    }
    while let Some(part) = parts.next() {
        if !valid_part(part) {
            return false;
        }
        // 隐藏目录只有两个固定的命令子目录在检测范围内。
        if part.starts_with('.') {
            return parts.next().is_some_and(|p| p.eq_ignore_ascii_case("bin"))
                && parts.next().is_none();
        }
    }
    true
}

fn check_attributes(attributes: u32) -> Result<(), Evidence> {
    if attributes & SKIP != 0 {
        return Err(Evidence::Unconfirmed);
    }
    Ok(())
}

// 只申请属性权限。禁止离线内容召回，打开重解析点本身，绝不读目标内容。
fn inspect(path: &Path, directory: bool) -> Result<File, Evidence> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT,
        )
        .open(path)
        .map_err(|e| match e.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => Evidence::NotDetected,
            _ => Evidence::Unconfirmed,
        })?;
    let meta = file.metadata().map_err(|_| Evidence::Unconfirmed)?;
    check_attributes(meta.file_attributes())?;
    if (directory && meta.is_dir()) || (!directory && meta.is_file()) {
        Ok(file)
    } else {
        Err(Evidence::NotDetected)
    }
}

pub(super) struct Directory {
    root: PathBuf,
    // 查询固定文件名时保留父目录的只读句柄，不共享改名或删除权限。
    _parents: Vec<File>,
}

impl Directory {
    pub(super) fn open(dir: &Path) -> Result<Self, Evidence> {
        if !valid_directory(dir) {
            return Err(Evidence::Unconfirmed);
        }
        let raw = dir.to_str().ok_or(Evidence::Unconfirmed)?;
        if !local_drive(raw.as_bytes()[0]) {
            return Err(Evidence::Unconfirmed);
        }
        let mut root = PathBuf::from(&raw[..3]);
        let mut parents = Vec::new();
        for name in raw[3..].trim_end_matches(['\\', '/']).split(['\\', '/']) {
            root.push(name);
            parents.push(inspect(&root, true)?);
        }
        Ok(Self {
            root,
            _parents: parents,
        })
    }

    pub(super) fn entry(&self, name: &'static str) -> Evidence {
        if !valid_part(name) {
            return Evidence::Unconfirmed;
        }
        match inspect(&self.root.join(name), false) {
            Ok(_) => Evidence::Found,
            Err(state) => state,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_alone_rejects_all_redirects_and_offline_files() {
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_DIRECTORY,
        };
        assert_eq!(check_attributes(FILE_ATTRIBUTE_ARCHIVE), Ok(()));
        for flag in [
            FILE_ATTRIBUTE_REPARSE_POINT,
            FILE_ATTRIBUTE_DEVICE,
            FILE_ATTRIBUTE_OFFLINE,
            FILE_ATTRIBUTE_RECALL_ON_OPEN,
            FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        ] {
            for base in [FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_DIRECTORY] {
                assert_eq!(check_attributes(base | flag), Err(Evidence::Unconfirmed));
            }
        }
    }

    #[test]
    fn local_device_allowlist_excludes_aliases_and_network_mapping() {
        assert!(local_volume(r"\Device\HarddiskVolume12"));
        for name in [
            r"\Device\Mup\server\share",
            r"\Device\LanmanRedirector\X:",
            r"\??\D:\apps",
            r"\Device\HarddiskVolume",
            r"\Device\HarddiskVolume3\folder",
        ] {
            assert!(!local_volume(name));
        }
    }

    #[test]
    fn only_ordinary_absolute_directories_are_eligible() {
        assert!(valid_directory(Path::new(r"D:\工具\bin")));
        assert!(valid_directory(Path::new("c:/Users/Test/.local/bin/")));
        for dir in [
            r"\\host\share",
            r"\\?\UNC\host\share",
            r"\\?\C:\bin",
            r"\\.\pipe\service",
            r"\bin",
            "C:",
            r"C:tools",
            r"C:\",
            r".\bin",
            r"C:\a\..\b",
            r"C:\a\.\b",
            r"C:\bin:secret",
            r"C:\NUL.txt",
            r"C:\COM1",
            r"C:\con .txt",
            r"C:\x. \bin",
            r"C:\Users\person\.ssh",
            r"C:\Users\person\.codex\bin",
            r"C:\Users\person\.grok",
            r"C:\Users\person\.local\bin\other",
            r"C:\a\.aws\bin",
            r"C:\Windows\System32\config",
            r"C:\a\Credentials",
            r"C:\a\*\bin",
        ] {
            assert!(!valid_directory(Path::new(dir)), "{dir}");
        }
        assert!(!valid_directory(Path::new(&format!(
            "C:/{}",
            "x/".repeat(25)
        ))));
    }
}
