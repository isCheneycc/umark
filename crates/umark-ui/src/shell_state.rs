//! Renderer-independent state for the formal Umark application shell.
//!
//! This module deliberately owns no GPUI entities, workspace sessions, or
//! persistence. It is plain state that the application layer may inspect,
//! mutate, and eventually serialize through a separate app-state boundary.

use std::fmt;

use serde::{Deserialize, Serialize};
use umark_theme::{ThemeId, UmarkTheme, catppuccin_macchiato, umark_light};

/// Minimum width accepted for either sidebar, in logical pixels.
pub const SIDEBAR_MIN_WIDTH: f32 = 180.0;
/// Maximum width accepted for either sidebar, in logical pixels.
pub const SIDEBAR_MAX_WIDTH: f32 = 420.0;
/// Initial width of the file sidebar, in logical pixels.
pub const LEFT_SIDEBAR_DEFAULT_WIDTH: f32 = 236.0;
/// Initial width of the outline sidebar, in logical pixels.
pub const RIGHT_SIDEBAR_DEFAULT_WIDTH: f32 = 220.0;

/// User-facing theme selection.
///
/// `System` follows the current macOS appearance without placing platform
/// queries in `umark-theme`.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    /// Follow the current system appearance.
    #[default]
    System,
    /// Always use Umark Light.
    Light,
    /// Always use Catppuccin Macchiato.
    CatppuccinMacchiato,
}

/// Appearance reported by the platform boundary.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum SystemAppearance {
    /// A light system appearance.
    #[default]
    Light,
    /// A dark system appearance.
    Dark,
}

/// Resolves a user preference into a complete renderer-neutral theme.
#[must_use]
pub fn resolve_theme(
    preference: ThemePreference,
    system_appearance: SystemAppearance,
) -> UmarkTheme {
    match preference {
        ThemePreference::System => match system_appearance {
            SystemAppearance::Light => umark_light(),
            SystemAppearance::Dark => catppuccin_macchiato(),
        },
        ThemePreference::Light => umark_light(),
        ThemePreference::CatppuccinMacchiato => catppuccin_macchiato(),
    }
}

/// A non-finite sidebar width supplied by an input boundary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InvalidSidebarWidth {
    /// The rejected value.
    pub requested: f32,
}

impl fmt::Display for InvalidSidebarWidth {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "sidebar width must be finite; received {}",
            self.requested
        )
    }
}

impl std::error::Error for InvalidSidebarWidth {}

/// User-controlled state for one resizable sidebar.
///
/// Automatic narrow-window collapse is intentionally not stored here. It is
/// a derived layout decision, so enlarging the window restores any sidebar the
/// user did not manually hide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SidebarState {
    /// Whether the user wants this sidebar visible.
    pub visible: bool,
    /// Current expanded width in logical pixels.
    pub width: f32,
    /// Last valid expanded width restored by [`Self::toggle`].
    pub previous_expanded_width: f32,
}

impl SidebarState {
    /// Creates the default left file-sidebar state.
    #[must_use]
    pub const fn left() -> Self {
        Self::expanded(LEFT_SIDEBAR_DEFAULT_WIDTH)
    }

    /// Creates the default right outline-sidebar state.
    #[must_use]
    pub const fn right() -> Self {
        Self::collapsed(RIGHT_SIDEBAR_DEFAULT_WIDTH)
    }

    const fn expanded(width: f32) -> Self {
        Self {
            visible: true,
            width,
            previous_expanded_width: width,
        }
    }

    const fn collapsed(width: f32) -> Self {
        Self {
            visible: false,
            width,
            previous_expanded_width: width,
        }
    }

    /// Toggles user visibility while retaining the last expanded width.
    pub fn toggle(&mut self) {
        if self.visible {
            self.previous_expanded_width =
                clamp_finite_sidebar_width(self.width, self.previous_expanded_width);
            self.visible = false;
        } else {
            self.width = clamp_finite_sidebar_width(self.previous_expanded_width, self.width);
            self.visible = true;
        }
    }

    /// Makes the sidebar visible and restores its last expanded width.
    pub fn show(&mut self) {
        if !self.visible {
            self.toggle();
        }
    }

    /// Hides the sidebar as an explicit user choice.
    pub fn hide(&mut self) {
        if self.visible {
            self.toggle();
        }
    }

