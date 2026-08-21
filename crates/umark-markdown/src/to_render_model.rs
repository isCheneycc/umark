//! Conversion helpers shared by the Markdown-to-render-model boundary.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fmt;

/// Allocates stable, document-local heading anchors during one parse.
///
/// Create one allocator for each parse. Anchors are based only on the
/// heading's semantic plain text and are unique within that allocator.
#[derive(Debug, Default)]
pub(crate) struct Anchorizer {
    assigned: HashSet<String>,
    last_suffix: HashMap<String, u64>,
}

impl Anchorizer {
    /// Creates an empty document-local anchor allocator.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Returns a unique owned anchor for `heading_text`.
    ///
    /// ASCII letters are lowercased, Unicode letters and numbers are
    /// retained, and runs of whitespace or hyphens become one `-`. Other
    /// punctuation and emoji are discarded. A heading with no retained text
    /// uses `section` as its base anchor.
    pub(crate) fn anchor_for(&mut self, heading_text: &str) -> Result<String, AnchorError> {
        let base = normalized_anchor(heading_text);

        if self.assigned.insert(base.clone()) {
            let _ = self.last_suffix.insert(base.clone(), 1);
            return Ok(base);
        }

        let last_suffix = self.last_suffix.get(&base).copied().unwrap_or(1);
        let mut suffix = checked_next_suffix(&base, last_suffix)?;

        loop {
            let candidate = format!("{base}-{suffix}");
            if self.assigned.insert(candidate.clone()) {
                let _ = self.last_suffix.insert(base, suffix);
                return Ok(candidate);
            }
            suffix = checked_next_suffix(&base, suffix)?;
        }
    }
}

/// Failure to allocate a unique document-local heading anchor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum AnchorError {
    /// The duplicate counter for a normalized base anchor reached `u64::MAX`.
    CounterOverflow {
        /// Normalized base anchor whose counter was exhausted.
        base: String,
    },
}

impl fmt::Display for AnchorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CounterOverflow { base } => {
                write!(formatter, "heading anchor counter exhausted for {base:?}")
            }
        }
    }
}

impl Error for AnchorError {}

fn checked_next_suffix(base: &str, current: u64) -> Result<u64, AnchorError> {
    current
        .checked_add(1)
        .ok_or_else(|| AnchorError::CounterOverflow {
            base: base.to_owned(),
        })
}

fn normalized_anchor(heading_text: &str) -> String {
    let mut anchor = String::with_capacity(heading_text.len());
    let mut separator_pending = false;

    for character in heading_text.chars() {
        if character.is_alphanumeric() {
            if separator_pending && !anchor.is_empty() {
                anchor.push('-');
            }
            separator_pending = false;

            if character.is_ascii() {
                anchor.push(character.to_ascii_lowercase());
            } else {
                anchor.push(character);
            }
        } else if character.is_whitespace() || character == '-' {
            separator_pending = !anchor.is_empty();
        }
    }

    if anchor.is_empty() {
        "section".to_owned()
    } else {
        anchor
    }
}

#[cfg(test)]
mod tests {
    use super::{AnchorError, Anchorizer};

    #[test]
    fn preserves_unicode_letters_and_numbers() {
        let mut anchorizer = Anchorizer::new();

        assert_eq!(
            anchorizer.anchor_for("中文 标题 2026"),
            Ok("中文-标题-2026".to_owned())
        );
    }

    #[test]
    fn emoji_only_heading_uses_section_fallback() {
        let mut anchorizer = Anchorizer::new();

        assert_eq!(anchorizer.anchor_for("😀 🚀"), Ok("section".to_owned()));
    }

    #[test]
    fn duplicate_anchors_receive_monotonic_suffixes() {
        let mut anchorizer = Anchorizer::new();

        assert_eq!(anchorizer.anchor_for("Title"), Ok("title".to_owned()));
        assert_eq!(anchorizer.anchor_for("title"), Ok("title-2".to_owned()));
        assert_eq!(anchorizer.anchor_for("TITLE"), Ok("title-3".to_owned()));
    }

    #[test]
    fn generated_anchor_never_collides_with_a_previously_assigned_slug() {
        let mut anchorizer = Anchorizer::new();

        assert_eq!(anchorizer.anchor_for("A"), Ok("a".to_owned()));
        assert_eq!(anchorizer.anchor_for("A-2"), Ok("a-2".to_owned()));
        assert_eq!(anchorizer.anchor_for("A"), Ok("a-3".to_owned()));
    }

    #[test]
    fn whitespace_and_hyphens_collapse_while_punctuation_is_discarded() {
        let mut anchorizer = Anchorizer::new();

        assert_eq!(
            anchorizer.anchor_for("  Hello,,, -- world!!!  "),
            Ok("hello-world".to_owned())
        );
        assert_eq!(
            anchorizer.anchor_for("API/URL🚀v2"),
            Ok("apiurlv2".to_owned())
        );
    }

    #[test]
    fn checked_counter_overflow_is_reported() {
        let mut anchorizer = Anchorizer::new();
        let _ = anchorizer.assigned.insert("same".to_owned());
        let _ = anchorizer.last_suffix.insert("same".to_owned(), u64::MAX);

        assert_eq!(
            anchorizer.anchor_for("same"),
            Err(AnchorError::CounterOverflow {
                base: "same".to_owned(),
            })
        );
    }
}
