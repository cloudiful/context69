//! Magic-byte, media-type and bounded-size validation of the supported image
//! kinds.
//!
//! Validation runs before anything stores or forwards image bytes: the declared
//! media type and filename extension must name the same supported kind, the
//! bytes must carry that kind's magic, animation is refused, and the encoded
//! and decoded bounds are enforced from the file header alone.

use std::io::Cursor;

use image::{ImageDecoder, ImageFormat};

use crate::domain_errors::DomainError;

use super::LibraryImageKind;

/// The bounded image budgets one upload is validated against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ImageLimits {
    pub(crate) max_encoded_bytes: usize,
    pub(crate) max_dimension: u32,
    pub(crate) max_decoded_bytes: u64,
}

impl ImageLimits {
    /// The largest accepted width or height of one supported image.
    pub(crate) const DEFAULT_MAX_DIMENSION: u32 = 8192;

    /// The largest accepted `width * height * 4` decoded buffer.
    pub(crate) const DEFAULT_MAX_DECODED_BYTES: u64 = 128 * 1024 * 1024;

    pub(crate) const fn new(max_encoded_bytes: usize) -> Self {
        Self {
            max_encoded_bytes,
            max_dimension: Self::DEFAULT_MAX_DIMENSION,
            max_decoded_bytes: Self::DEFAULT_MAX_DECODED_BYTES,
        }
    }
}

/// An image's bounded dimensions, read from its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ImageDimensions {
    pub(crate) width: u32,
    pub(crate) height: u32,
}

pub(crate) const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
const JPEG_MAGIC: [u8; 3] = [0xff, 0xd8, 0xff];
/// Image extensions Context69 refuses even though the bytes might decode.
const REFUSED_IMAGE_EXTENSIONS: [&str; 14] = [
    "apng", "avif", "bmp", "gif", "heic", "heif", "ico", "jfif", "jxl", "psd", "svg", "svgz",
    "tif", "tiff",
];

/// The supported image kind the bytes carry by magic, or `None`.
pub(crate) fn image_kind_from_bytes(bytes: &[u8]) -> Option<LibraryImageKind> {
    if bytes.starts_with(&PNG_MAGIC) {
        return Some(LibraryImageKind::Png);
    }
    if bytes.starts_with(&JPEG_MAGIC) {
        return Some(LibraryImageKind::Jpeg);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(LibraryImageKind::WebP);
    }
    None
}

/// The supported image kind a filename/media type pair declares.
///
/// `Ok(None)` means the upload does not claim to be an image at all, so the
/// existing document classification owns it unchanged. A claim for a refused
/// image format, or a media type and extension that disagree, is an explicit
/// invalid argument instead.
pub(crate) fn declared_image_kind(
    filename: &str,
    media_type: &str,
) -> anyhow::Result<Option<LibraryImageKind>> {
    let media_type = media_type.trim();
    let extension = filename
        .rsplit_once('.')
        .map(|(_, extension)| extension.trim().to_ascii_lowercase());
    let media_kind = LibraryImageKind::from_media_type(media_type);
    let extension_kind = extension
        .as_deref()
        .and_then(LibraryImageKind::from_extension);
    let refused_media =
        media_type.to_ascii_lowercase().starts_with("image/") && media_kind.is_none();
    let refused_extension = extension.as_deref().is_some_and(|extension| {
        REFUSED_IMAGE_EXTENSIONS.contains(&extension)
            && LibraryImageKind::from_extension(extension).is_none()
    });
    if refused_media || refused_extension {
        return Err(DomainError::invalid_argument(format!(
            "unsupported image type for {filename}"
        ))
        .into());
    }
    match (media_kind, extension_kind) {
        (Some(media), Some(extension)) if media != extension => {
            Err(DomainError::invalid_argument(format!(
                "image media type {} and filename {filename} disagree",
                media.media_type()
            ))
            .into())
        }
        (Some(media), _) => Ok(Some(media)),
        (None, extension) => Ok(extension),
    }
}

