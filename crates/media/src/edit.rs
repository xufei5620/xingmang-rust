//! Crop and split in display pixels. The source raster is decoded once per
//! operation, and PNG encoding only needs one output row at a time.

use std::io::Write;

use crate::transform::{PngOutput, source_position};
use crate::{
    MAX_DECODE_BYTES, MAX_IMAGE_BYTES, MAX_IMAGE_EDGE, MAX_IMAGE_PIXELS, MediaError, Picture,
    Raster, decode_raster,
};

/// Applies to the output of a crop or each grid cell, independently of input size.
pub const MAX_EDIT_EDGE: u32 = 4096;

/// An integer rectangle in the upright, full-resolution image. The right and
/// bottom edges are exclusive. Coordinates are never silently clipped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl CropRect {
    fn validate(self, (width, height): (u32, u32)) -> Result<(), MediaError> {
        if self.width == 0
            || self.height == 0
            || self.x.checked_add(self.width).is_none_or(|end| end > width)
            || self
                .y
                .checked_add(self.height)
                .is_none_or(|end| end > height)
        {
            return Err(MediaError::InvalidCrop);
        }
        Ok(())
    }
}

/// A row-major grid of up to four rows and four columns. Padding surrounds the
/// whole image, while the gap separates adjacent cells. Both are in pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridSplit {
    pub rows: u32,
    pub columns: u32,
    pub gap: u32,
    pub padding: u32,
}

impl GridSplit {
    /// Validate every cell before decoding or writing any pixels. The preview
    /// and output use the same integer boundaries, including the last row/column.
    pub fn cells(self, (width, height): (u32, u32)) -> Result<Vec<CropRect>, MediaError> {
        if !(1..=MAX_IMAGE_EDGE).contains(&width)
            || !(1..=MAX_IMAGE_EDGE).contains(&height)
            || u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS
        {
            return Err(MediaError::Dimensions);
        }
        if !(1..=4).contains(&self.rows)
            || !(1..=4).contains(&self.columns)
            || self.gap > 512
            || self.padding > 512
        {
            return Err(MediaError::InvalidGrid);
        }
        let available = |size: u32, count: u32| {
            size.checked_sub(2 * self.padding + (count - 1) * self.gap)
                .filter(|&usable| usable >= count)
                .ok_or(MediaError::InvalidGrid)
        };
        let usable_width = available(width, self.columns)?;
        let usable_height = available(height, self.rows)?;
        let extent = |usable: u32, count: u32, i: u32| {
            let start = usable * i / count;
            let end = usable * (i + 1) / count;
            (self.padding + start + i * self.gap, end - start)
        };

        // Non-overlapping rectangles bound the total area by the validated
        // source area. Only the per-cell output limit needs an additional check.
        let mut cells = Vec::with_capacity((self.rows * self.columns) as usize);
        for row in 0..self.rows {
            let (y, height) = extent(usable_height, self.rows, row);
            for column in 0..self.columns {
                let (x, width) = extent(usable_width, self.columns, column);
                check_output((width, height))?;
                cells.push(CropRect {
                    x,
                    y,
                    width,
                    height,
                });
            }
        }
        Ok(cells)
    }
}

fn check_output((width, height): (u32, u32)) -> Result<(), MediaError> {
    if !(1..=MAX_EDIT_EDGE).contains(&width) || !(1..=MAX_EDIT_EDGE).contains(&height) {
        return Err(MediaError::EditDimensions);
    }
    Ok(())
}

impl Picture {
    /// Crop in upright source pixels, then resize to exactly (width, height).
    /// Pass the rectangle's own dimensions to preserve every sample, including
    /// invisible RGB. A full-image rectangle performs a resize without cropping.
    pub fn crop(&self, rect: CropRect, output: (u32, u32)) -> Result<Self, MediaError> {
        rect.validate(self.size())?;
        check_output(output)?;
        let raster = decode_raster(self.original(), self.0.format)?;
        let bytes = raster.crop_png(rect, output, MAX_IMAGE_BYTES)?;
        drop(raster);
        Self::decode(bytes)
    }

