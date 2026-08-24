//! Side-effect-free preview-link classification.

/// A link classification safe for the native preview boundary.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PreviewLinkKind {
    /// An `http:` or `https:` destination.
    ExternalHttp,
    /// A `mailto:` destination.
    ExternalMail,
    /// A fragment beginning with `#`.
    InDocumentAnchor,
    /// A relative path whose extension is a recognized Markdown extension.
    RelativeDocument,
    /// A relative resource path such as an image target.
    RelativeResource,
    /// A disallowed, unknown, absolute-local, or scheme-relative destination.
    UnsupportedScheme,
}

/// A classified link emitted to the application without opening it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewLink {
    /// Destination exactly as supplied by the render model.
    pub destination: String,
    /// Optional Markdown title.
    pub title: String,
    /// Security classification decided without I/O.
    pub kind: PreviewLinkKind,
}

impl PreviewLink {
    /// Classifies a destination without normalizing, opening, or resolving it.
    #[must_use]
    pub fn classify(destination: impl Into<String>, title: impl Into<String>) -> Self {
        let destination = destination.into();
        let kind = classify_destination(&destination);
        Self {
            destination,
            title: title.into(),
            kind,
        }
    }
}

fn classify_destination(destination: &str) -> PreviewLinkKind {
    if destination.starts_with('#') {
        return PreviewLinkKind::InDocumentAnchor;
    }

    let trimmed = destination.trim_start();
    if trimmed.starts_with("//") || trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return PreviewLinkKind::UnsupportedScheme;
    }

    if let Some((scheme, _)) = split_scheme(trimmed) {
        return match scheme.to_ascii_lowercase().as_str() {
            "http" | "https" => PreviewLinkKind::ExternalHttp,
            "mailto" => PreviewLinkKind::ExternalMail,
            _ => PreviewLinkKind::UnsupportedScheme,
        };
    }

    if is_markdown_path(trimmed) {
        PreviewLinkKind::RelativeDocument
    } else {
        PreviewLinkKind::RelativeResource
    }
}

fn split_scheme(destination: &str) -> Option<(&str, &str)> {
    let colon = destination.find(':')?;
    let scheme = &destination[..colon];
    let mut characters = scheme.chars();
    let first = characters.next()?;
    if !first.is_ascii_alphabetic()
        || !characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        })
    {
        return None;
    }
    Some((scheme, &destination[colon + 1..]))
}

fn is_markdown_path(destination: &str) -> bool {
    let path = destination
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    let extension = path.rsplit_once('.').map(|(_, extension)| extension);
    extension.is_some_and(|extension| {
        ["md", "markdown", "mdown", "mkd", "mkdn"]
            .iter()
            .any(|accepted| extension.eq_ignore_ascii_case(accepted))
    })
}

#[cfg(test)]
mod tests {
    use super::{PreviewLink, PreviewLinkKind};

    #[test]
    fn classifies_allowed_and_renderer_relative_links() {
        for (destination, expected) in [
            ("https://example.com", PreviewLinkKind::ExternalHttp),
            ("HTTP://example.com", PreviewLinkKind::ExternalHttp),
            ("mailto:hello@example.com", PreviewLinkKind::ExternalMail),
            ("#heading", PreviewLinkKind::InDocumentAnchor),
            ("notes/中文.MD#part", PreviewLinkKind::RelativeDocument),
            ("images/photo.png", PreviewLinkKind::RelativeResource),
        ] {
            assert_eq!(PreviewLink::classify(destination, "").kind, expected);
        }
    }

    #[test]
    fn rejects_executable_network_local_and_custom_schemes() {
        for destination in [
            "javascript:alert(1)",
            "data:text/plain,hello",
            "file:///tmp/a.md",
            "custom:value",
            "//example.com/path",
            "/absolute/path.md",
            "\\\\server\\share",
        ] {
            assert_eq!(
                PreviewLink::classify(destination, "").kind,
                PreviewLinkKind::UnsupportedScheme,
                "{destination}"
            );
        }
    }

    #[test]
    fn does_not_hide_scheme_with_leading_whitespace() {
        assert_eq!(
            PreviewLink::classify("  javascript:alert(1)", "").kind,
            PreviewLinkKind::UnsupportedScheme
        );
    }
}