    /// Applies a drag width, clamped to the supported range.
    ///
    /// Both stored widths update together so a later collapse/expand cycle
    /// restores the final drag position.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidSidebarWidth`] without mutating state when `requested`
    /// is NaN or infinite.
    pub fn resize(&mut self, requested: f32) -> Result<f32, InvalidSidebarWidth> {
        if !requested.is_finite() {
            return Err(InvalidSidebarWidth { requested });
        }

        let width = clamp_sidebar_width(requested);
        self.width = width;
        self.previous_expanded_width = width;
        Ok(width)
    }

    /// Restores state from a persistence DTO while clamping untrusted widths.
    #[must_use]
    fn restored(visible: bool, width: f32, fallback_width: f32) -> Self {
        let width = clamp_finite_sidebar_width(width, fallback_width);
        Self {
            visible,
            width,
            previous_expanded_width: width,
        }
    }
}

impl Default for SidebarState {
    fn default() -> Self {
        Self::left()
    }
}

/// Clamps a finite width to the supported sidebar range.
#[must_use]
pub fn clamp_sidebar_width(width: f32) -> f32 {
    width.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH)
}

fn clamp_finite_sidebar_width(width: f32, fallback_width: f32) -> f32 {
    if width.is_finite() {
        clamp_sidebar_width(width)
    } else if fallback_width.is_finite() {
        clamp_sidebar_width(fallback_width)
    } else {
        SIDEBAR_MIN_WIDTH
    }
}

/// The real surfaces available in the Step 7 shell.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ShellSurface {
    /// Honest product empty state shown at launch.
    #[default]
    Welcome,
    /// Development-only integration surface for the formal Source Editor.
    SourceEditorDevelopment,
}

/// Renderer-neutral preferences that a future app-state layer may persist.
///
/// Step 7 never reads or writes this value to disk and intentionally does not
/// add a serialization dependency.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShellUiPreferences {
    /// User theme selection.
    pub theme_preference: ThemePreference,
    /// Whether the user wants the file sidebar visible.
    pub left_sidebar_visible: bool,
    /// Last requested file-sidebar width.
    pub left_sidebar_width: f32,
    /// Whether the user wants the outline visible.
    pub right_sidebar_visible: bool,
    /// Last requested outline width.
    pub right_sidebar_width: f32,
}

impl Default for ShellUiPreferences {
    fn default() -> Self {
        Self {
            theme_preference: ThemePreference::System,
            left_sidebar_visible: true,
            left_sidebar_width: LEFT_SIDEBAR_DEFAULT_WIDTH,
            right_sidebar_visible: false,
            right_sidebar_width: RIGHT_SIDEBAR_DEFAULT_WIDTH,
        }
    }
}

/// Formal application-shell state owned by the UI layer.
#[derive(Clone, Debug, PartialEq)]
pub struct AppShellState {
    /// User theme selection.
    pub theme_preference: ThemePreference,
    /// Current renderer-neutral theme after system resolution.
    pub resolved_theme: UmarkTheme,
    /// User-controlled file-sidebar state.
    pub left_sidebar: SidebarState,
    /// User-controlled outline-sidebar state.
    pub right_sidebar: SidebarState,
    /// Current honest shell surface.
    pub active_surface: ShellSurface,
    /// Whether the singleton Settings surface is open.
    pub settings_open: bool,
    system_appearance: SystemAppearance,
}

impl AppShellState {
    /// Creates the default welcome state for a known system appearance.
    #[must_use]
    pub fn new(system_appearance: SystemAppearance) -> Self {
        Self {
            theme_preference: ThemePreference::System,
            resolved_theme: resolve_theme(ThemePreference::System, system_appearance),
            left_sidebar: SidebarState::left(),
            right_sidebar: SidebarState::right(),
            active_surface: ShellSurface::Welcome,
            settings_open: false,
            system_appearance,
        }
    }

    /// Restores the renderer-neutral preference DTO without doing file I/O.
    #[must_use]
    pub fn from_preferences(
        preferences: ShellUiPreferences,
        system_appearance: SystemAppearance,
    ) -> Self {
        Self {
            theme_preference: preferences.theme_preference,
            resolved_theme: resolve_theme(preferences.theme_preference, system_appearance),
            left_sidebar: SidebarState::restored(
                preferences.left_sidebar_visible,
                preferences.left_sidebar_width,
                LEFT_SIDEBAR_DEFAULT_WIDTH,
            ),
            right_sidebar: SidebarState::restored(
                preferences.right_sidebar_visible,
                preferences.right_sidebar_width,
                RIGHT_SIDEBAR_DEFAULT_WIDTH,
            ),
            active_surface: ShellSurface::Welcome,
            settings_open: false,
            system_appearance,
        }
    }

