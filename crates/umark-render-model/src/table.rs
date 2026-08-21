//! Rectangular renderer-neutral table semantics.

use std::error::Error;
use std::fmt;

use crate::document::RenderNodeId;
use crate::inline::RenderInline;

/// Column alignment declared by a GFM table delimiter row.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TableAlignment {
    /// No explicit alignment.
    None,
    /// Left aligned.
    Left,
    /// Center aligned.
    Center,
    /// Right aligned.
    Right,
}

/// A rectangular table with one header and zero or more body rows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TableBlock {
    /// Alignment for each column.
    pub alignments: Vec<TableAlignment>,
    /// Header row.
    pub header: TableRow,
    /// Body rows in source order.
    pub body: Vec<TableRow>,
}

impl TableBlock {
    /// Creates a table only when all rows match the declared column count.
    pub fn try_new(
        alignments: Vec<TableAlignment>,
        header: TableRow,
        body: Vec<TableRow>,
    ) -> Result<Self, TableValidationError> {
        let table = Self {
            alignments,
            header,
            body,
        };
        table.validate()?;
        Ok(table)
    }

    /// Validates that the table is non-empty and rectangular.
    pub fn validate(&self) -> Result<(), TableValidationError> {
        let expected_columns = self.alignments.len();
        if expected_columns == 0 {
            return Err(TableValidationError::Empty);
        }
        if self.header.cells.len() != expected_columns {
            return Err(TableValidationError::WidthMismatch {
                row: self.header.id,
                expected_columns,
                actual_cells: self.header.cells.len(),
            });
        }
        for row in &self.body {
            if row.cells.len() != expected_columns {
                return Err(TableValidationError::WidthMismatch {
                    row: row.id,
                    expected_columns,
                    actual_cells: row.cells.len(),
                });
            }
        }
        Ok(())
    }
}

/// A table row with snapshot-local identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TableRow {
    /// Identity unique within the containing document.
    pub id: RenderNodeId,
    /// Cells in column order.
    pub cells: Vec<TableCell>,
}

/// A table cell containing semantic inline nodes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TableCell {
    /// Identity unique within the containing document.
    pub id: RenderNodeId,
    /// Cell content.
    pub inlines: Vec<RenderInline>,
}

/// Failure returned when a table is empty or non-rectangular.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TableValidationError {
    /// A table declared no columns.
    Empty,
    /// A row's cell count differs from the alignment count.
    WidthMismatch {
        /// Row that failed validation.
        row: RenderNodeId,
        /// Declared number of columns.
        expected_columns: usize,
        /// Actual number of cells.
        actual_cells: usize,
    },
}

impl fmt::Display for TableValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("render table must declare at least one column"),
            Self::WidthMismatch {
                row,
                expected_columns,
                actual_cells,
            } => write!(
                formatter,
                "table row {row} has {actual_cells} cells; expected {expected_columns}"
            ),
        }
    }
}

impl Error for TableValidationError {}
