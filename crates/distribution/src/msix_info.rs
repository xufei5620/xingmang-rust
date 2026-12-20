//! Read two MSIX parts through the caller's open handle. A nonempty signature
//! part says nothing about its validity. The caller must verify the package.
use crate::desktop_sources::Failure;
use roxmltree::{Document, ParsingOptions};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use zip::read::{ArchiveOffset, Config, ZipFileEntry};
use zip::{CompressionMethod, ZipArchive, ZipReadOptions};

const MIB: u64 = 1024 * 1024;
const MANIFEST: &str = "AppxManifest.xml";
const SIGNATURE: &str = "AppxSignature.p7x";
const FOUNDATION: &str = "http://schemas.microsoft.com/appx/manifest/foundation/windows10";

pub(crate) struct Manifest {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) architecture: String,
    pub(crate) publisher: String,
}

pub(crate) fn read(file: &mut File) -> Result<Manifest, Failure> {
    let position = file.stream_position().map_err(|_| Failure::Unavailable)?;
    let result = inspect(file);
    file.seek(SeekFrom::Start(position))
        .map_err(|_| Failure::Unavailable)?;
    result.ok_or(Failure::InvalidSignature)
}

// Bound index allocation *before* ZipArchive sees any counts or ZIP64 extension
// lengths. MSIX uses one disk, no archive comment and a contiguous directory.
// The last 98 bytes cover the fixed ZIP64 record, locator and ordinary EOCD.
fn directory(file: &mut File) -> Option<(u64, u64)> {
    let mut tail = [0u8; 98];
    let base = file.seek(SeekFrom::End(-98)).ok()?;
    file.read_exact(&mut tail).ok()?;
    let end = &tail[76..];
    if &end[..8] != b"PK\x05\x06\0\0\0\0" || end[8..10] != end[10..12] || end[20..] != [0, 0] {
        return None;
    }
    let count = u16::from_le_bytes(end[10..12].try_into().ok()?);
    let bytes = u32::from_le_bytes(end[12..16].try_into().ok()?);
    let offset = u32::from_le_bytes(end[16..20].try_into().ok()?);
    let (entries, size, start, stop) =
        if count == u16::MAX || bytes == u32::MAX || offset == u32::MAX {
            let number = |i: usize| u64::from_le_bytes(tail[i..i + 8].try_into().unwrap());
            if &tail[..4] != b"PK\x06\x06"
                || number(4) != 44
                || tail[16..24] != [0; 8]
                || number(24) != number(32)
                || (count != u16::MAX && u64::from(count) != number(32))
                || (bytes != u32::MAX && u64::from(bytes) != number(40))
                || (offset != u32::MAX && u64::from(offset) != number(48))
                || &tail[56..64] != b"PK\x06\x07\0\0\0\0"
                || number(64) != base
                || tail[72..76] != 1u32.to_le_bytes()
            {
                return None;
            }
            (number(32), number(40), number(48), base)
        } else {
            (
                u64::from(count),
                u64::from(bytes),
                u64::from(offset),
                base + 76,
            )
        };
    if !(2..=100_000).contains(&entries)
        || !(46 * entries..=16 * MIB).contains(&size)
        || start.checked_add(size)? != stop
    {
        return None;
    }
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut magic = [0; 4];
    file.read_exact(&mut magic).ok()?;
    (magic == *b"PK\x01\x02").then_some((start, stop))
}

fn inspect(file: &mut File) -> Option<Manifest> {
    let (start, stop) = directory(file)?;
    let config = Config {
        archive_offset: ArchiveOffset::Known(0),
    };
    let archive = ZipArchive::with_config(config, BufReader::new(file)).ok()?;
    if archive.has_duplicate_names() || archive.central_directory_start() != start {
        return None;
    }
    let mut manifest = None;
    let mut signature = None;
    for (index, name) in archive.file_names_raw().enumerate() {
        let slot = if name.eq_ignore_ascii_case(MANIFEST.as_bytes()) {
            &mut manifest
        } else if name.eq_ignore_ascii_case(SIGNATURE.as_bytes()) {
            &mut signature
        } else {
            continue;
        };
        if slot.replace(index).is_some() {
            return None;
        }
    }

    let metadata = archive.metadata();
    let mut reader = archive.into_inner();
    // Require the declared count to account for the entire central directory.
    if reader.stream_position().ok()? != stop {
        return None;
    }
    part(metadata.entry(signature?).ok()?, &mut reader, start)?;
    let bytes = part(metadata.entry(manifest?).ok()?, &mut reader, start)?;
    let result = identity(&bytes)?;
    (result.name != "Claude" || bytes.len() <= 512 * 1024).then_some(result)
}