    /// Select one zero-based row-major cell, or return all cells in row-major
    /// order. A failure anywhere returns no partial batch.
    pub fn split_grid(
        &self,
        grid: GridSplit,
        selected: Option<usize>,
    ) -> Result<Vec<Self>, MediaError> {
        let cells = grid.cells(self.size())?;
        let cells = match selected {
            Some(index) => {
                std::slice::from_ref(cells.get(index).ok_or(MediaError::InvalidGridCell)?)
            }
            None => cells.as_slice(),
        };
        let raster = decode_raster(self.original(), self.0.format)?;
        let encoded = raster.grid_pngs(cells, MAX_IMAGE_BYTES)?;
        encoded.into_iter().map(Self::decode).collect()
    }
}

impl Raster {
    // Consume the source before decoding any output. One shared byte budget
    // prevents multiplying the maximum PNG allocation by the number of cells.
    fn grid_pngs(
        self,
        cells: &[CropRect],
        mut remaining: usize,
    ) -> Result<Vec<Vec<u8>>, MediaError> {
        let mut encoded = Vec::with_capacity(cells.len());
        for &rect in cells {
            let bytes = self
                .crop_png(rect, (rect.width, rect.height), remaining)
                .map_err(|error| match error {
                    MediaError::TooLarge if cells.len() > 1 => MediaError::EditTooLarge,
                    other => other,
                })?;
            remaining -= bytes.len();
            encoded.push(bytes);
        }
        Ok(encoded)
    }

    fn crop_png(
        &self,
        rect: CropRect,
        size: (u32, u32),
        limit: usize,
    ) -> Result<Vec<u8>, MediaError> {
        let color = self.pixels.color();
        if u64::from(size.0) * u64::from(size.1) * u64::from(color.bytes_per_pixel())
            > MAX_DECODE_BYTES
        {
            return Err(MediaError::MemoryLimit);
        }
        let mut output = PngOutput {
            bytes: Vec::new(),
            limit,
            failure: None,
        };
        let result = self.write_crop(rect, size, &mut output);
        // Preserve a budget error even when the PNG writer encountered it
        // during finalization and did not propagate it through finish().
        if let Some(error) = output.failure {
            return Err(error);
        }
        result.map_err(|_| MediaError::Encoding)?;
        Ok(output.bytes)
    }

    fn write_crop(
        &self,
        rect: CropRect,
        (width, height): (u32, u32),
        output: &mut PngOutput,
    ) -> Result<(), png::EncodingError> {
        let color = self.pixels.color();
        let mut encoder = png::Encoder::new(output, width, height);
        encoder.set_color(match (color.has_color(), color.has_alpha()) {
            (false, false) => png::ColorType::Grayscale,
            (false, true) => png::ColorType::GrayscaleAlpha,
            (true, false) => png::ColorType::Rgb,
            (true, true) => png::ColorType::Rgba,
        });
        let sample_bytes = color.bytes_per_pixel() / color.channel_count();
        encoder.set_depth(match sample_bytes {
            1 => png::BitDepth::Eight,
            2 => png::BitDepth::Sixteen,
            _ => return Err(png::EncodingError::LimitsExceeded),
        });
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        let mut stream = writer.stream_writer()?;
        let stride = usize::from(color.bytes_per_pixel());
        let mut row = vec![0; width as usize * stride];
        let source = self.pixels.as_bytes();
        let raw = (self.pixels.width(), self.pixels.height());
        let pixel = |x, y| {
            let (x, y) = source_position(self.orientation, raw, rect.x + x, rect.y + y);
            let offset = (y * raw.0 + x) as usize * stride;
            &source[offset..offset + stride]
        };
        let columns = ((width, height) != (rect.width, rect.height)).then(|| {
            (0..width)
                .map(|x| Span::new(x, rect.width, width))
                .collect::<Vec<_>>()
        });
        for y in 0..height {
            if let Some(columns) = &columns {
                let vertical = Span::new(y, rect.height, height);
                for (&horizontal, dest) in columns.iter().zip(row.chunks_exact_mut(stride)) {
                    resample(horizontal, vertical, &pixel, color, dest);
                }
            } else if self.orientation == image::metadata::Orientation::NoTransforms {
                let start = ((rect.y + y) * raw.0 + rect.x) as usize * stride;
                let end = start + row.len();
                row.copy_from_slice(&source[start..end]);
            } else {
                for (x, dest) in row.chunks_exact_mut(stride).enumerate() {
                    dest.copy_from_slice(pixel(x as u32, y));
                }
            }
            if cfg!(target_endian = "little") && sample_bytes == 2 {
                for sample in row.as_chunks_mut::<2>().0 {
                    sample.swap(0, 1);
                }
            }
            stream.write_all(&row)?;
        }
        stream.finish()?;
        writer.finish()
    }
}

