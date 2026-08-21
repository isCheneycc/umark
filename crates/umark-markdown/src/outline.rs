//! Heading outline derived from the already parsed heading stream.

use umark_document::SourceSpan;
use umark_render_model::{HeadingLevel, RenderNodeId};

/// Hierarchical document outline.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Outline {
    /// Root outline items in source order.
    pub items: Vec<OutlineItem>,
}

/// One heading and headings nested beneath it by level.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutlineItem {
    /// Heading node shared with the render model and source maps.
    pub heading_id: RenderNodeId,
    /// H1 through H6 level.
    pub level: HeadingLevel,
    /// Semantic plain-text heading title.
    pub title: String,
    /// Unique document-local renderer anchor.
    pub anchor: String,
    /// Complete heading source extent.
    pub span: SourceSpan,
    /// Subsequent headings nested under this heading.
    pub children: Vec<OutlineItem>,
}

/// Flat heading data produced during the single parser traversal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct OutlineHeadingSeed {
    pub(crate) heading_id: RenderNodeId,
    pub(crate) level: HeadingLevel,
    pub(crate) title: String,
    pub(crate) anchor: String,
    pub(crate) span: SourceSpan,
}

impl Outline {
    /// Builds hierarchy from a source-ordered heading stream without reparsing.
    pub(crate) fn from_headings(headings: Vec<OutlineHeadingSeed>) -> Self {
        let mut items = Vec::new();
        for heading in headings {
            insert_heading(&mut items, heading.into());
        }
        Self { items }
    }
}

impl From<OutlineHeadingSeed> for OutlineItem {
    fn from(seed: OutlineHeadingSeed) -> Self {
        Self {
            heading_id: seed.heading_id,
            level: seed.level,
            title: seed.title,
            anchor: seed.anchor,
            span: seed.span,
            children: Vec::new(),
        }
    }
}

fn insert_heading(items: &mut Vec<OutlineItem>, item: OutlineItem) {
    if let Some(previous) = items.last_mut()
        && previous.level.number() < item.level.number()
    {
        insert_heading(&mut previous.children, item);
    } else {
        items.push(item);
    }
}

#[cfg(test)]
mod tests {
    use umark_document::{SourceSpan, Utf8Offset};
    use umark_render_model::{HeadingLevel, RenderNodeId};

    use super::{Outline, OutlineHeadingSeed};

    fn node_id(value: u64) -> RenderNodeId {
        match RenderNodeId::try_new(value) {
            Ok(id) => id,
            Err(error) => panic!("test node ID must be valid: {error}"),
        }
    }

    fn heading(value: u64, level: HeadingLevel, title: &str) -> OutlineHeadingSeed {
        OutlineHeadingSeed {
            heading_id: node_id(value),
            level,
            title: title.to_owned(),
            anchor: format!("heading-{value}"),
            span: SourceSpan::empty_at(Utf8Offset::new(value as usize)),
        }
    }

    #[test]
    fn heading_level_skips_create_nesting_without_synthetic_items() {
        let outline = Outline::from_headings(vec![
            heading(1, HeadingLevel::H1, "根"),
            heading(2, HeadingLevel::H3, "😀"),
            heading(3, HeadingLevel::H2, "同级"),
            heading(4, HeadingLevel::H4, "深层"),
            heading(5, HeadingLevel::H1, "第二根"),
        ]);

        assert_eq!(outline.items.len(), 2);
        assert_eq!(outline.items[0].children.len(), 2);
        assert_eq!(outline.items[0].children[0].title, "😀");
        assert_eq!(outline.items[0].children[1].children[0].title, "深层");
    }
}
