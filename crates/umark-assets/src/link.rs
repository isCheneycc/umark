//! Markdown image-link construction without parser or renderer dependencies.

use std::path::{Component, Path, PathBuf};

use crate::AttachmentError;

/// Derives Unicode-preserving default alt text from a source file stem.
pub fn alt_text_from_path(path: &Path) -> Result<String, AttachmentError> {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| AttachmentError::NonUtf8FileName {
            path: path.to_path_buf(),
        })
}

/// Creates one Markdown image fragment with escaped alt text.
#[must_use]
pub fn markdown_image(alt: &str, destination: &str) -> String {
    let escaped_alt = alt
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
        .replace(['\r', '\n'], " ");
    format!("![{escaped_alt}]({destination})")
}

/// Percent-encodes ASCII bytes that have Markdown or URI delimiter semantics.
///
/// Unicode scalar values are retained verbatim. `/`, `.`, `-`, `_`, and `~`
/// remain readable, so the default output is exactly
/// `./assets/document/image.png`.
#[must_use]
pub fn percent_encode_path(path: &str) -> String {
    let mut encoded = String::with_capacity(path.len());
    for character in path.chars() {
        if character.is_ascii() {
            let byte = character as u8;
            if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'-' | b'_' | b'~') {
                encoded.push(character);
            } else {
                push_percent_encoded(&mut encoded, byte);
            }
        } else {
            encoded.push(character);
        }
    }
    encoded
}

/// Decodes Umark-generated percent escapes into a platform path.
pub fn percent_decode_path(destination: &str) -> Result<PathBuf, AttachmentError> {
    let bytes = destination.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(AttachmentError::InvalidPercentEncoding {
                    destination: destination.to_owned(),
                });
            }
            let high = hex_value(bytes[index + 1]);
            let low = hex_value(bytes[index + 2]);
            let (Some(high), Some(low)) = (high, low) else {
                return Err(AttachmentError::InvalidPercentEncoding {
                    destination: destination.to_owned(),
                });
            };
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            let character = destination[index..].chars().next().ok_or_else(|| {
                AttachmentError::InvalidPercentEncoding {
                    destination: destination.to_owned(),
                }
            })?;
            let mut utf8 = [0_u8; 4];
            decoded.extend_from_slice(character.encode_utf8(&mut utf8).as_bytes());
            index += character.len_utf8();
        }
    }
    let decoded =
        String::from_utf8(decoded).map_err(|_| AttachmentError::InvalidPercentEncoding {
            destination: destination.to_owned(),
        })?;
    Ok(PathBuf::from(decoded))
}

pub(crate) fn lexical_normalize_absolute(path: &Path) -> Result<PathBuf, AttachmentError> {
    if !path.is_absolute() {
        return Err(AttachmentError::PathMustBeAbsolute {
            field: "request",
            path: path.to_path_buf(),
        });
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Path::new("/")),
            Component::CurDir => {}
            Component::Normal(segment) => normalized.push(segment),
            Component::ParentDir => {
                if !normalized.pop() {
                    return Err(AttachmentError::InvalidLexicalPath {
                        path: path.to_path_buf(),
                    });
                }
            }
        }
    }
    Ok(normalized)
}

pub(crate) fn relative_path(from_directory: &Path, target: &Path) -> PathBuf {
    let from_components = from_directory.components().collect::<Vec<_>>();
    let target_components = target.components().collect::<Vec<_>>();
    let common = from_components
        .iter()
        .zip(&target_components)
        .take_while(|(left, right)| left == right)
        .count();
    let mut relative = PathBuf::new();
    for component in &from_components[common..] {
        if matches!(component, Component::Normal(_)) {
            relative.push("..");
        }
    }
    for component in &target_components[common..] {
        relative.push(component.as_os_str());
    }
    relative
}

pub(crate) fn markdown_path(
    path: &Path,
    add_current_prefix: bool,
) -> Result<String, AttachmentError> {
    let value = path
        .to_str()
        .ok_or_else(|| AttachmentError::NonUtf8FileName {
            path: path.to_path_buf(),
        })?;
    let value = value.replace('\\', "/");
    let value = if add_current_prefix && !value.starts_with("../") && value != "." {
        format!("./{value}")
    } else {
        value
    };
    Ok(percent_encode_path(&value))
}

fn push_percent_encoded(output: &mut String, byte: u8) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    output.push('%');
    output.push(char::from(HEX[usize::from(byte >> 4)]));
    output.push(char::from(HEX[usize::from(byte & 0x0f)]));
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
