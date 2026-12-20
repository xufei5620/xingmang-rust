//! Read-only Windows inventory. Some released Antigravity builds shipped an
//! unsigned executable inside a signed NSIS package. Never use this inventory
//! (including its version) to authorize a launch, installation or replacement.
use super::{Signer, authenticode};
use crate::desktop_sources::{Identity, Target};
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{ErrorKind, Read, Seek, SeekFrom},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr,
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_VER_GET_NEUTRAL,
        GetDriveTypeW, GetFileVersionInfoExW, GetFileVersionInfoSizeExW, VFT_APP, VS_FFI_SIGNATURE,
        VS_FIXEDFILEINFO, VerQueryValueW,
    },
    System::{
        Com::CoTaskMemFree,
        SystemInformation::{IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64},
        WindowsProgramming::DRIVE_FIXED,
    },
    UI::Shell::{FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath},
};
use xingmang_storage::tools;
use xingmang_tool_planner::Tool;

type Result<T> = std::result::Result<T, &'static str>;
const PATH: &str = "Antigravity 安装位置无法访问、包含链接或已发生变化。";
const IMAGE: &str = "Antigravity 程序格式异常或与这台电脑的处理器不匹配。";
const SIGNATURE: &str = "Antigravity 的数字签名无效或发布者与 Google 不符。";
const VERSION: &str = "无法核实 Antigravity 的产品名称或版本。";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GoogleDesktopProbe {
    pub version: String,
    /// False only when the PE has no embedded certificate table. Metadata
    /// of an unsigned file is self-reported and does not prove its origin.
    pub signed: bool,
}

pub fn probe_google_desktop(arch: &str) -> Result<Option<GoogleDesktopProbe>> {
    if !matches!(arch, "x64" | "arm64") {
        return Err(IMAGE);
    }
    let target = Target::new(Tool::AntigravityDesktop, "windows", arch).ok_or(IMAGE)?;
    probe_at(
        &local_app_data()?,
        target,
        authenticode::verified_signer,
        product_version,
    )
}

fn local_app_data() -> Result<PathBuf> {
    // Ask the shell for the current user's actual folder without creating or
    // traversing it. Ignore inherited LOCALAPPDATA, PATH and registry commands.
    let mut raw = ptr::null_mut();
    // SAFETY: the Shell supplies a CoTaskMem-allocated, NUL-terminated path on
    // success. Release the output on both success and failure, per the API.
    let status = unsafe {
        SHGetKnownFolderPath(
            &FOLDERID_LocalAppData,
            KF_FLAG_DONT_VERIFY as u32,
            ptr::null_mut(),
            &mut raw,
        )
    };
    let mut result = Err(PATH);
    if status == 0 && !raw.is_null() {
        // SAFETY: read only through the first terminator of the returned path.
        unsafe {
            let mut n = 0;
            while n < 32767 && *raw.add(n) != 0 {
                n += 1;
            }
            if (1..32767).contains(&n) {
                result = Ok(PathBuf::from(OsString::from_wide(
                    std::slice::from_raw_parts(raw, n),
                )));
            }
        }
    }
    // SAFETY: raw is either null or the allocation returned by the Shell.
    unsafe { CoTaskMemFree(raw.cast()) };
    result
}

fn local_root(root: &Path) -> Result<()> {
    let mut parts = root.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Err(PATH);
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return Err(PATH);
    };
    if parts.next() != Some(Component::RootDir) || parts.next().is_none() {
        return Err(PATH);
    }
    let drive = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: drive is the NUL-terminated root of a plain DOS drive.
    if unsafe { GetDriveTypeW(drive.as_ptr()) } != DRIVE_FIXED {
        return Err(PATH);
    }
    tools::check_directory(root).map_err(|_| PATH)
}

fn directory(path: &Path) -> Result<Option<File>> {
    let mut options = OpenOptions::new();
    options
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(PATH),
    };
    let meta = file.metadata().map_err(|_| PATH)?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(PATH);
    }
    Ok(Some(file))
}

