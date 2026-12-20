//! Google ships one GNU tar member named "antigravity". The caller has
//! verified the compressed digest and owns a private staging directory.
//! Only a fixed filename is written. CPU and Developer ID checks follow in
//! mac_publisher before the staging tree can be used.
use crate::{Result, Spec, Tool};
use flate2::bufread::GzDecoder;
use std::{
    fs::{File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_PACKAGE: u64 = 450 * 1024 * 1024;
const MAX_FILE: u64 = 512 * 1024 * 1024;
const BUFFER: usize = 64 * 1024;
const BAD: &str = "Antigravity 命令行安装包损坏或格式不受支持";
const LAYOUT: &str = "Antigravity 命令行安装包内容与预期不符";
const TOO_LARGE: &str = "Antigravity 命令行安装包超出大小或数量限制";
const WRITE_ERROR: &str = "无法写入安装暂存目录";
const CANCELLED: &str = "安装已取消";

pub(super) fn unpack(
    input: &mut File,
    root: &Path,
    spec: &Spec,
    cancel: &AtomicBool,
) -> Result<()> {
    if spec.tool != Tool::AntigravityCli
        || spec.os != "darwin"
        || !matches!(spec.cpu, "x64" | "arm64")
        || spec.entry() != "agy"
    {
        return Err(LAYOUT);
    }
    stage(input, root, spec.bytes, cancel)
}

fn active(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(CANCELLED)
    } else {
        Ok(())
    }
}

// Check compressed reads too. A decoder need not emit a byte for every block.
struct Source<'a, R>(R, &'a AtomicBool);

impl<R: Read> Read for Source<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        active(self.1).map_err(io::Error::other)?;
        self.0.read(buf)
    }
}

fn stage(input: impl Read, root: &Path, bytes: u64, cancel: &AtomicBool) -> Result<()> {
    active(cancel)?;
    if bytes == 0 || bytes > MAX_PACKAGE {
        return Err(TOO_LARGE);
    }
    if !root.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(WRITE_ERROR);
    }
    let path = root.join("agy");
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&path).map_err(|_| WRITE_ERROR)?;
    let result = (|| {
        let source = Source(input.take(bytes + 1), cancel);
        let mut gz = GzDecoder::new(BufReader::with_capacity(BUFFER, source));
        let result = extract(&mut gz, &mut file, cancel);
        active(cancel)?;
        result?;
        // bufread preserves any bytes past the first verified gzip trailer.
        let mut rest = gz.into_inner();
        if !rest.fill_buf().map_err(|_| BAD)?.is_empty() || rest.into_inner().0.limit() != 1 {
            return Err(BAD);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o700))
                .map_err(|_| WRITE_ERROR)?;
        }
        file.sync_all().map_err(|_| WRITE_ERROR)?;
        active(cancel)
    })();
    drop(file);
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

fn octal(field: &[u8]) -> Result<u64> {
    let digits = std::str::from_utf8(field)
        .map_err(|_| BAD)?
        .trim_start_matches(' ')
        .trim_end_matches([' ', '\0']);
    if !digits.bytes().all(|b| matches!(b, b'0'..=b'7')) {
        return Err(BAD);
    }
    u64::from_str_radix(digits, 8).map_err(|_| BAD)
}

fn name(raw: &[u8]) -> Result<&str> {
    let text = std::str::from_utf8(raw)
        .map_err(|_| BAD)?
        .trim_end_matches('\0');
    let text = text.trim_start_matches("./");
    if text.contains(['\\', ':', '\0'])
        || (!matches!(text, "." | "") && text.split('/').any(|s| matches!(s, "" | "." | "..")))
    {
        return Err(LAYOUT);
    }
    Ok(text)
}

