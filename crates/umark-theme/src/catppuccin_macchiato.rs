//! The built-in **Catppuccin Macchiato** theme.
//!
//! Uses the canonical Catppuccin Macchiato palette. Chrome stays on the
//! `base`/`mantle`/`surface`/`text` neutrals; saturated accents are reserved
//! for accent, links, selection, syntax classes, and status colors.

use crate::{
    ChromeTheme, Color, EditorTheme, MarkdownTheme, QuickLookTheme, SyntaxTheme, ThemeAppearance,
    ThemeId, UmarkTheme, typography,
};

/// The unique identifier of the built-in Catppuccin Macchiato theme.
pub const THEME_ID: &str = "catppuccin.macchiato";

/// The display name of the built-in Catppuccin Macchiato theme.
pub const THEME_NAME: &str = "Catppuccin Macchiato";

// Canonical Macchiato palette.
const ROSEWATER: u32 = 0xF4_DB_D6;
const PINK: u32 = 0xF5_BD_E6;
const MAUVE: u32 = 0xC6_A0_F6;
const RED: u32 = 0xED_87_96;
const MAROON: u32 = 0xEE_99_A0;
const PEACH: u32 = 0xF5_A9_7F;
const YELLOW: u32 = 0xEE_D4_9F;
const GREEN: u32 = 0xA6_DA_95;
const TEAL: u32 = 0x8B_D5_CA;
const SKY: u32 = 0x91_D7_E3;
const SAPPHIRE: u32 = 0x7D_C4_E4;
const BLUE: u32 = 0x8A_AD_F4;
const LAVENDER: u32 = 0xB7_BD_F8;
const TEXT: u32 = 0xCA_D3_F5;
const SUBTEXT1: u32 = 0xB8_C0_E0;
const SUBTEXT0: u32 = 0xA5_AD_CB;
const OVERLAY2: u32 = 0x93_9A_B7;
const OVERLAY1: u32 = 0x80_87_A2;
const OVERLAY0: u32 = 0x6E_73_8D;
const SURFACE2: u32 = 0x5B_60_78;
const SURFACE1: u32 = 0x494D64;
const SURFACE0: u32 = 0x36_3A_4F;
const BASE: u32 = 0x24_27_3A;
const MANTLE: u32 = 0x1E_20_30;
const CRUST: u32 = 0x18_19_26;

