//! Semantic theme system tests.

use std::collections::HashSet;
use std::thread;

use crate::{
    FontRole, TextMetrics, TextWeight, ThemeAppearance, ThemeId, ThemeValidationError, UmarkTheme,
    builtin_theme, builtin_themes, catppuccin_macchiato, umark_light,
};

fn assert_valid(theme: &UmarkTheme) {
    match theme.validate() {
        Ok(()) => {}
        Err(error) => panic!("theme {} must validate: {error}", theme.id),
    }
}

#[test]
fn umark_light_validates() {
    let theme = umark_light();
    assert_eq!(theme.id.as_str(), "umark.light");
    assert_eq!(theme.appearance, ThemeAppearance::Light);
    assert_valid(&theme);
}

#[test]
fn catppuccin_macchiato_validates() {
    let theme = catppuccin_macchiato();
    assert_eq!(theme.id.as_str(), "catppuccin.macchiato");
    assert_eq!(theme.appearance, ThemeAppearance::Dark);
    assert_valid(&theme);
}

#[test]
fn builtin_id_lookup_resolves_both_themes_and_rejects_unknown_ids() {
    for theme in builtin_themes() {
        let resolved = builtin_theme(&theme.id);
        assert_eq!(resolved.map(|found| found.id), Some(theme.id));
    }
    let unknown = ThemeId::new(String::from("does.not.exist"));
    assert!(builtin_theme(&unknown).is_none());
    assert!(builtin_theme(&ThemeId::from_static("")).is_none());
}

#[test]
fn builtin_theme_ids_are_unique() {
    let mut seen = HashSet::new();
    for theme in builtin_themes() {
        assert!(seen.insert(theme.id.as_str().to_string()), "duplicate id");
    }
    assert_eq!(seen.len(), 2);
}

#[test]
fn builtin_themes_are_freshly_constructed_values() {
    let first = umark_light();
    let mut second = umark_light();
    second.name.push_str(" mutated");
    assert_ne!(first.name, second.name);
    assert_eq!(umark_light().name, "Umark Light");
}

#[test]
fn heading_scale_is_monotonic_in_both_builtins() {
    for theme in builtin_themes() {
        let markdown = &theme.typography.markdown;
        let sizes = [
            markdown.heading_1.size_points,
            markdown.heading_2.size_points,
            markdown.heading_3.size_points,
            markdown.heading_4.size_points,
            markdown.heading_5.size_points,
            markdown.heading_6.size_points,
        ];
        for window in sizes.windows(2) {
            assert!(
                window[0] >= window[1],
                "heading scale increases in {}: {sizes:?}",
                theme.id
            );
        }
    }
}

#[test]
fn v2a_default_typography_matches_the_product_scale() {
    let theme = umark_light();
    let chrome = &theme.typography.chrome;
    assert_eq!(
        (chrome.title_bar.size_points, chrome.title_bar.line_height),
        (14.0, 20.0)
    );
    assert_eq!(
        (chrome.sidebar.size_points, chrome.sidebar.line_height),
        (14.0, 24.0)
    );
    assert_eq!(
        (chrome.status_bar.size_points, chrome.status_bar.line_height),
        (12.0, 18.0)
    );
    assert_eq!(
        (chrome.control.size_points, chrome.control.line_height),
        (14.0, 20.0)
    );
    assert_eq!(
        (chrome.caption.size_points, chrome.caption.line_height),
        (12.0, 18.0)
    );
    assert_eq!(chrome.title_bar.weight, TextWeight::Semibold);
    assert_eq!(chrome.control.weight, TextWeight::Medium);

    let editor = &theme.typography.editor;
    assert_eq!(
        (editor.text.size_points, editor.text.line_height),
        (14.0, 22.0)
    );
    assert_eq!(
        (
            editor.line_number.size_points,
            editor.line_number.line_height
        ),
        (12.0, 22.0)
    );
    assert_eq!(editor.tab_width, 4);
    assert_eq!(editor.text.font, FontRole::SystemMonospace);

    let markdown = &theme.typography.markdown;
    assert_eq!(
        (
            markdown.paragraph.size_points,
            markdown.paragraph.line_height
        ),
        (16.0, 26.0)
    );
    assert_eq!(
        (
            markdown.heading_1.size_points,
            markdown.heading_1.line_height
        ),
        (30.0, 38.0)
    );
    assert_eq!(
        (
            markdown.heading_2.size_points,
            markdown.heading_2.line_height
        ),
        (26.0, 34.0)
    );
    assert_eq!(
        (
            markdown.heading_3.size_points,
            markdown.heading_3.line_height
        ),
        (22.0, 30.0)
    );
    assert_eq!(
        (
            markdown.heading_4.size_points,
            markdown.heading_4.line_height
        ),
        (19.0, 28.0)
    );
    assert_eq!(
        (
            markdown.heading_5.size_points,
            markdown.heading_5.line_height
        ),
        (17.0, 26.0)
    );
    assert_eq!(
        (
            markdown.heading_6.size_points,
            markdown.heading_6.line_height
        ),
        (16.0, 24.0)
    );
    assert_eq!(
        (
            markdown.inline_code.size_points,
            markdown.inline_code.line_height
        ),
        (14.0, 22.0)
    );
    assert_eq!(
        (
            markdown.code_block.size_points,
            markdown.code_block.line_height
        ),
        (14.0, 22.0)
    );
    assert_eq!(
        (markdown.table.size_points, markdown.table.line_height),
        (14.0, 22.0)
    );
    assert_eq!(
        (markdown.quote.size_points, markdown.quote.line_height),
        (16.0, 26.0)
    );
}

