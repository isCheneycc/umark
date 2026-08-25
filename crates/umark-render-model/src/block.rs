//! Fully owned renderer-neutral block semantics.

use crate::code::CodeBlock;
use crate::document::RenderNodeId;
use crate::inline::{PlainTextOptions, RawTextPolicy, RenderInline};
use crate::table::TableBlock;

/// A semantic block with snapshot-local identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenderBlock {
    /// Identity unique within the containing render document.
    pub id: RenderNodeId,
    /// Semantic block content.
    pub kind: RenderBlockKind,
}

impl RenderBlock {
    /// Extracts plain text without trimming, normalizing, or executing raw content.
    #[must_use]
    pub fn plain_text(&self, options: PlainTextOptions) -> String {
        let mut output = String::new();
        self.append_plain_text(&mut output, options);
        output
    }

    pub(crate) fn append_plain_text(&self, output: &mut String, options: PlainTextOptions) {
        match &self.kind {
            RenderBlockKind::Paragraph(paragraph) => {
                append_inlines(&paragraph.inlines, output, options);
            }
            RenderBlockKind::Heading(heading) => {
                append_inlines(&heading.inlines, output, options);
            }
            RenderBlockKind::BlockQuote(quote) => {
                append_blocks(&quote.blocks, output, options);
            }
            RenderBlockKind::List(list) => {
                for (item_index, item) in list.items.iter().enumerate() {
                    if item_index != 0 {
                        output.push('\n');
                    }
                    append_blocks(&item.blocks, output, options);
                }
            }
            RenderBlockKind::CodeBlock(code) => output.push_str(&code.literal),
            RenderBlockKind::Table(table) => append_table(table, output, options),
            RenderBlockKind::ThematicBreak => {}
            RenderBlockKind::Raw(raw) => {
                if options.raw == RawTextPolicy::IncludeSource {
                    output.push_str(&raw.source);
                }
            }
        }
    }
}

/// Renderer-neutral block semantics.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RenderBlockKind {
    /// Paragraph block.
    Paragraph(ParagraphBlock),
    /// Heading block.
    Heading(HeadingBlock),
    /// Nested block quote.
    BlockQuote(BlockQuoteBlock),
    /// Bullet or ordered list.
    List(ListBlock),
    /// Fenced or indented code block.
    CodeBlock(CodeBlock),
    /// GFM table.
    Table(TableBlock),
    /// Thematic break.
    ThematicBreak,
    /// Inert raw source.
    Raw(RawBlock),
}

/// Paragraph inline content.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ParagraphBlock {
    /// Inline nodes in display order.
    pub inlines: Vec<RenderInline>,
}

/// A valid CommonMark heading level.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum HeadingLevel {
    /// Level-one heading.
    H1,
    /// Level-two heading.
    H2,
    /// Level-three heading.
    H3,
    /// Level-four heading.
    H4,
    /// Level-five heading.
    H5,
    /// Level-six heading.
    H6,
}

impl HeadingLevel {
    /// Returns the numeric level in the inclusive range 1 through 6.
    #[must_use]
    pub const fn number(self) -> u8 {
        match self {
            Self::H1 => 1,
            Self::H2 => 2,
            Self::H3 => 3,
            Self::H4 => 4,
            Self::H5 => 5,
            Self::H6 => 6,
        }
    }
}

/// Heading semantics and a document-local renderer anchor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HeadingBlock {
    /// Heading level.
    pub level: HeadingLevel,
    /// Anchor unique within the containing document.
    pub anchor: String,
    /// Inline heading content.
    pub inlines: Vec<RenderInline>,
}

impl HeadingBlock {
    /// Extracts heading text using an explicit break/raw policy.
    #[must_use]
    pub fn plain_text(&self, options: PlainTextOptions) -> String {
        let mut output = String::new();
        append_inlines(&self.inlines, &mut output, options);
        output
    }
}

/// Blocks nested inside a quotation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BlockQuoteBlock {
    /// Quoted blocks in source order.
    pub blocks: Vec<RenderBlock>,
}

/// List marker semantics without retaining raw Markdown marker spelling.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ListKind {
    /// Unordered list.
    Bullet,
    /// Ordered list with a CommonMark start number.
    Ordered {
        /// First item number. CommonMark permits zero and at most nine digits.
        start: u64,
    },
}

/// Optional task-list state on one list item.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TaskState {
    /// Unchecked task.
    Unchecked,
    /// Checked task.
    Checked,
}

/// A semantic list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ListBlock {
    /// Bullet or ordered-list behavior.
    pub kind: ListKind,
    /// Whether paragraphs are rendered tightly.
    pub tight: bool,
    /// Items in source order.
    pub items: Vec<ListItem>,
}

/// A list item with optional task state and nested blocks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ListItem {
    /// Identity unique within the containing render document.
    pub id: RenderNodeId,
    /// Optional task-list state.
    pub task: Option<TaskState>,
    /// Item blocks in source order.
    pub blocks: Vec<RenderBlock>,
}

/// Classification for inert raw block content.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RawBlockKind {
    /// Raw HTML retained as source.
    Html,
    /// Front matter retained as metadata-like source.
    FrontMatter,
    /// Syntax belonging to an unsupported extension.
    UnsupportedExtension,
    /// Mermaid diagram source retained inertly.
    Mermaid,
    /// PlantUML diagram source retained inertly, including the `puml` alias.
    PlantUml,
    /// Parser fallback that could not be represented structurally.
    ParseFallback,
}

/// Renderer hint for displaying inert raw source.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RawDisplayHint {
    /// Hide metadata-like source from normal output.
    HiddenMetadata,
    /// Display escaped source text.
    EscapedSource,
    /// Display source as read-only content.
    ReadOnlySource,
}

/// Inert, fully owned raw block content.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RawBlock {
    /// Why the raw block is present.
    pub kind: RawBlockKind,
    /// Exact source, never executed by the model.
    pub source: String,
    /// Suggested display treatment.
    pub display_hint: RawDisplayHint,
}

fn append_inlines(inlines: &[RenderInline], output: &mut String, options: PlainTextOptions) {
    for inline in inlines {
        inline.append_plain_text(output, options);
    }
}

fn append_blocks(blocks: &[RenderBlock], output: &mut String, options: PlainTextOptions) {
    for (index, block) in blocks.iter().enumerate() {
        if index != 0 {
            output.push('\n');
        }
        block.append_plain_text(output, options);
    }
}

fn append_table(table: &TableBlock, output: &mut String, options: PlainTextOptions) {
    append_table_row(&table.header.cells, output, options);
    for row in &table.body {
        output.push('\n');
        append_table_row(&row.cells, output, options);
    }
}

fn append_table_row(
    cells: &[crate::table::TableCell],
    output: &mut String,
    options: PlainTextOptions,
) {
    for (index, cell) in cells.iter().enumerate() {
        if index != 0 {
            output.push('\t');
        }
        append_inlines(&cell.inlines, output, options);
    }
}
