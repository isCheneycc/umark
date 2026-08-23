//! GPUI adapter for Umark's renderer-neutral shell theme.
//!
//! Product colors and typography originate exclusively in `umark-theme`.
//! This module performs the one-way projection needed by application chrome
//! and by the public `gpui-component` controls used inside that chrome.

use gpui::{App, FontWeight, Hsla, Rgba, SharedString, TextStyle, px};
use gpui_component::{Theme as ComponentTheme, ThemeMode, ThemeTokens};
use umark_theme::{Color, FontRole, TextMetrics, TextWeight, ThemeAppearance, UmarkTheme};

/// Converts one renderer-neutral Umark color into GPUI RGBA.
#[must_use]
pub fn color_to_rgba(color: Color) -> Rgba {
    Rgba {
        r: f32::from(color.red) / 255.0,
        g: f32::from(color.green) / 255.0,
        b: f32::from(color.blue) / 255.0,
        a: f32::from(color.alpha) / 255.0,
    }
}

/// Converts one renderer-neutral Umark color into GPUI HSLA.
#[must_use]
pub fn color_to_hsla(color: Color) -> Hsla {
    Hsla::from(color_to_rgba(color))
}

/// GPUI colors for every semantic shell-chrome token.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellPalette {
    /// Background behind the entire window.
    pub window_background: Hsla,
    /// Native/custom title-bar content background.
    pub titlebar_background: Hsla,
    /// Shared background for file and outline sidebars.
    pub sidebar_background: Hsla,
    /// Central document background.
    pub content_background: Hsla,
    /// Inline control and low-elevation surface.
    pub surface: Hsla,
    /// Popover, overlay, and elevated surface.
    pub surface_elevated: Hsla,
    /// Primary dividing border.
    pub border: Hsla,
    /// Hairline and low-emphasis border.
    pub border_subtle: Hsla,
    /// Primary text.
    pub text_primary: Hsla,
    /// Secondary text.
    pub text_secondary: Hsla,
    /// Muted labels and metadata.
    pub text_muted: Hsla,
    /// Disabled control text.
    pub text_disabled: Hsla,
    /// Primary action and focus accent.
    pub accent: Hsla,
    /// Hovered accent.
    pub accent_hover: Hsla,
    /// Pressed accent.
    pub accent_pressed: Hsla,
    /// Selected chrome item background.
    pub selection: Hsla,
    /// Hovered chrome item background.
    pub hover: Hsla,
    /// Destructive status/action.
    pub destructive: Hsla,
    /// Warning status.
    pub warning: Hsla,
    /// Success status.
    pub success: Hsla,
    /// Shadow color for elevated shell surfaces.
    pub shadow: Hsla,
}

impl ShellPalette {
    /// Projects all shell color tokens from a complete Umark theme.
    #[must_use]
    pub fn from_theme(theme: &UmarkTheme) -> Self {
        let chrome = theme.chrome;
        Self {
            window_background: color_to_hsla(chrome.window_background),
            titlebar_background: color_to_hsla(chrome.titlebar_background),
            sidebar_background: color_to_hsla(chrome.sidebar_background),
            content_background: color_to_hsla(chrome.content_background),
            surface: color_to_hsla(chrome.surface),
            surface_elevated: color_to_hsla(chrome.surface_elevated),
            border: color_to_hsla(chrome.border),
            border_subtle: color_to_hsla(chrome.border_subtle),
            text_primary: color_to_hsla(chrome.text_primary),
            text_secondary: color_to_hsla(chrome.text_secondary),
            text_muted: color_to_hsla(chrome.text_muted),
            text_disabled: color_to_hsla(chrome.text_disabled),
            accent: color_to_hsla(chrome.accent),
            accent_hover: color_to_hsla(chrome.accent_hover),
            accent_pressed: color_to_hsla(chrome.accent_pressed),
            selection: color_to_hsla(chrome.selection),
            hover: color_to_hsla(chrome.hover),
            destructive: color_to_hsla(chrome.destructive),
            warning: color_to_hsla(chrome.warning),
            success: color_to_hsla(chrome.success),
            shadow: color_to_hsla(chrome.shadow),
        }
    }
}

/// GPUI text styles for semantic shell typography roles.
#[derive(Clone, Debug, PartialEq)]
pub struct ShellTypography {
    /// Window-title text.
    pub title_bar: TextStyle,
    /// Sidebar labels and rows.
    pub sidebar: TextStyle,
    /// Status labels.
    pub status_bar: TextStyle,
    /// Buttons, tabs, and settings controls.
    pub control: TextStyle,
    /// Empty-state and auxiliary captions.
    pub caption: TextStyle,
}