fn part<'a>(
    entry: ZipFileEntry<'a>,
    reader: &'a mut (impl Read + Seek),
    directory: u64,
) -> Option<Vec<u8>> {
    let size = entry.size();
    let compressed = entry.compressed_size();
    if !entry.is_file()
        || entry.encrypted()
        || !matches!(
            entry.compression(),
            CompressionMethod::Stored | CompressionMethod::Deflated
        )
        || !(1..=MIB).contains(&size)
        || !(1..=2 * MIB).contains(&compressed)
        || entry.header_start() >= directory
    {
        return None;
    }
    let options = ZipReadOptions::new().enforce_header_consistency(true);
    let body = entry.with_reader(reader, options).ok()?;
    if body.data_start()?.checked_add(compressed)? > directory {
        return None;
    }
    // Read through EOF for the CRC check, independently bounding inflated data.
    let mut bytes = Vec::with_capacity(size as usize);
    body.take(size + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == size).then_some(bytes)
}

fn decode(bytes: &[u8]) -> Option<String> {
    let (raw, encoding) = match bytes {
        [0xff, 0xfe, rest @ ..] => (rest, "utf-16le"),
        [0xfe, 0xff, rest @ ..] => (rest, "utf-16be"),
        [b'<', 0, ..] => (bytes, "utf-16le"),
        [0, b'<', ..] => (bytes, "utf-16be"),
        _ => (
            bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes),
            "utf-8",
        ),
    };
    let xml = if encoding == "utf-8" {
        std::str::from_utf8(raw).ok()?.to_owned()
    } else {
        let units = raw.as_chunks::<2>();
        if !units.1.is_empty() {
            return None;
        }
        let word = if encoding == "utf-16le" {
            u16::from_le_bytes
        } else {
            u16::from_be_bytes
        };
        char::decode_utf16(units.0.iter().copied().map(word))
            .collect::<Result<String, _>>()
            .ok()?
    };
    // roxmltree receives decoded text and cannot check the declared encoding.
    if let Some(decl) = xml.strip_prefix("<?xml ")
        && let Some((_, value)) = decl.split_once("?>")?.0.split_once("encoding")
    {
        let value = value.trim_start().strip_prefix('=')?.trim_start();
        let quote = value.chars().next()?;
        let name = value.strip_prefix(quote)?.split_once(quote)?.0;
        let compatible = name.eq_ignore_ascii_case(encoding)
            || (encoding != "utf-8" && name.eq_ignore_ascii_case("utf-16"));
        if !compatible {
            return None;
        }
    }
    Some(xml)
}