/// The supported image kind an already stored file is identified by.
pub(crate) fn require_image_media(
    filename: &str,
    media_type: &str,
) -> anyhow::Result<LibraryImageKind> {
    declared_image_kind(filename, media_type)?.ok_or_else(|| {
        DomainError::invalid_argument(format!(
            "file {filename} is not a supported PNG, JPEG or WebP image"
        ))
        .into()
    })
}

/// Validate one image upload against the bounded image limits.
pub(crate) fn validate_image(
    filename: &str,
    media_type: &str,
    bytes: &[u8],
    limits: ImageLimits,
) -> anyhow::Result<LibraryImageKind> {
    if bytes.is_empty() {
        return Err(DomainError::invalid_argument(format!("image {filename} is empty")).into());
    }
    if bytes.len() > limits.max_encoded_bytes {
        return Err(DomainError::payload_too_large(format!(
            "image {filename} exceeds the image size limit of {} bytes",
            limits.max_encoded_bytes
        ))
        .into());
    }
    let declared = declared_image_kind(filename, media_type)?.ok_or_else(|| {
        DomainError::invalid_argument(format!(
            "unsupported image type for {filename}; expected PNG, JPEG or WebP"
        ))
    })?;
    let detected = image_kind_from_bytes(bytes).ok_or_else(|| {
        DomainError::invalid_argument(format!(
            "image {filename} does not contain PNG, JPEG or WebP bytes"
        ))
    })?;
    if declared != detected {
        return Err(DomainError::invalid_argument(format!(
            "image {filename} declares {} but contains {} bytes",
            declared.media_type(),
            detected.media_type()
        ))
        .into());
    }
    let animated = match detected {
        LibraryImageKind::Png => is_animated_png(bytes),
        LibraryImageKind::WebP => is_animated_webp(bytes),
        LibraryImageKind::Jpeg => false,
    };
    if animated {
        return Err(DomainError::invalid_argument(format!(
            "animated image {filename} is not supported"
        ))
        .into());
    }
    let dimensions = image_dimensions(filename, detected, bytes, limits)?;
    validate_dimensions(filename, dimensions, limits)?;
    Ok(detected)
}

fn validate_dimensions(
    filename: &str,
    dimensions: ImageDimensions,
    limits: ImageLimits,
) -> anyhow::Result<()> {
    if dimensions.width == 0 || dimensions.height == 0 {
        return Err(
            DomainError::invalid_argument(format!("image {filename} has no pixels")).into(),
        );
    }
    if dimensions.width > limits.max_dimension || dimensions.height > limits.max_dimension {
        return Err(DomainError::payload_too_large(format!(
            "image {filename} is {}x{}; the limit is {} pixels per side",
            dimensions.width, dimensions.height, limits.max_dimension
        ))
        .into());
    }
    let decoded_bytes = u64::from(dimensions.width) * u64::from(dimensions.height) * 4;
    if decoded_bytes > limits.max_decoded_bytes {
        return Err(DomainError::payload_too_large(format!(
            "image {filename} needs {decoded_bytes} decoded bytes; the limit is {}",
            limits.max_decoded_bytes
        ))
        .into());
    }
    Ok(())
}

