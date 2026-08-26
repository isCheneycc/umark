//! Context-specific HTML escaping helpers.

/// Escapes untrusted text for an HTML text node.
///
/// Embedded NUL is rendered as the visible control-picture `␀`; it is never
/// copied into the returned HTML data.
#[must_use]
pub fn escape_html_text(value: &str) -> String {
    escape(value)
}

/// Escapes untrusted text for a quoted HTML attribute.
///
/// Attribute callers must still classify URL values before using this helper.
#[must_use]
pub fn escape_html_attribute(value: &str) -> String {
    escape(value)
}

fn escape(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        let escaped = escaped_fragment(character);
        if escaped.is_empty() {
            output.push(character);
        } else {
            output.push_str(escaped);
        }
    }
    output
}

pub(crate) const fn escaped_fragment(character: char) -> &'static str {
    match character {
        '&' => "&amp;",
        '<' => "&lt;",
        '>' => "&gt;",
        '"' => "&quot;",
        '\'' => "&#39;",
        '\0' => "␀",
        _ => "",
    }
}