fn identity(bytes: &[u8]) -> Option<Manifest> {
    let xml = decode(bytes)?;
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: 32_768,
        entity_resolver: None,
    };
    let doc = Document::parse_with_options(&xml, options).ok()?;
    let package = doc.root_element();
    if !package.has_tag_name((FOUNDATION, "Package")) {
        return None;
    }
    let mut identities = package.children().filter(|n| n.has_tag_name("Identity"));
    let id = identities.next()?;
    if identities.next().is_some() || id.tag_name().namespace() != Some(FOUNDATION) {
        return None;
    }
    // A local-name-only attribute lookup would also accept e.g. ext:Publisher.
    // Keep XML-decoded values intact: the publisher ID depends on exact UTF-16.
    let field = |name: &str| {
        let mut matches = id.attributes().filter(|a| a.name() == name);
        let attr = matches.next()?;
        let value = attr.value();
        (matches.next().is_none()
            && attr.namespace().is_none()
            && !value.trim().is_empty()
            && value.len() <= 4096)
            .then(|| value.to_owned())
    };
    Some(Manifest {
        name: field("Name")?,
        version: field("Version")?,
        architecture: field("ProcessorArchitecture")?,
        publisher: field("Publisher")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    const ID: &str = r#"<Identity Name="Claude" Version="2.005.3.0" ProcessorArchitecture="ARM64" Publisher="CN=&quot;星芒 &amp; Co&quot;, O=Example "/>"#;

    fn xml(id: &str) -> String {
        format!(r#"<Package xmlns="{FOUNDATION}" xmlns:e="urn:extension">{id}</Package>"#)
    }

    fn package(parts: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(method);
        for &(name, bytes) in parts {
            zip.start_file(name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn inspect_bytes(bytes: &[u8]) -> Result<Manifest, Failure> {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.msix");
        std::fs::write(&path, bytes).unwrap();
        let mut file = File::open(path).unwrap();
        file.seek(SeekFrom::End(0)).unwrap();
        let result = read(&mut file);
        assert_eq!(file.stream_position().unwrap(), bytes.len() as u64);
        result
    }

    fn signed(xml: &[u8]) -> Result<Manifest, Failure> {
        inspect_bytes(&package(
            &[(MANIFEST, xml), (SIGNATURE, b"fixture")],
            CompressionMethod::Deflated,
        ))
    }

    #[test]
    fn reads_only_root_parts_and_preserves_xml_values() {
        let body = xml(&format!("<e:Container>{ID}</e:Container>{ID}"));
        let bytes = package(
            &[
                ("assets/AppxManifest.xml", b"ignored"),
                ("APPXMANIFEST.XML", body.as_bytes()),
                ("appxsignature.P7X", b"fixture"),
            ],
            CompressionMethod::Stored,
        );
        let result = inspect_bytes(&bytes).unwrap();
        assert_eq!(result.name, "Claude");
        assert_eq!(result.version, "2.005.3.0");
        assert_eq!(result.architecture, "ARM64");
        assert_eq!(result.publisher, "CN=\"星芒 & Co\", O=Example ");
    }

    #[test]
    fn accepts_prefixed_xml_and_strict_utf_encodings() {
        let body = format!(
            r#"<p:Package xmlns:p="{FOUNDATION}">{}</p:Package>"#,
            ID.replace("<Identity", "<p:Identity")
        );
        let utf8 = format!("\u{feff}<?xml version='1.0' encoding='UTF-8'?>{body}");
        assert_eq!(signed(utf8.as_bytes()).unwrap().name, "Claude");
        let utf16 = format!("\u{feff}<?xml version='1.0' encoding='UTF-16'?>{body}");
        for word in [u16::to_le_bytes, u16::to_be_bytes] {
            let bytes: Vec<_> = utf16.encode_utf16().flat_map(word).collect();
            assert_eq!(signed(&bytes).unwrap().architecture, "ARM64");
            assert!(signed(&bytes[..bytes.len() - 1]).is_err());
        }
        assert!(signed(utf16.as_bytes()).is_err());
        assert!(signed(b"\xff\xfe\0\xd8").is_err());
    }

    #[test]
    fn rejects_missing_ambiguous_and_malformed_identities() {
        for bad in [
            xml(""),
            xml(&format!("{ID}{ID}")),
            xml(&format!("<e:Container>{ID}</e:Container>")),
            xml(&ID.replace("<Identity", "<e:Identity")),
            xml(&ID.replace("Publisher=", "e:Publisher=")),
            xml(&ID.replace("Name=", "e:Name='other' Name=")),
            xml(&ID.replace("ARM64", " ")),
            xml(ID).replace(FOUNDATION, "urn:other"),
            format!("<!DOCTYPE Package>{}", xml(ID)),
        ] {
            assert!(matches!(
                signed(bad.as_bytes()),
                Err(Failure::InvalidSignature)
            ));
        }
    }

    #[test]
    fn requires_unique_nonempty_parts_and_consistent_headers() {
        let document = xml(ID);
        let manifest = (MANIFEST, document.as_bytes());
        let signature = (SIGNATURE, b"fixture".as_slice());
        for bad in [
            vec![manifest],
            vec![signature],
            vec![manifest, (SIGNATURE, b"")],
            vec![manifest, ("assets/AppxSignature.p7x", b"nested")],
            vec![manifest, signature, ("appxmanifest.xml", manifest.1)],
            vec![manifest, signature, ("APPXSIGNATURE.P7X", b"other")],
        ] {
            assert!(inspect_bytes(&package(&bad, CompressionMethod::Stored)).is_err());
        }
        let bytes = package(&[manifest, signature], CompressionMethod::Stored);
        for value in [MANIFEST, "fixture"] {
            let mut bad = bytes.clone();
            let at = bad
                .windows(value.len())
                .position(|w| w == value.as_bytes())
                .unwrap();
            bad[at] ^= 1;
            assert!(inspect_bytes(&bad).is_err());
        }
        let mut short_count = bytes;
        let count = short_count.len() - 14;
        short_count[count..count + 4].fill(0xff);
        assert!(inspect_bytes(&short_count).is_err());
    }

    #[test]
    fn reads_fixed_zip64_records_and_rejects_unbounded_metadata() {
        let mut bytes = package(
            &[(MANIFEST, xml(ID).as_bytes()), (SIGNATURE, b"fixture")],
            CompressionMethod::Stored,
        );
        let mut end = bytes.split_off(bytes.len() - 22);
        let position = bytes.len();
        let mut records = [0u8; 76];
        records[..4].copy_from_slice(b"PK\x06\x06");
        records[4] = 44;
        records[12] = 45;
        records[14] = 45;
        records[24] = 2;
        records[32] = 2;
        records[40..44].copy_from_slice(&end[12..16]);
        records[48..52].copy_from_slice(&end[16..20]);
        records[56..60].copy_from_slice(b"PK\x06\x07");
        records[64..72].copy_from_slice(&(position as u64).to_le_bytes());
        records[72] = 1;
        end[8..20].fill(0xff);
        bytes.extend_from_slice(&records);
        bytes.extend_from_slice(&end);
        assert_eq!(inspect_bytes(&bytes).unwrap().name, "Claude");
        for field in [4, 24, 40, 48, 64] {
            let mut bad = bytes.clone();
            bad[position + field..position + field + 8].fill(0xff);
            assert!(inspect_bytes(&bad).is_err());
        }
    }

    #[test]
    fn caps_inflated_bytes_and_preserves_per_product_limits() {
        let padded = format!("{}{}", xml(ID), " ".repeat(512 * 1024));
        assert!(signed(padded.as_bytes()).is_err());
        let codex = padded.replace("Claude", "OpenAI.Codex");
        assert_eq!(signed(codex.as_bytes()).unwrap().name, "OpenAI.Codex");
        let oversized = codex + &" ".repeat(512 * 1024);
        assert!(signed(oversized.as_bytes()).is_err());
    }
}