fn header(block: &[u8; 512]) -> Result<(&str, u64)> {
    let sum: u64 = block[..148]
        .iter()
        .chain(&block[156..])
        .map(|&v| u64::from(v))
        .sum();
    if octal(&block[148..156])? != sum + 8 * 32 || block[157..257].iter().any(|&b| b != 0) {
        return Err(BAD);
    }
    match &block[257..265] {
        b"ustar  \0" => {}
        b"ustar\0\x30\x30" if matches!(name(&block[345..500])?, "" | ".") => {}
        _ => return Err(BAD),
    }
    Ok((name(&block[..100])?, octal(&block[124..136])?))
}

// Only a local PAX path can affect the next regular file. Neither size nor
// link information from extended metadata may change our interpretation.
fn pax_path(mut data: &[u8]) -> Result<Option<String>> {
    let mut path = None;
    while !data.is_empty() {
        let split = data.iter().position(|b| *b == b' ').ok_or(BAD)?;
        let length = std::str::from_utf8(&data[..split]).map_err(|_| BAD)?;
        if !length.bytes().all(|b| b.is_ascii_digit()) {
            return Err(BAD);
        }
        let end: usize = length.parse().map_err(|_| BAD)?;
        let record = data
            .get(split + 1..end)
            .and_then(|r| r.strip_suffix(b"\n"))
            .ok_or(BAD)?;
        let equals = record.iter().position(|b| *b == b'=').ok_or(BAD)?;
        match &record[..equals] {
            b"path" if path.is_none() => {
                let value = &record[equals + 1..];
                if value.contains(&0) {
                    return Err(BAD);
                }
                path = Some(name(value)?.to_owned());
            }
            b"" | b"path" | b"size" | b"linkpath" => return Err(BAD),
            _ => {}
        }
        data = &data[end..];
    }
    Ok(path)
}