/// Constructs the built-in Catppuccin Macchiato theme.
#[must_use]
pub fn theme() -> UmarkTheme {
    let accent = Color::from_rgb_hex(BLUE);
    let chrome = ChromeTheme {
        window_background: Color::from_rgb_hex(BASE),
        titlebar_background: Color::from_rgb_hex(MANTLE),
        sidebar_background: Color::from_rgb_hex(MANTLE),
        content_background: Color::from_rgb_hex(BASE),
        surface: Color::from_rgb_hex(SURFACE0),
        surface_elevated: Color::from_rgb_hex(SURFACE1),
        border: Color::from_rgb_hex(SURFACE1),
        border_subtle: Color::from_rgb_hex(SURFACE0),
        text_primary: Color::from_rgb_hex(TEXT),
        text_secondary: Color::from_rgb_hex(SUBTEXT1),
        text_muted: Color::from_rgb_hex(SUBTEXT0),
        text_disabled: Color::from_rgb_hex(OVERLAY1),
        accent,
        accent_hover: accent.with_alpha(0xD9),
        accent_pressed: accent.with_alpha(0xB3),
        selection: accent.with_alpha(0x40),
        hover: Color::from_rgba_hex(0xCA_D3_F5_0F),
        destructive: Color::from_rgb_hex(RED),
        warning: Color::from_rgb_hex(YELLOW),
        success: Color::from_rgb_hex(GREEN),
        shadow: Color::from_rgba_hex(0x00_00_00_59),
    };

    let editor = EditorTheme {
        background: Color::from_rgb_hex(BASE),
        foreground: Color::from_rgb_hex(TEXT),
        caret: Color::from_rgb_hex(ROSEWATER),
        selection_active: accent.with_alpha(0x3D),
        selection_inactive: accent.with_alpha(0x26),
        current_line: Color::from_rgb_hex(SURFACE0),
        gutter_background: Color::from_rgb_hex(MANTLE),
        gutter_border: Color::from_rgb_hex(SURFACE0),
        line_number: Color::from_rgb_hex(OVERLAY0),
        line_number_active: Color::from_rgb_hex(SUBTEXT1),
        whitespace: Color::from_rgb_hex(OVERLAY0).with_alpha(0x80),
        indent_guide: Color::from_rgb_hex(SURFACE0),
        find_match: accent.with_alpha(0x33),
        find_match_current: accent.with_alpha(0x73),
        composition_underline: accent,
        error_underline: Color::from_rgb_hex(RED),
        warning_underline: Color::from_rgb_hex(PEACH),
    };

    let markdown = MarkdownTheme {
        body_text: Color::from_rgb_hex(TEXT),
        heading_text: Color::from_rgb_hex(ROSEWATER),
        link: Color::from_rgb_hex(SAPPHIRE),
        link_hover: Color::from_rgb_hex(SKY),
        quote_text: Color::from_rgb_hex(SUBTEXT1),
        quote_bar: Color::from_rgb_hex(SURFACE2),
        quote_background: Color::from_rgb_hex(SURFACE0).with_alpha(0x66),
        quote_border: Color::from_rgb_hex(SURFACE1),
        inline_code_text: Color::from_rgb_hex(TEXT),
        inline_code_background: Color::from_rgb_hex(SURFACE0),
        code_text: Color::from_rgb_hex(TEXT),
        code_background: Color::from_rgb_hex(MANTLE),
        code_border: Color::from_rgb_hex(SURFACE1),
        table_text: Color::from_rgb_hex(TEXT),
        table_border: Color::from_rgb_hex(SURFACE1),
        table_header_background: Color::from_rgb_hex(SURFACE0),
        table_alternate_background: Color::from_rgb_hex(CRUST),
        task_unchecked: Color::from_rgb_hex(OVERLAY1),
        task_checked: Color::from_rgb_hex(GREEN),
        thematic_break: Color::from_rgb_hex(SURFACE2),
        raw_text: Color::from_rgb_hex(SUBTEXT0),
        raw_background: Color::from_rgb_hex(SURFACE0).with_alpha(0x66),
        raw_border: Color::from_rgb_hex(SURFACE1),
        image_placeholder: Color::from_rgb_hex(SURFACE2),
    };

    let syntax = SyntaxTheme {
        comment: Color::from_rgb_hex(OVERLAY0),
        punctuation: Color::from_rgb_hex(OVERLAY2),
        keyword: Color::from_rgb_hex(MAUVE),
        string: Color::from_rgb_hex(GREEN),
        number: Color::from_rgb_hex(PEACH),
        boolean: Color::from_rgb_hex(PEACH),
        function: Color::from_rgb_hex(BLUE),
        type_name: Color::from_rgb_hex(YELLOW),
        variable: Color::from_rgb_hex(TEXT),
        property: Color::from_rgb_hex(TEAL),
        tag: Color::from_rgb_hex(RED),
        attribute: Color::from_rgb_hex(LAVENDER),
        escape: Color::from_rgb_hex(PINK),
        link_destination: Color::from_rgb_hex(SAPPHIRE),
        heading_marker: Color::from_rgb_hex(MAUVE),
        list_marker: Color::from_rgb_hex(SKY),
        code_fence: Color::from_rgb_hex(MAUVE),
        emphasis_marker: Color::from_rgb_hex(YELLOW),
        strong_marker: Color::from_rgb_hex(RED),
        strike_marker: Color::from_rgb_hex(MAROON),
    };

    let quicklook = QuickLookTheme {
        page_background: Color::from_rgb_hex(BASE),
        content_background: Color::from_rgb_hex(BASE),
        body_text: Color::from_rgb_hex(TEXT),
        secondary_text: Color::from_rgb_hex(SUBTEXT0),
        heading_text: Color::from_rgb_hex(ROSEWATER),
        link: Color::from_rgb_hex(SAPPHIRE),
        border: Color::from_rgb_hex(SURFACE1),
        quote_bar: Color::from_rgb_hex(SURFACE2),
        inline_code_text: Color::from_rgb_hex(TEXT),
        inline_code_background: Color::from_rgb_hex(SURFACE0),
        code_text: Color::from_rgb_hex(TEXT),
        code_background: Color::from_rgb_hex(MANTLE),
        table_border: Color::from_rgb_hex(SURFACE1),
        table_header_background: Color::from_rgb_hex(SURFACE0),
        task_checked: Color::from_rgb_hex(GREEN),
    };

    UmarkTheme {
        id: ThemeId::from_static(THEME_ID),
        name: THEME_NAME.to_string(),
        appearance: ThemeAppearance::Dark,
        chrome,
        editor,
        markdown,
        syntax,
        quicklook,
        typography: typography::default_typography(),
    }
}
