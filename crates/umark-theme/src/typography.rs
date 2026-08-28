//! Renderer-neutral typography shared by every Umark surface.
//!
//! Typography values describe *roles* (system UI, system monospace, named
//! family) rather than concrete fonts; each renderer resolves roles with its
//! own font system.

use crate::error::ThemeValidationError;

/// Inclusive minimum font size in points accepted by validation.
pub const MINIMUM_FONT_SIZE_POINTS: f32 = 4.0;

/// Inclusive maximum editor tab width accepted by validation.
pub const MAXIMUM_TAB_WIDTH: u8 = 16;

/// The font family role a renderer resolves at its own boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontRole {
    /// The platform system UI font.
    SystemUi,
    /// The platform default monospace font.
    SystemMonospace,
    /// A specific font family by name.
    Named(String),
}

/// A small, closed set of text weights.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TextWeight {
    /// Regular weight.
    Regular,
    /// Medium weight.
    Medium,
    /// Semibold weight.
    Semibold,
    /// Bold weight.
    Bold,
}

impl TextWeight {
    /// Returns the numeric weight used by CSS-style font systems.
    #[must_use]
    pub const fn value(self) -> u16 {
        match self {
            Self::Regular => 400,
            Self::Medium => 500,
            Self::Semibold => 600,
            Self::Bold => 700,
        }
    }
}

/// Font size, line height, weight, and family role for one text style.
#[derive(Clone, Debug, PartialEq)]
pub struct TextMetrics {
    /// The family role to resolve.
    pub font: FontRole,
    /// Font size in points.
    pub size_points: f32,
    /// Line height in points; must not be smaller than the font size.
    pub line_height: f32,
    /// Text weight.
    pub weight: TextWeight,
}

impl TextMetrics {
    /// Creates metrics for the system UI font.
    #[must_use]
    pub const fn system_ui(size_points: f32, line_height: f32, weight: TextWeight) -> Self {
        Self {
            font: FontRole::SystemUi,
            size_points,
            line_height,
            weight,
        }
    }

    /// Creates metrics for the system monospace font.
    #[must_use]
    pub const fn system_monospace(size_points: f32, line_height: f32, weight: TextWeight) -> Self {
        Self {
            font: FontRole::SystemMonospace,
            size_points,
            line_height,
            weight,
        }
    }

    /// Validates finiteness and minimum-size invariants.
    ///
    /// `size_metric` and `line_height_metric` are the full diagnostic paths
    /// used in validation errors.
    ///
    /// # Errors
    ///
    /// Returns a [`ThemeValidationError`] describing the first violated
    /// invariant.
    pub fn validate(
        &self,
        size_metric: &'static str,
        line_height_metric: &'static str,
    ) -> Result<(), ThemeValidationError> {
        if !self.size_points.is_finite() {
            return Err(ThemeValidationError::NonFiniteMetric {
                metric: size_metric,
            });
        }
        if !self.line_height.is_finite() {
            return Err(ThemeValidationError::NonFiniteMetric {
                metric: line_height_metric,
            });
        }
        if self.size_points < MINIMUM_FONT_SIZE_POINTS {
            return Err(ThemeValidationError::MetricBelowMinimum {
                metric: size_metric,
                value: self.size_points,
                minimum: MINIMUM_FONT_SIZE_POINTS,
            });
        }
        if self.line_height < self.size_points {
            return Err(ThemeValidationError::MetricBelowMinimum {
                metric: line_height_metric,
                value: self.line_height,
                minimum: self.size_points,
            });
        }
        Ok(())
    }
}

/// Validates one [`TextMetrics`] group member with spelled-out metric paths.
macro_rules! validate_metrics {
    ($metrics:expr, $prefix:literal) => {
        $metrics.validate(
            concat!($prefix, ".size_points"),
            concat!($prefix, ".line_height"),
        )?
    };
}

/// Renderer-neutral fenced-code box geometry in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CodeBlockMetrics {
    /// Horizontal space between the parent content bounds and code chrome.
    pub outer_margin_x: f32,
    /// Horizontal space between code chrome and code text.
    pub padding_x: f32,
    /// Vertical space between header chrome and the first code line.
    pub padding_top: f32,
    /// Vertical space between the last code line and the bottom border.
    pub padding_bottom: f32,
    /// Language badge offset from the code box top.
    pub badge_top: f32,
    /// Language badge offset from the code box right.
    pub badge_right: f32,
    /// Shared code-box corner radius.
    pub corner_radius: f32,
}

impl CodeBlockMetrics {
    /// Validates every fenced-code box dimension.
    ///
    /// # Errors
    ///
    /// Returns the first non-finite or negative semantic metric.
    pub fn validate(&self) -> Result<(), ThemeValidationError> {
        validate_non_negative(
            self.outer_margin_x,
            "markdown.code_block_layout.outer_margin_x",
        )?;
        validate_non_negative(self.padding_x, "markdown.code_block_layout.padding_x")?;
        validate_non_negative(self.padding_top, "markdown.code_block_layout.padding_top")?;
        validate_non_negative(
            self.padding_bottom,
            "markdown.code_block_layout.padding_bottom",
        )?;
        validate_non_negative(self.badge_top, "markdown.code_block_layout.badge_top")?;
        validate_non_negative(self.badge_right, "markdown.code_block_layout.badge_right")?;
        validate_non_negative(
            self.corner_radius,
            "markdown.code_block_layout.corner_radius",
        )?;
        Ok(())
    }
}

