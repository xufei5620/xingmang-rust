//! Current-user MSIX first install. Never resubmit after the system accepts a request.
//! All package identities and versions are rechecked before handoff and on readback.
use super::{Tool, policy};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, RecvTimeoutError, SyncSender},
};
use std::time::Duration;
use xingmang_distribution::desktop_sources::{Identity, Msix, Source, Target, publisher_id};

#[cfg(windows)]
pub(crate) use host::{add, standard_user};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Failure {
    Cancelled,
    Unsupported,
    Busy,
    Permission,
    InvalidArchive,
    Occupied,
    Unavailable,
    InUse,
    DiskFull,
    Firewall,
    Rejected,
    TimedOut,
    Unconfirmed,
    InstalledNeedsCleanup,
}

impl Failure {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Cancelled => "已取消安装。",
            Self::Unsupported => "此工具或处理器不支持 Windows 应用包首装。",
            Self::Busy => "此应用仍有安装任务在处理，请等待完成。",
            Self::Permission => "请以普通用户身份运行并检查安装权限。",
            Self::InvalidArchive => "无法确认官方安装包的签名、版本或文件位置。",
            Self::Occupied => "已检测到现有应用包，已停止首次安装。",
            Self::Unavailable => "无法确认当前用户的应用包状态，未提交安装。",
            Self::InUse => "应用包正在使用中，Windows 未完成安装。",
            Self::DiskFull => "磁盘空间不足，Windows 未完成安装。",
            Self::Firewall => "Windows 防火墙服务不可用，安装未完成。",
            Self::Rejected => "Windows 未完成安装，请重新检测应用状态。",
            Self::TimedOut => "Windows 安装结果待确认，请勿重复安装。",
            Self::Unconfirmed => "无法确认 Windows 的安装结果，请重新检测应用状态。",
            Self::InstalledNeedsCleanup => "应用已安装，临时文件尚未清理。请勿重复安装。",
        }
    }
}

type Result<T> = std::result::Result<T, Failure>;

// One lease per product, retained by the worker even if the caller times out.
struct Lease<'a>(&'a AtomicBool);

