use super::*;
use image::codecs::{jpeg::JpegEncoder, png::PngEncoder, webp::WebPEncoder};
use image::{ExtendedColorType, ImageEncoder};

mod editing;

const BLACK_PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
const BLACK_ID: &str = "431ced6916a2a21a156e38701afe55bbd7f88969fbbfc56d7fe099d47f265460";
const RGBA: [u8; 8] = [233, 127, 12, 77, 0, 245, 0, 255];

fn png() -> Vec<u8> {
    BASE64_STANDARD.decode(BLACK_PNG).unwrap()
}

fn jpeg() -> Vec<u8> {
    let mut bytes = Vec::new();
    JpegEncoder::new(&mut bytes)
        .write_image(&[128; 6], 2, 1, ExtendedColorType::Rgb8)
        .unwrap();
    bytes
}

fn webp() -> Vec<u8> {
    let mut bytes = Vec::new();
    WebPEncoder::new_lossless(&mut bytes)
        .write_image(&RGBA, 2, 1, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

#[test]
fn preserves_original_and_shares_both_buffers_without_logging_them() {
    let picture = Picture::from_base64(BLACK_PNG, "image/png", BLACK_ID).unwrap();
    assert_eq!(picture.id(), BLACK_ID);
    assert_eq!(picture.mime(), "image/png");
    assert_eq!(picture.size(), (1, 1));
    assert_eq!(picture.encoded(), BLACK_PNG);
    assert_eq!(picture.original(), png());
    assert_eq!(picture.preview(), (&[0, 0, 0, 255][..], 1, 1));

    let copy = picture.clone();
    assert!(std::ptr::eq(picture.original(), copy.original()));
    assert!(std::ptr::eq(picture.preview().0, copy.preview().0));
    assert_eq!(copy, Picture::decode(png()).unwrap());
    let debug = format!("{picture:?}");
    assert!(!debug.contains(BLACK_PNG));
    assert!(!debug.contains("[137, 80"));
    assert!(!debug.contains("[0, 0, 0, 255]"));
}

#[test]
fn checks_declared_format_and_digest_and_requires_standard_base64() {
    assert_eq!(
        Picture::from_base64(BLACK_PNG, "image/jpeg", BLACK_ID),
        Err(MediaError::MimeMismatch)
    );
    assert_eq!(
        Picture::from_base64(BLACK_PNG, "image/png", &"0".repeat(64)),
        Err(MediaError::HashMismatch)
    );
    for invalid in [
        "!",
        "data:image/png;base64,AAAA",
        BLACK_PNG.trim_end_matches('='),
    ] {
        assert_eq!(
            Picture::from_base64(invalid, "image/png", BLACK_ID),
            Err(MediaError::InvalidBase64)
        );
    }
}

#[test]
fn rejects_large_inputs_before_trying_to_decode() {
    assert_eq!(
        Picture::decode(vec![0; MAX_IMAGE_BYTES + 1]),
        Err(MediaError::TooLarge)
    );
    let oversized = "A".repeat(MAX_BASE64_BYTES + 1);
    assert_eq!(
        Picture::from_base64(&oversized, "image/png", BLACK_ID),
        Err(MediaError::TooLarge)
    );
}

#[test]
fn reads_jpeg_and_static_webp_and_keeps_straight_alpha() {
    for (bytes, mime) in [(jpeg(), "image/jpeg"), (webp(), "image/webp")] {
        let image = Picture::decode(bytes.clone()).unwrap();
        assert_eq!(image.mime(), mime);
        assert_eq!(image.size(), (2, 1));
        assert_eq!(image.original(), bytes);
        let (rgba, width, height) = image.preview();
        assert_eq!((width, height, rgba.len()), (2, 1, 8));
        if mime == "image/webp" {
            assert_eq!(rgba, RGBA);
        } else {
            assert_eq!((rgba[3], rgba[7]), (255, 255));
        }
    }
}

#[test]
fn rotates_only_the_preview_and_reports_display_dimensions() {
    // Little-endian TIFF, one Orientation entry (6 = 90 degrees clockwise).
    let exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
    let mut png = Vec::new();
    let mut encoder = PngEncoder::new(&mut png);
    encoder.set_exif_metadata(exif.to_vec()).unwrap();
    encoder
        .write_image(&RGBA, 2, 1, ExtendedColorType::Rgba8)
        .unwrap();

    let mut webp = Vec::new();
    let mut encoder = WebPEncoder::new_lossless(&mut webp);
    encoder.set_exif_metadata(exif.to_vec()).unwrap();
    encoder
        .write_image(&RGBA, 2, 1, ExtendedColorType::Rgba8)
        .unwrap();

    let mut jpeg = Vec::new();
    let mut encoder = JpegEncoder::new(&mut jpeg);
    encoder.set_exif_metadata(exif.to_vec()).unwrap();
    encoder
        .write_image(&[128; 6], 2, 1, ExtendedColorType::Rgb8)
        .unwrap();

    for bytes in [png, webp, jpeg] {
        let image = Picture::decode(bytes.clone()).unwrap();
        assert_eq!(image.original(), bytes);
        assert_eq!(image.size(), (1, 2), "{}", image.mime());
        let (pixels, width, height) = image.preview();
        assert_eq!((width, height), (1, 2));
        if image.mime() != "image/jpeg" {
            assert_eq!(pixels, RGBA);
        }
    }
}

#[test]
fn bounds_the_preview_without_upscaling_or_distorting_it() {
    for (width, height, expected) in [(900, 450, (448, 224)), (1, 8192, (1, 448))] {
        let mut bytes = Vec::new();
        PngEncoder::new(&mut bytes)
            .write_image(
                &vec![33; (width * height) as usize],
                width,
                height,
                ExtendedColorType::L8,
            )
            .unwrap();
        let image = Picture::decode(bytes).unwrap();
        let (rgba, w, h) = image.preview();
        assert_eq!((w, h), expected);
        assert_eq!(rgba.len(), (w * h * 4) as usize);
        assert_eq!(image.size(), (width, height));
    }
}

fn png_header(width: u32, height: u32, depth: u8, color: u8) -> Vec<u8> {
    let mut bytes = png();
    bytes[16..20].copy_from_slice(&width.to_be_bytes());
    bytes[20..24].copy_from_slice(&height.to_be_bytes());
    bytes[24] = depth;
    bytes[25] = color;
    let crc = crc32fast::hash(&bytes[12..29]);
    bytes[29..33].copy_from_slice(&crc.to_be_bytes());
    bytes
}

#[test]
fn bounds_edges_pixels_and_output_bytes_before_reading_the_frame() {
    for (w, h) in [(8193, 1), (1, 8193), (8000, 4001)] {
        assert_eq!(
            Picture::decode(png_header(w, h, 8, 6)),
            Err(MediaError::Dimensions)
        );
    }
    assert_eq!(
        Picture::decode(png_header(8000, 4000, 16, 6)),
        Err(MediaError::MemoryLimit)
    );
}

#[test]
fn rejects_bad_pixels_even_when_png_chunk_checksums_are_valid() {
    let mut bytes = png();
    bytes[41] = 0;
    let crc = crc32fast::hash(&bytes[37..52]);
    bytes[52..56].copy_from_slice(&crc.to_be_bytes());
    assert_eq!(Picture::decode(bytes), Err(MediaError::InvalidImage));
}

#[test]
fn rejects_apng_and_animation_chunks_even_after_the_default_frame() {
    for position in [33, 56] {
        let mut bytes = png();
        let mut chunk = b"\0\0\0\x08acTL\0\0\0\x02\0\0\0\0".to_vec();
        let crc = crc32fast::hash(&chunk[4..]);
        chunk.extend(crc.to_be_bytes());
        bytes.splice(position..position, chunk);
        assert_eq!(Picture::decode(bytes), Err(MediaError::Animated));
    }
}

fn set_riff_size(bytes: &mut [u8]) {
    let length = (bytes.len() - 8) as u32;
    bytes[4..8].copy_from_slice(&length.to_le_bytes());
}

#[test]
fn rejects_webp_animation_flags_and_chunks_even_when_they_disagree() {
    let mut flagged = webp();
    flagged.splice(12..12, *b"VP8X\x0a\0\0\0\x12\0\0\0\x01\0\0\0\0\0");
    set_riff_size(&mut flagged);
    assert_eq!(Picture::decode(flagged), Err(MediaError::Animated));

    let mut hidden = webp();
    hidden.extend(b"ANMF\0\0\0\0");
    set_riff_size(&mut hidden);
    assert_eq!(Picture::decode(hidden), Err(MediaError::Animated));
}

#[test]
fn rejects_webp_with_different_canvas_and_frame_dimensions() {
    let mut bytes = webp();
    bytes.splice(12..12, *b"VP8X\x0a\0\0\0\x10\0\0\0\0\0\0\0\0\0");
    set_riff_size(&mut bytes);
    assert_eq!(Picture::decode(bytes), Err(MediaError::InvalidImage));
}

#[test]
fn rejects_unsupported_truncated_and_concatenated_files() {
    for data in [b"".as_slice(), b"GIF89a", b"<svg/>", b"not an image"] {
        assert!(Picture::decode(data.to_vec()).is_err());
    }
    for bytes in [png(), jpeg(), webp()] {
        for end in 0..bytes.len() {
            assert!(Picture::decode(bytes[..end].to_vec()).is_err());
        }
        assert!(Picture::decode(bytes.repeat(2)).is_err());
    }
}

#[test]
fn rejects_corrupt_chunk_lengths_and_trailing_checksums() {
    let mut bad_crc = png();
    *bad_crc.last_mut().unwrap() ^= 1;
    let mut oversized_png = png();
    oversized_png[33..37].fill(0xff);
    let mut oversized_webp = webp();
    oversized_webp[16..20].fill(0xff);
    let mut short_jpeg = jpeg();
    short_jpeg[4..6].fill(0);
    for bytes in [bad_crc, oversized_png, oversized_webp, short_jpeg] {
        assert_eq!(Picture::decode(bytes), Err(MediaError::InvalidImage));
    }
}

#[test]
fn embedded_jpeg_end_marker_in_metadata_is_not_the_outer_end() {
    let mut bytes = jpeg();
    bytes.splice(2..2, [0xff, 0xfe, 0, 4, 0xff, 0xd9]);
    assert_eq!(Picture::decode(bytes).unwrap().size(), (2, 1));
}