    /// Applies persisted preferences without replacing transient surface or
    /// dialog state changed while asynchronous restore was in flight.
    pub fn apply_preferences(
        &mut self,
        preferences: ShellUiPreferences,
        system_appearance: SystemAppearance,
    ) {
        let active_surface = self.active_surface;
        let settings_open = self.settings_open;
        *self = Self::from_preferences(preferences, system_appearance);
        self.active_surface = active_surface;
        self.settings_open = settings_open;
    }

    /// Returns the current system appearance supplied by the app boundary.
    #[must_use]
    pub const fn system_appearance(&self) -> SystemAppearance {
        self.system_appearance
    }

    /// Returns the current resolved theme id without cloning it.
    #[must_use]
    pub fn resolved_theme_id(&self) -> &ThemeId {
        &self.resolved_theme.id
    }

    /// Applies a user theme choice and refreshes the resolved theme.
    pub fn set_theme_preference(&mut self, preference: ThemePreference) {
        self.theme_preference = preference;
        self.resolved_theme = resolve_theme(preference, self.system_appearance);
    }

    /// Updates the platform appearance and re-resolves `System` preference.
    ///
    /// Explicit Light or Macchiato preferences remain unchanged.
    pub fn set_system_appearance(&mut self, appearance: SystemAppearance) {
        self.system_appearance = appearance;
        if self.theme_preference == ThemePreference::System {
            self.resolved_theme = resolve_theme(self.theme_preference, appearance);
        }
    }

    /// Toggles the user-controlled file sidebar.
    pub fn toggle_left_sidebar(&mut self) {
        self.left_sidebar.toggle();
    }

    /// Toggles the user-controlled outline sidebar.
    pub fn toggle_right_sidebar(&mut self) {
        self.right_sidebar.toggle();
    }

    /// Marks the singleton Settings surface open.
    pub fn open_settings(&mut self) {
        self.settings_open = true;
    }

    /// Marks the singleton Settings surface closed.
    pub fn close_settings(&mut self) {
        self.settings_open = false;
    }

    /// Selects one of the shell's real surfaces.
    pub fn show_surface(&mut self, surface: ShellSurface) {
        self.active_surface = surface;
    }

    /// Captures only the state intended for future persistence.
    #[must_use]
    pub fn ui_preferences(&self) -> ShellUiPreferences {
        ShellUiPreferences {
            theme_preference: self.theme_preference,
            left_sidebar_visible: self.left_sidebar.visible,
            left_sidebar_width: self.left_sidebar.width,
            right_sidebar_visible: self.right_sidebar.visible,
            right_sidebar_width: self.right_sidebar.width,
        }
    }
}

