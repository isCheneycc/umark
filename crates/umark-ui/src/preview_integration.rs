//! Renderer-side Preview resource and generation coordination.
//!
//! File bytes are read only by explicit blocking jobs scheduled by the shell.
//! Native Preview receives decoded `gpui::RenderImage` values and never sees a
//! path, filesystem capability, or network loader.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt as _;

use gpui::{Image, ImageFormat, RenderImage, SvgRenderer};
use umark_assets::{AttachmentError, percent_decode_path, resolve_temporary_uri_blocking};
use umark_workspace::DocumentSessionId;

use crate::document_session::PreviewDocumentGeneration;

/// Maximum local image bytes accepted by one Preview request (32 MiB).
pub const MAX_LOCAL_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

/// Maximum decoded pixels for one statically decoded image (16 MiPixels).
pub const MAX_LOCAL_IMAGE_DECODED_PIXELS: u64 = 16 * 1024 * 1024;

/// Maximum width or height accepted before native decoding begins.
pub const MAX_LOCAL_IMAGE_DIMENSION: u32 = 16_384;

/// Validated local image ready to cross onto the renderer context.
#[derive(Clone)]
pub struct LoadedLocalImage {
    image: Arc<RenderImage>,
    source_path: PathBuf,
}

impl LoadedLocalImage {
    /// Returns the decoded-by-GPUI image resource without copying its bytes.
    #[must_use]
    pub fn image(&self) -> Arc<RenderImage> {
        Arc::clone(&self.image)
    }

    /// Returns the resolved local path for operational diagnostics.
    #[must_use]
    pub fn source_path(&self) -> &Path {
        &self.source_path
    }
}

impl fmt::Debug for LoadedLocalImage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LoadedLocalImage")
            .field("source_path", &self.source_path)
            .field("frame_count", &self.image.frame_count())
            .field("first_frame_size", &self.image.size(0))
            .finish()
    }
}

/// Typed local-resource failure suitable for a bounded Preview placeholder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LocalImageLoadError {
    /// The image destination has no usable path component.
    EmptyDestination,
    /// Absolute, network, or scheme-bearing destinations are not local images.
    UnsafeDestination,
    /// The document path has no containing directory.
    MissingDocumentDirectory,
    /// GPUI does not expose a decoder for this file extension.
    UnsupportedFormat,
    /// Metadata or file reading failed.
    Io {
        /// Operation stage without document/image contents.
        stage: &'static str,
        /// Underlying I/O category.
        kind: io::ErrorKind,
    },
    /// Symbolic-link image targets are not followed.
    SymbolicLink,
    /// The target is not a regular file.
    NotRegularFile,
    /// The file identity changed between validation and opening.
    ResourceChanged,
    /// GPUI rejected malformed or otherwise undecodable image bytes.
    DecodeFailed,
    /// A valid header advertised a dimension outside the pre-decode budget.
    ImageDimensionTooLarge {
        /// Advertised width in pixels.
        width: u32,
        /// Advertised height in pixels.
        height: u32,
        /// Accepted maximum for either dimension.
        max_dimension: u32,
    },
    /// Decoded dimensions exceed the bounded renderer policy.
    DecodedImageTooLarge {
        /// Total pixels across all decoded frames.
        actual_pixels: u64,
        /// Accepted total-pixel maximum.
        max_pixels: u64,
    },
    /// The bounded loader observed more than 32 MiB.
    TooLarge {
        /// Observed or lower-bound byte count.
        actual_bytes: u64,
        /// Accepted maximum.
        max_bytes: u64,
    },
    /// The Recovery-bound internal URI did not resolve to its exact file.
    TemporaryResolution(AttachmentError),
}

impl fmt::Display for LocalImageLoadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyDestination => formatter.write_str("image destination is empty"),
            Self::UnsafeDestination => {
                formatter.write_str("only relative local image destinations are accepted")
            }
            Self::MissingDocumentDirectory => {
                formatter.write_str("document has no directory for relative image resolution")
            }
            Self::UnsupportedFormat => formatter
                .write_str("image format is not supported by the locked native GPUI decoder"),
            Self::Io { stage, kind } => write!(formatter, "image {stage} failed ({kind:?})"),
            Self::SymbolicLink => formatter.write_str("symbolic-link images are not followed"),
            Self::NotRegularFile => formatter.write_str("image target is not a regular file"),
            Self::ResourceChanged => {
                formatter.write_str("image target changed while it was being opened")
            }
            Self::DecodeFailed => formatter.write_str("image bytes could not be decoded safely"),
            Self::ImageDimensionTooLarge {
                width,
                height,
                max_dimension,
            } => write!(
                formatter,
                "image dimensions {width}x{height} exceed the {max_dimension}-pixel dimension limit"
            ),
            Self::DecodedImageTooLarge {
                actual_pixels,
                max_pixels,
            } => write!(
                formatter,
                "decoded image has {actual_pixels} pixels and exceeds the {max_pixels}-pixel limit"
            ),
            Self::TooLarge {
                actual_bytes,
                max_bytes,
            } => write!(
                formatter,
                "image has {actual_bytes} bytes and exceeds the {max_bytes}-byte limit"
            ),
            Self::TemporaryResolution(error) => {
                write!(formatter, "temporary image resolution failed: {error}")
            }
        }
    }
}

impl std::error::Error for LocalImageLoadError {}

/// Resolves and reads one local image on a caller-selected blocking executor.
///
/// The destination must remain relative to the current document directory.
/// URL schemes and absolute paths are rejected before metadata access. The
/// opened stream is bounded even if the file grows after metadata inspection.
pub fn load_local_image_blocking(
    document_path: &Path,
    destination: &str,
) -> Result<LoadedLocalImage, LocalImageLoadError> {
    let relative = validated_local_image_destination(destination)?;
    let format = image_format_for_path(&relative).ok_or(LocalImageLoadError::UnsupportedFormat)?;
    let (path, _, metadata) = resolve_local_image_file_blocking(document_path, destination)?;
    load_validated_image_file_blocking(path, metadata, format)
}