/// Typography for rendered Markdown content.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkdownTypography {
    /// Body paragraph text.
    pub paragraph: TextMetrics,
    /// Level-one heading.
    pub heading_1: TextMetrics,
    /// Level-two heading.
    pub heading_2: TextMetrics,
    /// Level-three heading.
    pub heading_3: TextMetrics,
    /// Level-four heading.
    pub heading_4: TextMetrics,
    /// Level-five heading.
    pub heading_5: TextMetrics,
    /// Level-six heading.
    pub heading_6: TextMetrics,
    /// Inline code spans.
    pub inline_code: TextMetrics,
    /// Fenced code blocks.
    pub code_block: TextMetrics,
    /// Fenced-code outer margin, directional padding, badge, and radius.
    pub code_block_layout: CodeBlockMetrics,
    /// Table cell text.
    pub table: TextMetrics,
    /// Block quote text.
    pub quote: TextMetrics,
    /// Vertical space between paragraphs in points.
    pub paragraph_spacing: f32,
    /// Vertical space above headings in points.
    pub heading_spacing_before: f32,
    /// Vertical space below headings in points.
    pub heading_spacing_after: f32,
    /// List indentation step in points.
    pub list_indent: f32,
    /// Block quote indentation in points.
    pub quote_indent: f32,
    /// Code block inner padding in points.
    pub code_padding: f32,
    /// Table cell padding in points.
    pub table_cell_padding: f32,
}

impl MarkdownTypography {
    /// Validates every metric, spacing, and the heading scale.
    ///
    /// # Errors
    ///
    /// Returns a [`ThemeValidationError`] describing the first violated
    /// invariant.
    pub fn validate(&self) -> Result<(), ThemeValidationError> {
        validate_metrics!(self.paragraph, "markdown.paragraph");
        validate_metrics!(self.heading_1, "markdown.heading_1");
        validate_metrics!(self.heading_2, "markdown.heading_2");
        validate_metrics!(self.heading_3, "markdown.heading_3");
        validate_metrics!(self.heading_4, "markdown.heading_4");
        validate_metrics!(self.heading_5, "markdown.heading_5");
        validate_metrics!(self.heading_6, "markdown.heading_6");
        validate_metrics!(self.inline_code, "markdown.inline_code");
        validate_metrics!(self.code_block, "markdown.code_block");
        self.code_block_layout.validate()?;
        validate_metrics!(self.table, "markdown.table");
        validate_metrics!(self.quote, "markdown.quote");

        let headings = [
            (1u8, self.heading_1.size_points),
            (2, self.heading_2.size_points),
            (3, self.heading_3.size_points),
            (4, self.heading_4.size_points),
            (5, self.heading_5.size_points),
            (6, self.heading_6.size_points),
        ];
        for window in headings.windows(2) {
            let (larger_level, larger_size) = window[0];
            let (smaller_level, smaller_size) = window[1];
            if larger_size < smaller_size {
                return Err(ThemeValidationError::HeadingScaleNotMonotonic {
                    larger_level,
                    smaller_level,
                    larger_size,
                    smaller_size,
                });
            }
        }

        validate_non_negative(self.paragraph_spacing, "markdown.paragraph_spacing")?;
        validate_non_negative(
            self.heading_spacing_before,
            "markdown.heading_spacing_before",
        )?;
        validate_non_negative(self.heading_spacing_after, "markdown.heading_spacing_after")?;
        validate_non_negative(self.list_indent, "markdown.list_indent")?;
        validate_non_negative(self.quote_indent, "markdown.quote_indent")?;
        validate_non_negative(self.code_padding, "markdown.code_padding")?;
        validate_non_negative(self.table_cell_padding, "markdown.table_cell_padding")?;
        Ok(())
    }
}

/// Typography for the source editor.
#[derive(Clone, Debug, PartialEq)]
pub struct EditorTypography {
    /// Editor text.
    pub text: TextMetrics,
    /// Gutter line numbers.
    pub line_number: TextMetrics,
    /// Spaces per tab stop; must be between one and [`MAXIMUM_TAB_WIDTH`].
    pub tab_width: u8,
}

impl EditorTypography {
    /// Validates metrics and the tab width.
    ///
    /// # Errors
    ///
    /// Returns a [`ThemeValidationError`] describing the first violated
    /// invariant.
    pub fn validate(&self) -> Result<(), ThemeValidationError> {
        validate_metrics!(self.text, "editor.text");
        validate_metrics!(self.line_number, "editor.line_number");
        if self.tab_width == 0 || self.tab_width > MAXIMUM_TAB_WIDTH {
            return Err(ThemeValidationError::InvalidTabWidth {
                tab_width: self.tab_width,
            });
        }
        Ok(())
    }
}