pub(super) fn html_image_info(
    bytes: &[u8],
    max_bytes: usize,
) -> anyhow::Result<(&'static str, ImageDimensions)> {
    let limits = ImageLimits {
        max_dimension: 32_768,
        ..ImageLimits::new(max_bytes)
    };
    if bytes.len() > limits.max_encoded_bytes {
        return Err(DomainError::payload_too_large(format!(
            "HTML image exceeds the image size limit of {} bytes",
            limits.max_encoded_bytes
        ))
        .into());
    }
    let (media_type, dimensions) = match image::guess_format(bytes) {
        Ok(
            format @ (ImageFormat::Bmp
            | ImageFormat::Gif
            | ImageFormat::Ico
            | ImageFormat::Jpeg
            | ImageFormat::Png
            | ImageFormat::Tiff
            | ImageFormat::WebP),
        ) => {
            let decoder = image_decoder("html-image", format, bytes, limits)?;
            if decoder.total_bytes() > limits.max_decoded_bytes {
                return Err(DomainError::payload_too_large(
                    "HTML image exceeds the decoded image limits",
                )
                .into());
            }
            let (width, height) = decoder.dimensions();
            (format.to_mime_type(), ImageDimensions { width, height })
        }
        _ if matches!(bytes, [12 | 40 | 52 | 56 | 64 | 108 | 124, 0, 0, 0, ..]) => {
            let decoder =
                image::codecs::bmp::BmpDecoder::new_without_file_header(Cursor::new(bytes))
                    .map_err(|error| {
                        DomainError::invalid_argument(format!("invalid HTML DIB header: {error}"))
                    })?;
            let (width, height) = decoder.dimensions();
            ("image/bmp", ImageDimensions { width, height })
        }
        _ => {
            let jp2 = hayro_jpeg2000::Image::new(bytes, &Default::default()).map_err(|_| {
                DomainError::invalid_argument("unsupported or invalid HTML image header")
            })?;
            (
                "image/jp2",
                ImageDimensions {
                    width: jp2.width(),
                    height: jp2.height(),
                },
            )
        }
    };
    validate_dimensions("html-image", dimensions, limits)?;
    Ok((media_type, dimensions))
}

fn image_dimensions(
    filename: &str,
    kind: LibraryImageKind,
    bytes: &[u8],
    limits: ImageLimits,
) -> anyhow::Result<ImageDimensions> {
    let decoder = image_decoder(filename, image_format(kind), bytes, limits)?;
    let (width, height) = decoder.dimensions();
    Ok(ImageDimensions { width, height })
}

fn image_decoder<'a>(
    filename: &str,
    format: ImageFormat,
    bytes: &'a [u8],
    limits: ImageLimits,
) -> anyhow::Result<impl ImageDecoder + 'a> {
    let mut image_limits = image::Limits::no_limits();
    image_limits.max_image_width = Some(limits.max_dimension);
    image_limits.max_image_height = Some(limits.max_dimension);
    image_limits.max_alloc = Some(limits.max_decoded_bytes);
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(image_limits);
    let decoder = reader.into_decoder().map_err(|error| match error {
        image::ImageError::Limits(_) => DomainError::payload_too_large(format!(
            "image {filename} exceeds the {} pixel limit per side",
            limits.max_dimension
        )),
        other => DomainError::invalid_argument(format!("invalid {format:?} image header: {other}")),
    })?;
    Ok(decoder)
}

const fn image_format(kind: LibraryImageKind) -> image::ImageFormat {
    match kind {
        LibraryImageKind::Png => image::ImageFormat::Png,
        LibraryImageKind::Jpeg => image::ImageFormat::Jpeg,
        LibraryImageKind::WebP => image::ImageFormat::WebP,
    }
}

/// An animated PNG is declared by an `acTL` chunk before the first `IDAT`.
fn is_animated_png(bytes: &[u8]) -> bool {
    let mut offset = PNG_MAGIC.len();
    while let Some(next) = offset.checked_add(8).filter(|next| *next <= bytes.len()) {
        let length = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap_or([0; 4]));
        let kind = &bytes[offset + 4..next];
        if kind == b"acTL" {
            return true;
        }
        if kind == b"IDAT" {
            return false;
        }
        let Some(next_offset) = next
            .checked_add(length as usize)
            .and_then(|offset| offset.checked_add(4))
        else {
            return false;
        };
        offset = next_offset;
    }
    false
}

/// An animated WebP is declared either by the `VP8X` animation flag or by an
/// `ANIM` chunk.
fn is_animated_webp(bytes: &[u8]) -> bool {
    if bytes.len() >= 21 && &bytes[12..16] == b"VP8X" && bytes[20] & 0x02 != 0 {
        return true;
    }
    bytes.windows(4).any(|window| window == b"ANIM")
}
