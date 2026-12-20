//! Check container boundaries before asking a decoder for its first frame.
//! A successful first-frame decode alone need not consume a file's tail.
use crate::MediaError::{self, Animated, InvalidImage};

fn take<'a>(input: &mut &'a [u8], count: usize) -> Result<&'a [u8], MediaError> {
    let (part, rest) = input.split_at_checked(count).ok_or(InvalidImage)?;
    *input = rest;
    Ok(part)
}

fn word<const N: usize>(input: &mut &[u8]) -> Result<[u8; N], MediaError> {
    let (value, rest) = input.split_first_chunk::<N>().ok_or(InvalidImage)?;
    *input = rest;
    Ok(*value)
}

pub(super) fn png(bytes: &[u8]) -> Result<(), MediaError> {
    let mut chunks = bytes
        .strip_prefix(b"\x89PNG\r\n\x1a\n")
        .ok_or(InvalidImage)?;
    let mut has_data = false;
    let mut after_data = false;
    while !chunks.is_empty() {
        let first = chunks.len() == bytes.len() - 8;
        let length = u32::from_be_bytes(word(&mut chunks)?) as usize;
        let chunk = take(&mut chunks, length.checked_add(4).ok_or(InvalidImage)?)?;
        if crc32fast::hash(chunk) != u32::from_be_bytes(word(&mut chunks)?) {
            return Err(InvalidImage);
        }
        let kind = &chunk[..4];
        if first != (kind == b"IHDR") {
            return Err(InvalidImage);
        }
        match kind {
            b"acTL" | b"fcTL" | b"fdAT" => return Err(Animated),
            b"IDAT" if after_data => return Err(InvalidImage),
            b"IDAT" => has_data = true,
            b"IEND" if has_data && length == 0 && chunks.is_empty() => return Ok(()),
            b"IEND" => return Err(InvalidImage),
            _ if has_data => after_data = true,
            _ => {}
        }
    }
    Err(InvalidImage)
}

// Skip length-delimited metadata (including embedded JPEG thumbnails). Only
// inside a scan are stuffed FF bytes and restart markers part of the data.
pub(super) fn jpeg(bytes: &[u8]) -> Result<(), MediaError> {
    let mut input = bytes.strip_prefix(&[0xff, 0xd8]).ok_or(InvalidImage)?;
    let mut in_scan = false;
    let mut has_data = false;
    loop {
        if in_scan {
            let offset = input.iter().position(|&b| b == 0xff).ok_or(InvalidImage)?;
            has_data |= offset != 0;
            input = &input[offset..];
        }
        if input.first() != Some(&0xff) {
            return Err(InvalidImage);
        }
        while let Some(rest) = input.strip_prefix(&[0xff]) {
            input = rest;
        }
        let [marker] = word::<1>(&mut input)?;
        match marker {
            0x00 | 0xd0..=0xd7 if in_scan => {
                has_data |= marker == 0;
                continue;
            }
            0xd9 if has_data && input.is_empty() => return Ok(()),
            0x00 | 0xd0..=0xd9 => return Err(InvalidImage),
            0x01 => continue,
            _ => {}
        }
        let length = usize::from(u16::from_be_bytes(word(&mut input)?));
        take(&mut input, length.checked_sub(2).ok_or(InvalidImage)?)?;
        in_scan = marker == 0xda;
    }
}

pub(super) fn webp(bytes: &[u8]) -> Result<(), MediaError> {
    let mut input = bytes.strip_prefix(b"RIFF").ok_or(InvalidImage)?;
    let riff_length = u32::from_le_bytes(word(&mut input)?) as usize;
    if riff_length != input.len() {
        return Err(InvalidImage);
    }
    let mut chunks = input.strip_prefix(b"WEBP").ok_or(InvalidImage)?;
    let mut canvas = None;
    let mut frame = None;
    while !chunks.is_empty() {
        let first = chunks.len() == bytes.len() - 12;
        let kind = word::<4>(&mut chunks)?;
        let length = u32::from_le_bytes(word(&mut chunks)?) as usize;
        let data = take(&mut chunks, length)?;
        if length % 2 == 1 && word::<1>(&mut chunks)? != [0] {
            return Err(InvalidImage);
        }
        match &kind {
            b"ANIM" | b"ANMF" => return Err(Animated),
            b"VP8X" => {
                if !first || data.len() != 10 {
                    return Err(InvalidImage);
                }
                if data[0] & 0x02 != 0 {
                    return Err(Animated);
                }
                let width = u32::from_le_bytes([data[4], data[5], data[6], 0]) + 1;
                let height = u32::from_le_bytes([data[7], data[8], data[9], 0]) + 1;
                canvas = Some((width, height));
            }
            b"VP8 " | b"VP8L" if frame.is_some() => return Err(InvalidImage),
            b"VP8 " => {
                let [_, _, _, 0x9d, 1, 0x2a, w0, w1, h0, h1, ..] = *data else {
                    return Err(InvalidImage);
                };
                let width = u32::from(u16::from_le_bytes([w0, w1]) & 0x3fff);
                let height = u32::from(u16::from_le_bytes([h0, h1]) & 0x3fff);
                frame = Some((width, height));
            }
            b"VP8L" => {
                let [0x2f, a, b, c, d, ..] = *data else {
                    return Err(InvalidImage);
                };
                let header = u32::from_le_bytes([a, b, c, d]);
                frame = Some(((header & 0x3fff) + 1, ((header >> 14) & 0x3fff) + 1));
            }
            _ => {}
        }
    }

    // Extended WebP reports the canvas size in its header. A lossy decoder
    // can allocate the inner VP8 frame before comparing it to that canvas.
    let frame = frame.ok_or(InvalidImage)?;
    if canvas.is_some_and(|size| size != frame) {
        return Err(InvalidImage);
    }
    Ok(())
}
