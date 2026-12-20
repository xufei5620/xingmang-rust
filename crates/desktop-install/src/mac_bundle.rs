//! Read-only checks for the staged and installed macOS desktop bundles.
//! Call under the host's installation lock. The host owns the approved roots
//! and compares the returned usable slices with the physical CPU (also under
//! Rosetta). No candidate code, package scripts or user-provided commands run.

use crate::desktop_macos::{BundleEvidence, Result};
use std::path::Path;
use xingmang_distribution::desktop_sources::Failure;
use xingmang_tool_planner::Tool;

#[cfg(target_os = "macos")]
pub(crate) use native::directory_acl;
#[cfg(target_os = "macos")]
pub use native::{inspect, inspect_installed, machine, pkg_chain};

#[cfg(not(target_os = "macos"))]
pub fn inspect(_: Tool, _: &Path, _: &str) -> Result<BundleEvidence> {
    Err(Failure::InstallRejected)
}

#[cfg(not(target_os = "macos"))]
pub fn pkg_chain(_: &Path) -> Result<(String, Vec<String>)> {
    Err(Failure::InstallRejected)
}

#[cfg(any(target_os = "macos", test))]
mod checks {
    use super::*;
    use serde_json::Value;
    use std::io::{Read, Seek, SeekFrom};
    use std::process::{Command, Stdio};
    use std::time::Duration;
    use xingmang_distribution::desktop_sources::{Identity, Target};

    pub(super) const INVALID: Failure = Failure::InvalidSignature;
    pub(super) const PLIST_LIMIT: usize = 1024 * 1024;
    const PKG_OUTPUT: usize = 64 * 1024;

    // Identity is shared by both feeds. Fail closed if the catalog ever
    // introduces a distinct publisher per chip. Never infer it from Info.plist.
    fn target(tool: Tool) -> Result<Target> {
        let arm = Target::new(tool, "macos", "arm64").ok_or(INVALID)?;
        let intel = Target::new(tool, "macos", "x64").ok_or(INVALID)?;
        (arm.identity() == intel.identity())
            .then_some(arm)
            .ok_or(INVALID)
    }

    pub(super) struct Publisher {
        pub bundle: &'static str,
        pub identifier: &'static str,
        pub team: &'static str,
    }

    pub(super) fn publisher(tool: Tool, path: &Path) -> Result<Publisher> {
        publisher_for(tool, path, false)
    }

    pub(super) fn publisher_for(tool: Tool, path: &Path, installed: bool) -> Result<Publisher> {
        let Identity::MacBundle {
            bundle,
            identifier,
            team,
            ..
        } = target(tool)?.identity()
        else {
            return Err(INVALID);
        };
        check_path(path)?;
        // Older installed Codex builds used both names. Downloaded bundles
        // still have one exact name. Neither name can replace signature and id.
        let actual = path.file_name().and_then(|n| n.to_str());
        let alias = installed && tool == Tool::CodexDesktop && actual == Some("Codex.app");
        if actual != Some(bundle) && !alias {
            return Err(INVALID);
        }
        Ok(Publisher {
            bundle,
            identifier,
            team,
        })
    }

    pub(super) fn check_path(path: &Path) -> Result<()> {
        let text = path.to_str().ok_or(INVALID)?;
        if !path.is_absolute()
            || text.len() > 4095
            || text.chars().any(char::is_control)
            || text.split(['/', '\\']).any(|s| matches!(s, "." | ".."))
            || text.ends_with(['/', '\\'])
        {
            return Err(INVALID);
        }
        Ok(())
    }

    pub(super) struct Probe {
        pub command: Command,
        pub limit: usize,
        pub timeout: Duration,
    }

    impl Probe {
        #[cfg(target_os = "macos")]
        pub(super) fn directory_acl(path: &Path) -> Self {
            let mut p = Self::new("/bin/ls", &["-ldne"], 16384, 5);
            p.command.arg(path);
            p
        }
        fn new(program: &'static str, args: &[&str], limit: usize, seconds: u64) -> Self {
            let mut command = Command::new(program);
            command
                .args(args)
                .current_dir("/")
                .env_clear()
                .env("LANG", "C")
                .env("LC_ALL", "C")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            Self {
                command,
                limit,
                timeout: Duration::from_secs(seconds),
            }
        }

        pub fn uid() -> Self {
            Self::new("/usr/bin/id", &["-u"], 32, 5)
        }

        pub fn plist(path: &Path) -> Self {
            let mut probe = Self::new(
                "/usr/bin/plutil",
                &["-convert", "json", "-o", "-"],
                PLIST_LIMIT,
                15,
            );
            probe.command.arg(path);
            probe
        }