impl ShellTypography {
    /// Projects all shell typography roles from a complete Umark theme.
    #[must_use]
    pub fn from_theme(theme: &UmarkTheme) -> Self {
        let palette = ShellPalette::from_theme(theme);
        let typography = &theme.typography.chrome;
        Self {
            title_bar: text_style(&typography.title_bar, palette.text_primary),
            sidebar: text_style(&typography.sidebar, palette.text_primary),
            status_bar: text_style(&typography.status_bar, palette.text_secondary),
            control: text_style(&typography.control, palette.text_primary),
            caption: text_style(&typography.caption, palette.text_muted),
        }
    }
}

/// Mutates a `gpui-component` theme to match the supplied Umark theme.
///
/// This pure projection preserves component behavior settings (scrollbar
/// mode, notification placement, radii, and motion) while replacing all
/// colors and typography that formal shell controls consume. Call
/// [`sync_component_theme`] when applying a theme to the live app so the Base
/// scrollbar and resize-handle layer is synchronized as well.
pub fn project_component_theme(source: &UmarkTheme, target: &mut ComponentTheme) {
    let palette = ShellPalette::from_theme(source);
    let accent_foreground = palette.content_background;
    let status_foreground = palette.content_background;

    target.mode = match source.appearance {
        ThemeAppearance::Light => ThemeMode::Light,
        ThemeAppearance::Dark => ThemeMode::Dark,
    };
    target.font_family = font_family(&source.typography.chrome.control.font);
    target.font_size = px(source.typography.chrome.control.size_points);
    target.mono_font_family = font_family(&source.typography.editor.text.font);
    target.mono_font_size = px(source.typography.editor.text.size_points);
    target.shadow = source.chrome.shadow.alpha > 0;

    {
        let colors = &mut target.colors;
        colors.background = palette.window_background;
        colors.foreground = palette.text_primary;
        colors.border = palette.border;
        colors.accent = palette.selection;
        colors.accent_foreground = palette.text_primary;
        colors.accordion = palette.surface;

        colors.button = palette.surface;
        colors.button_foreground = palette.text_primary;
        colors.button_hover = palette.hover;
        colors.button_active = palette.selection;
        colors.button_primary = palette.accent;
        colors.button_primary_foreground = accent_foreground;
        colors.button_primary_hover = palette.accent_hover;
        colors.button_primary_active = palette.accent_pressed;
        colors.button_secondary = palette.surface;
        colors.button_secondary_foreground = palette.text_primary;
        colors.button_secondary_hover = palette.hover;
        colors.button_secondary_active = palette.selection;
        colors.button_danger = palette.destructive;
        colors.button_danger_foreground = status_foreground;
        colors.button_danger_hover = palette.destructive;
        colors.button_danger_active = palette.destructive;
        colors.button_info = palette.accent;
        colors.button_info_foreground = accent_foreground;
        colors.button_info_hover = palette.accent_hover;
        colors.button_info_active = palette.accent_pressed;
        colors.button_success = palette.success;
        colors.button_success_foreground = status_foreground;
        colors.button_success_hover = palette.success;
        colors.button_success_active = palette.success;
        colors.button_warning = palette.warning;
        colors.button_warning_foreground = status_foreground;
        colors.button_warning_hover = palette.warning;
        colors.button_warning_active = palette.warning;

        colors.group_box = palette.surface;
        colors.group_box_foreground = palette.text_primary;
        colors.caret = palette.accent;
        colors.danger = palette.destructive;
        colors.danger_foreground = status_foreground;
        colors.danger_hover = palette.destructive;
        colors.danger_active = palette.destructive;
        colors.description_list_label = palette.sidebar_background;
        colors.description_list_label_foreground = palette.text_secondary;
        colors.drag_border = palette.accent;
        colors.drop_target = palette.selection;
        colors.info = palette.accent;
        colors.info_foreground = accent_foreground;
        colors.info_hover = palette.accent_hover;
        colors.info_active = palette.accent_pressed;

        colors.input = palette.content_background;
        colors.link = palette.accent;
        colors.link_hover = palette.accent_hover;
        colors.link_active = palette.accent_pressed;
        colors.list = palette.content_background;
        colors.list_active = palette.selection;
        colors.list_active_border = palette.accent;
        colors.list_even = palette.surface;
        colors.list_head = palette.sidebar_background;
        colors.list_hover = palette.hover;
        colors.muted = palette.surface;
        colors.muted_foreground = palette.text_muted;
        colors.popover = palette.surface_elevated;
        colors.popover_foreground = palette.text_primary;

        colors.primary = palette.accent;
        colors.primary_foreground = accent_foreground;
        colors.primary_hover = palette.accent_hover;
        colors.primary_active = palette.accent_pressed;
        colors.progress_bar = palette.accent;
        colors.ring = palette.accent;
        colors.scrollbar = palette.window_background;
        colors.scrollbar_thumb = palette.border;
        colors.scrollbar_thumb_hover = palette.text_disabled;
        colors.secondary = palette.surface;
        colors.secondary_foreground = palette.text_primary;
        colors.secondary_hover = palette.hover;
        colors.secondary_active = palette.selection;
        colors.selection = palette.selection;

        colors.sidebar = palette.sidebar_background;
        colors.sidebar_foreground = palette.text_primary;
        colors.sidebar_border = palette.border_subtle;
        colors.sidebar_accent = palette.selection;
        colors.sidebar_accent_foreground = palette.text_primary;
        colors.sidebar_primary = palette.accent;
        colors.sidebar_primary_foreground = accent_foreground;
        colors.skeleton = palette.border_subtle;
        colors.slider_bar = palette.border_subtle;
        colors.slider_thumb = palette.accent;
        colors.switch = palette.border;
        colors.switch_thumb = palette.content_background;

        colors.tab = palette.titlebar_background;
        colors.tab_foreground = palette.text_secondary;
        colors.tab_active = palette.content_background;
        colors.tab_active_foreground = palette.text_primary;
        colors.tab_bar = palette.titlebar_background;
        colors.tab_bar_segmented = palette.surface;
        colors.table = palette.content_background;
        colors.table_active = palette.selection;
        colors.table_active_border = palette.accent;
        colors.table_even = palette.surface;
        colors.table_head = palette.sidebar_background;
        colors.table_head_foreground = palette.text_secondary;
        colors.table_foot = palette.sidebar_background;
        colors.table_foot_foreground = palette.text_secondary;
        colors.table_hover = palette.hover;
        colors.table_row_border = palette.border_subtle;

        colors.title_bar = palette.titlebar_background;
        colors.title_bar_border = palette.border_subtle;
        colors.status_bar = palette.sidebar_background;
        colors.status_bar_border = palette.border_subtle;
        colors.tiles = palette.surface;
        colors.warning = palette.warning;
        colors.warning_foreground = status_foreground;
        colors.warning_hover = palette.warning;
        colors.warning_active = palette.warning;
        colors.success = palette.success;
        colors.success_foreground = status_foreground;
        colors.success_hover = palette.success;
        colors.success_active = palette.success;
        colors.overlay = palette.shadow;
        colors.window_border = palette.border;

        // These legacy base colors remain available to any component that
        // reaches for them. Keeping the projection restrained prevents the
        // dark shell from turning into a multi-accent terminal palette.
        colors.red = palette.destructive;
        colors.red_light = palette.destructive;
        colors.green = palette.success;
        colors.green_light = palette.success;
        colors.blue = palette.accent;
        colors.blue_light = palette.accent;
        colors.yellow = palette.warning;
        colors.yellow_light = palette.warning;
        colors.magenta = palette.accent;
        colors.magenta_light = palette.accent;
        colors.cyan = palette.accent;
        colors.cyan_light = palette.accent;
    }

    // Components read both the legacy color fields and the resolved token
    // snapshots, so update them atomically before the next render.
    target.tokens = ThemeTokens::from(&target.colors);
}