fn probe_at(
    root: &Path,
    target: Target,
    verify: impl FnOnce(&Path) -> Option<Signer>,
    version: impl FnOnce(&Path) -> Result<String>,
) -> Result<Option<GoogleDesktopProbe>> {
    local_root(root)?;
    let programs = root.join("Programs");
    let Some(_programs) = directory(&programs)? else {
        return Ok(None);
    };
    let app = programs.join("antigravity");
    let Some(_app) = directory(&app)? else {
        return Ok(None);
    };
    let path = app.join("Antigravity.exe");
    // Keep the file open without write/delete sharing while the version and
    // trust APIs inspect it by name. Recheck the volume, file ID and link count.
    let mut file = match OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(PATH),
    };
    tools::same_file(&path, &file).map_err(|_| PATH)?;
    let bytes = file.metadata().map_err(|_| PATH)?.len();
    let signed = embedded_certificate(&mut file, bytes, target.architecture())?;
    if signed {
        let signer = verify(&path).ok_or(SIGNATURE)?;
        let Identity::GoogleNsis { subject, issuer } = target.identity() else {
            return Err(SIGNATURE);
        };
        let actual = [
            signer.cn,
            signer.organization,
            signer.locality,
            signer.state,
            signer.country,
            signer.issuer_cn,
            signer.issuer_organization,
        ];
        if !actual
            .iter()
            .zip(subject.into_iter().chain(issuer))
            .all(|(got, pinned)| got.eq_ignore_ascii_case(pinned))
        {
            return Err(SIGNATURE);
        }
    }
    let version = version(&path)?;
    tools::same_file(&path, &file).map_err(|_| PATH)?;
    Ok(Some(GoogleDesktopProbe { version, signed }))
}

/// Only an explicitly empty security directory permits unverified inventory.
/// A missing, malformed or unverifiable certificate entry must not fall back
/// to the unsigned branch because WinVerifyTrust itself returned an error.
fn embedded_certificate(file: &mut (impl Read + Seek), bytes: u64, arch: &str) -> Result<bool> {
    let expected = match arch {
        "x64" => IMAGE_FILE_MACHINE_AMD64,
        "arm64" => IMAGE_FILE_MACHINE_ARM64,
        _ => return Err(IMAGE),
    };
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos).map_err(|_| IMAGE)?;
    let offset = u64::from(u32::from_le_bytes(dos[60..64].try_into().unwrap()));
    if &dos[..2] != b"MZ" || !(64..=1_048_576).contains(&offset) || bytes > 1500 * 1024 * 1024 {
        return Err(IMAGE);
    }
    // PE signature, COFF header, then PE32+ through the fifth data directory.
    let mut pe = [0u8; 176];
    file.seek(SeekFrom::Start(offset)).map_err(|_| IMAGE)?;
    file.read_exact(&mut pe).map_err(|_| IMAGE)?;
    let word = |i: usize| u16::from_le_bytes([pe[i], pe[i + 1]]);
    let dword = |i: usize| u32::from_le_bytes(pe[i..i + 4].try_into().unwrap());
    let sections = u64::from(word(6));
    let optional = u64::from(word(20));
    let dirs = u64::from(dword(132));
    let header_end = offset + 24 + optional + 40 * sections;
    if &pe[..4] != b"PE\0\0"
        || word(4) != expected
        || !(1..=96).contains(&sections)
        || word(22) & 0x2002 != 2 // executable image, not a DLL
        || word(24) != 0x20b
        || !(5..=16).contains(&dirs)
        || optional != 112 + 8 * dirs
        || header_end > bytes
    {
        return Err(IMAGE);
    }
    let start = u64::from(dword(168));
    let size = u64::from(dword(172));
    if (start, size) == (0, 0) {
        return Ok(false);
    }
    if start < header_end || !start.is_multiple_of(8) || size < 8 || start + size > bytes {
        return Err(SIGNATURE);
    }
    Ok(true)
}

/// Return a bounded view into the version block, never a slice constructed
/// from an unchecked resource pointer. Binary lengths are bytes, strings
/// use UTF-16 code units including the terminator.
fn query<'a>(block: &'a [u8], name: &str, width: usize) -> Result<&'a [u8]> {
    let key: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut value = ptr::null_mut();
    let mut count = 0;
    // SAFETY: block is the complete buffer filled by GetFileVersionInfoExW.
    // key is NUL-terminated, and the output variables live through the call.
    let ok = unsafe { VerQueryValueW(block.as_ptr().cast(), key.as_ptr(), &mut value, &mut count) };
    if ok == 0 || value.is_null() || count == 0 {
        return Err(VERSION);
    }
    let start = (value as usize)
        .checked_sub(block.as_ptr() as usize)
        .ok_or(VERSION)?;
    let count = (count as usize).checked_mul(width).ok_or(VERSION)?;
    block
        .get(start..)
        .and_then(|b| b.get(..count))
        .ok_or(VERSION)
}

