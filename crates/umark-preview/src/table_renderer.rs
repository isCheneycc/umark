//! Bounded table presentation and native GPUI rendering.

use std::collections::HashMap;

use gpui::{
    AnyElement, IntoElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    div, prelude::*, px,
};
use umark_render_model::{RenderNodeId, TableAlignment, TableBlock, TableRow};
use umark_theme::UmarkTheme;

use crate::block_renderer::{bounded_inline_text, table_exceeds_budget};
use crate::image_renderer::PreviewImageLoadState;
use crate::inline_renderer::{PreviewInline, color_to_hsla, present_inlines, render_inlines};
use crate::preview::NativePreview;

/// Body-row threshold above which a bounded table preview is used.
pub const LARGE_TABLE_ROWS: usize = 20_000;
const TABLE_EXCERPT_ROWS: usize = 100;
const TABLE_EXCERPT_COLUMNS: usize = 32;
const TABLE_CELL_EXCERPT_BYTES: usize = 1_024;

#[derive(Clone, Copy)]
struct RenderRowStyle {
    header: bool,
    alternate: bool,
    bounded: bool,
}

/// Whether all table rows or a bounded prefix are presented.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PreviewTableDisplay {
    /// All rows are presented.
    Full,
    /// Header plus a bounded body prefix are presented.
    BoundedExcerpt,
}

/// Renderer-owned table cell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewTableCell {
    /// Snapshot-local identity.
    pub node_id: RenderNodeId,
    /// Semantic inline content.
    pub inlines: Vec<PreviewInline>,
}

/// Renderer-owned table row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewTableRow {
    /// Snapshot-local identity.
    pub node_id: RenderNodeId,
    /// Rectangular cells.
    pub cells: Vec<PreviewTableCell>,
}

/// Bounded table presentation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewTable {
    /// Snapshot-local block identity.
    pub node_id: RenderNodeId,
    /// Column alignments.
    pub alignments: Vec<TableAlignment>,
    /// Header row.
    pub header: PreviewTableRow,
    /// Full or bounded body rows.
    pub body: Vec<PreviewTableRow>,
    /// Original body row count.
    pub original_body_rows: usize,
    /// Degradation mode.
    pub display: PreviewTableDisplay,
}

impl PreviewTable {
    /// Builds a table presentation without cloning rows beyond the safety window.
    #[must_use]
    pub fn from_model(node_id: RenderNodeId, table: &TableBlock) -> Self {
        let large = table.body.len() > LARGE_TABLE_ROWS || table_exceeds_budget(table);
        let row_limit = if large {
            TABLE_EXCERPT_ROWS
        } else {
            table.body.len()
        };
        Self {
            node_id,
            alignments: if large {
                table
                    .alignments
                    .iter()
                    .take(TABLE_EXCERPT_COLUMNS)
                    .copied()
                    .collect()
            } else {
                table.alignments.clone()
            },
            header: if large {
                present_row_bounded(&table.header)
            } else {
                present_row(&table.header)
            },
            body: table
                .body
                .iter()
                .take(row_limit)
                .map(|row| {
                    if large {
                        present_row_bounded(row)
                    } else {
                        present_row(row)
                    }
                })
                .collect(),
            original_body_rows: table.body.len(),
            display: if large {
                PreviewTableDisplay::BoundedExcerpt
            } else {
                PreviewTableDisplay::Full
            },
        }
    }
}

fn present_row_bounded(row: &TableRow) -> PreviewTableRow {
    PreviewTableRow {
        node_id: row.id,
        cells: row
            .cells
            .iter()
            .take(TABLE_EXCERPT_COLUMNS)
            .map(|cell| PreviewTableCell {
                node_id: cell.id,
                inlines: vec![PreviewInline {
                    id: cell.id,
                    kind: crate::inline_renderer::PreviewInlineKind::Text(bounded_inline_text(
                        &cell.inlines,
                        TABLE_CELL_EXCERPT_BYTES,
                    )),
                }],
            })
            .collect(),
    }
}

fn present_row(row: &TableRow) -> PreviewTableRow {
    PreviewTableRow {
        node_id: row.id,
        cells: row
            .cells
            .iter()
            .map(|cell| PreviewTableCell {
                node_id: cell.id,
                inlines: present_inlines(&cell.inlines),
            })
            .collect(),
    }
}

pub(crate) fn render_table(
    node_id: RenderNodeId,
    table: &TableBlock,
    theme: &UmarkTheme,
    image_states: &HashMap<RenderNodeId, PreviewImageLoadState>,
    cx: &gpui::Context<NativePreview>,
) -> AnyElement {
    let bounded = table.body.len() > LARGE_TABLE_ROWS || table_exceeds_budget(table);
    let rows = if bounded {
        table.body.iter().take(TABLE_EXCERPT_ROWS)
    } else {
        table.body.iter().take(table.body.len())
    };

    let mut content = div()
        .id(("preview-table", node_id.get()))
        .role(gpui::accesskit::Role::Table)
        .aria_label("Markdown table")
        .min_w_full()
        .border_1()
        .border_color(color_to_hsla(theme.markdown.table_border))
        .text_color(color_to_hsla(theme.markdown.table_text))
        .child(render_row(
            &table.header,
            &table.alignments,
            RenderRowStyle {
                header: true,
                alternate: false,
                bounded,
            },
            theme,
            image_states,
            cx,
        ));
    for (index, row) in rows.enumerate() {
        content = content.child(render_row(
            row,
            &table.alignments,
            RenderRowStyle {
                header: false,
                alternate: index % 2 == 1,
                bounded,
            },
            theme,
            image_states,
            cx,
        ));
    }
    if bounded {
        content = content.child(
            div()
                .p(px(10.0))
                .text_size(px(11.0))
                .text_color(color_to_hsla(theme.chrome.text_muted))
                .child("Large table — view in Source"),
        );
    }
    div()
        .id(("preview-table-scroll", node_id.get()))
        .w_full()
        .overflow_x_scroll()
        .child(content)
        .into_any_element()
}

