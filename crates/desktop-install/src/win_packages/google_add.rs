//! First install of the official per-user Antigravity NSIS release only.
//! The queue supplies explicit consent, a fresh inventory and the exact
//! archive from download_desktop. No shell, fallback, upgrade or app launch.
use super::Tool;
use crate::desktop_windows::{self, Evidence, Nsis};
use sha2::{Digest, Sha512};
use std::{
    io::Read,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Duration,
};
use xingmang_distribution::desktop_sources::{Identity, Source, Target};

#[cfg(windows)]
pub(crate) use host::add;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum Failure {
    Unsupported,
    Cancelled,
    Busy,
    Permission,
    InvalidArchive,
    Location,
    Occupied,
    InUse,
    DiskFull,
    NotStarted,
    Pending,
    Unconfirmed,
    Unsigned,
    InstalledNeedsCleanup,
}

impl Failure {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Unsupported => "当前工具或系统架构不支持 Antigravity 首次安装。",
            Self::Cancelled => "已取消安装。",
            Self::Busy => "Antigravity 安装仍在处理中，请勿重复安装。",
            Self::Permission => "请以普通用户身份运行星芒，检查安装权限后再试。",
            Self::InvalidArchive => "无法确认 Antigravity 官方安装包的签名、摘要或版本。",
            Self::Location => "无法确认 Antigravity 的安装位置或临时目录，已停止操作。",
            Self::Occupied => "发现 Antigravity 安装目录或注册记录，已停止首次安装。",
            Self::InUse => "请先自行关闭正在运行的 Antigravity，再重新检测。",
            Self::DiskFull => "本机安装盘可用空间不足，请腾出空间后再试。",
            Self::NotStarted => "未能启动 Antigravity 安装程序，请检查安装目录和系统权限。",
            Self::Pending => "Antigravity 安装超过 15 分钟，后台仍在等待结果，请勿重复安装。",
            Self::Unconfirmed => "未能确认 Antigravity 安装成功，请重新检测，勿重复安装。",
            Self::Unsigned => {
                "安装程序已结束，Antigravity 主程序未签名，无法核实安装结果。请勿重复安装。"
            }
            Self::InstalledNeedsCleanup => "Antigravity 已安装，临时目录尚未清理。请勿重复安装。",
        }
    }
}

type Result<T> = std::result::Result<T, Failure>;
const BAD: Failure = Failure::InvalidArchive;
const MIB: u64 = 1024 * 1024;
const WAIT: Duration = Duration::from_secs(15 * 60);