/// Typography for application chrome surfaces.
#[derive(Clone, Debug, PartialEq)]
pub struct ChromeTypography {
    /// Window title bar text.
    pub title_bar: TextMetrics,
    /// Sidebar items.
    pub sidebar: TextMetrics,
    /// Status bar text.
    pub status_bar: TextMetrics,
    /// Buttons and other controls.
    pub control: TextMetrics,
    /// Small caption text.
    pub caption: TextMetrics,
}

impl ChromeTypography {
    /// Validates every chrome metric.
    ///
    /// # Errors
    ///
    /// Returns a [`ThemeValidationError`] describing the first violated
    /// invariant.
    pub fn validate(&self) -> Result<(), ThemeValidationError> {
        validate_metrics!(self.title_bar, "chrome.title_bar");
        validate_metrics!(self.sidebar, "chrome.sidebar");
        validate_metrics!(self.status_bar, "chrome.status_bar");
        validate_metrics!(self.control, "chrome.control");
        validate_metrics!(self.caption, "chrome.caption");
        Ok(())
    }
}

/// Complete typography for one theme.
#[derive(Clone, Debug, PartialEq)]
pub struct UmarkTypography {
    /// Chrome typography.
    pub chrome: ChromeTypography,
    /// Source editor typography.
    pub editor: EditorTypography,
    /// Markdown content typography.
    pub markdown: MarkdownTypography,
}

impl UmarkTypography {
    /// Validates all three groups.
    ///
    /// # Errors
    ///
    /// Returns a [`ThemeValidationError`] describing the first violated
    /// invariant.
    pub fn validate(&self) -> Result<(), ThemeValidationError> {
        self.chrome.validate()?;
        self.editor.validate()?;
        self.markdown.validate()?;
        Ok(())
    }
}

fn validate_non_negative(value: f32, metric: &'static str) -> Result<(), ThemeValidationError> {
    if !value.is_finite() {
        return Err(ThemeValidationError::NonFiniteMetric { metric });
    }
    if value < 0.0 {
        return Err(ThemeValidationError::NegativeMetric { metric, value });
    }
    Ok(())
}

/// Returns the shared default typography used by the built-in themes.
///
/// The values target macOS at 1x: a 14 pt monospace editor with 22 pt lines,
/// a 16 pt Markdown body, and a strictly decreasing heading scale.
#[must_use]
pub fn default_typography() -> UmarkTypography {
    UmarkTypography {
        chrome: ChromeTypography {
            title_bar: TextMetrics::system_ui(14.0, 20.0, TextWeight::Semibold),
            sidebar: TextMetrics::system_ui(14.0, 24.0, TextWeight::Regular),
            status_bar: TextMetrics::system_ui(12.0, 18.0, TextWeight::Regular),
            control: TextMetrics::system_ui(14.0, 20.0, TextWeight::Medium),
            caption: TextMetrics::system_ui(12.0, 18.0, TextWeight::Regular),
        },
        editor: EditorTypography {
            text: TextMetrics::system_monospace(14.0, 22.0, TextWeight::Regular),
            line_number: TextMetrics::system_monospace(12.0, 22.0, TextWeight::Regular),
            tab_width: 4,
        },
        markdown: MarkdownTypography {
            paragraph: TextMetrics::system_ui(16.0, 26.0, TextWeight::Regular),
            heading_1: TextMetrics::system_ui(30.0, 38.0, TextWeight::Semibold),
            heading_2: TextMetrics::system_ui(26.0, 34.0, TextWeight::Semibold),
            heading_3: TextMetrics::system_ui(22.0, 30.0, TextWeight::Semibold),
            heading_4: TextMetrics::system_ui(19.0, 28.0, TextWeight::Semibold),
            heading_5: TextMetrics::system_ui(17.0, 26.0, TextWeight::Semibold),
            heading_6: TextMetrics::system_ui(16.0, 24.0, TextWeight::Semibold),
            inline_code: TextMetrics::system_monospace(14.0, 22.0, TextWeight::Regular),
            code_block: TextMetrics::system_monospace(14.0, 22.0, TextWeight::Regular),
            code_block_layout: CodeBlockMetrics {
                outer_margin_x: 20.0,
                padding_x: 16.0,
                padding_top: 14.0,
                padding_bottom: 16.0,
                badge_top: 10.0,
                badge_right: 12.0,
                corner_radius: 7.0,
            },
            table: TextMetrics::system_ui(14.0, 22.0, TextWeight::Regular),
            quote: TextMetrics::system_ui(16.0, 26.0, TextWeight::Regular),
            paragraph_spacing: 12.0,
            heading_spacing_before: 24.0,
            heading_spacing_after: 8.0,
            list_indent: 24.0,
            quote_indent: 16.0,
            code_padding: 12.0,
            table_cell_padding: 6.0,
        },
    }
}