        pub fn signature(path: &Path, pin: &Publisher) -> Self {
            // A single requirement argument. Ignore diagnostic text entirely.
            let requirement = format!(
                "-R=identifier \"{}\" and anchor apple generic and \
                 certificate 1[field.1.2.840.113635.100.6.2.6] exists and \
                 certificate leaf[field.1.2.840.113635.100.6.1.13] exists and \
                 certificate leaf[subject.OU] = \"{}\"",
                pin.identifier, pin.team
            );
            let mut probe = Self::new(
                "/usr/bin/codesign",
                &["--verify", "--strict", "--deep", "--all-architectures"],
                0,
                180,
            );
            probe.command.arg(requirement).arg(path);
            probe
        }

        pub fn gatekeeper(path: &Path) -> Self {
            let mut probe = Self::new(
                "/usr/sbin/spctl",
                &["--assess", "--type", "execute"],
                0,
                120,
            );
            probe.command.arg(path);
            probe
        }

        pub fn installer(path: &Path) -> Result<Self> {
            check_path(path)?;
            if path.extension().and_then(|n| n.to_str()) != Some("pkg") {
                return Err(INVALID);
            }
            let mut probe = Self::new("/usr/sbin/pkgutil", &["--check-signature"], PKG_OUTPUT, 120);
            probe.command.arg(path);
            Ok(probe)
        }
    }

    pub(super) fn installer_chain(bytes: &[u8]) -> Result<(String, Vec<String>)> {
        if bytes.len() > PKG_OUTPUT {
            return Err(INVALID);
        }
        let mut status = None;
        let mut in_chain = false;
        let mut chain = Vec::new();
        for raw in std::str::from_utf8(bytes).map_err(|_| INVALID)?.lines() {
            if raw.chars().any(|c| c.is_control() && c != '\t') {
                return Err(INVALID);
            }
            let line = raw.trim_matches([' ', '\t']);
            if let Some(value) = line.strip_prefix("Status:") {
                if in_chain
                    || status
                        .replace(value.trim_start_matches([' ', '\t']))
                        .is_some()
                {
                    return Err(INVALID);
                }
            } else if line == "Certificate Chain:" {
                if in_chain || status.is_none() {
                    return Err(INVALID);
                }
                in_chain = true;
            } else if let Some((number, value)) = line.split_once('.')
                && !number.is_empty()
                && number.bytes().all(|b| b.is_ascii_digit())
            {
                if !in_chain || chain.len() >= 3 || number != (chain.len() + 1).to_string() {
                    return Err(INVALID);
                }
                chain.push(value.trim_start_matches([' ', '\t']));
            }
        }
        let status = status.ok_or(INVALID)?;
        // Claude is the only permitted PKG. The caller checks its own target too.
        if !target(Tool::ClaudeDesktop)?.accepts_installer_chain(status, &chain) {
            return Err(INVALID);
        }
        Ok((
            status.into(),
            chain.into_iter().map(str::to_owned).collect(),
        ))
    }

    type Version = [u32; 3];

