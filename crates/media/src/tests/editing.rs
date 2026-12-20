use super::*;
use image::metadata::Orientation;
use image::{ColorType, ImageBuffer, Rgba};

use Transform::{FlipHorizontal, FlipVertical, Rotate90, Rotate270};

const PIXELS: [[u8; 4]; 6] = [
    [53, 17, 79, 0],
    [12, 98, 83, 1],
    [33, 72, 10, 19],
    [240, 0, 255, 128],
    [5, 69, 221, 254],
    [71, 222, 131, 255],
];

fn oriented_png(orientation: u8) -> Vec<u8> {
    let mut exif = *b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x01\0\0\0\0\0\0\0";
    exif[18] = orientation;
    let mut bytes = Vec::new();
    let mut encoder = PngEncoder::new(&mut bytes);
    encoder.set_exif_metadata(exif.to_vec()).unwrap();
    encoder
        .write_image(PIXELS.as_flattened(), 3, 2, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

#[test]
fn edits_preserve_every_channel_and_leave_the_original_unchanged() {
    let original = oriented_png(1);
    let picture = Picture::decode(original.clone()).unwrap();
    let id = picture.id().to_owned();
    for (operation, order, size) in [
        (Rotate90, [3, 0, 4, 1, 5, 2], (2, 3)),
        (Rotate270, [2, 5, 1, 4, 0, 3], (2, 3)),
        (FlipHorizontal, [2, 1, 0, 5, 4, 3], (3, 2)),
        (FlipVertical, [3, 4, 5, 0, 1, 2], (3, 2)),
    ] {
        let edited = picture.transform(operation).unwrap();
        let expected = order.map(|i| PIXELS[i]);
        assert_eq!(edited.preview().0, expected.as_flattened(), "{operation:?}");
        assert_eq!(edited.size(), size);
        assert_eq!(edited.mime(), "image/png");
        assert_eq!(edited.extension(), "png");
        assert_ne!(edited.id(), id);
        assert_eq!(Picture::decode(edited.original().to_vec()).unwrap(), edited);
    }
    assert_eq!(picture.id(), id);
    assert_eq!(picture.original(), original);
    assert_eq!(picture.preview().0, PIXELS.as_flattened());
}

#[test]
fn edits_match_the_display_for_all_eight_exif_orientations() {
    let source = RgbaImage::from_raw(3, 2, PIXELS.concat()).unwrap();
    for exif in 1..=8 {
        let picture = Picture::decode(oriented_png(exif)).unwrap();
        let mut upright = DynamicImage::ImageRgba8(source.clone());
        upright.apply_orientation(Orientation::from_exif(exif).unwrap());
        for (operation, expected) in [
            (Rotate90, upright.rotate90()),
            (Rotate270, upright.rotate270()),
            (FlipHorizontal, upright.fliph()),
            (FlipVertical, upright.flipv()),
        ] {
            let edited = picture.transform(operation).unwrap();
            let mut decoder = PngDecoder::new(Cursor::new(edited.original())).unwrap();
            assert!(decoder.exif_metadata().unwrap().is_none());
            let actual = DynamicImage::from_decoder(decoder).unwrap();
            assert_eq!(actual, expected, "EXIF {exif}, {operation:?}");
        }
    }
}

#[test]
fn edits_use_full_resolution_and_keep_sixteen_bit_samples() {
    let pixels = ImageBuffer::from_fn(513, 4, |x, y| {
        let n = (x + 513 * y) as u16;
        Rgba([n, 65535 - n, 0x1234, n * 17])
    });
    let raster = DynamicImage::ImageRgba16(pixels);
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(raster.as_bytes(), 513, 4, ExtendedColorType::Rgba16)
        .unwrap();
    let picture = Picture::decode(bytes).unwrap();
    assert_eq!(picture.preview().1, MAX_PREVIEW_EDGE);
    let edited = picture.transform(Rotate90).unwrap();
    assert_eq!(edited.size(), (4, 513));
    assert_eq!(edited.preview().2, MAX_PREVIEW_EDGE);
    let actual = decode_raster(edited.original(), ImageFormat::Png).unwrap();
    assert_eq!(actual.pixels.color(), ColorType::Rgba16);
    assert_eq!(actual.pixels, raster.rotate90());
    let restored = edited.transform(Rotate270).unwrap();
    let actual = decode_raster(restored.original(), ImageFormat::Png).unwrap();
    assert_eq!(actual.pixels, raster);
}

#[test]
fn suggested_extensions_match_original_bytes_and_every_edit_outputs_png() {
    for (original, extension) in [(png(), "png"), (jpeg(), "jpg"), (webp(), "webp")] {
        let picture = Picture::decode(original.clone()).unwrap();
        assert_eq!(picture.extension(), extension);
        let edited = picture.transform(FlipVertical).unwrap();
        assert_eq!(edited.extension(), "png");
        assert_eq!(edited.mime(), "image/png");
        // Each fixture is exactly one row, so a vertical flip preserves it.
        assert_eq!(edited.preview(), picture.preview());
        assert_eq!(picture.original(), original);
    }
}
