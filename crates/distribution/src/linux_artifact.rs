//! The caller pins the archive and the entire expanded tree. ELF metadata
//! checks the selected entry's compatibility, never its publisher or version.

use crate::{Result, Spec, Tool};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use xingmang_install_core::ExactVersion;

const INVALID: &str = "命令行工具不是有效的 Linux 可执行文件。";
const WRONG_CPU: &str = "命令行工具与当前 Linux 系统的处理器架构不匹配。";
const WRONG_ENTRY: &str = "命令行工具与指定的 Linux 安装包或版本不一致。";
const PERMISSION: &str = "Linux 命令行工具的文件所有者或执行权限不符合要求。";
const X86_64: u16 = 62;
const AARCH64: u16 = 183;

fn expected_machine(path: &Path, spec: &Spec, arch: &str) -> Result<u16> {
    if spec.os != "linux"
        || !matches!(spec.tool, Tool::Claude | Tool::Codex | Tool::Grok)
        || ExactVersion::parse(&spec.version).is_none()
    {
        return Err(WRONG_ENTRY);
    }
    let machine = match (arch, spec.cpu, spec.target) {
        ("x86_64", "x64", "x86_64-unknown-linux-gnu" | "x86_64-unknown-linux-musl") => X86_64,
        ("aarch64", "arm64", "aarch64-unknown-linux-gnu" | "aarch64-unknown-linux-musl") => AARCH64,
        _ => return Err(WRONG_CPU),
    };
    let matches_version = if spec.tool == Tool::Codex {
        spec.package_version == format!("{}-linux-{}", spec.version, spec.cpu)
    } else {
        spec.package_version == spec.version
    };
    if !matches_version || !path.is_absolute() || !path.ends_with(spec.entry()) {
        return Err(WRONG_ENTRY);
    }
    Ok(machine)
}

// All offsets below are constants into fixed-size ELF64 records.
fn field<const N: usize>(record: &[u8], offset: usize) -> [u8; N] {
    record[offset..offset + N].try_into().expect("ELF64 field")
}

fn check_header(mut input: impl Read + Seek, size: u64, machine: u16) -> Result<()> {
    let mut header = [0; 64];
    input.read_exact(&mut header).map_err(|_| INVALID)?;
    let entry = u64::from_le_bytes(field(&header, 24));
    let table = u64::from_le_bytes(field(&header, 32));
    let count = u16::from_le_bytes(field(&header, 56));
    let table_size = u64::from(count) * 56;
    if &header[..7] != b"\x7fELF\x02\x01\x01"
        || !matches!(header[7], 0 | 3) // System V or Linux
        || !matches!(u16::from_le_bytes(field(&header, 16)), 2 | 3) // ET_EXEC or PIE
        || u32::from_le_bytes(field(&header, 20)) != 1
        || u16::from_le_bytes(field(&header, 52)) != 64
        || u16::from_le_bytes(field(&header, 54)) != 56
        || entry == 0
        || table < 64
        || count == 0
        || table_size > 65536
        || table.checked_add(table_size).is_none_or(|end| end > size)
    {
        return Err(INVALID);
    }
    if !matches!(machine, X86_64 | AARCH64) || u16::from_le_bytes(field(&header, 18)) != machine {
        return Err(WRONG_CPU);
    }

    // ET_DYN also describes shared libraries. Require an entry backed by
    // actual file bytes in an executable PT_LOAD, outside zero-filled BSS.
    input.seek(SeekFrom::Start(table)).map_err(|_| INVALID)?;
    let mut executable_entry = false;
    let mut program = [0; 56];
    for _ in 0..count {
        input.read_exact(&mut program).map_err(|_| INVALID)?;
        if u32::from_le_bytes(field(&program, 0)) != 1 {
            continue;
        }
        let flags = u32::from_le_bytes(field(&program, 4));
        let offset = u64::from_le_bytes(field(&program, 8));
        let address = u64::from_le_bytes(field(&program, 16));
        let bytes = u64::from_le_bytes(field(&program, 32));
        let memory = u64::from_le_bytes(field(&program, 40));
        if bytes > memory
            || offset.checked_add(bytes).is_none_or(|end| end > size)
            || address.checked_add(memory).is_none()
        {
            return Err(INVALID);
        }
        if flags & 1 != 0 && (address..address + bytes).contains(&entry) {
            executable_entry = true;
        }
    }
    executable_entry.then_some(()).ok_or(INVALID)
}