struct Lease(&'static AtomicBool);

impl Lease {
    fn acquire(busy: &'static AtomicBool) -> Result<Self> {
        busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Failure::Busy)?;
        Ok(Self(busy))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn active(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(Failure::Cancelled)
    } else {
        Ok(())
    }
}

fn release(
    tool: Tool,
    arch: &str,
    downloaded: Target,
    advertised: Option<&str>,
    confirmed: &str,
    size: u64,
) -> Result<()> {
    if tool != Tool::AntigravityDesktop
        || !matches!(downloaded.identity(), Identity::GoogleNsis { .. })
        || Target::new(tool, "windows", arch) != Some(downloaded)
    {
        return Err(Failure::Unsupported);
    }
    // The installed PE's ProductVersion contains unsigned 16-bit components.
    let mut parts = confirmed.split('.');
    if !(16 * MIB..=1024 * MIB).contains(&size)
        || advertised != Some(confirmed)
        || confirmed == "0.0.0"
        || !(0..3).all(|_| {
            parts
                .next()
                .is_some_and(|s| s.len() <= 5 && s.parse::<u16>().is_ok_and(|n| n.to_string() == s))
        })
        || parts.next().is_some()
    {
        return Err(BAD);
    }
    Ok(())
}

fn verify_release_hash(
    mut file: impl Read,
    bytes: u64,
    expected: Option<&str>,
    cancel: &AtomicBool,
) -> Result<()> {
    // The feed's canonical Base64 has already been decoded to lowercase hex.
    let expected = expected.filter(|s| s.len() == 128).ok_or(BAD)?;
    let mut hash = Sha512::new();
    let mut remaining = bytes;
    let mut buf = [0_u8; 64 * 1024];
    loop {
        active(cancel)?;
        let count = file.read(&mut buf).map_err(|_| BAD)?;
        if count == 0 {
            break;
        }
        remaining = remaining.checked_sub(count as u64).ok_or(BAD)?;
        hash.update(&buf[..count]);
    }
    let actual: String = hash.finalize().iter().map(|v| format!("{v:02x}")).collect();
    if remaining != 0 || actual != expected {
        return Err(BAD);
    }
    active(cancel)
}

fn signer(
    target: Target,
    version: &str,
    subject: [String; 5],
    issuer: [String; 2],
    sha256: [u8; 32],
    expected: [u8; 32],
) -> Result<()> {
    let evidence = Evidence::Nsis(Nsis {
        auth: true,
        subject,
        issuer,
        arch: target.architecture().into(),
        version: version.into(),
    });
    if expected != sha256
        || !desktop_windows::accepts(
            target,
            target.architecture(),
            &evidence,
            Some(Source::Official),
            Some(version),
        )
    {
        return Err(BAD);
    }
    Ok(())
}

// No URL, device, alternate data stream, environment expansion or PATH
// separator. Keep room for NSIS's extraction subdirectories on legacy Win32.
fn local(path: &str) -> Result<&str> {
    if !matches!(path.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic())
        || path.encode_utf16().count() > 220
        || path[3..].split('\\').any(|name| {
            name.is_empty()
                || name.ends_with([' ', '.'])
                || name.contains(['/', ':', '"', '%', ';', '|', '<', '>', '*', '?'])
                || name.chars().any(char::is_control)
        })
    {
        return Err(Failure::Location);
    }
    Ok(path)
}

fn invocation(root: &str, path: &str) -> Result<Vec<u16>> {
    let base = format!(r"{}\XingmangRust-Tools-v1\xm-desktop-", local(root)?);
    let suffix = local(path)?
        .strip_prefix(&base)
        .and_then(|p| p.strip_suffix(r"\setup.exe"))
        .ok_or(BAD)?;
    if !(6..=32).contains(&suffix.len()) || !suffix.bytes().all(|v| v.is_ascii_alphanumeric()) {
        return Err(BAD);
    }
    // lpApplicationName is separately supplied. argv[0] has no double quote
    // or trailing separator. The only argument recognized here is uppercase /S.
    Ok([u16::from(b'"')]
        .into_iter()
        .chain(path.encode_utf16())
        .chain("\" /S\0".encode_utf16())
        .collect())
}

fn environment(
    system: &str,
    profile: &str,
    roaming: &str,
    data: &str,
    temp: &str,
) -> Result<Vec<u16>> {
    let bin = format!(r"{system}\System32");
    let mut block = Vec::new();
    for (key, value) in [
        ("APPDATA", roaming),
        ("LOCALAPPDATA", data),
        ("PATH", bin.as_str()),
        ("SYSTEMROOT", system),
        ("TEMP", temp),
        ("TMP", temp),
        ("USERPROFILE", profile),
        ("WINDIR", system),
    ] {
        block.extend(key.encode_utf16());
        block.push(u16::from(b'='));
        block.extend(local(value)?.encode_utf16());
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

fn space(bytes: u64, available: u64) -> Result<()> {
    // Google publishes compressed size only. Allow for unpacking, the final
    // application, updater cache and scratch on the same LocalAppData volume.
    let budget = bytes
        .saturating_mul(8)
        .saturating_add(512 * MIB)
        .max(2048 * MIB);
    if available < budget {
        return Err(Failure::DiskFull);
    }
    Ok(())
}

fn read_back(expected: &str, found: Option<(String, bool)>) -> Result<String> {
    match found {
        Some((v, true)) if v == expected => Ok(v),
        Some((v, false)) if v == expected => Err(Failure::Unsigned),
        _ => Err(Failure::Unconfirmed),
    }
}

fn check_process(name: &[u16]) -> Result<()> {
    let end = name.iter().position(|&c| c == 0).ok_or(Failure::Location)?;
    let expected = b"Antigravity.exe";
    if end == expected.len()
        && name[..end]
            .iter()
            .zip(expected)
            .all(|(&unit, want)| u8::try_from(unit).is_ok_and(|c| c.eq_ignore_ascii_case(want)))
    {
        return Err(Failure::InUse);
    }
    Ok(())
}

fn commit<T>(
    cancel: &AtomicBool,
    seal: impl FnOnce() -> bool,
    submit: impl FnOnce() -> Result<T>,
) -> Result<T> {
    active(cancel)?;
    if !seal() {
        return Err(Failure::Cancelled);
    }
    // Only the host's atomic seal can accept a pending cancellation. Do not
    // pass a cancellation token to the installer or stop it halfway through.
    submit()
}

// Arm the observer BEFORE submission. A launch failure joins the idle worker.
// A timeout can occur only after submission, when the worker owns the lease,
// all directory and file pins, and the only archive cleanup capability.
fn observe<T: Send + 'static>(
    submit: impl FnOnce() -> Result<T>,
    finish: fn(T) -> Result<String>,
    timeout: Duration,
) -> Result<String> {
    let (send, receive) = mpsc::channel::<T>();
    let (done, result) = mpsc::sync_channel(1);
    let worker = thread::Builder::new()
        .name("desktop-antigravity-drain".into())
        .spawn(move || {
            if let Ok(running) = receive.recv() {
                let _ = done.send(finish(running));
            }
        })
        .map_err(|_| Failure::NotStarted)?;
    let running = match submit() {
        Ok(running) => running,
        Err(error) => {
            drop(send);
            let _ = worker.join();
            return Err(error);
        }
    };
    if let Err(mpsc::SendError(running)) = send.send(running) {
        // The original thread must finish the job if the handoff failed.
        return finish(running);
    }
    match result.recv_timeout(timeout) {
        Ok(outcome) => outcome,
        Err(RecvTimeoutError::Timeout) => Err(Failure::Pending),
        Err(RecvTimeoutError::Disconnected) => Err(Failure::Unconfirmed),
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod host {
    use super::super::{hardware_arch, msix_add::standard_user};
    use super::*;
    use std::{
        fs::{self, File, OpenOptions},
        io::ErrorKind,
        os::windows::{
            fs::{MetadataExt, OpenOptionsExt},
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        path::{Path, PathBuf},
        ptr::{self, null, null_mut},
    };
    use windows_sys::{
        Win32::{
            Foundation::{
                ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_FILES,
                ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, GetLastError, INVALID_HANDLE_VALUE,
                WAIT_OBJECT_0,
            },
            Storage::FileSystem::{
                DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
                FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
                FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FileDispositionInfo,
                GetDiskFreeSpaceExW, GetDriveTypeW, SetFileInformationByHandle,
            },
            System::{
                Com::CoTaskMemFree,
                Diagnostics::ToolHelp::{
                    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                    TH32CS_SNAPPROCESS,
                },
                JobObjects::{
                    CreateJobObjectW, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
                    JobObjectBasicAccountingInformation, QueryInformationJobObject,
                },
                Registry::{
                    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_WOW64_32KEY,
                    KEY_WOW64_64KEY, REG_OPTION_OPEN_LINK, RegCloseKey, RegOpenKeyExW,
                },
                SystemInformation::GetSystemWindowsDirectoryW,
                Threading::{
                    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
                    DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
                    GetExitCodeProcess, InitializeProcThreadAttributeList,
                    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROCESS_INFORMATION, STARTUPINFOEXW,
                    UpdateProcThreadAttribute, WaitForSingleObject,
                },
                WindowsProgramming::DRIVE_FIXED,
            },
            UI::Shell::{
                FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Profile, FOLDERID_Programs,
                FOLDERID_RoamingAppData, FOLDERID_UserProgramFiles, KF_FLAG_DONT_VERIFY,
                SHGetKnownFolderPath,
            },
        },
        core::GUID,
    };
    use xingmang_distribution::{
        DesktopArchive, WindowsPayload, inspect_windows_package, probe_google_desktop,
    };
    use xingmang_storage::tools;

    const PATH: Failure = Failure::Location;
    const UNKNOWN: Failure = Failure::Unconfirmed;
    static BUSY: AtomicBool = AtomicBool::new(false);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn text(path: &Path) -> Result<&str> {
        local(path.to_str().ok_or(PATH)?)
    }

    fn known(id: &GUID) -> Result<String> {
        let mut raw = null_mut();
        // SAFETY: the shell returns a CoTaskMem-allocated NUL-terminated string.
        // Copy it while live, then release the allocation even on failure.
        unsafe {
            let hr = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut raw);
            let mut value = Err(PATH);
            if hr == 0 && !raw.is_null() {
                let mut n = 0;
                while n <= 220 && *raw.add(n) != 0 {
                    n += 1;
                }
                if (1..=220).contains(&n) {
                    value =
                        String::from_utf16(std::slice::from_raw_parts(raw, n)).map_err(|_| PATH);
                }
            }
            CoTaskMemFree(raw.cast());
            let path = value?;
            local(&path)?;
            Ok(path)
        }
    }

    fn system_root() -> Result<String> {
        let mut buf = [0_u16; 261];
        // SAFETY: Win32 receives a writable buffer with its size in UTF-16 units.
        let n = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n == 0 || n >= buf.len() {
            return Err(PATH);
        }
        let root = String::from_utf16(&buf[..n]).map_err(|_| PATH)?;
        local(&root)?;
        Ok(root)
    }

    fn free(data: &str, bytes: u64) -> Result<()> {
        let mut capacity = 0;
        // SAFETY: the path is NUL-terminated. Request caller-available bytes,
        // which include quota limits, not total free bytes on the volume.
        if unsafe {
            GetDiskFreeSpaceExW(wide(data).as_ptr(), &mut capacity, null_mut(), null_mut())
        } == 0
        {
            return Err(PATH);
        }
        space(bytes, capacity)
    }

    fn ordinary(path: &Path, file: &File) -> Result<()> {
        let info = file.metadata().map_err(|_| PATH)?;
        if !info.is_dir() || info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(PATH);
        }
        let canonical = fs::canonicalize(path).map_err(|_| PATH)?;
        let actual = canonical
            .to_str()
            .and_then(|s| s.strip_prefix(r"\\?\"))
            .ok_or(PATH)?;
        if !actual.eq_ignore_ascii_case(text(path)?) {
            return Err(PATH);
        }
        Ok(())
    }

    // A one-click installer can close another running copy. Check only
    // image names. Do not retain a list, open processes, or ask them to exit.
    fn idle() -> Result<()> {
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        // SAFETY: use only the snapshot handle returned on success. Every
        // query receives the full initialized PROCESSENTRY32W output buffer.
        unsafe {
            let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if raw == INVALID_HANDLE_VALUE {
                return Err(PATH);
            }
            let snapshot = OwnedHandle::from_raw_handle(raw);
            if Process32FirstW(snapshot.as_raw_handle(), &mut entry) == 0 {
                return Err(PATH);
            }
            loop {
                check_process(&entry.szExeFile)?;
                if Process32NextW(snapshot.as_raw_handle(), &mut entry) == 0 {
                    return if GetLastError() == ERROR_NO_MORE_FILES {
                        Ok(())
                    } else {
                        Err(PATH)
                    };
                }
            }
        }
    }

    struct Pin {
        path: PathBuf,
        file: File,
        rollback_empty: bool,
    }

    impl Drop for Pin {
        fn drop(&mut self) {
            if !self.rollback_empty || empty(&self.path).is_err() {
                return;
            }
            // Only for a directory this attempt created before launch, pinned
            // without delete sharing. The kernel refuses non-empty directories.
            // No path-based deletion, recursion or cleanup of partial installs.
            let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
            // SAFETY: the owned handle outlives this fixed-size input buffer.
            unsafe {
                SetFileInformationByHandle(
                    self.file.as_raw_handle(),
                    FileDispositionInfo,
                    ptr::from_ref(&disposition).cast(),
                    size_of_val(&disposition) as u32,
                );
            }
        }
    }

    #[derive(Default)]
    struct Pins(Vec<Pin>);

    impl Pins {
        fn hold(&mut self, path: &Path) -> Result<()> {
            self.pin(path, false)
        }

        fn pin(&mut self, path: &Path, created: bool) -> Result<()> {
            let name = text(path)?;
            // SAFETY: local() checked the ASCII drive, colon and backslash.
            if unsafe { GetDriveTypeW(wide(&name[..3]).as_ptr()) } != DRIVE_FIXED {
                return Err(PATH);
            }
            tools::check_directory(path).map_err(|_| PATH)?;
            let chain = path.ancestors().collect::<Vec<_>>();
            for dir in chain.into_iter().rev().skip(1) {
                if self.0.iter().any(|p| p.path == dir) {
                    continue;
                }
                // Pin ancestors top down without delete sharing. The final file
                // has a stronger lock that also excludes concurrent writers.
                let rollback_empty = created && dir == path;
                let extra = if rollback_empty { DELETE } else { 0 };
                let file = OpenOptions::new()
                    .access_mode(FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY | extra)
                    .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                    .open(dir)
                    .map_err(|_| PATH)?;
                ordinary(dir, &file)?;
                self.0.push(Pin {
                    path: dir.to_owned(),
                    file,
                    rollback_empty,
                });
            }
            Ok(())
        }

        fn check(&self) -> Result<()> {
            for pin in &self.0 {
                ordinary(&pin.path, &pin.file)?;
            }
            Ok(())
        }

        fn launched(&mut self) {
            for pin in &mut self.0 {
                pin.rollback_empty = false;
            }
        }
    }

    fn absent(path: &Path) -> Result<()> {
        match fs::symlink_metadata(path) {
            Ok(_) => Err(Failure::Occupied),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(_) => Err(PATH),
        }
    }

    fn empty(path: &Path) -> Result<()> {
        if fs::read_dir(path).map_err(|_| PATH)?.next().is_some() {
            return Err(Failure::Occupied);
        }
        Ok(())
    }

    fn isolated(archive: &DesktopArchive, scratch: &Path) -> Result<()> {
        let mut count = 0;
        for item in fs::read_dir(archive.directory()).map_err(|_| PATH)? {
            let path = item.map_err(|_| PATH)?.path();
            if path != archive.path() && path != scratch {
                return Err(PATH);
            }
            count += 1;
        }
        if count != 2 {
            return Err(PATH);
        }
        empty(scratch)
    }

    // Google's per-user NSIS ProductCode (Google.Antigravity, 2.34.0).
    // https://github.com/microsoft/winget-pkgs/blob/master/manifests/g/Google/Antigravity/2.34.0/Google.Antigravity.installer.yaml
    // Even a stale InstallLocation/UninstallString could select another path
    // or invoke an old uninstaller. Never read or execute either value.
    const INSTALL: &str = r"Software\121a0be4-63bd-531e-acf8-fc3924c7e984";
    const UNINSTALL: &str = concat!(
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\",
        "121a0be4-63bd-531e-acf8-fc3924c7e984"
    );

    fn registered(hive: HKEY, key: &str, view: u32) -> Result<bool> {
        let mut handle = null_mut();
        // SAFETY: callers supply predefined hives, fixed key names and explicit
        // registry views. The only opened handle is closed exactly once.
        let result = unsafe {
            RegOpenKeyExW(
                hive,
                wide(key).as_ptr(),
                REG_OPTION_OPEN_LINK,
                KEY_QUERY_VALUE | view,
                &mut handle,
            )
        };
        match result {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Ok(false),
            ERROR_SUCCESS => {
                // SAFETY: a successful open owns this non-predefined subkey.
                unsafe { RegCloseKey(handle) };
                Ok(true)
            }
            _ => Err(PATH),
        }
    }

    fn no_registration() -> Result<()> {
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for view in [KEY_WOW64_32KEY, KEY_WOW64_64KEY] {
                for key in [INSTALL, UNINSTALL] {
                    if registered(hive, key, view)? {
                        return Err(Failure::Occupied);
                    }
                }
            }
        }
        Ok(())
    }

    struct Layout {
        data: String,
        programs: PathBuf,
        app: PathBuf,
        updater: PathBuf,
        links: [PathBuf; 2],
        temp: PathBuf,
        bin: Vec<u16>,
        env: Vec<u16>,
    }

    impl Layout {
        fn prepare(archive: &DesktopArchive, pins: &mut Pins) -> Result<Self> {
            let data = known(&FOLDERID_LocalAppData)?;
            let profile = known(&FOLDERID_Profile)?;
            let roaming = known(&FOLDERID_RoamingAppData)?;
            let programs = Path::new(&data).join("Programs");
            let bin = system_root()?;
            let system32 = Path::new(&bin).join("System32");
            let temp = archive.directory().join("tmp");
            if !data.eq_ignore_ascii_case(&format!(r"{profile}\AppData\Local"))
                || !roaming.eq_ignore_ascii_case(&format!(r"{profile}\AppData\Roaming"))
                || !known(&FOLDERID_UserProgramFiles)?.eq_ignore_ascii_case(text(&programs)?)
                || archive.path().parent() != Some(archive.directory())
            {
                return Err(PATH);
            }
            invocation(&data, text(archive.path())?)?;
            pins.hold(archive.directory())?;
            pins.hold(Path::new(&roaming))?;
            pins.hold(&system32)?;
            let links = [known(&FOLDERID_Desktop)?, known(&FOLDERID_Programs)?].map(PathBuf::from);
            for dir in &links {
                if !dir.starts_with(&profile) {
                    return Err(PATH);
                }
                pins.hold(dir)?;
            }
            // The scratch directory belongs to the disposable download. A
            // sibling file, plugin or pre-existing temp directory is fatal.
            fs::create_dir(&temp).map_err(|_| PATH)?;
            pins.hold(&temp)?;
            isolated(archive, &temp)?;
            Ok(Self {
                app: programs.join("antigravity"),
                updater: Path::new(&data).join("antigravity-updater"),
                links: links.map(|dir| dir.join("Antigravity.lnk")),
                env: environment(&bin, &profile, &roaming, &data, text(&temp)?)?,
                bin: wide(text(&system32)?),
                temp,
                data,
                programs,
            })
        }

        fn vacant(&self, pins: &mut Pins) -> Result<()> {
            match fs::symlink_metadata(&self.programs) {
                Ok(_) => {
                    pins.hold(&self.programs)?;
                    absent(&self.app)?;
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(_) => return Err(PATH),
            }
            absent(&self.updater)?;
            for link in &self.links {
                absent(link)?;
            }
            no_registration()
        }

        fn reserve(&self, pins: &mut Pins) -> Result<()> {
            self.vacant(pins)?;
            tools::ensure_private(&self.programs).map_err(|_| PATH)?;
            pins.hold(&self.programs)?;
            // Atomically reserve the empty destination after consent. Never
            // delete an installation tree on ambiguous failure or partial IO.
            for dir in [&self.app, &self.updater] {
                fs::create_dir(dir).map_err(|e| match e.kind() {
                    ErrorKind::AlreadyExists => Failure::Occupied,
                    _ => PATH,
                })?;
                pins.pin(dir, true)?;
                empty(dir)?;
            }
            Ok(())
        }

        fn stable(&self) -> Result<()> {
            if known(&FOLDERID_LocalAppData)? != self.data
                || !known(&FOLDERID_UserProgramFiles)?.eq_ignore_ascii_case(text(&self.programs)?)
            {
                return Err(PATH);
            }
            for (folder, link) in [FOLDERID_Desktop, FOLDERID_Programs]
                .iter()
                .zip(&self.links)
            {
                if Path::new(&known(folder)?).join("Antigravity.lnk") != *link {
                    return Err(PATH);
                }
                absent(link)?;
            }
            empty(&self.app)?;
            empty(&self.updater)
        }
    }

    struct Process {
        job: OwnedHandle,
        child: OwnedHandle,
    }

    impl Process {
        fn start(exe: &[u16], line: &mut [u16], layout: &Layout) -> Result<Self> {
            let failed = Failure::NotStarted;
            let mut bytes = 0;
            let mut child = PROCESS_INFORMATION::default();
            let mut startup = STARTUPINFOEXW::default();
            startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            // SAFETY: the first call only queries the required byte count.
            // No name, inherited handles or external job configuration.
            let job = unsafe {
                if InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes) != 0
                    || GetLastError() != ERROR_INSUFFICIENT_BUFFER
                    || !(1..=65536).contains(&bytes)
                {
                    return Err(failed);
                }
                let raw = CreateJobObjectW(null(), null());
                if raw.is_null() {
                    return Err(failed);
                }
                OwnedHandle::from_raw_handle(raw)
            };
            let mut memory = vec![0_usize; bytes.div_ceil(size_of::<usize>())];
            let list = memory.as_mut_ptr().cast();
            let handles = [job.as_raw_handle()];
            startup.lpAttributeList = list;
            // SAFETY: list is pointer-aligned with at least the requested size.
            // The job handle array, attribute storage, UTF-16 buffers, startup
            // and process info live through CreateProcessW and list deletion.
            // The job is assigned by the kernel before the first instruction;
            // failure to attach must never fall back to an untracked launch.
            unsafe {
                if InitializeProcThreadAttributeList(list, 1, 0, &mut bytes) == 0 {
                    return Err(failed);
                }
                let started = UpdateProcThreadAttribute(
                    list,
                    0,
                    PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                    handles.as_ptr().cast(),
                    size_of_val(&handles),
                    null_mut(),
                    null_mut(),
                ) != 0
                    && CreateProcessW(
                        exe.as_ptr(),
                        line.as_mut_ptr(),
                        null(),
                        null(),
                        0,
                        CREATE_NO_WINDOW
                            | CREATE_UNICODE_ENVIRONMENT
                            | EXTENDED_STARTUPINFO_PRESENT,
                        layout.env.as_ptr().cast(),
                        layout.bin.as_ptr(),
                        &startup.StartupInfo,
                        &mut child,
                    ) != 0;
                DeleteProcThreadAttributeList(list);
                if !started {
                    return Err(failed);
                }
                drop(OwnedHandle::from_raw_handle(child.hThread));
                Ok(Self {
                    job,
                    child: OwnedHandle::from_raw_handle(child.hProcess),
                })
            }
        }

        fn drain(self) -> Result<()> {
            // Never kill an installer or release pins on cancellation, timeout,
            // or a failed accounting query. The caller has a separate deadline.
            loop {
                let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
                let mut used = 0;
                let size = size_of_val(&info) as u32;
                // SAFETY: both owned handles remain open. The accounting buffer
                // is exactly the size of this fixed-size job information class.
                let drained = unsafe {
                    QueryInformationJobObject(
                        self.job.as_raw_handle(),
                        JobObjectBasicAccountingInformation,
                        ptr::from_mut(&mut info).cast(),
                        size,
                        &mut used,
                    ) != 0
                        && used == size
                        && info.TotalProcesses != 0
                        && info.ActiveProcesses == 0
                };
                if drained {
                    break;
                }
                thread::sleep(Duration::from_millis(500));
            }
            let mut status = 0;
            let child = self.child.as_raw_handle();
            // SAFETY: wait for the primary handle to signal before interpreting
            // its DWORD exit status. No process output or diagnostics escape.
            if unsafe {
                WaitForSingleObject(child, 1000) != WAIT_OBJECT_0
                    || GetExitCodeProcess(child, &mut status) == 0
                    || status != 0
            } {
                return Err(UNKNOWN);
            }
            Ok(())
        }
    }

    fn lock(path: &Path) -> Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(|_| BAD)?;
        tools::same_file(path, &file).map_err(|_| BAD)?;
        Ok(file)
    }

    // Field order matters when the queue cancels or the launch fails: release
    // all deny-delete handles before the download's TempDir is dropped.
    struct Prepared {
        file: File,
        pins: Pins,
        layout: Layout,
        archive: DesktopArchive,
        _lease: Lease,
    }

    struct Running {
        process: Process,
        prepared: Prepared,
    }

    impl Running {
        fn finish(self) -> Result<String> {
            let status = self.process.drain();
            self.prepared.complete(status)
        }
    }

    impl Prepared {
        fn start(mut self, exe: &[u16], line: &mut [u16]) -> Result<Running> {
            standard_user().map_err(|_| Failure::Permission)?;
            free(&self.layout.data, self.archive.bytes)?;
            self.layout.reserve(&mut self.pins)?;
            self.pins.check()?;
            isolated(&self.archive, &self.layout.temp)?;
            tools::same_file(self.archive.path(), &self.file).map_err(|_| BAD)?;
            no_registration()?;
            idle()?;
            self.layout.stable()?;
            let process = Process::start(exe, line, &self.layout)?;
            self.pins.launched();
            Ok(Running {
                process,
                prepared: self,
            })
        }

        fn complete(self, status: Result<()>) -> Result<String> {
            let result = status.and_then(|_| {
                self.pins.check().map_err(|_| UNKNOWN)?;
                tools::same_file(self.archive.path(), &self.file).map_err(|_| UNKNOWN)?;
                if known(&FOLDERID_LocalAppData).as_ref() != Ok(&self.layout.data) {
                    return Err(UNKNOWN);
                }
                let path = self.layout.app.join("Antigravity.exe");
                let exe = lock(&path).map_err(|_| UNKNOWN)?;
                let item = probe_google_desktop(self.archive.target().architecture())
                    .map_err(|_| UNKNOWN)?;
                tools::same_file(&path, &exe).map_err(|_| UNKNOWN)?;
                self.pins.check().map_err(|_| UNKNOWN)?;
                let version = read_back(
                    self.archive.version.as_deref().ok_or(UNKNOWN)?,
                    item.map(|probe| (probe.version, probe.signed)),
                )?;
                if !registered(HKEY_CURRENT_USER, UNINSTALL, KEY_WOW64_64KEY)
                    .map_err(|_| UNKNOWN)?
                {
                    return Err(UNKNOWN);
                }
                Ok(version)
            });
            drop(self.file);
            drop(self.pins);
            if self.archive.close().is_err() && result.is_ok() {
                return Err(Failure::InstalledNeedsCleanup);
            }
            result
        }
    }

    pub(crate) fn add(
        tool: Tool,
        archive: DesktopArchive,
        expected_version: &str,
        cancel: &AtomicBool,
        seal: impl FnOnce() -> bool,
    ) -> Result<String> {
        active(cancel)?;
        let lease = Lease::acquire(&BUSY)?;
        standard_user().map_err(|_| Failure::Permission)?;
        let arch = hardware_arch().map_err(|_| Failure::Unsupported)?;
        let target = archive.target();
        release(
            tool,
            arch,
            target,
            archive.version.as_deref(),
            expected_version,
            archive.bytes,
        )?;
        let mut pins = Pins::default();
        let layout = Layout::prepare(&archive, &mut pins)?;
        let path = archive.path();
        let exe = wide(text(path)?);
        let mut line = invocation(&layout.data, text(path)?)?;
        let file = lock(path)?;
        if file.metadata().map_err(|_| BAD)?.len() != archive.bytes {
            return Err(BAD);
        }
        // Bind the exact release bytes to the feed. inspect_windows_package
        // independently checks length, SHA-256, Authenticode and file identity
        // while the stronger outer lock remains open through process teardown.
        verify_release_hash(&file, archive.bytes, archive.sha512(), cancel)?;
        let inspected = inspect_windows_package(target, path, archive.bytes, cancel);
        active(cancel)?;
        let (WindowsPayload::Google { subject, issuer }, digest) = inspected.map_err(|_| BAD)?
        else {
            return Err(BAD);
        };
        signer(
            target,
            expected_version,
            subject,
            issuer,
            digest,
            archive.sha256,
        )?;
        layout.vacant(&mut pins)?;
        idle()?;
        free(&layout.data, archive.bytes)?;
        pins.check()?;
        isolated(&archive, &layout.temp)?;
        let prepared = Prepared {
            file,
            pins,
            layout,
            archive,
            _lease: lease,
        };
        observe(
            || commit(cancel, seal, || prepared.start(&exe, &mut line)),
            Running::finish,
            WAIT,
        )
    }
}

// Pure fixtures only. No profile, registry, file, network or installer access.
#[cfg(test)]
mod tests {
    use super::*;
    use Tool::AntigravityDesktop;
    use std::cell::Cell;

    const VERSION: &str = "2.34.0";
    const ROOT: &str = r"C:\Users\A 甲\AppData\Local";
    const SETUP: &str =
        r"C:\Users\A 甲\AppData\Local\XingmangRust-Tools-v1\xm-desktop-X2ab34\setup.exe";

    fn target(arch: &str) -> Target {
        Target::new(AntigravityDesktop, "windows", arch).unwrap()
    }

    #[test]
    fn only_the_downloaded_native_windows_release_can_be_submitted() {
        let check = |tool, arch, package, version, size| {
            release(tool, arch, package, version, VERSION, size)
        };
        for arch in ["x64", "arm64"] {
            for size in [16 * MIB, 1024 * MIB] {
                assert_eq!(
                    check(AntigravityDesktop, arch, target(arch), Some(VERSION), size),
                    Ok(())
                );
            }
        }
        for t in [
            Tool::AntigravityCli,
            Tool::CodexDesktop,
            Tool::ClaudeDesktop,
        ] {
            assert_eq!(
                check(t, "x64", target("x64"), Some(VERSION), 16 * MIB),
                Err(Failure::Unsupported)
            );
        }
        for t in [
            target("arm64"),
            Target::new(AntigravityDesktop, "macos", "x64").unwrap(),
            Target::new(Tool::CodexDesktop, "windows", "x64").unwrap(),
        ] {
            assert_eq!(
                check(AntigravityDesktop, "x64", t, Some(VERSION), 16 * MIB),
                Err(Failure::Unsupported)
            );
        }
        for size in [0, 16 * MIB - 1, 1024 * MIB + 1] {
            assert_eq!(
                check(
                    AntigravityDesktop,
                    "x64",
                    target("x64"),
                    Some(VERSION),
                    size
                ),
                Err(BAD)
            );
        }
        for version in [None, Some("2.34.1"), Some("2.34.0.0")] {
            assert_eq!(
                check(AntigravityDesktop, "x64", target("x64"), version, 16 * MIB),
                Err(BAD)
            );
        }
        for v in [
            "",
            "0.0.0",
            "1.02.0",
            "2.+3.4",
            "1.2",
            "1.2.3.4",
            "65536.1.0",
            "1.2.3\0",
        ] {
            assert_eq!(
                release(
                    AntigravityDesktop,
                    "x64",
                    target("x64"),
                    Some(v),
                    v,
                    16 * MIB
                ),
                Err(BAD)
            );
        }
    }

    #[test]
    fn installer_signer_includes_all_subject_and_issuer_fields_and_download_digest() {
        let t = target("x64");
        let Identity::GoogleNsis { subject, issuer } = t.identity() else {
            unreachable!()
        };
        let valid = subject.map(str::to_owned);
        let ca = issuer.map(str::to_owned);
        assert_eq!(
            signer(t, VERSION, valid.clone(), ca.clone(), [1; 32], [1; 32]),
            Ok(())
        );
        assert_eq!(
            signer(t, VERSION, valid.clone(), ca.clone(), [1; 32], [0; 32]),
            Err(BAD)
        );
        for field in 0..7 {
            let (mut subject, mut issuer) = (valid.clone(), ca.clone());
            subject
                .iter_mut()
                .chain(&mut issuer)
                .nth(field)
                .unwrap()
                .push('!');
            assert_eq!(
                signer(t, VERSION, subject, issuer, [1; 32], [1; 32]),
                Err(BAD)
            );
        }
    }

    #[test]
    fn a_signed_installer_still_requires_the_exact_feed_hash_and_byte_count() {
        let cancel = AtomicBool::new(false);
        let expected = concat!(
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a",
            "2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        let check =
            |body: &[u8], size, hash: Option<&str>| verify_release_hash(body, size, hash, &cancel);
        assert_eq!(check(b"abc", 3, Some(expected)), Ok(()));
        assert_eq!(check(b"abc", 3, None), Err(BAD));
        assert_eq!(check(b"abc", 3, Some("abc")), Err(BAD));
        for (data, bytes) in [("ab", 3), ("abcd", 3), ("abc", 4), ("abd", 3)] {
            assert_eq!(check(data.as_bytes(), bytes, Some(expected)), Err(BAD));
        }
        cancel.store(true, Ordering::Release);
        assert_eq!(check(b"abc", 3, Some(expected)), Err(Failure::Cancelled));
    }

    #[test]
    fn command_line_is_the_private_download_and_the_single_silent_flag() {
        let line = String::from_utf16(&invocation(ROOT, SETUP).unwrap()).unwrap();
        assert_eq!(line, format!("\"{SETUP}\" /S\0"));
        for bad in [
            SETUP.replace("C:", "D:"),
            SETUP.replace("C:", r"\\?\C:"),
            SETUP.replace("C:", r"\\host\share"),
            SETUP.replace("XingmangRust-Tools-v1", "Other"),
            SETUP.replace("X2ab34", "x"),
            SETUP.replace("X2ab34", "X2ab34\\.."),
            SETUP.replace("X2ab34", "X2ab34\\subdir"),
            SETUP.replace("X2ab34", "1\" /X"),
            SETUP.replace("setup.exe", "package.msix"),
            format!("{SETUP}:stream"),
            format!("{SETUP} "),
            format!("{SETUP}\0 /X"),
        ] {
            assert!(invocation(ROOT, &bad).is_err());
        }
        for bad in [
            r"C:relative",
            r"C:\one\..\two",
            r"C:\name.\abc",
            r"C:\name \abc",
            r"C:\a\\b",
            r"C:\%BAD%",
            r"C:\one;D:\two",
            r"C:\a/b",
            r"\\server\dir",
        ] {
            assert_eq!(local(bad), Err(Failure::Location));
        }
        assert!(local(&format!(r"C:\{}", "x".repeat(220))).is_err());
    }

    #[test]
    fn child_has_only_the_fixed_sorted_environment_and_private_temp() {
        let block = environment(r"C:\Windows", r"C:\P", r"C:\R", ROOT, r"C:\T").unwrap();
        let values = String::from_utf16(&block).unwrap();
        assert_eq!(
            values.split('\0').collect::<Vec<_>>(),
            [
                r"APPDATA=C:\R",
                r"LOCALAPPDATA=C:\Users\A 甲\AppData\Local",
                r"PATH=C:\Windows\System32",
                r"SYSTEMROOT=C:\Windows",
                r"TEMP=C:\T",
                r"TMP=C:\T",
                r"USERPROFILE=C:\P",
                r"WINDIR=C:\Windows",
                "",
                "",
            ]
        );
        assert!(environment("C:\\x\0BAD=x", ROOT, ROOT, ROOT, ROOT).is_err());
    }

    #[test]
    fn a_running_copy_blocks_first_install_without_touching_processes() {
        let name = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        for exe in ["Antigravity.exe", "ANTIGRAVITY.EXE", "antigravity.exe"] {
            assert_eq!(check_process(&name(exe)), Err(Failure::InUse));
        }
        for other in ["Antigravity IDE.exe", "agy.exe", "setup.exe"] {
            assert_eq!(check_process(&name(other)), Ok(()));
        }
        assert_eq!(check_process(&[65]), Err(Failure::Location));
    }

    #[test]
    fn the_space_check_includes_scratch_and_does_not_wrap() {
        assert_eq!(space(16 * MIB, 2048 * MIB - 1), Err(Failure::DiskFull));
        assert_eq!(space(16 * MIB, 2048 * MIB), Ok(()));
        assert_eq!(space(1024 * MIB, 8704 * MIB - 1), Err(Failure::DiskFull));
        assert_eq!(space(u64::MAX, u64::MAX - 1), Err(Failure::DiskFull));
    }

    #[test]
    fn cancellation_and_failed_seal_prevent_submission_without_replay() {
        let cancel = AtomicBool::new(true);
        let result: Result<()> = commit(&cancel, || panic!(), || panic!());
        assert_eq!(result, Err(Failure::Cancelled));
        cancel.store(false, Ordering::Release);
        let calls = Cell::new(0);
        let result: Result<()> = commit(&cancel, || false, || panic!());
        assert_eq!(result, Err(Failure::Cancelled));
        let result = commit(
            &cancel,
            || true,
            || {
                cancel.store(true, Ordering::Release);
                calls.set(calls.get() + 1);
                Ok(())
            },
        );
        assert_eq!(result, Ok(()));
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn the_observer_never_launches_and_cannot_release_a_pending_jobs_lease() {
        static SLOT: AtomicBool = AtomicBool::new(false);
        let (release, hold) = mpsc::channel::<()>();
        let (finished, wait) = mpsc::channel();
        let lease = Lease::acquire(&SLOT).unwrap();
        let result = observe(
            || Ok((lease, hold, finished)),
            |(lease, hold, finished)| {
                hold.recv().unwrap();
                drop(lease);
                finished.send(()).unwrap();
                Ok(VERSION.to_owned())
            },
            Duration::ZERO,
        );
        assert_eq!(result, Err(Failure::Pending));
        assert!(matches!(Lease::acquire(&SLOT), Err(Failure::Busy)));
        release.send(()).unwrap();
        wait.recv().unwrap();
        assert!(Lease::acquire(&SLOT).is_ok());
        assert_eq!(
            observe::<()>(|| Err(Failure::Cancelled), |_| panic!(), WAIT),
            Err(Failure::Cancelled)
        );
        assert_eq!(
            observe(|| Ok(()), |_| Ok(VERSION.to_owned()), WAIT),
            Ok(VERSION.to_owned())
        );
    }

    #[test]
    fn unsigned_missing_or_different_installs_are_not_verified_success() {
        assert_eq!(read_back(VERSION, None), Err(Failure::Unconfirmed));
        assert_eq!(
            read_back(VERSION, Some(("2.34.1".into(), true))),
            Err(Failure::Unconfirmed)
        );
        assert_eq!(
            read_back(VERSION, Some((VERSION.into(), false))),
            Err(Failure::Unsigned)
        );
        assert_eq!(
            read_back(VERSION, Some((VERSION.into(), true))),
            Ok(VERSION.to_owned())
        );
        for error in [
            Failure::Permission,
            Failure::Pending,
            Failure::InstalledNeedsCleanup,
            Failure::Unsigned,
            Failure::Occupied,
            Failure::NotStarted,
        ] {
            assert!(!error.message().is_empty());
        }
    }
}
