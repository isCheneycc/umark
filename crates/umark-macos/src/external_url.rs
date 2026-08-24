//! Checked external-URL policy for the macOS system-open boundary.
//!
//! The renderer still performs the final `gpui::App::open_url` call because
//! GPUI owns the running macOS application context. This module ensures only
//! the public NSWorkspace-backed allowlist reaches that call.

use std::fmt;

/// An external URL approved for the public macOS system opener.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct CheckedExternalUrl(String);

impl CheckedExternalUrl {
    /// Validates the complete external destination without rewriting it.
    pub fn parse(destination: &str) -> Result<Self, ExternalUrlError> {
        if destination.trim() != destination
            || destination
                .chars()
                .any(|character| character.is_control() || character.is_whitespace())
            || destination.contains('\\')
        {
            return Err(ExternalUrlError::InvalidSyntax);
        }
        let Some((scheme, remainder)) = destination.split_once(':') else {
            return Err(ExternalUrlError::MissingScheme);
        };
        if remainder.is_empty() {
            return Err(ExternalUrlError::InvalidSyntax);
        }
        match scheme.to_ascii_lowercase().as_str() {
            "http" | "https" => {
                let Some(authority_and_path) = remainder.strip_prefix("//") else {
                    return Err(ExternalUrlError::InvalidSyntax);
                };
                let authority_end = match authority_and_path.find(['/', '?', '#']) {
                    Some(index) => index,
                    None => authority_and_path.len(),
                };
                let authority = &authority_and_path[..authority_end];
                let host_and_port = authority
                    .rsplit_once('@')
                    .map_or(authority, |(_, host_and_port)| host_and_port);
                if host_and_port.is_empty() || host_and_port.starts_with(':') {
                    return Err(ExternalUrlError::InvalidSyntax);
                }
            }
            "mailto" => {
                if remainder.starts_with("//") {
                    return Err(ExternalUrlError::InvalidSyntax);
                }
            }
            _ => return Err(ExternalUrlError::UnsupportedScheme),
        }
        Ok(Self(destination.to_owned()))
    }

    /// Returns the exact validated destination for GPUI's public system call.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Failure raised before an unsafe or malformed URL reaches macOS.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExternalUrlError {
    /// No URI scheme was supplied.
    MissingScheme,
    /// The scheme is outside Umark's http/https/mailto allowlist.
    UnsupportedScheme,
    /// Whitespace, controls, or malformed scheme-specific syntax was found.
    InvalidSyntax,
}

impl fmt::Display for ExternalUrlError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::MissingScheme => "external URL is missing a scheme",
            Self::UnsupportedScheme => "external URL scheme is not allowed",
            Self::InvalidSyntax => "external URL syntax is invalid",
        })
    }
}

impl std::error::Error for ExternalUrlError {}

#[cfg(test)]
mod tests {
    use super::{CheckedExternalUrl, ExternalUrlError};

    #[test]
    fn allows_only_public_http_https_and_mailto_destinations() {
        for value in [
            "https://example.com/path",
            "HTTP://example.com",
            "mailto:hello@example.com",
        ] {
            let checked = match CheckedExternalUrl::parse(value) {
                Ok(checked) => checked,
                Err(error) => panic!("valid external URL rejected: {error}"),
            };
            assert_eq!(checked.as_str(), value);
        }

        for value in [
            "javascript:alert(1)",
            "data:text/plain,x",
            "file:///tmp/x",
            "custom:value",
        ] {
            assert_eq!(
                CheckedExternalUrl::parse(value),
                Err(ExternalUrlError::UnsupportedScheme)
            );
        }
    }

    #[test]
    fn rejects_missing_or_ambiguous_external_syntax() {
        for value in [
            "example.com",
            " https://example.com",
            "https:",
            "https:path",
            "https:///path",
            "https://?query",
            "https://#fragment",
            "https://user@/path",
            "https://example.com/a b",
            "https:\\example.com",
            "mailto://hello@example.com",
            "mailto:",
            "https://example.com\nnext",
        ] {
            assert!(CheckedExternalUrl::parse(value).is_err(), "{value:?}");
        }
    }
}
