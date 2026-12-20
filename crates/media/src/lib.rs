//! In-memory import of static canvas pictures. Original bytes stay immutable.
//! A preview is generated during validation so the full raster is never cached.
#![forbid(unsafe_code)]

mod container;
mod edit;
pub use edit::{CropRect, GridSplit, MAX_EDIT_EDGE};
#[cfg(test)]
mod tests;
mod transform;

pub use transform::Transform;

use std::fmt::{self, Write as _};
use std::io::Cursor;
use std::sync::Arc;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use image::codecs::{jpeg::JpegDecoder, png::PngDecoder, webp::WebPDecoder};
use image::error::LimitErrorKind;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, Limits, RgbaImage};
use sha2::{Digest, Sha256};

pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_BASE64_BYTES: usize = MAX_IMAGE_BYTES.div_ceil(3) * 4;
pub const MAX_IMAGE_EDGE: u32 = 8192;
pub const MAX_IMAGE_PIXELS: u64 = 32_000_000;
pub const MAX_PREVIEW_EDGE: u32 = 448;

// Hard limit on the output raster, also requested from each decoder for scratch
// space. Codec-internal allocation limits are best-effort in the image crate.
const MAX_DECODE_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaError {
    InvalidCrop,
    InvalidGrid,
    InvalidGridCell,
    EditDimensions,
    EditTooLarge,
    Empty,
    TooLarge,
    Unsupported,
    Animated,
    Dimensions,
    MemoryLimit,
    InvalidImage,
    Encoding,
    InvalidBase64,
    MimeMismatch,
    HashMismatch,
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidCrop => "裁剪区域必须在原图内且至少包含一个像素。",
            Self::InvalidGrid => {
                "宫格行列须为 1 至 4，间距和边距须为 0 至 512 像素，每格至少一个像素。"
            }
            Self::InvalidGridCell => "所选格子超出了当前宫格范围。",
            Self::EditDimensions => "裁剪或切片后的宽高须在 1 至 4096 像素之间。",
            Self::EditTooLarge => "切片的 PNG 合计不能超过 20 MiB，请减少切片范围或选择单格。",
            Self::Empty => "图片内容为空。",
            Self::TooLarge => "单张图片不能超过 20 MiB。",
            Self::Unsupported => "仅支持 PNG、JPEG 和静态 WebP 图片。",
            Self::Animated => "暂不支持动图，请先导出为静态图片。",
            Self::Dimensions => "图片宽高不能超过 8192 像素，总像素不能超过 3200 万。",
            Self::MemoryLimit => "图片解码所需内存过大，请缩小图片或降低色深。",
            Self::InvalidImage => "图片数据损坏或不完整，无法读取。",
            Self::Encoding => "无法生成编辑后的 PNG 图片。",
            Self::InvalidBase64 => "图片的 Base64 编码无效。",
            Self::MimeMismatch => "图片内容与声明的格式不一致。",
            Self::HashMismatch => "图片内容与保存的 SHA-256 校验值不一致。",
        })
    }
}

impl std::error::Error for MediaError {}

impl From<ImageError> for MediaError {
    fn from(error: ImageError) -> Self {
        match error {
            ImageError::Limits(limit) => match limit.kind() {
                LimitErrorKind::DimensionError => Self::Dimensions,
                _ => Self::MemoryLimit,
            },
            _ => Self::InvalidImage,
        }
    }
}

/// A validated picture. Cloning shares the original and preview buffers.
#[derive(Clone, Debug)]
pub struct Picture(Arc<PictureData>);

struct PictureData {
    original: Box<[u8]>,
    format: ImageFormat,
    id: String,
    size: (u32, u32),
    preview: RgbaImage,
}

impl fmt::Debug for PictureData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PictureData")
            .field("mime", &self.format.to_mime_type())
            .field("size", &self.size)
            .field("bytes", &self.original.len())
            .finish_non_exhaustive()
    }
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl Eq for Picture {}

impl Picture {
    pub fn decode(bytes: Vec<u8>) -> Result<Self, MediaError> {
        Self::import(bytes, None)
    }

    /// Restores a document asset. Check the declared MIME type and canonical
    /// lowercase digest against the original bytes before decoding pixels.
    pub fn from_base64(encoded: &str, mime: &str, sha256: &str) -> Result<Self, MediaError> {
        if encoded.len() > MAX_BASE64_BYTES {
            return Err(MediaError::TooLarge);
        }
        let bytes = BASE64_STANDARD
            .decode(encoded)
            .map_err(|_| MediaError::InvalidBase64)?;
        Self::import(bytes, Some((mime, sha256)))
    }