    fn version(text: &str, width: usize) -> Result<Version> {
        let mut values = [0; 3];
        for (i, part) in text.split('.').enumerate() {
            if part.len() > width || part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(INVALID);
            }
            *values.get_mut(i).ok_or(INVALID)? = part.parse().map_err(|_| INVALID)?;
        }
        Ok(values)
    }

    /// An x86_64 executable can itself be translated. Only positive hardware
    /// evidence authorizes an Intel feed when the ARM flags are unavailable.
    pub(super) fn machine_with(
        process: &str,
        mut run: impl FnMut(Probe) -> Result<Vec<u8>>,
    ) -> Result<(&'static str, String)> {
        let product = run(Probe::new("/usr/bin/sw_vers", &["-productVersion"], 64, 5))?;
        let os = std::str::from_utf8(&product)
            .map_err(|_| INVALID)?
            .trim_end_matches(['\r', '\n']);
        if version(os, 3)?[0] == 0 || !os.contains('.') {
            return Err(INVALID);
        }
        if !matches!(process, "aarch64" | "x86_64") {
            return Err(Failure::InstallRejected);
        }
        let mut query = |key| run(Probe::new("/usr/sbin/sysctl", &["-n", key], 256, 5));
        for key in ["hw.optional.arm64", "sysctl.proc_translated"] {
            match query(key) {
                Ok(bytes) => match std::str::from_utf8(&bytes).map_err(|_| INVALID)?.trim_end() {
                    "1" => return Ok(("arm64", os.into())),
                    "0" => {}
                    _ => return Err(INVALID),
                },
                Err(Failure::InvalidSignature) => {} // unknown OID on some Intel Macs
                Err(reason) => return Err(reason),
            }
            if process == "aarch64" {
                return Ok(("arm64", os.into()));
            }
        }
        let brand = query("machdep.cpu.brand_string")?;
        let brand = std::str::from_utf8(&brand).map_err(|_| INVALID)?.trim_end();
        let arch = if brand.starts_with("Intel(R) ") || brand.starts_with("Intel ") {
            "x64"
        } else if brand.starts_with("Apple ") {
            "arm64"
        } else {
            return Err(Failure::Unavailable);
        };
        Ok((arch, os.into()))
    }

    pub(super) struct Info {
        pub executable: String,
        pub version: String,
        system: Version,
        minimum: [Version; 2],
    }

    pub(super) fn plist(bytes: &[u8], pin: &Publisher, macos: &str) -> Result<Info> {
        if bytes.len() > PLIST_LIMIT {
            return Err(INVALID);
        }
        let data: Value = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
        let get = |key: &str| data.get(key).and_then(Value::as_str).ok_or(INVALID);
        if get("CFBundleIdentifier")? != pin.identifier || get("CFBundlePackageType")? != "APPL" {
            return Err(INVALID);
        }
        let executable = get("CFBundleExecutable")?;
        if executable.is_empty()
            || executable.len() > 255
            || executable.trim() != executable
            || matches!(executable, "." | "..")
            || executable.contains(['/', '\\', ':'])
            || executable.chars().any(char::is_control)
        {
            return Err(INVALID);
        }
        let release = get("CFBundleShortVersionString")?;
        if release.split('.').count() != 3 || version(release, 9)? == [0; 3] {
            return Err(INVALID);
        }
        let system = version(macos.trim(), 3)?;
        let base = version(get("LSMinimumSystemVersion")?, 3)?;
        if base[0] == 0 || system < base {
            return Err(INVALID);
        }
        let mut minimum = [base; 2];
        if let Some(per_arch) = data.get("LSMinimumSystemVersionByArchitecture") {
            let entries = per_arch.as_object().ok_or(INVALID)?;
            for (i, key) in ["arm64", "x86_64"].into_iter().enumerate() {
                if let Some(value) = entries.get(key) {
                    let floor = version(value.as_str().ok_or(INVALID)?, 3)?;
                    if floor[0] == 0 {
                        return Err(INVALID);
                    }
                    minimum[i] = floor.max(base);
                }
            }
        }
        Ok(Info {
            executable: executable.into(),
            version: release.into(),
            system,
            minimum,
        })
    }

    const ARM: u32 = 0x0100_000c;
    const INTEL: u32 = 0x0100_0007;
    const FAT: u32 = 0xcafe_babe;
    const FAT64: u32 = 0xcafe_babf;

    fn read_at<const N: usize>(source: &mut (impl Read + Seek), offset: u64) -> Result<[u8; N]> {
        let mut bytes = [0; N];
        source.seek(SeekFrom::Start(offset)).map_err(|_| INVALID)?;
        source.read_exact(&mut bytes).map_err(|_| INVALID)?;
        Ok(bytes)
    }

    fn word(data: &[u8], offset: usize) -> Result<u32> {
        let bytes = data.get(offset..offset + 4).ok_or(INVALID)?;
        Ok(u32::from_le_bytes(bytes.try_into().map_err(|_| INVALID)?))
    }

    // Inspect the inner mach_header_64 and the deployment target, never just
    // the outer fat table. These desktop releases use ordinary macOS MH_EXECUTE.
    fn slice(
        source: &mut (impl Read + Seek),
        start: u64,
        len: u64,
        expected: Option<(u32, u32)>,
    ) -> Result<(usize, Version)> {
        if len < 32 {
            return Err(INVALID);
        }
        let header = read_at::<32>(source, start)?;
        let cpu = word(&header, 4)?;
        let subtype = word(&header, 8)?;
        let index = match cpu {
            ARM => 0,
            INTEL => 1,
            _ => return Err(INVALID),
        };
        let count = word(&header, 16)?;
        let size = word(&header, 20)?;
        if word(&header, 0)? != 0xfeed_facf
            || word(&header, 12)? != 2
            || expected.is_some_and(|pair| pair != (cpu, subtype))
            || count == 0
            || count > size / 8
            || !size.is_multiple_of(8)
            || size > 1024 * 1024
            || u64::from(size) + 32 > len
        {
            return Err(INVALID);
        }
        let mut commands = vec![0; size as usize];
        source.read_exact(&mut commands).map_err(|_| INVALID)?;
        let mut rest = commands.as_slice();
        let mut deployment = None;
        for _ in 0..count {
            let kind = word(rest, 0)?;
            let bytes = word(rest, 4)? as usize;
            if bytes < 8 || !bytes.is_multiple_of(8) || bytes > rest.len() {
                return Err(INVALID);
            }
            let (command, tail) = rest.split_at(bytes);
            rest = tail;
            let packed = match kind {
                0x24 if bytes == 16 => word(command, 8)?, // LC_VERSION_MIN_MACOSX
                0x32 if bytes >= 24
                    && word(command, 8)? == 1
                    && word(command, 20)? as usize == (bytes - 24) / 8 =>
                {
                    word(command, 12)?
                } // LC_BUILD_VERSION, PLATFORM_MACOS
                0x24 | 0x32 | 0x25 | 0x2f | 0x30 => return Err(INVALID),
                _ => continue,
            };
            let minimum = [packed >> 16, (packed >> 8) & 255, packed & 255];
            if minimum[0] == 0 || deployment.replace(minimum).is_some() {
                return Err(INVALID);
            }
        }
        if !rest.is_empty() {
            return Err(INVALID);
        }
        Ok((index, deployment.ok_or(INVALID)?))
    }

    pub(super) fn architecture(
        mut source: impl Read + Seek,
        len: u64,
        info: &Info,
    ) -> Result<&'static str> {
        let magic = u32::from_be_bytes(read_at(&mut source, 0)?);
        let mut floors = [None; 2];
        if matches!(magic, FAT | FAT64) {
            // Canonical big-endian fat_arch / fat_arch_64, one slice per CPU.
            let count = u32::from_be_bytes(read_at(&mut source, 4)?);
            if !(1..=2).contains(&count) {
                return Err(INVALID);
            }
            let stride = if magic == FAT64 { 32 } else { 20 };
            let table_end = 8 + u64::from(count) * stride;
            let mut previous = None;
            for i in 0..count {
                let pos = 8 + u64::from(i) * stride;
                let cpu = u32::from_be_bytes(read_at(&mut source, pos)?);
                let subtype = u32::from_be_bytes(read_at(&mut source, pos + 4)?);
                let (start, size) = if magic == FAT64 {
                    if read_at::<4>(&mut source, pos + 28)? != [0; 4] {
                        return Err(INVALID);
                    }
                    (
                        u64::from_be_bytes(read_at(&mut source, pos + 8)?),
                        u64::from_be_bytes(read_at(&mut source, pos + 16)?),
                    )
                } else {
                    (
                        u64::from(u32::from_be_bytes(read_at(&mut source, pos + 8)?)),
                        u64::from(u32::from_be_bytes(read_at(&mut source, pos + 12)?)),
                    )
                };
                let align = u32::from_be_bytes(read_at(
                    &mut source,
                    pos + if magic == FAT64 { 24 } else { 16 },
                )?);
                let end = start.checked_add(size).ok_or(INVALID)?;
                if start < table_end
                    || end > len
                    || align > 31
                    || !start.is_multiple_of(1u64 << align)
                    || previous.is_some_and(|(lo, hi)| lo < end && start < hi)
                {
                    return Err(INVALID);
                }
                previous = Some((start, end));
                let (index, floor) = slice(&mut source, start, size, Some((cpu, subtype)))?;
                if floors[index].replace(floor).is_some() {
                    return Err(INVALID);
                }
            }
        } else {
            let (index, floor) = slice(&mut source, 0, len, None)?;
            floors[index] = Some(floor);
        }
        // An otherwise universal app may have different deployment targets.
        // Never advertise an unavailable slice to desktop_macos::Job::verify.
        let usable =
            |i: usize| floors[i].is_some_and(|floor| info.system >= floor.max(info.minimum[i]));
        match (usable(0), usable(1)) {
            (true, true) => Ok("universal"),
            (true, false) => Ok("arm64"),
            (false, true) => Ok("x64"),
            _ => Err(INVALID),
        }
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::checks::{self, INVALID, PLIST_LIMIT, Probe};
    use super::*;
    use std::fs::{self, File, Metadata};
    use std::io::{ErrorKind, Read};
    use std::os::fd::OwnedFd;
    use std::os::unix::{fs::MetadataExt, net::UnixStream};
    use std::time::{Duration, Instant};
    use xingmang_storage::tools;

    const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;

    // Keep the read end nonblocking. A full pipe cannot deadlock wait(), and
    // the deadline still applies if the child or an inherited writer stalls.
    fn run(mut probe: Probe) -> Result<Vec<u8>> {
        let mut reader = None;
        if probe.limit != 0 {
            let (rx, tx) = UnixStream::pair().map_err(|_| Failure::Unavailable)?;
            rx.set_nonblocking(true).map_err(|_| Failure::Unavailable)?;
            probe.command.stdout(OwnedFd::from(tx));
            reader = Some(rx);
        }
        let start = Instant::now();
        let mut child = probe.command.spawn().map_err(|_| Failure::Unavailable)?;
        drop(probe.command); // release our own copy of the writer before reading
        let result = (|| {
            let mut output = Vec::new();
            let mut chunk = [0; 8192];
            loop {
                let status = child.try_wait().map_err(|_| Failure::Unavailable)?;
                if start.elapsed() >= probe.timeout {
                    return Err(Failure::Unavailable);
                }
                if status.is_some_and(|s| !s.success()) {
                    return Err(INVALID);
                }
                if let Some(rx) = &mut reader {
                    match rx.read(&mut chunk) {
                        Ok(0) => reader = None,
                        Ok(n) if n <= probe.limit - output.len() => {
                            output.extend_from_slice(&chunk[..n]);
                            continue;
                        }
                        Ok(_) => return Err(INVALID),
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                        Err(_) => return Err(Failure::Unavailable),
                    }
                }
                if status.is_some() && reader.is_none() {
                    return Ok(output);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        })();
        if result.is_err() {
            // Handles the race between timeout, exit and kill. Always reap.
            let _ = child.kill();
            let _ = child.wait();
        }
        result
    }

    pub(crate) fn directory_acl(path: &Path) -> Result<Vec<u8>> {
        checks::check_path(path)?;
        run(Probe::directory_acl(path))
    }

    pub fn machine() -> Result<(&'static str, String)> {
        checks::machine_with(std::env::consts::ARCH, run)
    }

    fn user_id() -> Result<u32> {
        let bytes = run(Probe::uid())?;
        let uid = std::str::from_utf8(&bytes).map_err(|_| INVALID)?.trim_end();
        if !uid.bytes().all(|b| b.is_ascii_digit()) {
            return Err(INVALID);
        }
        uid.parse().map_err(|_| INVALID)
    }

    #[derive(PartialEq, Eq)]
    struct Stamp {
        device: u64,
        inode: u64,
        size: u64,
        change: (i64, i64),
        modified: (i64, i64),
    }

    fn stamp(meta: &Metadata, uid: u32) -> Result<Stamp> {
        if (meta.uid() != 0 && meta.uid() != uid) || meta.mode() & 0o7022 != 0 {
            return Err(Failure::PermissionDenied);
        }
        Ok(Stamp {
            device: meta.dev(),
            inode: meta.ino(),
            size: meta.len(),
            change: (meta.ctime(), meta.ctime_nsec()),
            modified: (meta.mtime(), meta.mtime_nsec()),
        })
    }

    fn directory(path: &Path, uid: u32) -> Result<Stamp> {
        tools::check_directory(path).map_err(|_| INVALID)?;
        let meta = fs::symlink_metadata(path).map_err(|_| INVALID)?;
        if !meta.is_dir() || meta.is_symlink() {
            return Err(INVALID);
        }
        stamp(&meta, uid)
    }

    fn directories(bundle: &Path, uid: u32) -> Result<[Stamp; 3]> {
        let contents = bundle.join("Contents");
        Ok([
            directory(bundle, uid)?,
            directory(&contents, uid)?,
            directory(&contents.join("MacOS"), uid)?,
        ])
    }

    // tools::open_source rejects links in every component, opens no-follow,
    // and checks the descriptor is a single-link regular file.
    struct Pinned<'a> {
        path: &'a Path,
        file: File,
        before: Stamp,
    }

    impl<'a> Pinned<'a> {
        fn open(path: &'a Path, uid: u32, limit: u64, executable: bool) -> Result<Self> {
            let file = tools::open_source(path).map_err(|_| INVALID)?;
            let meta = file.metadata().map_err(|_| INVALID)?;
            if meta.len() == 0 || meta.len() > limit || (executable && meta.mode() & 0o100 == 0) {
                return Err(INVALID);
            }
            Ok(Self {
                path,
                file,
                before: stamp(&meta, uid)?,
            })
        }

        fn confirm(&self, uid: u32) -> Result<()> {
            tools::same_file(self.path, &self.file).map_err(|_| INVALID)?;
            let current = self.file.metadata().map_err(|_| INVALID)?;
            if stamp(&current, uid)? != self.before {
                return Err(INVALID);
            }
            Ok(())
        }
    }

    pub fn inspect(tool: Tool, bundle: &Path, macos: &str) -> Result<BundleEvidence> {
        inspect_pinned(bundle, macos, checks::publisher(tool, bundle)?)
    }

    pub fn inspect_installed(tool: Tool, bundle: &Path, macos: &str) -> Result<BundleEvidence> {
        inspect_pinned(bundle, macos, checks::publisher_for(tool, bundle, true)?)
    }

    fn inspect_pinned(
        bundle: &Path,
        macos: &str,
        pin: checks::Publisher,
    ) -> Result<BundleEvidence> {
        let uid = user_id()?;
        let dirs = directories(bundle, uid)?;
        let info_path = bundle.join("Contents/Info.plist");
        let plist = Pinned::open(&info_path, uid, PLIST_LIMIT as u64, false)?;
        let info = checks::plist(&run(Probe::plist(&info_path))?, &pin, macos)?;
        plist.confirm(uid)?;
        let executable = bundle.join("Contents/MacOS").join(&info.executable);
        let main = Pinned::open(&executable, uid, MAX_FILE, true)?;
        let arch = checks::architecture(&main.file, main.before.size, &info)?;
        let confirm = || {
            if directories(bundle, uid)? != dirs {
                return Err(INVALID);
            }
            plist.confirm(uid)?;
            main.confirm(uid)
        };
        confirm()?;
        run(Probe::signature(bundle, &pin))?;
        confirm()?;
        run(Probe::gatekeeper(bundle))?;
        confirm()?;
        Ok(BundleEvidence {
            bundle: pin.bundle.into(),
            identifier: pin.identifier.into(),
            team: pin.team.into(),
            version: info.version,
            arch: arch.into(),
            codesign_ok: true,
            gatekeeper_ok: true,
            plain_bundle: true,
            minimum_os_met: true,
        })
    }

    pub fn pkg_chain(archive: &Path) -> Result<(String, Vec<String>)> {
        let probe = Probe::installer(archive)?;
        let uid = user_id()?;
        let file = Pinned::open(archive, uid, MAX_FILE, false)?;
        let output = run(probe)?;
        file.confirm(uid)?;
        checks::installer_chain(&output)
    }
}

