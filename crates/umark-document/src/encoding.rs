use crate::line_ending::LineEnding;

/// A text encoding supported by the document core.
///
/// Step 4D strictly decodes UTF-8 at the file boundary. Other encodings remain
/// an explicit future extension rather than a lossy fallback.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum TextEncoding {
    /// Unicode encoded as UTF-8.
    #[default]
    Utf8,
}

/// Whether UTF-8 source bytes contained a leading byte-order mark.
///
/// The BOM is metadata, not a `U+FEFF` scalar stored in the text rope. File I/O
/// strips and restores only the three-byte marker at physical byte offset zero.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Utf8Bom {
    /// The source bytes did not start with a UTF-8 BOM.
    #[default]
    Absent,
    /// The source bytes started with a UTF-8 BOM.
    Present,
}

impl Utf8Bom {
    /// Returns whether source bytes contained a leading UTF-8 BOM.
    #[must_use]
    pub const fn is_present(self) -> bool {
        matches!(self, Self::Present)
    }
}

/// Metadata that affects file boundaries without normalizing document text.
///
/// `preferred_line_ending` selects the delimiter for future inserted lines; it
/// does not claim that every existing line uses that delimiter.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct DocumentMetadata {
    /// The source text encoding.
    pub encoding: TextEncoding,
    /// Whether the source byte stream carried a UTF-8 BOM.
    pub bom: Utf8Bom,
    /// The line ending future insertions should prefer.
    pub preferred_line_ending: LineEnding,
}

impl DocumentMetadata {
    /// Creates document metadata without transforming any text.
    #[must_use]
    pub const fn new(
        encoding: TextEncoding,
        bom: Utf8Bom,
        preferred_line_ending: LineEnding,
    ) -> Self {
        Self {
            encoding,
            bom,
            preferred_line_ending,
        }
    }

    /// Returns the source text encoding.
    #[must_use]
    pub const fn encoding(self) -> TextEncoding {
        self.encoding
    }

    /// Returns the source BOM state.
    #[must_use]
    pub const fn bom(self) -> Utf8Bom {
        self.bom
    }

    /// Returns the preferred delimiter for future inserted lines.
    #[must_use]
    pub const fn preferred_line_ending(self) -> LineEnding {
        self.preferred_line_ending
    }
}

impl Default for DocumentMetadata {
    fn default() -> Self {
        Self::new(TextEncoding::Utf8, Utf8Bom::Absent, LineEnding::Lf)
    }
}

#[cfg(test)]
mod tests {
    use crate::line_ending::LineEnding;

    use super::{DocumentMetadata, TextEncoding, Utf8Bom};

    #[test]
    fn metadata_default_is_utf8_without_bom_and_lf_preference() {
        let metadata = DocumentMetadata::default();
        assert_eq!(metadata.encoding(), TextEncoding::Utf8);
        assert_eq!(metadata.bom(), Utf8Bom::Absent);
        assert!(!metadata.bom().is_present());
        assert_eq!(metadata.preferred_line_ending(), LineEnding::Lf);
    }

    #[test]
    fn explicit_metadata_preserves_each_independent_value() {
        let metadata =
            DocumentMetadata::new(TextEncoding::Utf8, Utf8Bom::Present, LineEnding::CrLf);
        assert_eq!(metadata.encoding, TextEncoding::Utf8);
        assert!(metadata.bom.is_present());
        assert_eq!(metadata.preferred_line_ending, LineEnding::CrLf);
    }
}