// Read the kernel's credentials rather than trusting UID or HOME from the
// environment. This is a per-user installation, never a privileged process.
fn user_id(status: &[u8]) -> Result<u32> {
    let row = status
        .split_inclusive(|&byte| byte == b'\n')
        .find_map(|line| line.strip_prefix(b"Uid:"))
        .and_then(|row| row.strip_suffix(b"\n"))
        .ok_or(PERMISSION)?;
    let mut ids = std::str::from_utf8(row)
        .map_err(|_| PERMISSION)?
        .split_ascii_whitespace()
        .map(|id| id.parse::<u32>().ok());
    let uid = ids
        .next()
        .flatten()
        .filter(|&id| id != 0)
        .ok_or(PERMISSION)?;
    if !(0..3).all(|_| ids.next() == Some(Some(uid))) || ids.next().is_some() {
        return Err(PERMISSION);
    }
    Ok(uid)
}

fn check_permissions(owner: u32, uid: u32, mode: u32) -> Result<()> {
    // Owner can read and execute. No set-id, sticky bit, or foreign writers.
    if owner != uid || mode & 0o7522 != 0o500 {
        return Err(PERMISSION);
    }
    Ok(())
}

pub(super) fn verify(path: &Path, spec: &Spec) -> Result<()> {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (path, spec);
        Err("当前系统不支持 Linux 可执行文件校验。")
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        use xingmang_storage::tools;

        let machine = expected_machine(path, spec, std::env::consts::ARCH)?;
        let mut status = Vec::new();
        std::fs::File::open("/proc/self/status")
            .and_then(|file| file.take(4096).read_to_end(&mut status))
            .map_err(|_| PERMISSION)?;
        let uid = user_id(&status)?;
        let file = tools::open_source(path)?;
        let before = file.metadata().map_err(|_| INVALID)?;
        check_permissions(before.uid(), uid, before.mode())?;
        check_header(&file, before.len(), machine)?;
        tools::same_file(path, &file)?;
        let after = file.metadata().map_err(|_| INVALID)?;
        if before.len() != after.len()
            || before.ctime() != after.ctime()
            || before.ctime_nsec() != after.ctime_nsec()
        {
            return Err("校验期间命令行工具已被修改。");
        }
        check_permissions(after.uid(), uid, after.mode())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn sample(machine: u16, kind: u16) -> [u8; 128] {
        let mut bytes = [0; 128];
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        bytes[16..18].copy_from_slice(&kind.to_le_bytes());
        bytes[18..20].copy_from_slice(&machine.to_le_bytes());
        bytes[20] = 1;
        bytes[24..32].copy_from_slice(&0x1078u64.to_le_bytes());
        bytes[32] = 64;
        bytes[52] = 64;
        bytes[54] = 56;
        bytes[56] = 1;
        bytes[64] = 1;
        bytes[68] = 5;
        bytes[80..88].copy_from_slice(&0x1000u64.to_le_bytes());
        bytes[96] = 128;
        bytes[104] = 144;
        bytes
    }

    fn check(bytes: &[u8], machine: u16) -> Result<()> {
        check_header(Cursor::new(bytes), bytes.len() as u64, machine)
    }

    #[test]
    fn accepts_native_exec_and_pie_and_rejects_foreign_machine() {
        let intel = sample(X86_64, 2);
        let mut arm = sample(AARCH64, 3);
        arm[7] = 3;
        assert_eq!(check(&intel, X86_64), Ok(()));
        assert_eq!(check(&arm, AARCH64), Ok(()));
        assert_eq!(check(&intel, AARCH64), Err(WRONG_CPU));
        assert_eq!(check(&arm, X86_64), Err(WRONG_CPU));
        assert_eq!(check(&sample(243, 3), AARCH64), Err(WRONG_CPU));
        assert_eq!(check(&sample(243, 3), 243), Err(WRONG_CPU));
    }

    #[test]
    fn rejects_truncation_bad_records_and_entries_outside_executable_file_data() {
        let valid = sample(X86_64, 3);
        for end in 0..valid.len() {
            assert_eq!(check(&valid[..end], X86_64), Err(INVALID));
        }
        for (offset, value) in [
            (0, 0),
            (4, 1),
            (5, 2),
            (6, 0),
            (7, 9),
            (16, 1),
            (20, 0),
            (24, 128),
            (32, 0),
            (52, 0),
            (54, 0),
            (56, 0),
            (56, 2),
            (64, 2),
            (68, 4),
            (72, 1),
            (96, 120),
            (104, 127),
        ] {
            let mut bytes = valid;
            bytes[offset] = value;
            assert_eq!(check(&bytes, X86_64), Err(INVALID), "offset {offset}");
        }
        for offset in [32, 72, 80, 96, 104] {
            let mut bytes = valid;
            bytes[offset..offset + 8].fill(255);
            assert_eq!(check(&bytes, X86_64), Err(INVALID));
        }
    }

    fn spec(tool: Tool) -> Spec {
        Spec {
            tool,
            package: String::new(),
            version: "1.2.3".into(),
            package_version: "1.2.3".into(),
            os: "linux",
            cpu: "x64",
            target: "x86_64-unknown-linux-gnu",
            url: "",
            integrity: "",
            bytes: 128,
            expanded: 128,
            tree: "",
        }
    }

    #[test]
    fn checks_exact_entry_and_version_against_the_selected_linux_target() {
        let root = Path::new(if cfg!(windows) {
            r"C:\staged"
        } else {
            "/staged"
        });
        for (tool, entry) in [(Tool::Claude, "claude"), (Tool::Grok, "bin/grok")] {
            let selected = spec(tool);
            let path = root.join(entry);
            assert_eq!(expected_machine(&path, &selected, "x86_64"), Ok(X86_64));
            assert!(expected_machine(&path, &selected, "aarch64").is_err());
            assert!(expected_machine(&path, &selected, "riscv64").is_err());
            assert!(expected_machine(&root.join("other"), &selected, "x86_64").is_err());
            assert!(verify(Path::new(entry), &selected).is_err());
        }
        let mut codex = spec(Tool::Codex);
        codex.target = "aarch64-unknown-linux-musl";
        codex.cpu = "arm64";
        let path = root.join("vendor/aarch64-unknown-linux-musl/bin/codex");
        assert_eq!(expected_machine(&path, &codex, "aarch64"), Err(WRONG_ENTRY));
        codex.package_version = "1.2.3-linux-arm64".into();
        assert_eq!(expected_machine(&path, &codex, "aarch64"), Ok(AARCH64));
        codex.cpu = "x64";
        assert_eq!(expected_machine(&path, &codex, "aarch64"), Err(WRONG_CPU));
        codex.cpu = "arm64";
        codex.target = "aarch64-apple-darwin";
        assert_eq!(expected_machine(&path, &codex, "aarch64"), Err(WRONG_CPU));
        let mut other = spec(Tool::AntigravityCli);
        assert_eq!(expected_machine(&path, &other, "x86_64"), Err(WRONG_ENTRY));
        other.tool = Tool::Claude;
        other.version = "latest".into();
        other.package_version = "latest".into();
        assert_eq!(
            expected_machine(&root.join("claude"), &other, "x86_64"),
            Err(WRONG_ENTRY)
        );
    }

    #[test]
    fn accepts_only_a_single_unprivileged_identity_and_owned_executable() {
        let uid = user_id(b"Name:\tapp\nUid:\t512\t512\t512\t512\nGid:\t1\n").unwrap();
        assert_eq!(uid, 512);
        for status in [
            "Uid: 0 0 0 0\n",
            "Uid: 1 0 1 1\n",
            "Uid: 1 1 1 2\n",
            "Uid: 1 1 1 1",
            "Uid: 1 1\n",
            "Uid: 1 1 1 1 1\n",
            "Gid: 1 1 1 1\n",
        ] {
            assert_eq!(user_id(status.as_bytes()), Err(PERMISSION));
        }
        assert_eq!(check_permissions(uid, uid, 0o100700), Ok(()));
        assert_eq!(check_permissions(uid, uid, 0o100755), Ok(()));
        assert_eq!(check_permissions(0, uid, 0o700), Err(PERMISSION));
        for mode in [0o600, 0o100, 0o720, 0o702, 0o1700, 0o2700, 0o4700] {
            assert_eq!(check_permissions(uid, uid, mode), Err(PERMISSION));
        }
    }
}