#[cfg(test)]
mod tests {
    use super::checks::{self, Probe};
    use super::*;
    use serde_json::json;
    use std::io::Cursor;
    use std::path::PathBuf;

    fn path(leaf: &str) -> PathBuf {
        let root = if cfg!(windows) {
            r"C:\中文 暂存\--a&b"
        } else {
            "/中文 暂存/--a&b"
        };
        Path::new(root).join(leaf)
    }

    #[test]
    fn fixed_tools_and_one_argument_per_path_and_requirement() {
        for (tool, name, id, team) in [
            (
                Tool::ClaudeDesktop,
                "Claude.app",
                "com.anthropic.claudefordesktop",
                "Q6L2SF6YDW",
            ),
            (
                Tool::CodexDesktop,
                "ChatGPT.app",
                "com.openai.codex",
                "2DC432GLL2",
            ),
            (
                Tool::AntigravityDesktop,
                "Antigravity.app",
                "com.google.antigravity",
                "EQHXZ8M8AV",
            ),
        ] {
            let app = path(name);
            let pin = checks::publisher(tool, &app).unwrap();
            assert_eq!((pin.bundle, pin.identifier, pin.team), (name, id, team));
            let sig = Probe::signature(&app, &pin);
            assert_eq!(sig.command.get_program(), "/usr/bin/codesign");
            let args = sig
                .command
                .get_args()
                .map(|s| s.to_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(
                &args[..4],
                &["--verify", "--strict", "--deep", "--all-architectures"]
            );
            assert_eq!(args.len(), 6);
            assert!(
                args[4].starts_with(&format!("-R=identifier \"{id}\" and anchor apple generic"))
            );
            assert!(args[4].contains("certificate 1[field.1.2.840.113635.100.6.2.6] exists"));
            assert!(args[4].contains("certificate leaf[field.1.2.840.113635.100.6.1.13] exists"));
            assert!(args[4].ends_with(&format!("certificate leaf[subject.OU] = \"{team}\"")));
            assert_eq!(args[5], app.to_str().unwrap());
            assert_eq!(sig.limit, 0);
            let gate = Probe::gatekeeper(&app);
            assert_eq!(gate.command.get_program(), "/usr/sbin/spctl");
            assert_eq!(gate.command.get_args().last().unwrap(), app.as_os_str());
            assert_eq!(gate.limit, 0);
            assert!(sig.timeout.as_secs() > 0 && gate.timeout.as_secs() > 0);
        }
        let pkg = path("Claude 安装.pkg");
        let check = Probe::installer(&pkg).unwrap();
        assert_eq!(check.command.get_program(), "/usr/sbin/pkgutil");
        assert_eq!(
            check.command.get_args().next().unwrap(),
            "--check-signature"
        );
        assert_eq!(check.command.get_args().last().unwrap(), pkg.as_os_str());
        assert!(check.limit <= 65536);
        assert_eq!(Probe::uid().command.get_program(), "/usr/bin/id");
        assert_eq!(
            Probe::plist(&path("Info.plist")).command.get_program(),
            "/usr/bin/plutil"
        );
        assert!(Probe::installer(&path("archive.zip")).is_err());
        assert!(Probe::installer(Path::new("relative.pkg")).is_err());
        let older = path("Codex.app");
        assert!(checks::publisher(Tool::CodexDesktop, &older).is_err());
        assert!(checks::publisher_for(Tool::ClaudeDesktop, &older, true).is_err());
        let old = checks::publisher_for(Tool::CodexDesktop, &older, true).unwrap();
        assert_eq!(
            (old.bundle, old.identifier, old.team),
            ("ChatGPT.app", "com.openai.codex", "2DC432GLL2")
        );
        assert!(checks::publisher(Tool::Claude, &path("Claude.app")).is_err());
        assert!(checks::publisher(Tool::CodexDesktop, &path("Claude.app")).is_err());
        assert!(checks::publisher(Tool::ClaudeDesktop, &path("../Claude.app")).is_err());
        assert!(checks::publisher(Tool::ClaudeDesktop, &path("bad\n/Claude.app")).is_err());
    }

    #[test]
    fn installer_requires_unique_trust_verdict_and_exact_ordered_chain() {
        let text = "Package \"Claude.pkg\":\n Status: signed by a certificate trusted by macOS\n \
                    Signed with a trusted timestamp\n Certificate Chain:\n \
                    1. Developer ID Installer: Anthropic PBC (Q6L2SF6YDW)\n \
                    SHA256 Fingerprint:\n  01 AB 02 CD\n \
                    2. Developer ID Certification Authority\n 3. Apple Root CA\n";
        let (status, chain) = checks::installer_chain(text.as_bytes()).unwrap();
        assert_eq!(status, "signed by a certificate trusted by macOS");
        assert_eq!(chain.len(), 3);
        assert!(checks::installer_chain(text.replace('\n', "\r\n").as_bytes()).is_ok());
        for bad in [
            text.replace("Q6L2SF6YDW", "FAKETEAM00"),
            text.replace("Apple Root CA", "Apple Root CA Other"),
            text.replace("2. Developer", "1. Developer"),
            text.replace("Status:", "Status: untrusted\n Status:"),
            text.replace("Certificate Chain:", ""),
            text.replace("signed by", "not signed by"),
            format!("{text}  4. Another CA\n"),
            format!("{text}\0"),
            " ".repeat(65537),
        ] {
            assert!(checks::installer_chain(bad.as_bytes()).is_err());
        }
    }

    #[test]
    fn hardware_probes_use_positive_evidence_and_stop_after_arm_success() {
        for (process, answers, expected) in [
            ("x86_64", vec!["1"], "arm64"),
            ("x86_64", vec!["0", "1"], "arm64"),
            ("x86_64", vec!["", "1"], "arm64"),
            ("aarch64", vec![""], "arm64"),
            ("x86_64", vec!["", "", "Intel(R) Core(TM) i7"], "x64"),
            ("x86_64", vec!["0", "0", "Apple M2"], "arm64"),
        ] {
            let mut answers = answers.into_iter();
            let result = checks::machine_with(process, |probe| {
                if probe.command.get_program() == "/usr/bin/sw_vers" {
                    assert_eq!(probe.command.get_args().next().unwrap(), "-productVersion");
                    return Ok(b"15.1.2\n".to_vec());
                }
                assert_eq!(probe.command.get_program(), "/usr/sbin/sysctl");
                assert_eq!(probe.command.get_args().next().unwrap(), "-n");
                match answers.next().unwrap() {
                    "" => Err(Failure::InvalidSignature),
                    answer => Ok(format!("{answer}\n").into_bytes()),
                }
            });
            assert_eq!(result, Ok((expected, "15.1.2".into())));
            assert_eq!(answers.next(), None);
        }
        assert!(checks::machine_with("x86_64", |_| Ok(b"15x.0".to_vec())).is_err());
        assert!(checks::machine_with("x86_64", |_| Ok(b"15.0".to_vec())).is_err());
    }

    fn metadata() -> serde_json::Value {
        json!({
            "CFBundleIdentifier": "com.openai.codex",
            "CFBundlePackageType": "APPL",
            "CFBundleShortVersionString": "26.12.2",
            "CFBundleExecutable": "中文 名称",
            "LSMinimumSystemVersion": "13.0"
        })
    }

    fn parse(value: &serde_json::Value) -> Result<checks::Info> {
        let pin = checks::publisher(Tool::CodexDesktop, &path("ChatGPT.app"))?;
        checks::plist(value.to_string().as_bytes(), &pin, "14.4")
    }

    #[test]
    fn plist_enforces_identity_plain_name_and_numeric_versions() {
        let info = parse(&metadata()).unwrap();
        assert_eq!(info.executable, "中文 名称");
        assert_eq!(info.version, "26.12.2");
        for (key, bad) in [
            ("CFBundleIdentifier", json!("com.openai.other")),
            ("CFBundlePackageType", json!("FMWK")),
            ("CFBundleShortVersionString", json!("26.2")),
            ("CFBundleShortVersionString", json!("26.12.2-beta")),
            ("CFBundleShortVersionString", json!(12)),
            ("LSMinimumSystemVersion", json!("14.10")),
            ("LSMinimumSystemVersion", json!(null)),
            ("LSMinimumSystemVersion", json!("13..0")),
            ("LSMinimumSystemVersionByArchitecture", json!({"arm64": 15})),
        ] {
            let mut data = metadata();
            data[key] = bad;
            assert!(parse(&data).is_err());
        }
        for name in [
            "", ".", "..", "/app", "stub/app", "..\\app", "a:b", "a\0b", "a\nb",
        ] {
            let mut data = metadata();
            data["CFBundleExecutable"] = json!(name);
            assert!(parse(&data).is_err());
        }
    }

    const ARM: u32 = 0x0100_000c;
    const INTEL: u32 = 0x0100_0007;

    fn thin(cpu: u32) -> Vec<u8> {
        [
            0xfeed_facf,
            cpu,
            0,
            2,
            1,
            24,
            0,
            0,
            0x32,
            24,
            1,
            13 << 16,
            0,
            0,
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect()
    }

    fn fat(wide: bool) -> Vec<u8> {
        let mut bytes = vec![0; 384];
        let magic = if wide { 0xcafe_babfu32 } else { 0xcafe_babe };
        bytes[0..4].copy_from_slice(&magic.to_be_bytes());
        bytes[4..8].copy_from_slice(&2u32.to_be_bytes());
        for (i, cpu) in [ARM, INTEL].into_iter().enumerate() {
            let start = 128 * (i + 1);
            let slice = thin(cpu);
            let mut offset = 8 + i * if wide { 32 } else { 20 };
            let fields = if wide {
                vec![cpu, 0, 0, start as u32, 0, slice.len() as u32, 6, 0]
            } else {
                vec![cpu, 0, start as u32, slice.len() as u32, 6]
            };
            for value in fields {
                bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
                offset += 4;
            }
            bytes[start..start + slice.len()].copy_from_slice(&slice);
        }
        bytes
    }

    #[test]
    fn verifies_real_slices_offsets_and_per_cpu_minimum_system() {
        let info = parse(&metadata()).unwrap();
        let read = |data: &[u8]| checks::architecture(Cursor::new(data), data.len() as u64, &info);
        assert_eq!(read(&thin(ARM)), Ok("arm64"));
        assert_eq!(read(&thin(INTEL)), Ok("x64"));
        assert_eq!(read(&fat(false)), Ok("universal"));
        assert_eq!(read(&fat(true)), Ok("universal"));
        assert!(read(&thin(ARM)[..55]).is_err());
        assert!(read(&thin(123)).is_err());
        for (at, value) in [
            (0, 0u32),
            (12, 6),
            (16, 0),
            (20, u32::MAX),
            (36, 8),
            (40, 2),
            (44, 15 << 16),
        ] {
            let mut bytes = thin(ARM);
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert!(read(&bytes).is_err());
        }
        for (at, value) in [
            (4, 3u32),
            (8, INTEL),
            (16, 0),
            (20, u32::MAX),
            (24, 63),
            (36, 128),
        ] {
            let mut bytes = fat(false);
            bytes[at..at + 4].copy_from_slice(&value.to_be_bytes());
            assert!(read(&bytes).is_err());
        }
        let mut data = metadata();
        data["LSMinimumSystemVersionByArchitecture"] = json!({"arm64": "14.4.1"});
        let required = parse(&data).unwrap();
        let bytes = fat(false);
        assert_eq!(
            checks::architecture(Cursor::new(&bytes), bytes.len() as u64, &required),
            Ok("x64")
        );
    }
}