/// Resolves a Umark internal URI beneath the exact Recovery-derived directory
/// and passes the file through the ordinary native image budgets.
pub fn load_temporary_image_blocking(
    root: &Path,
    destination: &str,
) -> Result<LoadedLocalImage, LocalImageLoadError> {
    let attachment = resolve_temporary_uri_blocking(root, destination)
        .map_err(LocalImageLoadError::TemporaryResolution)?;
    let path = attachment.path().to_path_buf();
    let format = image_format_for_path(&path).ok_or(LocalImageLoadError::UnsupportedFormat)?;
    let metadata = std::fs::symlink_metadata(&path).map_err(|error| LocalImageLoadError::Io {
        stage: "temporary metadata",
        kind: error.kind(),
    })?;
    if metadata.file_type().is_symlink() {
        return Err(LocalImageLoadError::SymbolicLink);
    }
    if !metadata.is_file() {
        return Err(LocalImageLoadError::NotRegularFile);
    }
    load_validated_image_file_blocking(path, metadata, format)
}

/// Resolves a temporary URI to its exact regular-file path for Finder reveal.
pub fn resolve_temporary_image_path_blocking(
    root: &Path,
    destination: &str,
) -> Result<PathBuf, LocalImageLoadError> {
    resolve_temporary_uri_blocking(root, destination)
        .map(|attachment| attachment.path().to_path_buf())
        .map_err(LocalImageLoadError::TemporaryResolution)
}

fn load_validated_image_file_blocking(
    path: PathBuf,
    metadata: std::fs::Metadata,
    format: ImageFormat,
) -> Result<LoadedLocalImage, LocalImageLoadError> {
    if metadata.len() > MAX_LOCAL_IMAGE_BYTES {
        return Err(LocalImageLoadError::TooLarge {
            actual_bytes: metadata.len(),
            max_bytes: MAX_LOCAL_IMAGE_BYTES,
        });
    }

    let file = File::open(&path).map_err(|error| LocalImageLoadError::Io {
        stage: "open",
        kind: error.kind(),
    })?;
    let opened_metadata = file.metadata().map_err(|error| LocalImageLoadError::Io {
        stage: "opened metadata",
        kind: error.kind(),
    })?;
    #[cfg(unix)]
    if metadata.dev() != opened_metadata.dev() || metadata.ino() != opened_metadata.ino() {
        return Err(LocalImageLoadError::ResourceChanged);
    }
    // The explicit 32 MiB check above makes this cast lossless on every target
    // Umark supports (all have a usize wider than 25 bits).
    let capacity = metadata.len() as usize;
    let mut bytes = Vec::with_capacity(capacity);
    file.take(MAX_LOCAL_IMAGE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| LocalImageLoadError::Io {
            stage: "read",
            kind: error.kind(),
        })?;
    if bytes.len() as u64 > MAX_LOCAL_IMAGE_BYTES {
        return Err(LocalImageLoadError::TooLarge {
            actual_bytes: bytes.len() as u64,
            max_bytes: MAX_LOCAL_IMAGE_BYTES,
        });
    }
    let dimensions = preflight_dimensions(format, &bytes)?;
    validate_dimensions(dimensions)?;
    let encoded = Image::from_bytes(format, bytes);
    let image = encoded
        .to_image_data(SvgRenderer::new(Arc::new(())))
        .map_err(|_| LocalImageLoadError::DecodeFailed)?;
    if image.frame_count() != 1 {
        return Err(LocalImageLoadError::DecodeFailed);
    }
    let mut total_pixels = 0_u64;
    for frame_index in 0..image.frame_count() {
        let size = image.size(frame_index);
        let width = u64::try_from(size.width.0).map_err(|_| LocalImageLoadError::DecodeFailed)?;
        let height = u64::try_from(size.height.0).map_err(|_| LocalImageLoadError::DecodeFailed)?;
        let frame_pixels =
            width
                .checked_mul(height)
                .ok_or(LocalImageLoadError::DecodedImageTooLarge {
                    actual_pixels: u64::MAX,
                    max_pixels: MAX_LOCAL_IMAGE_DECODED_PIXELS,
                })?;
        total_pixels = total_pixels.checked_add(frame_pixels).ok_or(
            LocalImageLoadError::DecodedImageTooLarge {
                actual_pixels: u64::MAX,
                max_pixels: MAX_LOCAL_IMAGE_DECODED_PIXELS,
            },
        )?;
        if total_pixels > MAX_LOCAL_IMAGE_DECODED_PIXELS {
            return Err(LocalImageLoadError::DecodedImageTooLarge {
                actual_pixels: total_pixels,
                max_pixels: MAX_LOCAL_IMAGE_DECODED_PIXELS,
            });
        }
    }
    Ok(LoadedLocalImage {
        image,
        source_path: path,
    })
}

/// Resolves a Preview image destination without reading or decoding its bytes.
///
/// This is blocking filesystem work. It shares the loader's containment and
/// symlink policy so a Finder reveal cannot escape through a path the Preview
/// itself would reject. Decode format and byte-size limits do not prevent an
/// otherwise valid local resource from being revealed.
pub fn resolve_local_image_path_blocking(
    document_path: &Path,
    destination: &str,
) -> Result<PathBuf, LocalImageLoadError> {
    resolve_local_image_file_blocking(document_path, destination)
        .map(|(_, canonical_path, _)| canonical_path)
}

fn resolve_local_image_file_blocking(
    document_path: &Path,
    destination: &str,
) -> Result<(PathBuf, PathBuf, std::fs::Metadata), LocalImageLoadError> {
    let relative = validated_local_image_destination(destination)?;
    let parent = document_path
        .parent()
        .ok_or(LocalImageLoadError::MissingDocumentDirectory)?;
    let path = checked_descendant_path(parent, &relative)?;
    let canonical_parent =
        std::fs::canonicalize(parent).map_err(|error| LocalImageLoadError::Io {
            stage: "canonicalize document directory",
            kind: error.kind(),
        })?;
    let canonical_path = std::fs::canonicalize(&path).map_err(|error| LocalImageLoadError::Io {
        stage: "canonicalize target",
        kind: error.kind(),
    })?;
    if !canonical_path.starts_with(&canonical_parent) {
        return Err(LocalImageLoadError::UnsafeDestination);
    }
    let metadata = std::fs::symlink_metadata(&path).map_err(|error| LocalImageLoadError::Io {
        stage: "metadata",
        kind: error.kind(),
    })?;
    if metadata.file_type().is_symlink() {
        return Err(LocalImageLoadError::SymbolicLink);
    }
    if !metadata.is_file() {
        return Err(LocalImageLoadError::NotRegularFile);
    }
    Ok((path, canonical_path, metadata))
}

