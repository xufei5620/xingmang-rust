use std::io::{self, Write};

use image::metadata::Orientation;

use crate::{MAX_IMAGE_BYTES, MediaError, Picture, Raster, decode_raster};

/// Transformations act on the upright picture as displayed to the user.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Transform {
    /// Rotate clockwise by one quarter turn.
    Rotate90,
    /// Rotate counterclockwise by one quarter turn.
    Rotate270,
    /// Swap left and right.
    FlipHorizontal,
    /// Swap top and bottom.
    FlipVertical,
}

impl Picture {
    /// Create a separate full-resolution PNG. The edit preserves decoded color
    /// samples and alpha, including 16-bit PNG samples. Metadata stays on the
    /// original only; the new pixels already include the EXIF orientation.
    pub fn transform(&self, operation: Transform) -> Result<Self, MediaError> {
        let raster = decode_raster(self.original(), self.0.format)?;
        // into_png consumes the source raster before validating the new one.
        let bytes = raster.into_png(operation, MAX_IMAGE_BYTES)?;
        Self::decode(bytes)
    }
}

impl Raster {
    fn into_png(self, operation: Transform, limit: usize) -> Result<Vec<u8>, MediaError> {
        let mut output = PngOutput {
            bytes: Vec::new(),
            limit,
            failure: None,
        };
        let result = self.write_png(operation, &mut output);
        // A PNG writer may make its last write while dropping a chunk buffer.
        // Remember the first error even if a destructor suppresses it.
        if let Some(error) = output.failure {
            return Err(error);
        }
        result.map_err(|_| MediaError::Encoding)?;
        Ok(output.bytes)
    }

    fn write_png(
        &self,
        operation: Transform,
        output: &mut PngOutput,
    ) -> Result<(), png::EncodingError> {
        let display = self.display_size();
        let (width, height, edit) = match operation {
            Transform::Rotate90 => (display.1, display.0, Orientation::Rotate90),
            Transform::Rotate270 => (display.1, display.0, Orientation::Rotate270),
            Transform::FlipHorizontal => (display.0, display.1, Orientation::FlipHorizontal),
            Transform::FlipVertical => (display.0, display.1, Orientation::FlipVertical),
        };

        let color = self.pixels.color();
        let mut encoder = png::Encoder::new(output, width, height);
        encoder.set_color(match (color.has_color(), color.has_alpha()) {
            (false, false) => png::ColorType::Grayscale,
            (false, true) => png::ColorType::GrayscaleAlpha,
            (true, false) => png::ColorType::Rgb,
            (true, true) => png::ColorType::Rgba,
        });
        let depth = match color.bytes_per_pixel() / color.channel_count() {
            1 => png::BitDepth::Eight,
            2 => png::BitDepth::Sixteen,
            _ => return Err(png::EncodingError::LimitsExceeded),
        };
        encoder.set_depth(depth);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        let mut stream = writer.stream_writer()?;

        // Map each output pixel back through the edit and then through EXIF.
        // Only one scanline is needed, even when both operations swap axes.
        let source = self.pixels.as_bytes();
        let raw = (self.pixels.width(), self.pixels.height());
        let stride = usize::from(color.bytes_per_pixel());
        let mut row = vec![0; width as usize * stride];
        for y in 0..height {
            for (x, pixel) in row.chunks_exact_mut(stride).enumerate() {
                let (u, v) = source_position(edit, display, x as u32, y);
                let (sx, sy) = source_position(self.orientation, raw, u, v);
                let offset = (sy * raw.0 + sx) as usize * stride;
                pixel.copy_from_slice(&source[offset..offset + stride]);
            }
            // DynamicImage stores native-endian samples. PNG stores big-endian.
            if cfg!(target_endian = "little") && depth == png::BitDepth::Sixteen {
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

pub(super) fn source_position(
    orientation: Orientation,
    (width, height): (u32, u32),
    x: u32,
    y: u32,
) -> (u32, u32) {
    match orientation {
        Orientation::NoTransforms => (x, y),
        Orientation::Rotate90 => (y, height - 1 - x),
        Orientation::Rotate180 => (width - 1 - x, height - 1 - y),
        Orientation::Rotate270 => (width - 1 - y, x),
        Orientation::FlipHorizontal => (width - 1 - x, y),
        Orientation::FlipVertical => (x, height - 1 - y),
        Orientation::Rotate90FlipH => (y, x),
        Orientation::Rotate270FlipH => (width - 1 - y, height - 1 - x),
    }
}

pub(super) struct PngOutput {
    pub(super) bytes: Vec<u8>,
    pub(super) limit: usize,
    pub(super) failure: Option<MediaError>,
}

impl Write for PngOutput {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.failure.is_some() {
            return Err(io::ErrorKind::Other.into());
        }
        if data.len() > self.limit - self.bytes.len() {
            self.failure = Some(MediaError::TooLarge);
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let needed = self.bytes.len() + data.len();
        if needed > self.bytes.capacity() {
            let capacity = (self.bytes.capacity() * 2)
                .max(8192)
                .max(needed)
                .min(self.limit);
            if self
                .bytes
                .try_reserve_exact(capacity - self.bytes.len())
                .is_err()
            {
                self.failure = Some(MediaError::MemoryLimit);
                return Err(io::ErrorKind::OutOfMemory.into());
            }
        }
        self.bytes.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, metadata::Orientation};

    #[test]
    fn encoding_refuses_partial_output_even_if_only_the_final_byte_overflows() {
        let encode = |limit| {
            Raster {
                pixels: DynamicImage::new_rgba8(17, 23),
                orientation: Orientation::Rotate270,
            }
            .into_png(Transform::Rotate90, limit)
        };
        let complete = encode(MAX_IMAGE_BYTES).unwrap();
        assert_eq!(encode(complete.len()).unwrap(), complete);
        for limit in [0, 8, 32, complete.len() - 1] {
            assert_eq!(encode(limit), Err(MediaError::TooLarge));
        }
    }

    #[test]
    fn output_never_grows_beyond_the_real_image_budget() {
        let mut output = PngOutput {
            bytes: Vec::new(),
            limit: MAX_IMAGE_BYTES,
            failure: None,
        };
        let block = [42; 8192];
        for _ in 0..MAX_IMAGE_BYTES / block.len() {
            output.write_all(&block).unwrap();
        }
        assert_eq!(output.bytes.len(), MAX_IMAGE_BYTES);
        assert!(output.write_all(&[1]).is_err());
        assert_eq!(output.failure, Some(MediaError::TooLarge));
        assert_eq!(output.bytes.len(), MAX_IMAGE_BYTES);
    }
}