impl<'a> Lease<'a> {
    fn take(slot: &'a AtomicBool) -> Result<Self> {
        slot.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| Failure::Busy)?;
        Ok(Self(slot))
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct Expected {
    tool: Tool,
    target: Target,
    family: String,
    arch: String,
    version: [u16; 4],
}

fn version(value: &str) -> Option<[u16; 4]> {
    let mut parts = value.split('.');
    let mut result = [0; 4];
    for field in &mut result {
        let part = parts.next()?;
        if part.len() > 5 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *field = part.parse().ok()?;
    }
    (parts.next().is_none() && result != [0; 4]).then_some(result)
}

fn bind(
    tool: Tool,
    target: Target,
    advertised: Option<&str>,
    confirmed: &str,
    info: &Msix,
) -> Result<Expected> {
    let bad = Failure::InvalidArchive;
    if Target::new(tool, "windows", target.architecture()) != Some(target)
        || !info.auth
        || !target.accepts_msix(Source::Official, advertised, &info.evidence())
    {
        return Err(bad);
    }
    let actual = version(&info.version).ok_or(bad)?;
    if version(confirmed) != Some(actual) {
        return Err(bad);
    }
    let family = match target.identity() {
        Identity::CodexMsix { name, publisher } if info.publisher == publisher => {
            format!("{name}_{}", publisher_id(publisher))
        }
        Identity::ClaudeMsix {
            name, publisher_id, ..
        } => format!("{name}_{publisher_id}"),
        _ => return Err(bad),
    };
    Ok(Expected {
        tool,
        target,
        family,
        arch: info.arch.to_ascii_lowercase(),
        version: actual,
    })
}

// Reuse the inventory policy's stable and beta family list. Any package in
// either family blocks installation, even a stub or a broken registration.
fn empty(expected: &Expected, mut present: impl FnMut(&str) -> Result<bool>) -> Result<()> {
    let mut occupied = false;
    let result = policy::select(expected.tool, expected.target.architecture(), |family| {
        occupied = present(family).map_err(|_| policy::UNKNOWN)?;
        if occupied {
            return Err(policy::UNKNOWN);
        }
        Ok(Vec::new())
    });
    match result {
        Ok(None) => Ok(()),
        _ if occupied => Err(Failure::Occupied),
        _ => Err(Failure::Unavailable),
    }
}

fn read_back(
    expected: &Expected,
    mut query: impl FnMut(&str) -> Result<Vec<policy::Registration>>,
) -> Result<String> {
    let registered = policy::select(expected.tool, expected.target.architecture(), |family| {
        // Inventory may fall back to a beta. Deployment never may.
        if family != expected.family {
            return Err(policy::UNKNOWN);
        }
        let entries = query(family).map_err(|_| policy::UNKNOWN)?;
        let [entry] = entries.as_slice() else {
            return Err(policy::UNKNOWN);
        };
        if entry.version != expected.version || entry.architecture != expected.arch {
            return Err(policy::UNKNOWN);
        }
        Ok(entries)
    });
    registered.ok().flatten().ok_or(Failure::Unconfirmed)
}

// Only a private downloader-generated name on an ordinary local drive can
// enter URI construction. Reject aliases and ambiguous URI input up front.
fn local_path(path: &str) -> Result<&str> {
    let bytes = path.as_bytes();
    if !matches!(bytes, [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic())
        || !path.ends_with(r"\package.msix")
        || path.encode_utf16().count() >= 32_767
        || path[3..].split('\\').any(|component| {
            component.is_empty()
                || component.ends_with([' ', '.'])
                || component.contains(['/', ':', '?', '#', '%', '*', '"', '<', '>', '|'])
                || component.chars().any(char::is_control)
        })
    {
        return Err(Failure::InvalidArchive);
    }
    Ok(path)
}

fn rejection(code: u32) -> Failure {
    match code {
        0x8007_0005 | 0x8007_02e4 => Failure::Permission,
        0x8007_0070 | 0x8007_3cf4 => Failure::DiskFull,
        0x8007_06d9 | 0x8007_3d0a => Failure::Firewall,
        0x8007_3d02 => Failure::InUse,
        _ => Failure::Rejected,
    }
}

fn completed(extended: Option<i32>, registered: Option<bool>) -> Result<()> {
    match extended {
        Some(code) if code < 0 => Err(rejection(code as u32)),
        Some(_) if registered == Some(true) => Ok(()),
        _ => Err(Failure::Unconfirmed),
    }
}

enum Event {
    Ready(SyncSender<()>),
    Done(Result<String>),
}

// The worker cannot submit without the one-use reply. Closing this side
// before approval safely abandons a delayed worker. After approval only the
// OS can decide the result. A timeout never releases the worker's lease.
fn coordinate(
    events: Receiver<Event>,
    cancel: &AtomicBool,
    seal: impl FnOnce() -> bool,
    timeout: Duration,
) -> Result<String> {
    let proceed = match events.recv_timeout(timeout) {
        Ok(Event::Ready(proceed)) => proceed,
        Ok(Event::Done(Err(error))) => return Err(error),
        _ => return Err(Failure::Unavailable),
    };
    if cancel.load(Ordering::Acquire) || !seal() {
        return Err(Failure::Cancelled);
    }
    proceed.send(()).map_err(|_| Failure::Unconfirmed)?;
    match events.recv_timeout(timeout) {
        Ok(Event::Done(result)) => result,
        Err(RecvTimeoutError::Timeout) => Err(Failure::TimedOut),
        _ => Err(Failure::Unconfirmed),
    }
}

#[cfg(windows)]
mod host {
    use super::super::{hardware_arch, native};
    use super::*;
    use std::{
        fs::{File, OpenOptions},
        os::windows::fs::{MetadataExt, OpenOptionsExt},
        path::Path,
        sync::mpsc,
        thread,
    };
    use windows::{
        Foundation::Uri,
        Management::Deployment::{DeploymentOptions, PackageManager},
        Win32::{
            Foundation::HANDLE,
            Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
            Storage::FileSystem::{
                FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
                FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
                FILE_SHARE_WRITE, GetDriveTypeW,
            },
            System::{
                Threading::{GetCurrentProcess, OpenProcessToken},
                WindowsProgramming::DRIVE_FIXED,
            },
        },
        core::{HSTRING, Owned, PCWSTR},
    };
    use xingmang_distribution::{DesktopArchive, WindowsPayload, inspect_windows_package};
    use xingmang_storage::tools;

    const BAD: Failure = Failure::InvalidArchive;
    const BUDGET: Duration = Duration::from_secs(15 * 60);
    static CODEX: AtomicBool = AtomicBool::new(false);
    static CLAUDE: AtomicBool = AtomicBool::new(false);

    #[allow(unsafe_code)]
    pub(crate) fn standard_user() -> Result<()> {
        let mut raw = HANDLE::default();
        let mut elevation = TOKEN_ELEVATION::default();
        let mut returned = 0;
        let size = size_of::<TOKEN_ELEVATION>() as u32;
        // SAFETY: query-only access to this process. The owned token is closed
        // once, and the fixed output buffer and length live through the call.
        unsafe {
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw)
                .map_err(|_| Failure::Permission)?;
            let token = Owned::new(raw);
            GetTokenInformation(
                *token,
                TokenElevation,
                Some((&raw mut elevation).cast()),
                size,
                &mut returned,
            )
            .map_err(|_| Failure::Permission)?;
        }
        if returned != size || elevation.TokenIsElevated != 0 {
            return Err(Failure::Permission);
        }
        Ok(())
    }

    struct Pins {
        file: File,
        _parents: Vec<File>,
    }

    #[allow(unsafe_code)]
    fn pin(archive: &DesktopArchive) -> Result<Pins> {
        let path = archive.path();
        let text = local_path(path.to_str().ok_or(BAD)?)?;
        if path.parent() != Some(archive.directory()) {
            return Err(BAD);
        }
        let drive = [u16::from(text.as_bytes()[0]), 58, 92, 0];
        // SAFETY: the validated drive letter is followed by colon, slash, NUL.
        if unsafe { GetDriveTypeW(PCWSTR(drive.as_ptr())) } != DRIVE_FIXED {
            return Err(BAD);
        }
        // A file handle alone cannot stop an ancestor from being renamed and
        // replaced. Open from the volume down, without delete sharing.
        let mut parents = Vec::new();
        let chain: Vec<_> = archive.directory().ancestors().collect();
        for dir in chain.into_iter().rev().skip(1) {
            let handle = OpenOptions::new()
                .access_mode(FILE_READ_ATTRIBUTES.0)
                .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(dir)
                .map_err(|_| BAD)?;
            let metadata = handle.metadata().map_err(|_| BAD)?;
            if !metadata.is_dir()
                || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            {
                return Err(BAD);
            }
            parents.push(handle);
        }
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)
            .map_err(|_| BAD)?;
        tools::same_file(path, &file).map_err(|_| BAD)?;
        Ok(Pins {
            file,
            _parents: parents,
        })
    }

