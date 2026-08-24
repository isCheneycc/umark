//! In-memory Settings content for the Step 7 shell.

use std::rc::Rc;

use gpui::{AnyElement, App, IntoElement as _, ParentElement as _, Styled as _, Window, div};
use gpui_component::{Selectable as _, StyledExt as _, button::Button, v_flex};
use umark_workspace::AutosavePreferences;

use crate::{shell_state::ThemePreference, theme_adapter::ShellPalette};

/// A selectable appearance option shown in Settings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ThemeOption {
    /// Renderer-neutral stored preference.
    pub preference: ThemePreference,
    /// Visible option name.
    pub label: &'static str,
    /// Short behavior description.
    pub detail: &'static str,
}

/// Complete Appearance section for Step 7.
pub const THEME_OPTIONS: [ThemeOption; 3] = [
    ThemeOption {
        preference: ThemePreference::System,
        label: "System",
        detail: "Follow the current macOS appearance",
    },
    ThemeOption {
        preference: ThemePreference::Light,
        label: "Umark Light",
        detail: "Clean light chrome with an Apple blue accent",
    },
    ThemeOption {
        preference: ThemePreference::CatppuccinMacchiato,
        label: "Catppuccin Macchiato",
        detail: "Restrained dark chrome using Macchiato neutrals",
    },
];

/// Shared callback used by live Appearance controls.
pub type ThemeSelectionHandler = Rc<dyn Fn(ThemePreference, &mut Window, &mut App) + 'static>;
/// Shared callback used by the live autosave toggle.
pub type AutosaveSelectionHandler = Rc<dyn Fn(bool, &mut Window, &mut App) + 'static>;

/// Renders Settings content without reading or writing persistent storage.
#[must_use]
pub fn render_settings_content(
    active_preference: ThemePreference,
    autosave: AutosavePreferences,
    palette: &ShellPalette,
    on_select: ThemeSelectionHandler,
    on_autosave_select: AutosaveSelectionHandler,
) -> AnyElement {
    let options = THEME_OPTIONS.map(|option| {
        let on_select = on_select.clone();
        v_flex()
            .w_full()
            .gap_1()
            .child(
                Button::new(format!("theme-option-{}", option.label))
                    .label(option.label)
                    .tooltip(option.detail)
                    .selected(active_preference == option.preference)
                    .toggled(active_preference == option.preference)
                    .on_click(move |_, window, cx| {
                        on_select(option.preference, window, cx);
                    }),
            )
            .child(
                div()
                    .pl_2()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .child(option.detail),
            )
    });

    v_flex()
        .w_full()
        .gap_5()
        .text_color(palette.text_primary)
        .child(
            v_flex()
                .gap_2()
                .child(div().text_sm().font_semibold().child("Files"))
                .child(
                    Button::new("autosave-enabled")
                        .label("Autosave")
                        .tooltip("Save file-backed documents after committed edits")
                        .selected(autosave.enabled)
                        .toggled(autosave.enabled)
                        .on_click(move |_, window, cx| {
                            on_autosave_select(!autosave.enabled, window, cx);
                        }),
                )
                .child(
                    div()
                        .pl_2()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child(format!(
                            "When enabled, saves {} ms after the latest committed edit.",
                            autosave.delay_ms
                        )),
                ),
        )
        .child(
            v_flex()
                .gap_2()
                .child(div().text_sm().font_semibold().child("Appearance"))
                .children(options),
        )
        .child(
            v_flex()
                .gap_1()
                .pt_3()
                .border_t_1()
                .border_color(palette.border_subtle)
                .child(div().text_sm().font_semibold().child("About"))
                .child(div().text_sm().child("Umark 0.1.0"))
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child("Apple Silicon · macOS 14+"),
                ),
        )
        .child(div().text_xs().text_color(palette.text_muted).child(
            "Appearance and autosave preferences are stored in versioned application state.",
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_exposes_only_real_theme_preferences() {
        assert_eq!(THEME_OPTIONS.len(), 3);
        assert_eq!(THEME_OPTIONS[0].preference, ThemePreference::System);
        assert_eq!(THEME_OPTIONS[1].preference, ThemePreference::Light);
        assert_eq!(
            THEME_OPTIONS[2].preference,
            ThemePreference::CatppuccinMacchiato
        );
    }

    #[test]
    fn autosave_defaults_match_the_live_settings_control() {
        let preferences = AutosavePreferences::default();
        assert!(preferences.enabled);
        assert_eq!(preferences.delay_ms, 800);
    }
}