fn validated_local_image_destination(destination: &str) -> Result<PathBuf, LocalImageLoadError> {
    let path_part = match destination.split(['?', '#']).next() {
        Some(path_part) => path_part,
        None => return Err(LocalImageLoadError::EmptyDestination),
    };
    if path_part.is_empty() {
        return Err(LocalImageLoadError::EmptyDestination);
    }
    let relative =
        percent_decode_path(path_part).map_err(|_| LocalImageLoadError::UnsafeDestination)?;
    let decoded = relative
        .to_str()
        .ok_or(LocalImageLoadError::UnsafeDestination)?;
    if relative.is_absolute()
        || decoded.starts_with("//")
        || decoded.starts_with('\\')
        || decoded.contains(':')
        || decoded.trim() != decoded
        || decoded.chars().any(char::is_control)
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(LocalImageLoadError::UnsafeDestination);
    }
    Ok(relative)
}

fn checked_descendant_path(parent: &Path, relative: &Path) -> Result<PathBuf, LocalImageLoadError> {
    let mut candidate = parent.to_path_buf();
    for component in relative.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(segment) => {
                candidate.push(segment);
                let metadata = std::fs::symlink_metadata(&candidate).map_err(|error| {
                    LocalImageLoadError::Io {
                        stage: "metadata",
                        kind: error.kind(),
                    }
                })?;
                if metadata.file_type().is_symlink() {
                    return Err(LocalImageLoadError::SymbolicLink);
                }
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(LocalImageLoadError::UnsafeDestination);
            }
        }
    }
    Ok(candidate)
}