    fn file_uri(path: &Path) -> Result<Uri> {
        let text = local_path(path.to_str().ok_or(BAD)?)?;
        // Percent-encoding a UTF-8 drive path before handing it to WinRT
        // corrupts some non-ASCII file names. Pass the validated wide path and
        // require a lossless round trip through the platform's file URI parser.
        let encoded = format!("file:///{}", text.replace('\\', "/"));
        let uri = Uri::CreateUri(&HSTRING::from(encoded.as_str())).map_err(|_| BAD)?;
        let decoded = Uri::UnescapeComponent(&uri.Path().map_err(|_| BAD)?).map_err(|_| BAD)?;
        let actual = String::try_from(decoded).map_err(|_| BAD)?;
        if uri.SchemeName().map_err(|_| BAD)? != "file"
            || !uri.Host().map_err(|_| BAD)?.is_empty()
            || !uri.UserName().map_err(|_| BAD)?.is_empty()
            || !uri.Password().map_err(|_| BAD)?.is_empty()
            || !uri.Query().map_err(|_| BAD)?.is_empty()
            || !uri.Fragment().map_err(|_| BAD)?.is_empty()
            || actual.strip_prefix('/') != Some(text.replace('\\', "/").as_str())
        {
            return Err(BAD);
        }
        Ok(uri)
    }

