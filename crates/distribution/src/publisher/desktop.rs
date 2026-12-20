//! Windows installers. Hold the exact file open without write/delete sharing
//! across hashing, Appx metadata checks and system signature verification.
//! This module never deploys or executes a package.
use crate::desktop_sources::{Failure, Identity, Msix, Target};
use crate::publisher::authenticode;
use sha2::{Digest, Sha256};
use std::{
    fs::OpenOptions,
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
use xingmang_storage::tools;

pub enum WindowsPayload {
    Msix(Msix),
    Google {
        subject: [String; 5],
        issuer: [String; 2],
    },
}

const BAD: Failure = Failure::InvalidSignature;

/// The caller must still bind the MSIX evidence to the target with accepts_msix,
/// or verify both Google certificate sequences and the manifest's SHA-512.
pub fn inspect_windows_package(
    target: Target,
    path: &Path,
    bytes: u64,
    cancel: &AtomicBool,
) -> Result<(WindowsPayload, [u8; 32]), Failure> {
    let kind = target.identity();
    let ext = match kind {
        Identity::CodexMsix { .. } | Identity::ClaudeMsix { .. } => "msix",
        Identity::GoogleNsis { .. } => "exe",
        _ => return Err(BAD),
    };
    if bytes == 0
        || bytes > 1500 * 1024 * 1024
        || path.extension().and_then(|e| e.to_str()) != Some(ext)
    {
        return Err(BAD);
    }
    let active = || {
        if cancel.load(Ordering::Acquire) {
            Err(Failure::Cancelled)
        } else {
            Ok(())
        }
    };
    active()?;
    let opened = tools::open_source(path).map_err(|_| BAD)?;
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| BAD)?;
    if tools::identity(&file).map_err(|_| BAD)? != tools::identity(&opened).map_err(|_| BAD)?
        || file.metadata().map_err(|_| BAD)?.len() != bytes
    {
        return Err(BAD);
    }
    let mut digest = Sha256::new();
    let mut seen = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        active()?;
        let n = file.read(&mut buffer).map_err(|_| BAD)?;
        if n == 0 {
            break;
        }
        seen += n as u64;
        if seen > bytes {
            return Err(BAD);
        }
        digest.update(&buffer[..n]);
    }
    if seen != bytes {
        return Err(BAD);
    }
    let evidence = match kind {
        Identity::GoogleNsis { .. } => {
            let signer = authenticode::verified_signer(path).ok_or(BAD)?;
            WindowsPayload::Google {
                subject: [
                    signer.cn,
                    signer.organization,
                    signer.locality,
                    signer.state,
                    signer.country,
                ],
                issuer: [signer.issuer_cn, signer.issuer_organization],
            }
        }
        Identity::ClaudeMsix { .. } | Identity::CodexMsix { .. } => {
            let manifest = crate::msix_info::read(&mut file)?;
            active()?;
            let signer = authenticode::verified_signer(path).ok_or(BAD)?;
            let canonical = authenticode::canonical(&manifest.publisher).ok_or(BAD)?;
            WindowsPayload::Msix(Msix {
                name: manifest.name,
                arch: manifest.architecture,
                version: manifest.version,
                publisher: manifest.publisher,
                appx: true,
                auth: true,
                signer: signer.cn,
                subject: signer.subject.ok_or(BAD)?,
                canonical,
            })
        }
        _ => return Err(BAD),
    };
    tools::same_file(path, &file).map_err(|_| BAD)?;
    active()?;
    Ok((evidence, digest.finalize().into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use xingmang_tool_planner::Tool;
    #[test]
    fn display_names_are_parsed_and_formatted_as_complete_distinguished_names() {
        let source = r#"CN="Anthropic, PBC", O="Anthropic, PBC", C=US"#;
        assert_eq!(authenticode::canonical(source).as_deref(), Some(source));
        for invalid in ["", "CN=one\0second", "CN"] {
            assert!(authenticode::canonical(invalid).is_none());
        }
    }

    #[test]
    fn a_partial_or_unsigned_file_is_never_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("setup.exe");
        std::fs::write(&path, b"synthetic").unwrap();
        let target = Target::new(Tool::AntigravityDesktop, "windows", "x64").unwrap();
        for bytes in [0, 8, 9, 10] {
            assert!(matches!(
                inspect_windows_package(target, &path, bytes, &AtomicBool::new(false)),
                Err(Failure::InvalidSignature)
            ));
        }
        assert!(matches!(
            inspect_windows_package(target, &path, 9, &AtomicBool::new(true)),
            Err(Failure::Cancelled)
        ));
    }
}