impl Default for AppShellState {
    fn default() -> Self {
        Self::new(SystemAppearance::Light)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use umark_theme::{catppuccin_macchiato, umark_light};

    #[test]
    fn default_state_is_an_honest_light_system_welcome() {
        let state = AppShellState::default();
        assert_eq!(state.theme_preference, ThemePreference::System);
        assert_eq!(state.resolved_theme.id, umark_light().id);
        assert_eq!(state.left_sidebar, SidebarState::left());
        assert_eq!(state.right_sidebar, SidebarState::right());
        assert!(!state.right_sidebar.visible);
        assert_eq!(state.active_surface, ShellSurface::Welcome);
        assert!(!state.settings_open);
    }

    #[test]
    fn system_preference_maps_light_and_dark_appearance() {
        let light = resolve_theme(ThemePreference::System, SystemAppearance::Light);
        let dark = resolve_theme(ThemePreference::System, SystemAppearance::Dark);
        assert_eq!(light.id, umark_light().id);
        assert_eq!(dark.id, catppuccin_macchiato().id);
    }

    #[test]
    fn explicit_preferences_ignore_system_appearance() {
        let light = resolve_theme(ThemePreference::Light, SystemAppearance::Dark);
        let dark = resolve_theme(
            ThemePreference::CatppuccinMacchiato,
            SystemAppearance::Light,
        );
        assert_eq!(light.id, umark_light().id);
        assert_eq!(dark.id, catppuccin_macchiato().id);
    }

    #[test]
    fn system_appearance_refreshes_only_system_preference() {
        let mut state = AppShellState::new(SystemAppearance::Light);
        state.set_system_appearance(SystemAppearance::Dark);
        assert_eq!(state.resolved_theme.id, catppuccin_macchiato().id);

        state.set_theme_preference(ThemePreference::Light);
        state.set_system_appearance(SystemAppearance::Dark);
        assert_eq!(state.resolved_theme.id, umark_light().id);
    }

    #[test]
    fn sidebar_toggle_restores_the_last_valid_drag_width() {
        let mut sidebar = SidebarState::left();
        assert_eq!(sidebar.resize(312.0), Ok(312.0));
        sidebar.toggle();
        assert!(!sidebar.visible);

        sidebar.width = SIDEBAR_MIN_WIDTH;
        sidebar.toggle();
        assert!(sidebar.visible);
        assert_eq!(sidebar.width, 312.0);
    }

    #[test]
    fn sidebar_resize_clamps_both_edges() {
        let mut sidebar = SidebarState::right();
        assert_eq!(sidebar.resize(1.0), Ok(SIDEBAR_MIN_WIDTH));
        assert_eq!(sidebar.width, SIDEBAR_MIN_WIDTH);
        assert_eq!(sidebar.resize(900.0), Ok(SIDEBAR_MAX_WIDTH));
        assert_eq!(sidebar.width, SIDEBAR_MAX_WIDTH);
    }

    #[test]
    fn default_outline_is_collapsed_and_first_toggle_restores_its_width() {
        let mut sidebar = SidebarState::right();
        assert!(!sidebar.visible);
        assert_eq!(sidebar.width, RIGHT_SIDEBAR_DEFAULT_WIDTH);

        sidebar.toggle();

        assert!(sidebar.visible);
        assert_eq!(sidebar.width, RIGHT_SIDEBAR_DEFAULT_WIDTH);
    }

    #[test]
    fn sidebar_resize_rejects_non_finite_values_without_mutation() {
        let mut sidebar = SidebarState::left();
        let before = sidebar;
        let error = sidebar.resize(f32::NAN).err();
        assert!(error.is_some_and(|error| error.requested.is_nan()));
        assert_eq!(sidebar, before);
    }

    #[test]
    fn settings_and_surface_changes_are_explicit() {
        let mut state = AppShellState::default();
        state.open_settings();
        state.open_settings();
        state.show_surface(ShellSurface::SourceEditorDevelopment);
        assert!(state.settings_open);
        assert_eq!(state.active_surface, ShellSurface::SourceEditorDevelopment);

        state.close_settings();
        assert!(!state.settings_open);
    }

    #[test]
    fn preference_snapshot_contains_no_transient_shell_state() {
        let mut state = AppShellState::new(SystemAppearance::Dark);
        state.set_theme_preference(ThemePreference::CatppuccinMacchiato);
        state.toggle_left_sidebar();
        assert_eq!(state.right_sidebar.resize(333.0), Ok(333.0));
        state.open_settings();
        state.show_surface(ShellSurface::SourceEditorDevelopment);

        let preferences = state.ui_preferences();
        assert_eq!(
            preferences.theme_preference,
            ThemePreference::CatppuccinMacchiato
        );
        assert!(!preferences.left_sidebar_visible);
        assert_eq!(preferences.right_sidebar_width, 333.0);

        let restored = AppShellState::from_preferences(preferences, SystemAppearance::Light);
        assert_eq!(restored.active_surface, ShellSurface::Welcome);
        assert!(!restored.settings_open);
        assert!(!restored.left_sidebar.visible);
        assert_eq!(restored.right_sidebar.width, 333.0);
    }

    #[test]
    fn restored_preferences_clamp_widths_at_the_boundary() {
        let preferences = ShellUiPreferences {
            left_sidebar_width: 20.0,
            right_sidebar_width: 900.0,
            ..ShellUiPreferences::default()
        };
        let state = AppShellState::from_preferences(preferences, SystemAppearance::Light);
        assert_eq!(state.left_sidebar.width, SIDEBAR_MIN_WIDTH);
        assert_eq!(state.right_sidebar.width, SIDEBAR_MAX_WIDTH);
    }

    #[test]
    fn applying_preferences_preserves_transient_surface_and_dialog_state() {
        let mut state = AppShellState::new(SystemAppearance::Light);
        state.show_surface(ShellSurface::SourceEditorDevelopment);
        state.open_settings();
        let preferences = ShellUiPreferences {
            theme_preference: ThemePreference::CatppuccinMacchiato,
            left_sidebar_visible: false,
            ..ShellUiPreferences::default()
        };

        state.apply_preferences(preferences, SystemAppearance::Dark);

        assert_eq!(state.active_surface, ShellSurface::SourceEditorDevelopment);
        assert!(state.settings_open);
        assert!(!state.left_sidebar.visible);
        assert_eq!(state.theme_preference, ThemePreference::CatppuccinMacchiato);
    }
}