    #[test]
    fn local_uri_preserves_the_exact_path_without_opening_a_package() {
        native::with_runtime(|| {
            for name in [
                r"C:\Preview\xm-desktop-x6\package.msix",
                r"C:\测试 dir\xm-desktop-x7\package.msix",
                r"D:\账户 – 示例🛠\xm-desktop-A\package.msix",
                r"C:\Test & User\XingmangRust-Tools-v1\xm-desktop-Ab1\package.msix",
            ] {
                file_uri(Path::new(name)).expect("valid synthetic application URI");
            }
            Ok(None)
        })
        .expect("initialize the test apartment");
    }

    fn vacant(manager: &PackageManager, expected: &Expected) -> Result<()> {
        empty(expected, |family| {
            // Empty SID means the current user. Include non-main remnants.
            manager
                .FindPackagesByUserSecurityIdPackageFamilyName(
                    &HSTRING::new(),
                    &HSTRING::from(family),
                )
                .and_then(|packages| packages.First())
                .and_then(|iter| iter.HasCurrent())
                .map_err(|_| Failure::Unavailable)
        })
    }

    fn deploy(
        archive: &DesktopArchive,
        pins: &Pins,
        expected: &Expected,
        events: &mpsc::Sender<Event>,
    ) -> Result<String> {
        let uri = file_uri(archive.path())?;
        let manager = PackageManager::new().map_err(|_| Failure::Unavailable)?;
        vacant(&manager, expected)?;
        let (reply, decision) = mpsc::sync_channel(1);
        events
            .send(Event::Ready(reply))
            .map_err(|_| Failure::Cancelled)?;
        decision.recv().map_err(|_| Failure::Cancelled)?;
        // The trusted host has sealed cancellation and rechecked its own job.
        // Check again in case another installer acted during that handoff.
        vacant(&manager, expected)?;
        tools::same_file(archive.path(), &pins.file).map_err(|_| BAD)?;
        let operation = manager
            .AddPackageAsync(&uri, None, DeploymentOptions::None)
            .map_err(|e| rejection(e.code().0 as u32))?;
        let (complete, wait) = mpsc::sync_channel(1);
        // The projection's when() reads GetResults once, including errors.
        // No error object, text, path or activity ID crosses this boundary.
        let hooked = operation.when(move |outcome| {
            let result = match outcome {
                Err(error) => Err(rejection(error.code().0 as u32)),
                Ok(result) => completed(
                    result.ExtendedErrorCode().ok().map(|code| code.0),
                    result.IsRegistered().ok(),
                ),
            };
            let _ = complete.send(result);
        });
        if let Some(outcome) = hooked.ok().and_then(|()| wait.recv().ok()) {
            outcome?;
        } else {
            // A callback registration failure says nothing about deployment.
            // Retain all pins until a known terminal AsyncStatus is observed.
            while !matches!(operation.Status().map(|s| s.0), Ok(1..=3)) {
                thread::sleep(Duration::from_secs(1));
            }
            return Err(Failure::Unconfirmed);
        }
        read_back(expected, |family| {
            native::query(family).map_err(|_| Failure::Unconfirmed)
        })
    }