fn image_format_for_path(path: &Path) -> Option<ImageFormat> {
    let extension = path.extension()?.to_str()?;
    if extension.eq_ignore_ascii_case("png") {
        Some(ImageFormat::Png)
    } else if extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg") {
        Some(ImageFormat::Jpeg)
    } else if extension.eq_ignore_ascii_case("webp") {
        Some(ImageFormat::Webp)
    } else if extension.eq_ignore_ascii_case("tif") || extension.eq_ignore_ascii_case("tiff") {
        Some(ImageFormat::Tiff)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ImageDimensions {
    width: u32,
    height: u32,
}

fn preflight_dimensions(
    format: ImageFormat,
    bytes: &[u8],
) -> Result<ImageDimensions, LocalImageLoadError> {
    match format {
        ImageFormat::Png => png_dimensions(bytes),
        ImageFormat::Jpeg => jpeg_dimensions(bytes),
        ImageFormat::Webp => webp_dimensions(bytes),
        ImageFormat::Tiff => tiff_dimensions(bytes),
        _ => Err(LocalImageLoadError::UnsupportedFormat),
    }
}

fn tiff_dimensions(bytes: &[u8]) -> Result<ImageDimensions, LocalImageLoadError> {
    if bytes.len() < 10 {
        return Err(LocalImageLoadError::DecodeFailed);
    }
    let little_endian = match &bytes[..4] {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return Err(LocalImageLoadError::DecodeFailed),
    };
    let read_u16 = |offset: usize| -> Option<u16> {
        let value = bytes.get(offset..offset.checked_add(2)?)?;
        Some(if little_endian {
            u16::from_le_bytes([value[0], value[1]])
        } else {
            u16::from_be_bytes([value[0], value[1]])
        })
    };
    let read_u32 = |offset: usize| -> Option<u32> {
        let value = bytes.get(offset..offset.checked_add(4)?)?;
        Some(if little_endian {
            u32::from_le_bytes([value[0], value[1], value[2], value[3]])
        } else {
            u32::from_be_bytes([value[0], value[1], value[2], value[3]])
        })
    };
    let ifd_offset = usize::try_from(read_u32(4).ok_or(LocalImageLoadError::DecodeFailed)?)
        .map_err(|_| LocalImageLoadError::DecodeFailed)?;
    let entry_count = usize::from(read_u16(ifd_offset).ok_or(LocalImageLoadError::DecodeFailed)?);
    let mut width = None;
    let mut height = None;
    for index in 0..entry_count {
        let offset = ifd_offset
            .checked_add(2)
            .and_then(|offset| {
                index
                    .checked_mul(12)
                    .and_then(|entry| offset.checked_add(entry))
            })
            .ok_or(LocalImageLoadError::DecodeFailed)?;
        let tag = read_u16(offset).ok_or(LocalImageLoadError::DecodeFailed)?;
        if !matches!(tag, 256 | 257) {
            continue;
        }
        let field_type = read_u16(offset + 2).ok_or(LocalImageLoadError::DecodeFailed)?;
        let count = read_u32(offset + 4).ok_or(LocalImageLoadError::DecodeFailed)?;
        if count != 1 {
            return Err(LocalImageLoadError::DecodeFailed);
        }
        let value = match field_type {
            3 => u32::from(read_u16(offset + 8).ok_or(LocalImageLoadError::DecodeFailed)?),
            4 => read_u32(offset + 8).ok_or(LocalImageLoadError::DecodeFailed)?,
            _ => return Err(LocalImageLoadError::DecodeFailed),
        };
        if tag == 256 {
            width = Some(value);
        } else {
            height = Some(value);
        }
    }
    Ok(ImageDimensions {
        width: width.ok_or(LocalImageLoadError::DecodeFailed)?,
        height: height.ok_or(LocalImageLoadError::DecodeFailed)?,
    })
}

fn validate_dimensions(dimensions: ImageDimensions) -> Result<(), LocalImageLoadError> {
    if dimensions.width == 0 || dimensions.height == 0 {
        return Err(LocalImageLoadError::DecodeFailed);
    }
    if dimensions.width > MAX_LOCAL_IMAGE_DIMENSION || dimensions.height > MAX_LOCAL_IMAGE_DIMENSION
    {
        return Err(LocalImageLoadError::ImageDimensionTooLarge {
            width: dimensions.width,
            height: dimensions.height,
            max_dimension: MAX_LOCAL_IMAGE_DIMENSION,
        });
    }
    let pixels = u64::from(dimensions.width) * u64::from(dimensions.height);
    if pixels > MAX_LOCAL_IMAGE_DECODED_PIXELS {
        return Err(LocalImageLoadError::DecodedImageTooLarge {
            actual_pixels: pixels,
            max_pixels: MAX_LOCAL_IMAGE_DECODED_PIXELS,
        });
    }
    Ok(())
}

fn png_dimensions(bytes: &[u8]) -> Result<ImageDimensions, LocalImageLoadError> {
    const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.get(..8) != Some(SIGNATURE.as_slice())
        || bytes.get(8..12) != Some(&[0, 0, 0, 13])
        || bytes.get(12..16) != Some(b"IHDR")
    {
        return Err(LocalImageLoadError::DecodeFailed);
    }
    Ok(ImageDimensions {
        width: read_be_u32(bytes, 16)?,
        height: read_be_u32(bytes, 20)?,
    })
}

fn jpeg_dimensions(bytes: &[u8]) -> Result<ImageDimensions, LocalImageLoadError> {
    if bytes.get(..2) != Some(&[0xff, 0xd8]) {
        return Err(LocalImageLoadError::DecodeFailed);
    }
    let mut cursor = 2_usize;
    while cursor < bytes.len() {
        if bytes.get(cursor) != Some(&0xff) {
            return Err(LocalImageLoadError::DecodeFailed);
        }
        while bytes.get(cursor) == Some(&0xff) {
            cursor = cursor
                .checked_add(1)
                .ok_or(LocalImageLoadError::DecodeFailed)?;
        }
        let marker = *bytes.get(cursor).ok_or(LocalImageLoadError::DecodeFailed)?;
        cursor = cursor
            .checked_add(1)
            .ok_or(LocalImageLoadError::DecodeFailed)?;
        if marker == 0x00 {
            return Err(LocalImageLoadError::DecodeFailed);
        }
        if matches!(marker, 0x01 | 0xd0..=0xd9) {
            if marker == 0xd9 {
                return Err(LocalImageLoadError::DecodeFailed);
            }
            continue;
        }
        if marker == 0xda {
            return Err(LocalImageLoadError::DecodeFailed);
        }
        let segment_length = usize::from(read_be_u16(bytes, cursor)?);
        if segment_length < 2 {
            return Err(LocalImageLoadError::DecodeFailed);
        }
        let segment_end = cursor
            .checked_add(segment_length)
            .ok_or(LocalImageLoadError::DecodeFailed)?;
        if segment_end > bytes.len() {
            return Err(LocalImageLoadError::DecodeFailed);
        }
        if is_jpeg_start_of_frame(marker) {
            if segment_length < 7 {
                return Err(LocalImageLoadError::DecodeFailed);
            }
            return Ok(ImageDimensions {
                width: u32::from(read_be_u16(bytes, cursor + 5)?),
                height: u32::from(read_be_u16(bytes, cursor + 3)?),
            });
        }
        cursor = segment_end;
    }
    Err(LocalImageLoadError::DecodeFailed)
}

const fn is_jpeg_start_of_frame(marker: u8) -> bool {
    matches!(
        marker,
        0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf
    )
}

fn webp_dimensions(bytes: &[u8]) -> Result<ImageDimensions, LocalImageLoadError> {
    if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WEBP") {
        return Err(LocalImageLoadError::DecodeFailed);
    }
    let declared_size = u64::from(read_le_u32(bytes, 4)?) + 8;
    let actual_size = u64::try_from(bytes.len()).map_err(|_| LocalImageLoadError::DecodeFailed)?;
    if declared_size != actual_size {
        return Err(LocalImageLoadError::DecodeFailed);
    }

    let mut cursor = 12_usize;
    let mut dimensions: Option<ImageDimensions> = None;
    while cursor < bytes.len() {
        let header_end = cursor
            .checked_add(8)
            .ok_or(LocalImageLoadError::DecodeFailed)?;
        if header_end > bytes.len() {
            return Err(LocalImageLoadError::DecodeFailed);
        }
        let chunk_kind = bytes
            .get(cursor..cursor + 4)
            .ok_or(LocalImageLoadError::DecodeFailed)?;
        let chunk_length = usize::try_from(read_le_u32(bytes, cursor + 4)?)
            .map_err(|_| LocalImageLoadError::DecodeFailed)?;
        let data_end = header_end
            .checked_add(chunk_length)
            .ok_or(LocalImageLoadError::DecodeFailed)?;
        let padded_end = data_end
            .checked_add(chunk_length & 1)
            .ok_or(LocalImageLoadError::DecodeFailed)?;
        if padded_end > bytes.len() {
            return Err(LocalImageLoadError::DecodeFailed);
        }
        let data = bytes
            .get(header_end..data_end)
            .ok_or(LocalImageLoadError::DecodeFailed)?;
        let candidate = match chunk_kind {
            b"VP8 " => Some(vp8_dimensions(data)?),
            b"VP8L" => Some(vp8l_dimensions(data)?),
            b"VP8X" => Some(vp8x_dimensions(data)?),
            b"ANIM" | b"ANMF" => return Err(LocalImageLoadError::UnsupportedFormat),
            _ => None,
        };
        if let Some(candidate) = candidate {
            dimensions = Some(match dimensions {
                Some(previous) => ImageDimensions {
                    width: previous.width.max(candidate.width),
                    height: previous.height.max(candidate.height),
                },
                None => candidate,
            });
        }
        cursor = padded_end;
    }
    dimensions.ok_or(LocalImageLoadError::DecodeFailed)
}

fn vp8_dimensions(bytes: &[u8]) -> Result<ImageDimensions, LocalImageLoadError> {
    if bytes.len() < 10
        || bytes.first().is_none_or(|first| first & 1 != 0)
        || bytes.get(3..6) != Some(&[0x9d, 0x01, 0x2a])
    {
        return Err(LocalImageLoadError::DecodeFailed);
    }
    Ok(ImageDimensions {
        width: u32::from(read_le_u16(bytes, 6)? & 0x3fff),
        height: u32::from(read_le_u16(bytes, 8)? & 0x3fff),
    })
}

fn vp8l_dimensions(bytes: &[u8]) -> Result<ImageDimensions, LocalImageLoadError> {
    if bytes.len() < 5 || bytes.first() != Some(&0x2f) {
        return Err(LocalImageLoadError::DecodeFailed);
    }
    let packed = read_le_u32(bytes, 1)?;
    Ok(ImageDimensions {
        width: (packed & 0x3fff) + 1,
        height: ((packed >> 14) & 0x3fff) + 1,
    })
}

