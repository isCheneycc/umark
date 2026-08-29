//! The built-in **Umark Light** theme.
//!
//! A restrained, monochrome-leaning light theme with a single blue accent,
//! light hairline borders, and Apple-style neutral grays. Interactive states
//! derive small alpha values from the core palette.

use crate::{
    ChromeTheme, Color, EditorTheme, MarkdownTheme, QuickLookTheme, SyntaxTheme, ThemeAppearance,
    ThemeId, UmarkTheme, typography,
};

/// The unique identifier of the built-in Umark Light theme.
pub const THEME_ID: &str = "umark.light";

/// The display name of the built-in Umark Light theme.
pub const THEME_NAME: &str = "Umark Light";

/// Constructs the built-in Umark Light theme.
#[must_use]
pub fn theme() -> UmarkTheme {
    let accent = Color::from_rgb_hex(0x00_7A_FF);
    let chrome = ChromeTheme {
        window_background: Color::from_rgb_hex(0xF5_F5_F7),
        titlebar_background: Color::from_rgb_hex(0xF5_F5_F7),
        sidebar_background: Color::from_rgb_hex(0xF7_F7_F8),
        content_background: Color::from_rgb_hex(0xFF_FF_FF),
        surface: Color::from_rgb_hex(0xFF_FF_FF),
        surface_elevated: Color::from_rgb_hex(0xFF_FF_FF),
        border: Color::from_rgb_hex(0xD2_D2_D7),
        border_subtle: Color::from_rgb_hex(0xE5_E5_EA),
        text_primary: Color::from_rgb_hex(0x1D_1D_1F),
        text_secondary: Color::from_rgb_hex(0x42_42_45),
        text_muted: Color::from_rgb_hex(0x6E_6E_73),
        text_disabled: Color::from_rgb_hex(0xAE_AE_B2),
        accent,
        accent_hover: accent.with_alpha(0xD9),
        accent_pressed: accent.with_alpha(0xB3),
        selection: accent.with_alpha(0x33),
        hover: Color::from_rgba_hex(0x00_00_00_0A),
        destructive: Color::from_rgb_hex(0xFF_3B_30),
        warning: Color::from_rgb_hex(0xFF_95_00),
        success: Color::from_rgb_hex(0x34_C7_59),
        shadow: Color::from_rgba_hex(0x00_00_00_2E),
    };

    let editor = EditorTheme {
        background: Color::from_rgb_hex(0xFF_FF_FF),
        foreground: Color::from_rgb_hex(0x1D_1D_1F),
        caret: accent,
        selection_active: accent.with_alpha(0x2E),
        selection_inactive: accent.with_alpha(0x1F),
        current_line: Color::from_rgb_hex(0xF7_F7_F8),
        gutter_background: Color::from_rgb_hex(0xFB_FB_FC),
        gutter_border: Color::from_rgb_hex(0xE5_E5_EA),
        line_number: Color::from_rgb_hex(0x8E_8E_93),
        line_number_active: Color::from_rgb_hex(0x1D_1D_1F),
        whitespace: Color::from_rgb_hex(0xE5_E5_EA),
        indent_guide: Color::from_rgb_hex(0xE5_E5_EA),
        find_match: accent.with_alpha(0x28),
        find_match_current: accent.with_alpha(0x59),
        composition_underline: accent,
        error_underline: Color::from_rgb_hex(0xFF_3B_30),
        warning_underline: Color::from_rgb_hex(0xFF_95_00),
    };

    let markdown = MarkdownTheme {
        body_text: Color::from_rgb_hex(0x1D_1D_1F),
        heading_text: Color::from_rgb_hex(0x1D_1D_1F),
        link: accent,
        link_hover: accent.with_alpha(0xCC),
        quote_text: Color::from_rgb_hex(0x6E_6E_73),
        quote_bar: Color::from_rgb_hex(0xD2_D2_D7),
        quote_background: Color::from_rgb_hex(0xF7_F7_F8),
        quote_border: Color::from_rgb_hex(0xE5_E5_EA),
        inline_code_text: Color::from_rgb_hex(0x1D_1D_1F),
        inline_code_background: Color::from_rgb_hex(0xF2_F2_F4),
        code_text: Color::from_rgb_hex(0x1D_1D_1F),
        code_background: Color::from_rgb_hex(0xF5_F5_F7),
        code_border: Color::from_rgb_hex(0xE5_E5_EA),
        table_text: Color::from_rgb_hex(0x1D_1D_1F),
        table_border: Color::from_rgb_hex(0xD2_D2_D7),
        table_header_background: Color::from_rgb_hex(0xF5_F5_F7),
        table_alternate_background: Color::from_rgb_hex(0xFA_FA_FB),
        task_unchecked: Color::from_rgb_hex(0xAE_AE_B2),
        task_checked: Color::from_rgb_hex(0x34_C7_59),
        thematic_break: Color::from_rgb_hex(0xE5_E5_EA),
        raw_text: Color::from_rgb_hex(0x6E_6E_73),
        raw_background: Color::from_rgb_hex(0xF7_F7_F8),
        raw_border: Color::from_rgb_hex(0xE5_E5_EA),
        image_placeholder: Color::from_rgb_hex(0xD2_D2_D7),
    };

    let syntax = SyntaxTheme {
        comment: Color::from_rgb_hex(0x8E_8E_93),
        punctuation: Color::from_rgb_hex(0x6E_6E_73),
        keyword: accent,
        string: Color::from_rgb_hex(0x34_C7_59),
        number: Color::from_rgb_hex(0xAF_52_DE),
        boolean: Color::from_rgb_hex(0xAF_52_DE),
        function: Color::from_rgb_hex(0x00_7A_FF),
        type_name: Color::from_rgb_hex(0x58_56_C6),
        variable: Color::from_rgb_hex(0x1D_1D_1F),
        property: Color::from_rgb_hex(0x42_42_45),
        tag: Color::from_rgb_hex(0xFF_3B_30),
        attribute: Color::from_rgb_hex(0xBF_5A_F2),
        escape: Color::from_rgb_hex(0xFF_64_62),
        link_destination: accent,
        heading_marker: Color::from_rgb_hex(0x8E_8E_93),
        list_marker: Color::from_rgb_hex(0x8E_8E_93),
        code_fence: Color::from_rgb_hex(0x8E_8E_93),
        emphasis_marker: Color::from_rgb_hex(0x8E_8E_93),
        strong_marker: Color::from_rgb_hex(0x8E_8E_93),
        strike_marker: Color::from_rgb_hex(0x8E_8E_93),
    };

    let quicklook = QuickLookTheme {
        page_background: Color::from_rgb_hex(0xF5_F5_F7),
        content_background: Color::from_rgb_hex(0xFF_FF_FF),
        body_text: Color::from_rgb_hex(0x1D_1D_1F),
        secondary_text: Color::from_rgb_hex(0x6E_6E_73),
        heading_text: Color::from_rgb_hex(0x1D_1D_1F),
        link: accent,
        border: Color::from_rgb_hex(0xD2_D2_D7),
        quote_bar: Color::from_rgb_hex(0xD2_D2_D7),
        inline_code_text: Color::from_rgb_hex(0x1D_1D_1F),
        inline_code_background: Color::from_rgb_hex(0xF2_F2_F4),
        code_text: Color::from_rgb_hex(0x1D_1D_1F),
        code_background: Color::from_rgb_hex(0xF5_F5_F7),
        table_border: Color::from_rgb_hex(0xD2_D2_D7),
        table_header_background: Color::from_rgb_hex(0xF5_F5_F7),
        task_checked: Color::from_rgb_hex(0x34_C7_59),
    };

    UmarkTheme {
        id: ThemeId::from_static(THEME_ID),
        name: THEME_NAME.to_string(),
        appearance: ThemeAppearance::Light,
        chrome,
        editor,
        markdown,
        syntax,
        quicklook,
        typography: typography::default_typography(),
    }
}