/// Applies a Umark theme to live `gpui-component` and Base globals.
///
/// The function is safe to call before a component theme global exists. It
/// initializes the public default, projects Umark semantics, and finally calls
/// [`ComponentTheme::sync_base`] so scrollbars and resizable dividers never
/// retain stale colors.
pub fn sync_component_theme(source: &UmarkTheme, cx: &mut App) {
    if !cx.has_global::<ComponentTheme>() {
        cx.set_global(ComponentTheme::default());
    }
    project_component_theme(source, ComponentTheme::global_mut(cx));
    ComponentTheme::sync_base(cx);
}

fn text_style(metrics: &TextMetrics, color: Hsla) -> TextStyle {
    TextStyle {
        color,
        font_family: font_family(&metrics.font),
        font_size: px(metrics.size_points).into(),
        line_height: px(metrics.line_height).into(),
        font_weight: font_weight(metrics.weight),
        ..TextStyle::default()
    }
}

fn font_family(role: &FontRole) -> SharedString {
    match role {
        FontRole::SystemUi => SharedString::from(".SystemUIFont"),
        FontRole::SystemMonospace => SharedString::from("Menlo"),
        FontRole::Named(name) => SharedString::from(name.clone()),
    }
}

const fn font_weight(weight: TextWeight) -> FontWeight {
    match weight {
        TextWeight::Regular => FontWeight::NORMAL,
        TextWeight::Medium => FontWeight::MEDIUM,
        TextWeight::Semibold => FontWeight::SEMIBOLD,
        TextWeight::Bold => FontWeight::BOLD,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use umark_theme::{catppuccin_macchiato, umark_light};

    #[test]
    fn shell_palette_maps_every_chrome_token() {
        let theme = umark_light();
        let palette = ShellPalette::from_theme(&theme);
        let chrome = theme.chrome;
        assert_eq!(
            palette.window_background,
            color_to_hsla(chrome.window_background)
        );
        assert_eq!(
            palette.titlebar_background,
            color_to_hsla(chrome.titlebar_background)
        );
        assert_eq!(
            palette.sidebar_background,
            color_to_hsla(chrome.sidebar_background)
        );
        assert_eq!(
            palette.content_background,
            color_to_hsla(chrome.content_background)
        );
        assert_eq!(palette.surface, color_to_hsla(chrome.surface));
        assert_eq!(
            palette.surface_elevated,
            color_to_hsla(chrome.surface_elevated)
        );
        assert_eq!(palette.border, color_to_hsla(chrome.border));
        assert_eq!(palette.border_subtle, color_to_hsla(chrome.border_subtle));
        assert_eq!(palette.text_primary, color_to_hsla(chrome.text_primary));
        assert_eq!(palette.text_secondary, color_to_hsla(chrome.text_secondary));
        assert_eq!(palette.text_muted, color_to_hsla(chrome.text_muted));
        assert_eq!(palette.text_disabled, color_to_hsla(chrome.text_disabled));
        assert_eq!(palette.accent, color_to_hsla(chrome.accent));
        assert_eq!(palette.accent_hover, color_to_hsla(chrome.accent_hover));
        assert_eq!(palette.accent_pressed, color_to_hsla(chrome.accent_pressed));
        assert_eq!(palette.selection, color_to_hsla(chrome.selection));
        assert_eq!(palette.hover, color_to_hsla(chrome.hover));
        assert_eq!(palette.destructive, color_to_hsla(chrome.destructive));
        assert_eq!(palette.warning, color_to_hsla(chrome.warning));
        assert_eq!(palette.success, color_to_hsla(chrome.success));
        assert_eq!(palette.shadow, color_to_hsla(chrome.shadow));
    }

    #[test]
    fn light_and_macchiato_palettes_remain_distinct() {
        let light = ShellPalette::from_theme(&umark_light());
        let dark = ShellPalette::from_theme(&catppuccin_macchiato());
        assert_ne!(light.window_background, dark.window_background);
        assert_ne!(light.text_primary, dark.text_primary);
        assert_ne!(light.accent, dark.accent);
    }

    #[test]
    fn shell_typography_uses_semantic_metrics_and_text_colors() {
        let theme = umark_light();
        let palette = ShellPalette::from_theme(&theme);
        let typography = ShellTypography::from_theme(&theme);
        assert_eq!(typography.title_bar.color, palette.text_primary);
        assert_eq!(typography.status_bar.color, palette.text_secondary);
        assert_eq!(typography.caption.color, palette.text_muted);
        assert_eq!(typography.control.font_family, ".SystemUIFont");
        assert_eq!(
            typography.control.font_size,
            px(theme.typography.chrome.control.size_points).into()
        );
        assert_eq!(
            typography.control.line_height,
            px(theme.typography.chrome.control.line_height).into()
        );
    }

    #[test]
    fn component_projection_updates_mode_colors_tokens_and_fonts() {
        let source = catppuccin_macchiato();
        let palette = ShellPalette::from_theme(&source);
        let mut target = ComponentTheme::default();
        project_component_theme(&source, &mut target);

        assert_eq!(target.mode, ThemeMode::Dark);
        assert_eq!(target.background, palette.window_background);
        assert_eq!(target.sidebar, palette.sidebar_background);
        assert_eq!(target.title_bar, palette.titlebar_background);
        assert_eq!(target.button_primary, palette.accent);
        assert_eq!(target.tokens.button_primary.color, palette.accent);
        assert_eq!(target.tokens.tab_bar.color, palette.titlebar_background);
        assert_eq!(target.font_family, ".SystemUIFont");
        assert_eq!(target.mono_font_family, "Menlo");
    }
}