fn vp8x_dimensions(bytes: &[u8]) -> Result<ImageDimensions, LocalImageLoadError> {
    if bytes.len() < 10 {
        return Err(LocalImageLoadError::DecodeFailed);
    }
    if bytes.first().is_some_and(|flags| flags & 0x02 != 0) {
        return Err(LocalImageLoadError::UnsupportedFormat);
    }
    if bytes.get(1..4) != Some(&[0, 0, 0]) {
        return Err(LocalImageLoadError::DecodeFailed);
    }
    Ok(ImageDimensions {
        width: read_le_u24(bytes, 4)? + 1,
        height: read_le_u24(bytes, 7)? + 1,
    })
}

fn read_be_u16(bytes: &[u8], offset: usize) -> Result<u16, LocalImageLoadError> {
    let slice = read_byte_range(bytes, offset, 2)?;
    let array = <[u8; 2]>::try_from(slice).map_err(|_| LocalImageLoadError::DecodeFailed)?;
    Ok(u16::from_be_bytes(array))
}

fn read_be_u32(bytes: &[u8], offset: usize) -> Result<u32, LocalImageLoadError> {
    let slice = read_byte_range(bytes, offset, 4)?;
    let array = <[u8; 4]>::try_from(slice).map_err(|_| LocalImageLoadError::DecodeFailed)?;
    Ok(u32::from_be_bytes(array))
}

fn read_le_u16(bytes: &[u8], offset: usize) -> Result<u16, LocalImageLoadError> {
    let slice = read_byte_range(bytes, offset, 2)?;
    let array = <[u8; 2]>::try_from(slice).map_err(|_| LocalImageLoadError::DecodeFailed)?;
    Ok(u16::from_le_bytes(array))
}

fn read_le_u24(bytes: &[u8], offset: usize) -> Result<u32, LocalImageLoadError> {
    let slice = read_byte_range(bytes, offset, 3)?;
    Ok(u32::from(slice[0]) | (u32::from(slice[1]) << 8) | (u32::from(slice[2]) << 16))
}

fn read_le_u32(bytes: &[u8], offset: usize) -> Result<u32, LocalImageLoadError> {
    let slice = read_byte_range(bytes, offset, 4)?;
    let array = <[u8; 4]>::try_from(slice).map_err(|_| LocalImageLoadError::DecodeFailed)?;
    Ok(u32::from_le_bytes(array))
}

fn read_byte_range(
    bytes: &[u8],
    offset: usize,
    length: usize,
) -> Result<&[u8], LocalImageLoadError> {
    let end = offset
        .checked_add(length)
        .ok_or(LocalImageLoadError::DecodeFailed)?;
    bytes
        .get(offset..end)
        .ok_or(LocalImageLoadError::DecodeFailed)
}

/// Opaque identity carried through one background local-image request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalImageLoadTicket {
    coordinator_id: u64,
    request_id: u64,
    session_id: DocumentSessionId,
    preview_generation: PreviewDocumentGeneration,
    node_id: u64,
}

impl LocalImageLoadTicket {
    /// Owning document session.
    #[must_use]
    pub const fn session_id(&self) -> DocumentSessionId {
        self.session_id
    }

    /// Preview generation that emitted the request.
    #[must_use]
    pub const fn preview_generation(&self) -> PreviewDocumentGeneration {
        self.preview_generation
    }
}

/// Whether a local image request needs new background work.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LocalImageLoadPreparation {
    /// Start exactly one bounded blocking load.
    Spawn(LocalImageLoadTicket),
    /// The same node/generation is already loading.
    Coalesced(LocalImageLoadTicket),
}

/// Classification for a completed image request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalImageLoadAcceptance {
    /// Current request may update the existing Preview entity.
    Accepted,
    /// A newer parsed document replaced the requesting generation.
    StaleGeneration,
    /// Ticket belongs to another coordinator.
    ForeignCoordinator,
    /// Exact result already settled.
    Duplicate,
    /// Owning tab closed.
    Closed,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct LocalImageKey {
    session_id: DocumentSessionId,
    preview_generation: PreviewDocumentGeneration,
    node_id: u64,
}

/// Generation-aware coalescing for renderer-side local-image jobs.
#[derive(Debug)]
pub struct LocalImageLoadCoordinator {
    coordinator_id: u64,
    request_id: u64,
    in_flight: HashMap<LocalImageKey, LocalImageLoadTicket>,
    settled: HashSet<u64>,
    closed: HashSet<DocumentSessionId>,
}

static NEXT_IMAGE_COORDINATOR_ID: AtomicU64 = AtomicU64::new(1);