    fn import(bytes: Vec<u8>, expected: Option<(&str, &str)>) -> Result<Self, MediaError> {
        if bytes.is_empty() {
            return Err(MediaError::Empty);
        }
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(MediaError::TooLarge);
        }

        let format = image::guess_format(&bytes).map_err(|_| MediaError::Unsupported)?;
        if !matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
        ) {
            return Err(MediaError::Unsupported);
        }
        if expected.is_some_and(|(declared, _)| declared != format.to_mime_type()) {
            return Err(MediaError::MimeMismatch);
        }
        let mut id = String::with_capacity(64);
        for byte in Sha256::digest(&bytes) {
            write!(id, "{byte:02x}").expect("writing to String cannot fail");
        }
        if expected.is_some_and(|(_, declared)| declared != id) {
            return Err(MediaError::HashMismatch);
        }

        let (size, preview) = decode_raster(&bytes, format)?.into_preview();
        Ok(Self(Arc::new(PictureData {
            original: bytes.into_boxed_slice(),
            format,
            id,
            size,
            preview,
        })))
    }

    pub fn id(&self) -> &str {
        &self.0.id
    }

    pub fn mime(&self) -> &str {
        self.0.format.to_mime_type()
    }

    /// Suggested extension for the original bytes, without a leading dot.
    pub fn extension(&self) -> &'static str {
        self.0.format.extensions_str()[0]
    }

    pub fn original(&self) -> &[u8] {
        &self.0.original
    }

    pub fn encoded(&self) -> String {
        BASE64_STANDARD.encode(self.original())
    }

    /// Full display dimensions after applying the EXIF orientation.
    pub fn size(&self) -> (u32, u32) {
        self.0.size
    }

    /// Top-to-bottom, tightly packed, straight-alpha RGBA8 and preview dimensions.
    pub fn preview(&self) -> (&[u8], u32, u32) {
        let preview = &self.0.preview;
        (preview.as_raw(), preview.width(), preview.height())
    }
}

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_EDGE);
    limits.max_image_height = Some(MAX_IMAGE_EDGE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    limits
}

struct Raster {
    pixels: DynamicImage,
    orientation: Orientation,
}

impl Raster {
    fn display_size(&self) -> (u32, u32) {
        let (width, height) = (self.pixels.width(), self.pixels.height());
        if self.orientation.to_exif() >= 5 {
            (height, width)
        } else {
            (width, height)
        }
    }

    fn into_preview(self) -> ((u32, u32), RgbaImage) {
        let size = self.display_size();
        // The square thumbnail bound is invariant under rotation. Rotating only
        // the thumbnail avoids a second full-size allocation for portrait photos.
        let mut preview = if size.0.max(size.1) > MAX_PREVIEW_EDGE {
            self.pixels.thumbnail(MAX_PREVIEW_EDGE, MAX_PREVIEW_EDGE)
        } else {
            self.pixels
        };
        preview.apply_orientation(self.orientation);
        (size, preview.into_rgba8())
    }
}

fn decode_raster(bytes: &[u8], format: ImageFormat) -> Result<Raster, MediaError> {
    let cursor = Cursor::new(bytes);
    match format {
        ImageFormat::Png => {
            container::png(bytes)?;
            let decoder = PngDecoder::with_limits(cursor, limits())?;
            if decoder.is_apng()? {
                return Err(MediaError::Animated);
            }
            decode_frame(decoder)
        }
        ImageFormat::Jpeg => {
            container::jpeg(bytes)?;
            decode_frame(JpegDecoder::new(cursor)?)
        }
        ImageFormat::WebP => {
            container::webp(bytes)?;
            let decoder = WebPDecoder::new(cursor)?;
            if decoder.has_animation() {
                return Err(MediaError::Animated);
            }
            decode_frame(decoder)
        }
        _ => Err(MediaError::Unsupported),
    }
}

fn decode_frame(mut decoder: impl ImageDecoder) -> Result<Raster, MediaError> {
    decoder.set_limits(limits())?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS {
        return Err(MediaError::Dimensions);
    }
    if decoder.total_bytes() > MAX_DECODE_BYTES {
        return Err(MediaError::MemoryLimit);
    }
    Ok(Raster {
        orientation: decoder.orientation()?,
        pixels: DynamicImage::from_decoder(decoder)?,
    })
}