fn version_string(block: &[u8], table: &str, key: &str) -> Result<String> {
    let text = query(block, &format!(r"\StringFileInfo\{table}\{key}"), 2)?;
    if !(4..=512).contains(&text.len()) || !text.ends_with(&[0, 0]) {
        return Err(VERSION);
    }
    let units = text[..text.len() - 2]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect::<Vec<_>>();
    String::from_utf16(&units).map_err(|_| VERSION)
}

fn release(info: VS_FIXEDFILEINFO) -> Result<String> {
    if info.dwSignature != VS_FFI_SIGNATURE as u32
        || info.dwFileType != VFT_APP as u32
        || (info.dwProductVersionMS == 0 && info.dwProductVersionLS == 0)
    {
        return Err(VERSION);
    }
    let major = info.dwProductVersionMS >> 16;
    let minor = info.dwProductVersionMS & 0xffff;
    let patch = info.dwProductVersionLS >> 16;
    let build = info.dwProductVersionLS & 0xffff;
    if build == 0 {
        Ok(format!("{major}.{minor}.{patch}"))
    } else {
        Ok(format!("{major}.{minor}.{patch}.{build}"))
    }
}

fn product_version(path: &Path) -> Result<String> {
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let flags = FILE_VER_GET_NEUTRAL;
    let mut unused = 0;
    // SAFETY: name is an absolute, validated, NUL-terminated file name. Read
    // neutral resources from the image itself, without loading executable code.
    let size = unsafe { GetFileVersionInfoSizeExW(flags, name.as_ptr(), &mut unused) };
    if !(size_of::<VS_FIXEDFILEINFO>() as u32..=1_048_576).contains(&size) {
        return Err(VERSION);
    }
    let mut block = vec![0u8; size as usize];
    // SAFETY: the byte capacity passed to Windows matches the owned buffer.
    let ok =
        unsafe { GetFileVersionInfoExW(flags, name.as_ptr(), 0, size, block.as_mut_ptr().cast()) };
    if ok == 0 {
        return Err(VERSION);
    }
    let fixed = query(&block, r"\", 1)?;
    if fixed.len() != size_of::<VS_FIXEDFILEINFO>() {
        return Err(VERSION);
    }
    // SAFETY: length was checked; VS_FIXEDFILEINFO contains only integers.
    let info = unsafe { fixed.as_ptr().cast::<VS_FIXEDFILEINFO>().read_unaligned() };
    let translations = query(&block, r"\VarFileInfo\Translation", 1)?;
    if translations.len() > 256 || !translations.len().is_multiple_of(4) {
        return Err(VERSION);
    }
    let matched = translations.as_chunks::<4>().0.iter().any(|entry| {
        let lang = u16::from_le_bytes([entry[0], entry[1]]);
        let codepage = u16::from_le_bytes([entry[2], entry[3]]);
        let table = format!("{lang:04x}{codepage:04x}");
        matches!(
            version_string(&block, &table, "ProductName").as_deref(),
            Ok("Antigravity" | "Google Antigravity")
        ) && matches!(
            version_string(&block, &table, "CompanyName").as_deref(),
            Ok("Google" | "Google LLC")
        )
    });
    if !matched {
        return Err(VERSION);
    }
    release(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn target() -> Target {
        Target::new(Tool::AntigravityDesktop, "windows", "x64").unwrap()
    }

    #[test]
    fn release_uses_only_the_fixed_numeric_product_version_of_an_application() {
        let mut info = VS_FIXEDFILEINFO {
            dwSignature: VS_FFI_SIGNATURE as u32,
            dwFileType: VFT_APP as u32,
            dwProductVersionMS: (2 << 16) | 34,
            ..Default::default()
        };
        assert_eq!(release(info).unwrap(), "2.34.0");
        info.dwProductVersionLS = (5 << 16) | 1;
        assert_eq!(release(info).unwrap(), "2.34.5.1");
        info.dwFileType = 0;
        assert_eq!(release(info), Err(VERSION));
        info.dwFileType = VFT_APP as u32;
        info.dwSignature = 0;
        assert_eq!(release(info), Err(VERSION));
        assert_eq!(release(VS_FIXEDFILEINFO::default()), Err(VERSION));
    }

    fn image(machine: u16, certificate: (u32, u32)) -> Vec<u8> {
        let mut data = vec![0; 1024];
        data[..2].copy_from_slice(b"MZ");
        data[60..64].copy_from_slice(&128u32.to_le_bytes());
        let pe = &mut data[128..];
        pe[..4].copy_from_slice(b"PE\0\0");
        pe[4..6].copy_from_slice(&machine.to_le_bytes());
        pe[6..8].copy_from_slice(&1u16.to_le_bytes());
        pe[20..22].copy_from_slice(&240u16.to_le_bytes());
        pe[22..24].copy_from_slice(&2u16.to_le_bytes());
        pe[24..26].copy_from_slice(&0x20bu16.to_le_bytes());
        pe[132..136].copy_from_slice(&16u32.to_le_bytes());
        pe[168..172].copy_from_slice(&certificate.0.to_le_bytes());
        pe[172..176].copy_from_slice(&certificate.1.to_le_bytes());
        data
    }

    fn google() -> Signer {
        let Identity::GoogleNsis { subject, issuer } = target().identity() else {
            unreachable!()
        };
        Signer {
            cn: subject[0].into(),
            organization: subject[1].into(),
            locality: subject[2].into(),
            state: subject[3].into(),
            country: subject[4].into(),
            issuer_cn: issuer[0].into(),
            issuer_organization: issuer[1].into(),
            subject: None,
        }
    }

    #[test]
    fn missing_entries_are_distinct_from_abnormal_paths() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let inspect = || probe_at(root, target(), |_| panic!(), |_| panic!());
        assert_eq!(inspect(), Ok(None));
        let programs = root.join("Programs");
        fs::create_dir(&programs).unwrap();
        assert_eq!(inspect(), Ok(None));
        let app = programs.join("antigravity");
        fs::create_dir(&app).unwrap();
        assert_eq!(inspect(), Ok(None));
        let exe = app.join("Antigravity.exe");
        fs::create_dir(&exe).unwrap();
        assert_eq!(inspect(), Err(PATH));
        fs::remove_dir(&exe).unwrap();
        fs::write(&exe, image(IMAGE_FILE_MACHINE_AMD64, (0, 0))).unwrap();
        fs::hard_link(&exe, root.join("alias")).unwrap();
        assert_eq!(inspect(), Err(PATH));
    }

    #[test]
    fn unsigned_inventory_and_failed_signature_are_never_interchangeable() {
        let temp = tempfile::tempdir().unwrap();
        let app = temp.path().join("Programs").join("antigravity");
        fs::create_dir_all(&app).unwrap();
        let exe = app.join("Antigravity.exe");
        let version = |path: &Path| {
            assert_eq!(path, exe);
            Ok("2.34.0".to_owned())
        };
        fs::write(&exe, image(IMAGE_FILE_MACHINE_AMD64, (0, 0))).unwrap();
        let unsigned = probe_at(temp.path(), target(), |_| panic!(), version)
            .unwrap()
            .unwrap();
        assert!(!unsigned.signed);
        assert_eq!(unsigned.version, "2.34.0");
        assert_eq!(
            probe_at(temp.path(), target(), |_| panic!(), |_| Err(VERSION)),
            Err(VERSION)
        );
        fs::write(&exe, image(IMAGE_FILE_MACHINE_AMD64, (768, 256))).unwrap();
        for bad in [
            None,
            Some(Signer {
                issuer_cn: "wrong".into(),
                ..google()
            }),
            Some(Signer {
                locality: "wrong".into(),
                ..google()
            }),
        ] {
            assert_eq!(
                probe_at(temp.path(), target(), |_| bad, |_| panic!()),
                Err(SIGNATURE)
            );
        }
        let signed = probe_at(temp.path(), target(), |_| Some(google()), version)
            .unwrap()
            .unwrap();
        assert!(signed.signed);
    }

    #[test]
    fn rejects_bad_architecture_headers_and_partial_certificate_entries() {
        let amd = IMAGE_FILE_MACHINE_AMD64;
        let arm = IMAGE_FILE_MACHINE_ARM64;
        let inspect = |data: Vec<u8>, arch| {
            let len = data.len() as u64;
            embedded_certificate(&mut std::io::Cursor::new(data), len, arch)
        };
        assert_eq!(inspect(image(arm, (0, 0)), "arm64"), Ok(false));
        assert!(inspect(image(arm, (0, 0)), "x64").is_err());
        assert!(inspect(image(amd, (0, 0)), "arm64").is_err());
        assert!(inspect(vec![0; 64], "x64").is_err());
        for pair in [(0, 8), (768, 0), (769, 8), (1024, 8), (16, 8)] {
            assert!(inspect(image(amd, pair), "x64").is_err());
        }
        for at in [0, 60, 128, 134, 148, 150, 152, 260] {
            let mut data = image(amd, (0, 0));
            data[at] = 0;
            assert!(inspect(data, "x64").is_err(), "offset {at}");
        }
    }
}
