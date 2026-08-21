//! Chrome theme tokens for window, sidebar, title bar, and common controls.

use crate::color::Color;

/// Application-chrome color tokens shared by every Umark surface.
///
/// Chrome tokens describe the non-editor shell: window and title bar
/// backgrounds, sidebar, borders, text hierarchy, accent and interaction
/// states, and status colors. All fields are renderer-neutral
/// [`Color`] values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChromeTheme {
    /// Window background behind every chrome region.
    pub window_background: Color,
    /// Title bar background.
    pub titlebar_background: Color,
    /// Sidebar background.
    pub sidebar_background: Color,
    /// Main content region background.
    pub content_background: Color,
    /// Card and popover surface above the content background.
    pub surface: Color,
    /// Elevated surface such as floating panels and menus.
    pub surface_elevated: Color,
    /// Primary border color.
    pub border: Color,
    /// Subtle border for inset separators.
    pub border_subtle: Color,
    /// Primary text color.
    pub text_primary: Color,
    /// Secondary text color.
    pub text_secondary: Color,
    /// Muted text for auxiliary metadata.
    pub text_muted: Color,
    /// Disabled control text.
    pub text_disabled: Color,
    /// Accent color for primary actions and focus rings.
    pub accent: Color,
    /// Accent color while a control is hovered.
    pub accent_hover: Color,
    /// Accent color while a control is pressed.
    pub accent_pressed: Color,
    /// Chrome-level selection highlight.
    pub selection: Color,
    /// Row and item hover highlight.
    pub hover: Color,
    /// Destructive action color.
    pub destructive: Color,
    /// Warning status color.
    pub warning: Color,
    /// Success status color.
    pub success: Color,
    /// Shadow color; usually black with low alpha.
    pub shadow: Color,
}

impl ChromeTheme {
    /// Returns the token names required by the semantic theme contract.
    ///
    /// Exposed for documentation and adapter test tooling; the struct fields
    /// remain the source of truth.
    pub const TOKEN_NAMES: [&'static str; 21] = [
        "window_background",
        "titlebar_background",
        "sidebar_background",
        "content_background",
        "surface",
        "surface_elevated",
        "border",
        "border_subtle",
        "text_primary",
        "text_secondary",
        "text_muted",
        "text_disabled",
        "accent",
        "accent_hover",
        "accent_pressed",
        "selection",
        "hover",
        "destructive",
        "warning",
        "success",
        "shadow",
    ];
}
