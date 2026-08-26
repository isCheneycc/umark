//! Quick Look link classification and URL-attribute encoding.

/// A destination class with an explicit navigation policy.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum QuickLookLinkKind {
    /// A clickable `http`, `https`, or `mailto` destination.
    External,
    /// A clickable fragment within the generated document.
    LocalAnchor,
    /// A relative destination shown with link appearance but no navigation.
    RelativeInert,
    /// A dangerous, absolute-local, malformed, or unknown destination.
    Unsupported,
}

/// Classifies an untrusted Markdown link destination without parsing or I/O.
#[must_use]
pub fn classify_link(destination: &str) -> QuickLookLinkKind {
    if destination.is_empty()
        || destination
            .bytes()
            .any(|byte| byte == 0 || byte.is_ascii_whitespace())
    {
        return QuickLookLinkKind::Unsupported;
    }
    if destination.starts_with('#') {
        return QuickLookLinkKind::LocalAnchor;
    }
    if destination.starts_with('/') || destination.starts_with('\\') {
        return QuickLookLinkKind::Unsupported;
    }
    if let Some(scheme) = scheme(destination) {
        let remainder = &destination[scheme.len() + 1..];
        if (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
            && remainder.starts_with("//")
            && remainder.len() > 2
            || scheme.eq_ignore_ascii_case("mailto") && !remainder.is_empty()
        {
            QuickLookLinkKind::External
        } else {
            QuickLookLinkKind::Unsupported
        }
    } else {
        QuickLookLinkKind::RelativeInert
    }
}

/// Percent-encodes characters that are unsafe in a quoted URL attribute.
///
/// This helper is used only after [`classify_link`] has accepted the scheme.
#[must_use]
pub fn encode_url_attribute(destination: &str) -> String {
    let mut output = String::with_capacity(destination.len());
    for byte in destination.as_bytes() {
        if is_url_attribute_byte(*byte) {
            output.push(char::from(*byte));
        } else {
            output.push('%');
            output.push(HEX[usize::from(byte >> 4)]);
            output.push(HEX[usize::from(byte & 0x0F)]);
        }
    }
    output
}

fn scheme(destination: &str) -> Option<&str> {
    let colon = destination.find(':')?;
    let candidate = &destination[..colon];
    let mut characters = candidate.chars();
    let first = characters.next()?;
    if !first.is_ascii_alphabetic()
        || !characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        })
    {
        return None;
    }
    Some(candidate)
}

fn is_url_attribute_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'-' | b'.'
                | b'_'
                | b'~'
                | b':'
                | b'/'
                | b'?'
                | b'#'
                | b'['
                | b']'
                | b'@'
                | b'!'
                | b'$'
                | b'&'
                | b'('
                | b')'
                | b'*'
                | b'+'
                | b','
                | b';'
                | b'='
                | b'%'
        )
}

const HEX: [char; 16] = [
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'A', 'B', 'C', 'D', 'E', 'F',
];
