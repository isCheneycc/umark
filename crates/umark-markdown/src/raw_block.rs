//! Conservative classification for fenced syntaxes Umark does not execute.

/// Unsupported fenced language with an explicit inert-raw policy.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum UnsupportedFencedLanguage {
    /// Mermaid diagram source.
    Mermaid,
    /// PlantUML diagram source using the full language name.
    PlantUml,
    /// PlantUML diagram source using the common short name.
    Puml,
}

/// Classifies only an exact supported first info token.
///
/// Ordinary text containing similar substrings is intentionally not treated as
/// an unsupported extension.
pub(crate) fn classify_unsupported_fenced_language(
    info: &str,
) -> Option<UnsupportedFencedLanguage> {
    match info.split_whitespace().next()? {
        "mermaid" => Some(UnsupportedFencedLanguage::Mermaid),
        "plantuml" => Some(UnsupportedFencedLanguage::PlantUml),
        "puml" => Some(UnsupportedFencedLanguage::Puml),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{UnsupportedFencedLanguage, classify_unsupported_fenced_language};

    #[test]
    fn classifier_is_exact_and_uses_only_first_info_token() {
        assert_eq!(
            classify_unsupported_fenced_language("mermaid theme=dark"),
            Some(UnsupportedFencedLanguage::Mermaid)
        );
        assert_eq!(
            classify_unsupported_fenced_language("plantuml"),
            Some(UnsupportedFencedLanguage::PlantUml)
        );
        assert_eq!(
            classify_unsupported_fenced_language("puml extra"),
            Some(UnsupportedFencedLanguage::Puml)
        );
        assert_eq!(classify_unsupported_fenced_language("Mermaid"), None);
        assert_eq!(classify_unsupported_fenced_language("not-mermaid"), None);
        assert_eq!(classify_unsupported_fenced_language(""), None);
    }
}