    /// Call off the UI thread in the same-user installation queue. The seal
    /// must atomically reject cancellation or stale authorization and consume
    /// explicit consent for this tool and version. It must never open a prompt.
    pub(crate) fn add(
        tool: Tool,
        archive: DesktopArchive,
        expected_version: &str,
        cancel: &AtomicBool,
        seal: impl FnOnce() -> bool,
    ) -> Result<String> {
        if cancel.load(Ordering::Acquire) {
            return Err(Failure::Cancelled);
        }
        let lease = Lease::take(match tool {
            Tool::CodexDesktop => &CODEX,
            Tool::ClaudeDesktop => &CLAUDE,
            _ => return Err(Failure::Unsupported),
        })?;
        standard_user()?;
        let arch = hardware_arch().map_err(|_| Failure::Unsupported)?;
        let target = Target::new(tool, "windows", arch).ok_or(Failure::Unsupported)?;
        if archive.target() != target {
            return Err(BAD);
        }
        let pins = pin(&archive)?;
        // Recheck under the outer deny-write/delete handle. The distribution
        // helper closes its own verification handle before returning.
        let inspected = inspect_windows_package(target, archive.path(), archive.bytes, cancel);
        if cancel.load(Ordering::Acquire) {
            return Err(Failure::Cancelled);
        }
        let (WindowsPayload::Msix(info), digest) = inspected.map_err(|_| BAD)? else {
            return Err(BAD);
        };
        if digest != archive.sha256 {
            return Err(BAD);
        }
        let expected = bind(
            tool,
            target,
            archive.version.as_deref(),
            expected_version,
            &info,
        )?;
        let (send, events) = mpsc::channel();
        thread::Builder::new()
            .name("desktop-msix-first-install".into())
            .spawn(move || {
                let mut result = Err(Failure::Unavailable);
                let _ = native::with_runtime(|| {
                    result = deploy(&archive, &pins, &expected, &send);
                    Ok(None)
                });
                drop(pins);
                if archive.close().is_err() && result.is_ok() {
                    result = Err(Failure::InstalledNeedsCleanup);
                }
                drop(lease);
                let _ = send.send(Event::Done(result));
            })
            .map_err(|_| Failure::Unavailable)?;
        coordinate(events, cancel, seal, BUDGET)
    }
}

// All fixtures are pure values and in-memory channels, even on Windows.
// No native inventory, OS objects, clock sleeps, files or network calls.
#[cfg(test)]
mod tests {
    use super::*;
    use Tool::{ClaudeDesktop, CodexDesktop};
    use std::sync::mpsc;

    const VERSION: &str = "26.9.10.0";
    const STABLE: &str = "OpenAI.Codex_2p2nqsd0c76g0";
    const BETA: &str = "OpenAI.CodexBeta_2p2nqsd0c76g0";
    const ANTHROPIC: &str = concat!(
        "CN=\"Anthropic, PBC\", O=\"Anthropic, PBC\", L=San Francisco, S=California, C=US, ",
        "SERIALNUMBER=4860621, OID.2.5.4.15=Private Organization, ",
        "OID.1.3.6.1.4.1.311.60.2.1.2=Delaware, OID.1.3.6.1.4.1.311.60.2.1.3=US"
    );

    fn target(tool: Tool) -> Target {
        Target::new(tool, "windows", "x64").unwrap()
    }

    fn package(tool: Tool) -> Msix {
        let mut m = Msix {
            appx: true,
            auth: true,
            arch: "x64".into(),
            version: VERSION.into(),
            ..Msix::default()
        };
        match target(tool).identity() {
            Identity::CodexMsix { name, publisher } => {
                m.name = name.into();
                m.publisher = publisher.into();
            }
            Identity::ClaudeMsix { name, signer, .. } => {
                m.name = name.into();
                m.publisher = ANTHROPIC.into();
                m.signer = signer.into();
                m.subject = ANTHROPIC.into();
                m.canonical = ANTHROPIC.into();
            }
            _ => panic!("unsupported fixture"),
        }
        m
    }

    fn expected(tool: Tool) -> Expected {
        let advertised = (tool == CodexDesktop).then_some(VERSION);
        bind(tool, target(tool), advertised, VERSION, &package(tool)).unwrap()
    }

