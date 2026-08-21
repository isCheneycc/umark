//! Parser behavior selected independently from Comrak's public option types.

/// CommonMark language level implemented by the Markdown core.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CommonMarkVersion {
    /// CommonMark 0.31.2.
    V0_31_2,
}

/// Owned, comparable parser configuration for one Markdown parse.
///
/// This deliberately mirrors only Umark's supported policy. It does not expose
/// `comrak::Options`, so parser implementation details cannot leak across the
/// crate boundary.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct MarkdownOptions {
    /// CommonMark language level.
    pub commonmark_version: CommonMarkVersion,
    /// Enable GFM tables.
    pub gfm_table: bool,
    /// Enable GFM task-list items.
    pub gfm_tasklist: bool,
    /// Enable GFM strikethrough.
    pub gfm_strikethrough: bool,
    /// Enable GFM autolinks.
    pub gfm_autolink: bool,
    /// Enable the GFM raw-HTML tag filter.
    pub gfm_tagfilter: bool,
    /// Exact delimiter used to recognize front matter, when enabled.
    pub front_matter_delimiter: Option<String>,
    /// Ask the parser to retain spans for escaped characters.
    pub escaped_char_spans: bool,
    /// Interpret parser columns as character rather than UTF-8 byte columns.
    ///
    /// Umark's default is `false`; source-map conversion relies on byte columns.
    pub sourcepos_chars: bool,
    /// Enable smart punctuation rewriting.
    pub smart_punctuation: bool,
    /// Enable relaxed autolink recognition.
    pub relaxed_autolinks: bool,
    /// Enable relaxed task-list marker matching.
    pub relaxed_tasklist: bool,
    /// Recognize task-list markers inside table cells.
    pub tasklist_in_table: bool,
    /// Enable math syntax.
    pub math: bool,
    /// Enable footnotes.
    pub footnotes: bool,
    /// Enable inline footnotes.
    pub inline_footnotes: bool,
    /// Enable wiki links.
    pub wikilinks: bool,
    /// Enable alert blocks.
    pub alerts: bool,
    /// Enable description lists.
    pub description_lists: bool,
    /// Enable multiline block quotes.
    pub multiline_block_quotes: bool,
    /// Enable superscript syntax.
    pub superscript: bool,
    /// Enable subscript syntax.
    pub subscript: bool,
    /// Enable underline syntax.
    pub underline: bool,
    /// Enable highlight syntax.
    pub highlight: bool,
    /// Enable insert syntax.
    pub insert: bool,
    /// Enable spoiler syntax.
    pub spoiler: bool,
    /// Enable emoji shortcodes.
    pub shortcodes: bool,
    /// Enable block directives.
    pub block_directives: bool,
    /// Enable CJK-friendly emphasis parsing.
    pub cjk_friendly_emphasis: bool,
}

impl Default for MarkdownOptions {
    fn default() -> Self {
        Self {
            commonmark_version: CommonMarkVersion::V0_31_2,
            gfm_table: true,
            gfm_tasklist: true,
            gfm_strikethrough: true,
            gfm_autolink: true,
            gfm_tagfilter: true,
            front_matter_delimiter: Some(String::from("---")),
            escaped_char_spans: true,
            sourcepos_chars: false,
            smart_punctuation: false,
            relaxed_autolinks: false,
            relaxed_tasklist: false,
            tasklist_in_table: false,
            math: false,
            footnotes: false,
            inline_footnotes: false,
            wikilinks: false,
            alerts: false,
            description_lists: false,
            multiline_block_quotes: false,
            superscript: false,
            subscript: false,
            underline: false,
            highlight: false,
            insert: false,
            spoiler: false,
            shortcodes: false,
            block_directives: false,
            cjk_friendly_emphasis: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CommonMarkVersion, MarkdownOptions};

    #[test]
    fn defaults_lock_umark_markdown_policy() {
        let options = MarkdownOptions::default();
        assert_eq!(options.commonmark_version, CommonMarkVersion::V0_31_2);
        assert!(options.gfm_table);
        assert!(options.gfm_tasklist);
        assert!(options.gfm_strikethrough);
        assert!(options.gfm_autolink);
        assert!(options.gfm_tagfilter);
        assert_eq!(options.front_matter_delimiter.as_deref(), Some("---"));
        assert!(options.escaped_char_spans);
        assert!(!options.sourcepos_chars);
        assert!(!options.smart_punctuation);
        assert!(!options.relaxed_autolinks);
        assert!(!options.relaxed_tasklist);
        assert!(!options.tasklist_in_table);
        assert!(!options.math);
        assert!(!options.footnotes);
        assert!(!options.inline_footnotes);
        assert!(!options.wikilinks);
        assert!(!options.alerts);
        assert!(!options.description_lists);
        assert!(!options.multiline_block_quotes);
        assert!(!options.superscript);
        assert!(!options.subscript);
        assert!(!options.underline);
        assert!(!options.highlight);
        assert!(!options.insert);
        assert!(!options.spoiler);
        assert!(!options.shortcodes);
        assert!(!options.block_directives);
        assert!(!options.cjk_friendly_emphasis);
    }
}
