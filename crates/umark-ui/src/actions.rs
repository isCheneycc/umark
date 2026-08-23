//! Application-shell actions and key bindings.
//!
//! Shell shortcuts are registered once from [`crate::init`]. Editing actions
//! remain owned by `umark-source-editor`, so menu and keyboard dispatch both
//! reach the focused formal editor instead of a UI-layer proxy.

use gpui::{App, KeyBinding, actions};

actions!(
    umark_shell,
    [
        /// Shows or hides the file sidebar without changing its saved width.
        ToggleFileSidebar,
        /// Shows or hides the outline sidebar without changing its saved width.
        ToggleOutlineSidebar,
        /// Opens the in-memory Settings overlay.
        OpenSettings,
        /// Closes the Settings overlay and restores the previous focus.
        CloseSettings,
        /// Opens Settings with the About information visible.
        OpenAbout,
        /// Returns to the Welcome surface.
        ShowWelcome,
        /// Opens the formal Source Editor development surface.
        ShowSourceEditorDevelopment,
        /// Opens the historical gpui-component IME spike in debug builds.
        ShowImeSpike,
        /// Opens the historical public low-level input spike in debug builds.
        ShowLowLevelInputSpike,
        /// Opens one or more real Markdown files with the system panel.
        OpenFile,
        /// Replaces the current workspace root using the system folder panel.
        OpenFolder,
        /// Closes the active real document tab.
        CloseCurrentTab,
        /// Closes every real document tab except the active tab.
        CloseOtherTabs,
        /// Closes real document tabs to the right of the active tab.
        CloseTabsToRight,
        /// Activates the next real document tab.
        NextTab,
        /// Activates the previous real document tab.
        PreviousTab,
        /// Starts a new generation of the current workspace scan.
        RefreshWorkspace,
        /// Reveals the active UTF-8 path in Finder when supported.
        RevealInFinder,
        /// Opens or toggles the selected real workspace-tree entry.
        OpenSelectedWorkspaceEntry,
        /// Cycles the built-in theme preference in debug builds.
        CycleTheme,
        /// Quits Umark through the normal GPUI application lifecycle.
        QuitUmark,
    ]
);

/// The key context installed by the application shell root.
pub const SHELL_KEY_CONTEXT: &str = "UmarkShell";
/// Key context installed only while the real workspace tree has focus.
pub const WORKSPACE_TREE_KEY_CONTEXT: &str = "UmarkWorkspaceTree";

/// A testable description of one registered shell shortcut.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ShellKeyBindingSpec {
    /// Keystroke in the locked GPUI grammar.
    pub keystroke: &'static str,
    /// Stable action name used by tests and documentation.
    pub action: &'static str,
}

/// The complete shell shortcut table.
pub const SHELL_KEY_BINDINGS: [ShellKeyBindingSpec; 9] = [
    ShellKeyBindingSpec {
        keystroke: "cmd-o",
        action: "OpenFile",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-shift-o",
        action: "OpenFolder",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-w",
        action: "CloseCurrentTab",
    },
    ShellKeyBindingSpec {
        keystroke: "ctrl-tab",
        action: "NextTab",
    },
    ShellKeyBindingSpec {
        keystroke: "ctrl-shift-tab",
        action: "PreviousTab",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-,",
        action: "OpenSettings",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-shift-l",
        action: "ToggleFileSidebar",
    },
    ShellKeyBindingSpec {
        keystroke: "cmd-shift-r",
        action: "ToggleOutlineSidebar",
    },
    ShellKeyBindingSpec {
        keystroke: "escape",
        action: "CloseSettings",
    },
];

/// Registers shell key bindings exactly once during application bootstrap.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-o", OpenFile, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-shift-o", OpenFolder, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-w", CloseCurrentTab, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("ctrl-tab", NextTab, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-,", OpenSettings, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-shift-l", ToggleFileSidebar, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("cmd-shift-r", ToggleOutlineSidebar, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new("escape", CloseSettings, Some(SHELL_KEY_CONTEXT)),
        KeyBinding::new(
            "enter",
            OpenSelectedWorkspaceEntry,
            Some(WORKSPACE_TREE_KEY_CONTEXT),
        ),
    ]);
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::SHELL_KEY_BINDINGS;

    #[test]
    fn shell_key_bindings_are_registered_once() {
        let unique = SHELL_KEY_BINDINGS
            .iter()
            .map(|binding| (binding.keystroke, binding.action))
            .collect::<HashSet<_>>();
        assert_eq!(unique.len(), SHELL_KEY_BINDINGS.len());
    }

    #[test]
    fn shell_claims_open_and_tab_shortcuts_but_not_write_lifecycle_shortcuts() {
        assert!(
            SHELL_KEY_BINDINGS
                .iter()
                .any(|binding| binding.keystroke == "cmd-o" && binding.action == "OpenFile")
        );
        assert!(SHELL_KEY_BINDINGS.iter().any(|binding| {
            binding.keystroke == "cmd-shift-o" && binding.action == "OpenFolder"
        }));
        let forbidden = ["cmd-s", "cmd-n"];
        assert!(
            SHELL_KEY_BINDINGS
                .iter()
                .all(|binding| !forbidden.contains(&binding.keystroke))
        );
    }
}