    fn installed() -> policy::Registration {
        let full_name = format!("OpenAI.Codex_{VERSION}_x64__2p2nqsd0c76g0");
        policy::Registration {
            name: "OpenAI.Codex".into(),
            family: STABLE.into(),
            publisher: package(CodexDesktop).publisher,
            publisher_id: "2p2nqsd0c76g0".into(),
            architecture: "x64",
            version: [26, 9, 10, 0],
            installed_path: format!(r"C:\Program Files\WindowsApps\{full_name}"),
            full_name,
            signed: true,
            ready: true,
        }
    }

    #[test]
    fn binds_signature_stable_identity_architecture_and_exact_confirmed_build() {
        assert_eq!(expected(CodexDesktop).family, STABLE);
        assert_eq!(expected(ClaudeDesktop).family, "Claude_pzs8sxrjxfjjc");
        for tool in [ClaudeDesktop, CodexDesktop] {
            let rejected = |info: &Msix, confirmed| {
                matches!(
                    bind(tool, target(tool), Some(VERSION), confirmed, info),
                    Err(Failure::InvalidArchive)
                )
            };
            assert!(rejected(&package(tool), "26.9.9.0"));
            for mutate in [
                (|m: &mut Msix| m.auth = false) as fn(&mut Msix),
                |m| m.appx = false,
                |m| m.name = "OpenAI.CodexBeta".into(),
                |m| m.arch = "arm64".into(),
                |m| m.publisher.push(' '),
            ] {
                let mut info = package(tool);
                mutate(&mut info);
                assert!(rejected(&info, VERSION));
            }
        }
        assert_eq!(version("26.009.10.0"), Some([26, 9, 10, 0]));
        for text in ["0.0.0.0", "1.2.3", "1.2.3.4.5", "1.+2.3.4", "1.65536.3.4"] {
            assert!(version(text).is_none());
        }
    }

    #[test]
    fn all_families_must_be_provably_empty() {
        let codex = expected(CodexDesktop);
        let mut visited = Vec::new();
        assert_eq!(
            empty(&codex, |family| {
                visited.push(family.to_owned());
                Ok(false)
            }),
            Ok(())
        );
        assert_eq!(visited, [STABLE, BETA]);
        for present in [STABLE, BETA] {
            assert_eq!(empty(&codex, |f| Ok(f == present)), Err(Failure::Occupied));
            assert_eq!(
                empty(&codex, |f| {
                    if f == present {
                        Err(Failure::Unavailable)
                    } else {
                        Ok(false)
                    }
                }),
                Err(Failure::Unavailable)
            );
        }
        assert_eq!(
            empty(&expected(ClaudeDesktop), |f| {
                assert_eq!(f, "Claude_pzs8sxrjxfjjc");
                Ok(false)
            }),
            Ok(())
        );
    }

    #[test]
    fn successful_os_completion_still_requires_one_matching_stable_registration() {
        let app = expected(CodexDesktop);
        assert_eq!(
            read_back(&app, |_| Ok(vec![installed()])),
            Ok(VERSION.to_owned())
        );
        let mut wrong = installed();
        wrong.version[2] += 1;
        let mut beta = installed();
        beta.family = BETA.into();
        let mut other = installed();
        other.architecture = "neutral";
        let mut broken = installed();
        broken.ready = false;
        for records in [
            vec![],
            vec![installed(), installed()],
            vec![wrong],
            vec![beta],
            vec![other],
            vec![broken],
        ] {
            let mut records = Some(records);
            assert_eq!(
                read_back(&app, |f| {
                    assert_eq!(f, STABLE);
                    Ok(records.take().unwrap())
                }),
                Err(Failure::Unconfirmed)
            );
        }
    }

