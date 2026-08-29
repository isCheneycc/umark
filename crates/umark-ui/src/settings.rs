//! Complete application Settings surface backed only by live Umark preferences.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Entity, IntoElement as _, ParentElement as _, Styled as _, Window, div, px,
};
use gpui_component::{
    Selectable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    scroll::ScrollableElement as _,
    v_flex,
};
use umark_assets::{AttachmentMode, AttachmentPolicy, LinkStyle, NameStrategy};
use umark_workspace::AutosavePreferences;

use crate::{shell_state::ThemePreference, theme_adapter::ShellPalette};

/// Stable width of the Settings category rail.
pub const SETTINGS_NAVIGATION_WIDTH: f32 = 220.0;
/// Maximum readable width of one Settings category.
pub const SETTINGS_CONTENT_MAX_WIDTH: f32 = 720.0;

/// Stable categories exposed by the complete Settings surface.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum SettingsCategory {
    /// Product-level behavior and persistence summary.
    #[default]
    General,
    /// Theme selection.
    Appearance,
    /// Current native editor configuration.
    Editor,
    /// Autosave behavior.
    Files,
    /// Attachment import policy.
    Attachments,
    /// Manual update checking.
    Updates,
    /// Version and platform information.
    About,
}

impl SettingsCategory {
    /// Complete navigation order used by pointer and keyboard traversal.
    pub const ALL: [Self; 7] = [
        Self::General,
        Self::Appearance,
        Self::Editor,
        Self::Files,
        Self::Attachments,
        Self::Updates,
        Self::About,
    ];

    /// User-facing navigation label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Editor => "Editor",
            Self::Files => "Files",
            Self::Attachments => "Attachments",
            Self::Updates => "Updates",
            Self::About => "About",
        }
    }
}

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
/// Shared callback used by category navigation.
pub type SettingsCategorySelectionHandler =
    Rc<dyn Fn(SettingsCategory, &mut Window, &mut App) + 'static>;
/// Shared callback that opens the existing updater flow.
pub type CheckForUpdatesHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

/// Live Settings callbacks grouped to keep the renderer boundary cohesive.
pub struct SettingsHandlers {
    /// Selects one real Settings category.
    pub category: SettingsCategorySelectionHandler,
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
    /// Starts the existing manual update-check flow.
    pub check_for_updates: CheckForUpdatesHandler,
}