fn render_row(
    row: &TableRow,
    alignments: &[TableAlignment],
    row_style: RenderRowStyle,
    theme: &UmarkTheme,
    image_states: &HashMap<RenderNodeId, PreviewImageLoadState>,
    cx: &gpui::Context<NativePreview>,
) -> AnyElement {
    let mut element = div()
        .id(("preview-table-row", row.id.get()))
        .role(gpui::accesskit::Role::Row)
        .flex()
        .min_w_full()
        .when(row_style.header, |style| {
            style.bg(color_to_hsla(theme.markdown.table_header_background))
        })
        .when(row_style.alternate, |style| {
            style.bg(color_to_hsla(theme.markdown.table_alternate_background))
        });
    for (index, cell) in row
        .cells
        .iter()
        .take(if row_style.bounded {
            TABLE_EXCERPT_COLUMNS
        } else {
            row.cells.len()
        })
        .enumerate()
    {
        let alignment = alignments
            .get(index)
            .copied()
            .unwrap_or(TableAlignment::None);
        element = element.child(
            div()
                .id(("preview-table-cell", cell.id.get()))
                .role(if row_style.header {
                    gpui::accesskit::Role::ColumnHeader
                } else {
                    gpui::accesskit::Role::Cell
                })
                .aria_column_index(index.saturating_add(1))
                .min_w(px(140.0))
                .flex_1()
                .p(px(theme.typography.markdown.table_cell_padding))
                .border_r_1()
                .border_b_1()
                .border_color(color_to_hsla(theme.markdown.table_border))
                .when(matches!(alignment, TableAlignment::Center), |style| {
                    style.text_center()
                })
                .when(matches!(alignment, TableAlignment::Right), |style| {
                    style.text_right()
                })
                .child(if row_style.bounded {
                    div()
                        .child(bounded_inline_text(&cell.inlines, TABLE_CELL_EXCERPT_BYTES))
                        .into_any_element()
                } else {
                    render_inlines(&cell.inlines, theme, image_states, cx)
                }),
        );
    }
    element.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inline_renderer::PreviewInlineKind;
    use umark_render_model::{RenderInline, RenderInlineKind, TableCell};

    fn id(value: u64) -> RenderNodeId {
        match RenderNodeId::try_new(value) {
            Ok(node_id) => node_id,
            Err(error) => panic!("valid test node ID: {error}"),
        }
    }

    fn row(value: u64, text: &str) -> TableRow {
        TableRow {
            id: id(value),
            cells: vec![TableCell {
                id: id(value + 1),
                inlines: vec![RenderInline {
                    id: id(value + 2),
                    kind: RenderInlineKind::Text(text.to_owned()),
                }],
            }],
        }
    }

    #[test]
    fn ordinary_table_preserves_alignment_empty_cells_and_unicode() {
        let table = TableBlock {
            alignments: vec![TableAlignment::Right],
            header: row(2, ""),
            body: vec![row(5, "中文 😀")],
        };
        let preview = PreviewTable::from_model(id(1), &table);
        assert_eq!(preview.display, PreviewTableDisplay::Full);
        assert_eq!(preview.alignments, vec![TableAlignment::Right]);
        assert_eq!(preview.body.len(), 1);
    }

    #[test]
    fn giant_table_keeps_header_and_bounded_rows() {
        let body = (0..=LARGE_TABLE_ROWS)
            .map(|index| row(index as u64 * 3 + 5, "cell"))
            .collect();
        let table = TableBlock {
            alignments: vec![TableAlignment::None],
            header: row(2, "head"),
            body,
        };
        let preview = PreviewTable::from_model(id(1), &table);
        assert_eq!(preview.display, PreviewTableDisplay::BoundedExcerpt);
        assert_eq!(preview.body.len(), TABLE_EXCERPT_ROWS);
        assert_eq!(preview.original_body_rows, LARGE_TABLE_ROWS + 1);
    }

    #[test]
    fn giant_cell_and_extreme_column_count_are_bounded() {
        let giant_cell = TableBlock {
            alignments: vec![TableAlignment::Left],
            header: row(
                2,
                &"界".repeat(crate::block_renderer::LARGE_PARAGRAPH_BYTES),
            ),
            body: Vec::new(),
        };
        let preview = PreviewTable::from_model(id(1), &giant_cell);
        assert_eq!(preview.display, PreviewTableDisplay::BoundedExcerpt);
        let PreviewInlineKind::Text(excerpt) = &preview.header.cells[0].inlines[0].kind else {
            panic!("bounded cell must be plain inert text");
        };
        assert!(excerpt.len() <= TABLE_CELL_EXCERPT_BYTES);

        let cells = (0..=crate::block_renderer::LARGE_BLOCK_NODES)
            .map(|index| TableCell {
                id: id(index as u64 + 10),
                inlines: Vec::new(),
            })
            .collect();
        let wide = TableBlock {
            alignments: vec![TableAlignment::None; crate::block_renderer::LARGE_BLOCK_NODES + 1],
            header: TableRow { id: id(2), cells },
            body: Vec::new(),
        };
        let preview = PreviewTable::from_model(id(1), &wide);
        assert_eq!(preview.display, PreviewTableDisplay::BoundedExcerpt);
        assert_eq!(preview.alignments.len(), TABLE_EXCERPT_COLUMNS);
        assert_eq!(preview.header.cells.len(), TABLE_EXCERPT_COLUMNS);
    }
}