    #[test]
    fn accepts_only_unambiguous_drive_paths_and_the_fixed_archive_filename() {
        assert!(local_path(r"D:\星芒 客户端\xm-desktop-test\package.msix").is_ok());
        for path in [
            r"\\server\share\package.msix",
            r"\\?\C:\tmp\package.msix",
            r"C:tmp\package.msix",
            r"C:\..\package.msix",
            r"C:\tmp\\package.msix",
            r"C:\tmp.\package.msix",
            r"C:\tmp \package.msix",
            r"C:\%2f\package.msix",
            r"C:\tmp#x\package.msix",
            r"C:\tmp:alias\package.msix",
            r"C:\tmp\other.msix",
            r"C:\tmp\package.msix:stream",
            "https://example.invalid/package.msix",
        ] {
            assert_eq!(local_path(path), Err(Failure::InvalidArchive));
        }
    }

    #[test]
    fn cancellation_and_failed_seal_do_not_authorize_submission() {
        for cancelled in [true, false] {
            let (send, events) = mpsc::channel();
            let (approve, calls) = mpsc::sync_channel(1);
            send.send(Event::Ready(approve)).unwrap();
            let answer = coordinate(
                events,
                &AtomicBool::new(cancelled),
                || {
                    assert!(!cancelled);
                    false
                },
                Duration::ZERO,
            );
            assert_eq!(answer, Err(Failure::Cancelled));
            assert_eq!(calls.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        }
        let (send, events) = mpsc::channel();
        send.send(Event::Done(Err(Failure::Occupied))).unwrap();
        assert_eq!(
            coordinate(events, &AtomicBool::new(false), || panic!(), Duration::ZERO),
            Err(Failure::Occupied)
        );
    }

    #[test]
    fn timed_out_or_disconnected_jobs_never_authorize_a_second_submission() {
        for disconnected in [false, true] {
            let slot = AtomicBool::new(false);
            let worker_lease = Lease::take(&slot).unwrap();
            let (send, events) = mpsc::channel();
            let (approve, calls) = mpsc::sync_channel(1);
            send.send(Event::Ready(approve)).unwrap();
            if disconnected {
                drop(send);
            }
            let cancel = AtomicBool::new(false);
            let result = coordinate(
                events,
                &cancel,
                || {
                    cancel.store(true, Ordering::Release);
                    true
                },
                Duration::ZERO,
            );
            assert_eq!(
                result,
                Err(if disconnected {
                    Failure::Unconfirmed
                } else {
                    Failure::TimedOut
                })
            );
            assert_eq!(calls.try_recv(), Ok(()));
            assert_eq!(calls.try_recv(), Err(mpsc::TryRecvError::Disconnected));
            assert!(matches!(Lease::take(&slot), Err(Failure::Busy)));
            drop(worker_lease);
            assert!(Lease::take(&slot).is_ok());
        }
    }

    #[test]
    fn only_safe_terminal_status_leaves_the_worker() {
        assert!(Failure::Unsupported.message().contains("不支持"));
        assert_eq!(completed(Some(0), Some(true)), Ok(()));
        assert_eq!(completed(None, Some(true)), Err(Failure::Unconfirmed));
        assert_eq!(completed(Some(0), Some(false)), Err(Failure::Unconfirmed));
        assert_eq!(completed(Some(0), None), Err(Failure::Unconfirmed));
        for (code, reason) in [
            (0x8007_0005u32, Failure::Permission),
            (0x8007_3cf4, Failure::DiskFull),
            (0x8007_06d9, Failure::Firewall),
            (0x8007_3d02, Failure::InUse),
            (0xdead_beef, Failure::Rejected),
        ] {
            assert_eq!(completed(Some(code as i32), Some(true)), Err(reason));
            assert!(!reason.message().contains("0x"));
        }
        for result in [
            Ok(VERSION.to_owned()),
            Err(Failure::InstalledNeedsCleanup),
            Err(Failure::Rejected),
        ] {
            let (send, events) = mpsc::channel();
            let (approve, calls) = mpsc::sync_channel(1);
            send.send(Event::Ready(approve)).unwrap();
            send.send(Event::Done(result.clone())).unwrap();
            assert_eq!(
                coordinate(events, &AtomicBool::new(false), || true, Duration::ZERO),
                result
            );
            assert_eq!(calls.try_recv(), Ok(()));
        }
    }
}