fn extract(input: &mut impl Read, output: &mut File, cancel: &AtomicBool) -> Result<()> {
    let mut block = [0; 512];
    let mut buf = vec![0; BUFFER];
    let mut count = 0;
    let mut found = false;
    let mut local: Option<Option<String>> = None;
    loop {
        active(cancel)?;
        input.read_exact(&mut block).map_err(|_| BAD)?;
        if block == [0; 512] {
            break;
        }
        count += 1;
        if count > 16 {
            return Err(TOO_LARGE);
        }
        let (raw, size) = header(&block)?;
        let mut write = false;
        let mut left = size;
        match block[156] {
            b'0' | 0 => {
                let path = local.take().flatten();
                match path.as_deref().unwrap_or(raw) {
                    "antigravity" if size > MAX_FILE => return Err(TOO_LARGE),
                    "antigravity" if size != 0 && !found => {
                        found = true;
                        write = true;
                    }
                    "._antigravity" if size > 1024 * 1024 => return Err(TOO_LARGE),
                    "._antigravity" => {}
                    _ => return Err(LAYOUT),
                }
            }
            b'5' if local.is_none() && matches!(raw, "" | ".") && size == 0 => {}
            b'x' | b'g' if local.is_none() => {
                if size > BUFFER as u64 {
                    return Err(TOO_LARGE);
                }
                let data = &mut buf[..size as usize];
                input.read_exact(data).map_err(|_| BAD)?;
                if block[156] == b'x' {
                    local = Some(pax_path(data)?);
                }
                // Global PAX metadata is opaque and never applied.
                left = 0;
            }
            _ => return Err(LAYOUT),
        }
        while left > 0 {
            active(cancel)?;
            let n = left.min(BUFFER as u64) as usize;
            input.read_exact(&mut buf[..n]).map_err(|_| BAD)?;
            if write {
                output.write_all(&buf[..n]).map_err(|_| WRITE_ERROR)?;
            }
            left -= n as u64;
        }
        let pad = (512 - size % 512) as usize % 512;
        input.read_exact(&mut buf[..pad]).map_err(|_| BAD)?;
        if buf[..pad].iter().any(|v| *v != 0) {
            return Err(BAD);
        }
    }
    if !found || local.is_some() {
        return Err(LAYOUT);
    }
    // Require both end records and reach decoder EOF to check gzip CRC/ISIZE.
    let mut trailing = 0;
    loop {
        active(cancel)?;
        let n = input.read(&mut buf).map_err(|_| BAD)?;
        if n == 0 {
            break;
        }
        trailing += n;
        if trailing > 1024 * 1024 || buf[..n].iter().any(|v| *v != 0) {
            return Err(BAD);
        }
    }
    if trailing < 512 || !trailing.is_multiple_of(512) {
        return Err(BAD);
    }
    active(cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};

    fn checksum(h: &mut [u8]) {
        h[148..156].fill(b' ');
        let sum: usize = h[..512].iter().map(|&b| b as usize).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    }

    fn entry(name: &str, kind: u8, data: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0; 512];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        bytes[100..108].copy_from_slice(b"0007777\0");
        bytes[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        bytes[156] = kind;
        bytes[257..265].copy_from_slice(b"ustar  \0");
        checksum(&mut bytes);
        bytes.extend_from_slice(data);
        bytes.resize(bytes.len().next_multiple_of(512), 0);
        bytes
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(data).unwrap();
        gz.finish().unwrap()
    }

    fn pack(mut data: Vec<u8>) -> Vec<u8> {
        data.extend_from_slice(&[0; 1024]);
        gzip(&data)
    }

    fn file() -> Vec<u8> {
        entry("antigravity", b'0', b"payload")
    }

    fn trial(bytes: &[u8]) -> Result<tempfile::TempDir> {
        let root = tempfile::tempdir().unwrap();
        let result = stage(
            bytes,
            root.path(),
            bytes.len() as u64,
            &AtomicBool::new(false),
        );
        if result.is_err() {
            assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
        }
        result.map(|()| root)
    }

    #[test]
    fn extracts_only_agy_and_ignores_tar_permissions() {
        let payload = vec![42; BUFFER * 3 + 17];
        let mut data = entry("antigravity", b'0', &payload);
        data.extend_from_slice(&[0; 12 * 512]);
        let root = trial(&gzip(&data)).unwrap();
        let path = root.path().join("agy");
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
        assert_eq!(std::fs::read(&path).unwrap(), payload);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                path.metadata().unwrap().permissions().mode() & 0o7777,
                0o700
            );
        }
    }

    #[test]
    fn skips_mac_metadata_and_honors_a_safe_pax_name() {
        let mut program = entry("short-name", 0, b"payload");
        program[257..265].copy_from_slice(b"ustar\0\x30\x30");
        checksum(&mut program);
        let bytes = pack(
            [
                entry("./", b'5', b""),
                entry("pax_global_header", b'g', b"13 comment=x\n"),
                entry("./._antigravity", b'0', b"metadata"),
                entry("PaxHeader/antigravity", b'x', b"20 path=antigravity\n"),
                program,
            ]
            .concat(),
        );
        let root = trial(&bytes).unwrap();
        assert_eq!(std::fs::read(root.path().join("agy")).unwrap(), b"payload");
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn refuses_links_paths_duplicates_and_metadata_overrides() {
        for ty in *b"123456LS" {
            assert!(trial(&pack(entry("antigravity", ty, b"file"))).is_err());
        }
        for name in [
            "../antigravity",
            "/antigravity",
            "bin/antigravity",
            "..\\antigravity",
            "C:antigravity",
            "antigravity\0else",
        ] {
            assert!(trial(&pack(entry(name, b'0', b"bad"))).is_err());
        }
        for pax in [
            "23 path=../antigravity\n",
            "10 size=1\n",
            "14 linkpath=x\n",
            "99 path=x\n",
        ] {
            let data = [entry("PaxHeader/x", b'x', pax.as_bytes()), file()].concat();
            assert!(trial(&pack(data)).is_err());
        }
        for other in [
            file(),
            entry("./antigravity", b'0', b"x"),
            entry("README", b'0', b"x"),
            entry("bin/", b'5', b""),
            entry("./", b'5', b"x"),
        ] {
            assert!(trial(&pack([file(), other].concat())).is_err());
        }
        let mut prefixed = file();
        prefixed[257..265].copy_from_slice(b"ustar\0\x30\x30");
        prefixed[345..348].copy_from_slice(b"bin");
        checksum(&mut prefixed);
        assert!(trial(&pack(prefixed)).is_err());
        let mut linked = file();
        linked[157] = b'x';
        checksum(&mut linked);
        assert!(trial(&pack(linked)).is_err());
    }

    #[test]
    fn bounds_payload_metadata_and_record_count() {
        assert!(trial(&pack(Vec::new())).is_err());
        assert!(trial(&pack(entry("antigravity", b'0', b""))).is_err());
        for (name, ty, size) in [
            ("antigravity", b'0', MAX_FILE + 1),
            ("._antigravity", b'0', 1024 * 1024 + 1),
            ("PaxHeader/x", b'x', 64 * 1024 + 1),
        ] {
            let mut large = entry(name, ty, b"");
            large[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
            checksum(&mut large);
            assert_eq!(trial(&pack(large)).unwrap_err(), TOO_LARGE);
        }
        let mut data = entry("./", b'5', b"").repeat(16);
        data.extend_from_slice(&file());
        assert_eq!(trial(&pack(data)).unwrap_err(), TOO_LARGE);
    }

    #[test]
    fn checks_tar_checksum_data_padding_end_blocks_and_gzip_eof() {
        for index in [100, 520] {
            let mut bytes = file();
            bytes[index] ^= 1;
            assert!(trial(&pack(bytes)).is_err());
        }
        for padding in [0, 512, 1023, 1025, 2 * 1024 * 1024] {
            let mut tar = file();
            tar.resize(tar.len() + padding, 0);
            assert!(trial(&gzip(&tar)).is_err());
        }
        let mut truncated = file();
        truncated.truncate(515);
        assert!(trial(&gzip(&truncated)).is_err());
        let mut tail = file();
        tail.extend_from_slice(&[0; 1024]);
        tail.extend_from_slice(&file());
        assert!(trial(&pack(tail)).is_err());
        let valid = pack(file());
        let mut bad_crc = valid.clone();
        bad_crc[valid.len() - 8] ^= 1;
        assert!(trial(&bad_crc).is_err());
        assert!(trial(&valid[..valid.len() - 1]).is_err());
        assert!(trial(&[valid.clone(), gzip(b"")].concat()).is_err());
        assert!(trial(&[valid, vec![0]].concat()).is_err());
    }

    #[test]
    fn never_replaces_an_existing_file_and_honors_cancellation() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("agy");
        let data = pack(file());
        let n = data.len() as u64;
        let flag = AtomicBool::new(true);
        assert_eq!(stage(&data[..], root.path(), n, &flag), Err(CANCELLED));
        assert!(!path.exists());
        flag.store(false, Ordering::Relaxed);
        for size in [0, n - 1, n + 1, MAX_PACKAGE + 1] {
            assert!(stage(&data[..], root.path(), size, &flag).is_err());
            assert!(!path.exists());
        }
        std::fs::write(&path, b"existing").unwrap();
        assert!(stage(&data[..], root.path(), n, &flag).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"existing");
    }

    #[test]
    fn cancellation_during_a_compressed_read_discards_the_partial_file() {
        struct CancelOnRead<'a>(&'a [u8], &'a AtomicBool);
        impl Read for CancelOnRead<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let size = self.0.read(buf)?;
                self.1.store(true, Ordering::Relaxed);
                Ok(size)
            }
        }
        let root = tempfile::tempdir().unwrap();
        let data = pack(file());
        let flag = AtomicBool::new(false);
        let input = CancelOnRead(&data, &flag);
        assert_eq!(
            stage(input, root.path(), data.len() as u64, &flag),
            Err(CANCELLED)
        );
        assert!(!root.path().join("agy").exists());
    }
}
