//! Validation failures reported by [`UmarkTheme::validate`](crate::UmarkTheme::validate).

use std::fmt;

/// A failed semantic-theme invariant.
#[derive(Clone, Debug, PartialEq)]
pub enum ThemeValidationError {
    /// The theme identifier is empty.
    EmptyThemeId,
    /// The theme display name is empty.
    EmptyThemeName,
    /// A token that must be fully opaque carries transparency.
    OpaqueColorRequired {
        /// The token path, for example `editor.background`.
        token: &'static str,
    },
    /// A typography metric is not finite.
    NonFiniteMetric {
        /// The metric path, for example `markdown.heading_1.size_points`.
        metric: &'static str,
    },
    /// A typography metric is below its documented minimum.
    MetricBelowMinimum {
        /// The metric path.
        metric: &'static str,
        /// The observed value.
        value: f32,
        /// The inclusive minimum.
        minimum: f32,
    },
    /// A spacing or indent metric is negative.
    NegativeMetric {
        /// The metric path.
        metric: &'static str,
        /// The observed value.
        value: f32,
    },
    /// A heading font size is larger than the heading above it.
    HeadingScaleNotMonotonic {
        /// The larger, higher-priority heading level.
        larger_level: u8,
        /// The smaller, lower-priority heading level.
        smaller_level: u8,
        /// The larger heading's font size.
        larger_size: f32,
        /// The smaller heading's font size.
        smaller_size: f32,
    },
    /// The editor tab width is zero or above the supported maximum.
    InvalidTabWidth {
        /// The observed tab width.
        tab_width: u8,
    },
    /// Body text contrast against its editor background is insufficient.
    InsufficientBodyContrast {
        /// The foreground token path.
        foreground_token: &'static str,
        /// The background token path.
        background_token: &'static str,
        /// The observed contrast ratio.
        ratio: f64,
        /// The required minimum ratio.
        required: f64,
    },
}

impl fmt::Display for ThemeValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyThemeId => formatter.write_str("theme id must not be empty"),
            Self::EmptyThemeName => formatter.write_str("theme name must not be empty"),
            Self::OpaqueColorRequired { token } => {
                write!(formatter, "theme token {token} must be fully opaque")
            }
            Self::NonFiniteMetric { metric } => {
                write!(formatter, "typography metric {metric} must be finite")
            }
            Self::MetricBelowMinimum {
                metric,
                value,
                minimum,
            } => write!(
                formatter,
                "typography metric {metric} is {value}, below the minimum {minimum}"
            ),
            Self::NegativeMetric { metric, value } => {
                write!(formatter, "typography metric {metric} is negative: {value}")
            }
            Self::HeadingScaleNotMonotonic {
                larger_level,
                smaller_level,
                larger_size,
                smaller_size,
            } => write!(
                formatter,
                "heading_{larger_level} size {larger_size} must not be smaller than heading_{smaller_level} size {smaller_size}"
            ),
            Self::InvalidTabWidth { tab_width } => write!(
                formatter,
                "editor tab width {tab_width} must be between 1 and 16"
            ),
            Self::InsufficientBodyContrast {
                foreground_token,
                background_token,
                ratio,
                required,
            } => write!(
                formatter,
                "body contrast {foreground_token} on {background_token} is {ratio:.2}, below {required:.2}"
            ),
        }
    }
}

impl std::error::Error for ThemeValidationError {}
