//! Renderer-neutral semantic theme system for Umark.
//!
//! This crate defines the single source of truth for Umark colors and
//! typography. It has **no dependencies** beyond the standard library and no
//! GPUI, AppKit, Comrak, Ropey, filesystem, or internal-crate coupling.
//! Renderer adapters live at their own boundaries:
//!
//! - Source Editor GPUI adapter: `umark-source-editor/src/theme.rs`
//! - Preview adapter: future `umark-preview`
//! - UI chrome adapter: future `umark-ui`
//! - Quick Look CSS adapter: future `umark-render-html`
//!
//! # Example
//!
//! ```
//! use umark_theme::{builtin_theme, ThemeId};
//!
//! let theme = builtin_theme(&ThemeId::from_static("umark.light"))
//!     .expect("built-in ids always resolve");
//! assert_eq!(theme.name, "Umark Light");
//! theme.validate().expect("built-in themes validate");
//! ```

#![forbid(unsafe_code)]

use std::sync::Arc;

pub mod catppuccin_macchiato;
pub mod chrome;
pub mod color;
pub mod editor;
pub mod error;
pub mod markdown;
pub mod quicklook;
pub mod syntax;
pub mod typography;
pub mod umark_light;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

pub use chrome::ChromeTheme;
pub use color::Color;
pub use editor::EditorTheme;
pub use error::ThemeValidationError;
pub use markdown::MarkdownTheme;
pub use quicklook::QuickLookTheme;
pub use syntax::SyntaxTheme;
pub use typography::{
    ChromeTypography, CodeBlockMetrics, EditorTypography, FontRole, MarkdownTypography,
    TextMetrics, TextWeight, UmarkTypography,
};

/// The unique identifier of a theme.
///
/// Identifiers compare by string value. Built-in identifiers are static
/// strings (`umark.light`, `catppuccin.macchiato`); runtime-loaded themes may
/// use owned strings. Construction never panics.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ThemeId(Arc<str>);

impl ThemeId {
    /// Creates an identifier from a static string.
    #[must_use]
    pub fn from_static(value: &'static str) -> Self {
        Self(Arc::from(value))
    }

    /// Creates an identifier from any owned string value.
    #[must_use]
    pub fn new<S>(value: S) -> Self
    where
        S: Into<Arc<str>>,
    {
        Self(value.into())
    }

    /// Returns the identifier text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&'static str> for ThemeId {
    fn from(value: &'static str) -> Self {
        Self::from_static(value)
    }
}

impl From<String> for ThemeId {
    fn from(value: String) -> Self {
        Self(Arc::from(value))
    }
}

impl std::fmt::Display for ThemeId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Whether a theme targets light or dark system appearance.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ThemeAppearance {
    /// Light appearance.
    Light,
    /// Dark appearance.
    Dark,
}

/// A complete semantic Umark theme.
///
/// A theme bundles chrome, editor, Markdown, syntax, Quick Look tokens, and
/// typography behind one identity. Themes are plain data: they contain no GPUI
/// types, no workspace state, and no system-appearance queries. The
/// `System / Light / Dark` selection belongs to the future Settings/App layer.
#[derive(Clone, Debug, PartialEq)]
pub struct UmarkTheme {
    /// Unique theme identifier.
    pub id: ThemeId,
    /// Human-readable display name.
    pub name: String,
    /// Target appearance.
    pub appearance: ThemeAppearance,
    /// Application chrome tokens.
    pub chrome: ChromeTheme,
    /// Source editor tokens.
    pub editor: EditorTheme,
    /// Markdown content tokens.
    pub markdown: MarkdownTheme,
    /// Source syntax tokens.
    pub syntax: SyntaxTheme,
    /// Quick Look tokens.
    pub quicklook: QuickLookTheme,
    /// Typography for every surface.
    pub typography: UmarkTypography,
}

/// Body-text contrast required by [`UmarkTheme::validate`].
pub const REQUIRED_BODY_CONTRAST_RATIO: f64 = 4.5;

impl UmarkTheme {
    /// Validates the semantic-theme invariants.
    ///
    /// Checks, in order:
    ///
    /// 1. the theme id and display name are non-empty;
    /// 2. essential background/foreground tokens are fully opaque;
    /// 3. all typography metrics are finite, above minimums, and the heading
    ///    scale does not increase from H1 to H6;
    /// 4. the editor tab width is between one and sixteen;
    /// 5. body text meets a WCAG contrast ratio of at least
    ///    [`REQUIRED_BODY_CONTRAST_RATIO`] against its background for both
    ///    light and dark appearances.
    ///
    /// Registry-level uniqueness of built-in ids is enforced by the registry
    /// tests, not by this per-theme check.
    ///
    /// # Errors
    ///
    /// Returns the first violated invariant as a [`ThemeValidationError`].
    pub fn validate(&self) -> Result<(), ThemeValidationError> {
        if self.id.as_str().is_empty() {
            return Err(ThemeValidationError::EmptyThemeId);
        }
        if self.name.is_empty() {
            return Err(ThemeValidationError::EmptyThemeName);
        }

        for (token, color) in [
            ("chrome.window_background", self.chrome.window_background),
            ("chrome.content_background", self.chrome.content_background),
            ("editor.background", self.editor.background),
            ("editor.foreground", self.editor.foreground),
            ("markdown.body_text", self.markdown.body_text),
        ] {
            if !color.is_opaque() {
                return Err(ThemeValidationError::OpaqueColorRequired { token });
            }
        }

        self.typography.validate()?;

        let body_checks = [
            (
                "markdown.body_text",
                self.markdown.body_text,
                "editor.background",
                self.editor.background,
            ),
            (
                "editor.foreground",
                self.editor.foreground,
                "editor.background",
                self.editor.background,
            ),
            (
                "chrome.text_primary",
                self.chrome.text_primary,
                "chrome.content_background",
                self.chrome.content_background,
            ),
        ];
        for (foreground_token, foreground, background_token, background) in body_checks {
            let ratio = foreground.contrast_ratio(background);
            if ratio < REQUIRED_BODY_CONTRAST_RATIO {
                return Err(ThemeValidationError::InsufficientBodyContrast {
                    foreground_token,
                    background_token,
                    ratio,
                    required: REQUIRED_BODY_CONTRAST_RATIO,
                });
            }
        }

        Ok(())
    }
}

/// Constructs the built-in Umark Light theme.
#[must_use]
pub fn umark_light() -> UmarkTheme {
    umark_light::theme()
}

/// Constructs the built-in Catppuccin Macchiato theme.
#[must_use]
pub fn catppuccin_macchiato() -> UmarkTheme {
    catppuccin_macchiato::theme()
}

/// Returns the built-in theme with the given id, if one exists.
///
/// Built-in themes never depend on runtime file loading; each call constructs
/// a fresh owned value instead of returning a mutable global reference.
#[must_use]
pub fn builtin_theme(id: &ThemeId) -> Option<UmarkTheme> {
    if id.as_str() == umark_light::THEME_ID {
        Some(umark_light())
    } else if id.as_str() == catppuccin_macchiato::THEME_ID {
        Some(catppuccin_macchiato())
    } else {
        None
    }
}

/// Iterates over every built-in theme in stable declaration order.
pub fn builtin_themes() -> impl Iterator<Item = UmarkTheme> {
    [umark_light(), catppuccin_macchiato()].into_iter()
}
