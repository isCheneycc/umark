//! In-memory Settings content for the Step 7 shell.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Entity, IntoElement as _, ParentElement as _, Styled as _, Window, div,
};
use gpui_component::{
    Selectable as _, StyledExt as _,
    button::Button,
    input::{Input, InputState},
    v_flex,
};
use umark_assets::{AttachmentMode, AttachmentPolicy, LinkStyle, NameStrategy};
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
/// Shared callback used by attachment mode choices.
pub type AttachmentModeSelectionHandler =
    Rc<dyn Fn(AttachmentMode, &mut Window, &mut App) + 'static>;
/// Shared callback used by link-style choices.
pub type LinkStyleSelectionHandler = Rc<dyn Fn(LinkStyle, &mut Window, &mut App) + 'static>;
/// Shared callback used by attachment naming choices.
pub type NameStrategySelectionHandler = Rc<dyn Fn(NameStrategy, &mut Window, &mut App) + 'static>;

/// Live Settings callbacks grouped to keep the renderer boundary cohesive.
pub struct SettingsHandlers {
    /// Applies a theme choice.
    pub theme: ThemeSelectionHandler,
    /// Applies the Autosave toggle.
    pub autosave: AutosaveSelectionHandler,
    /// Applies Copy, Move, or Reference.
    pub attachment_mode: AttachmentModeSelectionHandler,
    /// Applies relative or absolute Markdown links.
    pub link_style: LinkStyleSelectionHandler,
    /// Applies the attachment naming strategy.
    pub name_strategy: NameStrategySelectionHandler,
}

/// Renders Settings content without reading or writing persistent storage.
#[must_use]
pub fn render_settings_content(
    active_preference: ThemePreference,
    autosave: AutosavePreferences,
    attachment_policy: AttachmentPolicy,
    attachment_directory_input: Entity<InputState>,
    palette: &ShellPalette,
    handlers: SettingsHandlers,
) -> AnyElement {
    let options = THEME_OPTIONS.map(|option| {
        let on_select = handlers.theme.clone();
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
    let attachment_modes = [
        (AttachmentMode::Copy, "Copy"),
        (AttachmentMode::Move, "Move"),
        (AttachmentMode::Reference, "Reference"),
    ]
    .map(|(mode, label)| {
        let handler = handlers.attachment_mode.clone();
        Button::new(format!("attachment-mode-{label}"))
            .label(label)
            .selected(attachment_policy.mode == mode)
            .toggled(attachment_policy.mode == mode)
            .on_click(move |_, window, cx| handler(mode, window, cx))
    });
    let link_styles = [
        (LinkStyle::Relative, "Relative"),
        (LinkStyle::Absolute, "Absolute"),
    ]
    .map(|(style, label)| {
        let handler = handlers.link_style.clone();
        Button::new(format!("attachment-link-{label}"))
            .label(label)
            .selected(attachment_policy.link_style == style)
            .toggled(attachment_policy.link_style == style)
            .on_click(move |_, window, cx| handler(style, window, cx))
    });
    let naming = [
        (NameStrategy::OriginalWithSuffix, "Original with suffix"),
        (NameStrategy::Timestamp, "Timestamp"),
        (NameStrategy::ContentHash, "Content hash"),
    ]
    .map(|(strategy, label)| {
        let handler = handlers.name_strategy.clone();
        Button::new(format!("attachment-name-{label}"))
            .label(label)
            .selected(attachment_policy.name_strategy == strategy)
            .toggled(attachment_policy.name_strategy == strategy)
            .on_click(move |_, window, cx| handler(strategy, window, cx))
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
                            (handlers.autosave)(!autosave.enabled, window, cx);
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
                .child(div().text_sm().font_semibold().child("Attachments"))
                .child(div().text_xs().text_color(palette.text_muted).child("Mode"))
                .children(attachment_modes)
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child("Directory template"),
                )
                .child(Input::new(&attachment_directory_input))
                .child(div().text_xs().text_color(palette.text_muted).child("Link style"))
                .children(link_styles)
                .child(div().text_xs().text_color(palette.text_muted).child("Name strategy"))
                .children(naming)
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child("Imports are limited to 10 MiB per image."),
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
            "Appearance, autosave, and attachment preferences are stored in versioned application state.",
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