/// The exact support of one output pixel along one axis. Lengths are integer
/// multiples of 1 / unit of a source pixel. Shrinking averages the covered
/// area. Enlarging interpolates between pixel centres, clamped inside the crop.
#[derive(Clone, Copy)]
struct Span {
    start: u32,
    end: u32,
    unit: u32,
}

impl Span {
    fn new(index: u32, input: u32, output: u32) -> Self {
        if output <= input {
            let start = index * input;
            return Self {
                start,
                end: start + input,
                unit: output,
            };
        }
        let unit = 2 * output;
        let start = ((2 * index + 1) * input)
            .saturating_sub(output)
            .min((input - 1) * unit);
        Self {
            start,
            end: start + unit,
            unit,
        }
    }

    fn samples(self) -> impl Iterator<Item = (u32, u64)> {
        (self.start / self.unit..self.end.div_ceil(self.unit)).map(move |i| {
            let overlap = self.end.min((i + 1) * self.unit) - self.start.max(i * self.unit);
            (i, u64::from(overlap))
        })
    }
}

fn resample<'a>(
    horizontal: Span,
    vertical: Span,
    pixel: &impl Fn(u32, u32) -> &'a [u8],
    color: image::ColorType,
    dest: &mut [u8],
) {
    let channels = usize::from(color.channel_count());
    let colors = channels - usize::from(color.has_alpha());
    let wide = dest.len() != channels;
    let read = |src: &[u8], channel: usize| {
        if wide {
            u64::from(u16::from_ne_bytes([src[2 * channel], src[2 * channel + 1]]))
        } else {
            u64::from(src[channel])
        }
    };
    // Each axis has total weight <= 8192. Even 16-bit premultiplied
    // samples therefore need fewer than 59 bits for the full weighted sum.
    let mut sums = [0_u64; 3];
    let mut alpha = 0_u64;
    for (y, wy) in vertical.samples() {
        for (x, wx) in horizontal.samples() {
            let source = pixel(x, y);
            let weight = wx
                * wy
                * if color.has_alpha() {
                    read(source, colors)
                } else {
                    1
                };
            alpha += weight;
            for (i, sum) in sums[..colors].iter_mut().enumerate() {
                *sum += weight * read(source, i);
            }
        }
    }
    let mut write = |channel: usize, value: u64| {
        if wide {
            dest[2 * channel..2 * channel + 2].copy_from_slice(&(value as u16).to_ne_bytes());
        } else {
            dest[channel] = value as u8;
        }
    };
    let area =
        u64::from(horizontal.end - horizontal.start) * u64::from(vertical.end - vertical.start);
    if color.has_alpha() {
        write(colors, (alpha + area / 2) / area);
    }
    // If every contributor is transparent, preserve the first sample's
    // hidden channels without bleeding them into partially opaque edges.
    let hidden = || {
        pixel(
            horizontal.start / horizontal.unit,
            vertical.start / vertical.unit,
        )
    };
    for (i, &sum) in sums[..colors].iter().enumerate() {
        let value = (sum + alpha / 2)
            .checked_div(alpha)
            .unwrap_or_else(|| read(hidden(), i));
        write(i, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MAX_PREVIEW_EDGE, Transform};
    use image::codecs::png::PngEncoder;
    use image::metadata::Orientation;
    use image::{ColorType, DynamicImage, ImageEncoder, ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    fn rect(x: u32, y: u32, width: u32, height: u32) -> CropRect {
        CropRect {
            x,
            y,
            width,
            height,
        }
    }

    fn grid(rows: u32, columns: u32, gap: u32, padding: u32) -> GridSplit {
        GridSplit {
            rows,
            columns,
            gap,
            padding,
        }
    }

    fn png(size: (u32, u32), color: ColorType, pixels: &[u8], orientation: u8) -> Picture {
        let mut bytes = Vec::new();
        let mut encoder = PngEncoder::new(&mut bytes);
        let mut exif = *b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x01\0\0\0\0\0\0\0";
        exif[18] = orientation;
        encoder.set_exif_metadata(exif.to_vec()).unwrap();
        encoder
            .write_image(pixels, size.0, size.1, color.into())
            .unwrap();
        Picture::decode(bytes).unwrap()
    }

    fn decoded(picture: &Picture) -> DynamicImage {
        assert_eq!(picture.mime(), "image/png");
        let raster = decode_raster(picture.original(), ImageFormat::Png).unwrap();
        assert_eq!(raster.orientation, Orientation::NoTransforms);
        raster.pixels
    }

    #[test]
    fn crops_and_grid_cells_are_in_display_coordinates_for_all_exif_orientations() {
        let raw = RgbaImage::from_fn(7, 5, |x, y| {
            let i = (y * 7 + x) as u8;
            Rgba([i, 255 - i, 100 + i, i * 7])
        });
        for exif in 1..=8 {
            let picture = png((7, 5), ColorType::Rgba8, raw.as_raw(), exif);
            let original = picture.original().to_vec();
            let mut upright = DynamicImage::ImageRgba8(raw.clone());
            upright.apply_orientation(Orientation::from_exif(exif).unwrap());
            let crop = picture.crop(rect(1, 2, 4, 3), (4, 3)).unwrap();
            let expected = upright.crop_imm(1, 2, 4, 3);
            assert_eq!(decoded(&crop), expected);
            let rotated = crop.transform(Transform::Rotate90).unwrap();
            assert_eq!(decoded(&rotated), expected.rotate90());
            let grid = grid(2, 2, 1, 0);
            let cells = grid.cells(picture.size()).unwrap();
            let parts = picture.split_grid(grid, None).unwrap();
            assert_eq!(parts.len(), 4);
            for (i, cell) in cells.iter().enumerate() {
                let expected = upright.crop_imm(cell.x, cell.y, cell.width, cell.height);
                assert_eq!(decoded(&parts[i]), expected);
                assert_eq!(
                    picture.split_grid(grid, Some(i)).unwrap(),
                    [parts[i].clone()]
                );
            }
            assert_eq!(picture.original(), original);
        }
    }

    #[test]
    fn crops_preserve_native_samples_beyond_the_preview_in_all_png_layouts() {
        for color in [
            ColorType::L8,
            ColorType::La8,
            ColorType::Rgb8,
            ColorType::Rgba8,
            ColorType::L16,
            ColorType::La16,
            ColorType::Rgb16,
            ColorType::Rgba16,
        ] {
            let stride = usize::from(color.bytes_per_pixel());
            let pixels: Vec<u8> = (0..513 * 3 * stride).map(|i| (i * 97) as u8).collect();
            let source = png((513, 3), color, &pixels, 1);
            assert_eq!(source.preview().1, MAX_PREVIEW_EDGE);
            let actual = decoded(&source.crop(rect(510, 2, 3, 1), (3, 1)).unwrap());
            assert_eq!(actual.color(), color);
            assert_eq!(actual.as_bytes(), &pixels[pixels.len() - 3 * stride..]);
            let enlarged = decoded(&source.crop(rect(512, 2, 1, 1), (5, 4)).unwrap());
            assert_eq!(enlarged.color(), color);
            assert_eq!(
                enlarged.as_bytes(),
                pixels[pixels.len() - stride..].repeat(20)
            );
        }
    }

    #[test]
    fn static_jpeg_and_webp_use_their_decoded_samples_and_output_png() {
        let source = DynamicImage::ImageRgba8(RgbaImage::from_fn(5, 3, |x, y| {
            Rgba([x as u8, y as u8, 157, 255])
        }));
        for format in [ImageFormat::Jpeg, ImageFormat::WebP] {
            let mut bytes = Cursor::new(Vec::new());
            source.write_to(&mut bytes, format).unwrap();
            let image = Picture::decode(bytes.into_inner()).unwrap();
            let expected = decode_raster(image.original(), format)
                .unwrap()
                .pixels
                .crop_imm(1, 1, 3, 2);
            assert_eq!(
                decoded(&image.crop(rect(1, 1, 3, 2), (3, 2)).unwrap()),
                expected
            );
        }
    }

    #[test]
    fn downscaling_averages_fractional_coverage_and_excludes_the_outside_of_the_crop() {
        let source = png((5, 1), ColorType::L8, &[250, 0, 90, 240, 255], 1);
        let image = decoded(&source.crop(rect(1, 0, 3, 1), (2, 2)).unwrap());
        assert_eq!(image.as_bytes(), [30, 190, 30, 190]);
        let image = decoded(&source.crop(rect(1, 0, 3, 1), (1, 1)).unwrap());
        assert_eq!(image.as_bytes(), [110]);
    }

    #[test]
    fn resampling_preserves_straight_alpha_without_transparent_colour_bleed() {
        let source = png((2, 1), ColorType::Rgba8, &[255, 0, 0, 0, 0, 0, 255, 255], 1);
        let image = decoded(&source.crop(rect(0, 0, 2, 1), (4, 1)).unwrap());
        assert_eq!(
            image.as_bytes(),
            [255, 0, 0, 0, 0, 0, 255, 64, 0, 0, 255, 191, 0, 0, 255, 255]
        );

        let samples = [65535_u16, 0, 12345, 65535].map(u16::to_ne_bytes);
        let source = png((1, 2), ColorType::La16, samples.as_flattened(), 1);
        let image = decoded(&source.crop(rect(0, 0, 1, 2), (1, 1)).unwrap());
        assert_eq!(image.as_luma_alpha16().unwrap().as_raw(), &[12345, 32768]);
    }

    #[test]
    fn axis_coverage_is_exact_and_within_bounds_for_extreme_aspect_ratios() {
        for input in [1, 2, 3, 4095, 4096, 8191, 8192] {
            for output in [1, 2, 3, 4095, 4096] {
                for i in 0..output {
                    let span = Span::new(i, input, output);
                    let mut sum = 0;
                    for (sample, weight) in span.samples() {
                        assert!(sample < input && weight > 0);
                        sum += weight;
                    }
                    assert_eq!(sum, u64::from(span.end - span.start));
                    assert!(sum <= 8192);
                }
            }
        }
    }

    #[test]
    fn grids_distribute_remainders_without_dropping_the_final_row_or_column() {
        assert_eq!(
            grid(2, 3, 1, 1).cells((15, 11)).unwrap(),
            [
                rect(1, 1, 3, 4),
                rect(5, 1, 4, 4),
                rect(10, 1, 4, 4),
                rect(1, 6, 3, 4),
                rect(5, 6, 4, 4),
                rect(10, 6, 4, 4),
            ],
        );
        for rows in 1..=4 {
            for columns in 1..=4 {
                let cells = grid(rows, columns, 2, 3).cells((43, 37)).unwrap();
                assert_eq!(cells.len(), (rows * columns) as usize);
                let mut top = 3;
                for line in cells.chunks_exact(columns as usize) {
                    let mut left = 3;
                    for cell in line {
                        assert_eq!((cell.x, cell.y), (left, top));
                        left = cell.x + cell.width + 2;
                    }
                    assert_eq!(left - 2, 43 - 3);
                    top += line[0].height + 2;
                }
                assert_eq!(top - 2, 37 - 3);
            }
        }
    }

    #[test]
    fn crop_and_output_bounds_reject_overflow_empty_and_out_of_range_values() {
        let source = png((2, 1), ColorType::L8, &[17, 19], 1);
        for invalid in [
            rect(0, 0, 0, 1),
            rect(0, 0, 1, 0),
            rect(1, 0, 2, 1),
            rect(0, 1, 1, 1),
            rect(u32::MAX, 0, 1, 1),
            rect(1, 0, u32::MAX, 1),
            rect(0, u32::MAX, 1, 1),
            rect(0, 1, 1, u32::MAX),
        ] {
            assert_eq!(source.crop(invalid, (1, 1)), Err(MediaError::InvalidCrop));
        }
        for output in [(0, 1), (1, 0), (4097, 1), (1, 4097), (u32::MAX, u32::MAX)] {
            assert_eq!(
                source.crop(rect(0, 0, 2, 1), output),
                Err(MediaError::EditDimensions)
            );
        }
        assert_eq!(check_output((4096, 4096)), Ok(()));
        assert_eq!(grid(1, 2, 0, 0).cells((8192, 1)).unwrap().len(), 2);
        assert_eq!(
            grid(1, 1, 0, 0).cells((8192, 1)),
            Err(MediaError::EditDimensions)
        );
    }

    #[test]
    fn grids_validate_source_parameters_usable_pixels_and_selection_before_work() {
        let valid = grid(2, 2, 0, 0);
        for size in [
            (0, 1),
            (1, 0),
            (8193, 1),
            (1, 8193),
            (8000, 4001),
            (u32::MAX, u32::MAX),
        ] {
            assert_eq!(valid.cells(size), Err(MediaError::Dimensions));
        }
        for invalid in [
            grid(0, 1, 0, 0),
            grid(1, 0, 0, 0),
            grid(1, 5, 0, 0),
            grid(5, 1, 0, 0),
            grid(1, 1, 513, 0),
            grid(1, 1, 0, 513),
            grid(3, 3, 1, 1),
            grid(u32::MAX, u32::MAX, u32::MAX, u32::MAX),
            grid(1, 1, u32::MAX, 0),
            grid(1, 1, 0, u32::MAX),
        ] {
            assert_eq!(invalid.cells((5, 5)), Err(MediaError::InvalidGrid));
        }
        assert_eq!(grid(4, 4, 512, 512).cells((2564, 2564)).unwrap().len(), 16);
        let image = png((2, 2), ColorType::L8, &[1, 2, 3, 4], 1);
        for selected in [4, usize::MAX] {
            assert_eq!(
                image.split_grid(valid, Some(selected)),
                Err(MediaError::InvalidGridCell)
            );
        }
    }

    #[test]
    fn grid_has_one_encoded_byte_budget_and_never_returns_a_partial_batch() {
        let picture = png((2, 1), ColorType::L8, &[17, 19], 1);
        let cells = grid(1, 2, 0, 0).cells(picture.size()).unwrap();
        let raster = || decode_raster(picture.original(), ImageFormat::Png).unwrap();
        let parts = raster().grid_pngs(&cells, MAX_IMAGE_BYTES).unwrap();
        let size = parts.iter().map(Vec::len).sum::<usize>();
        assert_eq!(raster().grid_pngs(&cells, size).unwrap(), parts);
        assert_eq!(
            raster().grid_pngs(&cells, size - 1),
            Err(MediaError::EditTooLarge)
        );
        assert_eq!(
            raster().grid_pngs(&cells[..1], parts[0].len() - 1),
            Err(MediaError::TooLarge)
        );
    }
}