#[test]
fn light_and_macchiato_share_identical_typography_metrics() {
    assert_eq!(umark_light().typography, catppuccin_macchiato().typography);
}

#[test]
fn borderless_block_quote_tokens_are_defined_for_both_appearances() {
    let light = umark_light();
    let macchiato = catppuccin_macchiato();

    assert_eq!(light.markdown.quote_text.to_css_hex(), "#6e6e73");
    assert_eq!(light.markdown.quote_bar.to_css_hex(), "#aeaeb2");
    assert_eq!(light.markdown.quote_background.to_css_hex(), "#f5f5f7");
    assert_eq!(macchiato.markdown.quote_text.to_css_hex(), "#b8c0e0");
    assert_eq!(macchiato.markdown.quote_bar.to_css_hex(), "#6e738d");
    assert_eq!(
        macchiato.markdown.quote_background.to_css_hex(),
        "#363a4f80"
    );
    assert_ne!(light.markdown.quote_background, light.editor.background);
    assert_ne!(
        macchiato.markdown.quote_background,
        macchiato.editor.background
    );
}

#[test]
fn syntax_tokens_are_present_and_opaque() {
    for theme in builtin_themes() {
        let count = theme.syntax.colors().count();
        assert_eq!(count, crate::syntax::SyntaxTheme::TOKEN_NAMES.len());
        for (name, color) in crate::syntax::SyntaxTheme::TOKEN_NAMES
            .iter()
            .zip(theme.syntax.colors())
        {
            assert!(color.is_opaque(), "syntax token {name} is not opaque");
        }
    }
}

#[test]
fn quicklook_tokens_are_present_and_opaque() {
    for theme in builtin_themes() {
        let count = theme.quicklook.colors().count();
        assert_eq!(count, crate::quicklook::QuickLookTheme::TOKEN_NAMES.len());
        for (name, color) in crate::quicklook::QuickLookTheme::TOKEN_NAMES
            .iter()
            .zip(theme.quicklook.colors())
        {
            assert!(color.is_opaque(), "quicklook token {name} is not opaque");
        }
    }
}

#[test]
fn light_body_text_meets_contrast_on_white() {
    let theme = umark_light();
    let body = theme.markdown.body_text;
    let background = theme.editor.background;
    assert!(body.contrast_ratio(background) >= crate::REQUIRED_BODY_CONTRAST_RATIO);
}

#[test]
fn macchiato_body_text_meets_contrast_on_base() {
    let theme = catppuccin_macchiato();
    let body = theme.markdown.body_text;
    let background = theme.editor.background;
    assert!(body.contrast_ratio(background) >= crate::REQUIRED_BODY_CONTRAST_RATIO);
}

#[test]
fn empty_theme_id_fails_validation() {
    let mut theme = umark_light();
    theme.id = ThemeId::from_static("");
    assert_eq!(theme.validate(), Err(ThemeValidationError::EmptyThemeId));
}

#[test]
fn transparent_essential_color_fails_validation() {
    let mut theme = umark_light();
    theme.editor.background = theme.editor.background.with_alpha(0x80);
    assert_eq!(
        theme.validate(),
        Err(ThemeValidationError::OpaqueColorRequired {
            token: "editor.background"
        })
    );
}

#[test]
fn zero_tab_width_fails_validation() {
    let mut theme = umark_light();
    theme.typography.editor.tab_width = 0;
    assert_eq!(
        theme.validate(),
        Err(ThemeValidationError::InvalidTabWidth { tab_width: 0 })
    );
}

#[test]
fn tab_width_above_maximum_fails_validation() {
    let mut theme = umark_light();
    theme.typography.editor.tab_width = 17;
    assert_eq!(
        theme.validate(),
        Err(ThemeValidationError::InvalidTabWidth { tab_width: 17 })
    );
}

#[test]
fn increasing_heading_scale_fails_validation() {
    let mut theme = umark_light();
    theme.typography.markdown.heading_2.size_points =
        theme.typography.markdown.heading_1.size_points + 1.0;
    assert!(matches!(
        theme.validate(),
        Err(ThemeValidationError::HeadingScaleNotMonotonic { .. })
    ));
}