/// Renders Settings content without reading or writing persistent storage.
#[must_use]
pub fn render_settings_content(
    active_category: SettingsCategory,
    active_preference: ThemePreference,
    autosave: AutosavePreferences,
    attachment_policy: AttachmentPolicy,
    attachment_directory_input: Entity<InputState>,
    palette: &ShellPalette,
    handlers: SettingsHandlers,
) -> AnyElement {
    let navigation = SettingsCategory::ALL.map(|category| {
        let handler = handlers.category.clone();
        Button::new(format!("settings-category-{}", category.label()))
            .w_full()
            .ghost()
            .label(category.label())
            .selected(active_category == category)
            .toggled(active_category == category)
            .on_click(move |_, window, cx| handler(category, window, cx))
    });
    let section = match active_category {
        SettingsCategory::General => v_flex()
            .w_full()
            .gap_5()
            .child(settings_section_heading(
                "General",
                "Umark applies preferences immediately and stores them in versioned application state.",
                palette,
            ))
            .child(
                v_flex()
                    .gap_2()
                    .p_4()
                    .rounded_lg()
                    .bg(palette.surface)
                    .border_1()
                    .border_color(palette.border_subtle)
                    .child(div().text_sm().font_semibold().child("Preference storage"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(palette.text_secondary)
                            .child("Theme, autosave, sidebar, document-view, and attachment preferences are saved automatically."),
                    ),
            )
            .into_any_element(),
        SettingsCategory::Appearance => {
            let options = THEME_OPTIONS.map(|option| {
                let on_select = handlers.theme.clone();
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        Button::new(format!("theme-option-{}", option.label))
                            .w_full()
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
                .child(settings_section_heading(
                    "Appearance",
                    "Choose the complete Umark chrome and editor theme.",
                    palette,
                ))
                .children(options)
                .into_any_element()
        }
        SettingsCategory::Editor => v_flex()
            .w_full()
            .gap_5()
            .child(settings_section_heading(
                "Editor",
                "Umark uses its native Markdown editing surface.",
                palette,
            ))
            .child(
                v_flex()
                    .gap_2()
                    .p_4()
                    .rounded_lg()
                    .bg(palette.surface)
                    .border_1()
                    .border_color(palette.border_subtle)
                    .child(div().text_sm().font_semibold().child("Editor preferences"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(palette.text_secondary)
                            .child("There are no configurable editor preferences in this version."),
                    ),
            )
            .into_any_element(),
        SettingsCategory::Files => {
            let on_autosave = handlers.autosave.clone();
            v_flex()
                .w_full()
                .gap_5()
                .child(settings_section_heading(
                    "Files",
                    "Control the existing file-backed document save behavior.",
                    palette,
                ))
                .child(
                    v_flex()
                        .gap_2()
                        .child(
                            Button::new("autosave-enabled")
                                .label("Autosave")
                                .tooltip("Save file-backed documents after committed edits")
                                .selected(autosave.enabled)
                                .toggled(autosave.enabled)
                                .on_click(move |_, window, cx| {
                                    on_autosave(!autosave.enabled, window, cx);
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
                .into_any_element()
        }
        SettingsCategory::Attachments => {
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
                .child(settings_section_heading(
                    "Attachments",
                    "Configure the existing local attachment import policy.",
                    palette,
                ))
                .child(
                    v_flex()
                        .gap_3()
                        .child(div().text_xs().text_color(palette.text_muted).child("Mode"))
                        .child(h_flex().gap_2().flex_wrap().children(attachment_modes))
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child("Directory template"),
                        )
                        .child(Input::new(&attachment_directory_input))
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child("Link style"),
                        )
                        .child(h_flex().gap_2().flex_wrap().children(link_styles))
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child("Name strategy"),
                        )
                        .child(h_flex().gap_2().flex_wrap().children(naming))
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child("Imports are limited to 10 MiB per image."),
                        ),
                )
                .into_any_element()
        }
        SettingsCategory::Updates => {
            let check = handlers.check_for_updates.clone();
            v_flex()
                .w_full()
                .gap_5()
                .child(settings_section_heading(
                    "Updates",
                    "Use Umark's existing manual GitHub Release update checker.",
                    palette,
                ))
                .child(
                    Button::new("settings-check-for-updates")
                        .primary()
                        .label("Check for Updates")
                        .on_click(move |_, window, cx| check(window, cx)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child("Umark never downloads an update until you explicitly approve it."),
                )
                .into_any_element()
        }
        SettingsCategory::About => v_flex()
            .w_full()
            .gap_5()
            .child(settings_section_heading(
                "About",
                "Version and supported platform information.",
                palette,
            ))
            .child(
                v_flex()
                    .gap_2()
                    .p_4()
                    .rounded_lg()
                    .bg(palette.surface)
                    .border_1()
                    .border_color(palette.border_subtle)
                    .child(div().text_lg().font_semibold().child("Umark 0.1.0"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(palette.text_secondary)
                            .child("Apple Silicon · macOS 14+"),
                    ),
            )
            .into_any_element(),
    };

    h_flex()
        .w_full()
        .max_h(px(640.0))
        .items_start()
        .gap_6()
        .flex_wrap()
        .overflow_y_scrollbar()
        .text_color(palette.text_primary)
        .child(
            v_flex()
                .w(px(SETTINGS_NAVIGATION_WIDTH))
                .flex_none()
                .gap_2()
                .child(
                    div()
                        .px_2()
                        .pb_2()
                        .text_xs()
                        .font_semibold()
                        .text_color(palette.text_muted)
                        .child("UMARK SETTINGS"),
                )
                .children(navigation),
        )
        .child(
            div()
                .min_w(px(300.0))
                .max_w(px(SETTINGS_CONTENT_MAX_WIDTH))
                .flex_1()
                .pr_2()
                .child(section),
        )
        .into_any_element()
}

fn settings_section_heading(
    title: &'static str,
    detail: &'static str,
    palette: &ShellPalette,
) -> AnyElement {
    v_flex()
        .gap_2()
        .pb_4()
        .border_b_1()
        .border_color(palette.border_subtle)
        .child(div().text_2xl().font_semibold().child(title))
        .child(
            div()
                .text_sm()
                .text_color(palette.text_secondary)
                .child(detail),
        )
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

    #[test]
    fn settings_categories_are_complete_and_stable() {
        assert_eq!(
            SettingsCategory::ALL.map(SettingsCategory::label),
            [
                "General",
                "Appearance",
                "Editor",
                "Files",
                "Attachments",
                "Updates",
                "About",
            ]
        );
    }

    #[test]
    fn settings_surface_uses_the_requested_readable_geometry() {
        assert_eq!(SETTINGS_NAVIGATION_WIDTH, 220.0);
        assert_eq!(SETTINGS_CONTENT_MAX_WIDTH, 720.0);
    }
}