impl LocalImageLoadCoordinator {
    /// Creates an independent checked coordinator.
    pub fn new() -> Result<Self, &'static str> {
        let coordinator_id = NEXT_IMAGE_COORDINATOR_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| "local-image coordinator identity exhausted")?;
        Ok(Self {
            coordinator_id,
            request_id: 0,
            in_flight: HashMap::new(),
            settled: HashSet::new(),
            closed: HashSet::new(),
        })
    }

    /// Prepares or coalesces one image node in one accepted Preview generation.
    pub fn prepare(
        &mut self,
        session_id: DocumentSessionId,
        preview_generation: PreviewDocumentGeneration,
        node_id: u64,
    ) -> Result<LocalImageLoadPreparation, &'static str> {
        if self.closed.contains(&session_id) {
            return Err("local-image session is closed");
        }
        let key = LocalImageKey {
            session_id,
            preview_generation,
            node_id,
        };
        if let Some(ticket) = self.in_flight.get(&key) {
            return Ok(LocalImageLoadPreparation::Coalesced(ticket.clone()));
        }
        self.request_id = self
            .request_id
            .checked_add(1)
            .ok_or("local-image request identity exhausted")?;
        let ticket = LocalImageLoadTicket {
            coordinator_id: self.coordinator_id,
            request_id: self.request_id,
            session_id,
            preview_generation,
            node_id,
        };
        self.in_flight.insert(key, ticket.clone());
        Ok(LocalImageLoadPreparation::Spawn(ticket))
    }

    /// Accepts only the current tab's current accepted Preview generation.
    #[must_use]
    pub fn accept(
        &mut self,
        ticket: &LocalImageLoadTicket,
        current_generation: Option<PreviewDocumentGeneration>,
    ) -> LocalImageLoadAcceptance {
        if ticket.coordinator_id != self.coordinator_id {
            return LocalImageLoadAcceptance::ForeignCoordinator;
        }
        if self.closed.contains(&ticket.session_id) {
            return LocalImageLoadAcceptance::Closed;
        }
        if self.settled.contains(&ticket.request_id) {
            return LocalImageLoadAcceptance::Duplicate;
        }
        if current_generation != Some(ticket.preview_generation) {
            self.remove_current(ticket);
            self.settled.insert(ticket.request_id);
            return LocalImageLoadAcceptance::StaleGeneration;
        }
        let key = LocalImageKey {
            session_id: ticket.session_id,
            preview_generation: ticket.preview_generation,
            node_id: ticket.node_id,
        };
        let is_current = self
            .in_flight
            .get(&key)
            .is_some_and(|current| current.request_id == ticket.request_id);
        if !is_current {
            return LocalImageLoadAcceptance::StaleGeneration;
        }
        self.in_flight.remove(&key);
        self.settled.insert(ticket.request_id);
        LocalImageLoadAcceptance::Accepted
    }

    /// Closes a tab and rejects every late resource completion.
    pub fn close(&mut self, session_id: DocumentSessionId) {
        self.closed.insert(session_id);
        self.in_flight.retain(|key, _| key.session_id != session_id);
    }

    /// Invalidates in-flight resources after the backing document path changes.
    ///
    /// Unlike [`Self::close`], this keeps the session eligible for fresh
    /// requests. A completion holding an invalidated ticket is classified as
    /// stale because its exact key is no longer current.
    pub fn invalidate_session(&mut self, session_id: DocumentSessionId) {
        self.in_flight.retain(|key, _| key.session_id != session_id);
    }

    fn remove_current(&mut self, ticket: &LocalImageLoadTicket) {
        let key = LocalImageKey {
            session_id: ticket.session_id,
            preview_generation: ticket.preview_generation,
            node_id: ticket.node_id,
        };
        if self
            .in_flight
            .get(&key)
            .is_some_and(|current| current.request_id == ticket.request_id)
        {
            self.in_flight.remove(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn valid_png() -> &'static [u8] {
        &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00,
            0x00, 0xb5, 0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0x64, 0xf8, 0x0f, 0x00, 0x01, 0x05, 0x01, 0x01, 0x27, 0x18, 0xe3, 0x66,
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ]
    }

    fn one_pixel_tiff_header() -> Vec<u8> {
        vec![
            b'I', b'I', 42, 0, 8, 0, 0, 0, 2, 0, 0, 1, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 1, 3, 0, 1,
            0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0,
        ]
    }

    #[test]
    fn tiff_preflight_reads_bounded_classic_ifd_dimensions() {
        assert_eq!(
            preflight_dimensions(ImageFormat::Tiff, &one_pixel_tiff_header()),
            Ok(ImageDimensions {
                width: 1,
                height: 1,
            })
        );
    }

    fn valid_jpeg() -> &'static [u8] {
        &[
            0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00,
            0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0xff, 0xdb, 0x00, 0x83, 0x10, 0x03, 0x20, 0x02,
            0x26, 0x02, 0x58, 0x02, 0xbc, 0x02, 0x58, 0x01, 0xf4, 0x03, 0x20, 0x02, 0xbc, 0x02,
            0x8a, 0x02, 0xbc, 0x03, 0x84, 0x03, 0x52, 0x03, 0x20, 0x03, 0xb6, 0x04, 0xb0, 0x07,
            0xd0, 0x05, 0x14, 0x04, 0xb0, 0x04, 0x4c, 0x04, 0x4c, 0x04, 0xb0, 0x09, 0x92, 0x06,
            0xd6, 0x07, 0x3a, 0x05, 0xaa, 0x07, 0xd0, 0x0b, 0x54, 0x09, 0xf6, 0x0b, 0xea, 0x0b,
            0xb8, 0x0b, 0x22, 0x09, 0xf6, 0x0a, 0xf0, 0x0a, 0xbe, 0x0c, 0x80, 0x0e, 0x10, 0x11,
            0xf8, 0x0f, 0x3c, 0x0c, 0x80, 0x0d, 0x48, 0x10, 0xfe, 0x0d, 0x7a, 0x0a, 0xbe, 0x0a,
            0xf0, 0x0f, 0xa0, 0x15, 0x4a, 0x0f, 0xd2, 0x10, 0xfe, 0x12, 0x8e, 0x13, 0x24, 0x14,
            0x1e, 0x14, 0x50, 0x14, 0x1e, 0x0c, 0x1c, 0x0f, 0x0a, 0x16, 0x12, 0x17, 0xa2, 0x15,
            0xe0, 0x13, 0x88, 0x17, 0x70, 0x11, 0xf8, 0x13, 0xba, 0x14, 0x1e, 0x13, 0x56, 0xff,
            0xc1, 0x00, 0x0b, 0x08, 0x00, 0x01, 0x00, 0x01, 0x01, 0x01, 0x11, 0x00, 0xff, 0xc4,
            0x00, 0x14, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xc4, 0x00, 0x14, 0x10, 0x01, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff,
            0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3f, 0x00, 0x3f, 0xff, 0xd9,
        ]
    }

    fn decodable_jpeg() -> &'static [u8] {
        &[
            0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00,
            0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0xff, 0xdb, 0x00, 0x43, 0x00, 0x08, 0x06, 0x06,
            0x07, 0x06, 0x05, 0x08, 0x07, 0x07, 0x07, 0x09, 0x09, 0x08, 0x0a, 0x0c, 0x14, 0x0d,
            0x0c, 0x0b, 0x0b, 0x0c, 0x19, 0x12, 0x13, 0x0f, 0x14, 0x1d, 0x1a, 0x1f, 0x1e, 0x1d,
            0x1a, 0x1c, 0x1c, 0x20, 0x24, 0x2e, 0x27, 0x20, 0x22, 0x2c, 0x23, 0x1c, 0x1c, 0x28,
            0x37, 0x29, 0x2c, 0x30, 0x31, 0x34, 0x34, 0x34, 0x1f, 0x27, 0x39, 0x3d, 0x38, 0x32,
            0x3c, 0x2e, 0x33, 0x34, 0x32, 0xff, 0xc0, 0x00, 0x0b, 0x08, 0x00, 0x01, 0x00, 0x01,
            0x01, 0x01, 0x11, 0x00, 0xff, 0xc4, 0x00, 0x14, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xc4,
            0x00, 0x14, 0x10, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00,
            0x3f, 0x00, 0x3f, 0xff, 0xd9,
        ]
    }

    fn valid_webp() -> &'static [u8] {
        &[
            0x52, 0x49, 0x46, 0x46, 0x22, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50,
            0x38, 0x20, 0x16, 0x00, 0x00, 0x00, 0x30, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x01, 0x00,
            0x01, 0x00, 0x0e, 0xc0, 0xfe, 0x25, 0xa4, 0x00, 0x03, 0x70, 0x00, 0x00, 0x00, 0x00,
        ]
    }

    fn vp8x_header(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = vec![
            b'R', b'I', b'F', b'F', 22, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'X',
            10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let width_minus_one = width.saturating_sub(1).to_le_bytes();
        let height_minus_one = height.saturating_sub(1).to_le_bytes();
        bytes[24..27].copy_from_slice(&width_minus_one[..3]);
        bytes[27..30].copy_from_slice(&height_minus_one[..3]);
        bytes
    }

    fn session(value: u64) -> DocumentSessionId {
        match DocumentSessionId::try_new(value) {
            Ok(id) => id,
            Err(error) => panic!("valid test session required: {error}"),
        }
    }

    fn scratch(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!(
            "umark-step9c-image-{}-{label}-{nonce}",
            std::process::id()
        ))
    }

    #[test]
    fn local_loader_resolves_supported_relative_bytes_without_network()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = scratch("load");
        let images = root.join("images");
        std::fs::create_dir_all(&images)?;
        let document = root.join("note.md");
        let image_path = images.join("中文 😀.PNG");
        let jpeg_path = images.join("photo.jpeg");
        let webp_path = images.join("photo.webp");
        let reveal_only_path = images.join("reveal.gif");
        std::fs::write(&document, b"![alt](images/x.png)")?;
        std::fs::write(&image_path, valid_png())?;
        std::fs::write(&jpeg_path, decodable_jpeg())?;
        std::fs::write(&webp_path, valid_webp())?;
        std::fs::write(&reveal_only_path, b"GIF89a")?;

        let loaded = load_local_image_blocking(&document, "images/中文%20😀.PNG#ignored")?;
        assert_eq!(loaded.source_path(), image_path);
        assert_eq!(loaded.image().frame_count(), 1);
        assert_eq!(loaded.image().size(0).width.0, 1);
        assert_eq!(loaded.image().size(0).height.0, 1);
        assert_eq!(
            resolve_local_image_path_blocking(&document, "images/reveal.gif")?,
            std::fs::canonicalize(&reveal_only_path)?
        );
        assert!(matches!(
            load_local_image_blocking(&document, "images/reveal.gif"),
            Err(LocalImageLoadError::UnsupportedFormat)
        ));
        let debug = format!("{loaded:?}");
        assert!(!debug.contains("137, 80, 78, 71"));
        for destination in ["images/photo.jpeg", "images/photo.webp"] {
            let loaded = match load_local_image_blocking(&document, destination) {
                Ok(loaded) => loaded,
                Err(error) => panic!("valid fixture {destination} failed: {error}"),
            };
            assert_eq!(loaded.image().frame_count(), 1);
            assert_eq!(loaded.image().size(0).width.0, 1);
            assert_eq!(loaded.image().size(0).height.0, 1);
        }
        for unsafe_destination in [
            "https://example.com/a.png",
            "file:///tmp/a.png",
            "/tmp/a.png",
            "//example.com/a.png",
            "../outside.png",
            "images/../../outside.png",
            " images/a.png",
            "images/a.png\nignored",
        ] {
            assert!(matches!(
                load_local_image_blocking(&document, unsafe_destination),
                Err(LocalImageLoadError::UnsafeDestination)
            ));
        }

        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn loader_rejects_missing_unsupported_symlink_and_oversized_files()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = scratch("errors");
        std::fs::create_dir_all(&root)?;
        let document = root.join("note.md");
        std::fs::write(&document, b"# doc")?;
        assert!(matches!(
            load_local_image_blocking(&document, "missing.png"),
            Err(LocalImageLoadError::Io {
                stage: "metadata",
                ..
            })
        ));
        assert!(matches!(
            load_local_image_blocking(&document, "image.avif"),
            Err(LocalImageLoadError::UnsupportedFormat)
        ));
        for unsupported in ["image.gif", "image.svg"] {
            std::fs::write(root.join(unsupported), b"inert unsupported bytes")?;
            assert!(matches!(
                load_local_image_blocking(&document, unsupported),
                Err(LocalImageLoadError::UnsupportedFormat)
            ));
        }

        let corrupt = root.join("corrupt.png");
        std::fs::write(&corrupt, &valid_png()[..33])?;
        assert!(matches!(
            load_local_image_blocking(&document, "corrupt.png"),
            Err(LocalImageLoadError::DecodeFailed)
        ));

        let wide = root.join("wide.png");
        let mut wide_bytes = valid_png().to_vec();
        wide_bytes[16..20].copy_from_slice(&(MAX_LOCAL_IMAGE_DIMENSION + 1).to_be_bytes());
        std::fs::write(&wide, wide_bytes)?;
        assert!(matches!(
            load_local_image_blocking(&document, "wide.png"),
            Err(LocalImageLoadError::ImageDimensionTooLarge {
                width,
                height: 1,
                max_dimension,
            }) if width == MAX_LOCAL_IMAGE_DIMENSION + 1
                && max_dimension == MAX_LOCAL_IMAGE_DIMENSION
        ));

        let pixel_bomb = root.join("pixel-bomb.webp");
        std::fs::write(&pixel_bomb, vp8x_header(4_097, 4_096))?;
        assert!(matches!(
            load_local_image_blocking(&document, "pixel-bomb.webp"),
            Err(LocalImageLoadError::DecodedImageTooLarge {
                actual_pixels,
                max_pixels,
            }) if actual_pixels == 4_097 * 4_096
                && max_pixels == MAX_LOCAL_IMAGE_DECODED_PIXELS
        ));

        let target = root.join("target.png");
        let link = root.join("link.png");
        std::fs::write(&target, b"png")?;
        std::os::unix::fs::symlink(&target, &link)?;
        assert!(matches!(
            load_local_image_blocking(&document, "link.png"),
            Err(LocalImageLoadError::SymbolicLink)
        ));

        let real_directory = root.join("real-images");
        let linked_directory = root.join("linked-images");
        std::fs::create_dir_all(&real_directory)?;
        std::fs::write(real_directory.join("nested.png"), b"png")?;
        std::os::unix::fs::symlink(&real_directory, &linked_directory)?;
        assert!(matches!(
            load_local_image_blocking(&document, "linked-images/nested.png"),
            Err(LocalImageLoadError::SymbolicLink)
        ));

        let large = root.join("large.png");
        let file = File::create(&large)?;
        file.set_len(MAX_LOCAL_IMAGE_BYTES + 1)?;
        assert!(matches!(
            load_local_image_blocking(&document, "large.png"),
            Err(LocalImageLoadError::TooLarge {
                actual_bytes,
                max_bytes,
            }) if actual_bytes == MAX_LOCAL_IMAGE_BYTES + 1
                && max_bytes == MAX_LOCAL_IMAGE_BYTES
        ));
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn predecode_headers_reject_corruption_and_dimension_bombs() -> Result<(), LocalImageLoadError>
    {
        assert_eq!(
            preflight_dimensions(ImageFormat::Png, valid_png()),
            Ok(ImageDimensions {
                width: 1,
                height: 1,
            })
        );
        assert_eq!(
            preflight_dimensions(ImageFormat::Jpeg, decodable_jpeg()),
            Ok(ImageDimensions {
                width: 1,
                height: 1,
            })
        );
        assert_eq!(
            preflight_dimensions(ImageFormat::Webp, valid_webp()),
            Ok(ImageDimensions {
                width: 1,
                height: 1,
            })
        );

        assert_eq!(
            preflight_dimensions(ImageFormat::Png, &valid_png()[..20]),
            Err(LocalImageLoadError::DecodeFailed)
        );
        assert_eq!(
            preflight_dimensions(ImageFormat::Jpeg, &valid_jpeg()[..40]),
            Err(LocalImageLoadError::DecodeFailed)
        );
        let mut corrupt_webp = valid_webp().to_vec();
        corrupt_webp[4] = 0;
        assert_eq!(
            preflight_dimensions(ImageFormat::Webp, &corrupt_webp),
            Err(LocalImageLoadError::DecodeFailed)
        );

        let mut wide_png = valid_png().to_vec();
        wide_png[16..20].copy_from_slice(&(MAX_LOCAL_IMAGE_DIMENSION + 1).to_be_bytes());
        assert_eq!(
            validate_dimensions(png_dimensions(&wide_png)?),
            Err(LocalImageLoadError::ImageDimensionTooLarge {
                width: MAX_LOCAL_IMAGE_DIMENSION + 1,
                height: 1,
                max_dimension: MAX_LOCAL_IMAGE_DIMENSION,
            })
        );

        let canvas = vp8x_header(4_097, 4_096);
        assert_eq!(
            validate_dimensions(webp_dimensions(&canvas)?),
            Err(LocalImageLoadError::DecodedImageTooLarge {
                actual_pixels: 4_097 * 4_096,
                max_pixels: MAX_LOCAL_IMAGE_DECODED_PIXELS,
            })
        );
        Ok(())
    }

    #[test]
    fn locked_gpui_formats_cover_supported_local_image_extensions() {
        for (path, expected) in [
            ("image.png", ImageFormat::Png),
            ("image.JPEG", ImageFormat::Jpeg),
            ("image.jpg", ImageFormat::Jpeg),
            ("image.webp", ImageFormat::Webp),
        ] {
            assert_eq!(image_format_for_path(Path::new(path)), Some(expected));
        }
        for unsupported in ["image.gif", "image.svg", "image.avif"] {
            assert_eq!(image_format_for_path(Path::new(unsupported)), None);
        }
    }

    #[test]
    fn coordinator_coalesces_and_rejects_stale_closed_foreign_and_duplicate()
    -> Result<(), Box<dyn std::error::Error>> {
        let id = session(1);
        let generation = PreviewDocumentGeneration::INITIAL.checked_next()?;
        let mut coordinator = LocalImageLoadCoordinator::new().map_err(io::Error::other)?;
        let ticket = match coordinator
            .prepare(id, generation, 7)
            .map_err(io::Error::other)?
        {
            LocalImageLoadPreparation::Spawn(ticket) => ticket,
            LocalImageLoadPreparation::Coalesced(_) => panic!("first image request must spawn"),
        };
        assert!(matches!(
            coordinator
                .prepare(id, generation, 7)
                .map_err(io::Error::other)?,
            LocalImageLoadPreparation::Coalesced(_)
        ));
        assert_eq!(
            coordinator.accept(&ticket, Some(generation.checked_next()?)),
            LocalImageLoadAcceptance::StaleGeneration
        );
        assert_eq!(
            coordinator.accept(&ticket, Some(generation)),
            LocalImageLoadAcceptance::Duplicate
        );

        let invalidated = match coordinator
            .prepare(id, generation, 9)
            .map_err(io::Error::other)?
        {
            LocalImageLoadPreparation::Spawn(ticket) => ticket,
            LocalImageLoadPreparation::Coalesced(_) => {
                panic!("new path-sensitive image request must spawn")
            }
        };
        coordinator.invalidate_session(id);
        assert_eq!(
            coordinator.accept(&invalidated, Some(generation)),
            LocalImageLoadAcceptance::StaleGeneration
        );
        assert!(matches!(
            coordinator
                .prepare(id, generation, 9)
                .map_err(io::Error::other)?,
            LocalImageLoadPreparation::Spawn(_)
        ));

        let second = match coordinator
            .prepare(id, generation, 8)
            .map_err(io::Error::other)?
        {
            LocalImageLoadPreparation::Spawn(ticket) => ticket,
            LocalImageLoadPreparation::Coalesced(_) => panic!("new node must spawn"),
        };
        let mut foreign = LocalImageLoadCoordinator::new().map_err(io::Error::other)?;
        assert_eq!(
            foreign.accept(&second, Some(generation)),
            LocalImageLoadAcceptance::ForeignCoordinator
        );
        coordinator.close(id);
        assert_eq!(
            coordinator.accept(&second, Some(generation)),
            LocalImageLoadAcceptance::Closed
        );
        Ok(())
    }
}