#[test]
fn insufficient_body_contrast_fails_validation() {
    let mut theme = umark_light();
    theme.markdown.body_text = crate::Color::rgb(0xB8, 0xB8, 0xBC);
    assert!(matches!(
        theme.validate(),
        Err(ThemeValidationError::InsufficientBodyContrast { .. })
    ));
}

#[test]
fn non_finite_metric_fails_validation() {
    let mut theme = umark_light();
    theme.typography.markdown.paragraph.line_height = f32::NAN;
    assert_eq!(
        theme.validate(),
        Err(ThemeValidationError::NonFiniteMetric {
            metric: "markdown.paragraph.line_height"
        })
    );
}

#[test]
fn line_height_below_font_size_fails_validation() {
    let metrics = TextMetrics::system_ui(14.0, 12.0, TextWeight::Regular);
    assert_eq!(
        metrics.validate("a.size_points", "a.line_height"),
        Err(ThemeValidationError::MetricBelowMinimum {
            metric: "a.line_height",
            value: 12.0,
            minimum: 14.0,
        })
    );
}

#[test]
fn font_size_below_minimum_fails_validation() {
    let metrics = TextMetrics {
        font: FontRole::SystemUi,
        size_points: 2.0,
        line_height: 4.0,
        weight: TextWeight::Regular,
    };
    assert_eq!(
        metrics.validate("a.size_points", "a.line_height"),
        Err(ThemeValidationError::MetricBelowMinimum {
            metric: "a.size_points",
            value: 2.0,
            minimum: crate::typography::MINIMUM_FONT_SIZE_POINTS,
        })
    );
}

#[test]
fn negative_spacing_fails_validation() {
    let mut theme = umark_light();
    theme.typography.markdown.paragraph_spacing = -1.0;
    assert_eq!(
        theme.validate(),
        Err(ThemeValidationError::NegativeMetric {
            metric: "markdown.paragraph_spacing",
            value: -1.0,
        })
    );
}

#[test]
fn code_block_geometry_is_shared_and_every_field_is_validated() {
    let light = umark_light();
    let macchiato = catppuccin_macchiato();
    let metrics = light.typography.markdown.code_block_layout;
    assert_eq!(metrics, macchiato.typography.markdown.code_block_layout);
    assert_eq!(metrics.outer_margin_x, 20.0);
    assert_eq!(metrics.padding_x, 16.0);
    assert_eq!(metrics.padding_top, 16.0);
    assert_eq!(metrics.padding_bottom, 16.0);
    assert_eq!(metrics.badge_top, 12.0);
    assert_eq!(metrics.badge_right, 12.0);
    assert_eq!(metrics.corner_radius, 7.0);

    let fields = [
        "outer_margin_x",
        "padding_x",
        "padding_top",
        "padding_bottom",
        "badge_top",
        "badge_right",
        "corner_radius",
    ];
    for field in fields {
        let mut theme = umark_light();
        let code = &mut theme.typography.markdown.code_block_layout;
        match field {
            "outer_margin_x" => code.outer_margin_x = f32::NAN,
            "padding_x" => code.padding_x = f32::NAN,
            "padding_top" => code.padding_top = f32::NAN,
            "padding_bottom" => code.padding_bottom = f32::NAN,
            "badge_top" => code.badge_top = f32::NAN,
            "badge_right" => code.badge_right = f32::NAN,
            "corner_radius" => code.corner_radius = f32::NAN,
            _ => unreachable!(),
        }
        assert!(matches!(
            theme.validate(),
            Err(ThemeValidationError::NonFiniteMetric { .. })
        ));
    }
}

#[test]
fn theme_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<UmarkTheme>();
    assert_send_sync::<ThemeId>();

    let theme = umark_light();
    let handle = thread::spawn(move || theme.name.clone());
    assert_eq!(handle.join().unwrap_or_default(), "Umark Light");
}

#[test]
fn clone_does_not_share_mutable_state() {
    let theme = umark_light();
    let mut clone = theme.clone();
    clone.name = String::from("Changed");
    clone.chrome.accent = crate::Color::rgb(0, 0, 0);
    assert_eq!(theme.name, "Umark Light");
    assert_ne!(theme.chrome.accent, clone.chrome.accent);
    assert_eq!(theme, umark_light());
}

#[test]
fn theme_id_compares_by_value_across_static_and_owned() {
    let owned = ThemeId::new(String::from("umark.light"));
    let static_id = ThemeId::from_static("umark.light");
    assert_eq!(owned, static_id);
    assert_eq!(owned.as_str(), "umark.light");
    assert_eq!(owned.to_string(), "umark.light");
}

#[test]
fn text_weight_values_match_css_scale() {
    assert_eq!(TextWeight::Regular.value(), 400);
    assert_eq!(TextWeight::Medium.value(), 500);
    assert_eq!(TextWeight::Semibold.value(), 600);
    assert_eq!(TextWeight::Bold.value(), 700);
}
